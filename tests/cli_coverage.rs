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

fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_appmetrica-cli-rs"))
        .args(args)
        .output()
        .unwrap()
}

/// The table names after `Tables:` in `logs --help` (the list may wrap until `Fields:`).
fn logs_tables() -> Vec<String> {
    let help = String::from_utf8(run(&["logs", "--help"]).stdout).unwrap();
    let list = help
        .split("Tables:")
        .nth(1)
        .expect("`logs --help` has no `Tables:` list");
    let list = list.split("Fields:").next().unwrap();
    list.split([',', ' ', '\n'])
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(String::from)
        .collect()
}

/// Ok when the command words of a row name a real command: `<words> --help` exits 0 (`get --help`
/// for `get` rows), and a `logs <table>` row names a table the CLI lists.
fn check_command(words: &[&str], tables: &[String]) -> Result<(), String> {
    let args: Vec<&str> = if words[0] == "get" {
        vec!["get"]
    } else {
        words.to_vec()
    };
    if let ["logs", table] = words
        && !["status", "queue"].contains(table)
        && !tables.iter().any(|t| t == table)
    {
        return Err(format!(
            "`logs {table}`: not in the `logs --help` Tables list"
        ));
    }
    let out = run(&[&args[..], &["--help"]].concat());
    if out.status.code() != Some(0) {
        return Err(format!(
            "`{} --help` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(())
}

#[test]
fn row_checker_rejects_unknown_logs_table() {
    let tables = logs_tables();
    assert!(tables.len() >= 13, "{tables:?}");
    assert!(check_command(&["logs", "clicks"], &tables).is_ok());
    assert!(check_command(&["logs", "queue"], &tables).is_ok());
    assert!(check_command(&["logs", "nosuchtable"], &tables).is_err());
    assert!(check_command(&["nosuchcommand"], &tables).is_err());
}

#[test]
fn coverage_table_commands_exist() {
    // A Windows checkout may turn the README into CRLF.
    let readme = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/README.md"))
        .unwrap()
        .replace("\r\n", "\n");
    let tables = logs_tables();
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
        if words[0] == "get" {
            raw += 1;
        } else {
            typed += 1;
        }
        if let Err(e) = check_command(&words, &tables) {
            panic!("{api} {path}: {e}");
        }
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
