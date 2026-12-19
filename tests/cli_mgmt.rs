mod support;

use serde_json::{Value, json};
use support::r#gen;
use support::{Fake, Reply, cli, config_dir, text};
use tempfile::TempDir;

const HIDDEN: [&str; 6] = [
    "api_key128",
    "import_token",
    "post_api_key",
    "team_id",
    "uid",
    "notification_email",
];

fn run(fake: &Fake, home: &TempDir, args: &[&str]) -> std::process::Output {
    let output = cli(&fake.url(), home).args(args).output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    output
}

/// Asserts the fake saw exactly one GET of `path` with `query`.
fn assert_one_get(fake: &Fake, path: &str, query: &[(&str, &str)]) {
    let reqs = fake.requests();
    assert_eq!(reqs.len(), 1, "{reqs:?}");
    assert_eq!(reqs[0].method, "GET");
    assert_eq!(reqs[0].path, path);
    let query: Vec<(String, String)> = query
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    assert_eq!(reqs[0].query, query);
}

/// Hidden values long enough to search for in stdout (short `team_id` strings could match dates).
fn hidden_values(apps: &Value) -> Vec<String> {
    let mut values = Vec::new();
    for app in apps["applications"].as_array().unwrap() {
        for key in HIDDEN.iter().filter(|k| **k != "team_id") {
            values.push(match &app[*key] {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            });
        }
    }
    values
}

#[test]
fn apps_table_has_no_write_credentials() {
    let home = TempDir::new().unwrap();
    let apps = r#gen::apps(7, 3);
    let fake = Fake::start((0..3).map(|_| Reply::json(200, &apps)).collect());

    let tsv = text(&run(&fake, &home, &["apps"]).stdout);
    let mut lines = tsv.lines();
    assert_eq!(
        lines.next(),
        Some("id\tname\tpermission\ttime_zone_name\tcreate_date")
    );
    assert_eq!(lines.next().unwrap().split('\t').next(), Some("1234567"));
    assert_eq!(tsv.lines().last(), Some("# rows 3"));

    let json_out = text(&run(&fake, &home, &["apps", "--json"]).stdout);
    let doc: Value = serde_json::from_str(&json_out).unwrap();
    assert_eq!(
        doc["columns"],
        json!(["id", "name", "permission", "time_zone_name", "create_date"])
    );
    assert_eq!(doc["rows"].as_array().unwrap().len(), 3);

    let raw_out = text(&run(&fake, &home, &["apps", "--raw"]).stdout);
    let raw: Value = serde_json::from_str(&raw_out).unwrap();
    let first = &raw["applications"][0];
    assert_eq!(first["id"], 1234567);
    assert_eq!(first["bundle_id"], apps["applications"][0]["bundle_id"]);

    for out in [&tsv, &json_out, &raw_out] {
        for key in HIDDEN {
            assert!(!out.contains(key), "{key} in {out}");
        }
        for value in hidden_values(&apps) {
            assert!(!out.contains(&value), "{value} in {out}");
        }
    }
    let reqs = fake.requests();
    assert_eq!(reqs.len(), 3);
    assert!(
        reqs.iter()
            .all(|r| r.method == "GET" && r.path == "/management/v1/applications")
    );
}

#[test]
fn app_shows_allowlisted_fields() {
    let home = TempDir::new().unwrap();
    let body = r#gen::app(4);
    let fake = Fake::start(vec![Reply::json(200, &body)]);
    let out = text(&run(&fake, &home, &["app", "--app", "1234567"]).stdout);
    assert!(
        out.starts_with("field\tvalue\nid\t1234567\nname\tDemo App 1\n"),
        "{out}"
    );
    for key in HIDDEN {
        assert!(!out.contains(key), "{key} in {out}");
    }
    assert!(!out.contains('#'), "no footer for field/value rows: {out}");
    assert_one_get(&fake, "/management/v1/application/1234567", &[]);
}

#[test]
fn app_raw_keeps_envelope_and_allowlist() {
    let home = TempDir::new().unwrap();
    let body = r#gen::app(5);
    let fake = Fake::start(vec![Reply::json(200, &body)]);
    let out = run(&fake, &home, &["app", "1234567", "--raw"]);
    let raw: Value = serde_json::from_slice(&out.stdout).unwrap();
    let app = raw["application"].as_object().unwrap();
    assert_eq!(app["id"], 1234567);
    for key in HIDDEN {
        assert!(!app.contains_key(key), "{key}");
    }
    assert_one_get(&fake, "/management/v1/application/1234567", &[]);
}

