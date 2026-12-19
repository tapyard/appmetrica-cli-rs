//! The only module that talks HTTP, and only with GET.

use std::io::Read;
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
/// Total time cap of a JSON request, body included.
const JSON_TIMEOUT: Duration = Duration::from_secs(60);
/// A raw body (a Logs export) has no total time cap, only this much silence per read.
const RAW_READ_TIMEOUT: Duration = Duration::from_secs(60);

pub struct Client {
    agent: Agent,
    host: String,
    token: String,
}

impl Client {
    pub fn new(settings: &Settings, token: String) -> Client {
        Client::with_timeout(settings, token, JSON_TIMEOUT)
    }

    /// `new` with another total time cap for JSON requests (tests shorten it).
    fn with_timeout(settings: &Settings, token: String, json_timeout: Duration) -> Client {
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
            .timeout_global(Some(json_timeout))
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

    /// The same agent and token for another, already validated base URL.
    pub fn with_base(&self, base: &str) -> Client {
        Client {
            agent: self.agent.clone(),
            host: base.trim_end_matches('/').to_string(),
            token: self.token.clone(),
        }
    }

    /// `s` with the token and any `Authorization:` value masked.
    pub fn redact(&self, s: &str) -> String {
        redact_token(s, &self.token)
    }

    /// One GET with no retry and no status mapping; the body is read as a stream (gzip decoded)
    /// with no size cap and no total time cap, only `RAW_READ_TIMEOUT` per read.
    pub fn get_raw(
        &self,
        path: &str,
        query: &[(&str, String)],
        headers: &[(&str, String)],
    ) -> Result<RawResponse, AppError> {
        self.get_raw_within(path, query, headers, None)
            .map(|r| r.expect("no response-header bound, so no `None`"))
    }

    /// `get_raw` whose response headers must arrive `within` (when given): `Ok(None)` when they
    /// did not. A body that started arriving is streamed with no total cap, as in `get_raw`.
    pub fn get_raw_within(
        &self,
        path: &str,
        query: &[(&str, String)],
        headers: &[(&str, String)],
        within: Option<Duration>,
    ) -> Result<Option<RawResponse>, AppError> {
        let mut request = self
            .agent
            .get(format!("{}{}", self.host, path))
            .config()
            .timeout_global(None)
            .timeout_per_read(Some(RAW_READ_TIMEOUT))
            .timeout_recv_response(within)
            .build()
            .header("Authorization", format!("OAuth {}", self.token))
            .query_pairs(query.iter().map(|(k, v)| (*k, v.as_str())));
        for (name, value) in headers {
            request = request.header(*name, value);
        }
        let response = match request.call() {
            Err(ureq::Error::Timeout(ureq::Timeout::RecvResponse)) if within.is_some() => {
                return Ok(None);
            }
            other => other.map_err(|e| self.redact_error(transport_error(e)))?,
        };
        Ok(Some(RawResponse {
            status: response.status().as_u16(),
            response,
        }))
    }

    /// The API's error text of a raw response (as in `get_json` errors), secrets filtered and the
    /// token redacted; whole, so the caller can scan it before cutting it with `excerpt`.
    pub fn error_message(&self, raw: &mut RawResponse) -> String {
        api_message(&mut raw.response, &self.token)
    }

    fn redact_error(&self, e: AppError) -> AppError {
        AppError {
            message: self.redact(&e.message),
            hint: e.hint.map(|h| self.redact(&h)),
            ..e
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
            .map_err(|e| self.redact_error(e))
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

/// A response whose status the caller interprets; the body is a stream.
pub struct RawResponse {
    pub status: u16,
    response: Response<ureq::Body>,
}

impl RawResponse {
    /// The first value of header `name` (case-insensitive), if it is text.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.response.headers().get(name)?.to_str().ok()
    }

    /// The body, gzip decoded, read as it arrives. A connection closed before the announced
    /// length is a read error.
    pub fn body(&mut self) -> impl Read + '_ {
        self.response.body_mut().as_reader()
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
/// clipping later cannot split a secret. A body that is JSON by its type or its look but does
/// not parse is not shown at all: the secrets filter works on parsed keys, and the text of a
/// broken object can hold a write credential.
fn api_message(response: &mut Response<ureq::Body>, token: &str) -> String {
    let json_type = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.to_ascii_lowercase().contains("json"));
    let text = response
        .body_mut()
        .with_config()
        .limit(BODY_LIMIT)
        .read_to_string()
        .unwrap_or_default();
    // A byte order mark is not JSON whitespace: with it a valid body would not parse.
    let body = text.trim_start_matches('\u{feff}');
    let message = match serde_json::from_str::<Value>(body) {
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
        Err(_) if json_type || looks_like_json(body) => {
            format!("unparseable error body ({} bytes) suppressed", text.len())
        }
        Err(_) => {
            let mut value = Value::String(body.to_string());
            redact_secrets(&mut value);
            value.as_str().unwrap_or_default().to_string()
        }
    };
    redact_token(&message, token)
}

/// Text that starts like a JSON document or holds a quoted key (`"name":`) anywhere.
fn looks_like_json(text: &str) -> bool {
    let quoted_key = || {
        text.match_indices('"')
            .any(|(i, _)| text[i + 1..].trim_start().starts_with(':'))
    };
    text.trim_start().starts_with(['{', '[']) || quoted_key()
}

/// At most `EXCERPT_CHARS` of `message` for display. Server text may carry terminal escape
/// sequences; only tabs survive among control chars.
pub fn excerpt(message: &str) -> String {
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
    use std::io::Write;
    use std::net::TcpListener;
    use std::thread::{self, JoinHandle};

    const TOKEN: &str = "unit-test-token";

    /// A one-shot HTTP server: answers the first request with `response`, returns its head.
    fn serve(response: Vec<u8>) -> (Client, JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let settings = Settings {
            host: format!("http://{}", listener.local_addr().unwrap()),
            app: Ok(None),
            no_proxy: true,
        };
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut head = Vec::new();
            let mut buf = [0; 1024];
            while !head.ends_with(b"\r\n\r\n") {
                let n = stream.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                head.extend_from_slice(&buf[..n]);
            }
            stream.write_all(&response).unwrap();
            String::from_utf8_lossy(&head).to_ascii_lowercase()
        });
        (Client::new(&settings, TOKEN.to_string()), server)
    }

    fn reply(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
        let mut out = format!(
            "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .into_bytes();
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn get_raw_one_attempt_no_status_mapping() {
        let (client, server) = serve(reply("503 Busy", "", b"busy"));
        let mut raw = client
            .get_raw(
                "/logs/v1/export/events.csv",
                &[
                    ("application_id", "1234567".into()),
                    ("fields", "a b".into()),
                ],
                &[
                    ("Accept", "*/*".into()),
                    ("Cache-Control", "no-cache".into()),
                ],
            )
            .unwrap();
        assert_eq!(raw.status, 503);
        let mut text = String::new();
        raw.body().read_to_string(&mut text).unwrap();
        assert_eq!(text, "busy");
        let head = server.join().unwrap();
        assert!(head.starts_with(
            "get /logs/v1/export/events.csv?application_id=1234567&fields=a%20b http/1.1\r\n"
        ));
        assert!(head.contains("\r\naccept: */*\r\n"), "{head}");
        assert!(head.contains("\r\ncache-control: no-cache\r\n"), "{head}");
        assert!(head.contains(&format!("\r\nauthorization: oauth {TOKEN}\r\n")));
    }

    /// Serves `head` then `chunks` with a pause before each chunk.
    fn dribble(head: String, chunks: Vec<Vec<u8>>, pause: Duration) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0; 4096];
            let _ = stream.read(&mut buf);
            stream.write_all(head.as_bytes()).unwrap();
            for chunk in chunks {
                thread::sleep(pause);
                if stream.write_all(&chunk).is_err() {
                    return;
                }
            }
        });
        url
    }

    #[test]
    fn get_raw_has_no_total_timeout() {
        let chunks: Vec<Vec<u8>> = (0..6)
            .map(|_| b"    ".to_vec())
            .chain([b"{}".to_vec()])
            .collect();
        let len: usize = chunks.iter().map(Vec::len).sum();
        let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n");
        let client_for = |url: String| {
            let settings = Settings {
                host: url,
                app: Ok(None),
                no_proxy: true,
            };
            Client::with_timeout(&settings, TOKEN.to_string(), Duration::from_millis(300))
        };
        let pause = Duration::from_millis(100);
        // The body takes ~700 ms: past the JSON cap, but every read is quick.
        let url = dribble(head.clone(), chunks.clone(), pause);
        let mut raw = client_for(url).get_raw("/x", &[], &[]).unwrap();
        let mut body = Vec::new();
        raw.body().read_to_end(&mut body).unwrap();
        assert_eq!(body.len(), len);
        // The same body through a JSON request hits the cap: the cap is real.
        let url = dribble(head, chunks, pause);
        let err = client_for(url).get_json("/x", &[]).unwrap_err();
        assert_eq!(err.kind, crate::error::ErrorKind::Network, "{err}");
    }

    #[test]
    fn get_raw_streams_gzip_body_and_reads_headers() {
        let plain = b"a,b\n1,\"x\ny\"\n".repeat(1000);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(&plain).unwrap();
        let body = gz.finish().unwrap();
        let (client, server) = serve(reply(
            "200 OK",
            "Content-Encoding: gzip\r\nShards-Unavailable: 0\r\n",
            &body,
        ));
        let mut raw = client.get_raw("/x", &[], &[]).unwrap();
        assert_eq!(raw.header("shards-unavailable"), Some("0"));
        assert_eq!(raw.header("SHARDS-UNAVAILABLE"), Some("0"));
        assert_eq!(raw.header("x-missing"), None);
        let mut got = Vec::new();
        raw.body().read_to_end(&mut got).unwrap();
        assert_eq!(got, plain);
        server.join().unwrap();
    }

    #[test]
    fn get_raw_error_text_and_transport_errors_redacted() {
        let body =
            format!(r#"{{"errors":[{{"message":"bad field x{TOKEN}"}},{{"message":"two"}}]}}"#);
        let (client, server) = serve(reply("400 Bad Request", "", body.as_bytes()));
        let mut raw = client.get_raw("/x", &[], &[]).unwrap();
        assert_eq!(client.error_message(&mut raw), "bad field x<redacted>; two");
        server.join().unwrap();

        let settings = Settings {
            host: "http://127.0.0.1:9".to_string(),
            app: Ok(None),
            no_proxy: true,
        };
        let client = Client::new(&settings, TOKEN.to_string());
        let err = client
            .get_raw(&format!("/{TOKEN}"), &[], &[])
            .err()
            .unwrap();
        assert_eq!(err.kind, crate::error::ErrorKind::Network);
        assert!(!err.message.contains(TOKEN));
    }

    #[test]
    fn with_base_keeps_token() {
        let (other, server) = serve(reply("200 OK", "", b"{}"));
        let settings = Settings {
            host: "https://api.example.com".to_string(),
            app: Ok(None),
            no_proxy: true,
        };
        let client =
            Client::new(&settings, TOKEN.to_string()).with_base(&format!("{}/", other.host));
        assert_eq!(
            client.get_json("/push/v1/x", &[]).unwrap(),
            serde_json::json!({})
        );
        let head = server.join().unwrap();
        assert!(head.starts_with("get /push/v1/x http/1.1"), "{head}");
        assert!(head.contains(&format!("authorization: oauth {TOKEN}")));
    }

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
