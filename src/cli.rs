use clap::{Args, Parser, Subcommand};

const MAIN_EXAMPLES: &str = "\
Examples:
  appmetrica-cli-rs auth status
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
