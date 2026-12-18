# appmetrica-cli-rs Phase 1 — Foundation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A working, published-to-GitHub skeleton: GET-only client with auth, config, retries, redaction and the secrets filter; TSV/JSON output and exit codes; the test fake and test-data generators; every Management GET command, `logs status` and `get`; CI on three OSes with gitleaks.

**Architecture:** One binary crate, no `lib.rs`. `client.rs` is the only module that does HTTP and exposes only GET. Every command builds a `Table` (or a raw JSON value) and hands it to `output.rs`. Every failure is an `AppError` whose kind maps to the exit code.

**Tech Stack:** Rust edition 2024, MSRV 1.89; `clap` (derive), `serde`, `serde_json`, `toml`, `anyhow`, `csv`, `chrono`, `ureq` 3 (`default-features = false`, features `rustls-no-provider`, `rustls-webpki-roots`, `gzip`, `json`), `rustls` 0.23 (`default-features = false`, `ring`, `std`, `tls12`); dev: `assert_cmd`, `tempfile`, `predicates`, `rand` (seeded `StdRng`), optionally `fake`.

**Spec:** [`docs/superpowers/specs/2026-12-18-appmetrica-cli-rs-design.md`](../specs/2026-12-18-appmetrica-cli-rs-design.md) — §2, §4 (public content, §4.1 management rows, `get`), §5, §6, §9, §10 (CI), §11.

## Global Constraints

- Crate and binary name `appmetrica-cli-rs`; MIT; README says unofficial, not affiliated with Yandex.
- GET only. `clippy.toml` `disallowed-methods` bans `ureq::Agent::post`, `put`, `patch`, `delete`, `ureq::post`, `ureq::put`, `ureq::patch`, `ureq::delete`; CI runs `cargo clippy --all-targets --locked -- -D warnings`.
- Token sources, first hit wins: `APPMETRICA_TOKEN`, then `<config>/appmetrica-cli-rs/token.json`. Nothing else. `<config>` = `$XDG_CONFIG_HOME` or `~/.config` on macOS/Linux, `%APPDATA%` on Windows. Files 0600 on Unix.
- Default host `https://api.appmetrica.yandex.ru`; `APPMETRICA_HOST` and `--host` override; `APPMETRICA_APP` and `default_app` give the app; `APPMETRICA_NO_PROXY=1` disables proxy use.
- No token value on stdout, stderr, in errors, logs or suggested command lines.
- Secrets filter on every JSON body in every mode: keys `api_key128`, `import_token`, `post_api_key` or matching `(?i)(token|secret|password|api_?key)` become `"<redacted>"`.
- Exit codes: 0 ok, 2 usage, 3 no/invalid token or no access, 4 API rejected, 5 quota, 6 export still preparing, 7 network.
- Nothing of the owner's products in committed files: placeholder app id `1234567`, generic event names. Tests and checked-in fixtures use generated data only.
- `Cargo.lock` committed; every cargo command in CI and scripts uses `--locked`.

## Review Focus

- Token leakage through an error path: a 401 body or a ureq transport error that echoes the request → `redact_token` covers every `AppError` message; test sends the token back in a 401 body and asserts stderr lacks it.
- A management object nested inside an array or a second level (`{"applications":[{"import_token":…}]}`, `{"application":{"api_key128":…}}`) → the filter recurses through objects and arrays; tested with both shapes.
- Proxy env pointing to a dead proxy on a machine where AppMetrica works directly → `APPMETRICA_NO_PROXY=1` bypasses it; tested by setting `HTTPS_PROXY=http://127.0.0.1:1` and the flag against the fake.
- Missing `--app` everywhere → exit 2 with `hint: pass --app <id> or set APPMETRICA_APP`, never a request with an empty id.
- Non-JSON or empty body with status 200 (proxy page, cut stream) → exit 7 `network: unexpected response`, not a panic.

---

### Task 1: Repository scaffold, gitleaks and CI

**Files:**
- Create: `Cargo.toml`, `Cargo.lock`, `src/main.rs`, `clippy.toml`, `rustfmt.toml` (empty or edition only), `LICENSE`, `README.md`, `.gitleaks.toml`, `scripts/hooks/pre-commit`, `.github/workflows/ci.yml`
- Modify: `.gitignore` (already ignores `/target`, `.env`, `/local/`, `*.part`)

