mod support;

use std::time::{Duration, Instant};

use serde_json::json;
use support::{Fake, Reply, TOKEN, cli, text};
use tempfile::TempDir;

const PATH: &str = "/management/v1/applications";

/// Runs `get PATH` against a fake with `script`; returns the fake and the command output.
fn run_get(script: Vec<Reply>) -> (Fake, std::process::Output) {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(script);
    let output = cli(&fake.url(), &home)
        .args(["get", PATH])
        .output()
        .unwrap();
    (fake, output)
}

fn assert_gets(fake: &Fake, count: usize) {
    let reqs = fake.requests();
    assert_eq!(reqs.len(), count, "{reqs:?}");
    for r in &reqs {
        assert_eq!((r.method.as_str(), r.path.as_str()), ("GET", PATH));
        assert!(r.query.is_empty(), "{:?}", r.query);
    }
}

fn assert_exit(output: &std::process::Output, code: i32, stderr_part: &str) {
    let stderr = text(&output.stderr);
    assert_eq!(output.status.code(), Some(code), "stderr: {stderr}");
    assert!(stderr.contains(stderr_part), "{stderr}");
    assert!(!stderr.contains(TOKEN), "{stderr}");
    assert!(!text(&output.stdout).contains(TOKEN));
}

#[test]
fn retries_429_then_ok() {
    let started = Instant::now();
    let (fake, output) = run_get(vec![
        Reply::json(429, &json!({"message": "Too many requests"})),
        Reply::json(200, &json!({"applications": []})),
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert!(started.elapsed() >= Duration::from_secs(1));
    assert_gets(&fake, 2);
    let first = &fake.requests()[0];
    assert_eq!(
        first.header("authorization"),
        Some("OAuth test-token-value")
    );
    assert_eq!(
        first.header("user-agent"),
        Some(concat!("appmetrica-cli-rs/", env!("CARGO_PKG_VERSION")))
    );
    assert_eq!(first.header("accept"), Some("application/json"));
    assert!(first.header("accept-encoding").unwrap().contains("gzip"));
}

#[test]
fn retries_420_until_quota_exit_5() {
    let started = Instant::now();
    let (fake, output) = run_get((0..4).map(|_| Reply::text(420, "slow down")).collect());
    assert_exit(&output, 5, "error: quota: HTTP 420 after 4 attempts");
    assert!(started.elapsed() >= Duration::from_secs(7));
    assert_gets(&fake, 4);
}

#[test]
fn retries_5xx_then_network_exit_7() {
    let started = Instant::now();
    let (fake, output) = run_get((0..4).map(|_| Reply::text(503, "unavailable")).collect());
    assert_exit(&output, 7, "error: network: HTTP 503 after 4 attempts");
    assert!(started.elapsed() >= Duration::from_secs(7));
    assert_gets(&fake, 4);
}

#[test]
fn status_401_body_echoing_token_is_redacted() {
    let (fake, output) = run_get(vec![Reply::json(
        401,
        &json!({"message": format!("bad token {TOKEN}; Authorization: OAuth {TOKEN}")}),
    )]);
    assert_exit(&output, 3, "error: token: HTTP 401: bad token <redacted>");
    assert!(text(&output.stderr).contains("hint: appmetrica-cli-rs auth status"));
    assert_gets(&fake, 1);
}

#[test]
fn status_403_is_exit_3() {
    let (fake, output) = run_get(vec![Reply::text(403, "Forbidden")]);
    assert_exit(&output, 3, "error: token: HTTP 403: Forbidden");
    assert_gets(&fake, 1);
}

#[test]
fn status_400_api_message_exit_4() {
    let (fake, output) = run_get(vec![Reply::json(
        400,
        &json!({"errors": [{"error_type": "invalid_parameter",
                "message": "Incorrectly specified metric, value: ym:ce:allEvents"}],
                "code": 400, "message": "x"}),
    )]);
    assert_exit(
        &output,
        4,
        "error: api: HTTP 400: Incorrectly specified metric, value: ym:ce:allEvents\n",
    );
    assert_gets(&fake, 1);
}

#[test]
fn token_split_by_the_excerpt_bound_is_redacted() {
    // The token straddles the 200-character display bound of a nested message.
    let message = format!("{} {TOKEN} tail", "x".repeat(192));
    let (_, output) = run_get(vec![Reply::json(
        400,
        &json!({"errors": [{"message": message}], "message": "generic"}),
    )]);
    let all = text(&output.stdout) + &text(&output.stderr);
    for i in 0..=TOKEN.len() - 6 {
        assert!(!all.contains(&TOKEN[i..i + 6]), "{all}");
    }
    assert_exit(&output, 4, " <redact");
}

#[test]
fn status_400_top_level_message_without_errors() {
    let (fake, output) = run_get(vec![Reply::json(
        400,
        &json!({"code": 400, "message": "Wrong date range"}),
    )]);
    assert_exit(&output, 4, "error: api: HTTP 400: Wrong date range\n");
    assert_gets(&fake, 1);
}

#[test]
fn status_404_without_json_shows_excerpt() {
    let (fake, output) = run_get(vec![Reply::text(404, &"Not found ".repeat(100))]);
    let stderr = text(&output.stderr);
    assert_exit(&output, 4, "error: api: HTTP 404: Not found");
    assert!(stderr.len() < 300, "{stderr}");
    assert_gets(&fake, 1);
}

const WRITE_KEY: &str = "synthetic-write-credential";

fn get_x(fake: &Fake, home: &TempDir) -> std::process::Output {
    cli(&fake.url(), home).args(["get", "/x"]).output().unwrap()
}

fn json_reply(status: u16, body: &[u8]) -> Reply {
    Reply {
        body: body.to_vec(),
        ..Reply::json(status, &json!(null))
    }
}

#[test]
fn unparseable_json_error_body_is_suppressed() {
    let home = TempDir::new().unwrap();
    let truncated = format!("{{\"post_api_key\":\"{WRITE_KEY}\",\"x\":");
    let big_number = format!("{{\"post_api_key\":\"{WRITE_KEY}\",\"n\":1e999}}");
    for body in [truncated.as_str(), big_number.as_str()] {
        for reply in [
            json_reply(400, body.as_bytes()),
            // JSON by its look, whatever the type says.
            Reply::text(400, body),
            Reply::text(
                400,
                &format!("upstream said \"import_token\" : \"{WRITE_KEY}\""),
            ),
        ] {
            let fake = Fake::start(vec![reply]);
            let out = get_x(&fake, &home);
            assert_eq!(out.status.code(), Some(4), "{}", text(&out.stderr));
            assert!(!text(&out.stderr).contains(WRITE_KEY) && out.stdout.is_empty());
            let stderr = text(&out.stderr);
            assert!(stderr.contains("unparseable error body ("), "{stderr}");
            assert!(stderr.contains(" bytes) suppressed"), "{stderr}");
        }
    }
}

#[test]
fn json_error_body_with_a_bom_is_parsed_and_filtered() {
    let home = TempDir::new().unwrap();
    let body = format!("\u{feff}{{\"import_token\":\"{WRITE_KEY}\",\"code\":7}}");
    let fake = Fake::start(vec![json_reply(400, body.as_bytes())]);
    let out = get_x(&fake, &home);
    assert_eq!(out.status.code(), Some(4), "{}", text(&out.stderr));
    assert!(!text(&out.stderr).contains(WRITE_KEY) && out.stdout.is_empty());
    let stderr = text(&out.stderr);
    assert!(
        stderr.contains("\"import_token\":\"<redacted>\""),
        "{stderr}"
    );
    assert!(stderr.contains("\"code\":7"), "{stderr}");

    // A BOM before a message: the API text is shown as usual.
    let body = "\u{feff}{\"message\":\"Wrong date range\"}";
    let fake = Fake::start(vec![json_reply(400, body.as_bytes())]);
    let out = get_x(&fake, &home);
    assert_eq!(
        text(&out.stderr),
        "error: api: HTTP 400: Wrong date range\n"
    );
}

#[test]
fn plain_text_error_excerpt_is_kept() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![Reply::text(404, "No such page: /x")]);
    let out = get_x(&fake, &home);
    assert_eq!(
        text(&out.stderr),
        "error: api: HTTP 404: No such page: /x\n"
    );
}

