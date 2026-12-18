mod support;

use serde_json::{Value, json};
use support::r#gen;
use support::{Fake, Reply, cli, text};
use tempfile::TempDir;

const EVENTS: &str = "ym:ce:eventLabel";
const VERSION: &str = "ym:ce:appVersionDetails";
const ALL: &str = "ym:ce:allEvents";
const DEVICES: &str = "ym:ce:devices";

fn run(body: &Value, args: &[&str]) -> (String, Fake) {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![Reply::json(200, body)]);
    let output = cli(&fake.url(), &home)
        .arg("--app")
        .arg("1234567")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    (text(&output.stdout), fake)
}

fn query_of(fake: &Fake) -> Vec<(String, String)> {
    let reqs = fake.requests();
    assert_eq!(reqs.len(), 1, "{reqs:?}");
    assert_eq!(reqs[0].method, "GET");
    reqs[0].query.clone()
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn footer(out: &str) -> &str {
    let lines: Vec<&str> = out.lines().filter(|l| l.starts_with("# ")).collect();
    assert_eq!(lines.len(), 1, "{out}");
    lines[0]
}

fn json_footer(out: &str) -> Value {
    serde_json::from_str::<Value>(out).unwrap()["meta"]["footer"].clone()
}

/// A body with 3 rows of 2 dims × 2 metrics, edited to be truncated, sampled and lagging.
fn truncated_sampled() -> Value {
    let mut body = r#gen::report(3, &[EVENTS, VERSION], &[ALL, DEVICES], 3, true);
    body["total_rows"] = json!(500);
    body["total_rows_rounded"] = json!(true);
    body["data_lag"] = json!(90);
    body
}

#[test]
fn report_sends_exact_params() {
    let body = r#gen::report(1, &[], &[ALL], 1, false);
    let (_, fake) = run(&body, &["report", "-m", ALL]);
    let reqs = fake.requests();
    assert_eq!(reqs[0].path, "/stat/v1/data");
    assert_eq!(
        query_of(&fake),
        pairs(&[
            ("ids", "1234567"),
            ("metrics", ALL),
            ("date1", "7daysAgo"),
            ("date2", "yesterday"),
            ("limit", "100"),
        ])
    );

    let filter = "ym:cr:operatingSystemInfo=='ios' AND ym:cr:appVersion=='2.4.0'";
    let crashes = r#gen::report(
        1,
        &["ym:cr:crashGroupName"],
        &["ym:cr:crashes", "ym:cr:crashDevices"],
        1,
        false,
    );
    let (_, fake) = run(
        &crashes,
        &[
            "report",
            "-m",
            "ym:cr:crashes,ym:cr:crashDevices",
            "-d",
            "ym:cr:crashGroupName",
            "-f",
            filter,
            "--sort",
            "-ym:cr:crashes",
            "--from",
            "2026-12-09",
            "--to",
            "today",
            "--limit",
            "50",
            "--offset",
            "51",
            "--accuracy",
            "full",
            "--timezone",
            "+03:00",
            "--include-undefined",
            "--lang",
            "en",
        ],
    );
    assert_eq!(
        query_of(&fake),
        pairs(&[
            ("ids", "1234567"),
            ("metrics", "ym:cr:crashes,ym:cr:crashDevices"),
            ("dimensions", "ym:cr:crashGroupName"),
            ("filters", filter),
            ("sort", "-ym:cr:crashes"),
            ("date1", "2026-12-09"),
            ("date2", "today"),
            ("limit", "50"),
            ("offset", "51"),
            ("accuracy", "full"),
            ("timezone", "+03:00"),
            ("lang", "en"),
            ("include_undefined", "true"),
        ])
    );
}

