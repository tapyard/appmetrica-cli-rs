mod support;

use std::fs;
use std::path::Path;
use std::process::Output;

use serde_json::json;
use support::fake::Recorded;
use support::r#gen;
use support::{Fake, Reply, TOKEN, cli, text};
use tempfile::TempDir;

const APP: &str = "1234567";
const DAY: [&str; 4] = ["--from", "2026-12-01", "--to", "2026-12-01"];
const EXPORT: &str = "/logs/v1/export/events.csv";

/// `logs <args>` against `fake` with the fast poll clock and `--app 1234567`.
fn logs(fake: &Fake, home: &TempDir, args: &[&str]) -> Output {
    logs_env(fake, home, &[], args)
}

fn logs_env(fake: &Fake, home: &TempDir, env: &[(&str, &str)], args: &[&str]) -> Output {
    let mut cmd = cli(&fake.url(), home);
    cmd.env("APPMETRICA_TEST_FAST_POLL", "1")
        .args(["logs", "--app", APP])
        .args(args);
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.output().unwrap()
}

fn code(output: &Output) -> Option<i32> {
    output.status.code()
}

fn body(status: u16, body: Vec<u8>) -> Reply {
    Reply {
        status,
        headers: vec![("Content-Type".into(), "text/csv".into())],
        body,
        gzip: false,
        cut_after: None,
    }
}

fn wait() -> Reply {
    Reply::text(202, "Wait for result")
}

const LOGS_FIELDS: &str = include_str!("../data/logs-fields.tsv");

/// The `events` preset (`--fields` default), as the server's CSV header names it.
fn preset() -> Vec<&'static str> {
    LOGS_FIELDS
        .lines()
        .map(|l| l.split('\t').collect::<Vec<_>>())
        .filter(|c| c[0] == "events" && c.get(4) == Some(&"1"))
        .map(|c| c[1])
        .collect()
}

/// An `events` CSV export with the preset columns.
fn csv(rows: usize) -> Vec<u8> {
    r#gen::logs_csv(3, "events", &preset(), rows)
}

/// An app body whose `time_zone_offset` is `offset` seconds.
fn app(offset: i64) -> Reply {
    let mut app = r#gen::app(1);
    app["application"]["time_zone_offset"] = json!(offset);
    Reply::json(200, &app)
}

fn param<'a>(r: &'a Recorded, key: &str) -> Option<&'a str> {
    r.query
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

fn keys(r: &Recorded) -> Vec<&str> {
    r.query.iter().map(|(k, _)| k.as_str()).collect()
}

fn exports(fake: &Fake) -> Vec<Recorded> {
    fake.requests()
        .into_iter()
        .filter(|r| r.path.starts_with("/logs/"))
        .collect()
}

fn path_arg(path: &Path) -> &str {
    path.to_str().unwrap()
}

fn assert_no_part(dir: &Path) {
    for entry in fs::read_dir(dir).unwrap() {
        let name = entry.unwrap().file_name();
        assert!(!name.to_string_lossy().ends_with(".part"), "{name:?} left");
    }
}

#[test]
fn polls_202_202_200_and_writes_file() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let data = csv(5);
    let fake = Fake::start(vec![
        wait(),
        wait(),
        body(200, data.clone()).header("Shards-Unavailable", "0"),
    ]);
    let target = dir.path().join("events.csv");
    let out = logs(
        &fake,
        &home,
        &[&["events"][..], &DAY, &["-o", path_arg(&target)]].concat(),
    );
    assert_eq!(code(&out), Some(0), "{}", text(&out.stderr));
    assert_eq!(fs::read(&target).unwrap(), data);
    assert_no_part(dir.path());
    assert!(out.stdout.is_empty());

    let reqs = fake.requests();
    assert_eq!(reqs.len(), 3, "no app request for absolute dates");
    for r in &reqs {
        assert_eq!(r.path, EXPORT);
        assert_eq!(r.query, reqs[0].query, "every poll is the same request");
        assert_eq!(r.header("accept"), Some("*/*"));
    }
    assert_eq!(
        keys(&reqs[0]),
        ["application_id", "date_since", "date_until", "fields"]
    );
    assert_eq!(param(&reqs[0], "application_id"), Some(APP));
    assert_eq!(param(&reqs[0], "date_since"), Some("2026-12-01 00:00:00"));
    assert_eq!(param(&reqs[0], "date_until"), Some("2026-12-01 23:59:59"));

    let err = text(&out.stderr);
    assert!(
        err.contains("logs: preparing… 0s\nlogs: preparing… 5s\n"),
        "{err}"
    );
    let summary = err.lines().last().unwrap();
    let size = match data.len() {
        n if n < 1024 => format!("{n} B"),
        n => format!("{:.1} KB", n as f64 / 1024.0),
    };
    assert_eq!(
        summary,
        format!(
            "{} · rows 5 · {size} · prepared in 15s · shards unavailable: 0 · times are app time zone, window 2026-12-01 00:00:00 .. 2026-12-01 23:59:59",
            target.display(),
        )
    );
}

#[test]
fn quiet_hides_progress_keeps_summary() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let fake = Fake::start(vec![wait(), body(200, csv(2))]);
    let target = dir.path().join("e.csv");
    let out = logs(
        &fake,
        &home,
        &[&["events", "-q"][..], &DAY, &["-o", path_arg(&target)]].concat(),
    );
    assert_eq!(code(&out), Some(0));
    let err = text(&out.stderr);
    assert!(!err.contains("preparing"), "{err}");
    assert_eq!(err.lines().count(), 1, "{err}");
    assert!(err.contains("rows 2"), "{err}");
}

#[test]
fn past_window_sends_no_cache_control() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let fake = Fake::start(vec![wait(), body(200, csv(1))]);
    let target = dir.path().join("e.csv");
    let out = logs(
        &fake,
        &home,
        &[&["events"][..], &DAY, &["-o", path_arg(&target)]].concat(),
    );
    assert_eq!(code(&out), Some(0), "{}", text(&out.stderr));
    for r in fake.requests() {
        assert_eq!(r.header("cache-control"), None);
    }
}

#[test]
fn to_default_now_rounds_in_app_time_zone() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let fake = Fake::start(vec![app(10_800), wait(), body(200, csv(1))]);
    let target = dir.path().join("e.csv");
    let out = logs_env(
        &fake,
        &home,
        &[("APPMETRICA_TEST_NOW", "2026-12-19T12:37:15Z")],
        &["events", "--from", "today", "-o", path_arg(&target)],
    );
    assert_eq!(code(&out), Some(0), "{}", text(&out.stderr));
    let reqs = fake.requests();
    assert_eq!(reqs[0].path, "/management/v1/application/1234567");
    assert_eq!(reqs.len(), 3);
    for r in &reqs[1..] {
        assert_eq!(param(r, "date_since"), Some("2026-12-19 00:00:00"));
        assert_eq!(param(r, "date_until"), Some("2026-12-19 15:30:00"));
        assert_eq!(r.header("cache-control"), Some("max-age=600"));
    }
    assert!(text(&out.stderr).contains("window 2026-12-19 00:00:00 .. 2026-12-19 15:30:00"));
}

