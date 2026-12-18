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
