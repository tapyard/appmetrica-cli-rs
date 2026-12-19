//! Logs API exports: one engine for `logs <table>` and `crashes`. It sends the same GET until the
//! file is ready, then streams the body to a temporary `<FILE>.<id>.part` (renamed to `<FILE>`
//! when complete) or to stdout.
//! Export bodies are data and are written verbatim (no secrets filter, no token pass).

use std::fmt;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::{
    DateTime, Datelike, Days, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, Timelike, Utc,
};
use clap::ValueEnum;
use serde::de::{Deserialize, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

use crate::catalog;
use crate::client::{Client, RawResponse, excerpt};
use crate::error::{AppError, ErrorKind};
use crate::mgmt;
use crate::output::{Cell, Table};

/// Documented in the Logs API reference as "List of active export requests".
pub const QUEUE_PATH: &str = "/logs/v1/export/get_active_queries";
/// Poll delays after 202, 429/420, 5xx and network errors; the last one repeats.
const BACKOFF: [Duration; 4] = [
    Duration::from_secs(5),
    Duration::from_secs(10),
    Duration::from_secs(20),
    Duration::from_secs(30),
];
/// The server reuses a file of a window that may still be open built at most this long ago.
const MAX_AGE: &str = "max-age=600";
/// How far app-local time can lag UTC (UTC−12:00): a window has ended everywhere only this long
/// after its `date_until` read as UTC.
const LATEST_ZONE_LAG: TimeDelta = TimeDelta::hours(12);
/// How long the server keeps a prepared file.
const SERVER_KEEPS: TimeDelta = TimeDelta::hours(24);
const HEAD_CELL_CHARS: usize = 200;
const TIME_FORMAT: &str = "%Y-%m-%d %H:%M:%S";
const RERUN_HINT: &str = "run the same command again";
/// Starts the hint of a cut download (`crashes` recognises it to pin its period).
pub const CUT_HINT: &str = "the server keeps the file for 24 h — ";
/// Request parameters the CLI sends itself, with the flag that sets them.
const RESERVED: [(&str, &str); 8] = [
    ("application_id", "--app"),
    ("date_since", "--from"),
    ("date_until", "--to"),
    ("date_dimension", "--by"),
    ("fields", "--fields"),
    ("limit", "--limit"),
    ("skip_unavailable_shards", "--allow-partial"),
    ("use_utf8_bom", "no flag; the CLI never sends it"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum DateBy {
    /// When the event happened on the device
    Create,
    /// When the server received it (sent as date_dimension=receive)
    Receive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Format {
    Csv,
    Json,
}

impl Format {
    fn ext(self) -> &'static str {
        match self {
            Format::Csv => "csv",
            Format::Json => "json",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ExportReq {
    pub app: u64,
    pub table: String,
    /// Field names; empty or `["default"]` means the table's preset (`in_default`).
    pub fields: Vec<String>,
    pub limit: Option<u64>,
    /// Required: every table takes a window (live, `push_tokens` too, though its reference page
    /// lists no dates).
    pub from: Option<String>,
    /// `None` means `now`.
    pub to: Option<String>,
    pub by: DateBy,
    /// Sent as `field=value` in this order.
    pub wheres: Vec<(String, String)>,
    pub format: Format,
    pub allow_partial: bool,
    pub fresh: bool,
    pub wait: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    File(PathBuf),
    Stdout,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportResult {
    /// `None` for stdout.
    pub path: Option<PathBuf>,
    /// Data rows (CSV records after the header, or elements of the JSON `data` array).
    pub rows: u64,
    pub bytes: u64,
    pub prepared_in: Duration,
    /// The `Shards-Unavailable` header, when sent.
    pub shards_unavailable: Option<String>,
    /// `(date_since, date_until)` as sent, app time zone.
    pub window: (String, String),
    /// The reader of stdout closed the pipe before the end; counts cover what was written.
    pub closed_early: bool,
}

impl ExportResult {
    /// The one-line summary for stderr.
    pub fn summary(&self) -> String {
        let target = self
            .path
            .as_ref()
            .map_or_else(|| "stdout".to_string(), |p| p.display().to_string());
        let (since, until) = &self.window;
        format!(
            "{target} · rows {} · {} · prepared in {}s · shards unavailable: {} · \
             times are app time zone, window {since} .. {until}",
            self.rows,
            human_size(self.bytes),
            self.prepared_in.as_secs(),
            self.shards_unavailable.as_deref().unwrap_or("none"),
        )
    }
}

/// How far `checked_body` reads past leading whitespace to find the first byte of the data.
const SNIFF_LIMIT: usize = 4096;

/// What a 200 body must be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expect {
    LogsCsv,
    LogsJson,
    /// A Data Stream window: CSV or JSON, as set in the stream settings.
    Stream,
}

/// The body of a 200, unless it is clearly not the expected data (a sign-in or error page, or
/// a JSON message where CSV was asked): an HTML or XML Content-Type (JSON too for Logs CSV), or
/// a first non-space byte that cannot start the data (`<` for all; `{` or `[` for Logs CSV).
/// Leading whitespace is read past, up to 4 KiB; more, or a body of only whitespace, is not
/// data either. Rejected before anything is written, so an existing output file stays; an
/// accepted body is passed on byte for byte.
pub fn checked_body(
    response: &mut RawResponse,
    expect: Expect,
) -> Result<impl Read + '_, AppError> {
    let not_export = |what: String| {
        AppError::network(format!("unexpected response (HTTP 200 with {what}, not an export)"))
            .with_hint("a server or proxy page came instead of the data; check --host and proxy settings, then run the command again")
    };
    if let Some(kind) = response.header("Content-Type") {
        let kind: String = kind
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || "/+.-".contains(*c))
            .collect();
        let json = kind.ends_with("/json") || kind.ends_with("+json");
        if kind.contains("html")
            || kind.ends_with("/xml")
            || kind.ends_with("+xml")
            || (expect == Expect::LogsCsv && json)
        {
            return Err(not_export(format!("Content-Type {kind}")));
        }
    }
    let mut body = response.body();
    let mut head = Vec::new();
    let mut chunk = [0u8; 512];
    let first = loop {
        let data = head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&head);
        if let Some(b) = data.iter().find(|b| !b.is_ascii_whitespace()) {
            break Some(*b);
        }
        if head.len() >= SNIFF_LIMIT {
            return Err(not_export("only whitespace in its first 4 KiB".to_string()));
        }
        let n = body
            .read(&mut chunk)
            .map_err(|e| AppError::network(format!("the export body was cut: {e}")))?;
        if n == 0 {
            break None;
        }
        head.extend_from_slice(&chunk[..n]);
    };
    match first {
        None if !head.is_empty() => return Err(not_export("only whitespace".to_string())),
        Some(b'<') => return Err(not_export("a markup page".to_string())),
        Some(b'{' | b'[') if expect == Expect::LogsCsv => {
            return Err(not_export("a JSON body".to_string()));
        }
        _ => {}
    }
    Ok(io::Cursor::new(head).chain(body))
}

/// What `write_stream` counts while it writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Count<'a> {
    Nothing,
    /// CSV records after the header, which must name exactly these fields (any order).
    CsvRows(&'a [&'a str]),
    JsonRows,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Written {
    pub bytes: u64,
    pub rows: u64,
    pub closed_early: bool,
}

/// Exports `req` into `out`: polls while the server prepares the file (within `req.wait`), then
/// streams it. Warnings print on stderr always; progress lines only when `progress`. The app's
/// time zone is fetched only when a date is relative (`today`, `yesterday`, `NdaysAgo`, `now`).
pub fn export(
    client: &Client,
    req: &ExportReq,
    out: Output,
    progress: bool,
) -> Result<ExportResult, AppError> {
    let rules = rules(&req.table)?;
    let fields = fields(req);
    let from = check(req, &rules)?;
    for warning in warnings(req, &fields) {
        eprintln_safe!("{}", crate::printable(&client.redact(&warning), &[]));
    }
    check_output(&out)?;
    let started = now();
    let window = window(client, req, from, started)?;
    let mut query: Vec<(&str, String)> = vec![
        ("application_id", req.app.to_string()),
        ("date_since", window.since.clone()),
        ("date_until", window.until.clone()),
    ];
    query.push(("fields", fields.join(",")));
    if let Some(limit) = req.limit {
        query.push(("limit", limit.to_string()));
    }
    if req.by == DateBy::Receive {
        query.push(("date_dimension", "receive".to_string()));
    }
    for (key, value) in &req.wheres {
        query.push((key.as_str(), value.clone()));
    }
    if req.allow_partial {
        query.push(("skip_unavailable_shards", "true".to_string()));
    }
    let path = format!("/logs/v1/export/{}.{}", req.table, req.format.ext());

    let mut pacer = Pacer::new();
    let mut polls = 0;
    // `--fresh` holds until the server took the request (202) or answered it (200).
    let mut no_cache = req.fresh;
    // The first request always goes out; with --wait 0 it is a single unbounded probe. Otherwise
    // every request's response headers must arrive within what is left of the budget (`within`),
    // and a retry goes out only while budget is left; the body of an accepted 200 streams
    // outside it. Known gap (after 0.1.0): ureq restarts that header timeout after a redirect;
    // redirects stay ureq's, which drops `Authorization` on another host.
    let mut within = (!req.wait.is_zero()).then_some(req.wait);
    let mut last: Option<Pending> = None;
    loop {
        let mut headers = vec![("Accept", "*/*".to_string())];
        // Per request: a `max-age` counted from the window's end grows while the server builds.
        let at = started + TimeDelta::from_std(pacer.elapsed()).unwrap_or(TimeDelta::zero());
        if let Some(cache) = cache_header(&window, no_cache, at) {
            headers.push(("Cache-Control", cache));
        }
        let pending = match client.get_raw_within(&path, &query, &headers, within) {
            // The budget ran out while the server held back the headers: as the last answer.
            Ok(None) => {
                return Err(last.take().map_or_else(
                    || {
                        AppError::network(format!(
                            "no response within --wait {}s",
                            req.wait.as_secs()
                        ))
                        .with_hint(RERUN_HINT)
                    },
                    |p| p.error(req, &window, polls + 1),
                ));
            }
            Err(e) if e.kind == ErrorKind::Network => Pending::Network(e.message),
            Err(e) => return Err(e),
            Ok(Some(mut response)) => match response.status {
                200 => {
                    let shards_unavailable =
                        response.header("Shards-Unavailable").map(str::to_string);
                    let prepared_in = pacer.elapsed();
                    let names: Vec<&str> = fields.iter().map(String::as_str).collect();
                    let (count, expect) = match req.format {
                        Format::Csv => (Count::CsvRows(&names), Expect::LogsCsv),
                        Format::Json => (Count::JsonRows, Expect::LogsJson),
                    };
                    // A cut body: re-run for the same prepared file (no --fresh, pinned window).
                    let cut = |e: AppError| {
                        if e.kind == ErrorKind::Network && e.hint.is_none() {
                            e.with_hint(rerun_hint(CUT_HINT, req, &window))
                        } else {
                            e
                        }
                    };
                    let mut body = checked_body(&mut response, expect).map_err(cut)?;
                    let written = write_stream(&mut body, &out, count).map_err(cut)?;
                    return Ok(ExportResult {
                        path: match out {
                            Output::File(p) => Some(p),
                            Output::Stdout => None,
                        },
                        rows: written.rows,
                        bytes: written.bytes,
                        prepared_in,
                        shards_unavailable,
                        window: (window.since, window.until),
                        closed_early: written.closed_early,
                    });
                }
                202 => {
                    no_cache = false;
                    Pending::Preparing
                }
                420 | 429 => Pending::Queue(response.status),
                500..=599 => Pending::Server(response.status),
                status @ (401 | 403) => {
                    return Err(AppError::token(format!(
                        "HTTP {status}: {}",
                        excerpt(&client.error_message(&mut response))
                    ))
                    .with_hint("appmetrica-cli-rs auth status"));
                }
                status => {
                    let message = client.error_message(&mut response);
                    let error = AppError::api(format!("HTTP {status}: {}", excerpt(&message)));
                    return Err(match field_hint(status, &message, req, &fields) {
                        Some(hint) => error.with_hint(hint),
                        None => error,
                    });
                }
            },
        };
        polls += 1;
        let remaining = req.wait.saturating_sub(pacer.elapsed());
        if remaining.is_zero() {
            return Err(pending.error(req, &window, polls));
        }
        if progress {
            eprintln_safe!("{}", pending.progress(pacer.elapsed()));
        }
        pacer.sleep(BACKOFF[(polls - 1).min(BACKOFF.len() - 1)].min(remaining));
        let remaining = req.wait.saturating_sub(pacer.elapsed());
        if remaining.is_zero() {
            return Err(pending.error(req, &window, polls));
        }
        within = Some(remaining);
        last = Some(pending);
    }
}

/// Why the export is not written yet.
enum Pending {
    Preparing,
    Queue(u16),
    Server(u16),
    Network(String),
}

impl Pending {
    fn progress(&self, elapsed: Duration) -> String {
        let secs = elapsed.as_secs();
        match self {
            Pending::Preparing => format!("logs: preparing… {secs}s"),
            Pending::Queue(status) => {
                format!(
                    "logs: HTTP {status}, the queue of 3 exports per app is full; waiting… {secs}s"
                )
            }
            Pending::Server(status) => format!("logs: HTTP {status}; retrying… {secs}s"),
            Pending::Network(_) => format!("logs: network error; retrying… {secs}s"),
        }
    }

    fn error(self, req: &ExportReq, window: &Window, polls: usize) -> AppError {
        let waited = format!("{}s", req.wait.as_secs());
        match self {
            Pending::Preparing => {
                AppError::preparing(format!("the export is not ready after {waited}"))
                    .with_hint(rerun_hint("still preparing — ", req, window))
            }
            Pending::Queue(status) => AppError::quota(format!(
                "HTTP {status}: the queue of 3 Logs exports per app is full (waited {waited})"
            ))
            .with_hint(format!(
                "see the queued exports: appmetrica-cli-rs logs queue --app {}; then {RERUN_HINT}",
                req.app
            )),
            Pending::Server(status) => {
                AppError::network(format!("HTTP {status} after {polls} attempts"))
                    .with_hint(RERUN_HINT)
            }
            Pending::Network(message) => AppError::network(message).with_hint(RERUN_HINT),
        }
    }
}

/// `<what>run the same command again`, for the same server file: without `--fresh` (it would
/// ask for yet another new file), and with the resolved window when a date was relative (a
/// later re-run may resolve to another one).
fn rerun_hint(what: &str, req: &ExportReq, window: &Window) -> String {
    let without = if req.fresh { " without --fresh" } else { "" };
    let mut hint = format!("{what}{RERUN_HINT}{without}");
    if window.relative {
        hint.push_str(&format!(
            " (or pin the window: --from \"{}\" --to \"{}\")",
            window.since, window.until
        ));
    }
    hint
}

/// Wall time, except under the test-only `APPMETRICA_TEST_FAST_POLL=1`: each sleep lasts a
/// thousandth (seconds become milliseconds) and time is the sum of the scheduled sleeps, so tests
/// run the real schedule quickly and deterministically.
struct Pacer {
    start: Instant,
    fast: bool,
    slept: Duration,
}

impl Pacer {
    fn new() -> Pacer {
        Pacer {
            start: Instant::now(),
            fast: std::env::var_os("APPMETRICA_TEST_FAST_POLL").is_some_and(|v| v == "1"),
            slept: Duration::ZERO,
        }
    }

    fn elapsed(&self) -> Duration {
        if self.fast {
            self.slept
        } else {
            self.start.elapsed()
        }
    }

    fn sleep(&mut self, d: Duration) {
        self.slept += d;
        std::thread::sleep(if self.fast { d / 1000 } else { d });
    }
}

/// Which request parameters a table takes (Logs API reference, one page per table).
struct Rules {
    /// `date_dimension`; `postbacks` has none.
    date_dimension: bool,
    /// Extra documented parameters, sent through `--where` without a field warning.
    params: &'static [&'static str],
}

/// An unknown table is a usage error listing the tables.
pub fn check_table(table: &str) -> Result<(), AppError> {
    if catalog::logs_fields(table).is_empty() {
        return Err(AppError::usage(format!("unknown Logs table `{table}`"))
            .with_hint(format!("tables: {}", catalog::logs_tables().join(", "))));
    }
    Ok(())
}

fn rules(table: &str) -> Result<Rules, AppError> {
    check_table(table)?;
    Ok(Rules {
        date_dimension: table != "postbacks",
        params: if table == "profiles_v2" {
            &["version", "update_timestamp"]
        } else {
            &[]
        },
    })
}

/// The requested fields, or the table's preset for `default` / none.
fn fields(req: &ExportReq) -> Vec<String> {
    let given: Vec<&str> = req
        .fields
        .iter()
        .map(|f| f.trim())
        .filter(|f| !f.is_empty())
        .collect();
    if given.is_empty() || given == ["default"] {
        catalog::logs_fields(&req.table)
            .into_iter()
            .filter(|f| f.in_default)
            .map(|f| f.field.to_string())
            .collect()
    } else {
        given.into_iter().map(str::to_string).collect()
    }
}

/// Flag combinations the table or the API does not take; all before any request. Returns
/// `--from`.
fn check<'a>(req: &'a ExportReq, rules: &Rules) -> Result<&'a str, AppError> {
    let table = &req.table;
    // The `push_tokens` page lists no dates, but the API answers `400 Query uses too old
    // since_date` without them (probed 2026-12-19): every table needs a window.
    let Some(from) = req.from.as_deref() else {
        return Err(
            AppError::usage(format!("`logs {table}` needs --from")).with_hint(format!(
                "appmetrica-cli-rs logs {table} --app {} --from yesterday --to yesterday -o {table}.csv",
                req.app
            )),
        );
    };
    if !rules.date_dimension && req.by == DateBy::Receive {
        return Err(AppError::usage(format!(
            "`{table}` takes no --by receive (the API has no date_dimension for it)"
        )));
    }
    for (key, _) in &req.wheres {
        if let Some((_, flag)) = RESERVED.iter().find(|(name, _)| name == key) {
            return Err(AppError::usage(format!(
                "--where {key}=…: `{key}` is a request parameter, not a field filter"
            ))
            .with_hint(format!("use {flag}")));
        }
    }
    Ok(from)
}

