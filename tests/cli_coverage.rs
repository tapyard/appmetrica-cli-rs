use std::process::Command;

/// The README "API coverage" table: `(api, method, path, command cell)` per row.
fn coverage_rows(readme: &str) -> Vec<[String; 4]> {
    let section = readme
        .split("\n## API coverage\n")
        .nth(1)
        .expect("README has no `## API coverage` section");
    let section = section.split("\n## ").next().unwrap();
    let mut lines = section
        .lines()
        .skip_while(|l| !l.starts_with('|'))
        .take_while(|l| l.starts_with('|'));
    let header = lines.next().expect("the coverage table is missing");
    assert_eq!(header, "| API | method | path | command |");
    assert!(lines.next().unwrap().starts_with("|---"));
    lines
        .map(|line| {
            let cells: Vec<String> = line
                .trim_matches('|')
                .split('|')
                .map(|c| c.trim().to_string())
                .collect();
            cells
                .try_into()
                .unwrap_or_else(|c| panic!("row without 4 cells: {line} ({c:?})"))
        })
        .collect()
}

#[test]
fn coverage_table_commands_exist() {
    let readme =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/README.md")).unwrap();
    let rows = coverage_rows(&readme);
    assert!(!rows.is_empty(), "the coverage table is empty");
    let (mut gets, mut typed, mut raw, mut writes) = (0, 0, 0, 0);
    for [api, method, path, command] in &rows {
        if command == "not covered: write" {
            assert_ne!(method, "GET", "{api} {path}: a GET marked as write");
            writes += 1;
            continue;
        }
        assert_eq!(method, "GET", "{api} {path}: only GETs have a command");
        gets += 1;
        let command = command
            .strip_prefix('`')
            .and_then(|c| c.strip_suffix('`'))
            .unwrap_or_else(|| panic!("{api} {path}: command cell is not `code`: {command}"));
        let words: Vec<&str> = command.split_whitespace().collect();
        let args: Vec<&str> = if words[0] == "get" {
            raw += 1;
            vec!["get"]
        } else {
            typed += 1;
            words
        };
        let out = Command::new(env!("CARGO_BIN_EXE_appmetrica-cli-rs"))
            .args(&args)
            .arg("--help")
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "`{} --help` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let flat = readme.split_whitespace().collect::<Vec<_>>().join(" ");
    let totals = format!(
        "Totals: {gets} GET endpoints ({typed} with a typed command, {raw} through `get`), {writes} write endpoints."
    );
    assert!(
        flat.contains(&totals),
        "README counts line must read: {totals}"
    );
}
