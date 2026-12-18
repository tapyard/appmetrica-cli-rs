use assert_cmd::Command;
use serde_json::Value;
use tempfile::TempDir;

/// The binary with no token, no host and empty config dirs: anything that needs the network or
/// settings would fail.
fn offline(home: &TempDir) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_appmetrica-cli-rs"));
    for var in ["APPMETRICA_TOKEN", "APPMETRICA_HOST", "APPMETRICA_APP"] {
        cmd.env_remove(var);
    }
    cmd.env("XDG_CONFIG_HOME", home.path())
        .env("APPDATA", home.path())
        .env("HOME", home.path());
    cmd
}

fn run_ok(args: &[&str]) -> String {
    let home = broken_config_home();
    let out = offline(&home).args(args).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(text(&out.stderr), "");
    text(&out.stdout)
}

#[test]
fn catalog_runs_offline() {
    let home = TempDir::new().unwrap();
    // A broken config file proves the settings are never read.
    let dir = home.path().join("appmetrica-cli-rs");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.toml"), "not = [valid").unwrap();
    let out = offline(&home)
        .args(["catalog", "ce", "--grep", "allEvents"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout),
        "kind\tid\ttitle\tfilter_ops\nmetric\tym:ce:allEvents\tNumber of events\t\n# rows 1\n"
    );
}

#[test]
fn catalog_ns_filter() {
    let out = run_ok(&["catalog", "cr", "--grep", "VERSION"]);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], "kind\tid\ttitle\tfilter_ops");
    let rows = &lines[1..lines.len() - 1];
    assert!(!rows.is_empty());
    assert!(
        rows.iter()
            .all(|r| r.split('\t').nth(1).unwrap().starts_with("ym:cr:"))
    );
    assert!(rows.iter().any(|r| r.contains("\tym:cr:appVersion\t")));
    assert_eq!(lines.last().unwrap(), &format!("# rows {}", rows.len()));
    // Sorted by kind, then id.
    let keys: Vec<(&str, &str)> = rows
        .iter()
        .map(|r| {
            let mut c = r.split('\t');
            (c.next().unwrap(), c.next().unwrap())
        })
        .collect();
    assert!(keys.windows(2).all(|w| w[0] < w[1]));

    // Extras are listed too; an unknown namespace is an empty result, not an error.
    assert!(run_ok(&["catalog", "cr"]).contains("\tym:cr:crashGroupName\t"));
    assert_eq!(
        run_ok(&["catalog", "zz"]),
        "kind\tid\ttitle\tfilter_ops\n# rows 0\n"
    );
    assert_eq!(
        run_ok(&["-q", "catalog", "zz"]),
        "kind\tid\ttitle\tfilter_ops\n"
    );

    let json: Value =
        serde_json::from_str(&run_ok(&["catalog", "ce", "--grep", "allEvents", "--json"])).unwrap();
    assert_eq!(json["columns"][1], "id");
    assert_eq!(json["rows"][0][1], "ym:ce:allEvents");
    assert_eq!(json["meta"]["footer"][0], "rows 1");
}

#[test]
fn catalog_logs_events() {
    let tables = run_ok(&["catalog", "logs"]);
    assert!(tables.starts_with("table\n"));
    assert!(tables.lines().any(|l| l == "events"));
    assert!(tables.lines().any(|l| l == "crashes"));

    let out = run_ok(&["catalog", "logs", "events"]);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], "field\ttype\tin_default\tdescription");
    let row = |name: &str| {
        lines
            .iter()
            .find(|l| l.starts_with(&format!("{name}\t")))
            .unwrap_or_else(|| panic!("{name}"))
            .split('\t')
            .collect::<Vec<_>>()
    };
    assert_eq!(row("event_name")[..3], ["event_name", "string", "1"]);
    assert_eq!(row("appmetrica_device_id")[2], "1");
    assert_eq!(row("google_aid")[2], "0");
    assert!(lines.iter().any(|l| l.starts_with("event_json\t")));
    assert!(lines.last().unwrap().starts_with("# rows "));
}

#[test]
fn catalog_logs_unknown_table_exit_2() {
    let home = broken_config_home();
    // A credential pasted by mistake is never echoed.
    let secret = "synthetic-credential-for-catalog-test";
    let out = offline(&home)
        .env("APPMETRICA_TOKEN", secret)
        .args(["catalog", "logs", secret])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(text(&out.stdout), "");
    assert_eq!(
        text(&out.stderr),
        "error: usage: unknown Logs table\nhint: appmetrica-cli-rs catalog logs\n"
    );
}

#[test]
fn catalog_logs_with_global_flags_anywhere() {
    let tables = run_ok(&["catalog", "logs"]);
    let tables_json = run_ok(&["catalog", "logs", "--json"]);
    assert_eq!(run_ok(&["catalog", "--json", "logs"]), tables_json);
    assert_eq!(run_ok(&["--json", "catalog", "logs"]), tables_json);
    assert!(tables_json.starts_with("{\"columns\":[\"table\"]"));
    let quiet = run_ok(&["catalog", "-q", "logs"]);
    assert_eq!(quiet, run_ok(&["catalog", "logs", "-q"]));
    assert!(quiet.starts_with("table\n") && !quiet.contains("# rows"));
    assert!(tables.ends_with("# rows 13\n"));
    assert_eq!(
        run_ok(&["catalog", "--json", "logs", "events"]),
        run_ok(&["catalog", "logs", "events", "--json"])
    );

    // A namespace or --grep with `logs` is a usage error, not a silent switch.
    let home = TempDir::new().unwrap();
    for args in [
        &["catalog", "cr", "logs"][..],
        &["catalog", "--grep", "x", "logs"],
    ] {
        let out = offline(&home).args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert_eq!(text(&out.stdout), "");
    }
}

fn broken_config_home() -> TempDir {
    let home = TempDir::new().unwrap();
    let dir = home.path().join("appmetrica-cli-rs");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.toml"), "not = [valid").unwrap();
    home
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}
