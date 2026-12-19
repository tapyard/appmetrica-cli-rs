mod support;

use serde_json::json;
use support::{Fake, Reply, cli, text};
use tempfile::TempDir;

/// A config base with a space (`C:\Users\John Smith\AppData\Roaming` on Windows):
/// `auth set` stores the token there and `auth status` reads it back from there.
#[test]
fn token_file_under_a_spaced_config_dir() {
    let home = TempDir::new().unwrap();
    let base = home.path().join("app data");
    std::fs::create_dir_all(&base).unwrap();
    let var = if cfg!(windows) {
        "APPDATA"
    } else {
        "XDG_CONFIG_HOME"
    };
    let path = base.join("appmetrica-cli-rs").join("token.json");

    let out = cli("http://127.0.0.1:1", &home)
        .env(var, &base)
        .env_remove("APPMETRICA_TOKEN")
        .args(["auth", "set"])
        .write_stdin("spaced-dir-token\n")
        .assert()
        .success();
    assert_eq!(
        text(&out.get_output().stdout),
        format!("token saved to {}\n", path.display())
    );
    assert!(path.is_file(), "{}", path.display());

    let fake = Fake::start(vec![Reply::json(200, &json!({"applications": []}))]);
    let out = cli(&fake.url(), &home)
        .env(var, &base)
        .env_remove("APPMETRICA_TOKEN")
        .args(["auth", "status"])
        .assert()
        .success();
    let stdout = text(&out.get_output().stdout);
    assert!(
        stdout.starts_with(&format!("source: file {}\n", path.display())),
        "{stdout}"
    );
    let reqs = fake.requests();
    assert_eq!(reqs.len(), 1, "{reqs:?}");
    assert_eq!(
        reqs[0].header("authorization"),
        Some("OAuth spaced-dir-token")
    );
}