#[test]
fn app_requires_app_id_exit_2_with_hint() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![]);
    for args in [&["app"][..], &["events-list"], &["certs"]] {
        cli(&fake.url(), &home)
            .args(args)
            .assert()
            .code(2)
            .stderr(predicates::str::contains(
                "hint: pass --app <id> or set APPMETRICA_APP",
            ));
    }
    assert!(fake.requests().is_empty());
}

#[test]
fn app_positional_beats_flag() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![Reply::json(200, &r#gen::app(1))]);
    cli(&fake.url(), &home)
        .env("APPMETRICA_APP", "3333333")
        .args(["app", "1234567", "--app", "2222222"])
        .assert()
        .success();
    assert_one_get(&fake, "/management/v1/application/1234567", &[]);
}

#[test]
fn app_id_from_env_then_config() {
    let home = TempDir::new().unwrap();
    std::fs::create_dir_all(config_dir(&home)).unwrap();
    std::fs::write(
        config_dir(&home).join("config.toml"),
        "default_app = 7654321\n",
    )
    .unwrap();
    let env_fake = Fake::start(vec![Reply::json(200, &r#gen::app(1))]);
    cli(&env_fake.url(), &home)
        .env("APPMETRICA_APP", "1234567")
        .args(["app"])
        .assert()
        .success();
    assert_one_get(&env_fake, "/management/v1/application/1234567", &[]);

    let config_fake = Fake::start(vec![Reply::json(200, &r#gen::app(1))]);
    cli(&config_fake.url(), &home)
        .args(["app"])
        .assert()
        .success();
    assert_one_get(&config_fake, "/management/v1/application/7654321", &[]);
}

#[test]
fn app_id_0_is_exit_2_from_every_source() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![]);
    let hint = "hint: pass --app <id> or set APPMETRICA_APP";
    cli(&fake.url(), &home)
        .env("APPMETRICA_APP", "0")
        .args(["certs"])
        .assert()
        .code(2)
        .stderr(predicates::str::contains(hint));
    for args in [&["app", "0"][..], &["events-list", "--app", "0"]] {
        cli(&fake.url(), &home)
            .args(args)
            .assert()
            .code(2)
            .stderr(predicates::str::contains(hint));
    }
    std::fs::create_dir_all(config_dir(&home)).unwrap();
    std::fs::write(config_dir(&home).join("config.toml"), "default_app = 0\n").unwrap();
    cli(&fake.url(), &home)
        .args(["app"])
        .assert()
        .code(2)
        .stderr(predicates::str::contains("default_app"));
    assert!(fake.requests().is_empty());
}

#[test]
fn app_id_with_categories_is_exit_2() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![]);
    cli(&fake.url(), &home)
        .args(["app", "12", "categories"])
        .assert()
        .code(2);
    assert!(fake.requests().is_empty());
}

#[test]
fn app_categories_path() {
    let home = TempDir::new().unwrap();
    let body = json!({"data":[{"id":1,"name":"Games","type":"game"},{"id":2,"name":"Tools","type":"common"}]});
    let fake = Fake::start(vec![Reply::json(200, &body)]);
    let out = text(&run(&fake, &home, &["app", "categories"]).stdout);
    assert_eq!(
        out,
        "id\tname\ttype\n1\tGames\tgame\n2\tTools\tcommon\n# rows 2\n"
    );
    assert_one_get(&fake, "/management/v1/metadata/application/categories", &[]);
}

#[test]
fn partners_path_and_nested_value() {
    let home = TempDir::new().unwrap();
    let body = json!({"partners":{"total_rows":2,"partners":[
        {"id":1,"name":"Demo Network","ownership":"common","meta":{"a":1}},
        {"id":2,"name":"Other\tNetwork","ownership":"own"}]}});
    let fake = Fake::start(vec![Reply::json(200, &body)]);
    let out = text(&run(&fake, &home, &["partners"]).stdout);
    assert_eq!(
        out,
        "id\tname\townership\tmeta\n1\tDemo Network\tcommon\t{\"a\":1}\n2\tOther\\tNetwork\town\t\n# rows 2\n"
    );
    assert_one_get(&fake, "/management/v1/tracking/partners", &[]);
}

#[test]
fn events_list_path_and_query() {
    let home = TempDir::new().unwrap();
    let body = json!({"events_info":{"events":["Purchase_","Video_Load"],"totals":2}});
    let fake = Fake::start(vec![Reply::json(200, &body)]);
    let out = run(&fake, &home, &["events-list", "--app", "1234567", "--json"]);
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        doc,
        json!({"columns":["events"],"rows":[["Purchase_"],["Video_Load"]],"totals":null,
            "meta":{"footer":["rows 2"]}})
    );
    assert_one_get(
        &fake,
        "/v1/traffic/sources/events",
        &[("appId", "1234567"), ("limit", "1000")],
    );
}

#[test]
fn events_list_limit_and_truncation_footer() {
    let home = TempDir::new().unwrap();
    let body = json!({"events_info":{"events":["Purchase_","Video_Load"],"totals":40}});
    let fake = Fake::start(vec![Reply::json(200, &body)]);
    let out = text(
        &run(
            &fake,
            &home,
            &["events-list", "--app", "1234567", "--limit", "2"],
        )
        .stdout,
    );
    assert_eq!(
        out,
        "events\nPurchase_\nVideo_Load\n# rows 2 of 40 — add --limit\n"
    );
    assert_one_get(
        &fake,
        "/v1/traffic/sources/events",
        &[("appId", "1234567"), ("limit", "2")],
    );
}

/// `-q` drops the notes, never the warning that rows are missing (TSV and JSON).
#[test]
fn quiet_keeps_truncation_warning() {
    let home = TempDir::new().unwrap();
    let cut = json!({"events_info":{"events":["Purchase_"],"totals":200}});
    let whole = json!({"events_info":{"events":["Purchase_"],"totals":1}});
    let fake = Fake::start(vec![
        Reply::json(200, &cut),
        Reply::json(200, &cut),
        Reply::json(200, &whole),
        Reply::json(200, &whole),
    ]);
    let list = ["events-list", "--app", "1234567", "--limit", "1", "-q"];
    let out = text(&run(&fake, &home, &list).stdout);
    assert_eq!(out, "events\nPurchase_\n# rows 1 of 200 — add --limit\n");
    let json_args = [&list[..], &["--json"]].concat();
    let doc: Value = serde_json::from_slice(&run(&fake, &home, &json_args).stdout).unwrap();
    assert_eq!(
        doc["meta"]["footer"],
        json!(["rows 1 of 200 — add --limit"])
    );
    // A complete list has nothing to warn about.
    let out = text(&run(&fake, &home, &list).stdout);
    assert_eq!(out, "events\nPurchase_\n");
    let doc: Value = serde_json::from_slice(&run(&fake, &home, &json_args).stdout).unwrap();
    assert_eq!(doc["meta"]["footer"], json!([]));
}

#[test]
fn certs_path() {
    let home = TempDir::new().unwrap();
    let body = json!({"data":{"fingerprints":[{"id":1,"fingerprint":"AA:BB"}]}});
    let fake = Fake::start(vec![Reply::json(200, &body)]);
    let out = text(&run(&fake, &home, &["certs", "--app", "1234567"]).stdout);
    assert_eq!(out, "id\tfingerprint\n1\tAA:BB\n# rows 1\n");
    assert_one_get(
        &fake,
        "/management/v1/application/1234567/events_certs_fingerprints/android",
        &[],
    );
}

#[test]
fn logs_status_path_and_raw() {
    let home = TempDir::new().unwrap();
    let body = json!({"logs_api_availability_status":"enabled"});
    let fake = Fake::start(vec![Reply::json(200, &body), Reply::json(200, &body)]);
    let out = text(&run(&fake, &home, &["logs", "status"]).stdout);
    assert_eq!(out, "field\tvalue\nlogs_api_availability_status\tenabled\n");
    let raw = run(&fake, &home, &["logs", "status", "--raw"]);
    assert_eq!(serde_json::from_slice::<Value>(&raw.stdout).unwrap(), body);
    let reqs = fake.requests();
    assert_eq!(reqs.len(), 2);
    assert!(reqs.iter().all(|r| r.method == "GET"
        && r.path == "/management/v1/logsapi/status"
        && r.query.is_empty()));
}

#[test]
fn quiet_drops_footer() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![
        Reply::json(200, &r#gen::apps(2, 2)),
        Reply::json(200, &r#gen::apps(2, 2)),
    ]);
    let out = text(&run(&fake, &home, &["apps", "-q"]).stdout);
    assert_eq!(out.lines().count(), 3, "{out}");
    assert!(!out.contains('#'), "{out}");
    let doc: Value =
        serde_json::from_slice(&run(&fake, &home, &["apps", "-q", "--json"]).stdout).unwrap();
    assert_eq!(doc["meta"]["footer"], json!([]));
    assert_eq!(fake.requests().len(), 2);
}

#[test]
fn generic_raw_filters_secrets() {
    let home = TempDir::new().unwrap();
    let body = json!({"partners":{"partners":[{"id":1,"api_token":"secret-value"}]}});
    let fake = Fake::start(vec![Reply::json(200, &body)]);
    let out = text(&run(&fake, &home, &["partners", "--raw"]).stdout);
    assert!(!out.contains("secret-value"), "{out}");
    assert!(out.contains("<redacted>"), "{out}");
    assert_one_get(&fake, "/management/v1/tracking/partners", &[]);
}

#[test]
fn unexpected_apps_shape_is_exit_7() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![Reply::json(200, &json!({"other":[]}))]);
    cli(&fake.url(), &home)
        .args(["apps"])
        .assert()
        .code(7)
        .stderr(predicates::str::contains(
            "error: network: unexpected response",
        ));
    assert_one_get(&fake, "/management/v1/applications", &[]);
}

