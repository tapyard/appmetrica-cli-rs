mod support;

use serde_json::{Value, json};
use support::r#gen;
use support::{Fake, Reply, cli, text};
use tempfile::TempDir;

const EVENTS: &str = "ym:ce:eventLabel";
const OS: &str = "ym:ce:operatingSystemInfo";
const TWO_DIMS: &str = "ym:ce:eventLabel,ym:ce:operatingSystemInfo";
const ALL: &str = "ym:ce:allEvents";
const USERS: &str = "ym:ce:users";
const DAYS: [&str; 3] = ["2026-12-09", "2026-12-10", "2026-12-11"];

fn output(body: &Value, args: &[&str]) -> (std::process::Output, Fake) {
    let home = TempDir::new().unwrap();
    let fake = Fake::start(vec![Reply::json(200, body)]);
    let out = cli(&fake.url(), &home)
        .args(["series", "--app", "1234567"])
        .args(args)
        .output()
        .unwrap();
    (out, fake)
}

fn run(body: &Value, args: &[&str]) -> (String, Fake) {
    let (out, fake) = output(body, args);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    (text(&out.stdout), fake)
}

fn num(v: &Value) -> String {
    v.as_f64().map_or_else(String::new, |f| f.to_string())
}

/// Name of series `s` as a wide column: dimension names joined with ` / `.
fn series_name(body: &Value, s: usize) -> String {
    body["data"][s]["dimensions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["name"].as_str().unwrap_or(""))
        .collect::<Vec<_>>()
        .join(" / ")
}

fn footer(out: &str) -> &str {
    out.lines().find(|l| l.starts_with("# ")).unwrap_or("")
}

#[test]
fn series_sends_exact_query() {
    let body = r#gen::bytime(1, &[], &[ALL], 1, "day", &DAYS, false);
    let (_, fake) = run(&body, &["-m", ALL]);
    let reqs = fake.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].path, "/stat/v1/data/bytime");
    let expected: Vec<(String, String)> = [
        ("ids", "1234567"),
        ("metrics", ALL),
        ("date1", "7daysAgo"),
        ("date2", "yesterday"),
        ("group", "day"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    assert_eq!(reqs[0].query, expected);

    let filter = "ym:ce:eventLabel=.('Ad_Impression','Ad_Loaded')";
    let two = r#gen::bytime(1, &[EVENTS, OS], &[ALL], 2, "week", &DAYS[..1], false);
    let (_, fake) = run(
        &two,
        &[
            "-m",
            ALL,
            "-d",
            TWO_DIMS,
            "-f",
            filter,
            "--group",
            "week",
            "--top",
            "6",
            "--accuracy",
            "full",
        ],
    );
    let query = &fake.requests()[0].query;
    let keys: Vec<&str> = query.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(
        keys,
        [
            "ids",
            "metrics",
            "dimensions",
            "filters",
            "date1",
            "date2",
            "accuracy",
            "group",
            "top_keys"
        ]
    );
    assert!(query.contains(&("group".into(), "week".into())));
    assert!(query.contains(&("top_keys".into(), "6".into())));
    assert!(query.contains(&("filters".into(), filter.into())));

    let home = TempDir::new().unwrap();
    for flag in [
        ["--limit", "5"],
        ["--offset", "2"],
        ["--sort", "ym:ce:users"],
    ] {
        cli("http://127.0.0.1:9", &home)
            .args(["series", "--app", "1234567", "-m", ALL])
            .args(flag)
            .assert()
            .code(2);
    }
}

#[test]
fn series_one_metric_wide() {
    let body = r#gen::bytime(2, &[EVENTS, OS], &[ALL], 3, "day", &DAYS, false);
    let (out, _) = run(&body, &["-m", ALL, "-d", TWO_DIMS]);
    let lines: Vec<&str> = out.lines().collect();
    let header: Vec<String> = (0..3).map(|s| series_name(&body, s)).collect();
    assert_eq!(lines[0], format!("date\t{}", header.join("\t")));
    assert!(header[0].starts_with("Purchase_ / "), "{}", header[0]);
    for (t, day) in DAYS.iter().enumerate() {
        let values: Vec<String> = (0..3)
            .map(|s| num(&body["data"][s]["metrics"][0][t]))
            .collect();
        assert_eq!(lines[t + 1], format!("{day}\t{}", values.join("\t")));
    }
    assert_eq!(
        lines[4],
        "# series 3 of 3 | period 2026-12-09..2026-12-11 | accuracy full"
    );
    assert_eq!(lines.len(), 5);
}

#[test]
fn series_no_dimensions_column_is_metric() {
    let body = r#gen::bytime(3, &[], &[USERS], 1, "day", &DAYS, false);
    let (out, _) = run(&body, &["-m", USERS]);
    assert!(out.starts_with("date\tusers\n2026-12-09\t"), "{out}");
}

#[test]
fn series_many_metrics_long() {
    let body = r#gen::bytime(4, &[EVENTS, OS], &[ALL, USERS], 2, "day", &DAYS, false);
    let (out, _) = run(
        &body,
        &["-m", "ym:ce:allEvents,ym:ce:users", "-d", TWO_DIMS],
    );
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines[0],
        "date\teventLabel\toperatingSystemInfo\tmetric\tvalue"
    );
    assert_eq!(lines.len(), 1 + 3 * 2 * 2 + 1, "{out}");
    let mut expected = Vec::new();
    for (t, day) in DAYS.iter().enumerate() {
        for s in 0..2 {
            let dims = &body["data"][s]["dimensions"];
            for (m, metric) in ["allEvents", "users"].iter().enumerate() {
                expected.push(format!(
                    "{day}\t{}\t{}\t{metric}\t{}",
                    dims[0]["name"].as_str().unwrap(),
                    dims[1]["name"].as_str().unwrap(),
                    num(&body["data"][s]["metrics"][m][t])
                ));
            }
        }
    }
    assert_eq!(lines[1..13], expected[..]);
}