#[test]
fn non_json_200_is_exit_7() {
    let (fake, output) = run_get(vec![Reply::text(200, "<html>proxy login</html>")]);
    assert_exit(&output, 7, "error: network: unexpected response");
    assert!(output.stdout.is_empty());
    assert_gets(&fake, 1);
}

#[test]
fn empty_200_is_exit_7() {
    let (fake, output) = run_get(vec![Reply::text(200, "")]);
    assert_exit(&output, 7, "error: network: unexpected response");
    assert_gets(&fake, 1);
}

#[test]
fn cut_body_is_exit_7() {
    let mut reply = Reply::json(200, &support::r#gen::apps(7, 20));
    reply.cut_after = Some(100);
    let (fake, output) = run_get(vec![reply]);
    assert_exit(&output, 7, "error: network: ");
    assert!(output.stdout.is_empty());
    assert_gets(&fake, 1);
}

#[test]
fn gzip_body_decoded() {
    let mut reply = Reply::json(
        200,
        &json!({"applications": [{"id": 1234567, "name": "Demo App 1"}]}),
    );
    reply.gzip = true;
    let (fake, output) = run_get(vec![reply]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let body: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        body,
        json!({"applications": [{"id": 1234567, "name": "Demo App 1"}]})
    );
    assert_gets(&fake, 1);
}

#[test]
fn no_proxy_flag_bypasses_dead_proxy() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![Reply::json(200, &json!({"applications": []}))]);
    let dead = "http://127.0.0.1:1";
    let output = cli(&fake.url(), &home)
        .env("HTTPS_PROXY", dead)
        .env("ALL_PROXY", dead)
        .args(["get", PATH])
        .output()
        .unwrap();
    assert_exit(&output, 7, "error: network: ");
    assert_gets(&fake, 0);

    cli(&fake.url(), &home)
        .env("HTTPS_PROXY", dead)
        .env("ALL_PROXY", dead)
        .env("APPMETRICA_NO_PROXY", "1")
        .args(["get", PATH])
        .assert()
        .success();
    assert_gets(&fake, 1);
}

