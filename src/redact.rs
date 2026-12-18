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
        Value::String(s) if s.contains(['?', '&']) => *s = redact_query_secrets(s),
        _ => {}
    }
}

/// In URL-like text, replaces the value of every secret-looking query pair, e.g.
/// `?token=abc&b=2` → `?token=<redacted>&b=2`. A pair starts right after `?` or `&` (text before
/// the first of them, such as a URL path, is never a pair), its name is non-empty and made of
/// `[A-Za-z0-9_.-[]]`, and its value ends at the next `&`, `#` or the end of the string.
fn redact_query_secrets(s: &str) -> String {
    let is_name_char = |c: char| c.is_ascii_alphanumeric() || "_.-[]".contains(c);
    let mut out = String::with_capacity(s.len());
    let mut pos = 0;
    while let Some(found) = s[pos..].find(['?', '&']) {
        // The delimiters are ASCII, so these offsets are char boundaries.
        let name_start = pos + found + 1;
        out.push_str(&s[pos..name_start]);
        let rest = &s[name_start..];
        let name_len = rest.find(|c| !is_name_char(c)).unwrap_or(rest.len());
        let name = &rest[..name_len];
        if name_len > 0 && rest[name_len..].starts_with('=') && is_secret_key(name) {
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

/// Removes the token value and every `Authorization:` header value (to end of line) from `s`.
pub fn redact_token(s: &str, token: &str) -> String {
    let s = if token.is_empty() {
        s.to_string()
    } else {
        s.replace(token, REDACTED)
    };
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
