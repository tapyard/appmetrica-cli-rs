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
    run_with_token(TOKEN, reply, args)
}

fn run_with_token(token: &str, reply: Reply, args: &[&str]) -> Run {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![reply]);
    let out = cli(&fake.url(), &home)
        .env("APPMETRICA_TOKEN", token)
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
        true,
    );
    let r = run(Reply::json(200, &body), &["series", "-m", "ym:ce:events"]);
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    assert_eq!(sent(&r.fake, "metrics").as_deref(), Some("ym:ce:events"));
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

/// A synthetic token whose leading part is one long word, so a split would print most of it.
const LONG_TOKEN: &str = "SYNTHabcdefghijklmnopqrstuvwxyz0123456789ABCDEFGH-X";

/// No 8-character piece of `secret` appears in `out`.
fn assert_no_piece(secret: &str, out: &str) {
    for i in 0..=secret.len() - 8 {
        let piece = &secret[i..i + 8];
        assert!(!out.contains(piece), "`{piece}` leaked: {out}");
    }
}

#[test]
fn token_across_the_clip_boundary_is_redacted() {
    // The token starts just before the 200-character display bound of the nested message.
    let message = format!("{} {LONG_TOKEN} value: ym:ce:events", "x".repeat(180));
    let r = run_with_token(
        LONG_TOKEN,
        rejected(&message),
        &["report", "-m", "ym:ce:allEvents"],
    );
    assert_eq!(r.code, Some(4));
    assert_no_piece(LONG_TOKEN, &(r.stdout + &r.stderr));
    assert!(r.stderr.contains("<redacted>"), "{}", r.stderr);
    // The id after the bound still yields the hint.
    assert!(
        r.stderr.ends_with("hint: nearest: ym:ce:allEvents\n"),
        "{}",
        r.stderr
    );
}

#[test]
fn token_inside_a_filter_id_is_redacted() {
    let filter = format!("ym:ce:{LONG_TOKEN}=='x'");
    let r = run_with_token(
        LONG_TOKEN,
        ok_body(&["ym:ce:allEvents"]),
        &["report", "-m", "ym:ce:allEvents", "-f", &filter],
    );
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    assert!(
        r.stderr
            .starts_with("warning: ym:ce:<redacted> is not in the catalog"),
        "{}",
        r.stderr
    );
    assert_no_piece(LONG_TOKEN, &(r.stdout + &r.stderr));
    // The wire value is unchanged.
    assert_eq!(sent(&r.fake, "filters").as_deref(), Some(filter.as_str()));
}

#[test]
fn hint_uses_the_full_400_text() {
    // An unknown id beyond the display bound still gets its hint.
    let long = format!("{}; value: ym:ce:eventLabell", "y".repeat(190));
    let r = run(rejected(&long), &["report", "-m", "ym:ce:allEvents"]);
    assert_eq!(r.code, Some(4));
    assert!(
        r.stderr.ends_with("hint: nearest: ym:ce:eventLabel\n"),
        "{}",
        r.stderr
    );
    assert!(
        !r.stderr.contains("eventLabell"),
        "display stays clipped: {}",
        r.stderr
    );

    // A known id cut by the bound, or followed by `:`, is not a miss.
    for message in [
        format!("{} ym:ce:allEvents", "x".repeat(190)),
        "Bad value for ym:ce:allEvents: expected a number".to_string(),
    ] {
        let r = run(rejected(&message), &["report", "-m", "ym:ce:allEvents"]);
        assert_eq!(r.code, Some(4));
        assert!(!r.stderr.contains("hint:"), "{}", r.stderr);
    }

    // Only a 400 gets the hint.
    let r = run(
        Reply::json(404, &json!({"message": "Unknown path ym:ce:events"})),
        &["report", "-m", "ym:ce:allEvents"],
    );
    assert_eq!(r.code, Some(4));
    assert_eq!(
        r.stderr,
        "error: api: HTTP 404: Unknown path ym:ce:events\n"
    );
}

