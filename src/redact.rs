use std::sync::OnceLock;

use serde_json::{Map, Value};

const REDACTED: &str = "<redacted>";
const AUTH_HEADER: &str = "authorization:";

/// Covers `api_key128`, `import_token`, `post_api_key` and `(?i)(token|secret|password|api_?key)`.
const SECRET_KEY_PARTS: [&str; 5] = ["token", "secret", "password", "apikey", "api_key"];

const APP_FIELDS: [&str; 15] = [
    "id",
    "name",
    "owner_login",
    "permission",
    "permission_date",
    "time_zone_name",
    "time_zone_offset",
    "create_date",
    "bundle_id",
    "category",
    "label",
    "label_id",
    "gdpr_agreement_accepted",
    "hide_address",
    "features",
];

fn is_secret_key(key: &str) -> bool {
    let key = key.to_lowercase();
    SECRET_KEY_PARTS.iter().any(|part| key.contains(part))
}

/// Replaces the value of every secret-looking object key, at any depth, with `"<redacted>"`.
pub fn redact_secrets(v: &mut Value) {
    match v {
        Value::Object(map) => {
            for (key, value) in map.iter_mut() {
                if is_secret_key(key) {
                    *value = Value::String(REDACTED.to_string());
                } else {
                    redact_secrets(value);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(redact_secrets),
        Value::String(s) if s.contains(['?', '&', ';']) => *s = redact_query_secrets(s),
        _ => {}
    }
}

/// In URL-like text, replaces the value of every secret-looking query pair, e.g.
/// `?token=abc&b=2` → `?token=<redacted>&b=2`. A pair starts right after `?`, `&` or `;` (text
/// before the first of them, such as a URL path, is never a pair). Its name is everything up to
/// the first `=`; a delimiter, `#`, a blank or a control character before that `=` means there
/// is no pair here. The whole name is decoded for the check (`+` as a space, then percent
/// escapes: `api%5Fkey`, `access+%74oken`), so any legal spelling of a secret name counts. The
/// value, replaced whole, ends at the next `&`, `#` or the end of the string; the name and all
/// other pairs are printed as they were written.
fn redact_query_secrets(s: &str) -> String {
    let ends_name = |c: char| "=?&;#".contains(c) || c.is_whitespace() || c.is_control();
    let mut out = String::with_capacity(s.len());
    let mut pos = 0;
    while let Some(found) = s[pos..].find(['?', '&', ';']) {
        // The delimiters are ASCII, so these offsets are char boundaries.
        let name_start = pos + found + 1;
        out.push_str(&s[pos..name_start]);
        let rest = &s[name_start..];
        let name_len = rest.find(ends_name).unwrap_or(rest.len());
        let name = &rest[..name_len];
        if name_len > 0 && rest[name_len..].starts_with('=') && is_secret_key(&decode_name(name)) {
            let value_start = name_start + name_len + 1;
            let value_end = s[value_start..]
                .find(['&', '#'])
                .map_or(s.len(), |end| value_start + end);
            out.push_str(name);
            out.push('=');
            out.push_str(REDACTED);
            pos = value_end;
        } else {
            pos = name_start;
        }
    }
    out.push_str(&s[pos..]);
    out
}

/// A query name as a server reads it: `+` is a space and each `%XX` escape is decoded, once; a
/// malformed escape stays as written.
fn decode_name(name: &str) -> String {
    let bytes = name.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok());
        match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(byte) if bytes[i] == b'%' => {
                out.push(byte);
                i += 3;
            }
            _ => {
                out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

static KNOWN_SECRETS: OnceLock<Vec<String>> = OnceLock::new();

/// Sets, once, the token values every scrub of this process masks: the environment token and
/// the stored one, whichever of them a command ends up using.
pub fn set_known_secrets(tokens: Vec<String>) {
    let _ = KNOWN_SECRETS.set(tokens);
}

pub fn known_secrets() -> &'static [String] {
    KNOWN_SECRETS.get().map_or(&[], Vec::as_slice)
}

/// Replaces every token of `tokens` in `s`. It touches nothing else, so serialized JSON and TSV
/// keep their structure.
pub fn scrub_tokens(s: &str, tokens: &[String]) -> String {
    let mut out = s.to_string();
    for token in tokens.iter().filter(|t| !t.is_empty()) {
        out = out.replace(token.as_str(), REDACTED);
    }
    out
}

/// Removes every `Authorization:` header value, to the end of its line. For one string (a cell,
/// a JSON string value) or free-form text; on serialized JSON or TSV it would cut the line's
/// closing quote or later columns, so those are scrubbed string by string before serialization.
pub fn redact_headers(s: &str) -> String {
    // ASCII lowercasing keeps byte offsets identical to `s`.
    let lower = s.to_ascii_lowercase();
    let mut out = String::with_capacity(s.len());
    let mut pos = 0;
    while let Some(found) = lower[pos..].find(AUTH_HEADER) {
        let value_start = pos + found + AUTH_HEADER.len();
        out.push_str(&s[pos..value_start]);
        let rest = &s[value_start..];
        let blanks = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        let line_end = rest.find(['\r', '\n']).unwrap_or(rest.len());
        out.push_str(&rest[..blanks]);
        out.push_str(REDACTED);
        pos = value_start + line_end;
    }
    out.push_str(&s[pos..]);
    out
}

fn has_header(s: &str) -> bool {
    s.to_ascii_lowercase().contains(AUTH_HEADER)
}

/// `redact_headers` on every string of `v`, at any depth: values and object keys. Keys that
/// become equal by masking are kept apart with `#2`, `#3`…, so no value is dropped; the order
/// of keys stays.
pub fn redact_header_values(v: &mut Value) {
    match v {
        Value::String(s) if has_header(s) => *s = redact_headers(s),
        Value::Array(items) => items.iter_mut().for_each(redact_header_values),
        Value::Object(map) => {
            map.values_mut().for_each(redact_header_values);
            if map.keys().any(|k| has_header(k)) {
                for (key, value) in std::mem::take(map) {
                    let masked = redact_headers(&key);
                    let mut name = masked.clone();
                    let mut n = 2;
                    while map.contains_key(&name) {
                        name = format!("{masked}#{n}");
                        n += 1;
                    }
                    map.insert(name, value);
                }
            }
        }
        _ => {}
    }
}

/// Free-form text (errors, warnings, summaries) without the tokens and header values.
pub fn redact_text(s: &str, tokens: &[String]) -> String {
    redact_headers(&scrub_tokens(s, tokens))
}

/// `redact_text` for `token` and every known secret of the process: what a `Client` writes to
/// stderr itself (warnings, summaries, errors) is masked for both token sources, not only for
/// the token in use.
pub fn redact_token(s: &str, token: &str) -> String {
    let mut tokens = vec![token.to_string()];
    tokens.extend(known_secrets().iter().cloned());
    // The longest first, in case one token is a part of another.
    tokens.sort_by_key(|t| std::cmp::Reverse(t.len()));
    redact_text(s, &tokens)
}

/// Keeps only the known, harmless fields of a management app object; non-objects pass through.
pub fn allowlist_app(v: &Value) -> Value {
    match v {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(key, _)| APP_FIELDS.contains(&key.as_str()))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect::<Map<String, Value>>(),
        ),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn secrets_filter_redacts_nested() {
        let mut v = json!({"applications":[{"id":1,"api_key128":"k","import_token":"t",
            "nested":{"post_api_key":"p","clientSecret":"s","password":"x"}}]});
        redact_secrets(&mut v);
        let app = &v["applications"][0];
        assert_eq!(app["id"], json!(1));
        for value in [
            &app["api_key128"],
            &app["import_token"],
            &app["nested"]["post_api_key"],
            &app["nested"]["clientSecret"],
            &app["nested"]["password"],
        ] {
            assert_eq!(value, &json!("<redacted>"));
        }
    }

    #[test]
    fn secrets_filter_redacts_single_object_shape() {
        let mut v =
            json!({"application":{"id":1234567,"api_key128":"k","ApiKey":"a","name":"Demo"}});
        redact_secrets(&mut v);
        assert_eq!(
            v,
            json!({"application":{"id":1234567,"api_key128":"<redacted>","ApiKey":"<redacted>","name":"Demo"}})
        );
    }

    #[test]
    fn secrets_filter_redacts_whole_value_under_secret_key() {
        let mut v = json!({"tokens":[{"value":"a"}],"list":[[{"Access_Token":"b"}]]});
        redact_secrets(&mut v);
        assert_eq!(
            v,
            json!({"tokens":"<redacted>","list":[[{"Access_Token":"<redacted>"}]]})
        );
    }

    #[test]
    fn secrets_filter_keeps_innocent_keys() {
        let mut broad = json!({"tokens_count":3});
        redact_secrets(&mut broad);
        assert_eq!(broad, json!({"tokens_count":"<redacted>"}));

        let mut innocent = json!({"name":"api"});
        redact_secrets(&mut innocent);
        assert_eq!(innocent, json!({"name":"api"}));
    }

    #[test]
    fn secrets_filter_redacts_secret_query_parameters() {
        let mut v = json!({"partners":[{"postback_url":"https://x.example/p?a=1&token=abc&b=2",
            "other":"https://x.example/p?api_key=k1#frag&secret=s1","macro":"https://x.example/?token={token}",
            "plain":"https://x.example/path","text":"a & b ? c","access":"a=1&b=2"}]});
        redact_secrets(&mut v);
        assert_eq!(
            v,
            json!({"partners":[{"postback_url":"https://x.example/p?a=1&token=<redacted>&b=2",
                "other":"https://x.example/p?api_key=<redacted>#frag&secret=<redacted>",
                "macro":"https://x.example/?token=<redacted>",
                "plain":"https://x.example/path","text":"a & b ? c","access":"a=1&b=2"}]})
        );

        for (input, expected) in [
            (
                "https://x.example/token=abc/path?x=1",
                "https://x.example/token=abc/path?x=1",
            ),
            (
                "https://x.example/token=abc/path?x=1&secret=s",
                "https://x.example/token=abc/path?x=1&secret=<redacted>",
            ),
            ("Tap & Hold", "Tap & Hold"),
            ("a&token=x", "a&token=<redacted>"),
            ("?token=a?b&c=1", "?token=<redacted>&c=1"),
            ("?my-token[0]=a#f", "?my-token[0]=<redacted>#f"),
            ("?to ken=a&=b", "?to ken=a&=b"),
        ] {
            let mut v = json!(input);
            redact_secrets(&mut v);
            assert_eq!(v, json!(expected), "{input}");
        }
    }

    #[test]
    fn secrets_filter_decodes_query_names() {
        for (input, expected) in [
            (
                "https://demo.invalid/path?api%5Fkey=synthetic&x=2",
                "https://demo.invalid/path?api%5Fkey=<redacted>&x=2",
            ),
            (
                "https://demo.invalid/?a=1&%74oken=synthetic#f",
                "https://demo.invalid/?a=1&%74oken=<redacted>#f",
            ),
            (
                "?API%5fKEY=a&pass%77ord=b",
                "?API%5fKEY=<redacted>&pass%77ord=<redacted>",
            ),
            // Decoded once, as a server would; malformed escapes are plain text.
            ("?%2574oken=a", "?%2574oken=a"),
            ("?tok%en=a&x%=1&%zz=2", "?tok%en=a&x%=1&%zz=2"),
            ("?name%5Fx=a", "?name%5Fx=a"),
            // The whole name counts, whatever legal characters it holds.
            (
                "?access+%74oken=synthetic&x=3",
                "?access+%74oken=<redacted>&x=3",
            ),
            (
                "?access%20%74oken=synthetic",
                "?access%20%74oken=<redacted>",
            ),
            ("?x:secret=abc&y=1", "?x:secret=<redacted>&y=1"),
            (
                "?a=1;x!password(1)=abc;b=2&c=3",
                "?a=1;x!password(1)=<redacted>&c=3",
            ),
            ("?q=1&кл%74oken=abc", "?q=1&кл%74oken=<redacted>"),
            // Unrelated pairs and their spelling stay; prose is not a pair.
            ("?a+b=1&c%20d=2;e:f=3", "?a+b=1&c%20d=2;e:f=3"),
            (
                "note; token = 5, a &token =1",
                "note; token = 5, a &token =1",
            ),
            ("?token", "?token"),
        ] {
            let mut v = json!(input);
            redact_secrets(&mut v);
            assert_eq!(v, json!(expected), "{input}");
        }
    }

    #[test]
    fn scrub_tokens_replaces_each_and_nothing_else() {
        let tokens = ["abc123".to_string(), String::new(), "zz9".to_string()];
        assert_eq!(
            scrub_tokens("{\"a\":\"abc123\",\"b\":\"Authorization: zz9\"}", &tokens),
            "{\"a\":\"<redacted>\",\"b\":\"Authorization: <redacted>\"}"
        );
        assert_eq!(
            scrub_tokens("Authorization: other", &tokens),
            "Authorization: other"
        );
        assert_eq!(scrub_tokens("plain", &[]), "plain");
    }

    #[test]
    fn header_values_are_scrubbed_inside_strings_only() {
        let mut v = json!({"events":[{"name":"Authorization: Bearer something"},{"name":"Second"}],
            "note":"a\nauthorization: x y\nb","n":1});
        redact_header_values(&mut v);
        assert_eq!(
            v,
            json!({"events":[{"name":"Authorization: <redacted>"},{"name":"Second"}],
                "note":"a\nauthorization: <redacted>\nb","n":1})
        );
    }

    #[test]
    fn header_keys_are_masked_without_dropping_values() {
        let mut v = json!({
            "Authorization: Bearer one": 1,
            "plain": {"authorization: two": [{"Authorization: three": "x"}]},
            "Authorization: Bearer four": 4,
            "Authorization: <redacted>#2": 5,
        });
        redact_header_values(&mut v);
        assert_eq!(
            serde_json::to_string(&v).unwrap(),
            r#"{"Authorization: <redacted>":1,"plain":{"authorization: <redacted>":[{"Authorization: <redacted>":"x"}]},"Authorization: <redacted>#2":4,"Authorization: <redacted>#3":5}"#
        );
    }

    #[test]
    fn redact_token_in_message() {
        let out = redact_token("401 for OAuth abc123 Authorization: OAuth abc123", "abc123");
        assert!(!out.contains("abc123"), "{out}");
        assert!(out.contains("<redacted>"), "{out}");
    }

    #[test]
    fn redact_token_strips_authorization_header_value() {
        let out = redact_token(
            "GET /x\r\nAUTHORIZATION:  OAuth other-value\r\nHost: h\nauthorization: Bearer zz",
            "abc123",
        );
        assert_eq!(
            out,
            "GET /x\r\nAUTHORIZATION:  <redacted>\r\nHost: h\nauthorization: <redacted>"
        );
    }

    #[test]
    fn redact_token_empty_token_leaves_text() {
        assert_eq!(redact_token("plain text", ""), "plain text");
    }

    #[test]
    fn allowlist_drops_unknown_fields() {
        let app = json!({"id":1234567,"name":"Demo","time_zone_name":"Europe/Moscow",
            "team_id":5,"organization_id":6,"uid":7,"api_key128":"k","import_token":"t"});
        assert_eq!(
            allowlist_app(&app),
            json!({"id":1234567,"name":"Demo","time_zone_name":"Europe/Moscow"})
        );
    }

    #[test]
    fn allowlist_passes_non_objects_through() {
        assert_eq!(allowlist_app(&json!([1, 2])), json!([1, 2]));
    }
}
