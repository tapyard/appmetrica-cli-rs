//! Seeded, deterministic test data shaped like the real API responses (no real values).

use std::collections::BTreeSet;

use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};
use serde_json::{Value, json};

const TIME_ZONES: [(&str, i64); 4] = [
    ("Europe/Moscow", 10_800),
    ("UTC", 0),
    ("America/New_York", -18_000),
    ("Asia/Tokyo", 32_400),
];
const PERMISSIONS: [&str; 3] = ["own", "view", "edit"];
const FEATURES: [&str; 3] = ["push", "crash_reports", "revenue"];

fn hex(rng: &mut StdRng, len: usize) -> String {
    (0..len)
        .map(|_| char::from_digit(rng.random_range(0..16u32), 16).unwrap())
        .collect()
}

fn date(rng: &mut StdRng) -> String {
    format!(
        "20{:02}-{:02}-{:02} {:02}:{:02}:{:02}",
        rng.random_range(18..26u32),
        rng.random_range(1..13u32),
        rng.random_range(1..29u32),
        rng.random_range(0..24u32),
        rng.random_range(0..60u32),
        rng.random_range(0..60u32)
    )
}

fn app_object(rng: &mut StdRng, i: usize) -> Value {
    let (tz, offset) = TIME_ZONES[rng.random_range(0..TIME_ZONES.len())];
    let features: Vec<&str> = FEATURES
        .iter()
        .copied()
        .filter(|_| rng.random_bool(0.5))
        .collect();
    json!({
        "id": 1_234_567 + i as u64,
        "name": format!("Demo App {}", i + 1),
        "owner_login": format!("demo-owner-{}", rng.random_range(1..10u32)),
        "permission": PERMISSIONS[rng.random_range(0..PERMISSIONS.len())],
        "permission_date": date(rng),
        "time_zone_name": tz,
        "time_zone_offset": offset,
        "create_date": date(rng),
        "bundle_id": format!("com.example.demo{}", i + 1),
        "category": rng.random_range(1..40u32),
        "label": format!("label-{}", rng.random_range(1..5u32)),
        "label_id": rng.random_range(1..1000u32),
        "gdpr_agreement_accepted": rng.random_bool(0.5),
        "hide_address": rng.random_bool(0.5),
        "features": features,
        "api_key128": format!("{}-{}-{}-{}-{}", hex(rng, 8), hex(rng, 4), hex(rng, 4), hex(rng, 4), hex(rng, 12)),
        "import_token": hex(rng, 32),
        "post_api_key": hex(rng, 32),
        "team_id": rng.random_range(1..10_000u32).to_string(),
        "organization_id": rng.random_range(1..10_000u32),
        "uid": rng.random_range(1_000_000..9_999_999u64),
        "metrika_counters": (0..rng.random_range(1..3usize))
            .map(|_| rng.random_range(10_000_000..99_999_999u64))
            .collect::<Vec<_>>(),
        "notification_email": format!("user{}@example.com", i + 1),
        "organization_features": (0..rng.random_range(1..3usize))
            .map(|n| json!({ "name": format!("feature_{n}") }))
            .collect::<Vec<_>>(),
        "partial_export_enabled": rng.random_bool(0.5),
        "reattribution_enabled": rng.random_bool(0.5),
        "reattribution_inactivity_window_seconds": rng.random_range(1..60u32) * 86_400,
        "redownload_exclusion_window_seconds": rng.random_range(1..60u32) * 86_400,
        "redownload_inactivity_window_seconds": rng.random_range(1..60u32) * 86_400,
        "reengagement_inactivity_window_seconds": rng.random_range(1..60u32) * 86_400,
        "universal_link": format!("https://demo{}.example.com/link", i + 1),
        "use_universal_links": rng.random_bool(0.5),
        "vendor_data": rng.random_bool(0.5),
    })
}

/// `GET /management/v1/applications` shape with `n` apps.
pub fn apps(seed: u64, n: usize) -> Value {
    let mut rng = StdRng::seed_from_u64(seed);
    let list: Vec<Value> = (0..n).map(|i| app_object(&mut rng, i)).collect();
    json!({ "applications": list })
}

