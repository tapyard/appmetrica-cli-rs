mod support;

use std::process::{Output, Stdio};

use support::{Fake, Reply, r#gen, std_cli};
use tempfile::TempDir;

/// Runs `cmd` with stderr on a pipe whose reader is already gone (`2>&1 | head` after `head` exits).
fn with_closed_stderr(mut cmd: std::process::Command) -> Output {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    cmd.stdout(Stdio::piped())
        .stderr(Stdio::from(writer))
        .output()
        .unwrap()
}

#[test]
fn logs_progress_and_summary_on_closed_stderr() {
    let (home, dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let data = r#gen::logs_csv(
        3,
        "events",
        &["event_name", "event_datetime", "no_such_field"],
        3,
    );
    let fake = Fake::start(vec![
        Reply::text(202, "Wait for result"),
        Reply::text(200, std::str::from_utf8(&data).unwrap()),
    ]);
    let target = dir.path().join("events.csv");
    let mut cmd = std_cli(&fake.url(), &home);
    cmd.env("APPMETRICA_TEST_FAST_POLL", "1").args([
        "logs",
        "--app",
        "1234567",
        "events",
        "--from",
        "2026-12-01",
        "--to",
        "2026-12-01",
        "--fields",
        "event_name,event_datetime,no_such_field",
        "-o",
        target.to_str().unwrap(),
    ]);
    let out = with_closed_stderr(cmd);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(std::fs::read(&target).unwrap(), data);
}

#[test]
fn error_keeps_its_exit_code_on_closed_stderr() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![]);
    let mut cmd = std_cli(&fake.url(), &home);
    cmd.env_remove("APPMETRICA_TOKEN")
        .args(["get", "/management/v1/applications"]);
    let out = with_closed_stderr(cmd);
    assert_eq!(out.status.code(), Some(3), "{out:?}");
}
