use std::path::PathBuf;

use serde::Deserialize;

use crate::error::AppError;

pub const DEFAULT_HOST: &str = "https://api.appmetrica.yandex.ru";
/// The only Push API name whose certificate matches (`.com`/`.ru` fail TLS).
pub const DEFAULT_PUSH_HOST: &str = "https://push.api.appmetrica.yandex.net";
const APP_DIR: &str = "appmetrica-cli-rs";

/// Reads an environment variable; empty values count as unset.
pub type Env<'a> = &'a dyn Fn(&str) -> Option<String>;

pub fn process_env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

fn non_empty(env: Env, name: &str) -> Option<String> {
    env(name).filter(|v| !v.trim().is_empty())
}

/// Only absolute bases count: a relative one would put the token under the working directory.
pub fn config_dir_with(env: Env) -> Result<PathBuf, AppError> {
    let absolute = |name: &str| {
        non_empty(env, name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    #[cfg(windows)]
    let base = absolute("APPDATA");
    #[cfg(not(windows))]
    let base =
        absolute("XDG_CONFIG_HOME").or_else(|| absolute("HOME").map(|home| home.join(".config")));
    base.map(|base| base.join(APP_DIR)).ok_or_else(|| {
        AppError::usage("cannot find the config directory")
            .with_hint("set HOME (APPDATA on Windows) or XDG_CONFIG_HOME")
    })
}

#[derive(Debug, Default, Deserialize, PartialEq)]
pub struct Config {
    /// Checked only by commands that need an app (`Settings::app`).
    pub default_app: Option<toml::Value>,
    pub host: Option<String>,
}

impl Config {
    /// Reads `<config dir>/config.toml`; a missing file or config directory gives the defaults.
    pub fn load_with(env: Env) -> Result<Config, AppError> {
        let Ok(dir) = config_dir_with(env) else {
            return Ok(Config::default());
        };
        let path = dir.join("config.toml");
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
    /// Flag, environment or config app id; an invalid value is an error only where an app is needed.
    pub app: Result<Option<u64>, AppError>,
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
        let app = match (
            cli_app,
            non_empty(env, "APPMETRICA_APP"),
            config.default_app,
        ) {
            (Some(id), _, _) => Ok(Some(id)),
            (None, Some(v), _) => v.trim().parse::<u64>().map(Some).map_err(|_| {
                AppError::usage("APPMETRICA_APP must be a numeric app id")
                    .with_hint("set APPMETRICA_APP=1234567 or pass --app 1234567")
            }),
            (None, None, Some(value)) => match value.as_integer() {
                Some(id) if id > 0 => Ok(Some(id as u64)),
                // The value itself is not quoted: only the file path is reported.
                _ => Err(
                    AppError::usage("default_app in config.toml must be a numeric app id")
                        .with_hint(match config_dir_with(env) {
                            Ok(dir) => {
                                format!("fix default_app in {}", dir.join("config.toml").display())
                            }
                            Err(_) => "fix default_app in config.toml".to_string(),
                        }),
                ),
            },
            (None, None, None) => Ok(None),
        };
        let host = cli_host
            .filter(|h| !h.trim().is_empty())
            .or_else(|| non_empty(env, "APPMETRICA_HOST"))
            .or(config.host.filter(|h| !h.trim().is_empty()))
            .unwrap_or_else(|| DEFAULT_HOST.to_string());
        let host = host.trim().trim_end_matches('/').to_string();
        check_host(&host)?;
        Ok(Settings {
            host,
            app,
            no_proxy: env("APPMETRICA_NO_PROXY").as_deref() == Some("1"),
        })
    }
}

/// The Push API base: `APPMETRICA_PUSH_HOST`, else the default; checked like the API host.
pub fn push_host_with(env: Env) -> Result<String, AppError> {
    let host = non_empty(env, "APPMETRICA_PUSH_HOST")
        .map(|h| h.trim().trim_end_matches('/').to_string())
        .unwrap_or_else(|| DEFAULT_PUSH_HOST.to_string());
    check_host(&host).map_err(|e| AppError {
        hint: Some(format!(
            "set APPMETRICA_PUSH_HOST to an https:// URL or unset it (default {DEFAULT_PUSH_HOST})"
        )),
        ..e
    })?;
    Ok(host)
}

pub fn push_host() -> Result<String, AppError> {
    push_host_with(&process_env)
}

/// `https://` only, except `http://` to a loopback host (local tests and tunnels).
fn check_host(host: &str) -> Result<(), AppError> {
    let lower = host.to_ascii_lowercase();
    if lower.starts_with("https://") {
        return Ok(());
    }
    if let Some(rest) = lower.strip_prefix("http://") {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        let name = authority.rsplit('@').next().unwrap_or("");
        let name = if name.starts_with('[') {
            name.split_inclusive(']').next().unwrap_or("")
        } else {
            name.split(':').next().unwrap_or("")
        };
        if matches!(name, "127.0.0.1" | "localhost" | "[::1]") {
            return Ok(());
        }
        // The host is not quoted in either error: a URL may carry a credential.
        return Err(AppError::usage(
            "refusing to send the token over plain http (http:// is accepted only for localhost)",
        )
        .with_hint(format!("use https://, e.g. {DEFAULT_HOST}")));
    }
    Err(AppError::usage("host must start with https://")
        .with_hint(format!("e.g. --host {DEFAULT_HOST}")))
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
        let dir = temp_config(Some(
            "default_app = 3\nhost = \"https://config.example/\"\n",
        ));
        let env = env_of(&dir_env(
            &dir,
            &[
                ("APPMETRICA_APP", "2"),
                ("APPMETRICA_HOST", "https://env.example"),
            ],
        ));
        let s =
            Settings::resolve_with(&env, Some("https://flag.example/".into()), Some(1)).unwrap();
        assert_eq!(
            (s.host.as_str(), s.app),
            ("https://flag.example", Ok(Some(1)))
        );

        let s = Settings::resolve_with(&env, None, None).unwrap();
        assert_eq!(
            (s.host.as_str(), s.app),
            ("https://env.example", Ok(Some(2)))
        );

        let env = env_of(&dir_env(
            &dir,
            &[("APPMETRICA_APP", ""), ("APPMETRICA_HOST", "")],
        ));
        let s = Settings::resolve_with(&env, None, None).unwrap();
        assert_eq!(
            (s.host.as_str(), s.app),
            ("https://config.example", Ok(Some(3)))
        );

        let empty = temp_config(None);
        let env = env_of(&dir_env(&empty, &[]));
        let s = Settings::resolve_with(&env, None, None).unwrap();
        assert_eq!(
            s,
            Settings {
                host: DEFAULT_HOST.into(),
                app: Ok(None),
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
    fn non_numeric_env_app_is_usage_only_when_used() {
        let dir = temp_config(Some("default_app = 3\n"));
        let env = env_of(&dir_env(&dir, &[("APPMETRICA_APP", "abc")]));
        let s = Settings::resolve_with(&env, None, None).unwrap();
        assert_eq!(s.app.unwrap_err().kind.exit_code(), 2);
        let s = Settings::resolve_with(&env, None, Some(5)).unwrap();
        assert_eq!(s.app, Ok(Some(5)));
    }

    #[test]
    fn invalid_config_names_path_not_contents() {
        let dir = temp_config(Some("host = [\"secret-looking-value\"\n"));
        let env = env_of(&dir_env(&dir, &[]));
        let err = Settings::resolve_with(&env, None, None).unwrap_err();
        let text = err.to_string();
        assert_eq!(err.kind.exit_code(), 2);
        assert!(text.contains("config.toml"), "{text}");
        assert!(!text.contains("secret-looking-value"), "{text}");

        let dir = temp_config(Some("default_app = \"secret-looking-value\"\n"));
        let env = env_of(&dir_env(&dir, &[]));
        let s = Settings::resolve_with(&env, None, None).unwrap();
        let err = s.app.unwrap_err();
        let text = err.to_string();
        assert_eq!(err.kind.exit_code(), 2);
        assert!(text.contains("config.toml"), "{text}");
        assert!(!text.contains("secret-looking-value"), "{text}");
    }

    #[test]
    fn only_https_or_loopback_http_hosts() {
        for ok in [
            "https://api.example.com",
            "HTTPS://api.example.com:8443/x",
            "http://127.0.0.1:8080",
            "http://localhost",
            "http://[::1]:9000/",
        ] {
            assert!(check_host(ok).is_ok(), "{ok}");
        }
        for bad in [
            "http://api.example.com",
            "http://localhost.example.com",
            "http://localhost@evil.example",
            "http://127.0.0.1.evil.example",
            "ftp://127.0.0.1",
            "api.example.com",
        ] {
            assert_eq!(check_host(bad).unwrap_err().kind.exit_code(), 2, "{bad}");
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn config_dir_needs_an_absolute_base() {
        let env = env_of(&[("XDG_CONFIG_HOME", "rel"), ("HOME", "/h")]);
        assert_eq!(
            config_dir_with(&env).unwrap(),
            PathBuf::from("/h/.config/appmetrica-cli-rs")
        );
        for pairs in [
            vec![],
            vec![("XDG_CONFIG_HOME", "rel"), ("HOME", "")],
            vec![("HOME", "relative/home")],
        ] {
            let err = config_dir_with(&env_of(&pairs)).unwrap_err();
            assert_eq!(err.kind.exit_code(), 2);
            assert_eq!(
                err.hint.as_deref(),
                Some("set HOME (APPDATA on Windows) or XDG_CONFIG_HOME")
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn config_dir_needs_absolute_appdata() {
        let env = env_of(&[("APPDATA", "rel")]);
        assert_eq!(config_dir_with(&env).unwrap_err().kind.exit_code(), 2);
        let env = env_of(&[("APPDATA", r"C:\Users\u\AppData\Roaming")]);
        assert!(
            config_dir_with(&env)
                .unwrap()
                .ends_with("appmetrica-cli-rs")
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn config_dir_xdg_then_home() {
        let env = env_of(&[("XDG_CONFIG_HOME", "/x"), ("HOME", "/h")]);
        assert_eq!(
            config_dir_with(&env).unwrap(),
            PathBuf::from("/x/appmetrica-cli-rs")
        );
        let env = env_of(&[("XDG_CONFIG_HOME", ""), ("HOME", "/h")]);
        assert_eq!(
            config_dir_with(&env).unwrap(),
            PathBuf::from("/h/.config/appmetrica-cli-rs")
        );
    }

    #[test]
    fn push_host_default_override_and_check() {
        assert_eq!(push_host_with(&env_of(&[])).unwrap(), DEFAULT_PUSH_HOST);
        assert_eq!(
            push_host_with(&env_of(&[("APPMETRICA_PUSH_HOST", "http://127.0.0.1:9/")])).unwrap(),
            "http://127.0.0.1:9"
        );
        let e = push_host_with(&env_of(&[("APPMETRICA_PUSH_HOST", "http://push.example")]))
            .unwrap_err();
        assert_eq!(e.kind.exit_code(), 2);
        assert!(e.hint.unwrap().contains("APPMETRICA_PUSH_HOST"));
    }
}