#[test]
fn exit_6_after_wait_budget() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let fake = Fake::start((0..10).map(|_| wait()).collect());
    let target = dir.path().join("e.csv");
    let out = logs(
        &fake,
        &home,
        &[
            &["events", "--wait", "6s"][..],
            &DAY,
            &["-o", path_arg(&target)],
        ]
        .concat(),
    );
    assert_eq!(code(&out), Some(6));
    // Polls at 0 s and 5 s; none at the budget end (6 s) or after it.
    assert_eq!(fake.requests().len(), 2);
    assert!(text(&out.stderr).ends_with(
        "error: preparing: the export is not ready after 6s\nhint: still preparing — run the same command again\n"
    ));
    assert!(out.stdout.is_empty());
    assert!(!target.exists());
    assert_no_part(dir.path());
}

#[test]
fn retry_headers_bounded_by_the_rest_of_the_budget() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    // The retry at 5 s may wait 1 s for headers; the server holds them back for 4 s.
    let fake = Fake::start(vec![wait(), body(200, csv(1)).delayed(4_000)]);
    let target = dir.path().join("e.csv");
    let started = std::time::Instant::now();
    let out = logs(
        &fake,
        &home,
        &[
            &["events", "--wait", "6s"][..],
            &DAY,
            &["-o", path_arg(&target)],
        ]
        .concat(),
    );
    assert!(started.elapsed() < std::time::Duration::from_secs(3));
    assert_eq!(code(&out), Some(6), "{}", text(&out.stderr));
    assert!(
        text(&out.stderr).contains("error: preparing: the export is not ready after 6s\n"),
        "{}",
        text(&out.stderr)
    );
    assert_eq!(fake.requests().len(), 2);
    assert!(!target.exists());
}

#[test]
fn five_digit_years_are_usage_errors() {
    let home = TempDir::new().unwrap();
    for (from, to) in [
        ("+262142-12-01", "+262142-12-31"),
        ("2026-12-01", "+262142-12-31"),
        ("2026-12-01", "10000-01-01 00:00:00"),
    ] {
        let fake = Fake::start(vec![]);
        let out = logs(
            &fake,
            &home,
            &[
                "events", "--from", from, "--to", to, "--wait", "0", "-o", "-",
            ],
        );
        assert_eq!(code(&out), Some(2), "{from} {to}: {}", text(&out.stderr));
        assert!(text(&out.stderr).contains("expected YYYY-MM-DD"));
        assert!(fake.requests().is_empty());
    }
}

#[test]
fn huge_wait_is_a_usage_error() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![]);
    let out = logs(
        &fake,
        &home,
        &[
            &["events", "--wait", "18446744073709551615"][..],
            &DAY,
            &["-o", "-"],
        ]
        .concat(),
    );
    assert_eq!(code(&out), Some(2), "{}", text(&out.stderr));
    assert!(
        text(&out.stderr).contains("at most 24h"),
        "{}",
        text(&out.stderr)
    );
    assert!(fake.requests().is_empty());
}

#[test]
fn first_response_headers_bounded_by_the_budget() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let fake = Fake::start(vec![body(200, csv(1)).delayed(4_000)]);
    let target = dir.path().join("e.csv");
    fs::write(&target, b"previous export\n").unwrap();
    let started = std::time::Instant::now();
    let out = logs(
        &fake,
        &home,
        &[
            &["events", "--wait", "1s"][..],
            &DAY,
            &["-o", path_arg(&target)],
        ]
        .concat(),
    );
    assert!(started.elapsed() < std::time::Duration::from_secs(3));
    assert_eq!(code(&out), Some(7), "{}", text(&out.stderr));
    assert!(
        text(&out.stderr).ends_with(
            "error: network: no response within --wait 1s\nhint: run the same command again\n"
        ),
        "{}",
        text(&out.stderr)
    );
    assert_eq!(fake.requests().len(), 1);
    assert_eq!(fs::read(&target).unwrap(), b"previous export\n");
}

#[test]
fn exit_6_hint_pins_relative_window() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let fake = Fake::start(vec![app(-18_000), wait()]);
    let target = dir.path().join("e.csv");
    let out = logs_env(
        &fake,
        &home,
        &[("APPMETRICA_TEST_NOW", "2026-12-19T03:05:59Z")],
        &[
            "events",
            "--from",
            "yesterday",
            "--wait",
            "0",
            "-o",
            path_arg(&target),
        ],
    );
    assert_eq!(code(&out), Some(6));
    assert_eq!(fake.requests().len(), 2);
    assert!(text(&out.stderr).ends_with(
        "hint: still preparing — run the same command again (or pin the window: --from \"2026-12-17 00:00:00\" --to \"2026-12-18 22:00:00\")\n"
    ), "{}", text(&out.stderr));
}

#[test]
fn rerun_sends_identical_query() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let fake = Fake::start(vec![wait(), wait()]);
    let target = dir.path().join("e.csv");
    let args = [
        &["events", "--wait", "0", "--fields", "event_name,session_id"][..],
        &DAY,
        &[
            "--limit",
            "200",
            "--by",
            "receive",
            "--where",
            "event_name=Video_Load",
            "--allow-partial",
            "-o",
            path_arg(&target),
        ],
    ]
    .concat();
    assert_eq!(code(&logs(&fake, &home, &args)), Some(6));
    assert_eq!(code(&logs(&fake, &home, &args)), Some(6));
    let reqs = fake.requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].path, reqs[1].path);
    assert_eq!(reqs[0].query, reqs[1].query);
    let expected: Vec<(String, String)> = [
        ("application_id", APP),
        ("date_since", "2026-12-01 00:00:00"),
        ("date_until", "2026-12-01 23:59:59"),
        ("fields", "event_name,session_id"),
        ("limit", "200"),
        ("date_dimension", "receive"),
        ("event_name", "Video_Load"),
        ("skip_unavailable_shards", "true"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    assert_eq!(reqs[0].query, expected);
}

#[test]
fn cut_stream_leaves_no_final_file() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let data = csv(50);
    let half = data.len() / 2;
    let fake = Fake::start(vec![Reply {
        cut_after: Some(half),
        ..body(200, data)
    }]);
    let target = dir.path().join("e.csv");
    let out = logs(
        &fake,
        &home,
        &[&["events"][..], &DAY, &["-o", path_arg(&target)]].concat(),
    );
    assert_eq!(code(&out), Some(7), "{}", text(&out.stderr));
    let err = text(&out.stderr);
    assert!(
        err.contains("error: network: the export body was cut"),
        "{err}"
    );
    assert!(
        err.ends_with("hint: the server keeps the file for 24 h — run the same command again\n"),
        "{err}"
    );
    assert_eq!(fake.requests().len(), 1, "a cut body is not retried");
    assert!(!target.exists());
    assert_no_part(dir.path());
}