#[test]
fn every_new_help_has_examples() {
    let home = TempDir::new().unwrap();
    for args in [
        &["apps", "--help"][..],
        &["app", "--help"],
        &["app", "categories", "--help"],
        &["partners", "--help"],
        &["events-list", "--help"],
        &["certs", "--help"],
        &["logs", "--help"],
        &["logs", "status", "--help"],
    ] {
        cli("unused", &home)
            .args(args)
            .assert()
            .success()
            .stdout(predicates::str::contains("Examples:\n  appmetrica-cli-rs "));
    }
    // Commands that take an app show the placeholder id (`get` takes it inside the path).
    for (args, example) in [
        (&["app", "--help"][..], "appmetrica-cli-rs app 1234567"),
        (&["events-list", "--help"], "--app 1234567"),
        (&["certs", "--help"], "--app 1234567"),
        (&["get", "--help"], "/application/1234567"),
    ] {
        cli("unused", &home)
            .args(args)
            .assert()
            .success()
            .stdout(predicates::str::contains(example));
    }
}

#[test]
fn app_flags_before_categories_work() {
    let home = TempDir::new().unwrap();
    let body = json!({"data":[{"id":1,"name":"Games","type":"game"}]});
    let fake = Fake::start((0..3).map(|_| Reply::json(200, &body)).collect());
    for args in [
        &["app", "--json", "categories"][..],
        &["app", "-q", "categories"],
        &["app", "--app", "1234567", "categories"],
    ] {
        run(&fake, &home, args);
    }
    let reqs = fake.requests();
    assert_eq!(reqs.len(), 3);
    assert!(reqs.iter().all(|r| r.method == "GET"
        && r.path == "/management/v1/metadata/application/categories"
        && r.query.is_empty()));
}

