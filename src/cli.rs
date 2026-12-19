use std::path::PathBuf;
use std::time::Duration;

use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::push::PushCommand;
use crate::stream::StreamCommand;

use crate::logs::{DateBy, Format};

const MAIN_EXAMPLES: &str = "\
Examples:
  appmetrica-cli-rs auth status
  appmetrica-cli-rs apps
  appmetrica-cli-rs app 1234567
  appmetrica-cli-rs events-list --app 1234567
  appmetrica-cli-rs report --app 1234567 -m ym:ce:allEvents,ym:ce:devices -d ym:ce:eventLabel --accuracy full
  appmetrica-cli-rs catalog cr --grep version
  appmetrica-cli-rs guide filters
  appmetrica-cli-rs logs events --app 1234567 --from yesterday --to yesterday -o events.csv
  appmetrica-cli-rs crashes --app 1234567 --os ios --version 2.4.0
  appmetrica-cli-rs stream status --app 1234567
  appmetrica-cli-rs push groups --app 1234567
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

impl Cli {
    /// Parses the command line; `-m`/`-d` lists are split on commas outside `{'…'}` fills.
    pub fn try_parse_args() -> Result<Cli, clap::Error> {
        let mut cli = Cli::try_parse()?;
        let query = match &mut cli.command {
            Command::Report(a) => Some(&mut a.query),
            Command::Series(a) => Some(&mut a.query),
            Command::Drill(a) => Some(&mut a.query),
            _ => None,
        };
        if let Some(q) = query {
            q.metrics = split_ids(&q.metrics);
            q.dimensions = split_ids(&q.dimensions);
        }
        Ok(cli)
    }
}

/// Splits each value on commas, except inside a `{'…'}` fill, whose payload may hold commas.
pub fn split_ids(values: &[String]) -> Vec<String> {
    let mut ids = Vec::new();
    for value in values {
        let (mut start, mut in_fill) = (0, false);
        let b = value.as_bytes();
        for i in 0..b.len() {
            if in_fill {
                in_fill = !(b[i] == b'}' && i > 0 && b[i - 1] == b'\'');
            } else if b[i..].starts_with(b"{'") {
                in_fill = true;
            } else if b[i] == b',' {
                ids.push(value[start..i].to_string());
                start = i + 1;
            }
        }
        ids.push(value[start..].to_string());
    }
    ids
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
    /// Suppress footer and notes (sampling and truncation warnings stay); unknown-id warnings always print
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
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs app 1234567
  appmetrica-cli-rs app --app 1234567 --json
  appmetrica-cli-rs app categories")]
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
    /// Table of metrics by dimensions (GET /stat/v1/data)
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs report --app 1234567 -m ym:ce:allEvents,ym:ce:devices -d ym:ce:eventLabel,ym:ce:appVersionDetails -f \"ym:ce:eventLabel=@'Video_'\" --from 2026-12-09 --to today --accuracy full --limit 50
  appmetrica-cli-rs report --app 1234567 -m ym:cr:crashes,ym:cr:crashDevices -d ym:cr:crashGroupName -f \"ym:cr:operatingSystemInfo=='ios' AND ym:cr:appVersion=='2.4.0'\" --sort -ym:cr:crashes --accuracy full")]
    Report(ReportArgs),
    /// Metrics over time, one column or row group per series (GET /stat/v1/data/bytime)
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs series --app 1234567 -m ym:ce:allEvents -d ym:ce:eventLabel,ym:ce:operatingSystemInfo -f \"ym:ce:eventLabel=.('Ad_Impression','Ad_Loaded')\" --group day --top 6 --accuracy full")]
    Series(SeriesArgs),
    /// One level of a dimension tree (GET /stat/v1/data/drilldown)
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs drill --app 1234567 -m ym:ce:allEvents -d ym:ce:eventLabel,ym:ce:paramsLevel1
  appmetrica-cli-rs drill --app 1234567 -m ym:ce:allEvents -d ym:ce:eventLabel,ym:ce:paramsLevel1 --parent-id '[\"Purchase_\"]'")]
    Drill(DrillArgs),
    /// Offline list of metric and dimension ids, or of Logs tables and fields
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs catalog cr --grep version
  appmetrica-cli-rs catalog logs events")]
    Catalog(CatalogArgs),
    /// Offline usage guide: ids, filters, recipes, exit codes
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs guide
  appmetrica-cli-rs guide filters")]
    Guide(GuideArgs),
    /// Data Stream: stream windows, one window's file, export settings
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs stream status --app 1234567
  appmetrica-cli-rs stream download --app 1234567 --type event --window 1767225600 -o events.csv
  appmetrica-cli-rs stream settings --app 1234567")]
    Stream {
        #[command(subcommand)]
        command: StreamCommand,
    },
    /// Push API reads: push groups, dispatch status (host: APPMETRICA_PUSH_HOST or the default)
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs push groups --app 1234567
  appmetrica-cli-rs push status 1234567")]
    Push {
        #[command(subcommand)]
        command: PushCommand,
    },
    /// Logs API: export a table's raw rows to a file, list queued exports, check availability
    #[command(after_help = logs_after_help())]
    Logs(LogsArgs),
    /// Top crash groups (Reporting) with sample stacks from one Logs export
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs crashes --app 1234567
  appmetrica-cli-rs crashes --app 1234567 --from 2026-11-24 --to 2026-11-30 --os ios --version 2.4.0 --match ExampleViewController --limit 3
  appmetrica-cli-rs crashes --app 1234567 --build 240 --groups 10 --stack-lines 15 --json")]
    Crashes(crate::crashes::CrashArgs),
    /// GET any API path; prints the body after the secrets filter
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs get /management/v1/applications
  appmetrica-cli-rs get /management/v1/application/1234567
  appmetrica-cli-rs get /v1/traffic/sources/events --param appId=1234567
  appmetrica-cli-rs get /stat/v1/data --param ids=1234567 --param metrics=ym:ce:allEvents --param date1=7daysAgo")]
    Get(GetArgs),
}

