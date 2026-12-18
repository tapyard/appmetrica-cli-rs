mod auth;
mod catalog;
mod cli;
mod client;
mod config;
mod error;
mod mgmt;
mod output;
mod redact;
mod report;

use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;

use clap::Parser;

use crate::auth::TokenSource;
use crate::cli::{AppCommand, AuthCommand, Cli, Command, Global, LogsCommand, PageArgs, QueryArgs};
use crate::client::Client;
use crate::config::Settings;
use crate::error::AppError;
use crate::output::{Mode, Table};
use crate::redact::redact_token;
use crate::report::Report;

/// Everything printed on stdout is collected here and redacted before it is written.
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
    let cli = Cli::parse();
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
            eprintln!("{}", redact_token(&e.to_string(), token));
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
                    eprintln!(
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
                |b| report::bytime_to_table(b, &args.query, args.group),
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
        Command::Logs {
            command: LogsCommand::Status,
        } => {
            let body = fetch(ctx, &cli.global, mgmt::LOGS_STATUS_PATH, &[])?;
            emit(ctx, &cli.global, &body, mgmt::status_table)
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
    // Catalog id checks go here: the token is resolved (for redacting warnings) and nothing is sent yet.
    let mut query = report::query(app, args, page);
    query.extend(extra);
    let body = client.get_json(path, &query)?;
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

fn auth_status(global: &Global, ctx: &mut Ctx) -> Result<(), AppError> {
    let settings = settings(global)?;
    let (token, source) = ctx.token()?;
    let status = auth::status_lines(&source, chrono::Utc::now())?;
    print(ctx, &(status.lines.join("\n") + "\n"))?;
    if let Some(warning) = status.warning
        && !global.quiet
    {
        eprintln!("{warning}");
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
