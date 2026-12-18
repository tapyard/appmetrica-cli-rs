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
    let body = r#gen::bytime(1, &[], &[ALL], 1, "day", &DAYS, true);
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
    let two = r#gen::bytime(1, &[EVENTS, OS], &[ALL], 2, "week", &DAYS[..1], true);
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
    let body = r#gen::bytime(2, &[EVENTS, OS], &[ALL], 3, "day", &DAYS, true);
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
        "# series 3 | period 2026-12-09..2026-12-11 | accuracy full"
    );
    assert_eq!(lines.len(), 5);
}

#[test]
fn series_no_dimensions_column_is_metric() {
    let body = r#gen::bytime(3, &[], &[USERS], 1, "day", &DAYS, true);
    let (out, _) = run(&body, &["-m", USERS]);
    assert!(out.starts_with("date\tusers\n2026-12-09\t"), "{out}");
}

#[test]
fn series_many_metrics_long() {
    let body = r#gen::bytime(4, &[EVENTS, OS], &[ALL, USERS], 2, "day", &DAYS, true);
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
    let mut body = r#gen::bytime(5, &[EVENTS, OS], &[ALL, USERS], 2, "day", &DAYS, true);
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

    let mut wide = r#gen::bytime(5, &[EVENTS, OS], &[ALL], 2, "day", &DAYS, true);
    wide["data"][1]["dimensions"][1] = json!({"name": null});
    let (out, _) = run(&wide, &["-m", ALL, "-d", TWO_DIMS]);
    let header = out.lines().next().unwrap();
    let name = series_name(&wide, 1);
    assert!(name.ends_with(" / "), "{name}");
    assert!(header.ends_with(&format!("\t{name}")), "{header}");
    assert!(!out.contains("null"), "{out}");
}

#[test]
fn series_week_and_month_labels_from_intervals() {
    // A partial first week/month starts at date1; later ones at Monday / the 1st.
    for (group, starts) in [
        ("week", ["2026-12-09", "2026-12-14", "2026-12-21"]),
        ("month", ["2026-11-20", "2026-12-01", "2027-01-01"]),
    ] {
        let body = r#gen::bytime(6, &[EVENTS], &[ALL], 1, group, &starts, true);
        let (out, _) = run(&body, &["-m", ALL, "-d", EVENTS, "--group", group]);
        let dates: Vec<&str> = out
            .lines()
            .skip(1)
            .take(3)
            .map(|l| l.split('\t').next().unwrap())
            .collect();
        assert_eq!(dates, starts, "{group}");
    }
}

#[test]
fn series_hour_labels() {
    let hours: Vec<String> = (0..48)
        .map(|h| format!("2026-12-{} {:02}:00", 10 + h / 24, h % 24))
        .collect();
    let hours: Vec<&str> = hours.iter().map(String::as_str).collect();
    let body = r#gen::bytime(7, &[], &[ALL], 1, "hour", &hours, true);
    assert_eq!(
        body["time_intervals"][1],
        json!(["2026-12-10 01:00:00", "2026-12-10 01:59:59"])
    );
    let (out, _) = run(&body, &["-m", ALL, "--group", "hour"]);
    let dates: Vec<&str> = out
        .lines()
        .skip(1)
        .take(48)
        .map(|l| l.split('\t').next().unwrap())
        .collect();
    assert_eq!(dates, hours);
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
fn series_footer_counts_series_not_intervals() {
    // Live, bytime's `total_rows` counts time intervals: 1 series over 24 hours says 24.
    let hours: Vec<String> = (0..24).map(|h| format!("2026-12-10 {h:02}:00")).collect();
    let hours: Vec<&str> = hours.iter().map(String::as_str).collect();
    for metrics in [ALL, "ym:ce:allEvents,ym:ce:users"] {
        let ids: Vec<&str> = metrics.split(',').collect();
        let mut body = r#gen::bytime(9, &[EVENTS, OS], &ids, 1, "hour", &hours, true);
        assert_eq!(body["total_rows"], json!(24));
        body["total_rows_rounded"] = json!(true);
        let args = ["-m", metrics, "-d", TWO_DIMS, "--group", "hour"];
        let (out, _) = run(&body, &args);
        assert_eq!(
            footer(&out),
            "# series 1 | period 2026-12-10..2026-12-10 | accuracy full"
        );

        body["sampled"] = json!(true);
        body["sample_share"] = json!(0.25);
        body["data"][0]["dimensions"][1] = json!({"name": null});
        let (out, _) = run(&body, &[&args[..], &["-q"]].concat());
        assert_eq!(footer(&out), "# SAMPLED share 0.25 — add --accuracy full");
        let (out, _) = run(&body, &[&args[..], &["-q", "--json"]].concat());
        let doc: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            doc["meta"]["footer"],
            json!(["SAMPLED share 0.25 — add --accuracy full"])
        );
        assert_eq!(doc["totals"], Value::Null);
    }
}

