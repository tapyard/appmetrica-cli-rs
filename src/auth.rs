use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::config::{Env, config_dir_with, process_env};
use crate::error::AppError;

const NO_TOKEN_HINT: &str = "set APPMETRICA_TOKEN or run: appmetrica-cli-rs auth set";
const EXPIRY_WARNING_DAYS: i64 = 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenSource {
    Env,
    File(PathBuf),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredToken {
    pub access_token: String,
    pub scope: Option<String>,
    pub expires_at: Option<i64>,
}

pub fn token_path_with(env: Env) -> Result<PathBuf, AppError> {
    Ok(config_dir_with(env)?.join("token.json"))
}

/// What a token must look like, for hints. Never printed next to a rejected value.
const TOKEN_SHAPE: &str =
    "a token is 8 or more characters from A-Z a-z 0-9 . _ ~ - and not a number";

/// The token file is small; a larger one is not a token file.
const TOKEN_FILE_LIMIT: u64 = 64 * 1024;

/// A token is 8 or more of the RFC 3986 unreserved characters. The shape is what keeps masking
/// sound: such a token is written the same everywhere, inside JSON strings, TSV cells and URLs
/// (no JSON escape or percent-encoding hides it from a literal replace), and it cannot match
/// JSON syntax: no quote, backslash, space or control character, longer than
/// `null`/`true`/`false`, and neither a number nor a piece of one.
pub fn valid_token(token: &str) -> bool {
    token.len() >= 8
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._~-".contains(c))
        && !is_json_number(token)
        && !is_number_fragment(token)
}

/// How many ASCII digits `bytes` starts with.
fn digits(bytes: &[u8]) -> usize {
    bytes.iter().take_while(|b| b.is_ascii_digit()).count()
}

/// The whole of `s` is a JSON number: `-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?`.
fn is_json_number(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = usize::from(b.first() == Some(&b'-'));
    let int = digits(&b[i..]);
    if int == 0 || (int > 1 && b[i] == b'0') {
        return false;
    }
    i += int;
    if b.get(i) == Some(&b'.') {
        let frac = digits(&b[i + 1..]);
        if frac == 0 {
            return false;
        }
        i += 1 + frac;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(b.get(i + 1), Some(b'+' | b'-')));
        let exp = digits(&b[i + 1 + sign..]);
        if exp == 0 {
            return false;
        }
        i += 1 + sign + exp;
    }
    i == b.len()
}

/// The whole of `s` can be cut out of a number as the JSON serializer writes one
/// (`-?[0-9]+(\.[0-9]+)?(e-?[0-9]{1,3})?`), i.e. it matches
/// `-?[0-9]*(\.[0-9]*)?(e-?[0-9]{0,3})?`. Such a value is not always a number itself
/// (`01234567`, `1234567e`), yet masking it would cut `101234567` or `1.1234567e20` in the
/// output and leave invalid JSON.
fn is_number_fragment(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = usize::from(b.first() == Some(&b'-'));
    i += digits(&b[i..]);
    if b.get(i) == Some(&b'.') {
        i += 1 + digits(&b[i + 1..]);
    }
    if b.get(i) == Some(&b'e') {
        let sign = usize::from(b.get(i + 1) == Some(&b'-'));
        let exp = digits(&b[i + 1 + sign..]);
        if exp > 3 {
            return false;
        }
        i += 1 + sign + exp;
    }
    i == b.len()
}

/// The stored token for masking output, if a usable one is there. Best-effort: anything else
/// (no config directory, no file, not a regular file, too large, not JSON, a malformed token)
/// is `None`, never an error and never a wait.
pub fn stored_token_for_scrub(env: Env) -> Option<String> {
    let path = token_path_with(env).ok()?;
    let text = read_token_file(&path).ok()??;
    let stored: StoredToken = serde_json::from_str(&text).ok()?;
    let token = stored.access_token.trim();
    valid_token(token).then(|| token.to_string())
}

/// The text of the token file; `Ok(None)` when it does not exist. Only a regular file is
/// opened (a FIFO would block the open), and at most `TOKEN_FILE_LIMIT` bytes are accepted.
fn read_token_file(path: &Path) -> std::io::Result<Option<String>> {
    use std::io::{Error, ErrorKind, Read};
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if !meta.is_file() || meta.len() > TOKEN_FILE_LIMIT {
        return Err(Error::new(ErrorKind::InvalidData, "not a token file"));
    }
    let mut text = String::new();
    std::fs::File::open(path)?
        .take(TOKEN_FILE_LIMIT + 1)
        .read_to_string(&mut text)?;
    if text.len() as u64 > TOKEN_FILE_LIMIT {
        return Err(Error::new(ErrorKind::InvalidData, "not a token file"));
    }
    Ok(Some(text))
}

pub fn resolve_token() -> Result<(String, TokenSource), AppError> {
    resolve_token_with(&process_env)
}

