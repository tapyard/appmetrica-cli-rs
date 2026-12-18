mod auth;
mod cli;
mod client;
mod config;
mod error;
// `Table`, `render` and `Mode` serve the table commands of the next track.
#[allow(dead_code)]
mod output;
// `allowlist_app` serves the `apps`/`app` commands of the next track.
#[allow(dead_code)]
mod redact;

use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;

use clap::Parser;

use crate::auth::TokenSource;
use crate::cli::{AuthCommand, Cli, Command, Global};
use crate::client::Client;
use crate::config::Settings;
use crate::error::AppError;
use crate::redact::redact_token;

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

    fn client(&mut self, global: &Global) -> Result<Client, AppError> {
        let settings = Settings::resolve(global.host.clone(), global.app)?;
        let (token, _) = self.token()?;
        Ok(Client::new(&settings, token))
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
        Command::Get(args) => {
            if !args.path.starts_with('/') {
                return Err(AppError::usage(format!(
                    "path must start with `/`, got `{}`",
                    args.path
                ))
                .with_hint("appmetrica-cli-rs get /management/v1/applications"));
            }
            let client = ctx.client(&cli.global)?;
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

fn auth_status(global: &Global, ctx: &mut Ctx) -> Result<(), AppError> {
    let settings = Settings::resolve(global.host.clone(), global.app)?;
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
