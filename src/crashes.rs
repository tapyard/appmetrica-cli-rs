//! `crashes`: crash groups from the Reporting API joined with sample stacks from one Logs
//! `crashes` export (downloaded to a temp file that is always removed).

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use clap::Args;
use serde_json::{Value, json};

use crate::cli::{PageArgs, QueryArgs};
use crate::client::Client;
use crate::error::AppError;
use crate::logs::{self, DateBy, ExportReq, Format, Output};
use crate::output::{self, Cell, Mode, Table};
use crate::report;

/// The crash group dimension; its rows carry the group `id` and `name`.
const GROUP_DIM: &str = "ym:cr:crashGroup";
const METRICS: [&str; 2] = ["ym:cr:crashes", "ym:cr:crashDevices"];
const FIELDS: [&str; 8] = [
    "crash_group_id",
    "crash_name",
    "crash",
    "os_name",
    "app_version_name",
    "app_build_number",
    "crash_datetime",
    "crash_id",
];

#[derive(Args, Debug, Clone)]
pub struct CrashArgs {
    /// First day: YYYY-MM-DD, today, yesterday or NdaysAgo (app time zone)
    #[arg(long, default_value = "7daysAgo", value_name = "DATE")]
    pub from: String,
    /// Last day: the same forms
    #[arg(long, default_value = "yesterday", value_name = "DATE")]
    pub to: String,
    /// Operating system, e.g. ios or android (case-insensitive)
    #[arg(long, value_name = "OS")]
    pub os: Option<String>,
    /// App version, e.g. 2.4.0
    #[arg(long, value_name = "VERSION")]
    pub version: Option<String>,
    /// Build number, e.g. 240
    #[arg(long, value_name = "BUILD")]
    pub build: Option<String>,
    /// Most crash groups, by crash count
    #[arg(long, default_value_t = 5, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    pub groups: u32,
    /// Most samples per group (the latest)
    #[arg(long, default_value_t = 3, value_name = "N")]
    pub limit: usize,
    /// Keep samples whose crash name or stack contains TEXT (case-insensitive)
    #[arg(long = "match", value_name = "TEXT")]
    pub matches: Option<String>,
    /// Lines of the crashing thread to show per sample
    #[arg(long, default_value_t = 40, value_name = "N", value_parser = clap::value_parser!(u64).range(1..))]
    pub stack_lines: u64,
    /// How long to poll while the server prepares the Logs export: 90s, 30m, 2h or seconds
    #[arg(long, value_name = "TIME", default_value = "90s", value_parser = logs::parse_wait)]
    pub wait: Duration,
    /// Make the server build a new Logs export instead of reusing one
    #[arg(long)]
    pub fresh: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct Group {
    /// The group id as text; `None` when the report gives none (then the name joins).
    id: Option<String>,
    name: String,
    crashes: Value,
    devices: Value,
    samples: Vec<Sample>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Sample {
    os: String,
    version: String,
    build: String,
    datetime: String,
    stack: String,
}

/// Runs the report and the export, then writes the groups and samples to `out`.
pub fn run(
    client: &Client,
    app: u64,
    args: &CrashArgs,
    json_out: bool,
    progress: bool,
    out: &mut Vec<u8>,
) -> Result<(), AppError> {
    let body = client.get_reporting_json(report::DATA_PATH, &report_query(app, args))?;
    let mut groups = parse_groups(&body)?;
    let temp = TempFile::new();
    let req = ExportReq {
        app,
        table: "crashes".to_string(),
        fields: FIELDS.iter().map(|f| f.to_string()).collect(),
        limit: None,
        from: Some(args.from.clone()),
        to: Some(args.to.clone()),
        by: DateBy::Create,
        wheres: server_where(args).into_iter().collect(),
        format: Format::Csv,
        allow_partial: false,
        fresh: args.fresh,
        wait: args.wait,
    };
    logs::export(client, &req, Output::File(temp.0.clone()), progress)?;
    attach_samples(&temp.0, &mut groups, args)?;
    drop(temp);
    let lines = usize::try_from(args.stack_lines).unwrap_or(usize::MAX);
    let written = if json_out {
        render_json(&groups, lines, out)
    } else {
        render_tsv(&groups, lines, out)
    };
    written.map_err(|e| AppError::usage(format!("cannot write output: {}", e.kind())))
}

/// `/stat/v1/data` for the top groups, with `--os`/`--version`/`--build` as report filters.
fn report_query(app: u64, args: &CrashArgs) -> Vec<(&'static str, String)> {
    let quote = |v: &str| format!("'{}'", v.replace('\\', "\\\\").replace('\'', "\\'"));
    let filters: Vec<String> = [
        (
            "ym:cr:operatingSystemInfo",
            args.os.as_deref().map(str::to_lowercase),
        ),
        ("ym:cr:appVersion", args.version.clone()),
        ("ym:cr:buildNumber", args.build.clone()),
    ]
    .into_iter()
    .filter_map(|(id, v)| v.map(|v| format!("{id}=={}", quote(&v))))
    .collect();
    let query = QueryArgs {
        metrics: METRICS.iter().map(|m| m.to_string()).collect(),
        dimensions: vec![GROUP_DIM.to_string()],
        filters: (!filters.is_empty()).then(|| filters.join(" AND ")),
        from: args.from.clone(),
        to: args.to.clone(),
        accuracy: Some("full".to_string()),
        timezone: None,
        include_undefined: false,
        lang: None,
    };
    let page = PageArgs {
        sort: Some(format!("-{}", METRICS[0])),
        limit: args.groups,
        offset: None,
    };
    report::query(app, &query, Some(&page))
}

/// The one server-side Logs filter: the most selective of build, version, os.
fn server_where(args: &CrashArgs) -> Option<(String, String)> {
    [
        ("app_build_number", &args.build),
        ("app_version_name", &args.version),
        ("os_name", &args.os),
    ]
    .into_iter()
    .find_map(|(field, v)| v.clone().map(|v| (field.to_string(), v)))
}

fn parse_groups(body: &Value) -> Result<Vec<Group>, AppError> {
    let unexpected = |what: &str| AppError::network(format!("unexpected response ({what})"));
    let rows = body
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| unexpected("no `data` array in the body"))?;
    rows.iter()
        .map(|row| {
            let dim = row
                .get("dimensions")
                .and_then(|d| d.get(0))
                .ok_or_else(|| unexpected("a row has no crash group"))?;
            let metrics = row
                .get("metrics")
                .and_then(Value::as_array)
                .filter(|m| m.len() == METRICS.len())
                .ok_or_else(|| unexpected("a row's `metrics` does not match the request"))?;
            let text = |v: &Value| match v {
                Value::Null => None,
                Value::String(s) => Some(s.clone()),
                other => Some(other.to_string()),
            };
            let id = text(&dim["id"]);
            Ok(Group {
                name: text(&dim["name"])
                    .or_else(|| id.clone())
                    .unwrap_or_default(),
                id,
                crashes: metrics[0].clone(),
                devices: metrics[1].clone(),
                samples: Vec::new(),
            })
        })
        .collect()
}

/// Streams the export's rows (a stack cell may span lines) and keeps, per group, the latest
/// `--limit` samples passing the local filters.
fn attach_samples(
    path: &std::path::Path,
    groups: &mut [Group],
    args: &CrashArgs,
) -> Result<(), AppError> {
    let read_error = |e: csv::Error| AppError::network(format!("cannot read the export: {e}"));
    let mut reader = csv::ReaderBuilder::new()
        .flexible(true)
        .from_path(path)
        .map_err(read_error)?;
    let headers = reader.byte_headers().map_err(read_error)?.clone();
    let column = |name: &str| headers.iter().position(|h| h == name.as_bytes());
    let index: Vec<Option<usize>> = FIELDS.iter().map(|f| column(f)).collect();
    let needle = args.matches.as_deref().map(str::to_lowercase);
    let mut record = csv::ByteRecord::new();
    while reader.read_byte_record(&mut record).map_err(read_error)? {
        let cell = |i: usize| {
            index[i]
                .and_then(|c| record.get(c))
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .unwrap_or_default()
        };
        let (group_id, name, stack) = (cell(0), cell(1), cell(2));
        let sample = Sample {
            os: cell(3),
            version: cell(4),
            build: cell(5),
            datetime: cell(6),
            stack,
        };
        let keep = args
            .os
            .as_ref()
            .is_none_or(|os| sample.os.eq_ignore_ascii_case(os))
            && args.version.as_ref().is_none_or(|v| sample.version == *v)
            && args.build.as_ref().is_none_or(|b| sample.build == *b)
            && needle.as_ref().is_none_or(|n| {
                format!("{name}\n{}", sample.stack)
                    .to_lowercase()
                    .contains(n)
            });
        if !keep {
            continue;
        }
        let found = groups.iter_mut().find(|g| match &g.id {
            Some(id) => *id == group_id,
            None => g.name == name,
        });
        if let Some(group) = found {
            group.samples.push(sample);
            group.samples.sort_by(|a, b| b.datetime.cmp(&a.datetime));
            group.samples.truncate(args.limit);
        }
    }
    Ok(())
}

/// The crashing thread of a crash report: the lines before the first blank line after the first
/// line (other threads follow it), cut to `lines`; a cut ends with `… N more lines`.
pub fn trim_stack(stack: &str, lines: usize) -> String {
    let all: Vec<&str> = stack
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let end = all
        .iter()
        .skip(1)
        .position(|l| l.trim().is_empty())
        .map_or(all.len(), |i| i + 1);
    let head = &all[..end];
    let kept = &head[..lines.min(head.len())];
    let dropped = head.len() - kept.len();
    if dropped > 0 {
        format!("{}\n… {dropped} more lines", kept.join("\n"))
    } else {
        kept.join("\n")
    }
}

/// Server text on the terminal: control characters escaped, except newline and tab.
fn printable(s: &str) -> String {
    s.chars()
        .flat_map(|c| {
            let escaped: Vec<char> = if c.is_control() && c != '\n' && c != '\t' {
                c.escape_default().collect()
            } else {
                vec![c]
            };
            escaped
        })
        .collect()
}

fn groups_table(groups: &[Group]) -> Table {
    Table {
        columns: ["id", "name", "crashes", "devices", "samples"]
            .iter()
            .map(|c| c.to_string())
            .collect(),
        rows: groups
            .iter()
            .map(|g| {
                vec![
                    g.id.clone().map_or(Cell::Null, Cell::Str),
                    Cell::Str(g.name.clone()),
                    Cell::from_json(&g.crashes),
                    Cell::from_json(&g.devices),
                    Cell::Int(g.samples.len() as i64),
                ]
            })
            .collect(),
        ..Table::default()
    }
}

fn render_tsv(groups: &[Group], lines: usize, out: &mut Vec<u8>) -> std::io::Result<()> {
    output::render(&groups_table(groups), Mode::Tsv, out)?;
    for group in groups {
        let name = printable(&group.name).replace('\n', " ");
        if group.samples.is_empty() {
            writeln!(out, "\n── {name} · no sample in export")?;
        }
        for s in &group.samples {
            writeln!(
                out,
                "\n── {name} · {} {} ({}) · {}\n{}",
                printable(&s.os),
                printable(&s.version),
                printable(&s.build),
                printable(&s.datetime),
                printable(&trim_stack(&s.stack, lines))
            )?;
        }
    }
    Ok(())
}

/// `{"groups":{"columns":[…],"rows":[[…]]},"samples":[{"group",…,"stack"}]}`; `group` is the
/// group's `id` (its name when the report gave no id).
fn render_json(groups: &[Group], lines: usize, out: &mut Vec<u8>) -> std::io::Result<()> {
    let table = groups_table(groups);
    let rows: Vec<Value> = groups
        .iter()
        .map(|g| json!([g.id, g.name, g.crashes, g.devices, g.samples.len()]))
        .collect();
    let samples: Vec<Value> = groups
        .iter()
        .flat_map(|g| {
            let group = g.id.clone().unwrap_or_else(|| g.name.clone());
            g.samples.iter().map(move |s| {
                json!({
                    "group": group,
                    "os": s.os,
                    "version": s.version,
                    "build": s.build,
                    "datetime": s.datetime,
                    "stack": trim_stack(&s.stack, lines),
                })
            })
        })
        .collect();
    let value = json!({
        "groups": { "columns": table.columns, "rows": rows },
        "samples": samples,
    });
    serde_json::to_writer(&mut *out, &value)?;
    out.push(b'\n');
    Ok(())
}

/// A unique path in the OS temp dir, removed when dropped (also on every error path).
struct TempFile(PathBuf);

impl TempFile {
    fn new() -> TempFile {
        static SEQ: AtomicU32 = AtomicU32::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        TempFile(std::env::temp_dir().join(format!(
            "appmetrica-cli-rs-crashes-{}-{nanos}-{}.csv",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        )))
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim_stack_cases() {
        let report = "java.lang.IllegalStateException: Context.startWork() did not finish: Record{a1 u0 com.example.app/.Worker}\n\
                      \tat com.example.app.Worker.run(Worker.java:42)\n\
                      \n\
                      main\n  | prio=5\n";
        // Only the crashing thread: other threads after the first blank line are dropped.
        let kept = trim_stack(report, 40);
        assert!(!kept.contains("prio=5"));
        assert_eq!(
            kept,
            "java.lang.IllegalStateException: Context.startWork() did not finish: Record{a1 u0 com.example.app/.Worker}\n\tat com.example.app.Worker.run(Worker.java:42)"
        );
        // Capped, with a count of the dropped lines.
        assert_eq!(
            trim_stack(report, 1),
            "java.lang.IllegalStateException: Context.startWork() did not finish: Record{a1 u0 com.example.app/.Worker}\n… 1 more lines"
        );
        // No blank line: the whole text is the thread.
        assert_eq!(trim_stack("a\nb\nc", 2), "a\nb\n… 1 more lines");
        assert_eq!(trim_stack("a\nb\nc", 3), "a\nb\nc");
        // A blank first line is not the cut; a whitespace-only line is; CRLF is tolerated.
        assert_eq!(trim_stack("\nx\n  \ny", 40), "\nx");
        assert_eq!(trim_stack("a\r\nb\r\n\r\nc", 40), "a\nb");
        assert_eq!(trim_stack("", 40), "");
    }

    fn args() -> CrashArgs {
        CrashArgs {
            from: "7daysAgo".into(),
            to: "yesterday".into(),
            os: None,
            version: None,
            build: None,
            groups: 5,
            limit: 3,
            matches: None,
            stack_lines: 40,
            wait: Duration::from_secs(90),
            fresh: false,
        }
    }

    #[test]
    fn most_selective_server_where() {
        let mut a = args();
        assert_eq!(server_where(&a), None);
        a.os = Some("iOS".into());
        assert_eq!(server_where(&a), Some(("os_name".into(), "iOS".into())));
        a.version = Some("2.4.0".into());
        assert_eq!(
            server_where(&a),
            Some(("app_version_name".into(), "2.4.0".into()))
        );
        a.build = Some("240".into());
        assert_eq!(
            server_where(&a),
            Some(("app_build_number".into(), "240".into()))
        );
    }

    #[test]
    fn report_filters_lowercase_os_and_quote() {
        let mut a = args();
        a.os = Some("iOS".into());
        a.version = Some("2.4'0".into());
        let query = report_query(1_234_567, &a);
        let get = |k: &str| {
            query
                .iter()
                .find(|(key, _)| *key == k)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(
            get("filters"),
            Some("ym:cr:operatingSystemInfo=='ios' AND ym:cr:appVersion=='2.4\\'0'")
        );
        assert_eq!(get("dimensions"), Some(GROUP_DIM));
        assert_eq!(get("sort"), Some("-ym:cr:crashes"));
        assert_eq!(get("limit"), Some("5"));
        assert_eq!(get("accuracy"), Some("full"));
    }
}