/// Options shared by `report`, `series` and `drill`; absent options are not sent.
#[derive(Args)]
pub struct QueryArgs {
    /// Metric ids, comma-separated (e.g. ym:ce:allEvents,ym:ce:devices)
    #[arg(short, long, value_name = "IDS", required = true)]
    pub metrics: Vec<String>,
    /// Dimension ids, comma-separated (e.g. ym:ce:eventLabel)
    #[arg(short, long, value_name = "IDS")]
    pub dimensions: Vec<String>,
    /// Filter expression, sent verbatim (e.g. "ym:ce:eventLabel=@'Video_'")
    #[arg(short, long, value_name = "EXPR")]
    pub filters: Option<String>,
    /// First day: YYYY-MM-DD, today, yesterday or NdaysAgo
    #[arg(long, default_value = "7daysAgo", value_name = "DATE")]
    pub from: String,
    /// Last day: YYYY-MM-DD, today, yesterday or NdaysAgo
    #[arg(long, default_value = "yesterday", value_name = "DATE")]
    pub to: String,
    /// Sampling accuracy, e.g. full
    #[arg(long, value_name = "VALUE")]
    pub accuracy: Option<String>,
    /// Time zone, e.g. +03:00
    #[arg(long, value_name = "TZ")]
    pub timezone: Option<String>,
    /// Include rows whose dimension value is undefined
    #[arg(long)]
    pub include_undefined: bool,
    /// Language of dimension names, e.g. en or ru
    #[arg(long, value_name = "LANG")]
    pub lang: Option<String>,
}

#[derive(Args)]
pub struct PageArgs {
    /// Sort by this id; a leading `-` sorts descending (e.g. -ym:ce:allEvents)
    #[arg(long, value_name = "ID", allow_hyphen_values = true)]
    pub sort: Option<String>,
    /// Most rows to return
    #[arg(long, default_value_t = 100, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    pub limit: u32,
    /// First row to return, 1-based (sent only when given)
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    pub offset: Option<u32>,
}

#[derive(Args)]
pub struct ReportArgs {
    #[command(flatten)]
    pub query: QueryArgs,
    #[command(flatten)]
    pub page: PageArgs,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, ValueEnum)]
pub enum Group {
    Hour,
    Day,
    Week,
    Month,
}

impl Group {
    pub fn as_str(self) -> &'static str {
        match self {
            Group::Hour => "hour",
            Group::Day => "day",
            Group::Week => "week",
            Group::Month => "month",
        }
    }
}

#[derive(Args)]
pub struct SeriesArgs {
    #[command(flatten)]
    pub query: QueryArgs,
    /// Time step of the series
    #[arg(long, value_enum, default_value_t = Group::Day)]
    pub group: Group,
    /// Most series to return, 1–30 (sent as top_keys; the API returns 7 when not sent)
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..=i64::from(crate::report::TOP_KEYS_MAX)))]
    pub top: Option<u32>,
}

#[derive(Args)]
pub struct DrillArgs {
    #[command(flatten)]
    pub query: QueryArgs,
    #[command(flatten)]
    pub page: PageArgs,
    /// Path to the level to show, as a JSON array of the `id` column values above it
    /// (e.g. '["Purchase_"]'); omit for the first dimension
    #[arg(long, value_name = "JSON")]
    pub parent_id: Option<String>,
}

#[derive(Args)]
pub struct CatalogArgs {
    /// Namespace, e.g. ce or cr (all when omitted)
    #[arg(value_name = "NS")]
    pub ns: Option<String>,
    /// Keep ids whose id, title or description contains this text (case-insensitive)
    #[arg(long, value_name = "TEXT")]
    pub grep: Option<String>,
    #[command(subcommand)]
    pub command: Option<CatalogCommand>,
}

#[derive(Subcommand)]
pub enum CatalogCommand {
    /// Logs export tables, or the fields of one table
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs catalog logs
  appmetrica-cli-rs catalog logs events")]
    Logs {
        /// Table name, e.g. events (all tables when omitted)
        #[arg(value_name = "TABLE")]
        table: Option<String>,
    },
}

