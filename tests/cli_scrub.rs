//! Nothing secret reaches stdout or stderr: usage errors, encoded query names; and masking
//! never breaks the structure of the output. Broken error bodies: `cli_client.rs`.

mod support;

use std::process::Output;

use serde_json::{Value, json};
use support::{Fake, Reply, TOKEN, cli, config_dir, text};
use tempfile::TempDir;

/// A value pasted where it does not belong; no token of this machine.
const PASTED: &str = "y0_synthetic-pasted-value-0123456789";
const WRITE_KEY: &str = "synthetic-write-credential";

fn assert_clean(out: &Output, secret: &str) {
    let (stdout, stderr) = (text(&out.stdout), text(&out.stderr));
    assert!(!stdout.contains(secret), "stdout: {stdout}");
    assert!(!stderr.contains(secret), "stderr: {stderr}");
}

fn run(fake: &Fake, home: &TempDir, args: &[&str]) -> Output {
    cli(&fake.url(), home).args(args).output().unwrap()
}

#[test]
fn usage_errors_never_print_the_env_token() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![]);
    let plain_http = format!("http://example.com/?token={TOKEN}");
    for args in [
        // The token as a stray positional argument of `auth set`: a clap error.
        &["auth", "set", TOKEN][..],
        &["auth", TOKEN],
        // As the Logs table.
        &["logs", TOKEN, "--app", "1234567", "-o", "x.csv"],
        // In the query of a host rejected for plain http, and of one with no scheme.
        &["--host", &plain_http, "apps"],
        &["--host", TOKEN, "apps"],
        &["get", TOKEN],
        &["get", "/x", "--param", TOKEN],
        &[
            "report",
            "--app",
            "1234567",
            "-m",
            "ym:ce:allEvents",
            "--limit",
            TOKEN,
        ],
    ] {
        let out = run(&fake, &home, args);
        assert_eq!(
            out.status.code(),
            Some(2),
            "{args:?}: {}",
            text(&out.stderr)
        );
        assert_clean(&out, TOKEN);
        assert!(out.stdout.is_empty(), "{args:?}");
        assert!(text(&out.stderr).starts_with("error: "), "{args:?}");
    }
    assert!(fake.requests().is_empty());
}

#[test]
fn clap_errors_hide_the_rejected_value_without_a_known_token() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![]);
    let flag = format!("--token={PASTED}");
    for (args, kept) in [
        (
            &["auth", "set", PASTED][..],
            "unexpected argument '<hidden>' found",
        ),
        (&["auth", PASTED], "unrecognized subcommand '<hidden>'"),
        (
            &["auth", "set", &flag],
            "unexpected argument '--token' found",
        ),
        (
            &["logs", "events", "--wait", PASTED, "-o", "-"],
            "'--wait <TIME>'",
        ),
        (
            &["logs", PASTED, "--app", "1234567", "-o", "x.csv"],
            "unknown Logs table",
        ),
        (&["get", PASTED], "path must start with `/`"),
    ] {
        let out = cli(&fake.url(), &home)
            .env_remove("APPMETRICA_TOKEN")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert_clean(&out, PASTED);
        assert!(
            text(&out.stderr).contains(kept),
            "{args:?}: {}",
            text(&out.stderr)
        );
    }
    // What is not a value stays readable.
    let out = run(&fake, &home, &["report", "--acuracy", "full"]);
    let stderr = text(&out.stderr);
    assert!(
        stderr.contains("unexpected argument '--acuracy' found"),
        "{stderr}"
    );
    assert!(stderr.contains("'--accuracy'"), "{stderr}");
    assert!(fake.requests().is_empty());
}

#[test]
fn clap_keeps_its_exit_codes_and_streams() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![]);
    for (args, code, on_stdout) in [
        (&["--help"][..], 0, true),
        (&["logs", "--help"], 0, true),
        (&["--version"], 0, true),
        (&[], 2, false),
        (&["report"], 2, false),
    ] {
        let out = run(&fake, &home, args);
        assert_eq!(out.status.code(), Some(code), "{args:?}");
        assert_eq!(!out.stdout.is_empty(), on_stdout, "{args:?}");
        assert_eq!(out.stderr.is_empty(), on_stdout, "{args:?}");
    }
    let version = run(&fake, &home, &["--version"]);
    assert_eq!(
        text(&version.stdout),
        concat!("appmetrica-cli-rs ", env!("CARGO_PKG_VERSION"), "\n")
    );
}