#[test]
fn series_null_dimension_empty_cell() {
    let mut body = r#gen::bytime(5, &[EVENTS, OS], &[ALL, USERS], 2, "day", &DAYS, false);
    body["data"][1]["dimensions"][1] = json!({"name": null});
    body["data"][1]["metrics"][0][0] = Value::Null;

    let (out, _) = run(
        &body,
        &["-m", "ym:ce:allEvents,ym:ce:users", "-d", TWO_DIMS],
    );
    let row = out.lines().nth(3).unwrap();
    let event = body["data"][1]["dimensions"][0]["name"].as_str().unwrap();
    assert_eq!(row, format!("2026-12-09\t{event}\t\tallEvents\t"));
    assert!(!out.contains("null"), "{out}");

    let mut wide = r#gen::bytime(5, &[EVENTS, OS], &[ALL], 2, "day", &DAYS, false);
    wide["data"][1]["dimensions"][1] = json!({"name": null});
    let (out, _) = run(&wide, &["-m", ALL, "-d", TWO_DIMS]);
    let header = out.lines().next().unwrap();
    let name = series_name(&wide, 1);
    assert!(name.ends_with(" / "), "{name}");
    assert!(header.ends_with(&format!("\t{name}")), "{header}");
    assert!(!out.contains("null"), "{out}");
}

#[test]
fn series_dates_from_query_when_no_intervals() {
    let body = r#gen::bytime(6, &[EVENTS], &[ALL], 1, "day", &DAYS, false);
    assert!(body.get("time_intervals").is_none());
    let (out, _) = run(&body, &["-m", ALL, "-d", EVENTS]);
    let dates: Vec<&str> = out
        .lines()
        .skip(1)
        .take(3)
        .map(|l| l.split('\t').next().unwrap())
        .collect();
    assert_eq!(dates, DAYS);

    let weeks = ["2026-12-09", "2026-12-14", "2026-12-21"];
    let mut body = r#gen::bytime(6, &[EVENTS], &[ALL], 1, "week", &weeks, false);
    body["query"]["date2"] = json!("2026-12-23");
    let (out, _) = run(&body, &["-m", ALL, "-d", EVENTS, "--group", "week"]);
    let dates: Vec<&str> = out
        .lines()
        .skip(1)
        .take(3)
        .map(|l| l.split('\t').next().unwrap())
        .collect();
    assert_eq!(dates, weeks);

    let months = ["2026-11-20", "2026-12-01", "2027-01-01"];
    let mut body = r#gen::bytime(6, &[EVENTS], &[ALL], 1, "month", &months, false);
    body["query"]["date2"] = json!("2027-01-05");
    let (out, _) = run(&body, &["-m", ALL, "-d", EVENTS, "--group", "month"]);
    let dates: Vec<&str> = out
        .lines()
        .skip(1)
        .take(3)
        .map(|l| l.split('\t').next().unwrap())
        .collect();
    assert_eq!(dates, months);
}

