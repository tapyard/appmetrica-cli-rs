mod support;

use std::fs;
use std::process::Output;

use serde_json::{Value, json};
use support::r#gen;
use support::{Fake, Reply, cli, text};
use tempfile::TempDir;

const APP: &str = "1234567";
const WEEK: [&str; 4] = ["--from", "2026-11-24", "--to", "2026-11-30"];

/// A `/stat/v1/data` body with one crash group per `(id, name, crashes)`.
fn groups(rows: &[(Option<u64>, &str, u64)]) -> Reply {
    let data: Vec<Value> = rows
        .iter()
        .map(|(id, name, crashes)| {
            let dim = match id {
                Some(id) => json!({ "id": id.to_string(), "name": name }),
                None => json!({ "name": name }),
            };
            json!({ "dimensions": [dim], "metrics": [*crashes as f64, (*crashes / 2) as f64] })
        })
        .collect();
    Reply::json(200, &json!({ "data": data, "total_rows": rows.len() }))
}

fn group(g: usize, crashes: u64) -> (Option<u64>, String, u64) {
    (
        Some(r#gen::crash_group_id(g)),
        format!("Feature{g} crash"),
        crashes,
    )
}

fn report_of(list: &[(Option<u64>, String, u64)]) -> Reply {
    let rows: Vec<(Option<u64>, &str, u64)> =
        list.iter().map(|(i, n, c)| (*i, n.as_str(), *c)).collect();
    groups(&rows)
}

fn export(body: Vec<u8>) -> Reply {
    Reply {
        status: 200,
        headers: vec![("Content-Type".into(), "text/csv".into())],
        body,
        gzip: false,
        cut_after: None,
    }
}

fn crashes(fake: &Fake, home: &TempDir, tmp: &TempDir, args: &[&str]) -> Output {
    cli(&fake.url(), home)
        .env("APPMETRICA_TEST_FAST_POLL", "1")
        .env("TMPDIR", tmp.path())
        .env("TMP", tmp.path())
        .env("TEMP", tmp.path())
        .args(["crashes", "--app", APP])
        .args(WEEK)
        .args(args)
        .output()
        .unwrap()
}

fn setup() -> (TempDir, TempDir) {
    (TempDir::new().unwrap(), TempDir::new().unwrap())
}

fn headers(out: &str) -> Vec<&str> {
    out.lines().filter(|l| l.starts_with("── ")).collect()
}

#[test]
fn crashes_joins_by_group_id() {
    let (home, tmp) = setup();
    let fake = Fake::start(vec![
        report_of(&[group(1, 40), group(0, 12)]),
        export(r#gen::crashes_csv(1, 3, 4, 5)),
    ]);
    let out = crashes(&fake, &home, &tmp, &["--limit", "2"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    let (g0, g1) = (r#gen::crash_group_id(0), r#gen::crash_group_id(1));
    assert!(stdout.starts_with(&format!(
        "id\tname\tcrashes\tdevices\tsamples\n{g1}\tFeature1 crash\t40\t20\t2\n{g0}\tFeature0 crash\t12\t6\t2\n\n"
    )), "{stdout}");
    // Latest samples first, in the groups' order; group 2 is not in the report.
    assert_eq!(
        headers(&stdout),
        [
            "── Feature1 crash · android 2.5.0 (250) · 2026-11-27 10:03:00",
            "── Feature1 crash · iOS 2.4.0 (240) · 2026-11-26 10:02:00",
            "── Feature0 crash · android 2.5.0 (250) · 2026-11-27 10:03:00",
            "── Feature0 crash · iOS 2.4.0 (240) · 2026-11-26 10:02:00",
        ]
    );
    assert!(!stdout.contains("Feature2"));

    let reqs = fake.requests();
    assert_eq!(reqs.len(), 2, "absolute dates: no app request");
    assert_eq!(reqs[0].path, "/stat/v1/data");
    let q = |i: usize, k: &str| {
        reqs[i]
            .query
            .iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.clone())
    };
    assert_eq!(
        q(0, "metrics").as_deref(),
        Some("ym:cr:crashes,ym:cr:crashDevices")
    );
    assert_eq!(q(0, "dimensions").as_deref(), Some("ym:cr:crashGroup"));
    assert_eq!(q(0, "filters"), None);
    assert_eq!(q(0, "date1").as_deref(), Some("2026-11-24"));
    assert_eq!(q(0, "date2").as_deref(), Some("2026-11-30"));
    assert_eq!(reqs[1].path, "/logs/v1/export/crashes.csv");
    assert_eq!(q(1, "date_since").as_deref(), Some("2026-11-24 00:00:00"));
    assert_eq!(q(1, "date_until").as_deref(), Some("2026-11-30 23:59:59"));
    assert_eq!(
        q(1, "fields").as_deref(),
        Some(
            "crash_group_id,crash_name,crash,os_name,app_version_name,app_build_number,crash_datetime,crash_id"
        )
    );
}

#[test]
fn joins_by_name_without_group_id() {
    let (home, tmp) = setup();
    let fake = Fake::start(vec![
        groups(&[(None, "com.example.Feature0Controller.step0", 3)]),
        export(r#gen::crashes_csv(2, 2, 2, 3)),
    ]);
    let out = crashes(&fake, &home, &tmp, &[]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    assert!(
        stdout.contains("\n\tcom.example.Feature0Controller.step0\t3\t1\t2\n"),
        "{stdout}"
    );
    assert_eq!(headers(&stdout).len(), 2);
}

#[test]
fn group_without_sample_listed() {
    let (home, tmp) = setup();
    let fake = Fake::start(vec![
        report_of(&[group(0, 5), group(99, 4)]),
        export(r#gen::crashes_csv(3, 1, 1, 3)),
    ]);
    let out = crashes(&fake, &home, &tmp, &[]);
    assert_eq!(out.status.code(), Some(0));
    let stdout = text(&out.stdout);
    assert!(stdout.contains(&format!(
        "{}\tFeature99 crash\t4\t2\t0\n",
        r#gen::crash_group_id(99)
    )));
    assert!(
        stdout.ends_with("\n── Feature99 crash · no sample in export\n"),
        "{stdout}"
    );
}

#[test]
fn match_filters_locally() {
    let (home, tmp) = setup();
    let fake = Fake::start(vec![
        report_of(&[group(0, 5), group(1, 4)]),
        export(r#gen::crashes_csv(4, 2, 4, 3)),
    ]);
    let out = crashes(
        &fake,
        &home,
        &tmp,
        &[
            "--match",
            "FEATURE1controller",
            "--os",
            "IOS",
            "--limit",
            "5",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    assert_eq!(
        headers(&stdout),
        [
            "── Feature0 crash · no sample in export",
            "── Feature1 crash · iOS 2.4.0 (240) · 2026-11-26 10:02:00",
            "── Feature1 crash · iOS 2.4.0 (240) · 2026-11-24 10:00:00",
        ]
    );
    let reqs = fake.requests();
    let filters = reqs[0].query.iter().find(|(k, _)| k == "filters").unwrap();
    assert_eq!(filters.1, "ym:cr:operatingSystemInfo=='ios'");
    // One server-side Logs filter; the match stays local.
    let tail: Vec<_> = reqs[1].query.iter().skip(4).collect();
    assert_eq!(tail, [&("os_name".to_string(), "IOS".to_string())]);
}

#[test]
fn multiline_stack_parsed_as_one_row() {
    let (home, tmp) = setup();
    let fake = Fake::start(vec![
        report_of(&[group(0, 5)]),
        export(r#gen::crashes_csv(5, 1, 1, 5)),
    ]);
    let out = crashes(&fake, &home, &tmp, &["--stack-lines", "3"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    let sample = stdout.split("── ").nth(1).unwrap();
    let lines: Vec<&str> = sample.lines().collect();
    assert_eq!(lines.len(), 5, "{sample}");
    assert!(lines[1].starts_with("java.lang.IllegalStateException: \"state "));
    assert_eq!(
        lines[2],
        "\tat com.example.Feature0Controller.step0(Feature.java:10)"
    );
    assert_eq!(
        lines[3],
        "\tat com.example.Feature0Controller.step1(Feature.java:11)"
    );
    assert_eq!(lines[4], "… 3 more lines");
    assert!(!stdout.contains("WorkerThread"));
    assert!(stdout.contains("\t1\n"), "one sample: {stdout}");
}

#[test]
fn crashes_202_exits_6_prints_nothing() {
    let (home, tmp) = setup();
    let fake = Fake::start(vec![
        report_of(&[group(0, 5)]),
        Reply::text(202, "Wait for result"),
    ]);
    let out = crashes(&fake, &home, &tmp, &["--wait", "0"]);
    assert_eq!(out.status.code(), Some(6));
    assert!(out.stdout.is_empty());
    assert!(text(&out.stderr).ends_with("hint: still preparing — run the same command again\n"));
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
}

#[test]
fn temp_file_removed() {
    let (home, tmp) = setup();
    let fake = Fake::start(vec![
        report_of(&[group(0, 5)]),
        export(r#gen::crashes_csv(6, 1, 2, 3)),
        report_of(&[group(0, 5)]),
        Reply {
            cut_after: Some(50),
            ..export(r#gen::crashes_csv(6, 1, 2, 3))
        },
    ]);
    let out = crashes(&fake, &home, &tmp, &[]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        fs::read_dir(tmp.path()).unwrap().count(),
        0,
        "after success"
    );
    let out = crashes(&fake, &home, &tmp, &[]);
    assert_eq!(out.status.code(), Some(7));
    assert!(out.stdout.is_empty());
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0, "after a cut");
}

#[test]
fn json_shape() {
    let (home, tmp) = setup();
    let fake = Fake::start(vec![
        report_of(&[group(0, 5), group(7, 1)]),
        export(r#gen::crashes_csv(7, 1, 2, 50)),
    ]);
    let out = crashes(&fake, &home, &tmp, &["--json", "--stack-lines", "2"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let id = r#gen::crash_group_id(0).to_string();
    assert_eq!(
        v["groups"]["columns"],
        json!(["id", "name", "crashes", "devices", "samples"])
    );
    assert_eq!(
        v["groups"]["rows"][0],
        json!([id, "Feature0 crash", 5.0, 2.0, 2])
    );
    assert_eq!(v["groups"]["rows"][1][4], json!(0));
    let samples = v["samples"].as_array().unwrap();
    assert_eq!(samples.len(), 2);
    let keys: Vec<&str> = samples[0]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        ["group", "os", "version", "build", "datetime", "stack"]
    );
    assert_eq!(samples[0]["group"], json!(id));
    assert!(
        samples[0]["stack"]
            .as_str()
            .unwrap()
            .ends_with("\n… 49 more lines")
    );
}

#[test]
fn raw_rejected_and_help_examples() {
    let (home, tmp) = setup();
    let fake = Fake::start(vec![]);
    let out = crashes(&fake, &home, &tmp, &["--raw"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(fake.requests().is_empty());
    let help = text(
        &cli("unused", &home)
            .args(["crashes", "--help"])
            .output()
            .unwrap()
            .stdout,
    );
    assert!(help.contains("Examples:\n  appmetrica-cli-rs crashes --app 1234567"));
    assert!(help.contains("[default: 7daysAgo]") && help.contains("[default: yesterday]"));
}