/// `APPMETRICA_TOKEN` first, then `token.json`; nothing else.
pub fn resolve_token_with(env: Env) -> Result<(String, TokenSource), AppError> {
    if let Some(token) = env("APPMETRICA_TOKEN").map(|t| t.trim().to_string())
        && !token.is_empty()
    {
        if !valid_token(&token) {
            return Err(
                AppError::token("APPMETRICA_TOKEN is not a valid token").with_hint(format!(
                    "{TOKEN_SHAPE}; set APPMETRICA_TOKEN to the bare token, or run: appmetrica-cli-rs auth set"
                )),
            );
        }
        return Ok((token, TokenSource::Env));
    }
    let path = token_path_with(env)?;
    match read_stored(&path)? {
        Some(stored) if !valid_token(&stored.access_token) => Err(AppError::token(format!(
            "the token in {} is not a valid token",
            path.display()
        ))
        .with_hint(format!("{TOKEN_SHAPE}; run: appmetrica-cli-rs auth set"))),
        Some(stored) => Ok((stored.access_token, TokenSource::File(path))),
        None => Err(AppError::token("no token").with_hint(NO_TOKEN_HINT)),
    }
}

fn invalid_file(path: &Path, what: &str) -> AppError {
    AppError::usage(format!("{what} token file {}", path.display())).with_hint(format!(
        "run: appmetrica-cli-rs auth set (or remove {})",
        path.display()
    ))
}

/// `None` when the file does not exist; never echoes file content in errors.
fn read_stored(path: &Path) -> Result<Option<StoredToken>, AppError> {
    let text = match read_token_file(path) {
        Ok(Some(text)) => text,
        Ok(None) => return Ok(None),
        Err(_) => return Err(invalid_file(path, "cannot read")),
    };
    let mut stored: StoredToken =
        serde_json::from_str(&text).map_err(|_| invalid_file(path, "invalid"))?;
    stored.access_token = stored.access_token.trim().to_string();
    if stored.access_token.is_empty() {
        return Err(invalid_file(path, "empty access_token in"));
    }
    Ok(Some(stored))
}

/// Reads one line from `input`, stores it as the token and returns the file path.
pub fn set(input: &mut dyn BufRead) -> Result<PathBuf, AppError> {
    let mut line = String::new();
    input
        .read_line(&mut line)
        .map_err(|e| AppError::usage(format!("cannot read the token from stdin: {}", e.kind())))?;
    let token = line.trim();
    if token.is_empty() {
        return Err(AppError::usage("no token on stdin")
            .with_hint("pipe the token in: appmetrica-cli-rs auth set < token.txt"));
    }
    if !valid_token(token) {
        return Err(AppError::usage("this is not a valid token").with_hint(format!(
            "{TOKEN_SHAPE}; pass the bare token on one line: appmetrica-cli-rs auth set < token.txt"
        )));
    }
    let path = token_path_with(&process_env)?;
    let stored = StoredToken {
        access_token: token.to_string(),
        scope: None,
        expires_at: None,
    };
    let json = serde_json::to_vec_pretty(&stored).expect("token JSON serializes");
    write_private(&path, &json).map_err(|e| {
        AppError::usage(format!(
            "cannot write token file {}: {}",
            path.display(),
            e.kind()
        ))
    })?;
    Ok(path)
}