#[test]
fn series_ragged_arrays_exit_7() {
    let base = r#gen::bytime(10, &[EVENTS], &[ALL, USERS], 2, "day", &DAYS, true);
    let mut ragged = base.clone();
    ragged["data"][1]["metrics"][1] = json!([1, 2]);
    let mut short_axis = base.clone();
    short_axis["time_intervals"].as_array_mut().unwrap().pop();
    let mut intervals = base.clone();
    intervals["time_intervals"]
        .as_array_mut()
        .unwrap()
        .push(json!(["2026-12-12", "2026-12-12"]));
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
fn series_without_or_with_odd_intervals_exit_7() {
    let missing = r#gen::bytime(11, &[], &[ALL], 1, "day", &DAYS, false);
    assert!(missing.get("time_intervals").is_none());
    assert_unexpected(&missing, &["-m", ALL]);
    for date in ["+262142-12-31", "2026-1-9", "7daysAgo"] {
        let mut body = r#gen::bytime(11, &[], &[ALL], 0, "day", &DAYS, true);
        body["time_intervals"][1] = json!([date, date]);
        assert_unexpected(&body, &["-m", ALL]);
    }
}

#[test]
fn series_malformed_interval_pair_exit_7() {
    let mut body = r#gen::bytime(12, &[], &[ALL], 1, "day", &DAYS[..2], true);
    body["time_intervals"][0] = json!(["2026-12-09"]);
    assert_unexpected(&body, &["-m", ALL]);
    // A day start is exactly `YYYY-MM-DD`.
    for bad in ["2026-12-099", "2026-12-09 00:00:00"] {
        let mut body = r#gen::bytime(12, &[], &[ALL], 1, "day", &DAYS[..2], true);
        body["time_intervals"][0] = json!([bad, "2026-12-09"]);
        assert_unexpected(&body, &["-m", ALL]);
    }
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
        "2026-12-09 12:1:3",
        "2026-12-09 12:34:56",
        "2026-12-09 08:00",
    ] {
        let mut body = r#gen::bytime(13, &[], &[ALL], 1, "hour", &hours, true);
        body["time_intervals"][1] = json!([bad, "2026-12-09 08:59:59"]);
        assert_unexpected(&body, &["-m", ALL, "--group", "hour"]);
    }
}

#[test]
fn series_wrong_metric_shapes_exit_7() {
    let mut body = r#gen::bytime(14, &[], &[ALL], 1, "day", &DAYS[..1], true);
    body["data"][0]["metrics"] = json!([[[1, 2]]]);
    assert_unexpected(&body, &["-m", ALL]);
    body["data"][0]["metrics"] = json!([["5"]]);
    assert_unexpected(&body, &["-m", ALL]);

    // No series at all is a valid result.
    let empty = r#gen::bytime(14, &[EVENTS], &[ALL], 0, "day", &DAYS, true);
    let (out, _) = run(&empty, &["-m", ALL, "-d", EVENTS]);
    assert!(out.starts_with("date\n2026-12-09\n"), "{out}");
}

/// Live, bytime with two dimensions split by the first one only.
fn first_dimension_only(body: &mut Value) {
    for row in body["data"].as_array_mut().unwrap() {
        row["dimensions"].as_array_mut().unwrap().truncate(1);
    }
}