#[test]
fn raw_on_wrong_app_shape_is_exit_7_and_prints_nothing() {
    let home = TempDir::new().unwrap();
    for (body, args) in [
        (
            json!({"applications":{"x":{"id":1,"team_id":"T","uid":99}}}),
            &["apps", "--raw"][..],
        ),
        (
            json!({"application":[{"id":1,"team_id":"T","uid":99}]}),
            &["app", "5", "--raw"],
        ),
    ] {
        let fake = Fake::start(vec![Reply::json(200, &body)]);
        let output = cli(&fake.url(), &home).args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(7), "{}", text(&output.stderr));
        assert!(output.stdout.is_empty(), "{}", text(&output.stdout));
        assert!(text(&output.stderr).contains("error: network: unexpected response"));
        assert_eq!(fake.requests().len(), 1);
    }
}

#[test]
fn events_list_limit_zero_is_exit_2() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![]);
    cli(&fake.url(), &home)
        .args(["events-list", "--app", "1234567", "--limit", "0"])
        .assert()
        .code(2);
    assert!(fake.requests().is_empty());
}

#[test]
fn invalid_env_app_only_matters_where_an_app_is_needed() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![
        Reply::json(200, &r#gen::apps(1, 1)),
        Reply::json(200, &r#gen::app(1)),
    ]);
    let with_bad_env = |args: &[&str]| {
        cli(&fake.url(), &home)
            .env("APPMETRICA_APP", "abc")
            .args(args)
            .assert()
    };
    with_bad_env(&["apps"]).success();
    with_bad_env(&["app", "1234567"]).success();
    with_bad_env(&["certs"])
        .code(2)
        .stderr(predicates::str::contains(
            "APPMETRICA_APP must be a numeric app id",
        ));
    let reqs = fake.requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[1].path, "/management/v1/application/1234567");
}
