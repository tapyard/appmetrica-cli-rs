//! The only module that talks HTTP, and only with GET.

use std::sync::Arc;
use std::thread::sleep;
use std::time::Duration;

use serde_json::Value;
use ureq::Agent;
use ureq::http::Response;
use ureq::tls::TlsConfig;

use crate::catalog;
use crate::cli::split_ids;
use crate::config::Settings;
use crate::error::AppError;
use crate::redact::{redact_secrets, redact_token};

const RETRY_DELAYS: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];
const BODY_LIMIT: u64 = 256 * 1024 * 1024;
const EXCERPT_CHARS: usize = 200;

pub struct Client {
    agent: Agent,
    host: String,
    token: String,
}

impl Client {
    pub fn new(settings: &Settings, token: String) -> Client {
        // ring is the provider chosen for this crate; rustls 0.23.48 deprecated it (no post-quantum kx).
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let tls = TlsConfig::builder()
            .unversioned_rustls_crypto_provider(Arc::new(provider))
            .build();
        // Redirects keep ureq's default: followed, but `Authorization` is never resent.
        let agent = Agent::config_builder()
            .tls_config(tls)
            .http_status_as_error(false)
            .proxy(if settings.no_proxy {
                None
            } else {
                ureq::Proxy::try_from_env()
            })
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_global(Some(Duration::from_secs(60)))
            .user_agent(concat!("appmetrica-cli-rs/", env!("CARGO_PKG_VERSION")))
            .accept("application/json")
            .build()
            .new_agent();
        Client {
            agent,
            host: settings.host.clone(),
            token,
        }
    }

    /// GETs `path` and returns its JSON body after the secrets filter.
    pub fn get_json(&self, path: &str, query: &[(&str, String)]) -> Result<Value, AppError> {
        self.get(path, query, false)
    }

    /// `get_json` for `report`, `series` and `drill`: an HTTP 400 naming ids the catalog does
    /// not know gets `hint: nearest: …`.
    pub fn get_reporting_json(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<Value, AppError> {
        self.get(path, query, true)
    }

    fn get(&self, path: &str, query: &[(&str, String)], id_hints: bool) -> Result<Value, AppError> {
        self.fetch_json(path, query, id_hints)
            .map_err(|e| AppError {
                message: redact_token(&e.message, &self.token),
                hint: e.hint.map(|h| redact_token(&h, &self.token)),
                ..e
            })
    }

    fn fetch_json(
        &self,
        path: &str,
        query: &[(&str, String)],
        id_hints: bool,
    ) -> Result<Value, AppError> {
        let url = format!("{}{}", self.host, path);
        let mut attempt = 0;
        loop {
            let mut response = self
                .agent
                .get(&url)
                .header("Authorization", format!("OAuth {}", self.token))
                .query_pairs(query.iter().map(|(k, v)| (*k, v.as_str())))
                .call()
                .map_err(transport_error)?;
            let status = response.status().as_u16();
            let retryable = matches!(status, 420 | 429 | 500..=599);
            if retryable && attempt < RETRY_DELAYS.len() {
                sleep(RETRY_DELAYS[attempt]);
                attempt += 1;
                continue;
            }
            return match status {
                200..=299 => parse_body(&mut response),
                420 | 429 => Err(AppError::quota(format!(
                    "HTTP {status} after {} attempts",
                    attempt + 1
                ))),
                500..=599 => Err(AppError::network(format!(
                    "HTTP {status} after {} attempts",
                    attempt + 1
                ))),
                401 | 403 => Err(AppError::token(format!(
                    "HTTP {status}: {}",
                    excerpt(&api_message(&mut response, &self.token))
                ))
                .with_hint("appmetrica-cli-rs auth status")),
                _ => {
                    let message = api_message(&mut response, &self.token);
                    let error = AppError::api(format!("HTTP {status}: {}", excerpt(&message)));
                    Err(match id_hint(status, id_hints, &message, query) {
                        Some(hint) => error.with_hint(hint),
                        None => error,
                    })
                }
            };
        }
    }
}

/// The nearest-id hint for a reporting HTTP 400; nothing is scanned otherwise. It reads the full
/// text, as the excerpt may cut the rejected id.
/// A rejected id that the request named gets a suggestion of the kind it was sent as.
fn id_hint(status: u16, id_hints: bool, message: &str, query: &[(&str, String)]) -> Option<String> {
    if status != 400 || !id_hints {
        return None;
    }
    let param = |key: &str| {
        query
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.as_str())
    };
    let list = |key: &str| param(key).map_or_else(Vec::new, |v| split_ids(&[v.to_string()]));
    let (metrics, dimensions) = (list("metrics"), list("dimensions"));
    let request = catalog::request_ids(&metrics, &dimensions, param("sort"), param("filters"));
    catalog::rejected_ids_hint(message, &request)
}

