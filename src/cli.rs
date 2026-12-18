use clap::{Args, Parser, Subcommand};

const MAIN_EXAMPLES: &str = "\
Examples:
  appmetrica-cli-rs auth status
  appmetrica-cli-rs apps
  appmetrica-cli-rs app 1234567
  appmetrica-cli-rs events-list --app 1234567
  appmetrica-cli-rs get /management/v1/application/1234567
  appmetrica-cli-rs get /stat/v1/data --param ids=1234567 --param metrics=ym:ce:allEvents";

/// Unofficial read-only command-line client for the AppMetrica API.
#[derive(Parser)]
#[command(name = "appmetrica-cli-rs", version, about, after_help = MAIN_EXAMPLES)]
pub struct Cli {
    #[command(flatten)]
    pub global: Global,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Args)]
pub struct Global {
    /// Application id (or APPMETRICA_APP, or default_app in config.toml)
    #[arg(long, global = true, value_name = "ID")]
    pub app: Option<u64>,
    /// Columnar JSON output instead of TSV
    #[arg(long, global = true)]
    pub json: bool,
    /// The API body as pretty JSON (secrets filtered)
    #[arg(long, global = true)]
    pub raw: bool,
    /// API host (or APPMETRICA_HOST, or host in config.toml)
    #[arg(long, global = true, value_name = "URL")]
    pub host: Option<String>,
    /// Suppress footer and warnings
    #[arg(short, long, global = true)]
    pub quiet: bool,
}

#[derive(Subcommand)]
pub enum Command {
    /// Manage the API token
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs auth set < token.txt
  appmetrica-cli-rs auth status
  appmetrica-cli-rs auth logout")]
    Auth {
        #[command(subcommand)]
        command: AuthCommand,
    },
    /// List the apps the token can read
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs apps
  appmetrica-cli-rs apps --json
  appmetrica-cli-rs apps --raw")]
    Apps,
    /// Show one app's settings as field/value rows
    #[command(
        args_conflicts_with_subcommands = true,
        after_help = "\
Examples:
  appmetrica-cli-rs app 1234567
  appmetrica-cli-rs app --app 1234567 --json
  appmetrica-cli-rs app categories"
    )]
    App(AppArgs),
    /// List tracking partners
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs partners
  appmetrica-cli-rs partners --json")]
    Partners,
    /// List the app's custom event names known to AppMetrica
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs events-list --app 1234567
  appmetrica-cli-rs events-list --app 1234567 --limit 5000 --json")]
    EventsList(EventsListArgs),
    /// List the app's Android certificate fingerprints
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs certs --app 1234567")]
    Certs,
    /// Logs API commands
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs logs status")]
    Logs {
        #[command(subcommand)]
        command: LogsCommand,
    },
    /// GET any API path; prints the body after the secrets filter
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs get /management/v1/applications
  appmetrica-cli-rs get /management/v1/application/1234567
  appmetrica-cli-rs get /v1/traffic/sources/events --param appId=1234567
  appmetrica-cli-rs get /stat/v1/data --param ids=1234567 --param metrics=ym:ce:allEvents --param date1=7daysAgo")]
    Get(GetArgs),
}

#[derive(Subcommand)]
pub enum AuthCommand {
    /// Store a token read from one line of stdin
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs auth set < token.txt
  printf '%s\\n' \"$TOKEN\" | appmetrica-cli-rs auth set")]
    Set,
    /// Show token source, scope and expiry, then check access
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs auth status
  appmetrica-cli-rs auth status --host https://api.appmetrica.yandex.com")]
    Status,
    /// Delete the stored token file
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs auth logout")]
    Logout,
    /// Show how to obtain a token
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs auth login")]
    Login,
}

#[derive(Args)]
pub struct AppArgs {
    /// Application id (overrides --app, APPMETRICA_APP and default_app)
    #[arg(value_name = "ID")]
    pub id: Option<u64>,
    #[command(subcommand)]
    pub command: Option<AppCommand>,
}

#[derive(Args)]
pub struct EventsListArgs {
    /// Most event names to return (the API returns 20 when no limit is sent)
    #[arg(long, default_value_t = 1000, value_name = "N")]
    pub limit: u32,
}

#[derive(Subcommand)]
pub enum AppCommand {
    /// List app categories
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs app categories
  appmetrica-cli-rs app categories --json")]
    Categories,
}

#[derive(Subcommand)]
pub enum LogsCommand {
    /// Show whether the Logs API is available
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs logs status
  appmetrica-cli-rs logs status --raw")]
    Status,
}

#[derive(Args)]
pub struct GetArgs {
    /// API path starting with `/`, e.g. /management/v1/applications
    pub path: String,
    /// Query parameter, repeatable
    #[arg(long = "param", value_name = "KEY=VALUE", value_parser = parse_param)]
    pub params: Vec<(String, String)>,
}

fn parse_param(s: &str) -> Result<(String, String), String> {
    match s.split_once('=') {
        Some((key, value)) if !key.is_empty() => Ok((key.to_string(), value.to_string())),
        _ => Err(format!("expected KEY=VALUE, got `{s}`")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn param_splits_on_first_equals() {
        assert_eq!(
            parse_param("filters=a==b").unwrap(),
            ("filters".into(), "a==b".into())
        );
        assert!(parse_param("novalue").is_err());
        assert!(parse_param("=x").is_err());
    }
}