/// A warning per requested field or `--where` key the table's catalog does not list, and one for
/// several `--where` filters. The request still goes out.
fn warnings(req: &ExportReq, fields: &[String]) -> Vec<String> {
    let known = catalog::logs_fields(&req.table);
    // `profiles_v2` takes any profile attribute as a field.
    let any_name = known.iter().any(|f| f.field.starts_with('<'));
    let params = rules(&req.table).map_or(&[][..], |r| r.params);
    let mut names: Vec<&str> = fields.iter().map(String::as_str).collect();
    names.extend(
        req.wheres
            .iter()
            .map(|(k, _)| k.as_str())
            .filter(|k| !params.contains(k)),
    );
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for name in names {
        if any_name || seen.contains(&name) || known.iter().any(|f| f.field == name) {
            continue;
        }
        seen.push(name);
        out.push(match catalog::nearest_logs_field(&req.table, name) {
            Some(near) => format!("warning: {name} is not in the catalog; nearest: {near}"),
            None => format!("warning: {name} is not in the catalog"),
        });
    }
    out
}

/// For an HTTP 400 whose text names a requested field the catalog does not know: its nearest.
fn field_hint(status: u16, message: &str, req: &ExportReq, fields: &[String]) -> Option<String> {
    if status != 400 {
        return None;
    }
    let known = catalog::logs_fields(&req.table);
    fields
        .iter()
        .map(String::as_str)
        .chain(req.wheres.iter().map(|(k, _)| k.as_str()))
        .filter(|name| !known.iter().any(|f| f.field == *name) && message.contains(name))
        .find_map(|name| catalog::nearest_logs_field(&req.table, name))
        .map(|near| format!("nearest: {near}"))
}