#[test]
fn report_tsv_strips_prefixes() {
    let body = r#gen::report(2, &[EVENTS, VERSION], &[ALL, DEVICES], 3, false);
    let (out, _) = run(
        &body,
        &[
            "report",
            "-m",
            "ym:ce:allEvents,ym:ce:devices",
            "-d",
            "ym:ce:eventLabel,ym:ce:appVersionDetails",
        ],
    );
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines[0],
        "eventLabel\tappVersionDetails\tallEvents\tdevices"
    );
    assert_eq!(lines.len(), 5, "{out}");
    let row = &body["data"][0];
    assert_eq!(
        lines[1],
        format!(
            "{}\t{}\t{}\t{}",
            row["dimensions"][0]["name"].as_str().unwrap(),
            row["dimensions"][1]["name"].as_str().unwrap(),
            row["metrics"][0].as_f64().unwrap(),
            row["metrics"][1].as_f64().unwrap()
        )
    );
    let totals = &body["totals"];
    assert_eq!(
        lines[4],
        format!(
            "# totals: , , {}, {} | rows 3 of 3 | period 2026-12-09..2026-12-15 | accuracy full",
            totals[0].as_f64().unwrap(),
            totals[1].as_f64().unwrap()
        )
    );
}

#[test]
fn report_footer_sampled_warning() {
    let sampled = r#gen::report(4, &[EVENTS], &[ALL], 2, true);
    let (out, _) = run(&sampled, &["report", "-m", ALL, "-d", EVENTS]);
    assert!(
        footer(&out).ends_with(
            "| rows 2 of 2 | period 2026-12-09..2026-12-15 | SAMPLED share 0.1 — add --accuracy full"
        ),
        "{out}"
    );

    let mut no_share = sampled.clone();
    no_share.as_object_mut().unwrap().remove("sample_share");
    let (out, _) = run(&no_share, &["report", "-m", ALL, "-d", EVENTS]);
    assert!(
        footer(&out).ends_with("| SAMPLED share ? — add --accuracy full"),
        "{out}"
    );

    let full = r#gen::report(4, &[EVENTS], &[ALL], 2, false);
    let (out, fake) = run(
        &full,
        &["report", "-m", ALL, "-d", EVENTS, "--accuracy", "full"],
    );
    assert!(!out.contains("SAMPLED"), "{out}");
    assert!(footer(&out).ends_with("| accuracy full"), "{out}");
    assert!(query_of(&fake).contains(&("accuracy".into(), "full".into())));
}

#[test]
fn report_footer_rows_of_total() {
    let mut body = r#gen::report(5, &[EVENTS], &[ALL], 3, false);
    body["total_rows"] = json!(250);
    let (out, _) = run(&body, &["report", "-m", ALL, "-d", EVENTS, "--limit", "3"]);
    assert!(
        footer(&out).contains("| rows 1–3 of 250 — add --offset/--limit |"),
        "{out}"
    );

    body["total_rows_rounded"] = json!(true);
    let (out, _) = run(
        &body,
        &[
            "report", "-m", ALL, "-d", EVENTS, "--limit", "3", "--offset", "4",
        ],
    );
    assert!(
        footer(&out).contains("| rows 4–6 of ~250 — add --offset/--limit |"),
        "{out}"
    );

    // Final page: everything from the offset on was shown, but earlier rows were not.
    body["total_rows"] = json!(6);
    body["total_rows_rounded"] = json!(false);
    let (out, _) = run(
        &body,
        &[
            "report", "-m", ALL, "-d", EVENTS, "--limit", "3", "--offset", "4",
        ],
    );
    assert!(
        footer(&out).contains("| rows 4–6 of 6 — add --offset/--limit |"),
        "{out}"
    );

    // Beyond the end.
    let mut empty = r#gen::report(5, &[EVENTS], &[ALL], 0, false);
    empty["total_rows"] = json!(6);
    let (out, _) = run(
        &empty,
        &["report", "-m", ALL, "-d", EVENTS, "--offset", "101"],
    );
    assert_eq!(out.lines().count(), 2, "{out}");
    assert!(
        footer(&out).starts_with("# rows 0 of 6 — add --offset/--limit |"),
        "{out}"
    );

    // Limit larger than the total: no warning.
    let small = r#gen::report(5, &[EVENTS], &[ALL], 3, false);
    let (out, _) = run(
        &small,
        &["report", "-m", ALL, "-d", EVENTS, "--limit", "100"],
    );
    assert!(footer(&out).contains("| rows 3 of 3 |"), "{out}");
    assert!(!out.contains("add --offset"), "{out}");
}

