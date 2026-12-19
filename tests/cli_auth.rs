mod support;

use serde_json::json;
use support::{Fake, Reply, TOKEN, cli, config_dir, text};
use tempfile::TempDir;

const FILE_TOKEN: &str = "file-token-value";

fn write_token_file(home: &TempDir, json: &serde_json::Value) -> std::path::PathBuf {
    let dir = config_dir(home);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("token.json");
    std::fs::write(&path, json.to_string()).unwrap();
    path
}

fn ok_apps() -> Reply {
    Reply::json(200, &json!({"applications": []}))
}

fn assert_access_check(fake: &Fake, token: &str) {
    let reqs = fake.requests();
    assert_eq!(reqs.len(), 1, "{reqs:?}");
    assert_eq!(reqs[0].method, "GET");
    assert_eq!(reqs[0].path, "/management/v1/applications");
    assert!(reqs[0].query.is_empty());
    assert_eq!(
        reqs[0].header("authorization"),
        Some(format!("OAuth {token}").as_str())
    );
}

#[test]
fn env_wins_over_file() {
    let home = TempDir::new().unwrap();
    write_token_file(&home, &json!({"access_token": FILE_TOKEN}));
    let fake = Fake::start(vec![ok_apps()]);
    let out = cli(&fake.url(), &home)
        .args(["auth", "status"])
        .assert()
        .success();
    let stdout = text(&out.get_output().stdout);
    assert!(stdout.contains("source: env\n"), "{stdout}");
    assert!(stdout.contains("access: ok\n"), "{stdout}");
    assert_access_check(&fake, TOKEN);
}

#[test]
fn file_used_when_env_absent() {
    let home = TempDir::new().unwrap();
    let path = write_token_file(
        &home,
        &json!({"access_token": FILE_TOKEN, "scope": "appmetrica:read", "expires_at": 4_102_444_800i64}),
    );
    let fake = Fake::start(vec![ok_apps()]);
    let out = cli(&fake.url(), &home)
        .env_remove("APPMETRICA_TOKEN")
        .args(["auth", "status"])
        .assert()
        .success();
    let stdout = text(&out.get_output().stdout);
    assert_eq!(
        stdout,
        format!(
            "source: file {}\nscope: appmetrica:read\nexpires: 2100-01-01\naccess: ok\n",
            path.display()
        )
    );
    assert_access_check(&fake, FILE_TOKEN);
}

#[test]
fn no_token_is_exit_3_with_hint() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![]);
    let out = cli(&fake.url(), &home)
        .env_remove("APPMETRICA_TOKEN")
        .args(["get", "/management/v1/applications"])
        .assert()
        .code(3);
    assert_eq!(
        text(&out.get_output().stderr),
        "error: token: no token\nhint: set APPMETRICA_TOKEN or run: appmetrica-cli-rs auth set\n"
    );
    assert!(fake.requests().is_empty());
}

#[test]
fn invalid_token_file_is_exit_2_naming_path() {
    let home = TempDir::new().unwrap();
    let dir = config_dir(&home);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("token.json"), format!("{{{FILE_TOKEN}")).unwrap();
    let fake = Fake::start(vec![]);
    let out = cli(&fake.url(), &home)
        .env_remove("APPMETRICA_TOKEN")
        .args(["auth", "status"])
        .assert()
        .code(2);
    let stderr = text(&out.get_output().stderr);
    assert!(stderr.contains("token.json"), "{stderr}");
    assert!(!stderr.contains(FILE_TOKEN), "{stderr}");
    assert!(fake.requests().is_empty());
}

#[test]
fn auth_set_writes_0600_and_never_echoes() {
    let home = TempDir::new().unwrap();
    let path = config_dir(&home).join("token.json");
    for _ in 0..2 {
        let out = cli("http://127.0.0.1:1", &home)
            .env_remove("APPMETRICA_TOKEN")
            .args(["auth", "set"])
            .write_stdin(format!("  {FILE_TOKEN} \r\nsecond line\n"))
            .assert()
            .success();
        let stdout = text(&out.get_output().stdout);
        let stderr = text(&out.get_output().stderr);
        assert_eq!(stdout, format!("token saved to {}\n", path.display()));
        assert!(!stdout.contains(FILE_TOKEN) && !stderr.contains(FILE_TOKEN));
        let stored: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(stored["access_token"], FILE_TOKEN);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode();
            assert_eq!(mode(&path) & 0o777, 0o600);
            assert_eq!(mode(path.parent().unwrap()) & 0o777, 0o700);
            // The second round proves an existing, looser file is tightened.
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
    }
}

#[test]
fn auth_set_empty_stdin_is_exit_2() {
    let home = TempDir::new().unwrap();
    cli("http://127.0.0.1:1", &home)
        .args(["auth", "set"])
        .write_stdin(" \r\n")
        .assert()
        .code(2)
        .stderr(predicates::str::contains("error: usage: no token on stdin"));
    assert!(!config_dir(&home).join("token.json").exists());
}

