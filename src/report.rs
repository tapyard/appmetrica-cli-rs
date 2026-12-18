//! Reporting API (`report`, `series`, `drill`): query parameters and the tables built from the
//! three response shapes, with honest footers.

use chrono::{Datelike, Days, Months, NaiveDate, NaiveTime};
use serde_json::Value;

use crate::cli::{Group, PageArgs, QueryArgs};
use crate::error::AppError;
use crate::output::{Cell, Table};

pub const DATA_PATH: &str = "/stat/v1/data";
pub const BYTIME_PATH: &str = "/stat/v1/data/bytime";
pub const DRILLDOWN_PATH: &str = "/stat/v1/data/drilldown";

/// A table plus the footer items that stay under `-q` (sampling and truncation), in order.
pub struct Report {
    pub table: Table,
    pub warnings: Vec<String>,
}

/// Query parameters; options not given are not sent. `page` is `None` for `series`.
pub fn query(app: u64, q: &QueryArgs, page: Option<&PageArgs>) -> Vec<(&'static str, String)> {
    let mut out = vec![("ids", app.to_string()), ("metrics", q.metrics.join(","))];
    if !q.dimensions.is_empty() {
        out.push(("dimensions", q.dimensions.join(",")));
    }
    if let Some(f) = &q.filters {
        out.push(("filters", f.clone()));
    }
    if let Some(sort) = page.and_then(|p| p.sort.clone()) {
        out.push(("sort", sort));
    }
    out.push(("date1", q.from.clone()));
    out.push(("date2", q.to.clone()));
    if let Some(p) = page {
        out.push(("limit", p.limit.to_string()));
        if let Some(offset) = p.offset {
            out.push(("offset", offset.to_string()));
        }
    }
    for (key, value) in [
        ("accuracy", &q.accuracy),
        ("timezone", &q.timezone),
        ("lang", &q.lang),
    ] {
        if let Some(v) = value {
            out.push((key, v.clone()));
        }
    }
    if q.include_undefined {
        out.push(("include_undefined", "true".into()));
    }
    out
}

/// The depth `--parent-id` points at: a JSON array of strings/numbers shorter than `-d`.
pub fn parent_depth(parent_id: Option<&str>, dimensions: usize) -> Result<usize, AppError> {
    let hint = "appmetrica-cli-rs drill --app 1234567 -m ym:ce:allEvents -d ym:ce:eventLabel,ym:ce:paramsLevel1 --parent-id '[\"Purchase_\"]'";
    let depth = match parent_id {
        None => 0,
        Some(raw) => match serde_json::from_str::<Value>(raw) {
            Ok(Value::Array(items)) if items.iter().all(|v| v.is_string() || v.is_number()) => {
                items.len()
            }
            _ => {
                return Err(AppError::usage(
                    "--parent-id must be a JSON array of strings or numbers, e.g. '[\"Purchase_\"]'",
                )
                .with_hint(hint));
            }
        },
    };
    if depth >= dimensions {
        return Err(AppError::usage(format!(
            "--parent-id has {depth} ids but -d names {dimensions} dimensions; \
             it must name fewer ids than dimensions"
        ))
        .with_hint(hint));
    }
    Ok(depth)
}

/// `ym:ce:eventLabel` → `eventLabel`; other ids unchanged.
fn short(id: &str) -> String {
    match id.splitn(3, ':').collect::<Vec<_>>()[..] {
        ["ym", _, name] => name.to_string(),
        _ => id.to_string(),
    }
}

fn unexpected(what: &str) -> AppError {
    AppError::network(format!("unexpected response ({what})"))
}

/// A dimension object as text: `name`, else `id`, else empty.
fn dim_text(dim: &Value) -> String {
    match (&dim["name"], &dim["id"]) {
        (Value::String(s), _) => s.clone(),
        (Value::Null, Value::Null) => String::new(),
        (Value::Null, Value::String(s)) => s.clone(),
        (Value::Null, other) => other.to_string(),
        (other, _) => other.to_string(),
    }
}

fn dim_cell(dim: &Value) -> Cell {
    match dim_text(dim) {
        s if s.is_empty() => Cell::Null,
        s => Cell::Str(s),
    }
}

fn rows_of(body: &Value) -> Result<&Vec<Value>, AppError> {
    body.get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| unexpected("no `data` array in the body"))
}