#[test]
fn non_export_200_keeps_existing_file() {
    let html = "<!DOCTYPE html><html><body>Sign in</body></html>";
    let cases: Vec<(&str, Reply)> = vec![
        (
            "csv",
            Reply::text(200, html).header("Content-Type", "text/html; charset=utf-8"),
        ),
        // A page labelled as CSV: caught by its first bytes.
        ("csv", body(200, format!("\u{feff}\n  {html}").into_bytes())),
        (
            "json",
            Reply::json(200, &json!({"message": "Sign in first"})),
        ),
        (
            "json",
            Reply::text(200, html).header("Content-Type", "application/xhtml+xml"),
        ),
        // A JSON message where CSV was asked: by its Content-Type, or by its first byte.
        (
            "csv",
            Reply::json(200, &json!({"message": "Sign in first"})),
        ),
        (
            "csv",
            body(200, b"  {\"message\":\"Sign in first\"}".to_vec()),
        ),
        // CSV, but not with the requested columns.
        ("csv", body(200, b"message\nSign in first\n".to_vec())),
        // A page behind more whitespace than one read, only whitespace, or too much of it.
        (
            "csv",
            Reply::text(200, &format!("{}{html}", " ".repeat(600))),
        ),
        (
            "json",
            Reply::text(200, &format!("{}{html}", "\n".repeat(600))),
        ),
        ("csv", Reply::text(200, "   \n\t ")),
        ("csv", Reply::text(200, &" ".repeat(5_000))),
    ];
    for (format, reply) in cases {
        let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        let target = dir.path().join("e.out");
        fs::write(&target, b"previous export\n").unwrap();
        let fake = Fake::start(vec![reply]);
        let out = logs(
            &fake,
            &home,
            &[
                &["events", "--format", format][..],
                &DAY,
                &["-o", path_arg(&target)],
            ]
            .concat(),
        );
        let err = text(&out.stderr);
        assert_eq!(code(&out), Some(7), "{err}");
        assert!(err.contains("unexpected response"), "{err}");
        assert!(!err.contains("Sign in"), "the body is not echoed: {err}");
        assert_eq!(fs::read(&target).unwrap(), b"previous export\n");
        assert_no_part(dir.path());
    }
}

#[test]
fn valid_exports_stay_verbatim() {
    let json_body = br#"{"data":[{"event_name":"Video_Load"},{"event_name":"Purchase_"}]}"#;
    for (format, reply, data) in [
        ("csv", body(200, csv(3)), csv(3)),
        (
            "json",
            Reply {
                body: json_body.to_vec(),
                ..Reply::json(200, &json!({}))
            },
            json_body.to_vec(),
        ),
    ] {
        let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        let target = dir.path().join("e.out");
        fs::write(&target, b"previous export\n").unwrap();
        let fake = Fake::start(vec![reply]);
        let out = logs(
            &fake,
            &home,
            &[
                &["events", "--format", format][..],
                &DAY,
                &["-o", path_arg(&target)],
            ]
            .concat(),
        );
        assert_eq!(code(&out), Some(0), "{}", text(&out.stderr));
        assert_eq!(fs::read(&target).unwrap(), data);
    }
}

/// `logs events --fields <fields> <DAY> -o <out>` with `TMPDIR` in `tmp` (where stdout is staged).
fn logs_to(
    fake: &Fake,
    home: &TempDir,
    tmp: &TempDir,
    fields: &str,
    extra: &[&str],
    out: &str,
) -> Output {
    cli(&fake.url(), home)
        .env("APPMETRICA_TEST_FAST_POLL", "1")
        .env("TMPDIR", tmp.path())
        .env("TMP", tmp.path())
        .env("TEMP", tmp.path())
        .args(["logs", "--app", APP, "events", "--fields", fields])
        .args(DAY)
        .args(extra)
        .args(["-o", out])
        .output()
        .unwrap()
}

fn assert_empty_dir(dir: &TempDir) {
    let left: Vec<_> = fs::read_dir(dir.path()).unwrap().collect();
    assert!(left.is_empty(), "left behind: {left:?}");
}

#[test]
fn duplicated_header_column_is_not_a_requested_field() {
    let wrong = b"event_name,event_name\nPurchase_,Purchase_\n".to_vec();
    let (home, tmp, dir) = (
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    );
    let fake = Fake::start(vec![body(200, wrong.clone())]);
    let out = logs_to(&fake, &home, &tmp, "event_name,event_timestamp", &[], "-");
    assert_eq!(code(&out), Some(7), "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("the CSV header does not match the requested fields"));
    assert!(out.stdout.is_empty());
    assert_empty_dir(&tmp);

    let target = dir.path().join("e.csv");
    fs::write(&target, b"previous-valid-export\n").unwrap();
    let fake = Fake::start(vec![body(200, wrong)]);
    let out = logs_to(
        &fake,
        &home,
        &tmp,
        "event_name,event_timestamp",
        &[],
        path_arg(&target),
    );
    assert_eq!(code(&out), Some(7), "{}", text(&out.stderr));
    assert_eq!(fs::read(&target).unwrap(), b"previous-valid-export\n");
    assert_no_part(dir.path());
}

#[test]
fn duplicated_requested_field_needs_both_columns() {
    let (home, tmp) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let both = b"event_name,event_name\nPurchase_,Purchase_\n".to_vec();
    let fake = Fake::start(vec![
        body(200, both.clone()),
        body(200, b"event_name\nPurchase_\n".to_vec()),
    ]);
    let out = logs_to(&fake, &home, &tmp, "event_name,event_name", &["-q"], "-");
    assert_eq!(code(&out), Some(0), "{}", text(&out.stderr));
    assert_eq!(out.stdout, both);
    let out = logs_to(&fake, &home, &tmp, "event_name,event_name", &["-q"], "-");
    assert_eq!(code(&out), Some(7), "{}", text(&out.stderr));
    assert!(out.stdout.is_empty());
    assert_empty_dir(&tmp);
}

#[test]
fn rejected_export_never_reaches_stdout() {
    const FILE_TOKEN: &str = "file-token-value-for-stdout";
    let (home, tmp) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let dir = home.path().join("appmetrica-cli-rs");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("token.json"),
        json!({ "access_token": FILE_TOKEN }).to_string(),
    )
    .unwrap();
    let cases: Vec<(&str, Reply)> = vec![
        // A CSV header that names neither requested field, but both tokens.
        (
            "csv",
            body(200, format!("{TOKEN},{FILE_TOKEN}\nx,y\n").into_bytes()),
        ),
        // JSON cut short, and JSON without rows.
        (
            "json",
            Reply {
                body: format!("{{\"data\":[{{\"t\":\"{TOKEN} {FILE_TOKEN}\"}}").into_bytes(),
                ..Reply::json(200, &json!({}))
            },
        ),
        (
            "json",
            Reply::json(200, &json!({ "message": format!("{TOKEN} {FILE_TOKEN}") })),
        ),
    ];
    for (format, reply) in cases {
        let fake = Fake::start(vec![reply]);
        let out = logs_to(
            &fake,
            &home,
            &tmp,
            "event_name,event_timestamp",
            &["--format", format],
            "-",
        );
        assert_eq!(code(&out), Some(7), "{format}: {}", text(&out.stderr));
        assert!(out.stdout.is_empty(), "{format}: {}", text(&out.stdout));
        let err = text(&out.stderr);
        assert!(!err.contains(TOKEN) && !err.contains(FILE_TOKEN), "{err}");
        assert_empty_dir(&tmp);
    }
}

