mod support;

use serde_json::{Value, json};
use support::r#gen;
use support::{Fake, Reply, TOKEN, cli, text};
use tempfile::TempDir;

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    fake: Fake,
}

fn run(reply: Reply, args: &[&str]) -> Run {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![reply]);
    let out = cli(&fake.url(), &home)
        .args(["--app", "1234567"])
        .args(args)
        .output()
        .unwrap();
    Run {
        code: out.status.code(),
        stdout: text(&out.stdout),
        stderr: text(&out.stderr),
        fake,
    }
}

fn ok_body(metrics: &[&str]) -> Reply {
    Reply::json(200, &r#gen::report(1, &[], metrics, 1, false))
}

fn sent(fake: &Fake, key: &str) -> Option<String> {
    let reqs = fake.requests();
    assert_eq!(reqs.len(), 1, "{reqs:?}");
    reqs[0]
        .query
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.clone())
}

fn rejected(message: &str) -> Reply {
    Reply::json(
        400,
        &json!({
            "errors": [{"error_type": "invalid_parameter", "message": message}],
            "code": 400,
            "message": "Bad request"
        }),
    )
}

#[test]
fn unknown_metric_warns_and_sends() {
    let r = run(
        ok_body(&["ym:ce:events", "ym:ce:devices"]),
        &["report", "-m", "ym:ce:events,ym:ce:devices"],
    );
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    assert_eq!(
        r.stderr,
        "warning: ym:ce:events is not in the catalog; nearest: ym:ce:allEvents\n"
    );
    assert_eq!(
        sent(&r.fake, "metrics").as_deref(),
        Some("ym:ce:events,ym:ce:devices")
    );

    // Dimensions, the sort id (without its `-`) and series/drill are checked too; each id once.
    let r = run(
        Reply::json(
            200,
            &r#gen::report(1, &["ym:ce:eventLabell"], &["ym:ce:allEvents"], 1, false),
        ),
        &[
            "report",
            "-m",
            "ym:ce:allEvents",
            "-d",
            "ym:ce:eventLabell",
            "--sort",
            "-ym:ce:allEventz",
            "-f",
            "ym:ce:eventLabell=='a'",
        ],
    );
    assert_eq!(
        r.stderr,
        "warning: ym:ce:eventLabell is not in the catalog; nearest: ym:ce:eventLabel\n\
         warning: ym:ce:allEventz is not in the catalog; nearest: ym:ce:allEvents\n"
    );
    assert_eq!(sent(&r.fake, "sort").as_deref(), Some("-ym:ce:allEventz"));

    let body = r#gen::bytime(
        1,
        &[],
        &["ym:ce:events"],
        1,
        "day",
        &["2026-12-01", "2026-12-02"],
        false,
    );
    let r = run(Reply::json(200, &body), &["series", "-m", "ym:ce:events"]);
    assert!(
        r.stderr
            .contains("warning: ym:ce:events is not in the catalog"),
        "{}",
        r.stderr
    );
}

#[test]
fn unknown_id_warns_under_quiet() {
    let r = run(
        ok_body(&["ym:ce:events"]),
        &["-q", "report", "-m", "ym:ce:events"],
    );
    assert_eq!(r.code, Some(0));
    assert_eq!(
        r.stderr,
        "warning: ym:ce:events is not in the catalog; nearest: ym:ce:allEvents\n"
    );
}

#[test]
fn filter_id_checked_outside_quotes() {
    let filter = r"ym:ce:eventLabel=@'ym:ce:notAnId it\'s' AND ym:ce:appVersionz=='2.4.0'";
    let r = run(
        ok_body(&["ym:ce:allEvents"]),
        &["report", "-m", "ym:ce:allEvents", "-f", filter],
    );
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    assert_eq!(
        r.stderr,
        "warning: ym:ce:appVersionz is not in the catalog; nearest: ym:ce:appVersion\n"
    );
    // The filter goes out verbatim.
    assert_eq!(sent(&r.fake, "filters").as_deref(), Some(filter));
}

#[test]
fn warning_never_prints_token() {
    let id = format!("ym:ce:{TOKEN}");
    let r = run(ok_body(&["ym:ce:allEvents"]), &["report", "-m", &id]);
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    assert!(
        r.stderr
            .starts_with("warning: ym:ce:<redacted> is not in the catalog"),
        "{}",
        r.stderr
    );
    assert!(!r.stderr.contains(TOKEN) && !r.stdout.contains(TOKEN));

    // Also in the error hint path.
    let r = run(
        rejected(&format!("Incorrectly specified metric, value: {id}")),
        &["report", "-m", &id],
    );
    assert_eq!(r.code, Some(4));
    assert!(
        !r.stderr.contains(TOKEN) && !r.stdout.contains(TOKEN),
        "{}",
        r.stderr
    );
}

