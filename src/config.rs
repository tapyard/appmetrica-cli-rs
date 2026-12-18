use std::path::PathBuf;

use serde::Deserialize;

use crate::error::AppError;

pub const DEFAULT_HOST: &str = "https://api.appmetrica.yandex.ru";
const APP_DIR: &str = "appmetrica-cli-rs";

/// Reads an environment variable; empty values count as unset.
pub type Env<'a> = &'a dyn Fn(&str) -> Option<String>;

pub fn process_env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

fn non_empty(env: Env, name: &str) -> Option<String> {
    env(name).filter(|v| !v.trim().is_empty())
}

pub fn config_dir_with(env: Env) -> PathBuf {
    #[cfg(windows)]
    let base = non_empty(env, "APPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let base = non_empty(env, "XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| non_empty(env, "HOME").map(|home| PathBuf::from(home).join(".config")));
    base.unwrap_or_else(|| PathBuf::from(".")).join(APP_DIR)
}

#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
pub struct Config {
    pub default_app: Option<u64>,
    pub host: Option<String>,
}

impl Config {
    /// Reads `<config dir>/config.toml`; a missing file gives the defaults.
    pub fn load_with(env: Env) -> Result<Config, AppError> {
        let path = config_dir_with(env).join("config.toml");
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Config::default()),
            Err(e) => {
                return Err(AppError::usage(format!(
                    "cannot read config file {}: {}",
                    path.display(),
                    e.kind()
                ))
                .with_hint(format!("fix or remove {}", path.display())));
            }
        };
        // The parse error text quotes file content, so only the path is reported.
        toml::from_str(&text).map_err(|_| {
            AppError::usage(format!("invalid config file {}", path.display())).with_hint(format!(
                "expected TOML with `default_app = 1234567` and/or `host = \"{DEFAULT_HOST}\"`; fix or remove {}",
                path.display()
            ))
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub host: String,
    pub app: Option<u64>,
    pub no_proxy: bool,
}

impl Settings {
    pub fn resolve(cli_host: Option<String>, cli_app: Option<u64>) -> Result<Settings, AppError> {
        Self::resolve_with(&process_env, cli_host, cli_app)
    }

    /// Precedence: flag > environment > config file > default.
    pub fn resolve_with(
        env: Env,
        cli_host: Option<String>,
        cli_app: Option<u64>,
    ) -> Result<Settings, AppError> {
        let config = Config::load_with(env)?;
        let env_app = match non_empty(env, "APPMETRICA_APP") {
            Some(v) => Some(v.trim().parse::<u64>().map_err(|_| {
                AppError::usage("APPMETRICA_APP must be a numeric app id")
                    .with_hint("set APPMETRICA_APP=1234567 or pass --app 1234567")
            })?),
            None => None,
        };
        let host = cli_host
            .filter(|h| !h.trim().is_empty())
            .or_else(|| non_empty(env, "APPMETRICA_HOST"))
            .or(config.host.filter(|h| !h.trim().is_empty()))
            .unwrap_or_else(|| DEFAULT_HOST.to_string());
        Ok(Settings {
            host: host.trim().trim_end_matches('/').to_string(),
            app: cli_app.or(env_app).or(config.default_app),
            no_proxy: env("APPMETRICA_NO_PROXY").as_deref() == Some("1"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> + use<> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |name| map.get(name).cloned()
    }

    fn temp_config(contents: Option<&str>) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        if let Some(contents) = contents {
            std::fs::create_dir_all(dir.path().join(APP_DIR)).unwrap();
            std::fs::write(dir.path().join(APP_DIR).join("config.toml"), contents).unwrap();
        }
        dir
    }

    fn dir_env<'a>(
        dir: &'a tempfile::TempDir,
        extra: &[(&'a str, &'a str)],
    ) -> Vec<(&'a str, &'a str)> {
        let base = dir.path().to_str().unwrap();
        let mut pairs = vec![("XDG_CONFIG_HOME", base), ("APPDATA", base), ("HOME", base)];
        pairs.extend_from_slice(extra);
        pairs
    }

    #[test]
    fn settings_precedence_flag_env_config_default() {
        let dir = temp_config(Some("default_app = 3\nhost = \"http://config.example/\"\n"));
        let env = env_of(&dir_env(
            &dir,
            &[
                ("APPMETRICA_APP", "2"),
                ("APPMETRICA_HOST", "http://env.example"),
            ],
        ));
        let s = Settings::resolve_with(&env, Some("http://flag.example/".into()), Some(1)).unwrap();
        assert_eq!((s.host.as_str(), s.app), ("http://flag.example", Some(1)));

        let s = Settings::resolve_with(&env, None, None).unwrap();
        assert_eq!((s.host.as_str(), s.app), ("http://env.example", Some(2)));

        let env = env_of(&dir_env(
            &dir,
            &[("APPMETRICA_APP", ""), ("APPMETRICA_HOST", "")],
        ));
        let s = Settings::resolve_with(&env, None, None).unwrap();
        assert_eq!((s.host.as_str(), s.app), ("http://config.example", Some(3)));

        let empty = temp_config(None);
        let env = env_of(&dir_env(&empty, &[]));
        let s = Settings::resolve_with(&env, None, None).unwrap();
        assert_eq!(
            s,
            Settings {
                host: DEFAULT_HOST.into(),
                app: None,
                no_proxy: false
            }
        );
    }

    #[test]
    fn no_proxy_only_when_set_to_1() {
        let dir = temp_config(None);
        let on = env_of(&dir_env(&dir, &[("APPMETRICA_NO_PROXY", "1")]));
        assert!(Settings::resolve_with(&on, None, None).unwrap().no_proxy);
        let off = env_of(&dir_env(&dir, &[("APPMETRICA_NO_PROXY", "0")]));
        assert!(!Settings::resolve_with(&off, None, None).unwrap().no_proxy);
    }

    #[test]
    fn non_numeric_env_app_is_usage() {
        let dir = temp_config(None);
        let env = env_of(&dir_env(&dir, &[("APPMETRICA_APP", "abc")]));
        let err = Settings::resolve_with(&env, None, None).unwrap_err();
        assert_eq!(err.kind.exit_code(), 2);
    }

    #[test]
    fn invalid_config_names_path_not_contents() {
        let dir = temp_config(Some("default_app = \"secret-looking-value\"\n"));
        let env = env_of(&dir_env(&dir, &[]));
        let err = Settings::resolve_with(&env, None, None).unwrap_err();
        let text = err.to_string();
        assert_eq!(err.kind.exit_code(), 2);
        assert!(text.contains("config.toml"), "{text}");
        assert!(!text.contains("secret-looking-value"), "{text}");
    }

    #[cfg(not(windows))]
    #[test]
    fn config_dir_xdg_then_home() {
        let env = env_of(&[("XDG_CONFIG_HOME", "/x"), ("HOME", "/h")]);
        assert_eq!(config_dir_with(&env), PathBuf::from("/x/appmetrica-cli-rs"));
        let env = env_of(&[("XDG_CONFIG_HOME", ""), ("HOME", "/h")]);
        assert_eq!(
            config_dir_with(&env),
            PathBuf::from("/h/.config/appmetrica-cli-rs")
        );
    }
}
