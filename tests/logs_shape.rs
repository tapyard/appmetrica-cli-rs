//! Real-shape check: the generated Logs exports against small real samples kept outside the
//! repo. Skips (with a note) when `APPMETRICA_SAMPLES_DIR` is unset, or the directory or a
//! table's `logs/<table>.csv` is missing.

#[allow(unused_imports)]
mod support;

use std::collections::BTreeSet;
use std::path::PathBuf;

use support::r#gen;

const TABLES: [&str; 4] = ["events", "crashes", "sessions_starts", "installations"];
const LOGS_FIELDS: &str = include_str!("../data/logs-fields.tsv");

/// The kind of a CSV value, as far as the shape goes.
fn kind(v: &str) -> &'static str {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let is_datetime = v.len() == 19
        && v.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            10 => b == b' ',
            13 | 16 => b == b':',
            _ => b.is_ascii_digit(),
        });
    if v.is_empty() {
        "empty"
    } else if digits(v.strip_prefix('-').unwrap_or(v)) {
        "int"
    } else if is_datetime {
        "datetime"
    } else {
        "text"
    }
}

/// Header and the set of non-empty value kinds per column.
fn shape(csv: &[u8]) -> (Vec<String>, Vec<BTreeSet<&'static str>>) {
    let mut reader = csv::Reader::from_reader(csv);
    let header: Vec<String> = reader
        .headers()
        .unwrap()
        .iter()
        .map(str::to_string)
        .collect();
    let mut kinds = vec![BTreeSet::new(); header.len()];
    for record in reader.records() {
        for (i, v) in record.unwrap().iter().enumerate() {
            if let Some(set) = kinds.get_mut(i) {
                let k = kind(v);
                if k != "empty" {
                    set.insert(k);
                }
            }
        }
    }
    (header, kinds)
}

fn preset(table: &str) -> Vec<&'static str> {
    LOGS_FIELDS
        .lines()
        .map(|l| l.split('\t').collect::<Vec<_>>())
        .filter(|c| c[0] == table && c.get(4) == Some(&"1"))
        .map(|c| c[1])
        .collect()
}

#[test]
fn generated_logs_match_local_sample_columns() {
    let Some(dir) = std::env::var_os("APPMETRICA_SAMPLES_DIR").map(PathBuf::from) else {
        eprintln!("skipped: APPMETRICA_SAMPLES_DIR is not set");
        return;
    };
    if !dir.join("logs").is_dir() {
        eprintln!("skipped: no {}", dir.join("logs").display());
        return;
    }
    for table in TABLES {
        let path = dir.join("logs").join(format!("{table}.csv"));
        let Ok(real) = std::fs::read(&path) else {
            eprintln!("skipped: no {}", path.display());
            continue;
        };
        let (header, real_kinds) = shape(&real);
        // The samples were exported with `--fields default`: the same column set as the preset.
        let fields = preset(table);
        let real_set: BTreeSet<&str> = header.iter().map(String::as_str).collect();
        assert_eq!(
            real_set,
            fields.iter().copied().collect(),
            "{table}: columns"
        );
        let (gen_header, gen_kinds) = shape(&r#gen::logs_csv(11, table, &fields, 60));
        assert_eq!(gen_header, fields, "{table}: generated header");
        for (i, column) in header.iter().enumerate() {
            let real = &real_kinds[i];
            if real.is_empty() {
                continue; // always empty in the sample: nothing to compare
            }
            let generated = &gen_kinds[gen_header.iter().position(|h| h == column).unwrap()];
            assert!(
                generated.is_subset(real),
                "{table}.{column}: generated {generated:?}, real {real:?}"
            );
        }
    }
}