#[test]
fn braced_comma_stays_in_one_id() {
    let fill = "ym:ce2:sumParamValues{'a,b'}";
    let body = r#gen::report(2, &[], &[fill, "ym:ce:allEvents"], 1, false);
    let r = run(
        Reply::json(200, &body),
        &["report", "-m", &format!("{fill},ym:ce:allEvents")],
    );
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    assert_eq!(r.stderr, "");
    assert_eq!(
        r.stdout.lines().next(),
        Some("sumParamValues{'a,b'}\tallEvents")
    );
    assert_eq!(
        sent(&r.fake, "metrics"),
        Some(format!("{fill},ym:ce:allEvents"))
    );
}

#[test]
fn dimension_filter_from_another_namespace_goes_out_unchanged() {
    let filter = "ym:ge:regionCountry=='DE'";
    let r = run(
        ok_body(&["ym:ce:allEvents"]),
        &["report", "-m", "ym:ce:allEvents", "-f", filter],
    );
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    assert_eq!(r.stderr, "");
    assert_eq!(sent(&r.fake, "filters").as_deref(), Some(filter));
}

#[test]
fn report_raw_filters_nested_secrets() {
    const SENTINEL: &str = "SENTINELnestedsecret42";
    let mut body = r#gen::report(3, &["ym:ce:eventLabel"], &["ym:ce:allEvents"], 2, false);
    body["data"][0]["meta"] = json!({"import_token": SENTINEL, "note": "kept"});
    let r = run(
        Reply::json(200, &body),
        &[
            "report",
            "-m",
            "ym:ce:allEvents",
            "-d",
            "ym:ce:eventLabel",
            "--raw",
        ],
    );
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    assert!(!r.stdout.contains(SENTINEL) && !r.stderr.contains(SENTINEL));
    let printed: Value = serde_json::from_str(&r.stdout).unwrap();
    assert_eq!(printed["data"][0]["meta"]["import_token"], "<redacted>");
    assert_eq!(printed["data"][0]["meta"]["note"], "kept");
    for i in 0..2 {
        assert_eq!(printed["data"][i]["metrics"], body["data"][i]["metrics"]);
    }
}

#[test]
fn control_characters_in_a_missed_id_are_escaped() {
    let id = "ym:ce:bad\nerror: token: forged\u{1b}[31m";
    let r = run(ok_body(&["ym:ce:allEvents"]), &["report", "-m", id]);
    assert_eq!(r.stderr.lines().count(), 1, "{}", r.stderr);
    assert!(!r.stderr.contains('\u{1b}'), "{}", r.stderr);
    assert!(
        r.stderr
            .starts_with("warning: ym:ce:bad\\nerror: token: forged\\u{1b}[31m is not in"),
        "{}",
        r.stderr
    );
}

#[test]
fn token_with_comma_or_leading_minus_never_splits() {
    // A comma in the token must not split a list before masking.
    let comma = "SYNTHabc0123456789,xyz9876543210TEST";
    let r = run_with_token(
        comma,
        rejected("Bad request"),
        &[
            "report",
            "-m",
            &format!("ym:ce:{comma}"),
            "-d",
            &format!("ym:ce:{comma}"),
        ],
    );
    assert_eq!(r.code, Some(4));
    assert!(
        r.stderr.contains("warning: ym:ce:<redacted> is not in"),
        "{}",
        r.stderr
    );
    assert_no_piece(comma, &(r.stdout + &r.stderr));

    // A leading `-` must not be stripped before masking.
    let minus = "-SYNTHabc0123456789xyz9876543210TEST";
    let r = run_with_token(
        minus,
        ok_body(&["ym:ce:allEvents"]),
        &["report", "-m", "ym:ce:allEvents", "--sort", minus],
    );
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    assert_no_piece(minus, &(r.stdout + &r.stderr));
    assert_eq!(sent(&r.fake, "sort").as_deref(), Some(minus));
}