#[test]
fn redirect_to_other_host_drops_authorization() {
    let target = Fake::start(vec![Reply::json(200, &json!({"applications": []}))]);
    let (fake, output) = run_get(vec![
        Reply::text(302, "").header("Location", &format!("{}/elsewhere", target.url())),
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_gets(&fake, 1);
    let reqs = target.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(
        (reqs[0].method.as_str(), reqs[0].path.as_str()),
        ("GET", "/elsewhere")
    );
    assert_eq!(reqs[0].header("authorization"), None);
}

#[test]
fn retries_503_then_ok() {
    let started = Instant::now();
    let (fake, output) = run_get(vec![
        Reply::text(503, "unavailable"),
        Reply::json(200, &json!({"applications": []})),
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert!(started.elapsed() >= Duration::from_secs(1));
    assert_gets(&fake, 2);
}

#[test]
fn error_body_without_message_is_secrets_filtered() {
    let (fake, output) = run_get(vec![Reply::json(
        400,
        &json!({"code": 400, "import_token": "SECRETIMPORT", "errors": [{"api_key128": "SECRETKEY"}]}),
    )]);
    assert_exit(&output, 4, "error: api: HTTP 400: ");
    let stderr = text(&output.stderr);
    assert!(
        !stderr.contains("SECRETIMPORT") && !stderr.contains("SECRETKEY"),
        "{stderr}"
    );
    assert!(stderr.contains("<redacted>"), "{stderr}");
    assert_gets(&fake, 1);
}

#[test]
fn error_text_control_chars_are_stripped() {
    let (fake, output) = run_get(vec![Reply::json(
        400,
        &json!({"message": "bad\u{1b}[31m value\r\nnext\tcol"}),
    )]);
    assert_exit(&output, 4, "error: api: HTTP 400: bad[31m valuenext\tcol\n");
    assert!(!output.stderr.contains(&0x1b));
    assert_gets(&fake, 1);
}

#[test]
fn tls_failure_is_network_exit_7_not_a_panic() {
    // Accepts and closes at once: the TLS handshake fails, which needs a working crypto provider.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            drop(stream);
        }
    });
    let home = TempDir::new().unwrap();
    let output = cli(&format!("https://127.0.0.1:{port}"), &home)
        .args(["get", PATH])
        .output()
        .unwrap();
    assert_exit(&output, 7, "error: network: ");
    assert!(!text(&output.stderr).contains("panicked"));
}