#[test]
fn offset_zero_rejected() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![]);
    cli(&fake.url(), &home)
        .args(["report", "--app", "1234567", "-m", ALL, "--offset", "0"])
        .assert()
        .code(2);
    assert!(fake.requests().is_empty());
}

#[test]
fn quiet_keeps_honesty_warnings() {
    let body = truncated_sampled();
    let args = [
        "report",
        "-m",
        "ym:ce:allEvents,ym:ce:devices",
        "-d",
        "ym:ce:eventLabel,ym:ce:appVersionDetails",
        "--limit",
        "3",
    ];
    let warnings = [
        "rows 1–3 of ~500 — add --offset/--limit",
        "SAMPLED share 0.1 — add --accuracy full",
    ];

    let (out, _) = run(&body, &[&args[..], &["-q"]].concat());
    assert_eq!(footer(&out), format!("# {}", warnings.join(" | ")));
    assert_eq!(out.lines().count(), 5, "{out}");

    let (out, _) = run(&body, &[&args[..], &["-q", "--json"]].concat());
    let doc: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(doc["meta"]["footer"], json!(warnings));
    assert_eq!(doc["totals"], Value::Null);
    assert_eq!(doc["rows"].as_array().unwrap().len(), 3);

    let (out, _) = run(&body, &[&args[..], &["--json"]].concat());
    let doc: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        doc["meta"]["footer"],
        json!([
            warnings[0],
            "period 2026-12-09..2026-12-15",
            warnings[1],
            "data lag 90s"
        ])
    );
    assert_eq!(doc["totals"][0], Value::Null);
    assert_eq!(doc["totals"][2].as_f64(), body["totals"][0].as_f64());

    // Complete and exact: nothing left under -q.
    let full = r#gen::report(6, &[EVENTS], &[ALL], 2, false);
    let (out, _) = run(&full, &["report", "-m", ALL, "-d", EVENTS, "-q"]);
    assert!(!out.contains('#'), "{out}");
    let (out, _) = run(&full, &["report", "-m", ALL, "-d", EVENTS, "-q", "--json"]);
    assert_eq!(json_footer(&out), json!([]));
}

#[test]
fn tab_in_dimension_value_escaped() {
    let mut body = r#gen::report(7, &[EVENTS], &[ALL], 3, false);
    body["data"][1]["dimensions"][0]["name"] = json!("Video\tLoad\nretry");
    let (out, _) = run(&body, &["report", "-m", ALL, "-d", EVENTS]);
    assert_eq!(out.lines().count(), 5, "{out}");
    assert!(
        out.lines()
            .nth(2)
            .unwrap()
            .starts_with("Video\\tLoad\\nretry\t"),
        "{out}"
    );
}

#[test]
fn null_dimension_and_metric_are_empty_cells() {
    let mut body = r#gen::report(8, &[EVENTS, VERSION], &[ALL, DEVICES], 2, false);
    body["data"][0]["dimensions"][0] = json!({"name": null});
    body["data"][0]["dimensions"][1] = json!({"name": null, "id": "2.4.0"});
    body["data"][0]["metrics"][1] = Value::Null;
    let (out, _) = run(
        &body,
        &[
            "report",
            "-m",
            "ym:ce:allEvents,ym:ce:devices",
            "-d",
            "ym:ce:eventLabel,ym:ce:appVersionDetails",
        ],
    );
    let row: Vec<&str> = out.lines().nth(1).unwrap().split('\t').collect();
    assert_eq!(row[0], "");
    assert_eq!(row[1], "2.4.0");
    assert_eq!(row[3], "");
    assert!(!out.contains("null"), "{out}");
}