#[test]
fn finished_warning_is_redacted_nearest_included() {
    // A token that equals a catalog name part must not print through the nearest suggestion.
    let r = run_with_token(
        "allEvents",
        ok_body(&["ym:ce:events"]),
        &["report", "-m", "ym:ce:events"],
    );
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    assert_eq!(
        r.stderr,
        "warning: ym:ce:events is not in the catalog; nearest: ym:ce:<redacted>\n"
    );
}

#[test]
fn quoted_authorization_text_keeps_later_ids_checked() {
    let filter = "ym:ce:eventLabel=='Authorization: Test' AND ym:ce:eventLabell=='b'";
    let r = run(
        ok_body(&["ym:ce:allEvents"]),
        &["-q", "report", "-m", "ym:ce:allEvents", "-f", filter],
    );
    assert_eq!(r.code, Some(0), "{}", r.stderr);
    assert_eq!(
        r.stderr,
        "warning: ym:ce:eventLabell is not in the catalog; nearest: ym:ce:eventLabel\n"
    );
    assert_eq!(sent(&r.fake, "filters").as_deref(), Some(filter));
}

#[test]
fn id_hint_only_on_reporting_commands() {
    let message = "Invalid application name 'ym:ce:events'";
    let r = run(rejected(message), &["report", "-m", "ym:ce:allEvents"]);
    assert_eq!(r.code, Some(4));
    assert!(
        r.stderr.ends_with("hint: nearest: ym:ce:allEvents\n"),
        "{}",
        r.stderr
    );
    for args in [
        &["apps"][..],
        &[
            "get",
            "/management/v1/applications",
            "--param",
            "name=ym:ce:events",
        ],
    ] {
        let r = run(rejected(message), args);
        assert_eq!(r.code, Some(4), "{args:?}");
        assert_eq!(
            r.stderr,
            format!("error: api: HTTP 400: {message}\n"),
            "{args:?}"
        );
    }
}

#[test]
fn namespace_typo_with_underscore_is_a_miss() {
    let typo = "ym:ce_2:eventLabel";
    let body = r#gen::report(6, &[typo], &["ym:ce:allEvents"], 1, false);
    let r = run(
        Reply::json(200, &body),
        &["report", "-m", "ym:ce:allEvents", "-d", typo],
    );
    assert!(
        r.stderr
            .starts_with(&format!("warning: {typo} is not in the catalog; nearest: ")),
        "{}",
        r.stderr
    );

    let filter = format!("{typo}=='a'");
    let r = run(
        ok_body(&["ym:ce:allEvents"]),
        &["report", "-m", "ym:ce:allEvents", "-f", &filter],
    );
    assert!(
        r.stderr.starts_with(&format!("warning: {typo} is not")),
        "{}",
        r.stderr
    );

    let r = run(
        rejected(&format!("Incorrectly specified dimension, value: {typo}")),
        &["-q", "report", "-m", "ym:ce:allEvents", "-d", typo],
    );
    assert_eq!(r.code, Some(4));
    assert!(r.stderr.contains("\nhint: nearest: ym:"), "{}", r.stderr);
}

#[test]
fn russian_4002_suggests_a_metric() {
    let message = "Неверно указана метрика, значение: ym:ce:evnts, код ошибки: 4002";
    let reply = Reply::json(
        400,
        &json!({
            "errors": [{"error_type": "invalid_parameter", "message": message}],
            "code": 400,
            "message": message
        }),
    );
    let r = run(
        reply,
        &[
            "report",
            "-m",
            "ym:ce:allEvents,ym:ce:evnts",
            "-d",
            "ym:ce:operatingSystemInfo",
        ],
    );
    assert_eq!(r.code, Some(4));
    assert_eq!(
        r.stderr,
        format!(
            "warning: ym:ce:evnts is not in the catalog; nearest: ym:ce:allEvents\n\
             error: api: HTTP 400: {message}\n\
             hint: nearest: ym:ce:allEvents\n"
        )
    );
}

