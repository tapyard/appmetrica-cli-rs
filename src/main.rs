/// `eprintln!` without the panic: a closed stderr (`2>&1 | head`) must not change the result.
/// Defined before the modules so they can use it too.
macro_rules! eprintln_safe {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr().lock(), $($arg)*);
    }};
}

mod auth;
mod catalog;
mod cli;
mod client;
mod config;
mod crashes;
mod error;
mod logs;
mod mgmt;
mod output;
mod push;
mod redact;
mod report;
mod stream;

use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;

use crate::auth::TokenSource;
use crate::cli::{
    AppCommand, AuthCommand, CatalogArgs, CatalogCommand, Cli, Command, Global, LogsArgs,
    LogsCommand, PageArgs, QueryArgs,
};
use crate::client::Client;
use crate::config::Settings;
use crate::error::AppError;
use crate::output::{Cell, Mode, Table};
use crate::push::PushCommand;
use crate::redact::redact_token;
use crate::report::Report;
use crate::stream::StreamCommand;

/// Everything printed on stdout is collected here and redacted before it is written. The one
/// exception is a Logs export to `-o -`: its bytes are data and stream straight to stdout.
struct Ctx {
    out: Vec<u8>,
    token: Option<String>,
}

impl Ctx {
    fn token(&mut self) -> Result<(String, TokenSource), AppError> {
        let (token, source) = auth::resolve_token()?;
        self.token = Some(token.clone());
        Ok((token, source))
    }