#[test]
fn series_hour_labels() {
    let hours: Vec<String> = (0..48)
        .map(|h| format!("2026-12-{} {:02}:00", 10 + h / 24, h % 24))
        .collect();
    let hours: Vec<&str> = hours.iter().map(String::as_str).collect();
    for intervals in [false, true] {
        let body = r#gen::bytime(7, &[], &[ALL], 1, "hour", &hours, intervals);
        let (out, _) = run(&body, &["-m", ALL, "--group", "hour"]);
        let dates: Vec<&str> = out
            .lines()
            .skip(1)
            .take(48)
            .map(|l| l.split('\t').next().unwrap())
            .collect();
        assert_eq!(dates, hours, "time_intervals: {intervals}");
    }
}

#[test]
fn series_dates_from_time_intervals() {
    // Intervals win over the query dates.
    let mut body = r#gen::bytime(8, &[EVENTS], &[ALL], 1, "day", &DAYS, true);
    body["query"]["date1"] = json!("2026-01-01");
    let (out, _) = run(&body, &["-m", ALL, "-d", EVENTS]);
    let dates: Vec<&str> = out
        .lines()
        .skip(1)
        .take(3)
        .map(|l| l.split('\t').next().unwrap())
        .collect();
    assert_eq!(dates, DAYS);
}

#[test]
fn series_truncation_survives_quiet() {
    for metrics in [ALL, "ym:ce:allEvents,ym:ce:users"] {
        let n = metrics.split(',').count();
        let ids: Vec<&str> = metrics.split(',').collect();
        let mut body = r#gen::bytime(9, &[EVENTS, OS], &ids, 2, "day", &DAYS, false);
        body["total_rows"] = json!(5);
        body["sampled"] = json!(true);
        body["sample_share"] = json!(0.25);
        body["data"][0]["dimensions"][1] = json!({"name": null});

        let (out, _) = run(&body, &["-m", metrics, "-d", TWO_DIMS, "--top", "2"]);
        assert_eq!(
            footer(&out),
            "# series 2 of 5 — add --top | period 2026-12-09..2026-12-11 | SAMPLED share 0.25 — add --accuracy full"
        );
        let rows = if n == 1 { 3 } else { 3 * 2 * n };
        assert_eq!(out.lines().count(), rows + 2, "{out}");

        let (out, _) = run(&body, &["-m", metrics, "-d", TWO_DIMS, "-q"]);
        assert_eq!(
            footer(&out),
            "# series 2 of 5 — add --top | SAMPLED share 0.25 — add --accuracy full"
        );

        let (out, _) = run(&body, &["-m", metrics, "-d", TWO_DIMS, "-q", "--json"]);
        let doc: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            doc["meta"]["footer"],
            json!([
                "series 2 of 5 — add --top",
                "SAMPLED share 0.25 — add --accuracy full"
            ])
        );
        assert_eq!(doc["totals"], Value::Null);
    }
}

#[test]
fn series_ragged_arrays_exit_7() {
    let base = r#gen::bytime(10, &[EVENTS], &[ALL, USERS], 2, "day", &DAYS, false);
    let mut ragged = base.clone();
    ragged["data"][1]["metrics"][1] = json!([1, 2]);
    let mut short_axis = base.clone();
    short_axis["query"]["date2"] = json!("2026-12-10");
    let mut intervals = r#gen::bytime(10, &[EVENTS], &[ALL, USERS], 2, "day", &DAYS, true);
    intervals["time_intervals"].as_array_mut().unwrap().pop();
    let mut metric_count = base.clone();
    metric_count["data"][0]["metrics"]
        .as_array_mut()
        .unwrap()
        .pop();
    for body in [ragged, short_axis, intervals, metric_count] {
        for raw in [false, true] {
            let mut args = vec!["-m", "ym:ce:allEvents,ym:ce:users", "-d", EVENTS];
            if raw {
                args.push("--raw");
            }
            let (out, _) = output(&body, &args);
            assert_eq!(out.status.code(), Some(7), "{}", text(&out.stderr));
            assert!(out.stdout.is_empty());
            assert!(text(&out.stderr).contains("error: network: unexpected response"));
        }
    }
}

