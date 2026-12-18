mod support;

use serde_json::{Value, json};
use support::r#gen;
use support::{Fake, Reply, TOKEN, cli, config_dir, text};
use tempfile::TempDir;

fn stdout_json(output: &std::process::Output) -> Value {
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn get_filters_secrets() {
    let home = TempDir::new().unwrap();
    let apps = r#gen::apps(1, 3);
    let fake = Fake::start(vec![Reply::json(200, &apps)]);
    let output = cli(&fake.url(), &home)
        .args([
            "get",
            "/management/v1/applications",
            "--param",
            "lang=en",
            "--param",
            "f=a b&c=d",
        ])
        .output()
        .unwrap();
    let body = stdout_json(&output);
    let list = body["applications"].as_array().unwrap();
    assert_eq!(list.len(), 3);
    for (got, sent) in list.iter().zip(apps["applications"].as_array().unwrap()) {
        for key in ["api_key128", "import_token", "post_api_key"] {
            assert_eq!(got[key], "<redacted>", "{key}");
            assert!(!text(&output.stdout).contains(sent[key].as_str().unwrap()));
        }
        assert_eq!(got["id"], sent["id"]);
        assert_eq!(got["team_id"], sent["team_id"]);
    }
    let reqs = fake.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].method, "GET");
    assert_eq!(reqs[0].path, "/management/v1/applications");
    assert_eq!(
        reqs[0].query,
        [
            ("lang".to_string(), "en".to_string()),
            ("f".to_string(), "a b&c=d".to_string())
        ]
    );
}

#[test]
fn get_single_app_shape_filtered() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![Reply::json(200, &r#gen::app(2))]);
    let output = cli(&fake.url(), &home)
        .args(["get", "/management/v1/application/1234567"])
        .output()
        .unwrap();
    let body = stdout_json(&output);
    assert_eq!(body["application"]["api_key128"], "<redacted>");
    assert_eq!(body["application"]["id"], 1234567);
    let reqs = fake.requests();
    assert_eq!(
        (
            reqs[0].method.as_str(),
            reqs[0].path.as_str(),
            reqs[0].query.len()
        ),
        ("GET", "/management/v1/application/1234567", 0)
    );
}

#[test]
fn token_echoed_in_200_body_never_on_stdout() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![
        Reply::json(200, &json!({"detail": format!("OAuth {TOKEN}")})),
        Reply::json(200, &json!({"detail": format!("OAuth {TOKEN}")})),
    ]);
    for extra in [None, Some("--raw")] {
        let output = cli(&fake.url(), &home)
            .args(["get", "/management/v1/applications"])
            .args(extra)
            .output()
            .unwrap();
        let body = stdout_json(&output);
        assert_eq!(body, json!({"detail": "OAuth <redacted>"}));
        assert!(!text(&output.stdout).contains(TOKEN));
    }
    let reqs = fake.requests();
    assert_eq!(reqs.len(), 2);
    assert!(
        reqs.iter()
            .all(|r| r.method == "GET" && r.path == "/management/v1/applications")
    );
}

#[test]
fn get_param_without_equals_is_exit_2() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![]);
    cli(&fake.url(), &home)
        .args(["get", "/management/v1/applications", "--param", "lang"])
        .assert()
        .code(2)
        .stderr(predicates::str::contains("expected KEY=VALUE"));
    assert!(fake.requests().is_empty());
}

#[test]
fn get_path_without_slash_is_exit_2() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![]);
    // Without the leading slash this would read as `host@evil.example/...` (userinfo + other host).
    cli(&fake.url(), &home)
        .args(["get", "@evil.example/x"])
        .assert()
        .code(2)
        .stderr(predicates::str::contains("path must start with `/`"));
    assert!(fake.requests().is_empty());
}

#[test]
fn host_precedence_flag_env_config() {
    let home = TempDir::new().unwrap();
    let ok = || Reply::json(200, &json!({}));
    let (flag, env, config) = (
        Fake::start(vec![ok()]),
        Fake::start(vec![ok()]),
        Fake::start(vec![ok(), ok()]),
    );
    std::fs::create_dir_all(config_dir(&home)).unwrap();
    std::fs::write(
        config_dir(&home).join("config.toml"),
        format!("host = \"{}/\"\ndefault_app = 1234567\n", config.url()),
    )
    .unwrap();
    let get = |host_env: Option<&str>, args: &[&str]| {
        let mut cmd = cli("unused", &home);
        match host_env {
            Some(h) => cmd.env("APPMETRICA_HOST", h),
            None => cmd.env_remove("APPMETRICA_HOST"),
        };
        cmd.args(["get", "/x"]).args(args).assert().success();
    };
    get(Some(&env.url()), &["--host", &flag.url()]);
    get(Some(&env.url()), &[]);
    get(Some(""), &[]);
    get(None, &[]);
    let counts: Vec<usize> = [&flag, &env, &config]
        .iter()
        .map(|f| f.requests().len())
        .collect();
    assert_eq!(counts, [1, 1, 2]);
    for fake in [&flag, &env, &config] {
        assert!(
            fake.requests()
                .iter()
                .all(|r| r.method == "GET" && r.path == "/x" && r.query.is_empty())
        );
    }
}

#[test]
fn every_help_has_examples() {
    let home = TempDir::new().unwrap();
    for args in [
        vec!["--help"],
        vec!["get", "--help"],
        vec!["auth", "--help"],
        vec!["auth", "set", "--help"],
        vec!["auth", "status", "--help"],
        vec!["auth", "logout", "--help"],
        vec!["auth", "login", "--help"],
    ] {
        cli("unused", &home)
            .args(&args)
            .assert()
            .success()
            .stdout(predicates::str::contains("Examples:\n  appmetrica-cli-rs "));
    }
}

#[test]
fn broken_pipe_on_stdout_exits_0_silently() {
    let home = TempDir::new().unwrap();
    // About 300 KB of output: far more than a pipe buffer holds.
    let fake = Fake::start(vec![Reply::json(200, &r#gen::apps(3, 500))]);
    let mut child = support::std_cli(&fake.url(), &home)
        .args(["get", "/management/v1/applications"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // Close the reading end before the body is written.
    drop(child.stdout.take());
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert!(output.stderr.is_empty(), "{}", text(&output.stderr));
    assert_eq!(fake.requests().len(), 1);
}

#[test]
fn plain_http_host_is_refused_unless_loopback() {
    let home = TempDir::new().unwrap();
    for host in [
        "http://api.example.com",
        "http://localhost@api.example.com",
        "ftp://127.0.0.1",
        "api.example.com",
    ] {
        cli(host, &home)
            .args(["get", "/management/v1/applications"])
            .assert()
            .code(2)
            .stderr(predicates::str::contains("hint: "));
    }
    let fake = Fake::start(vec![Reply::json(200, &json!({}))]);
    let local = fake.url().replace("127.0.0.1", "localhost");
    cli(&local, &home).args(["get", "/x"]).assert().success();
    let reqs = fake.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(
        (reqs[0].method.as_str(), reqs[0].path.as_str()),
        ("GET", "/x")
    );
}