/// A 200 that is not the app list (a gateway's JSON) is not proof of access.
#[test]
fn auth_status_checks_the_applications_array() {
    let home = TempDir::new().unwrap();
    for body in [
        json!({"error": "denied"}),
        json!({"applications": "none"}),
        json!({"applications": [1]}),
        json!([]),
    ] {
        let fake = Fake::start(vec![Reply::json(200, &body)]);
        let out = cli(&fake.url(), &home)
            .args(["auth", "status"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(7), "{body}");
        assert!(!text(&out.stdout).contains("access: ok"), "{body}");
        assert!(
            text(&out.stderr).starts_with("error: network: unexpected response"),
            "{body}: {}",
            text(&out.stderr)
        );
    }
    // No apps yet is still a valid answer.
    let fake = Fake::start(vec![ok_apps()]);
    cli(&fake.url(), &home)
        .args(["auth", "status"])
        .assert()
        .success()
        .stdout(predicates::str::contains("access: ok\n"));
}

#[test]
fn auth_status_never_prints_token() {
    let home = TempDir::new().unwrap();
    let soon = chrono::Utc::now().timestamp() + 10 * 86_400 + 3600;
    write_token_file(
        &home,
        &json!({"access_token": FILE_TOKEN, "expires_at": soon}),
    );
    // The API echoes the token back; it must still not reach the terminal.
    let fake = Fake::start(vec![Reply::json(
        200,
        &json!({"applications": [], "note": format!("OAuth {FILE_TOKEN}")}),
    )]);
    let out = cli(&fake.url(), &home)
        .env_remove("APPMETRICA_TOKEN")
        .args(["auth", "status"])
        .assert()
        .success();
    let stdout = text(&out.get_output().stdout);
    let stderr = text(&out.get_output().stderr);
    assert!(!stdout.contains(FILE_TOKEN) && !stderr.contains(FILE_TOKEN));
    assert!(stdout.contains("scope: unknown\n"), "{stdout}");
    assert_eq!(stderr, "warning: token expires in 10 days\n");
    assert_access_check(&fake, FILE_TOKEN);

    // `-q` silences the warning.
    let fake = Fake::start(vec![ok_apps()]);
    cli(&fake.url(), &home)
        .env_remove("APPMETRICA_TOKEN")
        .args(["auth", "status", "-q"])
        .assert()
        .success()
        .stderr("");
}

#[test]
fn auth_status_401_is_exit_3() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![Reply::json(
        401,
        &json!({"message": "Invalid oauth_token"}),
    )]);
    let out = cli(&fake.url(), &home)
        .args(["auth", "status"])
        .assert()
        .code(3);
    assert_eq!(
        text(&out.get_output().stdout),
        "source: env\nscope: unknown\nexpires: unknown\n"
    );
    let stderr = text(&out.get_output().stderr);
    assert!(
        stderr.contains("error: token: HTTP 401: Invalid oauth_token"),
        "{stderr}"
    );
    assert!(
        stderr.contains("hint: appmetrica-cli-rs auth status"),
        "{stderr}"
    );
    assert_access_check(&fake, TOKEN);
}

#[test]
fn auth_logout_removes_file_and_tolerates_absence() {
    let home = TempDir::new().unwrap();
    let path = write_token_file(&home, &json!({"access_token": FILE_TOKEN}));
    cli("http://127.0.0.1:1", &home)
        .args(["auth", "logout"])
        .assert()
        .success()
        .stdout(format!("token removed from {}\n", path.display()));
    assert!(!path.exists());
    cli("http://127.0.0.1:1", &home)
        .args(["auth", "logout"])
        .assert()
        .success()
        .stdout(format!("no token file at {}\n", path.display()));
}

#[test]
fn auth_login_prints_manual_steps() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![]);
    let out = cli(&fake.url(), &home)
        .args(["auth", "login"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(text(&out.stderr), "");
    let stdout = text(&out.stdout);
    for part in [
        "https://oauth.yandex.ru/client/new",
        "appmetrica:read",
        "https://oauth.yandex.ru/verification_code",
        "https://oauth.yandex.ru/authorize?response_type=token&client_id=<your client id>",
        "appmetrica-cli-rs auth set",
        "the input is visible",
        "appmetrica-cli-rs auth set < token.txt",
        "APPMETRICA_TOKEN",
        "Never put the token on a command line.",
    ] {
        assert!(stdout.contains(part), "{part}\n{stdout}");
    }
    assert!(!stdout.contains(TOKEN));
    // Offline: the steps are printed without any request.
    assert!(fake.requests().is_empty());
}

#[cfg(unix)]
#[test]
fn auth_set_replaces_symlink_and_tightens_dir() {
    use std::os::unix::fs::PermissionsExt;
    let home = TempDir::new().unwrap();
    let dir = config_dir(&home);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let elsewhere = home.path().join("elsewhere.txt");
    std::fs::write(&elsewhere, "original").unwrap();
    let path = dir.join("token.json");
    std::os::unix::fs::symlink(&elsewhere, &path).unwrap();
    cli("http://127.0.0.1:1", &home)
        .args(["auth", "set"])
        .write_stdin(format!("{FILE_TOKEN}\n"))
        .assert()
        .success();
    assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), "original");
    let meta = std::fs::symlink_metadata(&path).unwrap();
    assert!(meta.file_type().is_file());
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    assert_eq!(
        std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert!(std::fs::read_to_string(&path).unwrap().contains(FILE_TOKEN));
    assert!(!dir.join("token.json.tmp").exists());
}