/// `GET /management/v1/application/{id}` shape.
pub fn app(seed: u64) -> Value {
    let mut rng = StdRng::seed_from_u64(seed);
    json!({ "application": app_object(&mut rng, 0) })
}

/// Dotted key paths with their JSON type, arrays as `[]`, e.g. `applications[].id:number`.
pub fn json_shape(v: &Value) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    walk(v, "", &mut out);
    out
}

fn walk(v: &Value, path: &str, out: &mut BTreeSet<String>) {
    let kind = match v {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    };
    out.insert(format!("{path}:{kind}"));
    match v {
        Value::Object(map) => {
            for (key, value) in map {
                let child = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                walk(value, &child, out);
            }
        }
        Value::Array(items) => {
            for item in items {
                walk(item, &format!("{path}[]"), out);
            }
        }
        _ => {}
    }
}

const EVENTS: [&str; 5] = [
    "Purchase_",
    "Video_Load",
    "Ad_Impression",
    "Ad_Loaded",
    "Video_LoadFailed",
];
const VERSIONS: [&str; 4] = ["2.4.0", "2.3.1", "2.5.0", "2.2.0"];
const OSES: [(&str, &str); 2] = [("iOS", "ios"), ("Android", "android")];

/// A dimension object for dimension `dim`, value number `i` (distinct for every `i`). Free-text
/// dimensions (event names, params) carry `name` and a null `comment`; enumerations carry `id`.
fn dim_object(dim: &str, i: usize) -> Value {
    let pool: Vec<(&str, &str)> = if dim.contains("operatingSystem") {
        OSES.to_vec()
    } else if dim.contains("eventLabel") {
        EVENTS.iter().map(|e| (*e, *e)).collect()
    } else if dim.contains("Version") {
        VERSIONS.iter().map(|v| (*v, *v)).collect()
    } else {
        vec![("value_a", "a"), ("value_b", "b"), ("value_c", "c")]
    };
    let (name, id) = pool[i % pool.len()];
    let (name, id) = match i / pool.len() {
        0 => (name.to_string(), id.to_string()),
        n => (format!("{name}{n}"), format!("{id}{n}")),
    };
    if dim.contains("eventLabel") || dim.contains("params") {
        json!({ "name": name, "comment": null })
    } else {
        json!({ "id": id, "name": name })
    }
}

/// Row `i`: the first dimension carries `i` (distinct), the others are random.
fn dims_row(rng: &mut StdRng, dims: &[&str], i: usize) -> Vec<Value> {
    dims.iter()
        .enumerate()
        .map(|(d, dim)| dim_object(dim, if d == 0 { i } else { rng.random_range(0..4) }))
        .collect()
}

fn metric_value(rng: &mut StdRng, metric: &str) -> Value {
    if metric.contains("Share") || metric.contains("rate") {
        json!(f64::from(rng.random_range(0..10_000u32)) / 100.0)
    } else {
        json!(f64::from(rng.random_range(0..50_000u32)))
    }
}

/// Meta fields shared by the three Reporting responses; `total_rows` = `rows`. The `query` echo
/// carries the API's default settings as the live API sends them.
fn report_meta(
    rng: &mut StdRng,
    dims: &[&str],
    metrics: &[&str],
    rows: usize,
    sampled: bool,
) -> serde_json::Map<String, Value> {
    let space = rng.random_range(100_000..10_000_000u64);
    let share = if sampled { 0.1 } else { 1.0 };
    let meta = json!({
        "query": {
            "ids": [1_234_567],
            "dimensions": dims,
            "metrics": metrics,
            "sort": [format!("-{}", metrics[0])],
            "date1": "2026-12-09",
            "date2": "2026-12-15",
            "limit": 100,
            "offset": 1,
            "group": "Week",
            "benchmarks_version": "1",
            "benchmarks_sub_industry": "false",
            "pca_integer_intervals": "false",
            "product_flow_type": "offer_shown",
            "auto_group_size": "1",
            "pca_intervals_length": "0",
            "inactivity_window": "7",
            "installation_attribution": "appmetrica",
            "funnel_window": "",
            "event_attribution": "last_appmetrica",
            "product_flow_type_to": "offer_shown",
            "inapp_revenue_type": "one_time_purchase",
            "quantile": "50",
            "product_flow_status": "success",
            "from": "0",
            "currency": "XXX",
            "to": "0",
            "funnel_pattern": "",
            "funnel_restriction": "",
            "profile_attribute_id": "0",
        },
        "data": [],
        "total_rows": rows,
        "total_rows_rounded": false,
        "sampled": sampled,
        "sample_share": share,
        "sample_size": (space as f64 * share) as u64,
        "sample_space": space,
        "data_lag": 0,
        "totals": [],
        "min": [],
        "max": [],
        "contains_sensitive_data": false,
    });
    meta.as_object().unwrap().clone()
}