    fn client(&mut self, settings: &Settings) -> Result<Client, AppError> {
        let (token, _) = self.token()?;
        Ok(Client::new(settings, token))
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse_args();
    let mut ctx = Ctx {
        out: Vec::new(),
        token: None,
    };
    let result = run(cli, &mut ctx);
    let token = ctx.token.as_deref().unwrap_or("");

    let written = io::stdout()
        .lock()
        .write_all(redact_token(&String::from_utf8_lossy(&ctx.out), token).as_bytes())
        .and_then(|()| io::stdout().lock().flush());
    let result = result.and_then(|()| match written {
        // A closed pipe (`| head`) is a normal end for a CLI.
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        other => other.map_err(write_error),
    });
    match result {
        Err(e) => {
            eprintln_safe!("{}", redact_token(&e.to_string(), token));
            ExitCode::from(e.kind.exit_code() as u8)
        }
        Ok(()) => ExitCode::SUCCESS,
    }
}

fn run(cli: Cli, ctx: &mut Ctx) -> Result<(), AppError> {
    match cli.command {
        Command::Auth { command } => match command {
            AuthCommand::Set => {
                if io::stdin().is_terminal() {
                    eprintln_safe!(
                        "paste the token and press Enter (input is visible; prefer: appmetrica-cli-rs auth set < token.txt)"
                    );
                }
                let path = auth::set(&mut io::stdin().lock())?;
                print(ctx, &format!("token saved to {}\n", path.display()))
            }
            AuthCommand::Logout => print(ctx, &(auth::logout()? + "\n")),
            AuthCommand::Login => print(ctx, auth::LOGIN_HELP),
            AuthCommand::Status => auth_status(&cli.global, ctx),
        },
        Command::Apps => {
            let body = fetch(ctx, &cli.global, mgmt::APPS_PATH, &[])?;
            emit(
                ctx,
                &cli.global,
                &mgmt::allowlist_apps(&body),
                mgmt::apps_table,
            )
        }
        Command::App(args) => match args.command {
            Some(AppCommand::Categories) => {
                if let Some(id) = args.id {
                    return Err(AppError::usage(format!(
                        "`app {id}` and `app categories` cannot be combined"
                    ))
                    .with_hint("appmetrica-cli-rs app categories"));
                }
                let body = fetch(ctx, &cli.global, mgmt::CATEGORIES_PATH, &[])?;
                emit(ctx, &cli.global, &body, |b| {
                    Ok(mgmt::generic_table(b, None))
                })
            }
            None => {
                let settings = settings(&cli.global)?;
                let id = require_app(args.id, &settings)?;
                let body = ctx.client(&settings)?.get_json(&mgmt::app_path(id), &[])?;
                emit(
                    ctx,
                    &cli.global,
                    &mgmt::allowlist_apps(&body),
                    mgmt::app_table,
                )
            }
        },
        Command::Partners => {
            let body = fetch(ctx, &cli.global, mgmt::PARTNERS_PATH, &[])?;
            emit(ctx, &cli.global, &body, |b| {
                Ok(mgmt::generic_table(b, None))
            })
        }
        Command::EventsList(args) => {
            let settings = settings(&cli.global)?;
            let id = require_app(None, &settings)?;
            let body = ctx.client(&settings)?.get_json(
                mgmt::EVENTS_PATH,
                &[("appId", id.to_string()), ("limit", args.limit.to_string())],
            )?;
            emit(ctx, &cli.global, &body, |b| {
                Ok(mgmt::generic_table(b, Some("add --limit")))
            })
        }
        Command::Certs => {
            let settings = settings(&cli.global)?;
            let id = require_app(None, &settings)?;
            let body = ctx
                .client(&settings)?
                .get_json(&mgmt::certs_path(id), &[])?;
            emit(ctx, &cli.global, &body, |b| {
                Ok(mgmt::generic_table(b, None))
            })
        }
        Command::Report(args) => reporting(
            ctx,
            &cli.global,
            report::DATA_PATH,
            &args.query,
            Some(&args.page),
            vec![],
            |b| report::data_to_table(b, &args.query, &args.page, None),
        ),
        Command::Series(args) => {
            let mut extra = vec![("group", args.group.as_str().to_string())];
            if let Some(top) = args.top {
                extra.push(("top_keys", top.to_string()));
            }
            reporting(
                ctx,
                &cli.global,
                report::BYTIME_PATH,
                &args.query,
                None,
                extra,
                |b| {
                    let top = args.top.unwrap_or(report::TOP_KEYS_DEFAULT);
                    report::bytime_to_table(b, &args.query, args.group, top)
                },
            )
        }
        Command::Drill(args) => {
            let depth =
                report::parent_depth(args.parent_id.as_deref(), args.query.dimensions.len())?;
            let extra = args
                .parent_id
                .iter()
                .map(|p| ("parent_id", p.clone()))
                .collect();
            reporting(
                ctx,
                &cli.global,
                report::DRILLDOWN_PATH,
                &args.query,
                Some(&args.page),
                extra,
                |b| report::data_to_table(b, &args.query, &args.page, Some(depth)),
            )
        }
        Command::Catalog(args) => catalog_command(ctx, &cli.global, args),
        Command::Guide(args) => print(ctx, guide(args.topic.as_deref())?),
        Command::Stream { command } => {
            let settings = settings(&cli.global)?;
            let app = require_app(None, &settings)?;
            let (path, table): (_, stream::BuildTable) = match command {
                StreamCommand::Download(args) => {
                    let out = stream::output(&args, cli.global.json, cli.global.raw)?;
                    let client = ctx.client(&settings)?;
                    if let Some(bytes) = stream::download(&client, app, &args, &out)? {
                        let target = match &out {
                            logs::Output::File(p) => p.display().to_string(),
                            logs::Output::Stdout => "stdout".to_string(),
                        };
                        eprintln_safe!(
                            "{}",
                            client.redact(&format!(
                                "{target} · {bytes} bytes · window {}",
                                args.window
                            ))
                        );
                    }
                    return Ok(());
                }
                StreamCommand::Status => (stream::status_path(app), stream::status_table),
                StreamCommand::Settings => (stream::settings_path(app), stream::settings_table),
            };
            let body = ctx
                .client(&settings)?
                .get_json(&path, &[])
                .map_err(stream::read_error)?;
            emit(ctx, &cli.global, &body, table)
        }
        Command::Push { command } => {
            let settings = settings(&cli.global)?;
            let host = config::push_host()?;
            let (body, table): (_, stream::BuildTable) = match command {
                PushCommand::Groups => {
                    let app = require_app(None, &settings)?;
                    let body = ctx
                        .client(&settings)?
                        .with_base(&host)
                        .get_json(push::GROUPS_PATH, &[("app_id", app.to_string())])
                        .map_err(|e| push::read_error(e, "no such app on the Push API"))?;
                    (body, |b| Ok(mgmt::generic_table(b, None)))
                }
                PushCommand::Status { transfer_id } => {
                    let body = ctx
                        .client(&settings)?
                        .with_base(&host)
                        .get_json(&push::status_path(transfer_id), &[])
                        .map_err(|e| push::read_error(e, "no dispatch with this transfer id"))?;
                    (body, push::status_table)
                }
            };
            emit(ctx, &cli.global, &body, table)
        }
        Command::Logs(args) => match args.command {
            Some(LogsCommand::Status) => {
                let body = fetch(ctx, &cli.global, mgmt::LOGS_STATUS_PATH, &[])?;
                emit(ctx, &cli.global, &body, mgmt::status_table)
            }
            Some(LogsCommand::Queue) => {
                let settings = settings(&cli.global)?;
                let id = require_app(None, &settings)?;
                let body = ctx
                    .client(&settings)?
                    .get_json(logs::QUEUE_PATH, &[("application_id", id.to_string())])?;
                emit(ctx, &cli.global, &body, |b| {
                    Ok(mgmt::generic_table(b, None))
                })
            }
            None => logs_export(ctx, &cli.global, args),
        },
        Command::Crashes(args) => {
            if cli.global.raw {
                return Err(
                    AppError::usage("--raw does not apply to crashes").with_hint("use --json")
                );
            }
            let settings = settings(&cli.global)?;
            let app = require_app(None, &settings)?;
            let client = ctx.client(&settings)?;
            crashes::run(
                &client,
                app,
                &args,
                cli.global.json,
                !cli.global.quiet,
                &mut ctx.out,
            )
        }
        Command::Get(args) => {
            if !args.path.starts_with('/') {
                return Err(AppError::usage(format!(
                    "path must start with `/`, got `{}`",
                    args.path
                ))
                .with_hint("appmetrica-cli-rs get /management/v1/applications"));
            }
            let client = ctx.client(&settings(&cli.global)?)?;
            let query: Vec<(&str, String)> = args
                .params
                .iter()
                .map(|(k, v)| (k.as_str(), v.clone()))
                .collect();
            let body = client.get_json(&args.path, &query)?;
            output::render_raw(&body, &mut ctx.out).map_err(write_error)
        }
    }
}

fn settings(global: &Global) -> Result<Settings, AppError> {
    Settings::resolve(global.host.clone(), global.app)
}

/// The positional id if given, else the flag/env/config id; an invalid env or config id
/// matters only here.
fn require_app(positional: Option<u64>, settings: &Settings) -> Result<u64, AppError> {
    let app = match positional {
        Some(id) => Some(id),
        None => settings.app.clone()?,
    };
    match app {
        Some(0) => Err(AppError::usage("app id 0 is not valid")
            .with_hint("pass --app <id> or set APPMETRICA_APP")),
        Some(id) => Ok(id),
        None => {
            Err(AppError::usage("no app id").with_hint("pass --app <id> or set APPMETRICA_APP"))
        }
    }
}

fn fetch(
    ctx: &mut Ctx,
    global: &Global,
    path: &str,
    query: &[(&str, String)],
) -> Result<serde_json::Value, AppError> {
    ctx.client(&settings(global)?)?.get_json(path, query)
}

/// `--raw` prints `raw` (secrets filtered); otherwise the table built from it as TSV or JSON.
/// The table is built in every mode, so a body of the wrong shape fails before anything prints.
fn emit(
    ctx: &mut Ctx,
    global: &Global,
    raw: &serde_json::Value,
    table: impl FnOnce(&serde_json::Value) -> Result<Table, AppError>,
) -> Result<(), AppError> {
    let mode = Mode::from_flags(global.json, global.raw);
    let mut table = table(raw)?;
    if mode == Mode::Raw {
        return output::render_raw(raw, &mut ctx.out).map_err(write_error);
    }
    if global.quiet {
        table.totals = None;
        table.footer.clear();
    }
    output::render(&table, mode, &mut ctx.out).map_err(write_error)
}

/// `report`, `series`, `drill`: one request, then the table as TSV/JSON or the body with `--raw`.
/// Under `-q` the sampling and truncation warnings stay in the footer.
fn reporting(
    ctx: &mut Ctx,
    global: &Global,
    path: &str,
    args: &QueryArgs,
    page: Option<&PageArgs>,
    extra: Vec<(&'static str, String)>,
    build: impl FnOnce(&serde_json::Value) -> Result<Report, AppError>,
) -> Result<(), AppError> {
    let settings = settings(global)?;
    let app = require_app(None, &settings)?;
    let client = ctx.client(&settings)?;
    // The token is resolved (warnings are redacted with it) and nothing is sent yet.
    let token = ctx.token.as_deref().unwrap_or("");
    for warning in unknown_id_warnings(args, page, token) {
        eprintln_safe!("{warning}");
    }
    let mut query = report::query(app, args, page);
    query.extend(extra);
    let body = client.get_reporting_json(path, &query)?;
    let mode = Mode::from_flags(global.json, global.raw);
    let Report {
        mut table,
        warnings,
    } = build(&body)?;
    if mode == Mode::Raw {
        return output::render_raw(&body, &mut ctx.out).map_err(write_error);
    }
    if global.quiet {
        table.totals = None;
        table.footer = warnings;
    }
    output::render(&table, mode, &mut ctx.out).map_err(write_error)
}

/// One warning per distinct id of the request that the catalog does not know. They print even
/// under `-q`: a wrong id silently yields wrong numbers. The token is masked on the intact
/// argument text before lists are split, the sort sign is stripped or the filter is scanned, so
/// a secret pasted into an id is never cut into printable pieces; the finished line is redacted
/// again and its control characters escaped. The request itself sends the arguments unchanged.
fn unknown_id_warnings(args: &QueryArgs, page: Option<&PageArgs>, token: &str) -> Vec<String> {
    // Only the literal token: the `Authorization:` scrubber would eat filter text.
    let mask = |s: &str| {
        if token.is_empty() {
            s.to_string()
        } else {
            s.replace(token, "<redacted>")
        }
    };
    // The parsed lists re-joined are the original arguments (split again after masking).
    let metrics = cli::split_ids(&[mask(&args.metrics.join(","))]);
    let dimensions = cli::split_ids(&[mask(&args.dimensions.join(","))]);
    let sort = page.and_then(|p| p.sort.as_deref()).map(mask);
    let filter = args.filters.as_deref().map(mask);
    catalog::request_ids(&metrics, &dimensions, sort.as_deref(), filter.as_deref())
        .into_iter()
        .filter(|(id, _)| !id.is_empty() && catalog::lookup(id).is_none())
        .map(|(id, hint)| {
            let line = match catalog::nearest(id, hint.kind) {
                Some(near) => format!("warning: {id} is not in the catalog; nearest: {near}"),
                None => format!("warning: {id} is not in the catalog"),
            };
            printable(&redact_token(&line, token), &[])
        })
        .collect()
}

/// `logs <table>`: one export into `-o FILE` (or stdout), then the summary line on stderr.
fn logs_export(ctx: &mut Ctx, global: &Global, args: LogsArgs) -> Result<(), AppError> {
    let Some(table) = args.table else {
        return Err(AppError::usage("name a Logs table, or queue or status")
            .with_hint(format!("tables: {}", catalog::logs_tables().join(", "))));
    };
    // Checked again by the engine; here so a wrong name fails before the token is needed.
    logs::check_table(&table)?;
    if global.json || global.raw {
        return Err(
            AppError::usage("--json and --raw do not apply to Logs exports")
                .with_hint("use --format json"),
        );
    }
    let out = match args.output {
        None => {
            return Err(AppError::usage("`logs <table>` needs -o FILE")
                .with_hint(format!("-o {table}.csv, or -o - for stdout")));
        }
        Some(path) if path.as_os_str() == "-" => logs::Output::Stdout,
        Some(path) => logs::Output::File(path),
    };
    if args.head.is_some() {
        if out == logs::Output::Stdout {
            return Err(AppError::usage("--head needs -o FILE, not -o -"));
        }
        if args.format != logs::Format::Csv {
            return Err(AppError::usage("--head works only with --format csv"));
        }
    }
    let settings = settings(global)?;
    let app = require_app(None, &settings)?;
    let client = ctx.client(&settings)?;
    let req = logs::ExportReq {
        app,
        table,
        fields: args.fields,
        limit: args.limit,
        from: args.from,
        to: args.to,
        by: args.by,
        wheres: args.wheres,
        format: args.format,
        allow_partial: args.allow_partial,
        fresh: args.fresh,
        wait: args.wait,
    };
    let result = logs::export(&client, &req, out, !global.quiet)?;
    if result.closed_early {
        return Ok(());
    }
    eprintln_safe!("{}", client.redact(&result.summary()));
    if let (Some(n), Some(path)) = (args.head, &result.path) {
        let table = logs::head(path, n)?;
        output::render(&table, Mode::Tsv, &mut ctx.out).map_err(write_error)?;
    }
    Ok(())
}

/// `s` with control characters escaped (`\n`, `\u{1b}`…), except those in `keep`, so server
/// text or a pasted argument cannot drive the terminal.
fn printable(s: &str, keep: &[char]) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_control() && !keep.contains(&c) {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

/// `catalog`: offline, so it never resolves settings or the token.
fn catalog_command(ctx: &mut Ctx, global: &Global, args: CatalogArgs) -> Result<(), AppError> {
    if args.command.is_some() && (args.ns.is_some() || args.grep.is_some()) {
        return Err(
            AppError::usage("`catalog logs` takes no namespace or --grep")
                .with_hint("appmetrica-cli-rs catalog logs events"),
        );
    }
    let str_cell = |s: &str| Cell::Str(s.to_string());
    let (columns, rows): (&[&str], Vec<Vec<Cell>>) = match args.command {
        None => (
            &["kind", "id", "title", "filter_ops"],
            catalog::search(args.ns.as_deref(), args.grep.as_deref())
                .into_iter()
                .map(|e| {
                    vec![
                        str_cell(e.kind.as_str()),
                        str_cell(e.id),
                        str_cell(e.title),
                        str_cell(e.filter_ops),
                    ]
                })
                .collect(),
        ),
        Some(CatalogCommand::Logs { table: None }) => (
            &["table"],
            catalog::logs_tables()
                .into_iter()
                .map(|t| vec![str_cell(t)])
                .collect(),
        ),
        Some(CatalogCommand::Logs { table: Some(table) }) => {
            let fields = catalog::logs_fields(&table);
            if fields.is_empty() {
                return Err(AppError::usage("unknown Logs table")
                    .with_hint("appmetrica-cli-rs catalog logs"));
            }
            (
                &["field", "type", "in_default", "description"],
                fields
                    .into_iter()
                    .map(|f| {
                        vec![
                            str_cell(f.field),
                            str_cell(f.kind),
                            Cell::Int(f.in_default.into()),
                            str_cell(f.description),
                        ]
                    })
                    .collect(),
            )
        }
    };
    let table = Table {
        columns: columns.iter().map(|c| c.to_string()).collect(),
        footer: if global.quiet {
            vec![]
        } else {
            vec![format!("rows {}", rows.len())]
        },
        rows,
        totals: None,
    };
    let mode = Mode::from_flags(global.json, global.raw);
    output::render(&table, mode, &mut ctx.out).map_err(write_error)
}

const GUIDE: &str = include_str!("guide.md");
const GUIDE_TOPICS: [&str; 4] = ["filters", "logs", "crashes", "install"];

/// The whole guide, or the `## <Topic>` section of one topic.
fn guide(topic: Option<&str>) -> Result<&'static str, AppError> {
    let Some(topic) = topic else {
        return Ok(GUIDE);
    };
    let unknown = || {
        AppError::usage("unknown guide topic")
            .with_hint(format!("topics: {}", GUIDE_TOPICS.join(", ")))
    };
    if !GUIDE_TOPICS.contains(&topic) {
        return Err(unknown());
    }
    let start = GUIDE
        .match_indices("## ")
        .map(|(i, _)| i)
        .find(|&i| {
            (i == 0 || GUIDE.as_bytes()[i - 1] == b'\n')
                && GUIDE[i + 3..]
                    .split_whitespace()
                    .next()
                    .is_some_and(|w| w.eq_ignore_ascii_case(topic))
        })
        .ok_or_else(unknown)?;
    let end = GUIDE[start + 3..]
        .find("\n## ")
        .map_or(GUIDE.len(), |i| start + 3 + i + 1);
    Ok(&GUIDE[start..end])
}

fn auth_status(global: &Global, ctx: &mut Ctx) -> Result<(), AppError> {
    let settings = settings(global)?;
    let (token, source) = ctx.token()?;
    let status = auth::status_lines(&source, chrono::Utc::now())?;
    print(ctx, &(status.lines.join("\n") + "\n"))?;
    if let Some(warning) = status.warning
        && !global.quiet
    {
        eprintln_safe!("{warning}");
    }
    Client::new(&settings, token).get_json("/management/v1/applications", &[])?;
    print(ctx, "access: ok\n")
}

fn print(ctx: &mut Ctx, text: &str) -> Result<(), AppError> {
    ctx.out.extend_from_slice(text.as_bytes());
    Ok(())
}

fn write_error(e: io::Error) -> AppError {
    AppError::usage(format!("cannot write output: {}", e.kind()))
}