#[test]
fn raw_prints_body_after_shape_check() {
    let body = r#gen::report(9, &[EVENTS], &[ALL], 2, true);
    let (out, _) = run(&body, &["report", "-m", ALL, "-d", EVENTS, "--raw"]);
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap(), body);

    let mut bad = body.clone();
    bad["data"][0]["metrics"] = json!([1, 2]);
    let home = TempDir::new().unwrap();
    for extra in [&[][..], &["--raw"]] {
        let fake = Fake::start(vec![Reply::json(200, &bad)]);
        let output = cli(&fake.url(), &home)
            .args(["report", "--app", "1234567", "-m", ALL, "-d", EVENTS])
            .args(extra)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(7));
        assert!(output.stdout.is_empty());
        assert!(text(&output.stderr).contains("error: network: unexpected response"));
    }
}

const P1: &str = "ym:ce:paramsLevel1";

#[test]
fn drill_sends_parent_id() {
    let root = r#gen::drilldown(10, &[EVENTS, P1], &[ALL], 0, 3, false);
    let (out, fake) = run(
        &root,
        &[
            "drill",
            "-m",
            ALL,
            "-d",
            "ym:ce:eventLabel,ym:ce:paramsLevel1",
        ],
    );
    assert_eq!(fake.requests()[0].path, "/stat/v1/data/drilldown");
    assert_eq!(
        query_of(&fake),
        pairs(&[
            ("ids", "1234567"),
            ("metrics", ALL),
            ("dimensions", "ym:ce:eventLabel,ym:ce:paramsLevel1"),
            ("date1", "7daysAgo"),
            ("date2", "yesterday"),
            ("limit", "100"),
        ])
    );
    assert!(
        out.starts_with("eventLabel\tid\tallEvents\nPurchase_\tPurchase_\t"),
        "{out}"
    );

    let level = r#gen::drilldown(10, &[EVENTS, P1], &[ALL], 1, 2, false);
    let parent = r#"["Purchase_"]"#;
    let (_, fake) = run(
        &level,
        &[
            "drill",
            "-m",
            ALL,
            "-d",
            "ym:ce:eventLabel,ym:ce:paramsLevel1",
            "--parent-id",
            parent,
        ],
    );
    let query = query_of(&fake);
    assert!(
        query.contains(&("parent_id".into(), parent.into())),
        "{query:?}"
    );
}

#[test]
fn drill_table_has_id_column() {
    let mut body = r#gen::drilldown(11, &[EVENTS, P1], &[ALL, DEVICES], 1, 3, true);
    // Live, free-text dimensions carry no `id`; the API then takes `name` in `parent_id`.
    assert_eq!(
        body["data"][0]["dimension"],
        json!({"name": "value_a", "comment": null})
    );
    body["data"][1]["dimension"] = json!({"id": "b-id", "name": "value_b"});
    body["data"][2]["dimension"] = json!({"id": null, "name": null});
    body["total_rows"] = json!(40);
    let (out, _) = run(
        &body,
        &[
            "drill",
            "-m",
            "ym:ce:allEvents,ym:ce:devices",
            "-d",
            "ym:ce:eventLabel,ym:ce:paramsLevel1",
            "--parent-id",
            r#"["Video_Load"]"#,
            "--limit",
            "3",
        ],
    );
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], "paramsLevel1\tid\tallEvents\tdevices");
    assert!(lines[1].starts_with("value_a\tvalue_a\t"), "{out}");
    assert!(lines[2].starts_with("value_b\tb-id\t"), "{out}");
    assert!(lines[3].starts_with("\t\t"), "{out}");
    assert!(
        footer(&out).contains(
            "| rows 1–3 of 40 — add --offset/--limit | period 2026-12-09..2026-12-15 | SAMPLED share 0.1 — add --accuracy full"
        ),
        "{out}"
    );
}