/// A token is 8 or more of `A-Z a-z 0-9 . _ ~ -` and not a number. Anything else is rejected
/// from every source (environment, file, `auth set`), and its value is never printed.
#[test]
fn token_of_another_shape_is_rejected() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![]);
    for bad in [
        "tok en-secret",
        "tok\u{1}en-secret",
        "dummy\"en-secret",
        "dummy\\en-secret",
        "tok,en-secret",
        "tok:en-secret",
        // Reserved in URLs: they would be percent-encoded there.
        "tok+en-secret",
        "tok/en-secret",
        "tok=en-secret",
        "tok%2Ben-secret",
        "sh0rt-x",
        // JSON numbers, and pieces of one.
        "12345678",
        "1234.5678",
        "1e100000",
        "-1.5e+300",
        "01234567",
        "1234567e",
        "null",
    ] {
        let out = cli(&fake.url(), &home)
            .env("APPMETRICA_TOKEN", bad)
            .args(["get", "/management/v1/applications"])
            .assert()
            .code(3);
        let stderr = text(&out.get_output().stderr);
        assert!(
            stderr.starts_with("error: token: APPMETRICA_TOKEN is not a valid token\nhint: "),
            "{stderr}"
        );
        assert!(
            !stderr.contains("en-secret") && !stderr.contains(bad),
            "{stderr}"
        );
        assert!(out.get_output().stdout.is_empty());

        let out = cli(&fake.url(), &home)
            .env_remove("APPMETRICA_TOKEN")
            .args(["auth", "set"])
            .write_stdin(format!("{bad}\n"))
            .assert()
            .code(2);
        let stderr = text(&out.get_output().stderr);
        assert!(
            stderr.starts_with("error: usage: this is not a valid token\nhint: "),
            "{stderr}"
        );
        assert!(
            !stderr.contains("en-secret") && !stderr.contains(bad),
            "{stderr}"
        );
        assert!(!config_dir(&home).join("token.json").exists());

        // The same value in the token file.
        let path = write_token_file(&home, &json!({ "access_token": bad }));
        let out = cli(&fake.url(), &home)
            .env_remove("APPMETRICA_TOKEN")
            .args(["get", "/management/v1/applications"])
            .assert()
            .code(3);
        let stderr = text(&out.get_output().stderr);
        assert!(
            stderr.starts_with("error: token: the token in ")
                && stderr.contains("token.json is not a valid token\nhint: ")
                && stderr.ends_with("; run: appmetrica-cli-rs auth set\n"),
            "{stderr}"
        );
        assert!(
            !stderr.contains("en-secret") && !stderr.contains(bad),
            "{stderr}"
        );
        std::fs::remove_file(path).unwrap();
    }
    assert!(fake.requests().is_empty());

    // Every character of the accepted set at the shortest length; number characters that
    // make neither a number nor a piece of one.
    for good in [
        "Az09._~-",
        "ci-dummy-token",
        "e1234567",
        "1e2e3456",
        "1.2.3.4.5",
    ] {
        cli(&fake.url(), &home)
            .env_remove("APPMETRICA_TOKEN")
            .args(["auth", "set"])
            .write_stdin(format!("{good}\n"))
            .assert()
            .success();
        let fake = Fake::start(vec![ok_apps(), ok_apps()]);
        for from_env in [false, true] {
            let mut cmd = cli(&fake.url(), &home);
            if from_env {
                cmd.env("APPMETRICA_TOKEN", good);
            } else {
                cmd.env_remove("APPMETRICA_TOKEN");
            }
            cmd.args(["apps"]).assert().success();
        }
        assert_eq!(
            fake.requests()[0].header("authorization"),
            Some(format!("OAuth {good}").as_str())
        );
    }
}

#[test]
fn no_config_dir_is_exit_2_never_cwd() {
    let home = TempDir::new().unwrap();
    let cwd = TempDir::new().unwrap();
    let out = cli("http://127.0.0.1:1", &home)
        .env_remove("APPMETRICA_TOKEN")
        .env_remove("HOME")
        .env_remove("APPDATA")
        .env("XDG_CONFIG_HOME", "relative")
        .current_dir(cwd.path())
        .args(["auth", "set"])
        .write_stdin(format!("{FILE_TOKEN}\n"))
        .assert()
        .code(2);
    assert!(
        text(&out.get_output().stderr)
            .contains("hint: set HOME (APPDATA on Windows) or XDG_CONFIG_HOME")
    );
    assert_eq!(std::fs::read_dir(cwd.path()).unwrap().count(), 0);
}