#[test]
fn valid_export_to_stdout_stays_verbatim() {
    let (home, tmp) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let data =
        b"\xEF\xBB\xBFevent_timestamp,event_name\n1764547200,\"Video_Load, \"\"x\"\"\"\n".to_vec();
    let json_body = br#"{"data":[{"event_name":"Purchase_"}]}"#.to_vec();
    let fake = Fake::start(vec![
        body(200, data.clone()),
        Reply {
            body: json_body.clone(),
            ..Reply::json(200, &json!({}))
        },
    ]);
    let out = logs_to(&fake, &home, &tmp, "event_name,event_timestamp", &[], "-");
    assert_eq!(code(&out), Some(0), "{}", text(&out.stderr));
    assert_eq!(out.stdout, data);
    let out = logs_to(&fake, &home, &tmp, "event_name", &["--format", "json"], "-");
    assert_eq!(code(&out), Some(0), "{}", text(&out.stderr));
    assert_eq!(out.stdout, json_body);
    assert_empty_dir(&tmp);
}

#[test]
fn cut_hint_drops_fresh_and_pins_relative_window() {
    let home = TempDir::new().unwrap();
    let data = csv(50);
    let half = data.len() / 2;
    let fake = Fake::start(vec![
        app(-18_000),
        Reply {
            cut_after: Some(half),
            ..body(200, data)
        },
    ]);
    let out = logs_env(
        &fake,
        &home,
        &[("APPMETRICA_TEST_NOW", "2026-12-19T03:05:59Z")],
        &["events", "--from", "yesterday", "--fresh", "-o", "-"],
    );
    assert_eq!(code(&out), Some(7), "{}", text(&out.stderr));
    assert!(text(&out.stderr).ends_with(
        "hint: the server keeps the file for 24 h — run the same command again without --fresh (or pin the window: --from \"2026-12-17 00:00:00\" --to \"2026-12-18 22:00:00\")\n"
    ), "{}", text(&out.stderr));
}

#[test]
fn cut_stream_keeps_existing_file() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let data = csv(50);
    let fake = Fake::start(vec![Reply {
        cut_after: Some(10),
        ..body(200, data)
    }]);
    let target = dir.path().join("e.csv");
    fs::write(&target, "previous export").unwrap();
    let out = logs(
        &fake,
        &home,
        &[&["events"][..], &DAY, &["-o", path_arg(&target)]].concat(),
    );
    assert_eq!(code(&out), Some(7));
    assert_eq!(fs::read_to_string(&target).unwrap(), "previous export");
    assert_no_part(dir.path());
}

#[test]
fn existing_file_replaced_on_success() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let data = csv(4);
    let fake = Fake::start(vec![Reply {
        gzip: true,
        ..body(200, data.clone())
    }]);
    let target = dir.path().join("e.csv");
    fs::write(&target, "previous export").unwrap();
    let out = logs(
        &fake,
        &home,
        &[&["events"][..], &DAY, &["-o", path_arg(&target)]].concat(),
    );
    assert_eq!(code(&out), Some(0), "{}", text(&out.stderr));
    assert_eq!(fs::read(&target).unwrap(), data, "gzip decoded, replaced");
    assert!(text(&out.stderr).contains("rows 4"));
}

#[test]
fn queue_full_429_then_200() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let fake = Fake::start(vec![
        Reply::text(429, "There are already 3 enqueued queries"),
        body(200, csv(1)),
    ]);
    let target = dir.path().join("e.csv");
    let out = logs(
        &fake,
        &home,
        &[&["events"][..], &DAY, &["-o", path_arg(&target)]].concat(),
    );
    assert_eq!(code(&out), Some(0), "{}", text(&out.stderr));
    assert_eq!(fake.requests().len(), 2);
    assert!(text(&out.stderr).contains("the queue of 3 exports per app is full; waiting… 0s"));
}

#[test]
fn queue_full_429_exhausted_exit_5() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let fake = Fake::start((0..5).map(|_| Reply::text(429, "queue full")).collect());
    let target = dir.path().join("e.csv");
    let out = logs(
        &fake,
        &home,
        &[
            &["events", "--wait", "15s"][..],
            &DAY,
            &["-o", path_arg(&target)],
        ]
        .concat(),
    );
    assert_eq!(code(&out), Some(5));
    // 0 s and 5 s; none at the budget end (15 s).
    assert_eq!(fake.requests().len(), 2);
    assert!(text(&out.stderr).ends_with(
        "error: quota: HTTP 429: the queue of 3 Logs exports per app is full (waited 15s)\nhint: see the queued exports: appmetrica-cli-rs logs queue --app 1234567; then run the same command again\n"
    ), "{}", text(&out.stderr));
}

#[test]
fn server_5xx_then_200() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let fake = Fake::start(vec![Reply::text(503, "busy"), body(200, csv(2))]);
    let target = dir.path().join("e.csv");
    let out = logs(
        &fake,
        &home,
        &[&["events"][..], &DAY, &["-o", path_arg(&target)]].concat(),
    );
    assert_eq!(code(&out), Some(0), "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("logs: HTTP 503; retrying… 0s"));

    let fake = Fake::start((0..5).map(|_| Reply::text(502, "bad gateway")).collect());
    let out = logs(
        &fake,
        &home,
        &[
            &["events", "--wait", "6s"][..],
            &DAY,
            &["-o", path_arg(&target)],
        ]
        .concat(),
    );
    assert_eq!(code(&out), Some(7));
    assert!(text(&out.stderr).ends_with(
        "error: network: HTTP 502 after 2 attempts\nhint: run the same command again\n"
    ));
}

