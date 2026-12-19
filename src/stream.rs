//! Data Stream reads: stream status, one window's file, export settings (API host).

use std::path::PathBuf;

use chrono::DateTime;
use clap::{Args, Subcommand, ValueEnum};
use serde_json::Value;

use crate::client::{Client, excerpt};
use crate::error::{AppError, ErrorKind};
use crate::logs::{self, Count, Output};
use crate::output::{Cell, Table};

pub const ACCESS_HINT: &str = "Data Stream must be on for the organization (AppMetrica: organization settings → Data Stream) and configured for the app (check: appmetrica-cli-rs stream settings); also check the token: appmetrica-cli-rs auth status";
const CUT_HINT: &str = "the download was cut; run the same command again";

#[derive(Subcommand)]
pub enum StreamCommand {
    /// Streams and their 5-minute windows (the `window` column is the value for --window)
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs stream status --app 1234567")]
    Status,
    /// Download one window's file (CSV or JSON, as set in the stream settings)
    #[command(after_help = "\
Windows are 5 minutes long and kept 7 days; the last two still grow, so take windows older than
10 minutes. At most 10 downloads in parallel.

Examples:
  appmetrica-cli-rs stream download --app 1234567 --type event --window 1767225600 -o events.csv
  appmetrica-cli-rs stream download --app 1234567 --type crash --window 1767225600 -o - | head")]
    Download(DownloadArgs),
    /// Data Stream export settings: on/off, format and field count per data type
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs stream settings --app 1234567
  appmetrica-cli-rs stream settings --app 1234567 --raw")]
    Settings,
}

#[derive(Args)]
pub struct DownloadArgs {
    /// Data type of the stream
    #[arg(long = "type", value_enum, value_name = "DATA_TYPE")]
    pub data_type: DataType,
    /// Window start, unix seconds, as listed by `stream status`
    #[arg(long, value_name = "UNIX_SECONDS")]
    pub window: u64,
    /// Output file (written to a temporary FILE.<id>.part, renamed when complete), or - for stdout
    #[arg(short, long, value_name = "FILE")]
    pub output: PathBuf,
}

#[derive(Clone, Copy, ValueEnum)]
#[value(rename_all = "snake_case")]
pub enum DataType {
    Event,
    Installation,
    SessionStart,
    SessionEnd,
    PushToken,
    Crash,
    Error,
    Click,
    Revenue,
    Ecommerce,
    AdRevenue,
    AttributedEvent,
    Deeplink,
}

impl DataType {
    fn as_str(self) -> String {
        self.to_possible_value()
            .map(|v| v.get_name().to_string())
            .unwrap_or_default()
    }
}

/// A table builder for `emit`.
pub type BuildTable = fn(&Value) -> Result<Table, AppError>;

pub fn status_path(app: u64) -> String {
    format!("/datastream/v1/application/{app}/status")
}

pub fn data_path(app: u64) -> String {
    format!("/datastream/v1/application/{app}/data")
}

pub fn settings_path(app: u64) -> String {
    format!("/management/v1/application/{app}/datastream/settings")
}

/// `-o` for `stream download`, checked before any request.
pub fn output(args: &DownloadArgs, json: bool, raw: bool) -> Result<Output, AppError> {
    if json || raw {
        return Err(
            AppError::usage("--json and --raw do not apply to stream download")
                .with_hint("the file is written as the server sends it"),
        );
    }
    let out = if args.output.as_os_str() == "-" {
        Output::Stdout
    } else {
        Output::File(args.output.clone())
    };
    logs::check_output(&out)?;
    Ok(out)
}

/// A 401/403 from a Data Stream or Push read: never echo a non-JSON (HTML) body; add `hint`.
pub fn access_error(e: AppError, hint: &str) -> AppError {
    if e.kind != ErrorKind::Token {
        return e;
    }
    AppError::token(strip_markup(e.message)).with_hint(hint)
}

/// A `stream status`/`stream settings` error: 401/403 as `access_error`, 404 with the same hint;
/// a markup body is never shown, whatever the status.
pub fn read_error(e: AppError) -> AppError {
    let e = AppError {
        message: strip_markup(e.message),
        ..e
    };
    if e.kind == ErrorKind::Api && e.message.starts_with("HTTP 404") {
        return e.with_hint(ACCESS_HINT);
    }
    access_error(e, ACCESS_HINT)
}