/// `-o FILE` is checked before the first request: a file name in an existing directory.
pub fn check_output(out: &Output) -> Result<(), AppError> {
    let Output::File(path) = out else {
        return Ok(());
    };
    if path.is_dir() || path.file_name().is_none() {
        return Err(
            AppError::usage(format!("-o {} is not a file path", path.display()))
                .with_hint("pass a file name, e.g. -o events.csv, or -o - for stdout"),
        );
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if !parent.is_dir() {
        return Err(AppError::usage(format!(
            "-o {}: directory {} does not exist",
            path.display(),
            parent.display()
        )));
    }
    Ok(())
}

/// A resolved date window.
struct Window {
    since: String,
    until: String,
    /// The end as given and as resolved, for `cache_control` at each request.
    end: When,
    until_at: NaiveDateTime,
    /// Some date was relative, so a re-run later may resolve to another window.
    relative: bool,
}

fn window(
    client: &Client,
    req: &ExportReq,
    from: &str,
    now: DateTime<Utc>,
) -> Result<Window, AppError> {
    let to = req.to.as_deref().unwrap_or("now");
    let (start, end) = (parse_when(from, "--from")?, parse_when(to, "--to")?);
    let relative = !matches!(start, When::At(..)) || !matches!(end, When::At(..));
    let offset = if relative {
        app_offset(client, req.app)?
    } else {
        0
    };
    let (since, until) = resolve_window(from, to, offset, now)?;
    let until_at = NaiveDateTime::parse_from_str(&until, TIME_FORMAT)
        .map_err(|_| AppError::usage(format!("--to resolves to an invalid time {until}")))?;
    Ok(Window {
        end,
        until_at,
        since,
        until,
        relative,
    })
}

/// The `Cache-Control` of a request sent at `now`: `no-cache` while `--fresh` holds, else the
/// window's rule; `None` (no header) reuses the server's last file.
fn cache_header(window: &Window, no_cache: bool, now: DateTime<Utc>) -> Option<String> {
    if no_cache {
        return Some("no-cache".to_string());
    }
    cache_control(window.end, window.until_at, now)
}

/// Which server file a window may reuse. A rolling end (`now`, `today`, `0daysAgo`) or a window
/// that may not have ended in every time zone yet: a file at most 10 minutes old. A window that
/// surely ended less than 24 h ago (the server's retention): any file built after that moment,
/// as `max-age=<seconds since>`, so a file built while the window was open is never reused.
/// Older windows: no header, the server's last file.
fn cache_control(end: When, until: NaiveDateTime, now: DateTime<Utc>) -> Option<String> {
    if matches!(end, When::Today | When::Now | When::DaysAgo(0)) {
        return Some(MAX_AGE.to_string());
    }
    // Out of chrono's range (never with four-digit years): treat as not ended yet.
    let Some(ended_everywhere) = until.checked_add_signed(LATEST_ZONE_LAG) else {
        return Some(MAX_AGE.to_string());
    };
    let now = now.naive_utc();
    if now < ended_everywhere {
        Some(MAX_AGE.to_string())
    } else if ended_everywhere
        .checked_add_signed(SERVER_KEEPS)
        .is_some_and(|kept_until| now < kept_until)
    {
        Some(format!(
            "max-age={}",
            (now - ended_everywhere).num_seconds()
        ))
    } else {
        None
    }
}

/// Report-style dates (`YYYY-MM-DD`, `today`, `yesterday`, `NdaysAgo`) as app-calendar
/// `YYYY-MM-DD` days, so a Reporting request and a Logs export cover the same period. The app's
/// time zone is fetched only when a form is relative.
pub fn resolve_days(
    client: &Client,
    app: u64,
    from: &str,
    to: &str,
) -> Result<(String, String), AppError> {
    let parse = |s: &str, flag: &str| match parse_when(s, flag) {
        Ok(When::At(_, true) | When::Now) | Err(_) => Err(AppError::usage(format!(
            "{flag}: expected YYYY-MM-DD, today, yesterday or NdaysAgo"
        ))),
        other => other,
    };
    let (start, end) = (parse(from, "--from")?, parse(to, "--to")?);
    let relative = !matches!(start, When::At(..)) || !matches!(end, When::At(..));
    let offset = if relative {
        app_offset(client, app)?
    } else {
        0
    };
    let today = local_now(now(), offset)?.date();
    let day = |w: When| match w {
        When::At(dt, _) => Ok(dt.date()),
        When::Today | When::Now => Ok(today),
        When::Yesterday => Ok(today - Days::new(1)),
        When::DaysAgo(n) => today
            .checked_sub_days(Days::new(n))
            .ok_or_else(out_of_range),
    };
    let (since, until) = (day(start)?, day(end)?);
    if !in_years(since) || !in_years(until) {
        return Err(out_of_range());
    }
    if since > until {
        return Err(AppError::usage(format!(
            "empty period: --from {since} is after --to {until} (app time zone)"
        )));
    }
    Ok((since.to_string(), until.to_string()))
}

/// Dates the CLI accepts: four-digit years (a relative date may resolve outside them).
fn in_years(d: NaiveDate) -> bool {
    (1..=9999).contains(&d.year())
}

/// A date that resolves outside the years 0001–9999. Rejected values are not repeated.
fn out_of_range() -> AppError {
    AppError::usage("--from/--to resolves outside the years 0001-9999")
}

/// `now` read in a zone `offset` seconds east of UTC.
fn local_now(now: DateTime<Utc>, offset: i32) -> Result<NaiveDateTime, AppError> {
    now.naive_utc()
        .checked_add_signed(TimeDelta::seconds(offset.into()))
        .ok_or_else(|| AppError::usage(format!("the time zone offset {offset} s is out of range")))
}

/// "Now": the clock, or the test-only `APPMETRICA_TEST_NOW` (RFC 3339) for the integration tests.
fn now() -> DateTime<Utc> {
    std::env::var("APPMETRICA_TEST_NOW")
        .ok()
        .and_then(|v| DateTime::parse_from_rfc3339(&v).ok())
        .map_or_else(Utc::now, |t| t.with_timezone(&Utc))
}

/// The app's `time_zone_offset` (seconds east of UTC, per the Management API reference).
fn app_offset(client: &Client, app: u64) -> Result<i32, AppError> {
    let body = client.get_json(&mgmt::app_path(app), &[])?;
    body.pointer("/application/time_zone_offset")
        .and_then(Value::as_i64)
        .and_then(|v| i32::try_from(v).ok())
        .ok_or_else(|| {
            AppError::network(
                "unexpected response (no `application.time_zone_offset` in the app body)",
            )
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum When {
    /// An absolute value; `true` when a time was given.
    At(NaiveDateTime, bool),
    Today,
    Yesterday,
    DaysAgo(u64),
    Now,
}

fn parse_when(s: &str, flag: &str) -> Result<When, AppError> {
    let s = s.trim();
    let when = match s {
        "today" => Some(When::Today),
        "yesterday" => Some(When::Yesterday),
        "now" if flag == "--to" => Some(When::Now),
        _ => {
            if let Some(n) = s.strip_suffix("daysAgo") {
                n.parse().ok().map(When::DaysAgo)
            } else if let Ok(date) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
                Some(When::At(date.and_time(NaiveTime::MIN), false))
            } else {
                NaiveDateTime::parse_from_str(s, TIME_FORMAT)
                    .ok()
                    .map(|dt| When::At(dt, true))
            }
        }
    };
    // Four-digit years only: chrono also reads `+262142-12-01`, at the edge of its range.
    let when = when.filter(|w| !matches!(w, When::At(dt, _) if !(1..=9999).contains(&dt.year())));
    when.ok_or_else(|| {
        let now = if flag == "--to" { ", now" } else { "" };
        AppError::usage(format!(
            "{flag}: expected YYYY-MM-DD, \"YYYY-MM-DD HH:MM:SS\", today, yesterday, NdaysAgo{now}"
        ))
        .with_hint("appmetrica-cli-rs guide logs")
    })
}

/// The `(date_since, date_until)` sent to the Logs API, in the app's time zone (`tz_offset_secs`
/// east of UTC). A date alone spans the whole day; a date and time is sent as given; `today`,
/// `yesterday` and `NdaysAgo` are days of the app's calendar. An end of `now` or `today` is the
/// app-local `now` rounded down to 10 minutes, so a re-run within those minutes asks for the
/// same window (and the server's file is reused).
pub fn resolve_window(
    from: &str,
    to: &str,
    tz_offset_secs: i32,
    now: DateTime<Utc>,
) -> Result<(String, String), AppError> {
    let local = local_now(now, tz_offset_secs)?;
    let today = local.date();
    let day = |n: u64| {
        today
            .checked_sub_days(Days::new(n))
            .ok_or_else(out_of_range)
    };
    let end_of = |d: NaiveDate| {
        d.and_hms_opt(23, 59, 59)
            .unwrap_or(d.and_time(NaiveTime::MIN))
    };
    let floor = local
        .with_minute(local.minute() / 10 * 10)
        .and_then(|t| t.with_second(0))
        .and_then(|t| t.with_nanosecond(0))
        .unwrap_or(local);
    let start = parse_when(from, "--from")?;
    let since = match start {
        When::At(dt, _) => dt,
        When::Today => today.and_time(NaiveTime::MIN),
        When::Yesterday => day(1)?.and_time(NaiveTime::MIN),
        When::DaysAgo(n) => day(n)?.and_time(NaiveTime::MIN),
        When::Now => return Err(AppError::usage("--from cannot be now")),
    };
    let end = parse_when(to, "--to")?;
    let until = match end {
        When::At(dt, true) => dt,
        When::At(dt, false) => end_of(dt.date()),
        When::Today | When::Now | When::DaysAgo(0) => floor,
        When::Yesterday => end_of(day(1)?),
        When::DaysAgo(n) => end_of(day(n)?),
    };
    if !in_years(since.date()) || !in_years(until.date()) {
        return Err(out_of_range());
    }
    let (at_since, at_until) = (since, until);
    let (since, until) = (
        since.format(TIME_FORMAT).to_string(),
        until.format(TIME_FORMAT).to_string(),
    );
    if at_since > at_until {
        return Err(AppError::usage(format!(
            "empty window: --from resolves to {since}, after --to {until} (app time zone)"
        )));
    }
    // A rounded end equal to the start is one instant.
    if at_since == at_until && matches!(end, When::Today | When::Now | When::DaysAgo(0)) {
        if matches!(start, When::Today | When::DaysAgo(0)) {
            return Err(AppError::usage(format!(
                "empty window: the day started less than 10 minutes ago ({since}, app time zone)"
            ))
            .with_hint("use --from yesterday"));
        }
        return Err(AppError::usage(format!(
            "empty window: --from {since} equals the end (now, rounded down to 10 minutes, app time zone)"
        ))
        .with_hint("use an earlier --from"));
    }
    Ok((since, until))
}

/// The longest `--wait`: the server keeps a prepared file for 24 h anyway.
const MAX_WAIT: Duration = Duration::from_secs(24 * 3600);

/// `--wait`: `90s`, `30m`, `2h` or plain seconds, at most 24h.
pub fn parse_wait(s: &str) -> Result<Duration, String> {
    let s = s.trim();
    let (number, unit) = match s.char_indices().last() {
        Some((i, c)) if c.is_ascii_alphabetic() => (&s[..i], c),
        _ => (s, 's'),
    };
    let scale = match unit {
        's' => 1,
        'm' => 60,
        'h' => 3600,
        _ => 0,
    };
    match number.parse::<u64>() {
        Ok(n) if scale > 0 => n
            .checked_mul(scale)
            .map(Duration::from_secs)
            .filter(|d| *d <= MAX_WAIT)
            .ok_or_else(|| "too long (at most 24h)".to_string()),
        _ => Err("expected e.g. 90s, 30m, 2h or seconds".to_string()),
    }
}

/// Streams `body` into `out` and counts rows on the way, in flat memory. A file is written as
/// `<FILE>.<pid>-<nanos>-<seq>.part` (created new, never someone else's file) and renamed over `<FILE>` only
/// when complete; on an error before the rename the `.part` is removed and an existing `<FILE>`
/// stays untouched; when only the rename fails, the complete `.part` is kept and named. Every
/// error here exits 7: a cut body without a hint, a local write failure with one. Stdout gets
/// the body only after it passed every check, staged in a private temp `.part` meanwhile; a
/// closed pipe then ends the copy quietly (`closed_early`).
pub fn write_stream(body: &mut dyn Read, out: &Output, count: Count) -> Result<Written, AppError> {
    match out {
        Output::Stdout => {
            // Staged in a private temp file: a body the checks reject may carry anything (a
            // token too), so nothing reaches stdout until the whole body has passed them.
            let part = part_path(&std::env::temp_dir().join("appmetrica-cli-rs-stdout"));
            let file = private_file(&part).map_err(|e| write_error(&part, &e))?;
            let _guard = PartGuard(Some(part.clone()));
            let mut sink = BufWriter::new(file);
            let written = tee_count(body, &mut sink, count).map_err(|f| f.error(&part))?;
            let mut file = sink
                .into_inner()
                .map_err(|e| write_error(&part, e.error()))?;
            file.seek(SeekFrom::Start(0))
                .map_err(|e| write_error(&part, &e))?;
            let stdout = io::stdout();
            let mut out = stdout.lock();
            match io::copy(&mut file, &mut out).and_then(|_| out.flush()) {
                Ok(()) => Ok(written),
                // The reader closed the pipe: a normal end, counts cover nothing certain.
                Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(Written {
                    bytes: 0,
                    rows: 0,
                    closed_early: true,
                }),
                Err(e) => Err(write_error(Path::new("stdout"), &e)),
            }
        }
        Output::File(path) => {
            let part = part_path(path);
            let file = File::options()
                .write(true)
                .create_new(true)
                .open(&part)
                .map_err(|e| write_error(&part, &e))?;
            let mut guard = PartGuard(Some(part.clone()));
            let mut sink = BufWriter::new(file);
            let written = tee_count(body, &mut sink, count).map_err(|f| f.error(&part))?;
            let file = sink
                .into_inner()
                .map_err(|e| write_error(&part, e.error()))?;
            file.sync_all().map_err(|e| write_error(&part, &e))?;
            drop(file);
            guard.0 = None;
            fs::rename(&part, path).map_err(|e| rename_error(path, &part, &e))?;
            Ok(written)
        }
    }
}

/// A new file only this user can read (the staged export holds the app's rows).
fn private_file(path: &Path) -> io::Result<File> {
    let mut options = File::options();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// A name no earlier or concurrent run uses (the pid alone repeats, e.g. PID 1 in a container).
fn part_path(path: &Path) -> PathBuf {
    static SEQ: AtomicU32 = AtomicU32::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let mut name = path.as_os_str().to_owned();
    name.push(format!(
        ".{}-{nanos}-{}.part",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    PathBuf::from(name)
}

/// Removes the `.part` file unless the write completed.
struct PartGuard(Option<PathBuf>);

impl Drop for PartGuard {
    fn drop(&mut self) {
        if let Some(part) = &self.0 {
            let _ = fs::remove_file(part);
        }
    }
}

/// A local write failure after the request was answered: a re-run once the cause is fixed.
pub fn write_error(path: &Path, e: &io::Error) -> AppError {
    AppError::network(format!("cannot write {}: {}", path.display(), e.kind()))
        .with_hint("free disk space or choose another output path, then run the command again")
        .with_local_write(e.kind())
}

/// The final rename failed: the complete download stays as `part`.
pub fn rename_error(path: &Path, part: &Path, e: &io::Error) -> AppError {
    AppError::network(format!(
        "cannot replace {}: {}; the complete export is kept as {}",
        path.display(),
        e.kind(),
        part.display()
    ))
    .with_hint(format!(
        "close {} or pick another name, then rename the .part file",
        path.display()
    ))
    .with_local_write(e.kind())
}

enum Fail {
    Read(io::Error),
    Write(io::Error),
    /// The body is not the expected JSON.
    Shape(String),
}

impl Fail {
    fn error(self, path: &Path) -> AppError {
        match self {
            Fail::Read(e) => AppError::network(format!("the export body was cut: {e}")),
            Fail::Write(e) => write_error(path, &e),
            Fail::Shape(e) => AppError::network(format!("unexpected response ({e})")),
        }
    }
}

/// Passes every byte read from `inner` on to `out` and counts them; remembers a write failure.
struct Tee<'a> {
    inner: &'a mut dyn Read,
    out: &'a mut dyn Write,
    bytes: u64,
    write_error: Option<io::Error>,
}

impl Read for Tee<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        if let Err(e) = self.out.write_all(&buf[..n]) {
            let kind = e.kind();
            self.write_error = Some(e);
            return Err(io::Error::new(kind, "output write failed"));
        }
        self.bytes += n as u64;
        Ok(n)
    }
}

fn tee_count(body: &mut dyn Read, out: &mut dyn Write, count: Count) -> Result<Written, Fail> {
    let mut tee = Tee {
        inner: body,
        out,
        bytes: 0,
        write_error: None,
    };
    let counted = match count {
        Count::Nothing => Ok(0),
        Count::CsvRows(fields) => {
            let mut reader = csv::ReaderBuilder::new()
                .flexible(true)
                .from_reader(&mut tee);
            let csv_fail = |e: csv::Error| match e.into_kind() {
                csv::ErrorKind::Io(e) => Fail::Read(e),
                other => Fail::Shape(format!("the export is not CSV: {other:?}")),
            };
            match reader.byte_headers().cloned().map_err(csv_fail) {
                Err(fail) => Err(fail),
                // The header itself is not quoted: a page may carry anything.
                Ok(header) if !header_matches(&header, fields) => Err(Fail::Shape(
                    "the CSV header does not match the requested fields".to_string(),
                )),
                Ok(_) => {
                    let mut record = csv::ByteRecord::new();
                    let mut rows = 0;
                    loop {
                        match reader.read_byte_record(&mut record) {
                            Ok(true) => rows += 1,
                            Ok(false) => break Ok(rows),
                            Err(e) => break Err(csv_fail(e)),
                        }
                    }
                }
            }
        }
        Count::JsonRows => {
            let mut de = serde_json::Deserializer::from_reader(BufReader::new(&mut tee));
            JsonRows::deserialize(&mut de)
                .and_then(|rows| de.end().map(|()| rows.0))
                .map_err(|e| match e.io_error_kind() {
                    Some(kind) => Fail::Read(io::Error::new(kind, e.to_string())),
                    None => Fail::Shape(format!("the export is not the expected JSON: {e}")),
                })
        }
    };
    let rows = match counted {
        Ok(rows) => io::copy(&mut tee, &mut io::sink())
            .map(|_| rows)
            .map_err(Fail::Read),
        Err(fail) => Err(fail),
    };
    // A failed write surfaces as a read error of the tee; report it as what it is.
    if let Some(e) = tee.write_error.take() {
        return Err(Fail::Write(e));
    }
    rows.map(|rows| Written {
        bytes: tee.bytes,
        rows,
        closed_early: false,
    })
}

/// A CSV header names exactly `fields`, in any order (a UTF-8 BOM may precede it).
fn header_matches(header: &csv::ByteRecord, fields: &[&str]) -> bool {
    if header.len() != fields.len() {
        return false;
    }
    // As multisets: each header cell takes one requested field, so a repeated column cannot
    // stand in for a missing one.
    let mut left: Vec<&[u8]> = fields.iter().map(|f| f.as_bytes()).collect();
    header.iter().enumerate().all(|(i, cell)| {
        let cell = if i == 0 {
            cell.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(cell)
        } else {
            cell
        };
        match left.iter().position(|f| *f == cell) {
            Some(at) => {
                left.swap_remove(at);
                true
            }
            None => false,
        }
    })
}

/// Rows of a JSON export: the elements of the top-level `data` array (or of a top-level array),
/// each skipped as `IgnoredAny`, so memory stays flat.
struct JsonRows(u64);

impl<'de> Deserialize<'de> for JsonRows {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Top;
        impl<'de> Visitor<'de> for Top {
            type Value = JsonRows;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an object with a `data` array")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<JsonRows, A::Error> {
                let mut rows = None;
                while let Some(key) = map.next_key::<String>()? {
                    if key == "data" {
                        rows = Some(map.next_value::<RowList>()?.0);
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                // An object without rows (e.g. only a message) is not an export.
                rows.map(JsonRows)
                    .ok_or_else(|| serde::de::Error::custom("no `data` array"))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<JsonRows, A::Error> {
                RowList::count(seq).map(|n| JsonRows(n.0))
            }
        }
        d.deserialize_any(Top)
    }
}

struct RowList(u64);

impl RowList {
    fn count<'de, A: SeqAccess<'de>>(mut seq: A) -> Result<RowList, A::Error> {
        let mut n = 0;
        while seq.next_element::<IgnoredAny>()?.is_some() {
            n += 1;
        }
        Ok(RowList(n))
    }
}

impl<'de> Deserialize<'de> for RowList {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Rows;
        impl<'de> Visitor<'de> for Rows {
            type Value = RowList;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an array of rows")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<RowList, A::Error> {
                RowList::count(seq)
            }
        }
        d.deserialize_seq(Rows)
    }
}

/// The header and first `n` rows of a CSV export as a table; cells longer than 200 chars are cut
/// (ending in `…`).
pub fn head(path: &Path, n: usize) -> Result<Table, AppError> {
    let read_error =
        |e: csv::Error| AppError::usage(format!("cannot read {}: {e}", path.display()));
    let mut reader = csv::ReaderBuilder::new()
        .flexible(true)
        .from_path(path)
        .map_err(read_error)?;
    let cell = |bytes: &[u8]| {
        let text = String::from_utf8_lossy(bytes);
        if text.chars().count() > HEAD_CELL_CHARS {
            let cut: String = text.chars().take(HEAD_CELL_CHARS - 1).collect();
            cut + "…"
        } else {
            text.into_owned()
        }
    };
    let columns = reader
        .byte_headers()
        .map_err(read_error)?
        .iter()
        .map(cell)
        .collect();
    let mut rows = Vec::new();
    for record in reader.byte_records().take(n) {
        rows.push(
            record
                .map_err(read_error)?
                .iter()
                .map(|c| Cell::Str(cell(c)))
                .collect(),
        );
    }
    Ok(Table {
        columns,
        rows,
        ..Table::default()
    })
}

fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    fn window(from: &str, to: &str, offset: i32, now: &str) -> (String, String) {
        resolve_window(from, to, offset, utc(now)).unwrap()
    }

    fn pair(a: &str, b: &str) -> (String, String) {
        (a.to_string(), b.to_string())
    }

    #[test]
    fn resolve_window_rounds_now_to_10_min() {
        assert_eq!(
            window("today", "now", 0, "2026-12-19T12:37:15Z"),
            pair("2026-12-19 00:00:00", "2026-12-19 12:30:00")
        );
        assert_eq!(
            window("today", "today", 0, "2026-12-19T12:30:00Z"),
            pair("2026-12-19 00:00:00", "2026-12-19 12:30:00")
        );
    }

    #[test]
    fn resolve_window_absolute_forms() {
        assert_eq!(
            window("2026-12-01", "2026-12-07", 10_800, "2026-12-19T12:00:00Z"),
            pair("2026-12-01 00:00:00", "2026-12-07 23:59:59")
        );
        assert_eq!(
            window(
                "2026-12-01 06:00:00",
                "2026-12-01 07:15:30",
                0,
                "2026-12-19T12:00:00Z"
            ),
            pair("2026-12-01 06:00:00", "2026-12-01 07:15:30")
        );
    }

    #[test]
    fn resolve_window_relative_with_offset() {
        // UTC 22:37 is 01:37 on the next day at +03:00: the app's calendar decides.
        assert_eq!(
            window("2daysAgo", "now", 10_800, "2026-12-19T22:37:15Z"),
            pair("2026-12-18 00:00:00", "2026-12-20 01:30:00")
        );
        assert_eq!(
            window("yesterday", "yesterday", 10_800, "2026-12-19T22:37:15Z"),
            pair("2026-12-19 00:00:00", "2026-12-19 23:59:59")
        );
        // UTC 03:05 is 22:05 the day before at -05:00.
        assert_eq!(
            window("today", "now", -18_000, "2026-12-19T03:05:59Z"),
            pair("2026-12-18 00:00:00", "2026-12-18 22:00:00")
        );
        assert_eq!(
            window("1daysAgo", "1daysAgo", -18_000, "2026-12-19T03:05:59Z"),
            pair("2026-12-17 00:00:00", "2026-12-17 23:59:59")
        );
    }

    #[test]
    fn resolve_window_zero_days_ago_is_today() {
        assert_eq!(
            window("0daysAgo", "0daysAgo", 0, "2026-12-19T12:37:15Z"),
            pair("2026-12-19 00:00:00", "2026-12-19 12:30:00")
        );
        // The first 10 minutes of the app's day give an empty rolling window.
        let err = resolve_window("today", "now", 0, utc("2026-12-19T00:09:59Z")).unwrap_err();
        assert_eq!(err.hint.as_deref(), Some("use --from yesterday"));
        // An absolute start equal to the rounded end gets the neutral message.
        let err = resolve_window("2026-12-19 12:30:00", "now", 0, utc("2026-12-19T12:37:00Z"))
            .unwrap_err();
        assert_eq!(err.hint.as_deref(), Some("use an earlier --from"));
        assert!(err.message.contains("equals the end"), "{}", err.message);
        assert!(resolve_window("today", "now", 0, utc("2026-12-19T00:10:00Z")).is_ok());
    }

    #[test]
    fn resolve_window_rejects_bad_input() {
        let now = utc("2026-12-19T00:05:00Z");
        let err = |from: &str, to: &str| resolve_window(from, to, 0, now).unwrap_err();
        assert_eq!(err("now", "now").kind, ErrorKind::Usage);
        // The flag is named; the rejected value is not repeated.
        let bad = err("2026-13-01", "now").message;
        assert!(bad.starts_with("--from: expected"), "{bad}");
        assert!(!bad.contains("2026-13-01"), "{bad}");
        assert!(err("today", "soon").message.contains("NdaysAgo, now"));
        // A start inside the current 10 minutes is after the rounded end.
        assert!(
            err("2026-12-19 00:01:00", "now")
                .message
                .starts_with("empty window")
        );
        assert_eq!(err("99999999999daysAgo", "now").kind, ErrorKind::Usage);
        // Relative dates that resolve before year 1, in either order.
        for (from, to) in [
            ("800000daysAgo", "900000daysAgo"),
            ("900000daysAgo", "800000daysAgo"),
        ] {
            assert!(
                err(from, to).message.contains("years 0001-9999"),
                "{from} {to}"
            );
        }
    }

    #[test]
    fn wait_parses_units() {
        assert_eq!(parse_wait("90s"), Ok(Duration::from_secs(90)));
        assert_eq!(parse_wait("30m"), Ok(Duration::from_secs(1800)));
        assert_eq!(parse_wait("2h"), Ok(Duration::from_secs(7200)));
        assert_eq!(parse_wait("45"), Ok(Duration::from_secs(45)));
        assert_eq!(parse_wait("0"), Ok(Duration::ZERO));
        assert_eq!(parse_wait("24h"), Ok(Duration::from_secs(86_400)));
        for long in ["86401", "1441m", "25h", "18446744073709551615"] {
            assert!(
                parse_wait(long).unwrap_err().contains("at most 24h"),
                "{long}"
            );
        }
        for bad in ["", "s", "1d", "-5s", "1.5m", "m30"] {
            assert!(parse_wait(bad).is_err(), "{bad}");
        }
    }

    fn count(body: &[u8], count: Count) -> Result<Written, Fail> {
        let mut out = Vec::new();
        let written = tee_count(&mut &body[..], &mut out, count)?;
        assert_eq!(out, body, "the output is the body, byte for byte");
        Ok(written)
    }

    fn rows(body: &[u8], kind: Count) -> u64 {
        let written = count(body, kind).ok().unwrap();
        assert_eq!(written.bytes, body.len() as u64);
        written.rows
    }

    #[test]
    fn csv_rows_count_quoted_newlines_once() {
        let body = b"a,b\n1,\"x\ny \"\"q\"\"\"\n2,z\n3,\n";
        let ab = Count::CsvRows(&["a", "b"]);
        assert_eq!(rows(body, ab), 3);
        assert_eq!(rows(b"b,a\n", ab), 0);
        assert_eq!(rows(b"\xEF\xBB\xBFa,b\n", ab), 0);
        // No header, another field, a missing or an extra one: not the requested export.
        for bad in [
            &b""[..],
            b"a,c\n",
            b"a\n",
            b"a,b,c\n",
            b"{\"message\":\"x\"}",
        ] {
            assert!(matches!(count(bad, ab), Err(Fail::Shape(_))), "{bad:?}");
        }
    }

    #[test]
    fn json_rows_counted_streaming() {
        let body = br#"{"meta":{"x":[1,2]},"data":[{"a":"[{]}\"","b":1},{"a":null},[]],"tail":1}"#;
        assert_eq!(rows(body, Count::JsonRows), 3);
        assert_eq!(rows(br#"{"data":[]}"#, Count::JsonRows), 0);
        assert_eq!(rows(br#"[{"a":1},{"a":2}]"#, Count::JsonRows), 2);
        assert!(matches!(
            count(br#"{"data":[{"a":1}"#, Count::JsonRows),
            Err(Fail::Shape(_))
        ));
        assert!(matches!(
            count(br#"{"data":{}}"#, Count::JsonRows),
            Err(Fail::Shape(_))
        ));
        assert_eq!(rows(b"anything", Count::Nothing), 0);
    }

    #[test]
    fn write_failure_is_reported_as_write() {
        struct Full;
        impl Write for Full {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::Error::new(io::ErrorKind::StorageFull, "full"))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let result = tee_count(
            &mut &b"a,b\n1,2\n"[..],
            &mut Full,
            Count::CsvRows(&["a", "b"]),
        );
        assert!(matches!(result, Err(Fail::Write(_))));
    }

    #[test]
    fn file_write_is_atomic() {
        let dir = tempfile::TempDir::new().unwrap();
        let target = dir.path().join("out.csv");
        fs::write(&target, "old").unwrap();
        let out = Output::File(target.clone());

        struct Cut<'a>(&'a [u8]);
        impl Read for Cut<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                if self.0.is_empty() {
                    return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "closed"));
                }
                let n = self.0.len().min(buf.len()).min(4);
                buf[..n].copy_from_slice(&self.0[..n]);
                self.0 = &self.0[n..];
                Ok(n)
            }
        }
        let err =
            write_stream(&mut Cut(b"a,b\n1,2\n"), &out, Count::CsvRows(&["a", "b"])).unwrap_err();
        assert_eq!(err.kind, ErrorKind::Network);
        assert_eq!(fs::read_to_string(&target).unwrap(), "old");
        assert_eq!(parts(dir.path()), 0);

        let written =
            write_stream(&mut &b"a,b\n1,2\n"[..], &out, Count::CsvRows(&["a", "b"])).unwrap();
        assert_eq!((written.bytes, written.rows), (8, 1));
        assert_eq!(fs::read_to_string(&target).unwrap(), "a,b\n1,2\n");
        assert_eq!(parts(dir.path()), 0);
    }

    fn parts(dir: &Path) -> usize {
        fs::read_dir(dir)
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .ends_with(".part")
            })
            .count()
    }

    #[test]
    fn part_names_are_unique_per_call() {
        let target = Path::new("e.csv");
        let (a, b) = (part_path(target), part_path(target));
        assert_ne!(a, b);
        assert!(
            a.to_string_lossy()
                .starts_with(&format!("e.csv.{}-", std::process::id()))
        );
        assert!(a.to_string_lossy().ends_with(".part"));
    }

    #[test]
    fn cache_header_grows_per_request() {
        let until_at = NaiveDateTime::parse_from_str("2026-12-18 23:59:59", TIME_FORMAT).unwrap();
        let w = Window {
            since: "2026-12-18 00:00:00".into(),
            until: "2026-12-18 23:59:59".into(),
            end: When::Yesterday,
            until_at,
            relative: true,
        };
        let t0 = utc("2026-12-19T12:00:00Z");
        let at = |secs: i64| cache_header(&w, false, t0 + TimeDelta::seconds(secs));
        // A daily run just after the window ended everywhere: a file built during the run's
        // own polls is accepted because the allowed age grows with each request.
        assert_eq!(at(0).as_deref(), Some("max-age=1"));
        assert_eq!(at(5).as_deref(), Some("max-age=6"));
        assert_eq!(at(35).as_deref(), Some("max-age=36"));
        assert_eq!(cache_header(&w, true, t0).as_deref(), Some("no-cache"));
    }

    #[test]
    fn cache_control_by_window_end() {
        let until = |s: &str| NaiveDateTime::parse_from_str(s, TIME_FORMAT).unwrap();
        let day_end = until("2026-12-18 23:59:59");
        let at = When::At(day_end, false);
        let cc = |now: &str| cache_control(at, day_end, utc(now));
        // Not ended everywhere yet (until + 12 h = 2026-12-19 11:59:59 UTC).
        assert_eq!(cc("2026-12-19T11:00:00Z").as_deref(), Some("max-age=600"));
        // The reviewer's case: next day 16:00, a file built before the window ended (e.g. the
        // previous day at 15:00) is older than 4 h 1 s and is not taken.
        assert_eq!(cc("2026-12-19T16:00:00Z").as_deref(), Some("max-age=14401"));
        assert_eq!(cc("2026-12-20T11:59:58Z").as_deref(), Some("max-age=86399"));
        // Beyond the server's 24 h retention every file was built after the end.
        assert_eq!(cc("2026-12-20T12:00:00Z"), None);
        // Rolling forms always ask for a recent file.
        for end in [When::Today, When::Now, When::DaysAgo(0)] {
            assert_eq!(
                cache_control(end, day_end, utc("2027-01-30T00:00:00Z")).as_deref(),
                Some("max-age=600")
            );
        }
    }

    #[test]
    fn failed_rename_keeps_the_complete_part() {
        let dir = tempfile::TempDir::new().unwrap();
        // A non-empty directory cannot be replaced by a file on any platform.
        let target = dir.path().join("taken");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("inside"), "x").unwrap();
        let err = write_stream(
            &mut &b"a,b\n1,2\n"[..],
            &Output::File(target.clone()),
            Count::CsvRows(&["a", "b"]),
        )
        .unwrap_err();
        assert_eq!(err.kind, ErrorKind::Network);
        assert_eq!(parts(dir.path()), 1);
        let part = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| p.to_string_lossy().ends_with(".part"))
            .unwrap();
        assert!(
            err.message.contains(&part.display().to_string()),
            "{}",
            err.message
        );
        assert_eq!(fs::read_to_string(&part).unwrap(), "a,b\n1,2\n");
        assert!(err.hint.unwrap().contains("rename the .part file"));
    }

    #[test]
    fn local_write_errors_exit_7_with_a_hint() {
        let err = write_error(
            Path::new("x.csv"),
            &io::Error::from(io::ErrorKind::StorageFull),
        );
        assert_eq!(err.kind.exit_code(), 7);
        assert!(
            err.hint
                .unwrap()
                .starts_with("free disk space or choose another output path")
        );
    }

    #[test]
    fn output_checked_before_requests() {
        let dir = tempfile::TempDir::new().unwrap();
        let file = |p: PathBuf| check_output(&Output::File(p));
        assert!(file(dir.path().join("a.csv")).is_ok());
        assert!(file(PathBuf::from("a.csv")).is_ok());
        assert!(check_output(&Output::Stdout).is_ok());
        assert!(file(dir.path().to_path_buf()).is_err());
        assert!(file(dir.path().join("missing").join("a.csv")).is_err());
        assert!(file(PathBuf::from("")).is_err());
    }

    #[test]
    fn summary_has_all_facts() {
        let result = ExportResult {
            path: Some(PathBuf::from("events.csv")),
            rows: 3,
            bytes: 1536,
            prepared_in: Duration::from_secs(15),
            shards_unavailable: None,
            window: pair("2026-12-01 00:00:00", "2026-12-01 23:59:59"),
            closed_early: false,
        };
        assert_eq!(
            result.summary(),
            "events.csv · rows 3 · 1.5 KB · prepared in 15s · shards unavailable: none · \
             times are app time zone, window 2026-12-01 00:00:00 .. 2026-12-01 23:59:59"
        );
        assert_eq!(human_size(10), "10 B");
        assert_eq!(human_size(5 * 1024 * 1024 * 1024), "5.0 GB");
    }

    fn req(table: &str) -> ExportReq {
        ExportReq {
            app: 1_234_567,
            table: table.to_string(),
            fields: vec!["default".to_string()],
            limit: None,
            from: Some("2026-12-01".to_string()),
            to: None,
            by: DateBy::Create,
            wheres: vec![],
            format: Format::Csv,
            allow_partial: false,
            fresh: false,
            wait: Duration::from_secs(90),
        }
    }

    #[test]
    fn per_table_params() {
        let checked = |r: &ExportReq| check(r, &rules(&r.table).unwrap()).map(|_| ());
        assert!(checked(&req("events")).is_ok());
        // Every table needs a window, push_tokens too (live, unlike its reference page).
        assert!(checked(&req("push_tokens")).is_ok());
        assert!(
            checked(&ExportReq {
                from: None,
                ..req("push_tokens")
            })
            .is_err()
        );
        assert!(
            checked(&ExportReq {
                from: None,
                ..req("events")
            })
            .is_err()
        );
        // postbacks has no date_dimension.
        let by_receive = |t: &str| ExportReq {
            by: DateBy::Receive,
            ..req(t)
        };
        assert!(checked(&by_receive("events")).is_ok());
        assert!(checked(&by_receive("postbacks")).is_err());
        assert!(rules("no_such_table").is_err());
    }

    #[test]
    fn fields_default_preset_and_warnings() {
        let preset = fields(&req("events"));
        assert!(preset.contains(&"appmetrica_device_id".to_string()));
        assert!(!preset.iter().any(|f| f == "google_aid" || f == "ios_ifa"));
        let profiles = ExportReq {
            fields: vec!["my_attribute".to_string()],
            wheres: vec![("version".to_string(), "2".to_string())],
            ..req("profiles_v2")
        };
        assert!(warnings(&profiles, &fields(&profiles)).is_empty());
        let events = ExportReq {
            fields: vec!["event_nme".to_string(), "event_nme".to_string()],
            wheres: vec![("version".to_string(), "2".to_string())],
            ..req("events")
        };
        assert_eq!(
            warnings(&events, &fields(&events)),
            [
                "warning: event_nme is not in the catalog; nearest: event_name",
                "warning: version is not in the catalog",
            ]
        );
    }
}
