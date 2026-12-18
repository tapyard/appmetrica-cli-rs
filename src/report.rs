//! Reporting API (`report`, `series`, `drill`): query parameters and the tables built from the
//! three response shapes, with honest footers.

use chrono::NaiveDate;
use serde_json::Value;

use crate::cli::{Group, PageArgs, QueryArgs};
use crate::error::AppError;
use crate::output::{Cell, Table};

pub const DATA_PATH: &str = "/stat/v1/data";
pub const BYTIME_PATH: &str = "/stat/v1/data/bytime";
pub const DRILLDOWN_PATH: &str = "/stat/v1/data/drilldown";

/// bytime's `top_keys` when none is sent: the bytime reference lists default `7`
/// (https://appmetrica.yandex.com/docs/en/mobile-api/stat/ref/bytime).
pub const TOP_KEYS_DEFAULT: u32 = 7;
/// The most `--top` takes. The bytime reference page gives no maximum; 30 is the ceiling that
/// clients of this API apply to `top_keys` (Lead's ruling, T4 R1), so it is not raised here.
pub const TOP_KEYS_MAX: u32 = 30;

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
                // The value for the next `--parent-id`: `id`, else `name` (as the API reads it).
                let id = match &dim["id"] {
                    Value::Null => &dim["name"],
                    id => id,
                };
                vec![dim_cell(dim), Cell::from_json(id)]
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
/// `top` is the `top_keys` the request used: when that many series came back, more may exist.
/// The axis must agree with an exact `total_rows` (bytime counts intervals there) and with
/// per-interval `totals`; series carry either every requested dimension or, as seen live, only
/// the first one.
pub fn bytime_to_table(
    body: &Value,
    q: &QueryArgs,
    group: Group,
    top: u32,
) -> Result<Report, AppError> {
    let data = rows_of(body)?;
    let labels = axis(body, group)?;
    check_axis_counts(body, q.metrics.len(), labels.len())?;
    // The echo names the dimensions the series are keyed by, in order; it must be ours.
    if let Some(echo) = body["query"].get("dimensions") {
        let ours: Vec<Value> = q
            .dimensions
            .iter()
            .map(|d| Value::from(d.as_str()))
            .collect();
        if echo.as_array() != Some(&ours) {
            return Err(unexpected(
                "`query.dimensions` does not match the requested dimensions",
            ));
        }
    }
    // Live, bytime with two dimensions split by the first one only; any other partial width
    // has no known meaning.
    let depth = data
        .first()
        .and_then(|row| row["dimensions"].as_array())
        .map_or(q.dimensions.len(), Vec::len);
    if depth != q.dimensions.len() && !(depth == 1 && q.dimensions.len() > 1) {
        return Err(unexpected(
            "a series' `dimensions` does not match the requested dimensions",
        ));
    }
    let mut series = Vec::with_capacity(data.len());
    for row in data {
        let dims = row
            .get("dimensions")
            .and_then(Value::as_array)
            .filter(|d| d.len() == depth && d.iter().all(Value::is_object))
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
        columns.extend(q.dimensions[..depth].iter().map(|d| short(d)));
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

    // bytime's `total_rows` counts time intervals, not series (live probe), so the only sign of
    // left-out series is a full `top_keys`; without dimensions there is one series and no top.
    let shown = series.len();
    let cut = !q.dimensions.is_empty() && shown as u64 >= u64::from(top);
    let count = match (cut, top >= TOP_KEYS_MAX) {
        (false, _) => (format!("series {shown}"), false),
        (true, false) => (
            format!("series {shown} — the top {top}, more may exist: add --top"),
            true,
        ),
        (true, true) => (
            format!(
                "series {shown} — the top {top}, more may exist: narrow the filter \
                 ({TOP_KEYS_MAX} is the most --top takes)"
            ),
            true,
        ),
    };
    let (mut footer, mut warnings) = footer(body, count);
    if depth < q.dimensions.len() {
        let split: Vec<String> = q.dimensions[..depth].iter().map(|d| short(d)).collect();
        let item = format!(
            "split by {} only: the API returned {depth} of {} dimensions",
            split.join(", "),
            q.dimensions.len()
        );
        footer.insert(1, item.clone());
        warnings.insert(usize::from(cut), item);
    }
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

/// Interval labels from `time_intervals` (`[start, end]` pairs, the start of each), which the
/// API sends for every group. Hours read `YYYY-MM-DD HH:00`.
fn axis(body: &Value, group: Group) -> Result<Vec<String>, AppError> {
    let intervals = body
        .get("time_intervals")
        .and_then(Value::as_array)
        .ok_or_else(|| unexpected("no `time_intervals` array in the body"))?;
    intervals
        .iter()
        .map(|iv| match iv {
            Value::Array(pair) if pair.len() == 2 && pair.iter().all(Value::is_string) => {
                pair[0].as_str().and_then(|s| label(s, group))
            }
            _ => None,
        })
        .map(|label| label.ok_or_else(|| unexpected("a `time_intervals` item is malformed")))
        .collect()
}

/// An exact `total_rows` is the interval count; present per-interval `totals` (not collapsed)
/// are one array of interval values per metric.
fn check_axis_counts(body: &Value, metrics: usize, intervals: usize) -> Result<(), AppError> {
    if body["total_rows_rounded"] != Value::Bool(true)
        && let Some(total) = body.get("total_rows").and_then(Value::as_u64)
        && total != intervals as u64
    {
        return Err(unexpected("`total_rows` does not match `time_intervals`"));
    }
    if body["totals_collapsed"] != Value::Bool(true) {
        let fits = match body.get("totals") {
            None | Some(Value::Null) => true,
            Some(Value::Array(totals)) if totals.is_empty() => true,
            Some(Value::Array(totals)) => {
                totals.len() == metrics
                    && totals.iter().all(|t| {
                        t.as_array()
                            .is_some_and(|v| v.len() == intervals && v.iter().all(is_value))
                    })
            }
            Some(_) => false,
        };
        if !fits {
            return Err(unexpected("`totals` does not match `time_intervals`"));
        }
    }
    Ok(())
}

/// A `YYYY-MM-DD` date written exactly that way.
fn canonical_date(s: &str) -> Option<NaiveDate> {
    let date = NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()?;
    (s.len() == 10 && date.format("%Y-%m-%d").to_string() == s).then_some(date)
}

/// An interval start as a label, in the forms seen live only: `YYYY-MM-DD`, and for
/// `group=hour` `YYYY-MM-DD HH:00:00` (labelled `YYYY-MM-DD HH:00`).
fn label(start: &str, group: Group) -> Option<String> {
    if group != Group::Hour {
        return canonical_date(start).map(|_| start.to_string());
    }
    let (date, time) = start.split_once(' ')?;
    canonical_date(date)?;
    let hour = time.strip_suffix(":00:00")?;
    let valid = hour.len() == 2
        && hour.bytes().all(|b| b.is_ascii_digit())
        && hour.parse::<u8>().is_ok_and(|h| h < 24);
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

    fn pairs(starts_ends: &[(&str, &str)]) -> Value {
        json!({ "time_intervals": starts_ends.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>() })
    }

    #[test]
    fn interval_labels_week_month_and_hour() {
        // A partial first week/month starts at date1; later ones at Monday / the 1st.
        let weeks = pairs(&[
            ("2026-12-09", "2026-12-13"),
            ("2026-12-14", "2026-12-20"),
            ("2026-12-21", "2026-12-21"),
        ]);
        assert_eq!(
            axis(&weeks, Group::Week).unwrap(),
            ["2026-12-09", "2026-12-14", "2026-12-21"]
        );
        let months = pairs(&[
            ("2026-11-20", "2026-11-30"),
            ("2026-12-01", "2026-12-31"),
            ("2027-01-01", "2027-01-05"),
        ]);
        assert_eq!(
            axis(&months, Group::Month).unwrap(),
            ["2026-11-20", "2026-12-01", "2027-01-01"]
        );
        let hours = pairs(&[
            ("2026-12-10 07:00:00", "2026-12-10 07:59:59"),
            ("2026-12-10 23:00:00", "2026-12-10 23:59:59"),
        ]);
        assert_eq!(
            axis(&hours, Group::Hour).unwrap(),
            ["2026-12-10 07:00", "2026-12-10 23:00"]
        );
        // An hourly start is not a day start.
        assert!(axis(&hours, Group::Day).is_err());
        assert_eq!(
            axis(
                &pairs(&[("2026-12-09 23:00:00", "2026-12-09 23:59:59")]),
                Group::Hour
            )
            .unwrap(),
            ["2026-12-09 23:00"]
        );
    }

    #[test]
    fn malformed_intervals_are_unexpected() {
        let bad = |intervals: Value, group: Group| {
            axis(&json!({ "time_intervals": intervals }), group).is_err()
        };
        // No intervals at all: the API always sends them.
        assert!(
            axis(
                &json!({"query":{"date1":"2026-12-09","date2":"2026-12-09"}}),
                Group::Day
            )
            .is_err()
        );
        assert!(bad(json!({}), Group::Day));
        assert!(bad(json!([[null, null]]), Group::Day));
        // A pair needs both ends; a bare start is not an interval.
        assert!(bad(json!([["2026-12-09 07:00:00"]]), Group::Day));
        assert!(bad(json!([["2026-12-09", "2026-12-09", "x"]]), Group::Day));
        assert!(bad(json!(["2026-12-09"]), Group::Day));
        assert!(bad(json!([["2026-13-01", "2026-13-01"]]), Group::Day));
        assert!(bad(json!([["2026-1-9", "2026-1-9"]]), Group::Day));
        // Hourly labels need a real two-digit hour.
        for start in [
            "2026-12-09 123:00:00",
            "2026-12-09 024:00:00",
            "2026-12-09 12:99:00",
            "2026-12-09 12x",
            "2026-12-09 99:00:00",
            "2026-12-09 24:00:00",
            "2026-12-09",
            "2026-12-09 x7:00:00",
            "2026-12-09 12:1:3",
            "2026-12-09 12:34:56",
            "2026-12-09 12:00",
            "2026-12-09 12",
            "2026-12-09T12:00:00",
            "2026-12-09 12:00:00Z",
        ] {
            assert!(bad(json!([[start, start]]), Group::Hour), "{start}");
        }
        // Day, week and month starts are bare dates.
        for start in [
            "2026-12-099",
            "2026-12-09 00:00:00",
            "2026-12-09T00:00:00",
            " 2026-12-09",
        ] {
            for group in [Group::Day, Group::Week, Group::Month] {
                assert!(bad(json!([[start, start]]), group), "{start}");
            }
        }
    }

    #[test]
    fn axis_counts_must_agree() {
        let check = |body: Value| check_axis_counts(&body, 1, 2);
        assert!(check(json!({"total_rows": 2, "totals": [[1, 2]]})).is_ok());
        assert!(check(json!({"total_rows": 3})).is_err());
        // A rounded count says nothing exact.
        assert!(check(json!({"total_rows": 3, "total_rows_rounded": true})).is_ok());
        assert!(check(json!({"totals": [[1, 2, 3]]})).is_err());
        assert!(check(json!({"totals": [[1, 2], [3, 4]]})).is_err());
        assert!(check(json!({"totals": [[1, "2"]]})).is_err());
        assert!(check(json!({"totals": [1, 2]})).is_err());
        assert!(check(json!({"totals": [[1, 2, 3]], "totals_collapsed": true})).is_ok());
        assert!(check(json!({"totals": []})).is_ok());
        assert!(check(json!({"totals": null})).is_ok());
        for bad in [json!({"a": [1, 2]}), json!("1,2"), json!(3)] {
            assert!(check(json!({ "totals": bad })).is_err(), "{bad}");
        }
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
        let mut body = pairs(&[("2026-12-09", "2026-12-09"), ("2026-12-10", "2026-12-10")]);
        body["data"] = json!([{"dimensions":[],"metrics":[[1,2,3]]}]);
        let err = bytime_to_table(&body, &q(&["ym:ce:users"], &[]), Group::Day, 7)
            .err()
            .unwrap();
        assert_eq!(err.kind.exit_code(), 7);
        assert!(err.message.starts_with("unexpected response"));
    }
}