fn set_totals(body: &mut serde_json::Map<String, Value>, rows: &[Vec<f64>]) {
    let n = rows.first().map_or(0, Vec::len);
    let column = |m: usize| rows.iter().map(move |r| r[m]);
    let totals: Vec<f64> = (0..n).map(|m| column(m).sum()).collect();
    let min: Vec<f64> = (0..n).map(|m| column(m).fold(f64::MAX, f64::min)).collect();
    let max: Vec<f64> = (0..n).map(|m| column(m).fold(f64::MIN, f64::max)).collect();
    body.insert("totals".into(), json!(totals));
    body.insert("min".into(), json!(min));
    body.insert("max".into(), json!(max));
}

/// `GET /stat/v1/data` shape: `rows` rows of `dims` and `metrics` (full ids), dates
/// 2026-12-09..2026-12-15. Tests edit the value for nulls, tabs, totals, lag and pages.
pub fn report(seed: u64, dims: &[&str], metrics: &[&str], rows: usize, sampled: bool) -> Value {
    let mut rng = StdRng::seed_from_u64(seed);
    let mut body = report_meta(&mut rng, dims, metrics, rows, sampled);
    let mut values = Vec::new();
    let data: Vec<Value> = (0..rows)
        .map(|i| {
            let m: Vec<Value> = metrics.iter().map(|m| metric_value(&mut rng, m)).collect();
            values.push(m.iter().map(|v| v.as_f64().unwrap()).collect());
            json!({ "dimensions": dims_row(&mut rng, dims, i), "metrics": m })
        })
        .collect();
    body.insert("data".into(), json!(data));
    set_totals(&mut body, &values);
    Value::Object(body)
}

/// `GET /stat/v1/data/drilldown` shape: `rows` rows of the dimension at `depth` (singular
/// `dimension`, `expand` while deeper dimensions remain).
pub fn drilldown(
    seed: u64,
    dims: &[&str],
    metrics: &[&str],
    depth: usize,
    rows: usize,
    sampled: bool,
) -> Value {
    let mut rng = StdRng::seed_from_u64(seed);
    let mut body = report_meta(&mut rng, dims, metrics, rows, sampled);
    let mut values = Vec::new();
    let data: Vec<Value> = (0..rows)
        .map(|i| {
            let m: Vec<Value> = metrics.iter().map(|m| metric_value(&mut rng, m)).collect();
            values.push(m.iter().map(|v| v.as_f64().unwrap()).collect());
            json!({
                "dimension": dim_object(dims[depth], i),
                "metrics": m,
                "expand": depth + 1 < dims.len(),
            })
        })
        .collect();
    body.insert("data".into(), json!(data));
    set_totals(&mut body, &values);
    Value::Object(body)
}