#[test]
fn unknown_field_400_hint() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let fake = Fake::start(vec![Reply::json(
        400,
        // The live message text (probed 2026-12-19).
        &json!({"errors": [{"message": "Undefined parameter: event_nme in fields"}]}),
    )]);
    let target = dir.path().join("e.csv");
    let out = logs(
        &fake,
        &home,
        &[
            &["events", "--fields", "event_nme,event_datetime"][..],
            &DAY,
            &["-o", path_arg(&target)],
        ]
        .concat(),
    );
    assert_eq!(code(&out), Some(4));
    assert_eq!(
        text(&out.stderr),
        "warning: event_nme is not in the catalog; nearest: event_name\n\
         error: api: HTTP 400: Undefined parameter: event_nme in fields\nhint: nearest: event_name\n"
    );
}

#[test]
fn unknown_field_warns_and_sends() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let fields = ["event_nme", "zzzzzzzz", "event_name"];
    let fake = Fake::start(vec![body(200, r#gen::logs_csv(3, "events", &fields, 1))]);
    let target = dir.path().join("e.csv");
    let out = logs(
        &fake,
        &home,
        &[
            &["events", "-q", "--fields", "event_nme,zzzzzzzz,event_name"][..],
            &DAY,
            &["-o", path_arg(&target)],
        ]
        .concat(),
    );
    assert_eq!(code(&out), Some(0));
    let err = text(&out.stderr);
    assert!(err.starts_with(
        "warning: event_nme is not in the catalog; nearest: event_name\nwarning: zzzzzzzz is not in the catalog\n"
    ), "{err}");
    assert_eq!(
        param(&fake.requests()[0], "fields"),
        Some("event_nme,zzzzzzzz,event_name")
    );
}

#[test]
fn fields_default_includes_device_id_excludes_ad_ids() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let fake = Fake::start(vec![body(200, csv(1))]);
    let target = dir.path().join("e.csv");
    let out = logs(
        &fake,
        &home,
        &[&["events"][..], &DAY, &["-o", path_arg(&target)]].concat(),
    );
    assert_eq!(code(&out), Some(0));
    let reqs = fake.requests();
    let fields: Vec<&str> = param(&reqs[0], "fields").unwrap().split(',').collect();
    for must in [
        "appmetrica_device_id",
        "profile_id",
        "event_name",
        "event_datetime",
    ] {
        assert!(fields.contains(&must), "{must}");
    }
    for never in [
        "google_aid",
        "ios_ifa",
        "ios_ifv",
        "android_id",
        "device_ipv6",
    ] {
        assert!(!fields.contains(&never), "{never}");
    }
}

#[test]
fn multiple_where_sent_in_order_without_warning() {
    // Live (2026-12-19): two filters combine as AND, so no warning.
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let fake = Fake::start(vec![body(200, csv(1))]);
    let target = dir.path().join("e.csv");
    let out = logs(
        &fake,
        &home,
        &[
            &["events"][..],
            &DAY,
            &[
                "--where",
                "event_name=Video_Load",
                "--where",
                "os_name=ios",
                "-o",
                path_arg(&target),
            ],
        ]
        .concat(),
    );
    assert_eq!(code(&out), Some(0));
    assert!(
        !text(&out.stderr).contains("warning"),
        "{}",
        text(&out.stderr)
    );
    let reqs = fake.requests();
    assert_eq!(param(&reqs[0], "event_name"), Some("Video_Load"));
    assert_eq!(param(&reqs[0], "os_name"), Some("ios"));
}

#[test]
fn allow_partial_param_and_header_in_summary() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let fake = Fake::start(vec![body(200, csv(1)).header("Shards-Unavailable", "12.5")]);
    let target = dir.path().join("e.csv");
    let out = logs(
        &fake,
        &home,
        &[
            &["events", "--allow-partial"][..],
            &DAY,
            &["-o", path_arg(&target)],
        ]
        .concat(),
    );
    assert_eq!(code(&out), Some(0));
    let reqs = fake.requests();
    assert_eq!(
        reqs[0].query.last().map(|(k, v)| (k.as_str(), v.as_str())),
        Some(("skip_unavailable_shards", "true"))
    );
    assert!(text(&out.stderr).contains(" · shards unavailable: 12.5 · "));
}

#[test]
fn fresh_sends_no_cache_first_only() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let target = dir.path().join("e.csv");
    // Rolling window: later polls ask for a file at most 10 minutes old.
    let fake = Fake::start(vec![app(0), wait(), wait(), body(200, csv(1))]);
    let out = logs_env(
        &fake,
        &home,
        &[("APPMETRICA_TEST_NOW", "2026-12-19T12:37:15Z")],
        &[
            "events",
            "--from",
            "today",
            "--fresh",
            "-o",
            path_arg(&target),
        ],
    );
    assert_eq!(code(&out), Some(0), "{}", text(&out.stderr));
    let headers: Vec<Option<String>> = exports(&fake)
        .iter()
        .map(|r| r.header("cache-control").map(str::to_string))
        .collect();
    assert_eq!(
        headers,
        [
            Some("no-cache".to_string()),
            Some("max-age=600".to_string()),
            Some("max-age=600".to_string())
        ]
    );
    // Past window: later polls send no header.
    let fake = Fake::start(vec![wait(), body(200, csv(1))]);
    let out = logs(
        &fake,
        &home,
        &[&["events", "--fresh"][..], &DAY, &["-o", path_arg(&target)]].concat(),
    );
    assert_eq!(code(&out), Some(0));
    let reqs = fake.requests();
    assert_eq!(reqs[0].header("cache-control"), Some("no-cache"));
    assert_eq!(reqs[1].header("cache-control"), None);
}

#[test]
fn head_prints_n_rows_cells_cut_at_200() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let long = "x".repeat(300);
    let data = format!(
        "event_name,event_json\nVideo_Load,\"{long}\"\nPurchase_,\"a\nb \"\"q\"\"\"\nLevel_Start,c\n"
    );
    let fake = Fake::start(vec![body(200, data.clone().into_bytes())]);
    let target = dir.path().join("e.csv");
    let out = logs(
        &fake,
        &home,
        &[
            &["events", "--fields", "event_name,event_json", "--head", "2"][..],
            &DAY,
            &["-o", path_arg(&target)],
        ]
        .concat(),
    );
    assert_eq!(code(&out), Some(0), "{}", text(&out.stderr));
    assert_eq!(fs::read_to_string(&target).unwrap(), data, "file verbatim");
    let cut = format!("{}…", "x".repeat(199));
    assert_eq!(
        text(&out.stdout),
        format!("event_name\tevent_json\nVideo_Load\t{cut}\nPurchase_\ta\\nb \"q\"\n")
    );
    assert!(text(&out.stderr).contains("rows 3"));
}