- [ ] **Step 1:** `cargo init --name appmetrica-cli-rs`; set `edition = "2024"`, `rust-version = "1.89"`, `description`, `license = "MIT"`, `repository = "https://github.com/tapyard/appmetrica-cli-rs"`, `keywords = ["appmetrica", "analytics", "cli", "yandex"]`, `categories = ["command-line-utilities"]`, `[profile.release] strip = true, lto = "thin"`. Dependencies as in Tech Stack (copy the ureq/rustls feature lines exactly).
- [ ] **Step 2:** `.gitleaks.toml`: `[extend] useDefault = true` plus rule `id = "owner-product-name"`, `regex = '''(?i)l[o]{2}ky'''`. `scripts/hooks/pre-commit`: `gitleaks git --pre-commit --staged --config .gitleaks.toml`, then the same with `--config local/gitleaks-private.toml` when that file exists. README "Development" line: `git config core.hooksPath scripts/hooks`.
- [ ] **Step 3:** Verify the rule: create a scratch file containing the product name in lowercase, run `gitleaks dir <scratch> --config .gitleaks.toml` → one finding; run it on the repo → no leaks. Remove the scratch file.
- [ ] **Step 4:** `ci.yml` on push and pull_request: job `checks` on `ubuntu-latest`, `macos-latest`, `windows-latest`: `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`, `cargo test --locked`; job `gitleaks` on ubuntu: `gitleaks/gitleaks-action@v2` with `GITLEAKS_CONFIG: .gitleaks.toml` over full history (`fetch-depth: 0`).
- [ ] **Step 5:** Create the public GitHub repo and push: `gh repo create tapyard/appmetrica-cli-rs --public --source . --remote origin`, push `main`, push the phase branch. Confirm CI is green on all three OSes (`gh run watch` is fine inside the phase).
- [ ] **Step 6:** Commit: `chore: scaffold crate, gitleaks and CI`.

### Task 2: Errors, exit codes and redaction

**Files:**
- Create: `src/error.rs`, `src/redact.rs`
- Test: unit tests in both files

**Interfaces:**
- Produces: `pub enum ErrorKind { Usage, Token, Api, Quota, Preparing, Network }` with `fn exit_code(self) -> i32` (2,3,4,5,6,7); `pub struct AppError { pub kind: ErrorKind, pub message: String, pub hint: Option<String> }` with constructors `AppError::usage(msg)`, `::token(msg)`, `::api(msg)`, `::quota(msg)`, `::preparing(msg)`, `::network(msg)` and `fn with_hint(self, hint) -> Self`; `impl Display` → `error: <kind>: <message>` and, when set, a second line `hint: <hint>`.
- Produces: `pub fn redact_secrets(v: &mut serde_json::Value)`; `pub fn redact_token(s: &str, token: &str) -> String` (replaces the token and any `Authorization: …` header value with `<redacted>`); `pub fn allowlist_app(v: &serde_json::Value) -> serde_json::Value` keeping only `id`, `name`, `owner_login`, `permission`, `permission_date`, `time_zone_name`, `time_zone_offset`, `create_date`, `bundle_id`, `category`, `label`, `label_id`, `gdpr_agreement_accepted`, `hide_address`, `features` (an allowlist, so fields Yandex adds later never leak; `team_id`, `organization_id`, `uid` stay out).

- [ ] **Step 1: failing tests:** `secrets_filter_redacts_nested` — input `{"applications":[{"id":1,"api_key128":"k","import_token":"t","nested":{"post_api_key":"p","clientSecret":"s","password":"x"}}]}` → every listed value equals `"<redacted>"`, `id` stays `1`; `secrets_filter_keeps_innocent_keys` — `{"tokens_count":3}` is redacted (the pattern is intentionally broad; assert it is) while `{"name":"api"}` is untouched; `redact_token_in_message` — `redact_token("401 for OAuth abc123 Authorization: OAuth abc123", "abc123")` contains no `abc123`; `exit_codes` — each kind maps to its number.
- [ ] **Step 2:** Run `cargo test redact error` → FAIL.
- [ ] **Step 3:** Implement. Key match is on the object key, case-insensitive, recursively through arrays and objects.
- [ ] **Step 4:** `cargo test` → PASS. Commit `feat: error kinds, exit codes and redaction`.

### Task 3: Config and token resolution

**Files:**
- Create: `src/config.rs`, `src/auth.rs`
- Test: unit tests; `tests/cli_auth.rs`