/// `HTTP nnn: <html>…` → `HTTP nnn (no JSON body)`; other messages unchanged.
pub fn strip_markup(message: String) -> String {
    match message.split_once(": ") {
        Some((status, text)) if looks_like_markup(text) => format!("{status} (no JSON body)"),
        _ => message,
    }
}

fn looks_like_markup(text: &str) -> bool {
    let t = text.trim_start();
    t.starts_with('<') || t.to_ascii_lowercase().contains("<html")
}

/// Downloads one window into `out`; returns bytes written (`None` when stdout closed early).
pub fn download(
    client: &Client,
    app: u64,
    args: &DownloadArgs,
    out: &Output,
) -> Result<Option<u64>, AppError> {
    let query = [
        ("data_type", args.data_type.as_str()),
        ("stream_window_timestamp", args.window.to_string()),
    ];
    let headers = [("Accept", "*/*".to_string())];
    let mut response = client.get_raw(&data_path(app), &query, &headers)?;
    let status = response.status;
    match status {
        200 => {
            let mut body =
                logs::checked_body(&mut response, logs::Expect::Stream).map_err(cut_hint)?;
            let written = logs::write_stream(&mut body, out, Count::Nothing).map_err(cut_hint)?;
            Ok((!written.closed_early).then_some(written.bytes))
        }
        401 | 403 => {
            let message = format!(
                "HTTP {status}: {}",
                excerpt(&client.error_message(&mut response))
            );
            Err(access_error(AppError::token(message), ACCESS_HINT))
        }
        404 => Err(AppError::api(format!(
            "HTTP 404: no data for window {} ({})",
            args.window,
            args.data_type.as_str()
        ))
        .with_hint(format!(
            "pick a window from: appmetrica-cli-rs stream status --app {app}"
        ))),
        420 | 429 => Err(AppError::quota(format!("HTTP {status}"))
            .with_hint("at most 10 downloads in parallel; wait and run again")),
        500..=599 => Err(AppError::network(format!("HTTP {status}"))
            .with_hint("a server error; 503 may pass on a repeat, 500 will not")),
        _ => {
            let message = client.error_message(&mut response);
            let error = AppError::api(strip_markup(format!(
                "HTTP {status}: {}",
                excerpt(&message)
            )));
            Err(if status == 400 {
                error.with_hint("400 can also mean the monthly Data Stream event limit is used up (it resets on the 1st); check --type and --window")
            } else {
                error
            })
        }
    }
}

/// A cut body (a network error with no hint) gets the run-again hint; a local write error
/// keeps its own (free space, rename).
fn cut_hint(e: AppError) -> AppError {
    if e.kind == ErrorKind::Network && e.hint.is_none() {
        e.with_hint(CUT_HINT)
    } else {
        e
    }
}

fn unexpected(what: &str) -> AppError {
    AppError::network(format!("unexpected response (no `{what}`)"))
}

fn utc(seconds: &Value) -> Cell {
    seconds
        .as_i64()
        .and_then(|s| DateTime::from_timestamp(s, 0))
        .map_or(Cell::Null, |t| {
            Cell::Str(t.format("%Y-%m-%dT%H:%M:%SZ").to_string())
        })
}

/// `stream status`: one row per window, in the order sent.
pub fn status_table(body: &Value) -> Result<Table, AppError> {
    let streams = body
        .pointer("/status/streams")
        .and_then(Value::as_array)
        .ok_or_else(|| unexpected("status.streams"))?;
    let mut rows = Vec::new();
    for stream in streams {
        let data_type = Cell::from_json(&stream["data_type"]);
        for w in stream["stream_windows"].as_array().into_iter().flatten() {
            rows.push(vec![
                data_type.clone(),
                Cell::from_json(&w["stream_window_timestamp"]),
                utc(&w["stream_window_timestamp"]),
                Cell::from_json(&w["event_count"]),
                Cell::from_json(&w["payload_bytes"]),
                Cell::from_json(&w["export_schema_id"]),
                utc(&w["update_timestamp"]),
            ]);
        }
    }
    let footer = if streams.is_empty() {
        "streams 0 — Data Stream may be off for this app: appmetrica-cli-rs stream settings"
            .to_string()
    } else {
        format!(
            "streams {}, windows {} · times UTC",
            streams.len(),
            rows.len()
        )
    };
    Ok(Table {
        columns: [
            "data_type",
            "window",
            "window_utc",
            "events",
            "bytes",
            "schema",
            "updated_utc",
        ]
        .map(String::from)
        .to_vec(),
        rows,
        totals: None,
        footer: vec![footer],
    })
}

