#![allow(dead_code)]

pub mod fake;
pub mod r#gen;

use assert_cmd::Command;
use tempfile::TempDir;

pub use fake::{Fake, Reply};

pub const TOKEN: &str = "test-token-value";

const PROXY_VARS: [&str; 8] = [
    "ALL_PROXY",
    "all_proxy",
    "HTTPS_PROXY",
    "https_proxy",
    "HTTP_PROXY",
    "http_proxy",
    "NO_PROXY",
    "no_proxy",
];

/// The binary with a clean environment: config dirs in `home`, host `host`, the test token,
/// no proxy and no inherited `APPMETRICA_*` settings (tests that need one set it themselves).
pub fn cli(host: &str, home: &TempDir) -> Command {
    Command::from_std(std_cli(host, home))
}

/// `cli` as a plain `std::process::Command`, for tests that manage the child process.
pub fn std_cli(host: &str, home: &TempDir) -> std::process::Command {
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_appmetrica-cli-rs"));
    for var in PROXY_VARS {
        cmd.env_remove(var);
    }
    for var in [
        "APPMETRICA_APP",
        "APPMETRICA_NO_PROXY",
        "APPMETRICA_PUSH_HOST",
        "APPMETRICA_TEST_FAST_POLL",
        "APPMETRICA_TEST_NOW",
    ] {
        cmd.env_remove(var);
    }
    cmd.env("XDG_CONFIG_HOME", home.path())
        .env("APPDATA", home.path())
        .env("HOME", home.path())
        .env("APPMETRICA_HOST", host)
        .env("APPMETRICA_TOKEN", TOKEN);
    cmd
}

/// Path of the config directory the binary uses under `home`.
pub fn config_dir(home: &TempDir) -> std::path::PathBuf {
    home.path().join("appmetrica-cli-rs")
}

pub fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}