#[test]
fn api_4002_hint_names_nearest() {
    let r = run(
        rejected("Incorrectly specified metric, value: ym:ce:events"),
        &["report", "-m", "ym:ce:events"],
    );
    assert_eq!(r.code, Some(4));
    assert_eq!(r.stdout, "");
    assert_eq!(
        r.stderr,
        "warning: ym:ce:events is not in the catalog; nearest: ym:ce:allEvents\n\
         error: api: HTTP 400: Incorrectly specified metric, value: ym:ce:events\n\
         hint: nearest: ym:ce:allEvents\n"
    );
}

#[test]
fn api_4001_hint_dimension() {
    let r = run(
        rejected("Incorrectly specified dimension, value: ym:ce:eventLabell"),
        &["report", "-m", "ym:ce:allEvents", "-d", "ym:ce:eventLabell"],
    );
    assert_eq!(r.code, Some(4));
    assert!(
        r.stderr.ends_with(
            "error: api: HTTP 400: Incorrectly specified dimension, value: ym:ce:eventLabell\n\
             hint: nearest: ym:ce:eventLabel\n"
        ),
        "{}",
        r.stderr
    );
}

#[test]
fn api_400_two_ids_hints_both() {
    let reply = Reply::json(
        400,
        &json!({
            "errors": [
                {"error_type": "invalid_parameter", "message": "Incorrectly specified metric, value: ym:ce:events"},
                {"error_type": "invalid_parameter", "message": "Incorrectly specified dimension, value: ym:ce:eventLabell"}
            ],
            "code": 400,
            "message": "Bad request"
        }),
    );
    let r = run(
        reply,
        &[
            "-q",
            "report",
            "-m",
            "ym:ce:allEvents",
            "-d",
            "ym:ce:eventLabel",
        ],
    );
    assert_eq!(r.code, Some(4));
    assert_eq!(
        r.stderr,
        "error: api: HTTP 400: Incorrectly specified metric, value: ym:ce:events; \
         Incorrectly specified dimension, value: ym:ce:eventLabell\n\
         hint: nearest: ym:ce:allEvents, ym:ce:eventLabel\n"
    );
}

#[test]
fn api_400_generic_no_hint() {
    // Known ids in the message, or none at all: no hint.
    for message in [
        "Wrong date: 2026-13-01",
        "ym:ce:allEvents is not compatible with ym:cr:crashes",
    ] {
        let r = run(rejected(message), &["report", "-m", "ym:ce:allEvents"]);
        assert_eq!(r.code, Some(4));
        assert_eq!(r.stderr, format!("error: api: HTTP 400: {message}\n"));
    }
    // Without `errors`, the top-level message is used.
    let r = run(
        Reply::json(400, &json!({"code": 400, "message": "Something is wrong"})),
        &["report", "-m", "ym:ce:allEvents"],
    );
    assert_eq!(r.stderr, "error: api: HTTP 400: Something is wrong\n");
}

#[test]
fn api_error_messages_are_secret_filtered() {
    let reply = Reply::json(
        400,
        &json!({
            "errors": [{"message": "see https://x.test/a?token=abc123&b=2"}],
            "message": "Bad request"
        }),
    );
    let r = run(reply, &["report", "-m", "ym:ce:allEvents"]);
    assert_eq!(r.code, Some(4));
    assert!(!r.stderr.contains("abc123"), "{}", r.stderr);
    assert!(r.stderr.contains("token=<redacted>"), "{}", r.stderr);
}

#[test]
fn catalog_miss_on_valid_id_still_prints_numbers() {
    // Missing from the official reference but in the extras: no warning.
    let body: Value = r#gen::report(4, &["ym:cr:crashGroupName"], &["ym:cr:users"], 2, false);
    let r = run(
        Reply::json(200, &body),
        &["report", "-m", "ym:cr:users", "-d", "ym:cr:crashGroupName"],
    );
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    assert_eq!(r.stderr, "");
    assert!(
        r.stdout.starts_with("crashGroupName\tusers\n"),
        "{}",
        r.stdout
    );
    assert_eq!(r.stdout.lines().filter(|l| !l.starts_with('#')).count(), 3);

    // Unknown to the catalog but accepted by the API: a warning, and the numbers still print.
    let body = r#gen::report(5, &[], &["ym:cr:crashesNew"], 1, false);
    let r = run(
        Reply::json(200, &body),
        &["report", "-m", "ym:cr:crashesNew"],
    );
    assert_eq!(r.code, Some(0));
    assert!(
        r.stderr
            .starts_with("warning: ym:cr:crashesNew is not in the catalog; nearest: ")
    );
    let mut lines = r.stdout.lines();
    assert_eq!(lines.next(), Some("crashesNew"));
    let value = lines.next().unwrap();
    assert!(!value.is_empty() && value.parse::<f64>().is_ok(), "{value}");
}
