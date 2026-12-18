mod support;

use std::io::{Read, Write};
use std::net::TcpStream;

use support::r#gen::{app, apps, json_shape};
use support::{Fake, Reply};

#[test]
#[should_panic(expected = "non-GET")]
fn fake_panics_on_non_get() {
    let fake = Fake::start(vec![Reply::text(200, "ok")]);
    let mut stream = TcpStream::connect(fake.url().trim_start_matches("http://")).unwrap();
    stream
        .write_all(
            b"POST /management/v1/applications HTTP/1.1\r\nHost: x\r\nContent-Length: 2\r\n\r\n{}",
        )
        .unwrap();
    // The reply arrives only after the request is recorded.
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
    assert_eq!(fake.requests()[0].method, "POST");
    drop(fake);
}

#[test]
fn generators_are_deterministic_and_complete() {
    assert_eq!(apps(5, 3), apps(5, 3));
    assert_ne!(apps(5, 3), apps(6, 3));
    let shape = json_shape(&app(1));
    for field in [
        "id:number",
        "name:string",
        "owner_login:string",
        "permission:string",
        "permission_date:string",
        "time_zone_name:string",
        "time_zone_offset:number",
        "create_date:string",
        "bundle_id:string",
        "category:number",
        "label:string",
        "label_id:number",
        "gdpr_agreement_accepted:bool",
        "hide_address:bool",
        "features:array",
        "api_key128:string",
        "import_token:string",
        "post_api_key:string",
        "team_id:string",
        "organization_id:number",
        "uid:number",
        "metrika_counters[]:number",
        "notification_email:string",
        "organization_features[].name:string",
        "partial_export_enabled:bool",
        "reattribution_enabled:bool",
        "reattribution_inactivity_window_seconds:number",
        "redownload_exclusion_window_seconds:number",
        "redownload_inactivity_window_seconds:number",
        "reengagement_inactivity_window_seconds:number",
        "universal_link:string",
        "use_universal_links:bool",
        "vendor_data:bool",
    ] {
        assert!(shape.contains(&format!("application.{field}")), "{field}");
    }
}

/// The Lead runs this with `APPMETRICA_SAMPLES_DIR=<main checkout>/local/samples -- --nocapture`.
#[test]
fn generated_apps_match_local_sample_shape() {
    let dir = std::env::var("APPMETRICA_SAMPLES_DIR").unwrap_or_else(|_| "local/samples".into());
    let path = std::path::Path::new(&dir).join("management/applications.json");
    let Ok(text) = std::fs::read_to_string(&path) else {
        println!("skip: no real sample at {}", path.display());
        return;
    };
    let real = json_shape(&serde_json::from_str(&text).unwrap());
    let generated = json_shape(&apps(1, 50));
    // A real `null` only says the field is nullable; any generated type for that path covers it.
    let missing: Vec<&String> = real
        .iter()
        .filter(|entry| !generated.contains(*entry))
        .filter(|entry| match entry.strip_suffix(":null") {
            Some(path) => !generated
                .iter()
                .any(|g| g.rsplit_once(':').map(|(p, _)| p) == Some(path)),
            None => true,
        })
        .collect();
    assert!(missing.is_empty(), "generated shape lacks: {missing:?}");
}