fn transport_error(e: ureq::Error) -> AppError {
    match e {
        ureq::Error::BadUri(_) | ureq::Error::Http(_) => {
            AppError::usage(format!("invalid request URL: {e}"))
                .with_hint("check --host / APPMETRICA_HOST and the path")
        }
        _ => AppError::network(e.to_string()),
    }
}

fn parse_body(response: &mut Response<ureq::Body>) -> Result<Value, AppError> {
    let bytes = response
        .body_mut()
        .with_config()
        .limit(BODY_LIMIT)
        .read_to_vec()
        .map_err(transport_error)?;
    let mut value: Value = serde_json::from_slice(&bytes)
        .map_err(|_| AppError::network("unexpected response (body is not JSON)"))?;
    redact_secrets(&mut value);
    Ok(value)
}

/// The API's `errors[].message` texts joined by `; ` (they name the rejected value), else its
/// `message` field, else the body; whole, with secrets filtered and the token redacted, so that
/// clipping later cannot split a secret.
fn api_message(response: &mut Response<ureq::Body>, token: &str) -> String {
    let text = response
        .body_mut()
        .with_config()
        .limit(BODY_LIMIT)
        .read_to_string()
        .unwrap_or_default();
    let message = match serde_json::from_str::<Value>(&text) {
        Ok(mut value) => {
            redact_secrets(&mut value);
            let errors: Vec<&str> = value
                .get("errors")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|e| e.get("message").and_then(Value::as_str))
                .collect();
            if !errors.is_empty() {
                errors.join("; ")
            } else if let Some(message) = value.get("message").and_then(Value::as_str) {
                message.to_string()
            } else {
                value.to_string()
            }
        }
        Err(_) => {
            let mut value = Value::String(text);
            redact_secrets(&mut value);
            value.as_str().unwrap_or_default().to_string()
        }
    };
    redact_token(&message, token)
}

/// At most `EXCERPT_CHARS` of `message` for display. Server text may carry terminal escape
/// sequences; only tabs survive among control chars.
fn excerpt(message: &str) -> String {
    let excerpt: String = message
        .trim()
        .chars()
        .filter(|c| !c.is_control() || *c == '\t')
        .take(EXCERPT_CHARS)
        .collect();
    if excerpt.is_empty() {
        "no message".to_string()
    } else {
        excerpt
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_hint_scans_only_reporting_400s() {
        let message = "value: ym:ce:events; ym:ce:events; ym:ce:events; ym:ce:events";
        let calls = catalog::test_counters::reset();
        assert_eq!(id_hint(404, true, message, &[]), None);
        assert_eq!(id_hint(400, false, message, &[]), None);
        assert_eq!(calls(), (0, 0), "no scan, no search");
        assert_eq!(
            id_hint(400, true, message, &[]).as_deref(),
            Some("nearest: ym:ce:allEvents")
        );
        assert_eq!(calls(), (1, 1), "one scan, one search for duplicates");
    }
}