#[test]
fn series_split_by_first_dimension_only_warns() {
    let split = "split by eventLabel only: the API returned 1 of 2 dimensions";
    let mut wide = r#gen::bytime(16, &[EVENTS, OS], &[ALL], 2, "day", &DAYS, true);
    first_dimension_only(&mut wide);
    let (out, _) = run(&wide, &["-m", ALL, "-d", TWO_DIMS]);
    assert!(out.starts_with("date\tPurchase_\tVideo_Load\n"), "{out}");
    assert_eq!(
        footer(&out),
        format!("# series 2 | {split} | period 2026-12-09..2026-12-11 | accuracy full")
    );

    let mut long = r#gen::bytime(16, &[EVENTS, OS], &[ALL, USERS], 2, "day", &DAYS, true);
    first_dimension_only(&mut long);
    long["sampled"] = json!(true);
    long["sample_share"] = json!(0.5);
    let args = ["-m", "ym:ce:allEvents,ym:ce:users", "-d", TWO_DIMS];
    let (out, _) = run(&long, &args);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], "date\teventLabel\tmetric\tvalue");
    assert!(
        lines[1].starts_with("2026-12-09\tPurchase_\tallEvents\t"),
        "{out}"
    );
    assert_eq!(lines.len(), 1 + 3 * 2 * 2 + 1);
    let (out, _) = run(&long, &[&args[..], &["-q"]].concat());
    assert_eq!(
        footer(&out),
        format!("# {split} | SAMPLED share 0.5 — add --accuracy full")
    );
    let (out, _) = run(&long, &[&args[..], &["-q", "--json"]].concat());
    let doc: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        doc["meta"]["footer"],
        json!([split, "SAMPLED share 0.5 — add --accuracy full"])
    );

    // Mixed depths, or more dimensions than asked for, are not a known shape.
    let mut mixed = r#gen::bytime(16, &[EVENTS, OS], &[ALL], 2, "day", &DAYS, true);
    mixed["data"][1]["dimensions"]
        .as_array_mut()
        .unwrap()
        .truncate(1);
    assert_unexpected(&mixed, &["-m", ALL, "-d", TWO_DIMS]);
    let deeper = r#gen::bytime(16, &[EVENTS, OS], &[ALL], 2, "day", &DAYS, true);
    assert_unexpected(&deeper, &["-m", ALL, "-d", EVENTS]);
    let mut none = r#gen::bytime(16, &[EVENTS], &[ALL], 1, "day", &DAYS, true);
    none["data"][0]["dimensions"] = json!([]);
    assert_unexpected(&none, &["-m", ALL, "-d", EVENTS]);
}

#[test]
fn series_full_top_warns() {
    let cut = |n: u32| format!("series {n} — the top {n}, more may exist: add --top");
    let tail = "period 2026-12-09..2026-12-11 | accuracy full";
    let body = r#gen::bytime(17, &[EVENTS], &[ALL], 2, "day", &DAYS, true);
    let args = ["-m", ALL, "-d", EVENTS];

    let top2 = [&args[..], &["--top", "2"]].concat();
    let (out, _) = run(&body, &top2);
    assert_eq!(footer(&out), format!("# {} | {tail}", cut(2)));
    let (out, _) = run(&body, &[&top2[..], &["-q"]].concat());
    assert_eq!(footer(&out), format!("# {}", cut(2)));
    let (out, _) = run(&body, &[&top2[..], &["-q", "--json"]].concat());
    let doc: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(doc["meta"]["footer"], json!([cut(2)]));

    let (out, _) = run(&body, &[&args[..], &["--top", "3"]].concat());
    assert_eq!(footer(&out), format!("# series 2 | {tail}"));

    // Without --top the API returns at most 7 series.
    let seven = r#gen::bytime(17, &[EVENTS], &[ALL], 7, "day", &DAYS, true);
    let (out, _) = run(&seven, &args);
    assert_eq!(footer(&out), format!("# {} | {tail}", cut(7)));
    let six = r#gen::bytime(17, &[EVENTS], &[ALL], 6, "day", &DAYS, true);
    let (out, _) = run(&six, &args);
    assert_eq!(footer(&out), format!("# series 6 | {tail}"));

    // With a first-dimension-only split, both warnings stay under -q, in footer order.
    let mut split = r#gen::bytime(17, &[EVENTS, OS], &[ALL], 2, "day", &DAYS, true);
    first_dimension_only(&mut split);
    let (out, _) = run(&split, &["-m", ALL, "-d", TWO_DIMS, "--top", "2", "-q"]);
    assert_eq!(
        footer(&out),
        format!(
            "# {} | split by eventLabel only: the API returned 1 of 2 dimensions",
            cut(2)
        )
    );
}