fn metric_values(row: &Value, metrics: usize) -> Result<&Vec<Value>, AppError> {
    row.get("metrics")
        .and_then(Value::as_array)
        .filter(|m| m.len() == metrics)
        .ok_or_else(|| unexpected("a row's `metrics` does not match the requested metrics"))
}

/// A metric value as the API sends it: a number or null.
fn is_value(v: &Value) -> bool {
    v.is_number() || v.is_null()
}

/// The API's count of rows or series as text, `~M` when it rounded the count.
fn total_of(body: &Value) -> Option<(u64, String)> {
    let total = body.get("total_rows").and_then(Value::as_u64)?;
    let tilde = if body["total_rows_rounded"] == Value::Bool(true) {
        "~"
    } else {
        ""
    };
    Some((total, format!("{tilde}{total}")))
}

/// `report` (`dims` = `-d`) and `drill` (`drill_depth` = the level shown) tables.
pub fn data_to_table(
    body: &Value,
    q: &QueryArgs,
    page: &PageArgs,
    drill_depth: Option<usize>,
) -> Result<Report, AppError> {
    let mut columns: Vec<String> = match drill_depth {
        Some(depth) => vec![short(&q.dimensions[depth]), "id".into()],
        None => q.dimensions.iter().map(|d| short(d)).collect(),
    };
    let leading = columns.len();
    columns.extend(q.metrics.iter().map(|m| short(m)));
    let mut rows = Vec::new();
    for row in rows_of(body)? {
        let mut cells = match drill_depth {
            Some(_) => {
                let dim = row
                    .get("dimension")
                    .filter(|d| d.is_object())
                    .ok_or_else(|| unexpected("a drilldown row has no `dimension` object"))?;
                vec![dim_cell(dim), Cell::from_json(&dim["id"])]
            }
            None => {
                let dims = row
                    .get("dimensions")
                    .and_then(Value::as_array)
                    .filter(|d| d.len() == q.dimensions.len() && d.iter().all(Value::is_object))
                    .ok_or_else(|| {
                        unexpected("a row's `dimensions` does not match the requested dimensions")
                    })?;
                dims.iter().map(dim_cell).collect()
            }
        };
        let values = metric_values(row, q.metrics.len())?;
        if !values.iter().all(is_value) {
            return Err(unexpected("a metric value is not a number"));
        }
        cells.extend(values.iter().map(Cell::from_json));
        rows.push(cells);
    }
    let totals = match body.get("totals") {
        None | Some(Value::Null) => None,
        Some(Value::Array(t)) if t.is_empty() => None,
        Some(Value::Array(t)) if t.len() == q.metrics.len() && t.iter().all(is_value) => {
            let mut cells = vec![Cell::Null; leading];
            cells.extend(t.iter().map(Cell::from_json));
            Some(cells)
        }
        Some(_) => {
            return Err(unexpected("`totals` does not match the requested metrics"));
        }
    };
    let count = rows_item(rows.len(), page, body);
    let (footer, warnings) = footer(body, count);
    Ok(Report {
        table: Table {
            columns,
            rows,
            totals,
            footer,
        },
        warnings,
    })
}