/// `stream settings`: one row per data type; lists are shown as counts (`--raw` has them).
pub fn settings_table(body: &Value) -> Result<Table, AppError> {
    let settings = body
        .get("settings")
        .filter(|s| s.is_object())
        .ok_or_else(|| unexpected("settings"))?;
    let count = |v: &Value| {
        v.as_array()
            .map_or(Cell::Null, |a| Cell::Int(a.len() as i64))
    };
    let rows = settings["export_fields"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| {
            vec![
                Cell::from_json(&f["data_type"]),
                Cell::from_json(&f["enabled"]),
                Cell::from_json(&f["export_format"]),
                count(&f["fields"]),
                count(&f["include_events"]),
                count(&f["exclude_events"]),
                Cell::from_json(&f["event_attribution"]),
            ]
        })
        .collect();
    let enabled = match settings.get("ui_checkbox_enabled").and_then(Value::as_bool) {
        Some(b) => b.to_string(),
        None => "unknown".to_string(),
    };
    Ok(Table {
        columns: [
            "data_type",
            "enabled",
            "format",
            "fields",
            "include_events",
            "exclude_events",
            "attribution",
        ]
        .map(String::from)
        .to_vec(),
        rows,
        totals: None,
        footer: vec![format!("data stream enabled: {enabled}")],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn access_error_drops_markup_keeps_json_text() {
        let html = access_error(
            AppError::token("HTTP 403: <html><body>Forbidden</body></html>"),
            "h",
        );
        assert_eq!(html.message, "HTTP 403 (no JSON body)");
        assert_eq!(html.hint.as_deref(), Some("h"));
        let json = access_error(AppError::token("HTTP 401: unauthorized"), "h");
        assert_eq!(json.message, "HTTP 401: unauthorized");
        let other = access_error(AppError::api("HTTP 404: x"), "h");
        assert_eq!(other.hint, None);
        let page = read_error(AppError::api(
            "HTTP 404: <html><body>Not Found</body></html>",
        ));
        assert_eq!(page.message, "HTTP 404 (no JSON body)");
        assert_eq!(page.hint.as_deref(), Some(ACCESS_HINT));
        let bad = read_error(AppError::api("HTTP 400: <!DOCTYPE html><html></html>"));
        assert_eq!(bad.message, "HTTP 400 (no JSON body)");
    }

    #[test]
    fn cut_hint_keeps_write_hints() {
        let cut = cut_hint(AppError::network("body cut"));
        assert_eq!(cut.hint.as_deref(), Some(CUT_HINT));
        let full = cut_hint(AppError::network("disk full").with_hint("free some space"));
        assert_eq!(full.hint.as_deref(), Some("free some space"));
        let usage = cut_hint(AppError::usage("x"));
        assert_eq!(usage.hint, None);
    }

    #[test]
    fn data_type_names_are_the_api_values() {
        assert_eq!(DataType::SessionStart.as_str(), "session_start");
        assert_eq!(DataType::AttributedEvent.as_str(), "attributed_event");
    }

    #[test]
    fn status_rows_per_window() {
        let body = json!({"status":{"streams":[{"data_type":"event","stream_windows":[
            {"stream_window_timestamp":1767225600,"export_schema_id":2,"payload_bytes":10,"event_count":3,"update_timestamp":1767225900}]}],
            "export_fields":[]}});
        let t = status_table(&body).unwrap();
        assert_eq!(t.rows.len(), 1);
        assert_eq!(t.rows[0][2], Cell::Str("2026-01-01T00:00:00Z".into()));
        assert!(status_table(&json!({})).is_err());
    }
}