#[test]
fn json_rows_counted_streaming() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let data = r#gen::logs_json(5, "crashes", &["crash_group_id", "crash", "os_name"], 7);
    let fake = Fake::start(vec![body(200, data.clone())]);
    let target = dir.path().join("c.json");
    let out = logs(
        &fake,
        &home,
        &[
            &[
                "crashes",
                "--format",
                "json",
                "--fields",
                "crash_group_id,crash,os_name",
            ][..],
            &DAY,
            &["-o", path_arg(&target)],
        ]
        .concat(),
    );
    assert_eq!(code(&out), Some(0), "{}", text(&out.stderr));
    assert_eq!(fake.requests()[0].path, "/logs/v1/export/crashes.json");
    assert_eq!(fs::read(&target).unwrap(), data);
    assert!(text(&out.stderr).contains(" · rows 7 · "));
}

#[test]
fn stdout_stream() {
    let home = TempDir::new().unwrap();
    // Invalid UTF-8 survives only if the bytes bypass the buffered, re-encoded stdout path.
    let mut data = csv(20);
    data.extend_from_slice(b"Video_Load,\"\xff\xfe raw\",x\n");
    let fake = Fake::start(vec![wait(), body(200, data.clone())]);
    let out = logs(
        &fake,
        &home,
        &[&["events"][..], &DAY, &["-o", "-"]].concat(),
    );
    assert_eq!(code(&out), Some(0), "{}", text(&out.stderr));
    assert_eq!(out.stdout, data);
    let err = text(&out.stderr);
    assert!(
        err.lines()
            .last()
            .unwrap()
            .starts_with("stdout · rows 21 · "),
        "{err}"
    );

    // A cut after bytes went out: exit 7.
    let fake = Fake::start(vec![Reply {
        cut_after: Some(data.len() / 2),
        ..body(200, data.clone())
    }]);
    let out = logs(
        &fake,
        &home,
        &[&["events"][..], &DAY, &["-o", "-"]].concat(),
    );
    assert_eq!(code(&out), Some(7));
}

#[test]
fn push_tokens_needs_a_window() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let fake = Fake::start(vec![body(200, b"token\nabc\n".to_vec())]);
    let target = dir.path().join("p.csv");
    let out = logs(
        &fake,
        &home,
        &[
            &["push_tokens", "--fields", "token"][..],
            &DAY,
            &["-o", path_arg(&target)],
        ]
        .concat(),
    );
    assert_eq!(code(&out), Some(0), "{}", text(&out.stderr));
    let reqs = fake.requests();
    assert_eq!(reqs[0].path, "/logs/v1/export/push_tokens.csv");
    assert_eq!(
        keys(&reqs[0]),
        ["application_id", "date_since", "date_until", "fields"]
    );
}

#[test]
fn usage_errors_send_nothing() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let fake = Fake::start(vec![]);
    let file = dir.path().join("e.csv");
    let file = path_arg(&file);
    let missing = dir.path().join("missing").join("e.csv");
    let cases: Vec<(Vec<&str>, &str)> = vec![
        (
            [&["events"][..], &DAY].concat(),
            "error: usage: `logs <table>` needs -o FILE\n",
        ),
        (
            [&["events", "--json", "-o", file][..], &DAY].concat(),
            "hint: use --format json\n",
        ),
        (
            [&["events", "--raw", "-o", file][..], &DAY].concat(),
            "hint: use --format json\n",
        ),
        (
            [&["events", "--head", "3", "-o", "-"][..], &DAY].concat(),
            "--head needs -o FILE",
        ),
        (
            [
                &["events", "--head", "3", "--format", "json", "-o", file][..],
                &DAY,
            ]
            .concat(),
            "--head works only with --format csv",
        ),
        (vec!["events", "-o", file], "`logs events` needs --from"),
        (
            vec!["push_tokens", "-o", file],
            "`logs push_tokens` needs --from",
        ),
        (
            [&["postbacks", "--by", "receive", "-o", file][..], &DAY].concat(),
            "`postbacks` takes no --by receive",
        ),
        (
            [
                &["events", "--where", "date_since=2026-01-01", "-o", file][..],
                &DAY,
            ]
            .concat(),
            "hint: use --from\n",
        ),
        (
            [&["events", "--where", "limit=5", "-o", file][..], &DAY].concat(),
            "hint: use --limit\n",
        ),
        (
            [&["events", "-o", path_arg(&missing)][..], &DAY].concat(),
            "does not exist",
        ),
        (
            [&["events", "-o", path_arg(dir.path())][..], &DAY].concat(),
            "is not a file path",
        ),
        (
            [&["events", "--from", "soon", "-o", file][..]].concat(),
            "--from: expected",
        ),
        (
            [&["events", "--wait", "5d", "-o", file][..], &DAY].concat(),
            "expected e.g. 90s, 30m, 2h or seconds",
        ),
    ];
    for (args, expected) in cases {
        let out = logs(&fake, &home, &args);
        assert_eq!(code(&out), Some(2), "{args:?}");
        assert!(
            text(&out.stderr).contains(expected),
            "{args:?}: {}",
            text(&out.stderr)
        );
    }
    assert!(fake.requests().is_empty());
    assert_no_part(dir.path());
}

#[test]
fn unknown_table_lists_tables() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![]);
    let out = cli(&fake.url(), &home)
        .env_remove("APPMETRICA_TOKEN")
        .args(["logs", "evnts", "--app", APP, "-o", "x.csv"])
        .output()
        .unwrap();
    assert_eq!(code(&out), Some(2));
    assert_eq!(
        text(&out.stderr),
        "error: usage: unknown Logs table\nhint: tables: ad_revenue_events, clicks, crashes, deeplinks, ecommerce_events, errors, events, installations, postbacks, profiles_v2, push_tokens, revenue_events, sessions_starts\n"
    );
    assert!(fake.requests().is_empty());
}

