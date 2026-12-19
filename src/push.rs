//! Push API reads on the push host (`APPMETRICA_PUSH_HOST`, else push.api.appmetrica.yandex.net).

use clap::Subcommand;
use serde_json::Value;

use crate::error::{AppError, ErrorKind};
use crate::output::{Cell, Table};

pub const GROUPS_PATH: &str = "/push/v1/management/groups";
pub const ACCESS_HINT: &str = "the token or login has no Push API rights for this app (AppMetrica: app settings → Access; the docs ask for a token with appmetrica:read and appmetrica:write); check: appmetrica-cli-rs auth status";

#[derive(Subcommand)]
pub enum PushCommand {
    /// The app's push groups (id, name, send rate)
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs push groups --app 1234567")]
    Groups,
    /// Status of one push dispatch by its transfer id
    #[command(after_help = "\
Examples:
  appmetrica-cli-rs push status 1234567
  appmetrica-cli-rs push status 1234567 --raw")]
    Status {
        /// The dispatch id returned when it was sent
        #[arg(value_name = "TRANSFER_ID")]
        transfer_id: u64,
    },
}

pub fn status_path(transfer_id: u64) -> String {
    format!("/push/v1/status/{transfer_id}")
}

/// A push read error with the hint for its status: 401/403 → rights, 404 → `not_found`.
pub fn read_error(e: AppError, not_found: &str) -> AppError {
    let e = AppError {
        message: crate::stream::strip_markup(e.message),
        ..e
    };
    if e.kind == ErrorKind::Api && e.message.starts_with("HTTP 404") {
        return e.with_hint(not_found.to_string());
    }
    crate::stream::access_error(e, ACCESS_HINT)
}

/// `push status`: the transfer's fields as `field`/`value` rows; `errors` joined by `; `.
pub fn status_table(body: &Value) -> Result<Table, AppError> {
    let transfer = body
        .get("transfer")
        .and_then(Value::as_object)
        .ok_or_else(|| AppError::network("unexpected response (no `transfer`)"))?;
    let rows = transfer
        .iter()
        .map(|(k, v)| {
            let value = match v.as_array() {
                Some(items) if items.iter().all(Value::is_string) => Cell::Str(
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("; "),
                ),
                _ => Cell::from_json(v),
            };
            vec![Cell::Str(k.clone()), value]
        })
        .collect();
    Ok(Table {
        columns: vec!["field".into(), "value".into()],
        rows,
        ..Table::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn status_joins_errors() {
        let t = status_table(&json!({"transfer":{"id":1,"status":"failed","errors":["a","b"]}}))
            .unwrap();
        assert_eq!(t.rows[2][1], Cell::Str("a; b".into()));
        assert!(status_table(&json!({"x":1})).is_err());
    }

    #[test]
    fn not_found_gets_its_hint() {
        let e = read_error(AppError::api("HTTP 404: none"), "nf");
        assert_eq!(e.hint.as_deref(), Some("nf"));
    }
}
