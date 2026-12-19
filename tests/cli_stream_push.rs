mod support;

use std::fs;
use std::process::Output;

use serde_json::json;
use support::{Fake, Reply, TOKEN, cli, text};
use tempfile::TempDir;

const APP: &str = "1234567";

fn run(fake: &Fake, home: &TempDir, env: &[(&str, &str)], args: &[&str]) -> Output {
    let mut cmd = cli(&fake.url(), home);
    cmd.args(args);
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.output().unwrap()
}

/// File names in `dir`, sorted.
fn names(dir: &TempDir) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn pairs(q: &[(String, String)]) -> Vec<(&str, &str)> {
    q.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect()
}

fn html_403() -> Reply {
    Reply {
        headers: vec![("Content-Type".into(), "text/html".into())],
        ..Reply::text(
            403,
            "<html><head><title>Error 403 Forbidden</title></head><body>HTTP ERROR 403</body></html>",
        )
    }
}

fn data(body: &[u8]) -> Reply {
    Reply {
        status: 200,
        headers: vec![("Content-Type".into(), "text/csv".into())],
        body: body.to_vec(),
        gzip: false,
        cut_after: None,
    }
}

#[test]
fn stream_status_path_and_table() {
    let fake = Fake::start(vec![Reply::json(
        200,
        &json!({"status":{"streams":[{"data_type":"event","stream_windows":[
            {"stream_window_timestamp":1767225600,"export_schema_id":1,"payload_bytes":120,"event_count":4,"update_timestamp":1767225900}]}],
            "export_fields":[{"export_schema_id":1,"field_names":["event_name"]}]}}),
    )]);
    let home = TempDir::new().unwrap();
    let out = run(&fake, &home, &[], &["stream", "status", "--app", APP]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let req = &fake.requests()[0];
    assert_eq!(req.path, "/datastream/v1/application/1234567/status");
    assert!(req.query.is_empty());
    let stdout = text(&out.stdout);
    assert!(
        stdout.starts_with("data_type\twindow\twindow_utc\tevents\tbytes\tschema\tupdated_utc\n")
    );
    assert!(
        stdout
            .contains("event\t1767225600\t2026-01-01T00:00:00Z\t4\t120\t1\t2026-01-01T00:05:00Z\n")
    );
    assert!(stdout.contains("# streams 1, windows 1"));
}

#[test]
fn stream_settings_path_and_table() {
    let fake = Fake::start(vec![Reply::json(
        200,
        &json!({"settings":{"ui_checkbox_enabled":true,"export_fields":[
            {"data_type":"event","enabled":true,"export_format":"csv","fields":["a","b"],"include_events":[],"exclude_events":["Video_Load"]}]}}),
    )]);
    let home = TempDir::new().unwrap();
    let out = run(&fake, &home, &[], &["stream", "settings", "--app", APP]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(
        fake.requests()[0].path,
        "/management/v1/application/1234567/datastream/settings"
    );
    let stdout = text(&out.stdout);
    assert!(stdout.contains("event\ttrue\tcsv\t2\t0\t1\t\n"), "{stdout}");
    assert!(stdout.contains("# data stream enabled: true"));
    // Event names appear only on request.
    assert!(!stdout.contains("Video_Load"));
}

#[test]
fn stream_download_part_rename() {
    let body = b"event_name,event_timestamp\nPurchase_,1767225601\n";
    let fake = Fake::start(vec![data(body)]);
    let home = TempDir::new().unwrap();
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("events.csv");
    let out = run(
        &fake,
        &home,
        &[],
        &[
            "stream",
            "download",
            "--app",
            APP,
            "--type",
            "session_start",
            "--window",
            "1767225600",
            "-o",
            file.to_str().unwrap(),
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(fs::read(&file).unwrap(), body);
    assert_eq!(names(&dir), ["events.csv"], "only the target file remains");
    let req = &fake.requests()[0];
    assert_eq!(req.path, "/datastream/v1/application/1234567/data");
    assert_eq!(
        pairs(&req.query),
        [
            ("data_type", "session_start"),
            ("stream_window_timestamp", "1767225600")
        ]
    );
    assert_eq!(req.header("accept"), Some("*/*"));
    assert!(text(&out.stderr).contains(" bytes · window 1767225600"));
    assert!(out.stdout.is_empty());
}

#[test]
fn stream_download_to_stdout() {
    let body = b"a,b\n1,2\n";
    let fake = Fake::start(vec![data(body)]);
    let home = TempDir::new().unwrap();
    let out = run(
        &fake,
        &home,
        &[],
        &[
            "stream", "download", "--app", APP, "--type", "event", "--window", "1", "-o", "-",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(out.stdout, body);
}

#[test]
fn stream_download_cut_body_removes_part() {
    let fake = Fake::start(vec![Reply {
        cut_after: Some(4),
        ..data(b"a,b\n1,2\n3,4\n")
    }]);
    let home = TempDir::new().unwrap();
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("w.csv");
    let out = run(
        &fake,
        &home,
        &[],
        &[
            "stream",
            "download",
            "--app",
            APP,
            "--type",
            "event",
            "--window",
            "1",
            "-o",
            file.to_str().unwrap(),
        ],
    );
    assert_eq!(out.status.code(), Some(7), "{}", text(&out.stderr));
    assert!(text(&out.stderr).contains("hint: the download was cut"));
    assert!(!file.exists());
    assert!(
        names(&dir).is_empty(),
        "no target and no part file: {:?}",
        names(&dir)
    );
}

#[test]
fn stream_download_page_keeps_existing_file() {
    let html = "<html><body>Sign in</body></html>";
    for reply in [
        Reply::text(200, html).header("Content-Type", "text/html"),
        data(html.as_bytes()),
        Reply::text(200, &format!("{}{html}", " ".repeat(64))),
        Reply::text(200, &" ".repeat(5_000)),
    ] {
        let fake = Fake::start(vec![reply]);
        let home = TempDir::new().unwrap();
        let dir = TempDir::new().unwrap();
        let file = dir.path().join("w.csv");
        fs::write(&file, b"previous window\n").unwrap();
        let out = run(
            &fake,
            &home,
            &[],
            &[
                "stream",
                "download",
                "--app",
                APP,
                "--type",
                "event",
                "--window",
                "1",
                "-o",
                file.to_str().unwrap(),
            ],
        );
        let err = text(&out.stderr);
        assert_eq!(out.status.code(), Some(7), "{err}");
        assert!(err.contains("unexpected response"), "{err}");
        assert!(!err.contains("Sign in"), "{err}");
        assert_eq!(fs::read(&file).unwrap(), b"previous window\n");
        assert_eq!(names(&dir), ["w.csv"]);
    }
}

#[test]
fn stream_download_json_and_csv_windows_stay_verbatim() {
    let json_window = b"{\"event_name\":\"Video_Load\"}\n{\"event_name\":\"Purchase_\"}\n";
    let csv_window = b"\n event_name\nVideo_Load\n";
    for (reply, body) in [
        (
            Reply {
                body: json_window.to_vec(),
                ..Reply::json(200, &serde_json::json!({}))
            },
            &json_window[..],
        ),
        (data(csv_window), &csv_window[..]),
    ] {
        let fake = Fake::start(vec![reply]);
        let home = TempDir::new().unwrap();
        let dir = TempDir::new().unwrap();
        let file = dir.path().join("w.out");
        fs::write(&file, b"previous window\n").unwrap();
        let out = run(
            &fake,
            &home,
            &[],
            &[
                "stream",
                "download",
                "--app",
                APP,
                "--type",
                "event",
                "--window",
                "1",
                "-o",
                file.to_str().unwrap(),
            ],
        );
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(fs::read(&file).unwrap(), body);
    }
}

#[test]
fn stream_download_page_never_reaches_stdout() {
    let tmp = TempDir::new().unwrap();
    let page = format!("<html><body>{TOKEN}</body></html>");
    let fake = Fake::start(vec![
        Reply::text(200, &page),
        data(b"event_name\nVideo_Load\n"),
    ]);
    let home = TempDir::new().unwrap();
    let args = [
        "stream", "download", "--app", APP, "--type", "event", "--window", "1", "-o", "-",
    ];
    let env = [
        ("TMPDIR", tmp.path().to_str().unwrap()),
        ("TMP", tmp.path().to_str().unwrap()),
        ("TEMP", tmp.path().to_str().unwrap()),
    ];
    let out = run(&fake, &home, &env, &args);
    assert_eq!(out.status.code(), Some(7), "{}", text(&out.stderr));
    assert!(out.stdout.is_empty());
    let out = run(&fake, &home, &env, &args);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(out.stdout, b"event_name\nVideo_Load\n");
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
}

#[test]
fn stream_download_rejects_bad_type_and_output_before_request() {
    let fake = Fake::start(vec![]);
    let home = TempDir::new().unwrap();
    let out = run(
        &fake,
        &home,
        &[],
        &[
            "stream", "download", "--app", APP, "--type", "events", "--window", "1", "-o", "x",
        ],
    );
    assert_eq!(out.status.code(), Some(2));
    let out = run(
        &fake,
        &home,
        &[],
        &[
            "stream",
            "download",
            "--app",
            APP,
            "--type",
            "event",
            "--window",
            "1",
            "-o",
            "/nonexistent-dir-1234567/x.csv",
        ],
    );
    assert_eq!(out.status.code(), Some(2), "{}", text(&out.stderr));
    assert!(fake.requests().is_empty());
}

#[test]
fn no_data_404_hint() {
    let fake = Fake::start(vec![Reply::json(404, &json!({"message":"not found"}))]);
    let home = TempDir::new().unwrap();
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("w.csv");
    let out = run(
        &fake,
        &home,
        &[],
        &[
            "stream",
            "download",
            "--app",
            APP,
            "--type",
            "crash",
            "--window",
            "1767225600",
            "-o",
            file.to_str().unwrap(),
        ],
    );
    assert_eq!(out.status.code(), Some(4));
    let stderr = text(&out.stderr);
    assert!(
        stderr.contains("no data for window 1767225600 (crash)"),
        "{stderr}"
    );
    assert!(
        stderr.contains("hint: pick a window from: appmetrica-cli-rs stream status --app 1234567")
    );
    assert!(!file.exists());
    assert!(names(&dir).is_empty(), "{:?}", names(&dir));
}

#[test]
fn no_rights_403_hint() {
    // Data Stream answers 403 with an HTML page: the page is never echoed.
    for args in [
        &["stream", "status", "--app", APP][..],
        &["stream", "settings", "--app", APP][..],
        &[
            "stream", "download", "--app", APP, "--type", "event", "--window", "1", "-o", "-",
        ][..],
    ] {
        let fake = Fake::start(vec![html_403()]);
        let home = TempDir::new().unwrap();
        let out = run(&fake, &home, &[], args);
        assert_eq!(out.status.code(), Some(3), "{args:?}");
        let stderr = text(&out.stderr);
        assert!(stderr.contains("HTTP 403 (no JSON body)"), "{stderr}");
        assert!(
            !stderr.contains("<html") && !stderr.contains("ERROR 403"),
            "{stderr}"
        );
        assert!(stderr.contains("organization settings → Data Stream"));
        assert!(out.stdout.is_empty());
    }
    let fake = Fake::start(vec![Reply::json(
        403,
        &json!({"errors":[{"error_type":"forbidden","message":"Access denied"}],"code":403}),
    )]);
    let home = TempDir::new().unwrap();
    let out = run(
        &fake,
        &home,
        &[("APPMETRICA_PUSH_HOST", &fake.url())],
        &["push", "groups", "--app", APP],
    );
    assert_eq!(out.status.code(), Some(3));
    let stderr = text(&out.stderr);
    assert!(stderr.contains("HTTP 403: Access denied"), "{stderr}");
    assert!(stderr.contains("no Push API rights"));
    assert!(!stderr.contains(TOKEN));
}

#[test]
fn push_host_override() {
    let api = Fake::start(vec![]);
    let push = Fake::start(vec![
        Reply::json(
            200,
            &json!({"groups":[{"id":7,"app_id":1234567,"name":"Promo_","send_rate":5000}]}),
        ),
        Reply::json(
            200,
            &json!({"transfer":{"id":42,"group_id":7,"status":"failed","errors":["bad id","bad os"],"tag":"t","creation_date":"2026-12-01T10:00:00+03:00"}}),
        ),
    ]);
    let home = TempDir::new().unwrap();
    let env = [("APPMETRICA_PUSH_HOST", push.url())];
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let out = run(&api, &home, &env, &["push", "groups", "--app", APP]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(text(&out.stdout).contains("7\t1234567\tPromo_\t5000"));
    let out = run(&api, &home, &env, &["push", "status", "42"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    assert!(stdout.contains("status\tfailed\n"));
    assert!(stdout.contains("errors\tbad id; bad os\n"));

    let reqs = push.requests();
    assert_eq!(reqs[0].path, "/push/v1/management/groups");
    assert_eq!(pairs(&reqs[0].query), [("app_id", "1234567")]);
    assert_eq!(reqs[1].path, "/push/v1/status/42");
    assert!(reqs[1].query.is_empty());
    assert_eq!(
        reqs[0].header("authorization"),
        Some(format!("OAuth {TOKEN}").as_str())
    );
    assert!(
        api.requests().is_empty(),
        "push must not use APPMETRICA_HOST"
    );
}

#[test]
fn push_status_404_hint() {
    let push = Fake::start(vec![Reply::json(404, &json!({"message":"Not found"}))]);
    let home = TempDir::new().unwrap();
    let out = run(
        &push,
        &home,
        &[("APPMETRICA_PUSH_HOST", &push.url())],
        &["push", "status", "9"],
    );
    assert_eq!(out.status.code(), Some(4));
    assert!(text(&out.stderr).contains("hint: no dispatch with this transfer id"));
}

#[test]
fn push_host_rejects_plain_http_non_loopback() {
    let fake = Fake::start(vec![]);
    let home = TempDir::new().unwrap();
    let out = run(
        &fake,
        &home,
        &[("APPMETRICA_PUSH_HOST", "http://push.example.com")],
        &["push", "groups", "--app", APP],
    );
    assert_eq!(out.status.code(), Some(2));
    let stderr = text(&out.stderr);
    assert!(stderr.contains("plain http"), "{stderr}");
    assert!(stderr.contains("APPMETRICA_PUSH_HOST"));
    assert!(fake.requests().is_empty());
}

#[test]
fn no_stream_404_hint() {
    for (cmd, page) in [("status", false), ("settings", true)] {
        let reply = if page {
            Reply {
                headers: vec![("Content-Type".into(), "text/html".into())],
                ..Reply::text(404, "<html><body>HTTP ERROR 404</body></html>")
            }
        } else {
            Reply::json(404, &json!({"message":"Not found"}))
        };
        let fake = Fake::start(vec![reply]);
        let home = TempDir::new().unwrap();
        let out = run(&fake, &home, &[], &["stream", cmd, "--app", APP]);
        assert_eq!(out.status.code(), Some(4), "{cmd}");
        let stderr = text(&out.stderr);
        assert!(stderr.contains("hint: Data Stream must be on"), "{stderr}");
        assert!(stderr.contains("organization settings → Data Stream"));
        assert!(!stderr.contains("<html"), "{stderr}");
    }
}