/// `GET /stat/v1/data/bytime` shape: `series` series × `labels.len()` intervals. `labels` are the
/// interval starts as the CLI prints them (`YYYY-MM-DD`, or `YYYY-MM-DD HH:00` for hours);
/// `time_intervals` holds `[start, end]` pairs as the live API sends them, `query.date1`/`date2`
/// are the first and last label's date and `total_rows` counts intervals (as live). The API
/// always sends `time_intervals`; `intervals: false` leaves them out (a malformed body).
pub fn bytime(
    seed: u64,
    dims: &[&str],
    metrics: &[&str],
    series: usize,
    group: &str,
    labels: &[&str],
    intervals: bool,
) -> Value {
    let mut rng = StdRng::seed_from_u64(seed);
    let mut body = report_meta(&mut rng, dims, metrics, labels.len(), false);
    let query = body["query"].as_object_mut().unwrap();
    query.insert("date1".into(), json!(&labels[0][..10]));
    query.insert("date2".into(), json!(&labels[labels.len() - 1][..10]));
    query.insert("group".into(), json!(group));
    query.insert("auto_group_type".into(), json!(group));
    query.remove("limit");
    query.remove("offset");
    let mut totals = vec![vec![0.0; labels.len()]; metrics.len()];
    let data: Vec<Value> = (0..series)
        .map(|i| {
            let m: Vec<Vec<Value>> = metrics
                .iter()
                .enumerate()
                .map(|(k, m)| {
                    (0..labels.len())
                        .map(|t| {
                            let v = metric_value(&mut rng, m);
                            totals[k][t] += v.as_f64().unwrap();
                            v
                        })
                        .collect()
                })
                .collect();
            json!({ "dimensions": dims_row(&mut rng, dims, i), "metrics": m })
        })
        .collect();
    body.insert("data".into(), json!(data));
    body.insert("totals".into(), json!(totals));
    body.insert("totals_collapsed".into(), json!(false));
    body.remove("min");
    body.remove("max");
    let pairs: Vec<Value> = labels
        .iter()
        .enumerate()
        .map(|(t, start)| {
            if start.len() > 10 {
                json!([format!("{start}:00"), format!("{}:59:59", &start[..13])])
            } else {
                // Days and partial weeks/months end the day before the next start.
                let end = labels.get(t + 1).map_or(start.to_string(), |next| {
                    let next = chrono::NaiveDate::parse_from_str(next, "%Y-%m-%d").unwrap();
                    next.pred_opt().unwrap().to_string()
                });
                json!([start, end])
            }
        })
        .collect();
    if intervals {
        body.insert("time_intervals".into(), json!(pairs));
    }
    Value::Object(body)
}

const LOGS_FIELDS: &str = include_str!("../../data/logs-fields.tsv");
const EVENT_NAMES: [&str; 4] = ["Video_Load", "Purchase_", "Ad_Impression", "Level_Start"];
const WORDS: [&str; 5] = ["alpha", "beta", "gamma", "delta", "omega"];

/// Seeded rows of generic values for Logs `table`, typed by `data/logs-fields.tsv`: integers,
/// `…datetime` strings, `…timestamp` numbers, event names, words. In every third row a free-text
/// string cell carries a newline, double quotes and a comma (like stacks and `event_json`).
fn logs_rows(seed: u64, table: &str, fields: &[&str], rows: usize) -> Vec<Vec<Value>> {
    let mut rng = StdRng::seed_from_u64(seed);
    let kinds: Vec<&str> = fields
        .iter()
        .map(|field| {
            LOGS_FIELDS
                .lines()
                .map(|l| l.split('\t').collect::<Vec<_>>())
                .find(|c| c[0] == table && c[1] == *field)
                .map_or("string", |c| c[2])
        })
        .collect();
    (0..rows)
        .map(|i| {
            fields
                .iter()
                .zip(&kinds)
                .map(|(field, kind)| {
                    // Build numbers are integers in real exports though the reference leaves
                    // their type blank.
                    if field.ends_with("timestamp")
                        || *kind == "integer"
                        || *field == "app_build_number"
                    {
                        json!(rng.random_range(1_700_000_000..1_800_000_000u64))
                    } else if *field == "os_name" {
                        // Lowercase, as the Logs API sends it.
                        json!(["ios", "android"][i % 2])
                    } else if field.ends_with("datetime") {
                        json!(date(&mut rng))
                    } else if field.ends_with("event_name") {
                        json!(EVENT_NAMES[rng.random_range(0..EVENT_NAMES.len())])
                    } else if i % 3 == 2 && (field.ends_with("json") || *field == "crash") {
                        json!(format!(
                            "{} line\n\"quoted\", {}",
                            WORDS[i % WORDS.len()],
                            hex(&mut rng, 6)
                        ))
                    } else {
                        json!(format!(
                            "{}_{}",
                            WORDS[rng.random_range(0..WORDS.len())],
                            hex(&mut rng, 4)
                        ))
                    }
                })
                .collect()
        })
        .collect()
}