#[test]
fn drill_bad_parent_id_exit_2() {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![]);
    for (dims, parent) in [
        ("ym:ce:eventLabel,ym:ce:paramsLevel1", "Purchase_"),
        (
            "ym:ce:eventLabel,ym:ce:paramsLevel1",
            r#"{"id":"Purchase_"}"#,
        ),
        (
            "ym:ce:eventLabel,ym:ce:paramsLevel1",
            r#"["Purchase_", "a"]"#,
        ),
        ("ym:ce:eventLabel", r#"["Purchase_"]"#),
    ] {
        cli(&fake.url(), &home)
            .args(["drill", "--app", "1234567", "-m", ALL, "-d", dims])
            .args(["--parent-id", parent])
            .assert()
            .code(2)
            .stderr(predicates::str::contains("hint: appmetrica-cli-rs drill"));
    }
    assert!(fake.requests().is_empty());
}

#[test]
fn reporting_help_ends_with_examples() {
    let home = TempDir::new().unwrap();
    for command in ["report", "series", "drill"] {
        let output = cli("http://127.0.0.1:9", &home)
            .args([command, "--help"])
            .output()
            .unwrap();
        let help = text(&output.stdout);
        let examples = help.split("Examples:\n").nth(1).expect(&help);
        let lines: Vec<&str> = examples.lines().filter(|l| !l.is_empty()).collect();
        assert!((1..=2).contains(&lines.len()), "{help}");
        for line in lines {
            assert!(line.starts_with("  appmetrica-cli-rs "), "{line}");
            assert!(line.contains("--app 1234567"), "{line}");
        }
    }
    let help = text(
        &cli("http://127.0.0.1:9", &home)
            .arg("--help")
            .output()
            .unwrap()
            .stdout,
    );
    assert!(
        help.contains("(sampling and truncation warnings stay)"),
        "{help}"
    );
}

/// Exit 7 with empty stdout, in table and `--raw` modes.
fn assert_unexpected(body: &Value, args: &[&str]) {
    let home = TempDir::new().unwrap();
    for extra in [&[][..], &["--raw"]] {
        let fake = Fake::start(vec![Reply::json(200, body)]);
        let output = cli(&fake.url(), &home)
            .args(["--app", "1234567"])
            .args(args)
            .args(extra)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(7), "{args:?} {extra:?}");
        assert!(output.stdout.is_empty());
        assert!(text(&output.stderr).contains("error: network: unexpected response"));
    }
}

#[test]
fn partial_page_without_total_still_warns() {
    let mut body = r#gen::report(12, &[EVENTS], &[ALL], 1, false);
    body.as_object_mut().unwrap().remove("total_rows");
    let warning = "rows 2–2 of ? — add --offset/--limit";
    let args = ["report", "-m", ALL, "-d", EVENTS, "--offset", "2", "-q"];
    let (out, _) = run(&body, &args);
    assert_eq!(footer(&out), format!("# {warning}"));
    let (out, _) = run(&body, &[&args[..], &["--json"]].concat());
    assert_eq!(json_footer(&out), json!([warning]));

    // A full page with no total may be cut too.
    let (out, _) = run(
        &body,
        &["report", "-m", ALL, "-d", EVENTS, "--limit", "1", "-q"],
    );
    assert_eq!(footer(&out), "# rows 1–1 of ? — add --offset/--limit");

    let mut drill = r#gen::drilldown(12, &[EVENTS, P1], &[ALL], 0, 1, false);
    drill.as_object_mut().unwrap().remove("total_rows");
    let args = [
        "drill",
        "-m",
        ALL,
        "-d",
        "ym:ce:eventLabel,ym:ce:paramsLevel1",
        "--offset",
        "2",
        "-q",
    ];
    let (out, _) = run(&drill, &args);
    assert_eq!(footer(&out), format!("# {warning}"));
    let (out, _) = run(&drill, &[&args[..], &["--json"]].concat());
    assert_eq!(json_footer(&out), json!([warning]));
}