**Interfaces:**
- Produces: `pub fn config_dir() -> PathBuf` (honours `XDG_CONFIG_HOME`, `APPDATA`); `pub struct Config { pub default_app: Option<u64>, pub host: Option<String> }` with `Config::load() -> Result<Config, AppError>`; `pub struct Settings { pub host: String, pub app: Option<u64>, pub no_proxy: bool }` with `Settings::resolve(cli_host: Option<String>, cli_app: Option<u64>) -> Result<Settings, AppError>` (precedence flag > env > config > default).
- Produces: `pub enum TokenSource { Env, File(PathBuf) }`; `pub struct StoredToken { pub access_token: String, pub scope: Option<String>, pub expires_at: Option<i64> }` (serde, file format `token.json`); `pub fn resolve_token() -> Result<(String, TokenSource), AppError>` → `AppError::token("no token")` with hint `set APPMETRICA_TOKEN or run: appmetrica-cli-rs auth set` when neither exists.
- Commands: `auth set` reads one line from stdin (never an argument), writes `token.json` 0600; `auth status` prints `source`, `scope`, `expires`, and `warning: token expires in N days` when ≤ 30, never the token; it then calls `GET /management/v1/applications` and prints `access: ok` or exits 3; `auth logout` deletes the file; `auth login` in this phase prints manual instructions (Phase 4 decides the real flow).

- [ ] **Step 1: failing tests:** `env_wins_over_file`, `file_used_when_env_absent`, `no_token_is_exit_3_with_hint`, `auth_set_writes_0600_and_never_echoes` (Unix-only `#[cfg(unix)]` mode check; stdout/stderr lack the token), `auth_status_never_prints_token`, `settings_precedence_flag_env_config_default`. Tests set `XDG_CONFIG_HOME`/`APPDATA` to a `tempfile::TempDir`.
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement. **Step 4:** Run → PASS. Commit `feat: config and token resolution`.

### Task 4: GET-only client, test fake and generators

**Files:**
- Create: `src/client.rs`, `tests/support/mod.rs`, `tests/support/fake.rs`, `tests/support/gen.rs`, `tests/cli_client.rs`

**Interfaces:**
- Produces: `pub struct Client` with `Client::new(settings: &Settings, token: String) -> Client`; `pub fn get_json(&self, path: &str, query: &[(&str, String)]) -> Result<serde_json::Value, AppError>` (secrets filter applied before return); `pub fn get_raw(&self, path: &str, query: &[(&str, String)], headers: &[(&str, String)]) -> Result<RawResponse, AppError>` where `pub struct RawResponse { pub status: u16, pub headers: Vec<(String, String)>, pub body: Box<dyn std::io::Read + Send> }`; `pub fn with_base(&self, base: &str) -> Client` (for the Push host in Phase 3).
- Behaviour: header `Authorization: OAuth <token>`; gzip on; user agent `appmetrica-cli-rs/<version>`; on 420/429 and 5xx retry after 1 s, 2 s, 4 s, then `Quota` (420/429) or `Network` (5xx); 401/403 → `Token` with hint `appmetrica-cli-rs auth status`; other 4xx → `Api` with the API `message` text; transport failure → `Network`. Every message goes through `redact_token`.
- Test support produces: `pub struct Fake` with `Fake::start(script: Vec<Reply>) -> Fake`, `fake.url() -> String`, `fake.requests() -> Vec<Recorded { method, path, query, headers }>`; `pub struct Reply { status: u16, headers: Vec<(String,String)>, body: Vec<u8>, gzip: bool, cut_after: Option<usize> }`; `gen::apps(seed: u64, n: usize) -> serde_json::Value` producing the management shape including write-credential fields; later phases add `gen::report`, `gen::logs_csv`, `gen::crashes_csv`.
- Shape check produces: `pub fn json_shape(v: &Value) -> BTreeSet<String>` (dotted key paths with JSON types, arrays as `[]`) and test `generated_apps_match_local_sample_shape` that loads `local/samples/management/applications.json` when present (skips with a printed note otherwise) and asserts the generated shape ⊇ the real shape.