/// A Logs CSV export: header `fields`, then `rows` rows (see `logs_rows`), quoted as needed.
pub fn logs_csv(seed: u64, table: &str, fields: &[&str], rows: usize) -> Vec<u8> {
    let mut writer = csv::Writer::from_writer(Vec::new());
    writer.write_record(fields).unwrap();
    for row in logs_rows(seed, table, fields, rows) {
        writer
            .write_record(row.iter().map(|v| match v {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            }))
            .unwrap();
    }
    writer.into_inner().unwrap()
}

/// A Logs JSON export: `{"data":[{field: value, …}, …]}` with the rows of `logs_rows`.
pub fn logs_json(seed: u64, table: &str, fields: &[&str], rows: usize) -> Vec<u8> {
    let data: Vec<Value> = logs_rows(seed, table, fields, rows)
        .into_iter()
        .map(|row| {
            let object: serde_json::Map<String, Value> =
                fields.iter().map(|f| f.to_string()).zip(row).collect();
            Value::Object(object)
        })
        .collect();
    serde_json::to_vec(&json!({ "data": data })).unwrap()
}

/// Crash group id `g` in `crashes_csv` (and in the report bodies tests build for it).
pub fn crash_group_id(g: usize) -> u64 {
    5_550_000 + g as u64
}

/// A Logs `crashes` CSV export: `groups` groups × `per_group` rows, fields `crash_group_id`,
/// `crash_name`, `crash`, `os_name`, `app_version_name`, `app_build_number`, `crash_datetime`,
/// `crash_id`. Each stack is a quoted multi-line cell: an exception line with quotes and a comma,
/// `stack_lines` frames of generic `com.example` classes, a blank line, then another thread.
/// Row `r` of a group is on `ios` (even `r`) or `android`, version `2.4.0`/`2.5.0`, build
/// `240`/`250`, and newer as `r` grows.
pub fn crashes_csv(seed: u64, groups: usize, per_group: usize, stack_lines: usize) -> Vec<u8> {
    let mut rng = StdRng::seed_from_u64(seed);
    let mut writer = csv::Writer::from_writer(Vec::new());
    writer
        .write_record([
            "crash_group_id",
            "crash_name",
            "crash",
            "os_name",
            "app_version_name",
            "app_build_number",
            "crash_datetime",
            "crash_id",
        ])
        .unwrap();
    for g in 0..groups {
        for r in 0..per_group {
            let class = format!("com.example.Feature{g}Controller");
            let mut stack = format!(
                "java.lang.IllegalStateException: \"state {}\", code {}\n",
                hex(&mut rng, 4),
                r
            );
            for k in 0..stack_lines {
                stack.push_str(&format!(
                    "\tat {class}.step{k}({}.java:{})\n",
                    "Feature",
                    k + 10
                ));
            }
            stack.push_str("\n\"WorkerThread\" prio=5\n\tat com.example.Idle.wait(Idle.java:1)\n");
            let (version, build) = if r % 2 == 0 {
                ("2.4.0", "240")
            } else {
                ("2.5.0", "250")
            };
            writer
                .write_record([
                    crash_group_id(g).to_string(),
                    format!("{class}.step0"),
                    stack,
                    if r % 2 == 0 { "ios" } else { "android" }.to_string(),
                    version.to_string(),
                    build.to_string(),
                    format!("2026-11-{:02} 10:{:02}:00", 24 + r % 6, r % 60),
                    rng.random_range(1_000_000..9_999_999u64).to_string(),
                ])
                .unwrap();
        }
    }
    writer.into_inner().unwrap()
}