/// Runs `args` against one 400 whose only error message is `message`; returns stderr.
fn stderr_on_400(message: &str, args: &[&str]) -> String {
    let r = run(rejected(message), args);
    assert_eq!(r.code, Some(4), "{}", r.stderr);
    r.stderr
}

#[test]
fn column_kind_drives_warning_and_hint() {
    // Untyped, `sesion` is nearest to the dimension `session`; from -m it is a metric.
    assert_eq!(
        stderr_on_400("value: ym:ce:sesion", &["report", "-m", "ym:ce:sesion"]),
        "warning: ym:ce:sesion is not in the catalog; nearest: ym:ce:sessions\n\
         error: api: HTTP 400: value: ym:ce:sesion\n\
         hint: nearest: ym:ce:sessions\n"
    );
    // Untyped, `devicss` is nearest to the metric `devices`; from -d it is a dimension.
    assert_eq!(
        stderr_on_400(
            "value: ym:ce:devicss",
            &["report", "-m", "ym:ce:allEvents", "-d", "ym:ce:devicss"]
        ),
        "warning: ym:ce:devicss is not in the catalog; nearest: ym:ce:device\n\
         error: api: HTTP 400: value: ym:ce:devicss\n\
         hint: nearest: ym:ce:device\n"
    );
}

#[test]
fn error_kind_drives_hint_for_ids_not_in_the_request() {
    for (message, want) in [
        (
            "Incorrectly specified metric, value: ym:ce:sesion",
            "ym:ce:sessions",
        ),
        (
            "Неверно указана метрика, значение: ym:ce:sesion",
            "ym:ce:sessions",
        ),
        ("value: ym:ce:sesion, error code: 4002", "ym:ce:sessions"),
        (
            "Incorrectly specified dimension, value: ym:ce:devicss",
            "ym:ce:device",
        ),
        (
            "Неверно указана группировка, значение: ym:ce:devicss",
            "ym:ce:device",
        ),
        ("значение: ym:ce:devicss, код ошибки: 4001", "ym:ce:device"),
    ] {
        let stderr = stderr_on_400(message, &["report", "-m", "ym:ce:allEvents"]);
        assert!(
            stderr.ends_with(&format!("hint: nearest: {want}\n")),
            "{message}: {stderr}"
        );
    }
}

#[test]
fn error_kind_decides_where_the_request_is_unsure() {
    let ru_4001 = "Неверно указана группировка, значение: ym:ce:devics, код ошибки: 4001";
    // Filter-only id: either kind before the request, the 4001 after.
    let stderr = stderr_on_400(
        ru_4001,
        &[
            "report",
            "-m",
            "ym:ce:allEvents",
            "-f",
            "ym:ce:devics=='abc'",
        ],
    );
    assert!(
        stderr.ends_with("hint: nearest: ym:ce:device\n"),
        "{stderr}"
    );
    // The same id in -m and -d.
    let stderr = stderr_on_400(
        ru_4001,
        &["report", "-m", "ym:ce:devics", "-d", "ym:ce:devics"],
    );
    assert!(
        stderr.ends_with("hint: nearest: ym:ce:device\n"),
        "{stderr}"
    );
    // A sort typo one edit from a requested dimension.
    assert_eq!(
        stderr_on_400(
            "Incorrectly specified dimension, value: ym:ce:eventLabell, code 4001",
            &[
                "report",
                "-m",
                "ym:ce:allEvents",
                "-d",
                "ym:ce:eventLabel",
                "--sort",
                "-ym:ce:eventLabell",
            ],
        ),
        "warning: ym:ce:eventLabell is not in the catalog; nearest: ym:ce:eventLabel\n\
         error: api: HTTP 400: Incorrectly specified dimension, value: ym:ce:eventLabell, code 4001\n\
         hint: nearest: ym:ce:eventLabel\n"
    );
    // A firm -m kind is not overruled by the error.
    let stderr = stderr_on_400(ru_4001, &["report", "-m", "ym:ce:devics"]);
    assert!(
        stderr.ends_with("hint: nearest: ym:ce:devices\n"),
        "{stderr}"
    );
}