/// `series`: one metric → wide (`date` + a column per series); several → long
/// (`date`, dims…, `metric`, `value`).
pub fn bytime_to_table(body: &Value, q: &QueryArgs, group: Group) -> Result<Report, AppError> {
    let data = rows_of(body)?;
    let expected = data
        .first()
        .and_then(|row| row["metrics"][0].as_array())
        .map(Vec::len);
    let labels = axis(body, group, expected)?;
    let mut series = Vec::with_capacity(data.len());
    for row in data {
        let dims = row
            .get("dimensions")
            .and_then(Value::as_array)
            .filter(|d| d.len() == q.dimensions.len() && d.iter().all(Value::is_object))
            .ok_or_else(|| {
                unexpected("a series' `dimensions` does not match the requested dimensions")
            })?;
        let values = metric_values(row, q.metrics.len())?
            .iter()
            .map(|m| {
                m.as_array()
                    .filter(|v| v.len() == labels.len() && v.iter().all(is_value))
                    .ok_or_else(|| unexpected("series values do not match the time axis"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        series.push((dims, values));
    }

    let (columns, rows) = if q.metrics.len() == 1 {
        let mut columns = vec!["date".to_string()];
        columns.extend(series.iter().map(|(dims, _)| {
            if dims.is_empty() {
                short(&q.metrics[0])
            } else {
                dims.iter().map(dim_text).collect::<Vec<_>>().join(" / ")
            }
        }));
        let rows = labels
            .iter()
            .enumerate()
            .map(|(i, label)| {
                let mut row = vec![Cell::Str(label.clone())];
                row.extend(series.iter().map(|(_, v)| Cell::from_json(&v[0][i])));
                row
            })
            .collect();
        (columns, rows)
    } else {
        let mut columns = vec!["date".to_string()];
        columns.extend(q.dimensions.iter().map(|d| short(d)));
        columns.extend(["metric".to_string(), "value".to_string()]);
        let mut rows = Vec::new();
        for (i, label) in labels.iter().enumerate() {
            for (dims, values) in &series {
                for (metric, v) in q.metrics.iter().zip(values) {
                    let mut row = vec![Cell::Str(label.clone())];
                    row.extend(dims.iter().map(dim_cell));
                    row.push(Cell::Str(short(metric)));
                    row.push(Cell::from_json(&v[i]));
                    rows.push(row);
                }
            }
        }
        (columns, rows)
    };

    let shown = series.len();
    let count = match total_of(body) {
        Some((total, text)) if (shown as u64) < total => {
            (format!("series {shown} of {text} — add --top"), true)
        }
        Some((_, text)) => (format!("series {shown} of {text}"), false),
        None => (format!("series {shown}"), false),
    };
    let (footer, warnings) = footer(body, count);
    Ok(Report {
        table: Table {
            columns,
            rows,
            totals: None,
            footer,
        },
        warnings,
    })
}

/// Most labels a computed axis may have when there is no data to compare it with.
const MAX_AXIS: usize = 100_000;

/// Interval labels: from `time_intervals` (start of each) when present, else computed from
/// `query.date1..date2` and `group`. Hours read `YYYY-MM-DD HH:00`. A computed axis longer than
/// `expected` (the data's interval count, if any) is an error, found before it is fully built.
fn axis(body: &Value, group: Group, expected: Option<usize>) -> Result<Vec<String>, AppError> {
    if let Some(intervals) = body.get("time_intervals") {
        let intervals = intervals
            .as_array()
            .ok_or_else(|| unexpected("`time_intervals` is not an array"))?;
        return intervals
            .iter()
            .map(|iv| {
                let start = match iv {
                    Value::Array(pair) if pair.len() == 2 && pair.iter().all(Value::is_string) => {
                        pair[0].as_str()
                    }
                    other => other.as_str(),
                };
                start
                    .and_then(|s| label(s, group))
                    .ok_or_else(|| unexpected("a `time_intervals` item is malformed"))
            })
            .collect();
    }
    let date = |key: &str| {
        body["query"][key]
            .as_str()
            .and_then(canonical_date)
            .ok_or_else(|| unexpected(&format!("no `query.{key}` date and no `time_intervals`")))
    };
    let (from, to) = (date("date1")?, date("date2")?);
    let cap = expected.unwrap_or(MAX_AXIS);
    let mut labels = Vec::new();
    let mut day = from;
    while day <= to {
        let next = match group {
            Group::Hour => {
                labels.extend((0..24).map(|h| format!("{day} {h:02}:00")));
                day.checked_add_days(Days::new(1))
            }
            Group::Day => {
                labels.push(day.to_string());
                day.checked_add_days(Days::new(1))
            }
            // Weeks start on Monday; the first interval starts at date1.
            Group::Week => {
                labels.push(day.to_string());
                let days = 7 - u64::from(day.weekday().num_days_from_monday());
                day.checked_add_days(Days::new(days))
            }
            Group::Month => {
                labels.push(day.to_string());
                day.with_day(1)
                    .and_then(|first| first.checked_add_months(Months::new(1)))
            }
        };
        if labels.len() > cap {
            return Err(unexpected("the time axis does not match the series values"));
        }
        match next {
            Some(next) => day = next,
            None => break,
        }
    }
    Ok(labels)
}

/// A `YYYY-MM-DD` date written exactly that way.
fn canonical_date(s: &str) -> Option<NaiveDate> {
    let date = NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()?;
    (s.len() == 10 && date.format("%Y-%m-%d").to_string() == s).then_some(date)
}

/// An interval start as a label: its date, plus the hour (00–23) for `group=hour`.
fn label(start: &str, group: Group) -> Option<String> {
    let date = start.get(..10)?;
    canonical_date(date)?;
    if group != Group::Hour {
        return Some(date.to_string());
    }
    let sep = start.get(10..11)?;
    // The time is `HH`, `HH:MM` or `HH:MM:SS` with a two-digit hour 00–23.
    let time = start.get(11..)?;
    let hour = time.get(..2)?;
    let valid = (sep == " " || sep == "T")
        && hour.bytes().all(|b| b.is_ascii_digit())
        && hour.parse::<u8>().is_ok_and(|h| h < 24)
        && (time.len() == 2
            || ["%H:%M", "%H:%M:%S"]
                .iter()
                .any(|f| NaiveTime::parse_from_str(time, f).is_ok() && time.as_bytes()[2] == b':'));
    valid.then(|| format!("{date} {hour}:00"))
}

/// `rows …`: `rows N of M`; with ` — add --offset/--limit` and the shown range when rows are
/// missing (`~M` when the API rounded the total, `?` when it sent none but the page is partial:
/// an offset above 1 or a full page). The bool marks a warning that survives `-q`.
fn rows_item(shown: usize, page: &PageArgs, body: &Value) -> (String, bool) {
    let offset = page.offset.unwrap_or(1);
    let total = total_of(body);
    let complete = offset == 1
        && match &total {
            Some((total, _)) => shown as u64 >= *total,
            None => (shown as u64) < u64::from(page.limit),
        };
    match (complete, total) {
        (true, Some((_, text))) => (format!("rows {shown} of {text}"), false),
        (true, None) => (format!("rows {shown}"), false),
        (false, total) => {
            let text = total.map_or_else(|| "?".to_string(), |(_, text)| text);
            let range = if shown == 0 {
                "0".to_string()
            } else {
                let first = u64::from(offset);
                format!("{first}–{}", first + shown as u64 - 1)
            };
            (
                format!("rows {range} of {text} — add --offset/--limit"),
                true,
            )
        }
    }
}

/// Footer items after `totals`: the count item, period, accuracy, data lag. Returns all items
/// and the warnings among them.
fn footer(body: &Value, count: (String, bool)) -> (Vec<String>, Vec<String>) {
    let mut items = vec![count];
    if let (Some(d1), Some(d2)) = (
        body["query"]["date1"].as_str(),
        body["query"]["date2"].as_str(),
    ) {
        items.push((format!("period {d1}..{d2}"), false));
    }
    let share = body
        .get("sample_share")
        .and_then(Value::as_f64)
        .filter(|s| s.is_finite() && *s > 0.0 && *s <= 1.0);
    items.push(match (body["sampled"] == Value::Bool(true), share) {
        (false, _) | (true, Some(1.0)) => ("accuracy full".to_string(), false),
        (true, Some(s)) => (format!("SAMPLED share {s} — add --accuracy full"), true),
        (true, None) => ("SAMPLED share ? — add --accuracy full".to_string(), true),
    });
    if let Some(lag) = body
        .get("data_lag")
        .and_then(Value::as_u64)
        .filter(|l| *l > 0)
    {
        items.push((format!("data lag {lag}s"), false));
    }
    let warnings = items
        .iter()
        .filter(|(_, warn)| *warn)
        .map(|(s, _)| s.clone())
        .collect();
    (items.into_iter().map(|(s, _)| s).collect(), warnings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn q(metrics: &[&str], dims: &[&str]) -> QueryArgs {
        QueryArgs {
            metrics: metrics.iter().map(|s| s.to_string()).collect(),
            dimensions: dims.iter().map(|s| s.to_string()).collect(),
            filters: None,
            from: "7daysAgo".into(),
            to: "yesterday".into(),
            accuracy: None,
            timezone: None,
            include_undefined: false,
            lang: None,
        }
    }

    fn labels(d1: &str, d2: &str, group: Group) -> Vec<String> {
        axis(&json!({"query":{"date1":d1,"date2":d2}}), group, None).unwrap()
    }

    #[test]
    fn computed_axis_week_and_month_boundaries() {
        // 2026-12-09 is a Wednesday; weeks restart on Mondays.
        assert_eq!(
            labels("2026-12-09", "2026-12-21", Group::Week),
            ["2026-12-09", "2026-12-14", "2026-12-21"]
        );
        assert_eq!(
            labels("2026-12-14", "2026-12-20", Group::Week),
            ["2026-12-14"]
        );
        assert_eq!(
            labels("2026-11-20", "2027-01-05", Group::Month),
            ["2026-11-20", "2026-12-01", "2027-01-01"]
        );
        assert_eq!(
            labels("2026-12-30", "2027-01-01", Group::Day),
            ["2026-12-30", "2026-12-31", "2027-01-01"]
        );
        let hours = labels("2026-12-10", "2026-12-11", Group::Hour);
        assert_eq!(hours.len(), 48);
        assert_eq!(hours[0], "2026-12-10 00:00");
        assert_eq!(hours[47], "2026-12-11 23:00");
    }

    #[test]
    fn interval_labels() {
        let body = json!({"time_intervals":[["2026-12-10 07:00:00","2026-12-10 07:59:59"],
            "2026-12-10 08:00:00"]});
        assert_eq!(
            axis(&body, Group::Hour, None).unwrap(),
            ["2026-12-10 07:00", "2026-12-10 08:00"]
        );
        assert_eq!(
            axis(&body, Group::Day, None).unwrap(),
            ["2026-12-10", "2026-12-10"]
        );
        let bad = |intervals: Value, group: Group| {
            axis(&json!({ "time_intervals": intervals }), group, None).is_err()
        };
        assert!(bad(json!([[null]]), Group::Day));
        // A pair needs both ends.
        assert!(bad(json!([["2026-12-09 07:00:00"]]), Group::Day));
        assert!(bad(json!([["2026-12-09", "2026-12-09", "x"]]), Group::Day));
        // Hourly labels need a real hour.
        for start in [
            "2026-12-09 123:00:00",
            "2026-12-09 024:00:00",
            "2026-12-09 12:99:00",
            "2026-12-09 12x",
            "2026-12-09 99:00:00",
            "2026-12-09 24:00:00",
            "2026-12-09",
            "2026-12-09 x7:00:00",
        ] {
            assert!(bad(json!([[start, start]]), Group::Hour), "{start}");
        }
        assert!(bad(json!(["2026-13-01"]), Group::Day));
        for start in ["2026-12-09T23:00:00", "2026-12-09 23:00", "2026-12-09 23"] {
            assert!(!bad(json!([start]), Group::Hour), "{start}");
        }
    }

    #[test]
    fn computed_axis_rejects_bad_dates_and_bounds_length() {
        let axis_of = |d1: &str, d2: &str, group: Group, expected: Option<usize>| {
            axis(&json!({"query":{"date1":d1,"date2":d2}}), group, expected)
        };
        for date in [
            "+262142-12-31",
            "2026-1-9",
            "7daysAgo",
            "2026-12-09 00:00:00",
            "2026-02-30",
        ] {
            assert!(axis_of(date, date, Group::Day, None).is_err(), "{date}");
        }
        assert_eq!(
            axis_of("9999-12-31", "9999-12-31", Group::Month, None).unwrap(),
            ["9999-12-31"]
        );
        assert_eq!(
            axis_of("9999-12-31", "9999-12-31", Group::Hour, None)
                .unwrap()
                .len(),
            24
        );
        assert!(axis_of("0001-01-01", "9999-12-31", Group::Day, Some(3)).is_err());
        assert!(axis_of("0001-01-01", "9999-12-31", Group::Hour, None).is_err());
        assert_eq!(
            axis_of("2026-12-09", "2026-12-11", Group::Day, Some(3))
                .unwrap()
                .len(),
            3
        );
    }

    #[test]
    fn rows_item_pages() {
        let body =
            |total: u64, rounded: bool| json!({"total_rows": total, "total_rows_rounded": rounded});
        let cases = [
            (100, 1, body(100, false), "rows 100 of 100", false),
            (3, 1, body(3, false), "rows 3 of 3", false),
            (
                100,
                1,
                body(250, false),
                "rows 1–100 of 250 — add --offset/--limit",
                true,
            ),
            (
                100,
                101,
                body(250, false),
                "rows 101–200 of 250 — add --offset/--limit",
                true,
            ),
            (
                50,
                201,
                body(250, false),
                "rows 201–250 of 250 — add --offset/--limit",
                true,
            ),
            (
                0,
                301,
                body(250, false),
                "rows 0 of 250 — add --offset/--limit",
                true,
            ),
            (
                100,
                1,
                body(5000, true),
                "rows 1–100 of ~5000 — add --offset/--limit",
                true,
            ),
            (0, 1, body(0, false), "rows 0 of 0", false),
            (2, 1, json!({}), "rows 2", false),
            (
                1,
                2,
                json!({}),
                "rows 2–2 of ? — add --offset/--limit",
                true,
            ),
            (0, 5, json!({}), "rows 0 of ? — add --offset/--limit", true),
            (
                100,
                1,
                json!({}),
                "rows 1–100 of ? — add --offset/--limit",
                true,
            ),
        ];
        let page = |offset: u32| PageArgs {
            sort: None,
            limit: 100,
            offset: Some(offset),
        };
        for (shown, offset, body, text, warn) in cases {
            assert_eq!(
                rows_item(shown, &page(offset), &body),
                (text.to_string(), warn),
                "{text}"
            );
        }
        assert_eq!(
            rows_item(1, &page(u32::MAX), &body(1, false)).0,
            format!("rows {0}–{0} of 1 — add --offset/--limit", u32::MAX)
        );
    }

    #[test]
    fn footer_accuracy_items() {
        let (items, warnings) = footer(
            &json!({"query":{"date1":"2026-12-09","date2":"2026-12-15"},
                "sampled":true,"sample_share":0.1,"data_lag":120}),
            ("rows 1 of 1".into(), false),
        );
        assert_eq!(
            items,
            [
                "rows 1 of 1",
                "period 2026-12-09..2026-12-15",
                "SAMPLED share 0.1 — add --accuracy full",
                "data lag 120s"
            ]
        );
        assert_eq!(warnings, ["SAMPLED share 0.1 — add --accuracy full"]);

        for share in [json!(null), json!("x"), json!(0), json!(2)] {
            let (items, _) = footer(
                &json!({"sampled":true,"sample_share":share}),
                ("rows 1".into(), false),
            );
            assert_eq!(items[1], "SAMPLED share ? — add --accuracy full");
        }
        let (items, warnings) = footer(
            &json!({"sampled":false,"sample_share":1,"data_lag":0}),
            ("rows 1".into(), false),
        );
        assert_eq!(items, ["rows 1", "accuracy full"]);
        assert!(warnings.is_empty());
    }

    #[test]
    fn parent_depth_rules() {
        assert_eq!(parent_depth(None, 2).unwrap(), 0);
        assert_eq!(parent_depth(Some("[\"Purchase_\"]"), 2).unwrap(), 1);
        assert_eq!(parent_depth(Some("[12, \"a\"]"), 3).unwrap(), 2);
        for bad in ["Purchase_", "{\"a\":1}", "[[1]]", "[null]", "[\"a\""] {
            assert!(parent_depth(Some(bad), 3).is_err(), "{bad}");
        }
        assert!(parent_depth(Some("[\"a\"]"), 1).is_err());
        assert!(parent_depth(None, 0).is_err());
    }

    #[test]
    fn dimension_text_falls_back_to_id() {
        assert_eq!(
            dim_text(&json!({"name":"Video_Load","id":"x"})),
            "Video_Load"
        );
        assert_eq!(dim_text(&json!({"name":null,"id":"ios"})), "ios");
        assert_eq!(dim_text(&json!({"name":null})), "");
        assert_eq!(dim_cell(&json!({"name":null})), Cell::Null);
        assert_eq!(short("ym:ce:eventLabel"), "eventLabel");
        assert_eq!(short("custom"), "custom");
    }

    #[test]
    fn ragged_series_is_unexpected() {
        let body = json!({"query":{"date1":"2026-12-09","date2":"2026-12-10"},
            "data":[{"dimensions":[],"metrics":[[1,2,3]]}]});
        let err = bytime_to_table(&body, &q(&["ym:ce:users"], &[]), Group::Day)
            .err()
            .unwrap();
        assert_eq!(err.kind.exit_code(), 7);
        assert!(err.message.starts_with("unexpected response"));
    }
}
