use assert_cmd::Command;
use tempfile::TempDir;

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

/// A home whose config file is malformed: reading it would fail the command.
fn broken_config_home() -> TempDir {
    let home = TempDir::new().unwrap();
    let dir = home.path().join("appmetrica-cli-rs");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.toml"), "not = [valid").unwrap();
    home
}

fn guide(args: &[&str]) -> String {
    let home = broken_config_home();
    let out = offline(&home).arg("guide").args(args).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    text(&out.stdout)
}

#[test]
fn guide_offline() {
    let whole = guide(&[]);
    let lines = whole.lines().count();
    assert!((80..=130).contains(&lines), "{lines} lines");
    for topic in [
        "## Filters",
        "## Logs",
        "## Crashes",
        "## Install",
        "## Exit codes",
    ] {
        assert!(whole.contains(topic), "{topic}");
    }
    // Recipes use the placeholder app id only.
    assert!(whole.contains("--app 1234567"));
    for line in whole.lines().filter(|l| l.contains("--app ")) {
        assert!(line.contains("--app 1234567"), "{line}");
    }
}

#[test]
fn guide_topic_filters() {
    let out = guide(&["filters"]);
    assert!(out.starts_with("## Filters\n"));
    assert!(out.contains("-f \"ym:ce:eventLabel=@'Video_'\""));
    assert!(out.contains("'ios'"));
    assert!(!out.contains("## Crashes"));
    for topic in ["logs", "crashes", "install"] {
        let section = guide(&[topic]);
        assert!(
            section.to_lowercase().starts_with(&format!("## {topic}")),
            "{section}"
        );
        assert_eq!(
            section.contains("appmetrica-cli-rs-installer.sh"),
            topic == "install",
            "{topic}"
        );
    }
    let logs = guide(&["logs"]);
    assert!(logs.contains("without\n  `--fresh`") && logs.contains("pin the window"));
}

/// The install lines are the same text in the README, the guide and the skill.
#[test]
fn install_lines_shared() {
    let install = guide(&["install"]);
    let docs = [
        ("README.md", include_str!("../README.md")),
        ("src/guide.md", include_str!("../src/guide.md")),
        (
            "skills/appmetrica-cli-rs/SKILL.md",
            include_str!("../skills/appmetrica-cli-rs/SKILL.md"),
        ),
        ("guide install", install.as_str()),
    ];
    for line in [
        "curl --proto '=https' --tlsv1.2 -LsSf https://github.com/tapyard/appmetrica-cli-rs/releases/latest/download/appmetrica-cli-rs-installer.sh | sh",
        "powershell -ExecutionPolicy Bypass -c \"irm https://github.com/tapyard/appmetrica-cli-rs/releases/latest/download/appmetrica-cli-rs-installer.ps1 | iex\"",
        "cargo install --git https://github.com/tapyard/appmetrica-cli-rs --tag v0.1.0 --locked",
    ] {
        for (name, text) in docs {
            assert!(text.contains(line), "{name} lacks: {line}");
        }
    }
}

#[test]
fn guide_unknown_topic_exit_2() {
    let home = broken_config_home();
    // A credential pasted by mistake is never echoed.
    let secret = "synthetic-credential-for-guide-test";
    let out = offline(&home)
        .env("APPMETRICA_TOKEN", secret)
        .args(["guide", secret])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(text(&out.stdout), "");
    assert_eq!(
        text(&out.stderr),
        "error: usage: unknown guide topic\nhint: topics: filters, logs, crashes, install\n"
    );
}

#[test]
fn help_has_example() {
    let home = broken_config_home();
    for path in [
        &[][..],
        &["auth"],
        &["auth", "set"],
        &["auth", "status"],
        &["auth", "logout"],
        &["auth", "login"],
        &["apps"],
        &["app"],
        &["app", "categories"],
        &["partners"],
        &["events-list"],
        &["certs"],
        &["report"],
        &["series"],
        &["drill"],
        &["catalog"],
        &["catalog", "logs"],
        &["guide"],
        &["logs"],
        &["logs", "status"],
        &["get"],
    ] {
        let out = offline(&home).args(path).arg("--help").output().unwrap();
        assert_eq!(out.status.code(), Some(0), "{path:?}");
        let help = text(&out.stdout);
        let block = help
            .split_once("\nExamples:\n")
            .unwrap_or_else(|| panic!("{path:?}: no Examples block\n{help}"))
            .1;
        let lines: Vec<&str> = block.lines().take_while(|l| !l.is_empty()).collect();
        assert!(!lines.is_empty(), "{path:?}");
        for line in lines {
            assert!(line.starts_with("  appmetrica-cli-rs "), "{path:?}: {line}");
        }
    }
    let main = text(&offline(&home).arg("--help").output().unwrap().stdout);
    assert!(main.contains("\n  appmetrica-cli-rs report --app 1234567 "));
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}
