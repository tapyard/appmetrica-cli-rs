//! Management API commands: paths and the tables built from their bodies.

use serde_json::{Map, Value};

use crate::error::AppError;
use crate::output::{Cell, Table};
use crate::redact::allowlist_app;

pub const APPS_PATH: &str = "/management/v1/applications";
pub const CATEGORIES_PATH: &str = "/management/v1/metadata/application/categories";
pub const PARTNERS_PATH: &str = "/management/v1/tracking/partners";
pub const EVENTS_PATH: &str = "/v1/traffic/sources/events";
pub const LOGS_STATUS_PATH: &str = "/management/v1/logsapi/status";

pub fn app_path(id: u64) -> String {
    format!("/management/v1/application/{id}")
}

pub fn certs_path(id: u64) -> String {
    format!("/management/v1/application/{id}/events_certs_fingerprints/android")
}

const APPS_COLUMNS: [&str; 5] = ["id", "name", "permission", "time_zone_name", "create_date"];

fn unexpected(what: &str) -> AppError {
    AppError::network(format!("unexpected response (no `{what}` in the body)"))
}

/// The body with every app object under `applications`/`application` reduced to the allowlist.
pub fn allowlist_apps(body: &Value) -> Value {
    let mut body = body.clone();
    if let Some(list) = body.get_mut("applications").and_then(Value::as_array_mut) {
        for app in list.iter_mut() {
            *app = allowlist_app(app);
        }
    }
    if let Some(app) = body.get_mut("application") {
        *app = allowlist_app(app);
    }
    body
}

/// `apps`: fixed columns from the allowlisted app objects.
pub fn apps_table(body: &Value) -> Result<Table, AppError> {
    let list = body
        .get("applications")
        .and_then(Value::as_array)
        .ok_or_else(|| unexpected("applications"))?;
    let rows: Vec<Vec<Cell>> = list
        .iter()
        .map(|app| {
            let app = allowlist_app(app);
            APPS_COLUMNS.iter().map(|c| cell(&app[*c])).collect()
        })
        .collect();
    Ok(Table {
        columns: APPS_COLUMNS.iter().map(|c| c.to_string()).collect(),
        footer: vec![format!("rows: {}", rows.len())],
        rows,
        totals: None,
    })
}

/// `app`: one `field`/`value` row per allowlisted field.
pub fn app_table(body: &Value) -> Result<Table, AppError> {
    let app = body
        .get("application")
        .filter(|a| a.is_object())
        .ok_or_else(|| unexpected("application"))?;
    let Value::Object(fields) = allowlist_app(app) else {
        unreachable!("allowlist_app keeps objects as objects")
    };
    Ok(Table {
        columns: vec!["field".into(), "value".into()],
        rows: fields
            .iter()
            .map(|(k, v)| vec![Cell::Str(k.clone()), cell(v)])
            .collect(),
        ..Table::default()
    })
}

/// Any other body: the rows of its one list (found through nested objects), or the body
/// itself as one row. Columns are the union of item keys in first-seen order (keys within one
/// object come sorted: serde_json is built without `preserve_order`).
pub fn generic_table(body: &Value) -> Table {
    let (name, items, parent) = match find_list(body, "value", None) {
        Some(found) => found,
        None => ("value", std::slice::from_ref(body), None),
    };
    let mut table = if items.iter().all(Value::is_object) && !items.is_empty() {
        let mut columns: Vec<String> = Vec::new();
        for item in items.iter().filter_map(Value::as_object) {
            for key in item.keys() {
                if !columns.contains(key) {
                    columns.push(key.clone());
                }
            }
        }
        let rows = items
            .iter()
            .map(|item| columns.iter().map(|c| cell(&item[c.as_str()])).collect())
            .collect();
        Table {
            columns,
            rows,
            ..Table::default()
        }
    } else {
        Table {
            columns: vec![name.to_string()],
            rows: items.iter().map(|item| vec![cell(item)]).collect(),
            ..Table::default()
        }
    };
    let shown = table.rows.len();
    let total = parent
        .and_then(|p| {
            ["total_rows", "totals", "total"]
                .iter()
                .find_map(|k| p.get(*k))
        })
        .and_then(Value::as_u64)
        .filter(|&t| t != shown as u64);
    table.footer = vec![match total {
        Some(total) => format!("rows: {shown} of {total}"),
        None => format!("rows: {shown}"),
    }];
    table
}

type Found<'a> = (&'a str, &'a [Value], Option<&'a Map<String, Value>>);

/// The only array reachable through object fields, with its key and the object holding it.
fn find_list<'a>(
    v: &'a Value,
    name: &'a str,
    parent: Option<&'a Map<String, Value>>,
) -> Option<Found<'a>> {
    match v {
        Value::Array(items) => Some((name, items, parent)),
        Value::Object(map) => {
            let mut found = map
                .iter()
                .filter_map(|(k, child)| find_list(child, k, Some(map)));
            let first = found.next()?;
            found.next().is_none().then_some(first)
        }
        _ => None,
    }
}

fn cell(v: &Value) -> Cell {
    match v {
        Value::Null => Cell::Null,
        Value::Bool(b) => Cell::Str(b.to_string()),
        Value::Number(n) => match (n.as_i64(), n.as_f64()) {
            (Some(i), _) => Cell::Int(i),
            (None, Some(f)) => Cell::Num(f),
            (None, None) => Cell::Str(n.to_string()),
        },
        Value::String(s) => Cell::Str(s.clone()),
        nested => Cell::Str(nested.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn generic_table_walks_to_the_single_nested_list() {
        let body = json!({"partners":{"total_rows":3,"partners":[
            {"id":1,"name":"a"},{"id":2,"type":"x","tags":["t"]}]}});
        let t = generic_table(&body);
        assert_eq!(t.columns, ["id", "name", "tags", "type"]);
        assert_eq!(
            t.rows,
            [
                vec![Cell::Int(1), Cell::Str("a".into()), Cell::Null, Cell::Null],
                vec![
                    Cell::Int(2),
                    Cell::Null,
                    Cell::Str("[\"t\"]".into()),
                    Cell::Str("x".into())
                ],
            ]
        );
        assert_eq!(t.footer, ["rows: 2 of 3"]);
    }

    #[test]
    fn generic_table_scalar_list_and_plain_object() {
        let t = generic_table(&json!({"events_info":{"events":["A_","B_"],"totals":2}}));
        assert_eq!(t.columns, ["events"]);
        assert_eq!(t.rows.len(), 2);
        assert_eq!(t.footer, ["rows: 2"]);

        let t = generic_table(&json!({"logs_api_availability_status":"enabled"}));
        assert_eq!(t.columns, ["logs_api_availability_status"]);
        assert_eq!(t.rows, [vec![Cell::Str("enabled".into())]]);
    }

    #[test]
    fn generic_table_two_lists_is_one_row() {
        let t = generic_table(&json!({"a":[1],"b":[2]}));
        assert_eq!(t.columns, ["a", "b"]);
        assert_eq!(
            t.rows,
            [vec![Cell::Str("[1]".into()), Cell::Str("[2]".into())]]
        );
    }

    #[test]
    fn app_shapes_missing_are_network_errors() {
        assert!(apps_table(&json!({})).is_err());
        assert!(app_table(&json!({"application":[]})).is_err());
    }
}