#[derive(Args)]
pub struct GuideArgs {
    /// One section: filters, logs, crashes or install (the whole guide when omitted)
    #[arg(value_name = "TOPIC")]
    pub topic: Option<String>,
}

#[derive(Subcommand)]
pub enum AuthCommand {
    /// Store a token read from one line of stdin (8+ characters from A-Z a-z 0-9 . _ ~ + / = -)
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs auth set < token.txt
  appmetrica-cli-rs auth set <<< \"$TOKEN\"")]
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
    #[arg(long, default_value_t = 1000, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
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

fn logs_after_help() -> String {
    format!(
        "\
Examples:
  appmetrica-cli-rs logs events --app 1234567 --from yesterday --to yesterday -o events.csv
  appmetrica-cli-rs logs events --app 1234567 --fields event_name,event_datetime,appmetrica_device_id --where event_name=Video_Load --from 2026-12-01 --to 2026-12-07 -o video_load.csv --head 5
  appmetrica-cli-rs logs crashes --app 1234567 --from 2daysAgo --format json -o crashes.json --wait 30m
  appmetrica-cli-rs logs sessions_starts --app 1234567 --from today --limit 1000 -o -
  appmetrica-cli-rs logs push_tokens --app 1234567 --from 7daysAgo --to yesterday -o push_tokens.csv
  appmetrica-cli-rs logs queue --app 1234567
  appmetrica-cli-rs logs status

Tables: {}
Fields: appmetrica-cli-rs catalog logs <table>. Dates are in the app's time zone; an end of now or
today is rounded down to 10 minutes. The server prepares a file while the command polls (5, 10, 20,
then every 30 s within --wait); exit 6 means still preparing: run the same command again.",
        crate::catalog::logs_tables().join(", ")
    )
}

/// `logs <table> [flags]`, or `logs queue` / `logs status`.
#[derive(Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct LogsArgs {
    /// Export table, e.g. events (listed below)
    #[arg(value_name = "TABLE")]
    pub table: Option<String>,
    /// Comma-separated fields, or default (the table's preset, see catalog logs <table>)
    #[arg(
        long,
        value_name = "LIST",
        value_delimiter = ',',
        default_value = "default"
    )]
    pub fields: Vec<String>,
    /// Start: YYYY-MM-DD, "YYYY-MM-DD HH:MM:SS", today, yesterday or NdaysAgo (required)
    #[arg(long, value_name = "DATE")]
    pub from: Option<String>,
    /// End: the same forms or now [default: now]
    #[arg(long, value_name = "DATE")]
    pub to: Option<String>,
    /// Which time the window applies to
    #[arg(long, value_enum, default_value_t = DateBy::Create)]
    pub by: DateBy,
    /// Keep rows whose field equals the value (sent as FIELD=VALUE), repeatable
    #[arg(long = "where", value_name = "FIELD=VALUE", value_parser = parse_param)]
    pub wheres: Vec<(String, String)>,
    /// Most rows to export (which rows is not guaranteed)
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u64).range(1..))]
    pub limit: Option<u64>,
    /// File format
    #[arg(long, value_enum, default_value_t = Format::Csv)]
    pub format: Format,
    /// Output file (written to a temporary FILE.<id>.part, renamed when complete), or - for stdout
    #[arg(short, long, value_name = "FILE")]
    pub output: Option<PathBuf>,
    /// How long to poll while the server prepares the file: 90s, 30m, 2h or seconds
    #[arg(long, value_name = "TIME", default_value = "90s", value_parser = crate::logs::parse_wait)]
    pub wait: Duration,
    /// Make the server build a new file instead of reusing one
    #[arg(long)]
    pub fresh: bool,
    /// Export what the available shards have (sent as skip_unavailable_shards=true)
    #[arg(long)]
    pub allow_partial: bool,
    /// After writing the file, print its header and first N rows as TSV (csv only)
    #[arg(long, value_name = "N")]
    pub head: Option<usize>,
    #[command(subcommand)]
    pub command: Option<LogsCommand>,
}

#[derive(Subcommand)]
pub enum LogsCommand {
    /// Show whether the Logs API is available
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs logs status
  appmetrica-cli-rs logs status --raw")]
    Status,
    /// List the app's queued and running exports
    ///
    /// Logs API reference: "List of active export requests".
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs logs queue --app 1234567
  appmetrica-cli-rs logs queue --app 1234567 --json")]
    Queue,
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
        // The value is not quoted: it may be a secret pasted in the wrong place.
        _ => Err("expected KEY=VALUE".to_string()),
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
    fn ids_split_outside_fills() {
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(split_ids(&v(&["a,b", "c"])), v(&["a", "b", "c"]));
        assert_eq!(
            split_ids(&v(&["ym:ce2:sumParamValues{'a,b'},ym:ce:allEvents"])),
            v(&["ym:ce2:sumParamValues{'a,b'}", "ym:ce:allEvents"])
        );
        assert_eq!(split_ids(&v(&["a,,b"])), v(&["a", "", "b"]));
        // An unclosed fill keeps the rest together.
        assert_eq!(split_ids(&v(&["x{'a,b"])), v(&["x{'a,b"]));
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