/// The stored token is masked too, and a token file that cannot be used changes nothing for
/// commands that need no token.
#[test]
fn token_file_is_a_best_effort_scrub_source() {
    let fake = Fake::start(vec![]);
    let file_token = "file-token-synthetic-0123456789";
    let stored = TempDir::new().unwrap();
    std::fs::create_dir_all(config_dir(&stored)).unwrap();
    std::fs::write(
        config_dir(&stored).join("token.json"),
        json!({ "access_token": file_token }).to_string(),
    )
    .unwrap();
    let missing = stored.path().join(file_token).join("x.csv");
    let out = cli(&fake.url(), &stored)
        .env_remove("APPMETRICA_TOKEN")
        .args(["stream", "download", "--app", "1234567", "--type", "event"])
        .args(["--window", "1767225600", "-o", missing.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{}", text(&out.stderr));
    assert!(
        text(&out.stderr).contains("<redacted>"),
        "{}",
        text(&out.stderr)
    );
    assert_clean(&out, file_token);

    let none = TempDir::new().unwrap();
    let broken = TempDir::new().unwrap();
    std::fs::create_dir_all(config_dir(&broken)).unwrap();
    std::fs::write(config_dir(&broken).join("token.json"), "{ not json").unwrap();
    for args in [
        &["guide", "install"][..],
        &["catalog", "logs"],
        &["--help"],
        &["auth", "login"],
        &["guide", "nope"],
        &["logs", "nope", "-o", "x.csv"],
    ] {
        let run = |home: &TempDir| {
            cli(&fake.url(), home)
                .env_remove("APPMETRICA_TOKEN")
                .args(args)
                .output()
                .unwrap()
        };
        let (plain, with_broken) = (run(&none), run(&broken));
        assert_eq!(plain.status.code(), with_broken.status.code(), "{args:?}");
        assert_eq!(text(&plain.stdout), text(&with_broken.stdout), "{args:?}");
        assert_eq!(text(&plain.stderr), text(&with_broken.stderr), "{args:?}");
    }
    assert!(fake.requests().is_empty());
}

#[test]
fn encoded_query_names_are_redacted() {
    let home = TempDir::new().unwrap();
    let url = |name: &str| format!("https://demo.invalid/path?{name}={WRITE_KEY}&x=2");
    // A successful body: `get` and a table command.
    let fake = Fake::start(vec![
        Reply::json(200, &json!({ "a": url("api%5Fkey"), "b": url("%74oken") })),
        Reply::json(
            200,
            &json!({ "partners": [{ "id": 1, "postback": url("%74oken") }] }),
        ),
    ]);
    let out = run(&fake, &home, &["get", "/x"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_clean(&out, WRITE_KEY);
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        doc,
        json!({
            "a": "https://demo.invalid/path?api%5Fkey=<redacted>&x=2",
            "b": "https://demo.invalid/path?%74oken=<redacted>&x=2",
        })
    );
    let out = run(&fake, &home, &["partners"]);
    assert_eq!(
        text(&out.stdout),
        "id\tpostback\n1\thttps://demo.invalid/path?%74oken=<redacted>&x=2\n# rows 1\n"
    );

    // Names with other legal characters: the whole name is decoded.
    for name in ["access+%74oken", "access%20%74oken", "x:secret"] {
        let body = json!({ "partners": [{ "id": 1, "postback": url(name) }] });
        let fake = Fake::start(vec![
            Reply::json(200, &body),
            Reply::json(200, &body),
            Reply::json(200, &body),
            Reply::text(400, &format!("bad callback {}", url(name))),
        ]);
        let masked = format!("https://demo.invalid/path?{name}=<redacted>&x=2");
        let out = run(&fake, &home, &["partners"]);
        assert_eq!(
            text(&out.stdout),
            format!("id\tpostback\n1\t{masked}\n# rows 1\n")
        );
        let out = run(&fake, &home, &["partners", "--json"]);
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["rows"], json!([[1, masked]]));
        let out = run(&fake, &home, &["get", "/x"]);
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(doc["partners"][0]["postback"], json!(masked));
        let out = run(&fake, &home, &["get", "/x"]);
        assert_eq!(out.status.code(), Some(4));
        assert_clean(&out, WRITE_KEY);
        assert!(text(&out.stderr).contains(&masked), "{}", text(&out.stderr));
    }

    // An API error: JSON message and plain text.
    for reply in [
        Reply::json(
            400,
            &json!({ "message": format!("bad callback {}", url("api%5Fkey")) }),
        ),
        Reply::text(400, &format!("bad callback {}", url("%74oken"))),
    ] {
        let fake = Fake::start(vec![reply]);
        let out = run(&fake, &home, &["get", "/x"]);
        assert_eq!(out.status.code(), Some(4));
        assert_clean(&out, WRITE_KEY);
        let stderr = text(&out.stderr);
        assert!(stderr.contains("=<redacted>&x=2"), "{stderr}");
    }
}

const HEADER_LIKE: &str = "Authorization: Bearer something";

#[test]
fn header_scrub_keeps_json_and_tsv_whole() {
    let home = TempDir::new().unwrap();
    let events = json!({ "events": [
        { "name": HEADER_LIKE, "count": 5 },
        { "name": "Second", "count": 7 },
    ]});
    let fake = Fake::start(vec![
        Reply::json(200, &events),
        Reply::json(200, &events),
        Reply::json(200, &events),
        Reply::json(200, &events),
    ]);
    let list = ["events-list", "--app", "1234567"];

    let out = run(&fake, &home, &[&list[..], &["--json"]].concat());
    let doc: Value = serde_json::from_slice(&out.stdout).expect("events-list --json parses");
    assert_eq!(
        doc["rows"],
        json!([["Authorization: <redacted>", 5], ["Second", 7]])
    );
    assert_eq!(doc["meta"]["footer"], json!(["rows 2"]));

    let out = run(&fake, &home, &list);
    assert_eq!(
        text(&out.stdout),
        "name\tcount\nAuthorization: <redacted>\t5\nSecond\t7\n# rows 2\n"
    );

    let out = run(&fake, &home, &[&list[..], &["--raw"]].concat());
    let doc: Value = serde_json::from_slice(&out.stdout).expect("--raw parses");
    assert_eq!(
        doc["events"][0],
        json!({ "name": "Authorization: <redacted>", "count": 5 })
    );
    assert_eq!(doc["events"][1], events["events"][1]);

    let out = run(&fake, &home, &["get", "/x"]);
    let doc: Value = serde_json::from_slice(&out.stdout).expect("get parses");
    assert_eq!(doc["events"][1], events["events"][1]);
    assert_clean(&out, "something");
}

#[test]
fn header_scrub_keeps_crashes_output_whole() {
    let csv = format!(
        "crash_group_id,crash_name,crash,os_name,app_version_name,app_build_number,crash_datetime,crash_id\n\
         5550000,\"{HEADER_LIKE}\",\"java.lang.IllegalStateException: request failed\n\
         Authorization: Bearer stack-secret\n\tat com.example.Net.call(Net.java:10)\",ios,2.4.0,240,2026-11-27 10:00:00,1\n"
    );
    let report = json!({ "total_rows": 1, "data": [{
        "dimensions": [{ "id": "5550000", "name": HEADER_LIKE }],
        "metrics": [9.0, 4.0],
    }]});
    for json_out in [false, true] {
        let (home, tmp) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        let fake = Fake::start(vec![
            Reply::json(200, &report),
            Reply {
                headers: vec![("Content-Type".into(), "text/csv".into())],
                ..Reply::text(200, &csv)
            },
        ]);
        let mut cmd = cli(&fake.url(), &home);
        cmd.env("APPMETRICA_TEST_FAST_POLL", "1");
        for var in ["TMPDIR", "TMP", "TEMP"] {
            cmd.env(var, tmp.path());
        }
        cmd.args(["crashes", "--app", "1234567"]).args([
            "--from",
            "2026-11-24",
            "--to",
            "2026-11-30",
        ]);
        if json_out {
            cmd.arg("--json");
        }
        let out = cmd.output().unwrap();
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_clean(&out, "something");
        assert_clean(&out, "stack-secret");
        let stdout = text(&out.stdout);
        if json_out {
            let doc: Value = serde_json::from_str(&stdout).expect("crashes --json parses");
            assert_eq!(
                doc["groups"]["rows"],
                json!([["5550000", "Authorization: <redacted>", 9, 4, 1]])
            );
            let stack = doc["samples"][0]["stack"].as_str().unwrap();
            assert!(stack.contains("Authorization: <redacted>\n"), "{stack}");
            assert!(
                stack.contains("at com.example.Net.call(Net.java:10)"),
                "{stack}"
            );
            assert_eq!(doc["samples"][0]["os"], json!("ios"));
        } else {
            assert!(
                stdout.starts_with(
                    "id\tname\tcrashes\tdevices\tsamples\n5550000\tAuthorization: <redacted>\t9\t4\t1\n\n"
                ),
                "{stdout}"
            );
            assert!(stdout.contains("\nAuthorization: <redacted>\n"), "{stdout}");
            assert!(
                stdout.contains("at com.example.Net.call(Net.java:10)"),
                "{stdout}"
            );
        }
    }
}

fn csv_reply(body: &str) -> Reply {
    Reply {
        headers: vec![("Content-Type".into(), "text/csv".into())],
        ..Reply::text(200, body)
    }
}

/// The token in use comes from the environment; the stored one is masked as well in what the
/// commands write to stderr themselves (a Logs warning, the Logs and Stream summaries).
#[test]
fn both_token_sources_are_masked_in_warnings_and_summaries() {
    let stored = "stored-token-synthetic-0123456789";
    let home = TempDir::new().unwrap();
    std::fs::create_dir_all(config_dir(&home)).unwrap();
    std::fs::write(
        config_dir(&home).join("token.json"),
        json!({ "access_token": stored }).to_string(),
    )
    .unwrap();
    let dir = TempDir::new().unwrap();
    // The stored token as the file name; the active one as a second mistaken field.
    let target = dir.path().join(format!("{stored}.csv"));
    let target = target.to_str().unwrap();
    let fake = Fake::start(vec![
        csv_reply("event_name\nPurchase_\n"),
        csv_reply("event_name,event_timestamp\nPurchase_,1767225601\n"),
    ]);

    let out = run(
        &fake,
        &home,
        &[
            "logs",
            "events",
            "--app",
            "1234567",
            "--fields",
            "event_name",
            "--from",
            "2026-12-01",
            "--to",
            "2026-12-01",
            "--where",
            &format!("{stored}=x"),
            "--where",
            &format!("{TOKEN}=y"),
            "-o",
            target,
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let stderr = text(&out.stderr);
    assert_eq!(
        stderr
            .matches("warning: <redacted> is not in the catalog")
            .count(),
        2,
        "{stderr}"
    );
    assert!(stderr.contains("<redacted>.csv · "), "{stderr}");
    assert_clean(&out, stored);
    assert_clean(&out, TOKEN);
    assert_eq!(
        fake.requests()[0].header("authorization"),
        Some("OAuth test-token-value")
    );

    let out = run(
        &fake,
        &home,
        &[
            "stream",
            "download",
            "--app",
            "1234567",
            "--type",
            "event",
            "--window",
            "1767225600",
            "-o",
            target,
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(
        text(&out.stderr).contains("<redacted>.csv · "),
        "{}",
        text(&out.stderr)
    );
    assert_clean(&out, stored);
    assert_clean(&out, TOKEN);
}

/// A value that could match JSON syntax is not a token: it is not masked (and not used), so
/// the output stays valid JSON.
#[test]
fn json_stays_valid_whatever_the_token_variable_holds() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![]);
    for value in [
        "null",
        "true",
        "12345678",
        "rows",
        "\"",
        "t",
        "catalog+",
        "a/b=c+d-e",
    ] {
        let out = cli(&fake.url(), &home)
            .env("APPMETRICA_TOKEN", value)
            .args(["catalog", "logs", "--json"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{value}");
        let doc: Value = serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|e| panic!("{value}: {e}: {}", text(&out.stdout)));
        assert_eq!(doc["totals"], Value::Null, "{value}");
        assert_eq!(doc["meta"]["footer"], json!(["rows 13"]), "{value}");
    }
}

/// A valid token is written verbatim inside JSON strings, so the literal replace finds it in
/// the serialized output: the parsed document does not hold it.
#[test]
fn echoed_token_is_gone_from_parsed_json() {
    let home = TempDir::new().unwrap();
    let token = "Az09._~-synthetic";
    let body = json!({ "echo": format!("you sent {token}"), token: 1, "n": 12345678 });
    let fake = Fake::start(vec![Reply::json(200, &body), Reply::json(200, &body)]);
    for args in [&["get", "/x"][..], &["partners", "--json"]] {
        let out = cli(&fake.url(), &home)
            .env("APPMETRICA_TOKEN", token)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_clean(&out, token);
        let doc: Value = serde_json::from_slice(&out.stdout).expect("valid JSON");
        assert!(doc.to_string().contains("you sent <redacted>"), "{doc}");
    }
}

#[test]
fn header_scrub_covers_keys_and_nested_cells() {
    let home = TempDir::new().unwrap();
    let body = json!({
        "Authorization: Bearer synthetic-one": 1,
        "Authorization: Bearer synthetic-two": 2,
        "kept": { "authorization: synthetic-three": [3] },
    });
    let events = json!({ "events": [
        { "name": "First", "meta": { "note": HEADER_LIKE, "count": 3 } },
        { "name": "Second", "meta": { "Authorization: Bearer synthetic-key": 4, "count": 5 } },
    ]});
    let fake = Fake::start(vec![
        Reply::json(200, &body),
        Reply::json(200, &events),
        Reply::json(200, &events),
    ]);

    let out = run(&fake, &home, &["get", "/x"]);
    assert_clean(&out, "synthetic-");
    let doc: Value = serde_json::from_slice(&out.stdout).expect("get parses");
    assert_eq!(
        doc,
        json!({
            "Authorization: <redacted>": 1,
            "Authorization: <redacted>#2": 2,
            "kept": { "authorization: <redacted>": [3] },
        })
    );

    let list = ["events-list", "--app", "1234567"];
    let out = run(&fake, &home, &[&list[..], &["--json"]].concat());
    assert_clean(&out, "something");
    assert_clean(&out, "synthetic-");
    let doc: Value = serde_json::from_slice(&out.stdout).expect("events-list --json parses");
    assert_eq!(
        doc["rows"],
        json!([
            ["First", r#"{"note":"Authorization: <redacted>","count":3}"#],
            ["Second", r#"{"Authorization: <redacted>":4,"count":5}"#],
        ])
    );
    let out = run(&fake, &home, &list);
    assert_eq!(
        text(&out.stdout),
        "name\tmeta\nFirst\t{\"note\":\"Authorization: <redacted>\",\"count\":3}\n\
         Second\t{\"Authorization: <redacted>\":4,\"count\":5}\n# rows 2\n"
    );
}

/// A token path that is not a regular file never blocks or fails a command that needs no
/// token; one that needs it fails without reading. An oversized file is skipped the same way.
#[cfg(unix)]
#[test]
fn fifo_or_oversized_token_file_never_blocks() {
    use std::time::{Duration, Instant};

    let fake = Fake::start(vec![]);
    let run_bounded = |home: &TempDir, args: &[&str]| -> Output {
        let mut cmd = support::std_cli(&fake.url(), home);
        cmd.env_remove("APPMETRICA_TOKEN")
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let mut child = cmd.spawn().unwrap();
        let started = Instant::now();
        while child.try_wait().unwrap().is_none() {
            if started.elapsed() > Duration::from_secs(20) {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("{args:?} blocked on the token path");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        child.wait_with_output().unwrap()
    };

    let fifo = TempDir::new().unwrap();
    std::fs::create_dir_all(config_dir(&fifo)).unwrap();
    let path = config_dir(&fifo).join("token.json");
    let made = std::process::Command::new("mkfifo")
        .arg(&path)
        .status()
        .unwrap();
    assert!(made.success());

    let big = TempDir::new().unwrap();
    std::fs::create_dir_all(config_dir(&big)).unwrap();
    let padded = format!(
        "{{\"access_token\":\"big-file-token-synthetic\",\"pad\":\"{}\"}}",
        "x".repeat(70_000)
    );
    std::fs::write(config_dir(&big).join("token.json"), padded).unwrap();

    for home in [&fifo, &big] {
        for (args, code) in [
            (&["--help"][..], 0),
            (&["--version"], 0),
            (&["guide", "install"], 0),
            (&["catalog", "logs"], 0),
            (&["auth", "set", "stray"], 2),
            // Needs the token: the file is refused, not read.
            (&["auth", "status"], 2),
            (&["apps"], 2),
        ] {
            let out = run_bounded(home, args);
            assert_eq!(
                out.status.code(),
                Some(code),
                "{args:?}: {}",
                text(&out.stderr)
            );
        }
        let out = run_bounded(home, &["apps"]);
        assert!(
            text(&out.stderr).starts_with("error: usage: cannot read token file "),
            "{}",
            text(&out.stderr)
        );
    }
    assert!(fake.requests().is_empty());
}

fn store_token(home: &TempDir, token: &str) {
    std::fs::create_dir_all(config_dir(home)).unwrap();
    std::fs::write(
        config_dir(home).join("token.json"),
        json!({ "access_token": token }).to_string(),
    )
    .unwrap();
}

/// Token characters are never percent-encoded, so a token echoed inside a URL (in the path or
/// as the value of a pair with a harmless name) is the same text and is masked: on stdout for
/// a 200, on stderr for an API error, for the environment token and for the stored one.
#[test]
fn token_echoed_inside_a_url_is_masked() {
    let token = "Az09._~-synthetic-url-token";
    let echo = |t: &str| format!("https://demo.invalid/{t}/x?next={t}&n=1#{t}");
    let masked = echo("<redacted>");
    for from_env in [true, false] {
        let home = TempDir::new().unwrap();
        if !from_env {
            store_token(&home, token);
        }
        let body = json!({ "partners": [{ "id": 1, "link": echo(token) }] });
        let fake = Fake::start(vec![
            Reply::json(200, &body),
            Reply::json(200, &body),
            Reply::json(
                400,
                &json!({ "message": format!("bad link {}", echo(token)) }),
            ),
            Reply::text(400, &format!("bad link {}", echo(token))),
        ]);
        let run = |args: &[&str]| {
            let mut cmd = cli(&fake.url(), &home);
            if from_env {
                cmd.env("APPMETRICA_TOKEN", token);
            } else {
                cmd.env_remove("APPMETRICA_TOKEN");
            }
            cmd.args(args).output().unwrap()
        };

        let out = run(&["get", "/x"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_clean(&out, token);
        let doc: Value = serde_json::from_slice(&out.stdout).expect("valid JSON");
        assert_eq!(doc["partners"][0]["link"], json!(masked));

        let out = run(&["partners"]);
        assert_clean(&out, token);
        assert_eq!(
            text(&out.stdout),
            format!("id\tlink\n1\t{masked}\n# rows 1\n")
        );

        for _ in 0..2 {
            let out = run(&["get", "/x"]);
            assert_eq!(out.status.code(), Some(4));
            assert_clean(&out, token);
            assert_eq!(
                text(&out.stderr),
                format!("error: api: HTTP 400: bad link {masked}\n")
            );
        }
        assert_eq!(
            fake.requests()[0].header("authorization"),
            Some(format!("OAuth {token}").as_str())
        );
    }
}

/// A stored value that is a piece of a serialized number is not a token: it is not masked, so
/// numbers in the output stay whole.
#[test]
fn number_pieces_are_not_tokens_and_numbers_stay_whole() {
    let body = json!({ "a": 101234567, "b": 1.1234567e20, "c": "x01234567x1234567e" });
    for piece in ["01234567", "1234567e"] {
        let home = TempDir::new().unwrap();
        store_token(&home, piece);
        let fake = Fake::start(vec![Reply::json(200, &body)]);
        let out = run(&fake, &home, &["get", "/x"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        let doc: Value = serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|e| panic!("{piece}: {e}: {}", text(&out.stdout)));
        assert_eq!(doc, body, "{piece}");
    }
}