/// Exit 7 with empty stdout, in table and `--raw` modes.
fn assert_unexpected(body: &Value, args: &[&str]) {
    for raw in [false, true] {
        let mut args = args.to_vec();
        if raw {
            args.push("--raw");
        }
        let (out, _) = output(body, &args);
        assert_eq!(
            out.status.code(),
            Some(7),
            "{args:?}: {}",
            text(&out.stderr)
        );
        assert!(out.stdout.is_empty());
        assert!(text(&out.stderr).contains("error: network: unexpected response"));
    }
}

#[test]
fn series_extreme_or_odd_dates_exit_7() {
    for date in ["+262142-12-31", "2026-1-9", "2026-12-09 00:00:00"] {
        let mut body = r#gen::bytime(11, &[], &[ALL], 0, "day", &DAYS, false);
        body["query"]["date1"] = json!(date);
        body["query"]["date2"] = json!(date);
        assert_unexpected(&body, &["-m", ALL]);
    }
    // A huge range is not expanded beyond the data's length.
    let mut body = r#gen::bytime(11, &[], &[ALL], 1, "hour", &["2026-12-09 00:00"], false);
    body["query"]["date1"] = json!("0001-01-01");
    body["query"]["date2"] = json!("9999-12-31");
    assert_unexpected(&body, &["-m", ALL, "--group", "hour"]);
}

#[test]
fn series_malformed_interval_pair_exit_7() {
    let mut body = r#gen::bytime(12, &[], &[ALL], 1, "day", &DAYS[..2], true);
    body["time_intervals"][0] = json!(["2026-12-09"]);
    assert_unexpected(&body, &["-m", ALL]);
}

#[test]
fn series_malformed_interval_hour_exit_7() {
    let hours = ["2026-12-09 07:00", "2026-12-09 08:00"];
    for bad in [
        "2026-12-09 99:00:00",
        "2026-12-09 ab:00:00",
        "2026-12-09",
        "2026-12-09 123:00:00",
        "2026-12-09 024:00:00",
    ] {
        let mut body = r#gen::bytime(13, &[], &[ALL], 1, "hour", &hours, true);
        body["time_intervals"][1] = json!([bad, "2026-12-09 08:59:59"]);
        assert_unexpected(&body, &["-m", ALL, "--group", "hour"]);
    }
}

#[test]
fn series_wrong_metric_shapes_exit_7() {
    let mut body = r#gen::bytime(14, &[], &[ALL], 1, "day", &DAYS[..1], false);
    body["data"][0]["metrics"] = json!([[[1, 2]]]);
    assert_unexpected(&body, &["-m", ALL]);
    body["data"][0]["metrics"] = json!([["5"]]);
    assert_unexpected(&body, &["-m", ALL]);

    // No series at all is a valid result.
    let empty = r#gen::bytime(14, &[EVENTS], &[ALL], 0, "day", &DAYS, false);
    let (out, _) = run(&empty, &["-m", ALL, "-d", EVENTS]);
    assert!(out.starts_with("date\n2026-12-09\n"), "{out}");
}

#[test]
fn series_rounded_count() {
    for metrics in [ALL, "ym:ce:allEvents,ym:ce:users"] {
        let ids: Vec<&str> = metrics.split(',').collect();
        let mut body = r#gen::bytime(15, &[EVENTS], &ids, 1, "day", &DAYS, false);
        body["total_rows"] = json!(5000);
        body["total_rows_rounded"] = json!(true);
        let warning = "series 1 of ~5000 — add --top";
        let (out, _) = run(&body, &["-m", metrics, "-d", EVENTS]);
        assert!(
            footer(&out).starts_with(&format!("# {warning} | ")),
            "{out}"
        );
        let (out, _) = run(&body, &["-m", metrics, "-d", EVENTS, "-q", "--json"]);
        let doc: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(doc["meta"]["footer"], json!([warning]));
    }
}