#[test]
fn series_axis_must_match_exact_counts() {
    // An exact `total_rows` (intervals) longer than the axis: an interval is missing.
    let mut short = r#gen::bytime(18, &[EVENTS], &[ALL], 1, "day", &DAYS[..1], true);
    short["total_rows"] = json!(2);
    assert_unexpected(&short, &["-m", ALL, "-d", EVENTS]);
    // Per-interval totals longer than the axis.
    let mut totals = r#gen::bytime(18, &[EVENTS], &[ALL], 1, "day", &DAYS[..1], true);
    totals["totals"] = json!([[1, 2]]);
    assert_unexpected(&totals, &["-m", ALL, "-d", EVENTS]);
    // Uncollapsed totals that are not an array of arrays at all.
    for bad in [json!({"allEvents": [1]}), json!("1"), json!(1)] {
        let mut body = r#gen::bytime(18, &[EVENTS], &[ALL], 1, "day", &DAYS[..1], true);
        body["totals"] = bad;
        assert_unexpected(&body, &["-m", ALL, "-d", EVENTS]);
    }
    // A rounded count is not an interval count; collapsed totals are not per interval.
    let mut fine = r#gen::bytime(18, &[EVENTS], &[ALL], 1, "day", &DAYS[..1], true);
    fine["total_rows"] = json!(5000);
    fine["total_rows_rounded"] = json!(true);
    fine["totals"] = json!([[1, 2]]);
    fine["totals_collapsed"] = json!(true);
    run(&fine, &["-m", ALL, "-d", EVENTS]);
}

#[test]
fn series_contradictory_dimension_echo_exit_7() {
    for metrics in [ALL, "ym:ce:allEvents,ym:ce:users"] {
        let ids: Vec<&str> = metrics.split(',').collect();
        // The echo says the series are keyed by OS first; we asked for the event first.
        let mut reversed = r#gen::bytime(19, &[OS, EVENTS], &ids, 2, "day", &DAYS, true);
        first_dimension_only(&mut reversed);
        assert_unexpected(&reversed, &["-m", metrics, "-d", TWO_DIMS]);
        let mut full = r#gen::bytime(19, &[OS, EVENTS], &ids, 2, "day", &DAYS, true);
        full["query"]["dimensions"] = json!([OS, EVENTS]);
        assert_unexpected(&full, &["-m", metrics, "-d", TWO_DIMS]);
    }
    // Only the first-dimension fallback is known: two of three is not.
    let three = "ym:ce:eventLabel,ym:ce:operatingSystemInfo,ym:ce:appVersionDetails";
    let dims = [EVENTS, OS, "ym:ce:appVersionDetails"];
    let mut two_of_three = r#gen::bytime(19, &dims, &[ALL], 2, "day", &DAYS, true);
    for row in two_of_three["data"].as_array_mut().unwrap() {
        row["dimensions"].as_array_mut().unwrap().truncate(2);
    }
    assert_unexpected(&two_of_three, &["-m", ALL, "-d", three]);
    let mut one_of_three = r#gen::bytime(19, &dims, &[ALL], 2, "day", &DAYS, true);
    first_dimension_only(&mut one_of_three);
    let (out, _) = run(&one_of_three, &["-m", ALL, "-d", three]);
    assert!(
        footer(&out).contains("split by eventLabel only: the API returned 1 of 3 dimensions"),
        "{out}"
    );
}

#[test]
fn series_top_ceiling_and_no_dimensions() {
    let home = TempDir::new().unwrap();
    for top in ["0", "31", "100"] {
        cli("http://127.0.0.1:9", &home)
            .args(["series", "--app", "1234567", "-m", ALL, "--top", top])
            .assert()
            .code(2);
    }
    let body = r#gen::bytime(20, &[EVENTS], &[ALL], 30, "day", &DAYS, true);
    let (out, _) = run(&body, &["-m", ALL, "-d", EVENTS, "--top", "30", "-q"]);
    assert_eq!(
        footer(&out),
        "# series 30 — the top 30, more may exist: narrow the filter (30 is the most --top takes)"
    );
    // Without dimensions the one series is the whole aggregate.
    let total = r#gen::bytime(20, &[], &[ALL], 1, "day", &DAYS, true);
    let (out, _) = run(&total, &["-m", ALL, "--top", "1"]);
    assert_eq!(
        footer(&out),
        "# series 1 | period 2026-12-09..2026-12-11 | accuracy full"
    );
}