- [ ] **Step 1: failing tests** (binary run with `APPMETRICA_HOST=<fake>` and `APPMETRICA_TOKEN=test-token-value`): `retries_429_then_ok`, `retries_5xx_then_network_exit_7`, `401_body_echoing_token_is_redacted` (stderr lacks `test-token-value`, exit 3), `400_api_message_exit_4`, `non_json_200_is_exit_7`, `gzip_body_decoded`, `no_proxy_flag_bypasses_dead_proxy`, and `suite_sends_only_get` — a test helper appends every recorded method to a shared file under `CARGO_TARGET_TMPDIR`; the last-named test (or a `tests/zz_get_only.rs` run) asserts it contains only `GET`. If test ordering cannot be guaranteed, assert per-test inside the fake (`Fake` panics on a non-GET) — that is the simpler choice.
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement client and support. **Step 4:** Run → PASS.
- [ ] **Step 5: real sample, local only:** with the token from the owner's `.env` (path in the builder brief), save `GET /management/v1/applications` into `local/samples/management/applications.json` (through the CLI's `get --raw` once Task 6 exists, or `curl` now — never print the token). Run the shape test → PASS against the real sample.
- [ ] **Step 6:** Commit `feat: GET-only client with retries, fake server and generators`.

### Task 5: Output engine

**Files:**
- Create: `src/output.rs`; Test: unit tests

**Interfaces:**
- Produces: `pub enum Cell { Str(String), Num(f64), Int(i64), Null }`; `pub struct Table { pub columns: Vec<String>, pub rows: Vec<Vec<Cell>>, pub totals: Option<Vec<Cell>>, pub footer: Vec<String> }`; `pub enum Mode { Tsv, Json, Raw }` from flags; `pub fn render(table: &Table, mode: Mode, out: &mut dyn Write) -> io::Result<()>`; `pub fn render_raw(v: &Value, out) ` (pretty JSON after the secrets filter).
- TSV: header line; tabs and newlines inside a cell become `\t`/`\n` escapes; numbers without trailing `.0`; `Null` empty; then one line `# ` + footer items joined by ` | ` when footer is non-empty. JSON: `{"columns":[…],"rows":[[…]],"totals":[…]|null,"meta":{"footer":[…]}}`.

- [ ] **Step 1: failing tests:** `tsv_escapes_tabs_and_newlines`, `tsv_footer_single_line`, `json_columnar_shape`, `integer_floats_render_without_fraction`. **Step 2–4:** FAIL → implement → PASS. Commit `feat: TSV and JSON output`.

### Task 6: Management commands, `logs status`, `get`

**Files:**
- Create: `src/cli.rs` (clap tree), `src/mgmt.rs`; Modify: `src/main.rs`; Test: `tests/cli_mgmt.rs`

**Interfaces:**
- Consumes: `Client`, `Settings`, `Table`, `allowlist_app`.
- Commands (global flags `--app`, `--json`, `--raw`, `--host`, `-q`): `apps`; `app [<id>]`; `app categories`; `partners`; `events-list` (`GET /v1/traffic/sources/events?appId=`; final name may change, record it); `certs` (`/management/v1/application/{id}/events_certs_fingerprints/android`); `logs status` (`/management/v1/logsapi/status`); `get <path> [--param k=v]…` (prints the filtered body; `--raw` implied).
- Every `--help` has an example using `--app 1234567`.

- [ ] **Step 1: failing tests** against generated bodies: `apps_table_has_no_write_credentials` (TSV and `--json` lack `api_key128`/`import_token` values and columns; `--raw` shows `<redacted>`), `get_filters_secrets`, `app_requires_app_id_exit_2_with_hint`, one test per command asserting the exact path and query sent.
- [ ] **Step 2–4:** FAIL → implement → PASS.
- [ ] **Step 5: live smoke (owner token, by hand, never in CI):** `auth status`, `apps`, `app <owner app>`, `logs status`, `app categories`, `partners`, `events-list`, `certs` — record only status codes and field behaviour in `docs/API-NOTES.md`; save bodies under `local/samples/management/`.
- [ ] **Step 6:** README: install-from-source line, token setup, command list so far. Commit `feat: management commands, logs status and get`.

## Verification Checklist

- [ ] `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`, `cargo test --locked` green locally.
- [ ] CI green on ubuntu, macos, windows; gitleaks job green on full history.
- [ ] `gitleaks dir . --config local/gitleaks-private.toml` from the main checkout → no leaks.
- [ ] A test proves only GET was sent; a test proves the token never reaches stderr.
- [ ] `cargo build --release --locked` binary size noted in the report.