/// Writes `data` to `path` through a temp file and a rename, so a crash never leaves a partial
/// file and a symlink at `path` is replaced, not followed. Unix: dir 0700, file 0600.
fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().expect("token path has a parent");
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        builder.mode(0o700);
        options.mode(0o600);
    }
    builder.create(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    let tmp = path.with_extension("json.tmp");
    // A leftover from an interrupted run (or a planted symlink) is removed, never written through.
    match std::fs::remove_file(&tmp) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let written = options.open(&tmp).and_then(|mut file| {
        file.write_all(data)?;
        file.sync_all()
    });
    match written.and_then(|()| std::fs::rename(&tmp, path)) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// What `auth status` prints before checking access; the token itself is never included.
pub struct Status {
    pub lines: Vec<String>,
    pub warning: Option<String>,
}

pub fn status_lines(source: &TokenSource, now: DateTime<Utc>) -> Result<Status, AppError> {
    let stored = match source {
        TokenSource::Env => None,
        TokenSource::File(path) => read_stored(path)?,
    };
    let source_line = match source {
        TokenSource::Env => "source: env".to_string(),
        TokenSource::File(path) => format!("source: file {}", path.display()),
    };
    let scope = stored
        .as_ref()
        .and_then(|s| s.scope.clone())
        .unwrap_or_else(|| "unknown".into());
    let expires_at = stored
        .as_ref()
        .and_then(|s| s.expires_at)
        .and_then(|secs| DateTime::from_timestamp(secs, 0));
    let expires = expires_at.map_or_else(|| "unknown".into(), |t| t.format("%Y-%m-%d").to_string());
    let warning = expires_at.and_then(|t| {
        let days = (t - now).num_days();
        if t < now {
            Some("warning: token expired".to_string())
        } else if days <= EXPIRY_WARNING_DAYS {
            Some(format!("warning: token expires in {days} days"))
        } else {
            None
        }
    });
    Ok(Status {
        lines: vec![
            source_line,
            format!("scope: {scope}"),
            format!("expires: {expires}"),
        ],
        warning,
    })
}

/// Deletes the token file and returns what happened.
pub fn logout() -> Result<String, AppError> {
    let path = token_path_with(&process_env)?;
    let line = match std::fs::remove_file(&path) {
        Ok(()) => format!("token removed from {}", path.display()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            format!("no token file at {}", path.display())
        }
        Err(e) => {
            return Err(AppError::usage(format!(
                "cannot remove token file {}: {}",
                path.display(),
                e.kind()
            )));
        }
    };
    Ok(line)
}

pub const LOGIN_HELP: &str = "\
Interactive login is not available in this version. To get a token by hand:
  1. Create your own OAuth app at https://oauth.yandex.ru/client/new
     with the appmetrica:read permission and the redirect URI
     https://oauth.yandex.ru/verification_code
  2. Open https://oauth.yandex.ru/authorize?response_type=token&client_id=<your client id>
     in a browser, allow access and copy the token.
  3. Run: appmetrica-cli-rs auth set
     and paste the token (read from stdin; the input is visible), or export
     APPMETRICA_TOKEN. To keep the token off the screen, save it to a file, run
     appmetrica-cli-rs auth set < token.txt
     and delete the file.
Never put the token on a command line.
";

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn file_token(dir: &Path, json: &str) -> TokenSource {
        let path = dir.join("token.json");
        std::fs::write(&path, json).unwrap();
        TokenSource::File(path)
    }

    #[test]
    fn token_shape() {
        for good in [
            "Az09._~-",
            "ci-dummy-token",
            "y0_AbCd-0123456789",
            // Number characters only, but neither a number nor a piece of one.
            "e1234567",
            "1e2e3456",
            "1.2.3.4.5",
            "1234567E",
            "12345-678",
            "1ee12345",
            "--------",
        ] {
            assert!(valid_token(good), "{good}");
        }
        for bad in [
            "",
            "short-1",
            "has space-1",
            "quote\"-12345",
            "back\\slash-1",
            "comma,-12345",
            // Reserved in URLs: they would be percent-encoded there.
            "plus+-12345",
            "slash/-1234",
            "equals=-123",
            "percent%41-1",
            "кириллица-1",
            // JSON numbers.
            "12345678",
            "-1234567",
            "1234.5678",
            "1e100000",
            "1E100000",
            "1e-12345",
            "0.1234567",
            // Pieces of a serialized number: masking them would cut a number in the output.
            "01234567",
            "1234567e",
            "234567e-7",
            ".1234567",
            "1234567.",
            "34.5e123",
        ] {
            assert!(!valid_token(bad), "{bad}");
        }
        assert!(is_json_number("0") && is_json_number("-0.5e+10") && is_json_number("10"));
        assert!(!is_json_number("01") && !is_json_number("1.") && !is_json_number("1e"));
        assert!(!is_json_number("-") && !is_json_number("") && !is_json_number("1x"));
    }

    #[test]
    fn status_warns_within_30_days() {
        let dir = tempfile::tempdir().unwrap();
        let now = Utc.with_ymd_and_hms(2026, 12, 18, 0, 0, 0).unwrap();
        let soon = now.timestamp() + 10 * 86_400;
        let source = file_token(
            dir.path(),
            &format!(r#"{{"access_token":"x","scope":"appmetrica:read","expires_at":{soon}}}"#),
        );
        let status = status_lines(&source, now).unwrap();
        assert_eq!(status.lines[1], "scope: appmetrica:read");
        assert_eq!(status.lines[2], "expires: 2026-12-28");
        assert_eq!(
            status.warning.as_deref(),
            Some("warning: token expires in 10 days")
        );

        let later = now.timestamp() + 90 * 86_400;
        let source = file_token(
            dir.path(),
            &format!(r#"{{"access_token":"x","expires_at":{later}}}"#),
        );
        let status = status_lines(&source, now).unwrap();
        assert_eq!(status.lines[1], "scope: unknown");
        assert_eq!(status.warning, None);
    }

    #[test]
    fn invalid_file_is_usage_without_contents() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().to_str().unwrap().to_string();
        let env = move |name: &str| {
            matches!(name, "XDG_CONFIG_HOME" | "APPDATA" | "HOME").then(|| base.clone())
        };
        let path = token_path_with(&env).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "not json but secret-ish-value").unwrap();
        let err = resolve_token_with(&env).unwrap_err();
        assert_eq!(err.kind.exit_code(), 2);
        assert!(err.to_string().contains("token.json"));
        assert!(!err.to_string().contains("secret-ish-value"));
    }
}