#[test]
fn token_never_in_output() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let target = dir.path().join("e.csv");
    for (status, code_expected) in [(400, 4), (401, 3), (404, 4)] {
        let fake = Fake::start(vec![Reply::json(
            status,
            &json!({"errors": [{"message": format!("bad request; Authorization: OAuth {TOKEN}; field {TOKEN}")}]}),
        )]);
        let out = logs(
            &fake,
            &home,
            &[
                &["events", "--fields", &format!("x{TOKEN}")][..],
                &DAY,
                &["--where", &format!("{TOKEN}=1"), "-o", path_arg(&target)],
            ]
            .concat(),
        );
        assert_eq!(code(&out), Some(code_expected));
        let all = format!("{}{}", text(&out.stdout), text(&out.stderr));
        assert!(!all.contains(TOKEN), "{all}");
        assert!(all.contains("<redacted>"), "{all}");
    }
    let out = cli("http://127.0.0.1:9", &home)
        .env("APPMETRICA_TEST_FAST_POLL", "1")
        .args([
            "logs",
            "events",
            "--app",
            APP,
            "--wait",
            "5s",
            "-o",
            path_arg(&target),
        ])
        .args(DAY)
        .output()
        .unwrap();
    assert_eq!(code(&out), Some(7), "{}", text(&out.stderr));
    assert!(!text(&out.stderr).contains(TOKEN));
}

#[test]
fn auth_error_hint() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let fake = Fake::start(vec![Reply::text(403, "Access denied")]);
    let target = dir.path().join("e.csv");
    let out = logs(
        &fake,
        &home,
        &[&["events"][..], &DAY, &["-o", path_arg(&target)]].concat(),
    );
    assert_eq!(code(&out), Some(3));
    assert_eq!(
        text(&out.stderr),
        "error: token: HTTP 403: Access denied\nhint: appmetrica-cli-rs auth status\n"
    );
    assert_eq!(fake.requests().len(), 1);
}

#[test]
fn logs_queue_path() {
    let home = TempDir::new().unwrap();
    let queue = json!([
        {"application_id": 1234567, "request_id": "112233", "status": 0, "total_progress": 0.5},
        {"application_id": 1234567, "request_id": "445566", "status": 1, "total_progress": 1}
    ]);
    let fake = Fake::start(vec![Reply::json(200, &queue), Reply::json(200, &json!([]))]);
    let out = cli(&fake.url(), &home)
        .args(["logs", "queue", "--app", APP])
        .output()
        .unwrap();
    assert_eq!(code(&out), Some(0), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "application_id\trequest_id\tstatus\ttotal_progress\n\
         1234567\t112233\t0\t0.5\n1234567\t445566\t1\t1\n# rows 2\n"
    );
    let out = cli(&fake.url(), &home)
        .args(["--app", APP, "logs", "queue", "--json"])
        .output()
        .unwrap();
    assert_eq!(code(&out), Some(0));
    let reqs = fake.requests();
    for r in &reqs {
        assert_eq!(r.path, "/logs/v1/export/get_active_queries");
        assert_eq!(r.query, [("application_id".to_string(), APP.to_string())]);
    }
}

#[test]
fn logs_help_has_examples_and_tables() {
    let home = TempDir::new().unwrap();
    for args in [
        &["logs", "--help"][..],
        &["logs", "events", "--help"],
        &["logs", "queue", "--help"],
    ] {
        let out = cli("unused", &home).args(args).output().unwrap();
        assert_eq!(code(&out), Some(0), "{args:?}");
        let help = text(&out.stdout);
        assert!(
            help.contains("Examples:\n  appmetrica-cli-rs logs "),
            "{args:?}"
        );
        assert!(help.contains("--app 1234567"), "{args:?}");
    }
    let help = text(
        &cli("unused", &home)
            .args(["logs", "--help"])
            .output()
            .unwrap()
            .stdout,
    );
    assert!(help.contains("Tables: ad_revenue_events, clicks, "));
    assert!(help.contains("--where <FIELD=VALUE>"));
    assert!(help.contains("Video_Load"));
}

#[test]
fn stdout_closed_early_exits_0() {
    use std::io::Read;
    use std::process::Stdio;
    let home = TempDir::new().unwrap();
    // Far more than a pipe buffer, so the writer meets the closed pipe.
    let fake = Fake::start(vec![body(200, csv(60_000))]);
    let mut child = support::std_cli(&fake.url(), &home)
        .args(["logs", "events", "--app", APP, "-o", "-"])
        .args(DAY)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let mut first = [0u8; 16];
    stdout.read_exact(&mut first).unwrap();
    drop(stdout);
    let out = child.wait_with_output().unwrap();
    assert_eq!(code(&out), Some(0), "{}", text(&out.stderr));
    assert!(out.stderr.is_empty(), "{}", text(&out.stderr));
}

#[test]
fn fresh_keeps_no_cache_until_accepted() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let fake = Fake::start(vec![
        Reply::text(429, "queue full"),
        wait(),
        body(200, csv(1)),
    ]);
    let target = dir.path().join("e.csv");
    let out = logs(
        &fake,
        &home,
        &[&["events", "--fresh"][..], &DAY, &["-o", path_arg(&target)]].concat(),
    );
    assert_eq!(code(&out), Some(0), "{}", text(&out.stderr));
    let headers: Vec<Option<String>> = fake
        .requests()
        .iter()
        .map(|r| r.header("cache-control").map(str::to_string))
        .collect();
    assert_eq!(
        headers,
        [
            Some("no-cache".to_string()),
            Some("no-cache".to_string()),
            None
        ]
    );
}

#[test]
fn fresh_exit_6_hint_drops_fresh() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let fake = Fake::start(vec![wait()]);
    let target = dir.path().join("e.csv");
    let out = logs(
        &fake,
        &home,
        &[
            &["events", "--fresh", "--wait", "0"][..],
            &DAY,
            &["-o", path_arg(&target)],
        ]
        .concat(),
    );
    assert_eq!(code(&out), Some(6));
    assert!(
        text(&out.stderr)
            .ends_with("hint: still preparing — run the same command again without --fresh\n")
    );
}

