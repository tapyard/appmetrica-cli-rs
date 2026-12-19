//! Management API commands: paths and the tables built from their bodies.

use serde_json::{Map, Value};

use crate::error::AppError;
use crate::output::{Cell, Table};
use crate::redact::allowlist_app;
use crate::report::Report;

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

/// `apps`: fixed columns from the allowlisted app objects. Also the shape check for `apps --raw`.
pub fn apps_table(body: &Value) -> Result<Table, AppError> {
    let list = body
        .get("applications")
        .and_then(Value::as_array)
        .filter(|list| list.iter().all(Value::is_object))
        .ok_or_else(|| unexpected("applications"))?;
    let rows: Vec<Vec<Cell>> = list
        .iter()
        .map(|app| {
            let app = allowlist_app(app);
            APPS_COLUMNS
                .iter()
                .map(|c| Cell::from_json(&app[*c]))
                .collect()
        })
        .collect();
    Ok(Table {
        columns: APPS_COLUMNS.iter().map(|c| c.to_string()).collect(),
        footer: vec![format!("rows {}", rows.len())],
        rows,
        totals: None,
    })
}

/// `app`: one `field`/`value` row per allowlisted field. Also the shape check for `app --raw`.
pub fn app_table(body: &Value) -> Result<Table, AppError> {
    let app = body
        .get("application")
        .filter(|a| a.is_object())
        .ok_or_else(|| unexpected("application"))?;
    Ok(fields_table(&allowlist_app(app)))
}

/// `logs status`: the body's fields as `field`/`value` rows.
pub fn status_table(body: &Value) -> Result<Table, AppError> {
    if !body.is_object() {
        return Err(AppError::network(
            "unexpected response (body is not an object)",
        ));
    }
    Ok(fields_table(body))
}

fn fields_table(object: &Value) -> Table {
    Table {
        columns: vec!["field".into(), "value".into()],
        rows: object
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| vec![Cell::Str(k.clone()), Cell::from_json(v)])
            .collect(),
        ..Table::default()
    }
}

/// A list body: the rows of its one list (found through nested objects), or the body itself as
/// one row. Columns are the union of item keys in first-seen order. When the API counts more
/// rows than it returned, the footer says so and appends `more` (how to get the rest), if any;
/// that item is also the report's warning, which stays under `-q`.
pub fn generic_report(body: &Value, more: Option<&str>) -> Report {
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
            .map(|item| {
                columns
                    .iter()
                    .map(|c| Cell::from_json(&item[c.as_str()]))
                    .collect()
            })
            .collect();
        Table {
            columns,
            rows,
            ..Table::default()
        }
    } else {
        Table {
            columns: vec![name.to_string()],
            rows: items
                .iter()
                .map(|item| vec![Cell::from_json(item)])
                .collect(),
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
    table.footer = vec![match (total, more) {
        (Some(total), Some(more)) => format!("rows {shown} of {total} — {more}"),
        (Some(total), None) => format!("rows {shown} of {total}"),
        (None, _) => format!("rows {shown}"),
    }];
    let warnings = if total.is_some() {
        table.footer.clone()
    } else {
        vec![]
    };
    Report { table, warnings }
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn generic_table(body: &Value, more: Option<&str>) -> Table {
        generic_report(body, more).table
    }

    #[test]
    fn generic_report_warns_only_when_rows_are_missing() {
        let cut = json!({"events":[{"name":"a"}],"totals":200});
        let report = generic_report(&cut, Some("add --limit"));
        assert_eq!(report.warnings, ["rows 1 of 200 — add --limit"]);
        assert_eq!(report.table.footer, report.warnings);
        assert_eq!(generic_report(&cut, None).warnings, ["rows 1 of 200"]);

        let whole = json!({"events":[{"name":"a"}],"totals":1});
        let report = generic_report(&whole, Some("add --limit"));
        assert!(report.warnings.is_empty());
        assert_eq!(report.table.footer, ["rows 1"]);
    }

    #[test]
    fn generic_table_walks_to_the_single_nested_list() {
        let body = json!({"partners":{"total_rows":3,"partners":[
            {"id":1,"name":"a"},{"id":2,"type":"x","tags":["t"]}]}});
        let t = generic_table(&body, Some("add --limit"));
        assert_eq!(t.columns, ["id", "name", "type", "tags"]);
        assert_eq!(
            t.rows,
            [
                vec![Cell::Int(1), Cell::Str("a".into()), Cell::Null, Cell::Null],
                vec![
                    Cell::Int(2),
                    Cell::Null,
                    Cell::Str("x".into()),
                    Cell::Str("[\"t\"]".into())
                ],
            ]
        );
        assert_eq!(t.footer, ["rows 2 of 3 — add --limit"]);
        assert_eq!(generic_table(&body, None).footer, ["rows 2 of 3"]);
    }

    #[test]
    fn generic_table_scalar_list_and_plain_object() {
        let t = generic_table(
            &json!({"events_info":{"events":["A_","B_"],"totals":2}}),
            Some("add --limit"),
        );
        assert_eq!(t.columns, ["events"]);
        assert_eq!(t.rows.len(), 2);
        assert_eq!(t.footer, ["rows 2"]);

        let t = generic_table(&json!({"id":1,"name":"a"}), None);
        assert_eq!(t.columns, ["id", "name"]);
        assert_eq!(t.rows, [vec![Cell::Int(1), Cell::Str("a".into())]]);
    }

    #[test]
    fn status_table_keeps_every_field() {
        let t = status_table(&json!({"logs_api_availability_status":"enabled","partial":["x"]}))
            .unwrap();
        assert_eq!(t.columns, ["field", "value"]);
        assert_eq!(
            t.rows,
            [
                vec![
                    Cell::Str("logs_api_availability_status".into()),
                    Cell::Str("enabled".into())
                ],
                vec![Cell::Str("partial".into()), Cell::Str("[\"x\"]".into())],
            ]
        );
        assert!(status_table(&json!([1])).is_err());
    }

    #[test]
    fn generic_table_two_lists_is_one_row() {
        let t = generic_table(&json!({"a":[1],"b":[2]}), None);
        assert_eq!(t.columns, ["a", "b"]);
        assert_eq!(
            t.rows,
            [vec![Cell::Str("[1]".into()), Cell::Str("[2]".into())]]
        );
    }

    #[test]
    fn app_shapes_missing_are_network_errors() {
        assert!(apps_table(&json!({})).is_err());
        assert!(apps_table(&json!({"applications":{"x":{"id":1}}})).is_err());
        assert!(apps_table(&json!({"applications":[[{"id":1}]]})).is_err());
        assert!(app_table(&json!({"application":[]})).is_err());
    }
}
