//! Output-device failures. `/dev/full` exists only on Linux.

#[cfg(target_os = "linux")]
mod support;

#[cfg(target_os = "linux")]
#[test]
fn write_error_on_stdout_is_exit_2() {
    use serde_json::json;
    use support::{Fake, Reply, text};

    let home = tempfile::TempDir::new().unwrap();
    let fake = Fake::start(vec![Reply::json(200, &json!({"id": 1}))]);
    let full = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .unwrap();
    let output = support::std_cli(&fake.url(), &home)
        .args(["get", "/management/v1/applications"])
        .stdout(full)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
    assert!(
        text(&output.stderr).contains("error: usage: cannot write output"),
        "{}",
        text(&output.stderr)
    );
    let reqs = fake.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].method, "GET");
}