#[test]
fn window_ending_today_asks_for_a_recent_file() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let target = dir.path().join("e.csv");
    let now = [("APPMETRICA_TEST_NOW", "2026-12-19T12:37:15Z")];
    // Today's date written out: no app request, full day, but max-age.
    let fake = Fake::start(vec![body(200, csv(1))]);
    let out = logs_env(
        &fake,
        &home,
        &now,
        &[
            "events",
            "--from",
            "2026-12-19",
            "--to",
            "2026-12-19",
            "-o",
            path_arg(&target),
        ],
    );
    assert_eq!(code(&out), Some(0), "{}", text(&out.stderr));
    let reqs = fake.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(param(&reqs[0], "date_until"), Some("2026-12-19 23:59:59"));
    assert_eq!(reqs[0].header("cache-control"), Some("max-age=600"));
    // `--to today` and `--to 0daysAgo`: rounded app-local now, max-age.
    for to in ["today", "0daysAgo"] {
        let fake = Fake::start(vec![app(0), body(200, csv(1))]);
        let out = logs_env(
            &fake,
            &home,
            &now,
            &[
                "events",
                "--from",
                "yesterday",
                "--to",
                to,
                "-o",
                path_arg(&target),
            ],
        );
        assert_eq!(code(&out), Some(0), "{}", text(&out.stderr));
        let export = &fake.requests()[1];
        assert_eq!(
            param(export, "date_since"),
            Some("2026-12-18 00:00:00"),
            "{to}"
        );
        assert_eq!(
            param(export, "date_until"),
            Some("2026-12-19 12:30:00"),
            "{to}"
        );
        assert_eq!(export.header("cache-control"), Some("max-age=600"), "{to}");
    }
}

#[test]
fn from_today_just_after_midnight_is_usage_error() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let fake = Fake::start(vec![app(10_800)]);
    let target = dir.path().join("e.csv");
    // 21:05 UTC is 00:05 at +03:00: the rounded end equals the start.
    let out = logs_env(
        &fake,
        &home,
        &[("APPMETRICA_TEST_NOW", "2026-12-19T21:05:00Z")],
        &["events", "--from", "today", "-o", path_arg(&target)],
    );
    assert_eq!(code(&out), Some(2));
    assert!(
        text(&out.stderr).ends_with("hint: use --from yesterday\n"),
        "{}",
        text(&out.stderr)
    );
    assert_eq!(fake.requests().len(), 1, "only the app request");
}

#[test]
fn status_420_and_network_error_then_200() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let target = dir.path().join("e.csv");
    // A header line without a colon: the client cannot parse the answer (a transport error).
    let broken = Reply::text(200, "x").header("X-Broken", "a\r\nnot a header");
    let fake = Fake::start(vec![
        Reply::text(420, "enhance your calm"),
        broken,
        body(200, csv(2)),
    ]);
    let out = logs(
        &fake,
        &home,
        &[&["events"][..], &DAY, &["-o", path_arg(&target)]].concat(),
    );
    assert_eq!(code(&out), Some(0), "{}", text(&out.stderr));
    let err = text(&out.stderr);
    assert!(
        err.contains("logs: HTTP 420, the queue of 3 exports per app is full; waiting… 0s"),
        "{err}"
    );
    assert!(err.contains("logs: network error; retrying… 5s"), "{err}");
    assert_eq!(fake.requests().len(), 3);
    assert!(err.contains("rows 2"));
}

#[test]
fn users_part_file_is_never_touched() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let target = dir.path().join("e.csv");
    let own = dir.path().join("e.csv.part");
    fs::write(&own, "mine").unwrap();
    let data = csv(30);
    let fake = Fake::start(vec![
        Reply {
            cut_after: Some(10),
            ..body(200, data.clone())
        },
        body(200, data.clone()),
    ]);
    let args = [&["events"][..], &DAY, &["-o", path_arg(&target)]].concat();
    assert_eq!(code(&logs(&fake, &home, &args)), Some(7));
    assert_eq!(code(&logs(&fake, &home, &args)), Some(0));
    assert_eq!(fs::read_to_string(&own).unwrap(), "mine");
    assert_eq!(fs::read(&target).unwrap(), data);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[test]
fn profiles_params_are_not_counted_as_filters() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let fake = Fake::start(vec![body(200, b"profile_id\n1\n".to_vec())]);
    let target = dir.path().join("p.csv");
    let out = logs(
        &fake,
        &home,
        &[
            &["profiles_v2", "--fields", "profile_id"][..],
            &DAY,
            &[
                "--where",
                "version=2",
                "--where",
                "update_timestamp=1700000000",
                "--where",
                "os_name=ios",
                "-o",
                path_arg(&target),
            ],
        ]
        .concat(),
    );
    assert_eq!(code(&out), Some(0), "{}", text(&out.stderr));
    assert!(
        !text(&out.stderr).contains("warning"),
        "{}",
        text(&out.stderr)
    );
}

#[test]
fn recent_past_window_refuses_files_built_before_its_end() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let target = dir.path().join("e.csv");
    let fake = Fake::start(vec![body(200, csv(1)), body(200, csv(1))]);
    // Yesterday's window, the next day at 16:00 UTC: it ended everywhere at 11:59:59 UTC, so
    // only a file built since then (4 h 1 s) is acceptable.
    let args = [
        "events",
        "--from",
        "2026-12-18",
        "--to",
        "2026-12-18",
        "-o",
        path_arg(&target),
    ];
    let out = logs_env(
        &fake,
        &home,
        &[("APPMETRICA_TEST_NOW", "2026-12-19T16:00:00Z")],
        &args,
    );
    assert_eq!(code(&out), Some(0), "{}", text(&out.stderr));
    // Two days later the server's 24 h retention guarantees that: no header.
    let out = logs_env(
        &fake,
        &home,
        &[("APPMETRICA_TEST_NOW", "2026-12-21T00:00:00Z")],
        &args,
    );
    assert_eq!(code(&out), Some(0), "{}", text(&out.stderr));
    let reqs = fake.requests();
    assert_eq!(reqs[0].header("cache-control"), Some("max-age=14401"));
    assert_eq!(reqs[1].header("cache-control"), None);
}

#[test]
fn max_age_grows_per_poll_after_a_window_ends() {
    // A daily run at 12:00 UTC for yesterday: the window ended everywhere at 11:59:59, so the
    // first request allows a 1 s old file; later polls allow the file built since.
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let target = dir.path().join("e.csv");
    let now = [("APPMETRICA_TEST_NOW", "2026-12-19T12:00:00Z")];
    for (fresh, first) in [(false, "max-age=1"), (true, "no-cache")] {
        let fake = Fake::start(vec![wait(), wait(), body(200, csv(1))]);
        let mut args = vec!["events", "--from", "2026-12-18", "--to", "2026-12-18"];
        if fresh {
            args.push("--fresh");
        }
        args.extend(["-o", path_arg(&target)]);
        let out = logs_env(&fake, &home, &now, &args);
        assert_eq!(code(&out), Some(0), "{}", text(&out.stderr));
        let reqs = fake.requests();
        let headers: Vec<Option<&str>> = reqs.iter().map(|r| r.header("cache-control")).collect();
        assert_eq!(
            headers,
            [Some(first), Some("max-age=6"), Some("max-age=16")]
        );
        // The request itself never changes.
        assert!(
            reqs.iter()
                .all(|r| r.path == reqs[0].path && r.query == reqs[0].query)
        );
    }
}
