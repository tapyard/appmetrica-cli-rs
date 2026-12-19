# appmetrica-cli-rs — design

- **Date:** 2026-12-18
- **Status:** approved by the owner 2026-12-18
- **Owner:** Denis Zamataev
- **Edition:** public. The owner keeps a full edition with usage evidence from the owner's projects and the owner's project integration; builders receive its path in their brief.
- **Marks:** *[owner]* = decided by the owner in the design conversation; *[call]* = the Lead's call, open to correction; *[builder]* = left to the builder, with the rule that decides it.

## 1. Intent

AI coding agents of the owner read **AppMetrica** (Yandex's mobile app analytics) while working on mobile apps: event volumes by version, crash groups, audience, raw event and crash rows. Until now they did it through a general Yandex Metrica tool server and, for raw rows, hand-written `curl` loops against the Logs API.

The owner wants a **standalone Rust CLI for AppMetrica that replaces that tool server for AppMetrica work**, because *[owner]*:

- the existing tool server is mostly about Yandex Metrica (web); the owner mostly uses AppMetrica;
- a tool server has to be attached to every project, and most tasks do not need it;
- a project runbook should be able to say "agents may read AppMetrica when they need to, with this ready CLI" and point at instructions and examples.

Success: in any project, an agent asked «проверь в метрике», «глянь в аппметрике», "check in AppMetrica" finds the skill, installs the CLI if missing, and answers with correct numbers without guessing ids, writing polling scripts or handling the token itself.

### 1.1 Failures seen in real use

- E1. Metric ids guessed and rejected (`400 … Incorrectly specified metric … error code: 4002`).
- E2. Each session wrote its own Logs API polling loop (202 handling, sleeps, retries) and read the OAuth token into a shell variable.
- E3. Logs field names guessed wrong (`mobile_carrier`, `google_aaid`, `os_api_level`).
- E4. Indented JSON with full ids per row: a 50-row 4-column report is ~12 k chars against ~2.3 k as TSV.
- E5. Typical requests: one app id; `accuracy=full`; metrics `ym:ce:allEvents|users|devices`, `ym:cr:crashes|crashDevices`, `ym:ge:users`; dimensions `eventLabel`, `appVersionDetails`, `buildNumber`, `paramsLevel1/2`, `operatingSystemInfo`; filters by event-name prefix, version, build, OS.

## 2. Goals, non-goals, anti-goals

**Goals**

- G1 *[owner]* Cover the **whole AppMetrica API, read-only**: every GET endpoint of Reporting, Logs, Data Stream, Management and Push. Post API has no read endpoints and is not covered (stated in the README).
- G2 *[owner]* One binary without Node or any runtime; works in any agent (Claude Code, Codex, others) and on any machine (owner's Macs, the CI Mac, Linux, **Windows**).
- G3 *[owner]* Sign-in by a token from an environment variable (plus a file, §6).
- G4 *[owner]* Logs API is first-class: polling, retries, streaming to a file, every export table.
- G5 *[owner]* Published on **crates.io** and as **prebuilt binaries in GitHub Releases for Windows, macOS and Linux**, built by GitHub Actions; installable without Rust.
- G6 *[owner]* The repo ships a skill `appmetrica-cli-rs`, installable through the skills installer globally or project-locally, triggered by Russian and English "check AppMetrica" phrasings.
- G8 *[call]* The CLI teaches an agent by itself: `--help` with examples, `guide`, offline `catalog`, errors that name the next command.

**Non-goals**

- Any write: creating, changing or deleting apps, grants, Android certificate fingerprints, Data Stream settings, Post API imports, Push sending *[owner, O4]*. The undocumented Logs `cancel` (a POST) is out as well *[call]*.
- Web Yandex Metrica *[owner]*.
- Local analytics store, SQL, funnels *[call]*: agents analyse exports with their own tools.
- **The CLI knows nothing about other tools** *[owner]*: no reading of another tool's token file or config, no other tool's names in code, help, guide or skill.

**Anti-goals** (failure even if it works)

- The CLI sends anything but GET, or exposes a write credential (`api_key128`, `import_token`, `post_api_key`).
- A token appears on stdout, stderr, in an error message, a log or a command line the CLI suggests.
- Wrong numbers silently: sampled data, truncated rows, stale or partial Logs exports without a visible note.
- The skill duplicates knowledge that the binary owns and drifts from it.

## 3. Approaches considered

| | Approach | Trade-off | Verdict |
|---|---|---|---|
| O1 | **Task-shaped CLI with built-in knowledge** (typed commands, embedded catalog and guide, compact TSV) + thin skill | More code (est. 2.5–3.5 k lines), catalog to regenerate per release | **Picked** *[owner]*, with full read-only API coverage *[owner, O4]* |
| O2 | Thin API mirror (`appmetrica-cli-rs get <path>`) + Logs poller, knowledge in the skill | ~600 lines; fixes E2 but not E1, E3, E4; skill grows and drifts | Rejected; kept as the `get` escape hatch inside O1 |
| O3 | CLI with a local store (DuckDB/SQLite, SQL, funnels) | A second product; C/C++ builds on every target | Rejected |



## 4. Product shape

**Public repo content** *[owner]*: nothing of the owner's products goes into the public repo or binary. Help, guide, skill and README examples use a placeholder app id (`--app 1234567`) and generic event names (`Purchase_`, `Video_Load`).

- **Enforced by gitleaks** *[owner]*: the committed `.gitleaks.toml` extends the default rules with a deny rule for the owner's product name, its regex written so the config does not match itself (e.g. `(?i)l[o]{2}ky`); it runs in CI and as a pre-commit hook. A private deny-list (the owner's app ids and other product names) lives in the gitignored `local/` folder and the pre-commit hook applies it too.
- **Real exports stay in gitignored `local/`** *[owner]*: real Reporting and Logs downloads used to study the data shape are kept there and never committed.
- **Tests run on generated data** *[owner]*: in-repo test-data generators (seeded, deterministic; a faker-style dev-dependency is acceptable) produce sample Reporting responses, Logs exports (events with JSON params, sessions, installs, crashes with stacks, versions, OS mix) and management objects whose structure matches the real exports in `local/` — field sets, types, value shapes, sizes — without copying any real value. Unit and integration tests and checked-in fixtures use only generated data; a large generated export exercises streaming and the `crashes` join.
- Live-probe results are recorded as facts about the API (status codes, headers, field behaviour) without app ids, event names or stacks.

- Repository `tapyard/appmetrica-cli-rs`, **public on GitHub from the first commit** *[call]* (no private slice: CI, releases and the skills installer all read the same repo).
- Crate **`appmetrica-cli-rs`**, binary **`appmetrica-cli-rs`** *[owner]* (crate, binary, repo and skill share one name).
- License MIT *[call]*, README states it is unofficial and not affiliated with Yandex.
- Single package, no `lib.rs` *[call]* (nobody imports it; a library is a second public API).

### 4.1 Command surface

Global flags: `--app <id>` (or `APPMETRICA_APP`, or `default_app` in config), `--json`, `--raw`, `--host <url>`, `-q`.

| Command | API | Notes |
|---|---|---|
| `apps` | `GET /management/v1/applications` | allowlisted fields only (§6.3) |
| `app [<id>]` | `GET /management/v1/application/{id}` | allowlisted; includes time zone used by `logs` |
| `app categories` | `GET /management/v1/metadata/application/categories` | |
| `partners` | `GET /management/v1/tracking/partners` | |
| `events-list` *[builder: final name]* | `GET /v1/traffic/sources/events?appId=` | the app's custom events known to AppMetrica |
| `certs` | `GET /management/v1/application/{id}/events_certs_fingerprints/android` | |
| `report` | `GET /stat/v1/data` | metrics, dimensions, filters, sort, limit, offset, accuracy, timezone, include-undefined, totals |
| `series` | `GET /stat/v1/data/bytime` | `--group`, `--top` |
| `drill` | `GET /stat/v1/data/drilldown` | `--parent-id` |
| `catalog [ns] [--grep]` | offline | metrics/dimensions per namespace with allowed filter ops |
| `catalog logs [table]` | offline | Logs tables and fields |
| `logs <table>` | `GET /logs/v1/export/<table>.{csv,json}` | every export table in the reference |
| `logs status` | `GET /management/v1/logsapi/status` | availability |
| `logs queue` | `GET /logs/v1/export/get_active_queries` | undocumented; marked so in help |
| `crashes` | Reporting for groups + Logs `crashes` for samples | groups table (counts from Reporting, as the UI shows) + N samples per group with trimmed stacks; §7.1 |
| `stream status` | Data Stream status | works only when a stream is configured in the UI |
| `stream download` | Data Stream window files | `-o` to file |
| `push groups` | Push API groups list (GET) | host `push.api.appmetrica.yandex.net` *[builder: verify host and cert]* |
| `push status <transfer-id>` | Push API send status (GET) | |
| `get <path> [--param k=v]…` | any GET | escape hatch for endpoints missed or added later; same auth, retry and redaction; output is the body after the secrets filter (§6.3) |
| `auth status \| set \| login \| logout` | — | §6 |
| `guide [topic]` | offline | embedded agent guide |

**Coverage rule** *[builder]*: Phase work enumerates every GET endpoint from the official docs index (`https://appmetrica.yandex.com/docs/en/mobile-api/` and its `llms.txt`), and the README carries a coverage table: endpoint → command, or `get` for anything without a typed command. Any GET endpoint the docs list is reachable; anything non-GET is listed as "not covered: write". The exact paths above for Data Stream and Push are to be confirmed from their reference pages.

### 4.2 Conventions

- Ids are always the full `ym:ns:name` form, the form the API, docs and the AppMetrica UI use. No short aliases.
- Report dates take what the API takes (`YYYY-MM-DD`, `today`, `yesterday`, `NdaysAgo`). Report defaults: `7daysAgo..yesterday`, limit 100 *[call]*.
- Logs dates take `YYYY-MM-DD` or `"YYYY-MM-DD HH:MM:SS"` in the app's time zone; relative forms are resolved locally with the app's offset from `app`.
- Filters are written double-quoted outside, single-quoted inside (`-f "ym:ce:eventLabel=@'Video_'"`), one form that works in bash, zsh and PowerShell *[builder: proven by a Windows CI test]*.

### 4.3 Use cases → commands (their shapes go into `--help` examples, the guide and the skill)

```bash
appmetrica-cli-rs report --app 1234567 -m ym:ce:allEvents,ym:ce:devices -d ym:ce:eventLabel,ym:ce:appVersionDetails \
  -f "ym:ce:eventLabel=@'Video_'" --from 2026-12-09 --to today --accuracy full --limit 50
appmetrica-cli-rs report -m ym:cr:crashes,ym:cr:crashDevices -d ym:cr:crashGroupName \
  -f "ym:cr:operatingSystemInfo=='ios' AND ym:cr:appVersion=='2.4.0'" --sort -ym:cr:crashes --accuracy full
appmetrica-cli-rs series -m ym:ce:allEvents -d ym:ce:eventLabel,ym:ce:operatingSystemInfo \
  -f "ym:ce:eventLabel=.('Ad_Impression','Ad_Loaded')" --group day --top 6 --accuracy full
appmetrica-cli-rs catalog cr --grep version
appmetrica-cli-rs logs events --from "2026-12-10 07:00:00" --to "2026-12-10 15:10:00" --by receive \
  --where event_name=Video_LoadFailed --fields event_name,event_json,event_datetime,os_name,app_build_number -o tmp/video-failed.csv
appmetrica-cli-rs crashes --from 2026-11-24 --to 2026-11-30 --os ios --version 2.4.0 --match SomeCrashingClass --limit 3
```

## 5. Output

- **Default TSV** for tables: header without the `ym:ns:` prefix, then one `#` footer line on stdout with rows shown / total, totals, period, accuracy and data lag. Two warnings always appear in the footer when true: `SAMPLED share <x> — add --accuracy full`, and `rows N of ~M — add --offset/--limit`.
- `series`: one metric → wide (`date` + one column per series); several → long (`date`, dims…, metric, value).
- `--json`: one object `{"columns":[…],"rows":[[…]],"totals":[…],"meta":{…}}` (arrays, not objects per row). Stable shape, documented.
- `--raw`: the API body, except management app objects, which keep the allowlist (§6.3).
- `logs`, `stream download`: written to `-o FILE` (default required for `logs`; `-o -` streams to stdout), then one summary line: path, rows, size, prepare time, `Shards-Unavailable`, time-zone note. `--head N` prints the first N rows with cells cut at 200 chars.
- `crashes`: a group table, then N samples with the crashing thread cut to `--stack-lines` (default 40), trimming rules from the research reference named in the builder brief.
- **Errors** on stderr: `error: <kind>: <message>` and `hint: <next command>`. Exit codes: 0 ok, 2 usage, 3 no or invalid token / no access, 4 API rejected the request, 5 quota, 6 export still preparing (re-run the same command), 7 network.
- **Unknown ids** (E1, E3): before sending, metric, dimension and Logs field ids are looked up in the embedded catalog; a miss prints `warning: <id> is not in the catalog; nearest: <id>` and the request still goes out (the official reference is known incomplete, e.g. `ym:cr:crashGroupName` is missing). On API error 4001/4002 the same suggestion becomes the `hint:`.

## 6. Auth, config, read-only

### 6.1 Token resolution (first hit wins)

1. `APPMETRICA_TOKEN` environment variable *[owner]*.
2. Own file `<config>/appmetrica-cli-rs/token.json` written by `auth set` (token on stdin) or `auth login` (token, scope, expiry).

Nothing else: no fallback to other tools' token files *[owner]*. The owner sets up each machine (`auth set` or the env variable).

`<config>` = `$XDG_CONFIG_HOME` or `~/.config` on macOS/Linux, `%APPDATA%` on Windows. Files are created 0600 on Unix.

- `auth status`: source, scope, expiry, warning 30 days before expiry; never the token. No command prints a token.
- `auth login` *[builder]*: OAuth authorization code + PKCE with a loopback redirect and out-of-band fallback scope `appmetrica:read` only. Ships if a Yandex OAuth client id that grants `appmetrica:read` without a secret is available to embed (candidate client id in the builder brief; if none fits, the owner registers one). If none works, `auth login` prints how to get a token by hand and `auth set` stays the way in. Agents never run `auth login`; on exit 3 the skill tells them to ask the user.
- No refresh (needs a client secret); tokens live about a year.

### 6.2 Config

`<config>/appmetrica-cli-rs/config.toml`: `default_app`, `host`. Env overrides: `APPMETRICA_APP`, `APPMETRICA_HOST`. Default host `https://api.appmetrica.yandex.ru` (`.com` also verifies; the `.net` name in some docs fails TLS). No per-project config file *[call]*: project runbooks name app ids.

Proxy *[builder]*: follow `HTTPS_PROXY`/`NO_PROXY` by default, decided by a test; `APPMETRICA_NO_PROXY=1` bypasses (some environments need a proxy bypass).

### 6.3 Read-only and secrets, enforced

- One module owns HTTP and exposes only `get`. `clippy.toml` `disallowed-methods` bans other verbs crate-wide; CI runs clippy `-D warnings`.
- The integration test fake records every request method; a test asserts the whole suite sent only GET.
- **Secrets filter on every JSON response, in every mode** (`--raw`, `get` included) *[call]*: any object key named `api_key128`, `import_token`, `post_api_key`, or matching `(?i)(token|secret|password|api_?key)` is replaced by `"<redacted>"` before output; management app objects additionally pass a field allowlist in table/JSON modes. Tested with fixtures of every endpoint family.
- Every error and log string passes a redactor that removes the token value and `Authorization` headers; tested.

## 7. Logs API engine

Shared by `logs` and `crashes`.

- Poll the same GET; on `202` sleep 5, 10, 20, then 30 s, progress on stderr. On `200` stream to `<out>.part`, then rename.
- Wait budget `--wait` default 90 s (agent shells cut foreground commands near 2 min). On timeout exit 6 with `hint: still preparing — run the same command again`; the server deduplicates identical requests and keeps the file 24 h, so re-running resumes. The guide recommends `--wait 30m` in the background for big exports.
- Freshness, stateless *[call]*: a window that ends in the past reuses the server cache. A window whose `--to` is `now`/`today` is resolved with its end **rounded down to a 10-minute step**, so re-runs within that step produce the identical URL and resume the same server job; every poll sends `Cache-Control: max-age=600` (accept a file at most 10 minutes old). The summary line states the resolved window end. `--fresh` sends `no-cache` on the first request only. No local state. *[builder: confirm header semantics live; if `max-age` does not behave as documented, keep the rounding and drop the header]*
- Retries inside the budget: network errors and 5xx with backoff; `429` (queue of 3 per app) waits and retries, then exit 5 naming the limit; `400` exit 4 with the API text and nearest-field hint.
- Fields: embedded per-table lists; `--fields default` is a per-table preset of the fields an investigation usually needs, **including** `appmetrica_device_id` and `profile_id` (needed to join tables and trace one device, as real sessions did); advertising ids (`google_aid`, `ios_ifa`, `ios_ifv`, `android_id`) and IP addresses are left out of the preset only because no task used them; any field of the table, identifiers and IP included, may be requested explicitly with `--fields` *[owner]*.
- Filters `--where k=v`, repeatable. Whether the API honours more than one is verified live; until then several print a warning.
- Formats `csv` (default) and `json`, as the API offers. `--allow-partial` sends `skip_unavailable_shards=true`; the `Shards-Unavailable` value is always in the summary. gzip transfer on.

### 7.1 `crashes` composition *[call]*

1. Groups: Reporting `ym:cr:crashes`, `ym:cr:crashDevices` by crash group (id and name), with `--os`, `--version`, `--build` as report filters; top `--groups N` (default 5).
2. Samples: one Logs `crashes` export for the period with one server-side `--where` (the most selective of os/version/build, or the group id if the export supports it), the remaining filters and `--match` applied locally on the streamed rows; up to `--limit` samples per group.
3. Groups and samples are joined by crash group id *[builder: confirm both APIs expose the same id; fall back to the group name]*. Groups without a sample are listed as such.

## 8. Catalog and guide

- `data/catalog.tsv` generated by a script in the repo from the official metric/dimension reference (`…/stat/attrandmetr/dim_all`; ~2,000 dimensions and ~200 metrics in 23 namespaces, with allowed filter operators). `data/catalog-extras.tsv` holds ids verified live but missing from the docs (start with the research reference's list). `data/logs-fields.tsv` lists Logs tables and fields. All checked in; regenerated before a release.
- `guide` (embedded markdown, ~80–120 lines): namespaces and the one-namespace-per-query rule, filter operators, lowercase OS values, crash-free metrics (`ym:cr2:*`, if verified), Logs time zone and freshness, exit codes, the use-case recipes, install per OS. Topics: `filters`, `logs`, `crashes`, `install`.

## 9. Technology *[call, backed by the spike]*

- Rust edition 2024, MSRV 1.89. `clap` (derive), `serde`, `serde_json`, `toml`, `anyhow`, `csv`, `chrono`; dev: `assert_cmd`, `tempfile`.
- HTTP: blocking `ureq` 3.x with `default-features = false` and `rustls-no-provider`, `rustls-webpki-roots`, `gzip`, `json`, plus `rustls` with `ring`. The spike built a 2.75 MB macOS arm64 binary linking only `libSystem`; ureq's defaults would pull `aws-lc-sys`, a heavy C build on Windows and musl. `Cargo.lock` committed, `--locked` everywhere.
- Release profile: `strip = true`, `lto = "thin"`. Windows msvc links the C runtime statically.

## 10. Distribution

- Targets: `aarch64-apple-darwin`, `x86_64-apple-darwin`, `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`, `x86_64-pc-windows-msvc`.
- `dist` (cargo-dist) generates the release workflow; a `v<version>` tag builds archives, checksums, `appmetrica-cli-rs-installer.sh` and `.ps1`, and the GitHub Release; archives are `cargo binstall`-compatible *[builder: confirm names by a dry run]*.
- `scripts/release.sh` adapted from the owner's release script for another crate (path in the builder brief): clean tree, fmt, clippy, tests, `cargo publish --dry-run`, tag, push, then `cargo publish` with `CARGO_REGISTRY_TOKEN` from the repo's gitignored `.env` (never committed).
- CI on every push: fmt, clippy `-D warnings`, tests on ubuntu, macos and windows runners, gitleaks with the repo config.
- **Outward steps** *[owner, O9]*: development sessions may create the public GitHub repo, push, push `v*` tags and let `dist` publish GitHub Releases without asking. **`cargo publish` is not** unattended: the first publish to crates.io waits for the owner's explicit yes on the acceptance report (§11), because a crates.io version cannot be deleted, only yanked. `scripts/release.sh` therefore runs the publish step only with an explicit `--publish` flag.
- Install lines (README, skill, `guide install`):
  - macOS/Linux: `curl --proto '=https' --tlsv1.2 -LsSf https://github.com/tapyard/appmetrica-cli-rs/releases/latest/download/appmetrica-cli-rs-installer.sh | sh`
  - Windows: `powershell -ExecutionPolicy Bypass -c "irm https://github.com/tapyard/appmetrica-cli-rs/releases/latest/download/appmetrica-cli-rs-installer.ps1 | iex"`
  - With Rust: `cargo binstall appmetrica-cli-rs` or `cargo install appmetrica-cli-rs --locked`
  - Until the crate is published on crates.io, the "With Rust" line in the README, the skill and `guide install` is `cargo install --git https://github.com/tapyard/appmetrica-cli-rs --tag v0.1.0 --locked`; the two crates.io lines replace it in a docs commit after the publish.

## 11. Testing

- Unit: table rendering from fixtures of every response shape; series axis; catalog search and nearest id; dates and time zones; crash filtering and stack trimming (cases ported from the research reference); token precedence; app allowlist; redaction.
- Integration: `assert_cmd` runs the real binary with `APPMETRICA_HOST=http://127.0.0.1:<port>` against an in-process `TcpListener` fake scripted per test (202→202→200, 429→200, 5xx→200, cut body, 401, 400 JSON error, gzip). Plus the GET-only assertion.
- Windows CI: a quoted filter passes through PowerShell unchanged.
- **Live probes** *[builder]*, by hand with the owner's token from `APPMETRICA_TOKEN` in the repo's gitignored `.env` (placed by the Director at repo creation; the probe runner exports it, the CLI never reads `.env` itself), never in CI, never printing the token, results saved as sanitized fixtures and recorded in `docs/API-NOTES.md`:
  1. Logs freshness headers and one vs two `--where` filters; `Shards-Unavailable`; 400 body for an unknown field.
  2. Ids from E5 and the `ce/cr/cr2/ge/u` catalog rows (one-day `limit=1` requests, within the 5000/day user quota shared with the owner's other tools).
  3. Whether `bytime` returns `time_intervals`.
  4. `get_active_queries` with an `appmetrica:read` token.
  5. Data Stream and Push GET endpoints with this token (they may need settings or rights the account lacks — then the command reports that cleanly).
  6. `auth login` with the candidate client id.

- **Acceptance bar for 0.1.0** *[owner]*, reported before the publish ask:
  1. Every documented GET endpoint of the six APIs is reachable through a command (README coverage table, each row tested).
  2. All live probes run, results recorded in `docs/API-NOTES.md`.
  3. The typical queries of real use (§4.3 shapes, run by the owner's sessions against their apps from `local/`) give the same numbers as the current tool path.
  4. An agent in an empty project installs the skill and the binary on its own and answers three AppMetrica questions correctly.

## 12. The skill

- Path in the repo: `skills/appmetrica-cli-rs/SKILL.md` (a location the `npx skills` installer scans). One file.
- Install: `npx skills add tapyard/appmetrica-cli-rs` (project-local, `.agents/skills/` + `skills-lock.json`), `… -g` (global), `… -a claude-code -a codex -y` (non-interactive). Without Node: copy the one file.
- `description` names the triggers: «проверь в метрике», «глянь в аппметрике», «посмотри в AppMetrica», «сколько событий / крэшей / пользователей», "check in metrica", "look in AppMetrica", "AppMetrica crash logs", numbers about a mobile app's events, versions or crashes; and excludes web Yandex Metrica counters.
- Body, short, owns only what the binary cannot: check `appmetrica-cli-rs --version`, install per OS if missing (tell the user), `appmetrica-cli-rs auth status` and on exit 3 ask the user (never fetch a token, never read token files); learn from `appmetrica-cli-rs guide`, `catalog`, `--help`; never guess ids; four recipes; rules: pass `--app` (project runbooks name ids), exit 6 = re-run, exports go to files and are analysed not printed, device/profile identifiers never leave the machine, every reported number states period, app and sampling; read-only — no write commands exist.
- README carries a one-line snippet for any project's runbook: "AppMetrica data: agents may read it with the read-only `appmetrica-cli-rs` CLI (skill `appmetrica-cli-rs`; start with `appmetrica-cli-rs guide`). App id: `<id>`."

## 13. Risks

- R1 Logs freshness and multi-filter semantics unverified → first live probe; warnings until then.
- R2 ureq default TLS provider changed under a minor version → pinned features, committed lockfile.
- R3 The official catalog is incomplete and may change shape → warn-never-block, extras file, checked-in data.
- R4 Undocumented `get_active_queries` may change → labelled in help, not on any core path.
- R5 OAuth client for a public binary unsettled → `auth set` and env work without it.
- R6 `APPMETRICA_TOKEN` is visible to every child process → guide recommends the file on dev machines, env for CI.
- R7 Exports carry device and profile ids → exports go to local files under the project's `tmp/`; skill and runbook forbid pasting identifiers into issues, PRs or chats.
- R8 Unsigned Windows binary may trip antivirus heuristics → accepted for v1.
- R9 The skills installer needs Node ≥ 22.20 and sends telemetry unless `DISABLE_TELEMETRY=1` → README uses `DISABLE_TELEMETRY=1`; copying the file is the no-Node path.
- R10 Shared daily quota (5000 requests per user) with the owner's other tools → catalog probes are bounded and run once.

## 14. Left to the builder

Marked *[builder]* above: final names of minor commands, exact Data Stream and Push GET paths and hosts, the coverage table, freshness header logic, proxy rule, `auth login` viability, installer file names, internal module layout, guide wording.
