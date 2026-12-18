//! The documented filter quoting (`-f "ym:ce:eventLabel=@'Video_'"`) reaches the API unchanged
//! when a user types the line into a shell.

mod support;

use std::process::Command;

use support::r#gen;
use support::{Fake, Reply, std_cli, text};
use tempfile::TempDir;

const FILTER: &str = "ym:ce:eventLabel=@'Video_'";
const ARGS: &str = "report --app 1234567 -m ym:ce:allEvents -f \"ym:ce:eventLabel=@'Video_'\"";

/// `shell` with the test environment of `support::std_cli`.
fn shell(program: &str, fake: &Fake, home: &TempDir) -> Command {
    let env = std_cli(&fake.url(), home);
    let mut cmd = Command::new(program);
    for (key, value) in env.get_envs() {
        match value {
            Some(value) => cmd.env(key, value),
            None => cmd.env_remove(key),
        };
    }
    cmd
}

fn assert_filter_received(fake: &Fake, output: &std::process::Output) {
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout: {}\nstderr: {}",
        text(&output.stdout),
        text(&output.stderr)
    );
    let reqs = fake.requests();
    assert_eq!(reqs.len(), 1, "{reqs:?}");
    let filters: Vec<&str> = reqs[0]
        .query
        .iter()
        .filter(|(k, _)| k == "filters")
        .map(|(_, v)| v.as_str())
        .collect();
    assert_eq!(filters, [FILTER]);
}

fn body() -> serde_json::Value {
    r#gen::report(1, &[], &["ym:ce:allEvents"], 1, false)
}

#[cfg(unix)]
#[test]
fn sh_quoted_filter_roundtrip() {
    let home = TempDir::new().unwrap();
    // The binary path comes in as `$1`, so no path can change the line being tested: also
    // through a path with a quote and spaces.
    let odd_dir = home.path().join("it's a dir");
    std::fs::create_dir(&odd_dir).unwrap();
    let odd = odd_dir.join("appmetrica-cli-rs");
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_appmetrica-cli-rs"), &odd).unwrap();
    let line = format!("\"$1\" {ARGS}");
    for bin in [
        std::path::Path::new(env!("CARGO_BIN_EXE_appmetrica-cli-rs")),
        &odd,
    ] {
        let fake = Fake::start(vec![Reply::json(200, &body())]);
        let output = shell("sh", &fake, &home)
            .args(["-c", &line, "sh"])
            .arg(bin)
            .output()
            .unwrap();
        assert_filter_received(&fake, &output);
    }
}

#[cfg(windows)]
#[test]
fn powershell_quoted_filter_roundtrip() {
    let home = TempDir::new().unwrap();
    let script = home.path().join("roundtrip.ps1");
    // ASCII only (no BOM needed); the binary path is a script parameter, called with `&`.
    let text = format!("param([string]$Bin)\r\n& $Bin {ARGS}\r\nexit $LASTEXITCODE\r\n");
    assert!(text.is_ascii());
    std::fs::write(&script, text).unwrap();
    let pwsh_present = Command::new("pwsh")
        .args(["-NoProfile", "-Command", "exit 0"])
        .output()
        .is_ok_and(|o| o.status.success());
    let shells: &[&str] = if pwsh_present {
        &["powershell", "pwsh"]
    } else {
        &["powershell"]
    };
    for program in shells {
        let fake = Fake::start(vec![Reply::json(200, &body())]);
        let output = shell(program, &fake, &home)
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&script)
            .arg(env!("CARGO_BIN_EXE_appmetrica-cli-rs"))
            .output()
            .unwrap();
        assert_filter_received(&fake, &output);
    }
}