#[test]
fn wrong_metric_shapes_exit_7() {
    let args = ["report", "-m", ALL, "-d", EVENTS];
    let body = r#gen::report(13, &[EVENTS], &[ALL], 2, false);

    let mut nested = body.clone();
    nested["data"][0]["metrics"] = json!([[1, 2]]);
    assert_unexpected(&nested, &args);
    let mut text_value = body.clone();
    text_value["data"][1]["metrics"] = json!(["12"]);
    assert_unexpected(&text_value, &args);
    let mut totals = body.clone();
    totals["totals"] = json!([1, 2]);
    assert_unexpected(&totals, &args);
    let mut totals_text = body.clone();
    totals_text["totals"] = json!("12");
    assert_unexpected(&totals_text, &args);

    let mut drill = r#gen::drilldown(13, &[EVENTS, P1], &[ALL], 0, 2, false);
    drill["data"][0]["metrics"] = json!([{"v": 1}]);
    assert_unexpected(
        &drill,
        &[
            "drill",
            "-m",
            ALL,
            "-d",
            "ym:ce:eventLabel,ym:ce:paramsLevel1",
        ],
    );

    // Empty results stay fine.
    let empty = r#gen::report(13, &[EVENTS], &[ALL], 0, false);
    assert_eq!(empty["totals"], json!([]));
    let (out, _) = run(&empty, &args);
    assert_eq!(
        out,
        "eventLabel\tallEvents\n# rows 0 of 0 | period 2026-12-09..2026-12-15 | accuracy full\n"
    );
}

/// `json_shape` without `path:null` entries for paths that also have a non-null type (values
/// that happen to be null in one body but not in another).
fn shape(v: &Value) -> std::collections::BTreeSet<String> {
    let all = r#gen::json_shape(v);
    all.iter()
        .filter(|entry| {
            let Some(path) = entry.strip_suffix(":null") else {
                return true;
            };
            !all.iter().any(|other| {
                other != *entry && other.rsplit_once(':').is_some_and(|(p, _)| p == path)
            })
        })
        .cloned()
        .collect()
}

fn strings(v: &Value) -> Vec<&str> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap())
        .collect()
}

/// Real bodies saved by hand under `$APPMETRICA_SAMPLES_DIR/reporting/*.json` (never committed)
/// have the same field paths and types as the generated ones for the same query.
#[test]
fn generated_report_matches_local_sample_shape() {
    let Some(dir) = std::env::var_os("APPMETRICA_SAMPLES_DIR") else {
        eprintln!("skipped: APPMETRICA_SAMPLES_DIR is not set");
        return;
    };
    let dir = std::path::Path::new(&dir).join("reporting");
    let mut seen = std::collections::BTreeSet::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let real: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let dims = strings(&real["query"]["dimensions"]);
        let metrics = strings(&real["query"]["metrics"]);
        let rows = real["data"].as_array().unwrap().len();
        let sampled = real["sampled"] == json!(true);
        let (kind, generated) = if let Some(intervals) = real["time_intervals"].as_array() {
            let labels: Vec<String> = intervals
                .iter()
                .map(|pair| {
                    let start = pair[0].as_str().unwrap();
                    start
                        .get(..16)
                        .map_or(start.to_string(), |s| s[..13].to_string() + ":00")
                })
                .collect();
            let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
            let group = real["query"]["group"].as_str().unwrap();
            (
                "bytime",
                r#gen::bytime(1, &dims, &metrics, rows, group, &labels, true),
            )
        } else if real["data"][0].get("dimension").is_some() {
            (
                "drilldown",
                r#gen::drilldown(1, &dims, &metrics, 0, rows, sampled),
            )
        } else {
            ("data", r#gen::report(1, &dims, &metrics, rows, sampled))
        };
        let (real_shape, generated_shape) = (shape(&real), shape(&generated));
        let missing: Vec<_> = real_shape.difference(&generated_shape).collect();
        let extra: Vec<_> = generated_shape.difference(&real_shape).collect();
        assert!(
            missing.is_empty() && extra.is_empty(),
            "{}: generated {kind} lacks {missing:?}, has extra {extra:?}",
            path.display()
        );
        seen.insert(kind);
    }
    assert_eq!(
        seen.len(),
        3,
        "samples for data, bytime and drilldown: {seen:?}"
    );
}
