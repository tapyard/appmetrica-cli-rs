# appmetrica-cli-rs Phase 3 — Logs Engine, Crashes, Data Stream and Push Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** First-class Logs API exports (polling, freshness, retries, streaming to a file, every table), the `crashes` composition, `logs queue`, Data Stream and Push reads, and the README coverage table proving every documented GET endpoint is reachable.

**Architecture:** `logs.rs` owns one engine `export()` used by `logs <table>` and `crashes`. It polls the same GET, streams the 200 body to `<out>.part` and renames. `crashes.rs` joins Reporting groups with Logs samples. `stream.rs` and `push.rs` are thin typed GETs. No local state anywhere.

**Tech Stack:** as Phase 1; `csv` for row counting, `--head` and crash parsing (stacks contain newlines inside quoted cells).

**Spec:** [`docs/superpowers/specs/2026-12-18-appmetrica-cli-rs-design.md`](../specs/2026-12-18-appmetrica-cli-rs-design.md) — §4.1 (`logs`, `logs queue`, `crashes`, `stream`, `push`, coverage rule), §4.2 (Logs dates), §5 (`logs` summary, `crashes` output), §7, §7.1, §11 (live probes 1, 4, 5), §13 R1/R4/R7.

**Depends on:** Phase 2 merged into `main` (catalog `logs_fields`, `report` model, `guide` topics).

## Global Constraints

- All earlier Global Constraints hold.
- Poll backoff on 202: 5, 10, 20, then 30 s; progress line on stderr each poll. `--wait` default `90s` (accepts `30m` etc.); on timeout exit 6 with `hint: still preparing — run the same command again`.
- Freshness: when `--to` is `now`/`today`, the resolved end is rounded down to a 10-minute step; every poll sends `Cache-Control: max-age=600`; `--fresh` sends `Cache-Control: no-cache` on the first request only. The summary line states the resolved window end. Probe 1 confirms the header; if `max-age` does not behave, keep the rounding and drop the header.
- 429 (queue of 3 per app) waits and retries inside the budget, then exit 5 naming the limit; 5xx and network errors retry inside the budget; 400 → exit 4 with the API text and a nearest-field hint.
- `--fields default` = per-table preset from `data/logs-fields.tsv` `in_default`, which includes `appmetrica_device_id` and `profile_id` and excludes `google_aid`, `ios_ifa`, `ios_ifv`, `android_id` and IP fields; any field may be requested explicitly.
- `--where k=v` repeatable; more than one prints `warning: multiple --where filters are not verified to combine` until probe 1 settles it (then remove or keep the warning per the result).
- Formats `csv` (default) and `json`; `--allow-partial` sends `skip_unavailable_shards=true`; the `Shards-Unavailable` value always appears in the summary.
- `-o FILE` required for `logs` (`-o -` streams to stdout); never write into the repo by default.

## Review Focus

- Re-running an identical export after exit 6 → identical URL (same rounded window, same param order) so the server job resumes; tested by running twice against the fake and comparing recorded query strings.
- Body cut mid-stream on 200 → no file at `<out>`, `.part` removed or left clearly named, exit 7; tested with `cut_after`.
- A crash stack cell with embedded newlines and quotes → parsed as one row; sample count and `--stack-lines` trimming correct; tested with generated stacks.
- Crash group present in Reporting but with no Logs sample → listed with `no sample in export`; tested.
- Logs times are in the app's time zone: relative `--from 2daysAgo` resolves with the offset from `app`; tested with a generated app whose `time_zone_offset` is non-zero and a DST-free zone.

---

### Task 1: Logs engine

**Files:** Create `src/logs.rs`; Modify `src/cli.rs`, `tests/support/gen.rs` (add `gen::logs_csv(seed, table, fields, rows) -> Vec<u8>`, `gen::logs_json(...)`); Test `tests/cli_logs.rs`

**Interfaces:**
- Produces: `pub struct ExportReq { pub app: u64, pub table: String, pub fields: Vec<String>, pub from: String, pub to: String, pub by: DateBy /* Create|Receive */, pub wheres: Vec<(String, String)>, pub format: Format /* Csv|Json */, pub allow_partial: bool, pub fresh: bool, pub wait: Duration }`; `pub struct ExportResult { pub path: Option<PathBuf>, pub rows: u64, pub bytes: u64, pub prepared_in: Duration, pub shards_unavailable: Option<String>, pub window_end: String }`; `pub fn export(client: &Client, req: &ExportReq, out: Output /* File(PathBuf)|Stdout */) -> Result<ExportResult, AppError>`; `pub fn resolve_window(from: &str, to: &str, tz_offset_secs: i32, now: DateTime<Utc>) -> (String, String)` (pure, unit-tested; rounding lives here).
- Query param names: `application_id`, `date_since`, `date_until` (or `date_dimension=receive` for `--by receive`), `fields`, `<field>=<value>` for each `--where`, `skip_unavailable_shards`. Confirm names against the endpoints page before coding.
- CLI: `logs <table> [--fields default|a,b] [--from] [--to] [--by create|receive] [--where k=v]… [--format csv|json] [-o FILE] [--wait 90s] [--fresh] [--allow-partial] [--head N]`; summary line on stderr: path, rows, size, prepared time, `Shards-Unavailable`, `times are app time zone, window end <…>`.

- [ ] **Step 1: failing tests:** `resolve_window_rounds_now_to_10_min` (now 12:37:15 → end `12:30:00`), `polls_202_202_200_and_writes_file`, `exit_6_after_wait_budget` (`--wait 1s`, fake always 202), `rerun_sends_identical_query`, `cut_stream_leaves_no_final_file`, `429_then_200`, `400_unknown_field_hint`, `unknown_field_warns_and_sends` (a field missing from `logs-fields.tsv` prints `warning: <field> is not in the catalog; nearest: <field>` and the request still goes out), `fields_default_includes_device_id_excludes_ad_ids`, `multiple_where_warns`, `allow_partial_param_and_header_in_summary`, `fresh_sends_no_cache_first_only`, `head_prints_n_rows_cells_cut_at_200`.
- [ ] **Step 2–4:** FAIL → implement → PASS. Use a test-only env `APPMETRICA_TEST_FAST_POLL=1` to scale sleeps to milliseconds; document it in a code comment as test-only.
- [ ] **Step 5:** Commit `feat: Logs API export engine`.

### Task 2: `logs queue` and Logs table coverage

- `logs queue` → `GET /logs/v1/export/get_active_queries` (undocumented; help says so).
- Every export table listed in `data/logs-fields.tsv` is accepted by `logs <table>`; an unknown table → exit 2 with the table list.
- [ ] Tests `logs_queue_path`, `unknown_table_lists_tables` → FAIL → implement → PASS. Commit.

### Task 3: `crashes`

**Files:** Create `src/crashes.rs`; Modify `tests/support/gen.rs` (add `gen::crashes_csv(seed, groups, per_group, stack_lines)` with multi-line quoted stacks); Test `tests/cli_crashes.rs`

**Interfaces:**
- Consumes: `report::query`/`data_to_table`, `logs::export` (to a temp file in the OS temp dir, removed afterwards).
- Produces: `pub struct CrashArgs { pub from, pub to, pub os: Option<String>, pub version: Option<String>, pub build: Option<String>, pub groups: usize /* default 5 */, pub limit: usize /* samples per group */, pub matches: Option<String>, pub stack_lines: usize /* default 40 */ }`; `pub fn trim_stack(stack: &str, lines: usize) -> String` (keep the crashing thread, cut to `lines`; port the reference cases named in the builder brief).
- Flow (spec §7.1): Reporting `ym:cr:crashes,ym:cr:crashDevices` by crash group id and name with OS/version/build filters, top `--groups`; one Logs `crashes` export with the single most selective server-side `--where`; remaining filters and `--match` applied locally; join by crash group id, falling back to name (probe 1 decides).
- Output: group table (id, name, crashes, devices, sample count), then per group up to `--limit` samples with header `── <group> · <os> <version> (<build>) · <datetime>` and the trimmed stack.

- [ ] **Step 1: failing tests:** `trim_stack_cases` (ported), `crashes_joins_by_group_id`, `group_without_sample_listed`, `match_filters_locally`, `multiline_stack_parsed_as_one_row`. **Step 2–4:** FAIL → implement → PASS. Commit `feat: crashes command`.

### Task 4: Data Stream and Push reads

**Files:** Create `src/stream.rs`, `src/push.rs`; Test `tests/cli_stream_push.rs`

- Read the Data Stream and Push reference pages first; record the exact GET paths, params and host in `docs/API-NOTES.md`. Push host `push.api.appmetrica.yandex.net` unless the docs say otherwise; verify its certificate (spike-style TLS probe).
- `stream status`, `stream download [--from --to] -o FILE` (5-minute windows, 7-day retention); `push groups`, `push status <transfer-id>` via `client.with_base(<push host>)`.
- A 403/404 because the account has no stream or no push rights → exit 3 or 4 with a hint naming the setting in the AppMetrica UI, never a panic.
- [ ] Tests per command asserting exact path/host/params and the no-rights path → FAIL → implement → PASS. Commit.

### Task 5: Coverage table

- [ ] Enumerate every endpoint from `https://appmetrica.yandex.com/docs/en/mobile-api/` and its `llms.txt` (Reporting, Logs, Data Stream, Management, Post, Push). README table: `API | method | path | command` — each GET mapped to a command or to `get`; each non-GET listed as `not covered: write`; Post API stated as having no reads.
- [ ] Test `coverage_table_commands_exist`: parse the README table, and for each row with a command run `<command> --help` → exit 0.
- [ ] Commit `docs: API coverage table`.

### Task 6: Live probes 1, 4, 5 and real-shape checks

- [ ] **Probe 1:** freshness headers (`max-age=600` behaviour, `no-cache`), one vs two `--where`, `Shards-Unavailable` presence, the 400 body for an unknown field, whether `crashes` and Reporting share the crash group id. Apply each result (warning kept/removed, header kept/dropped, join key).
- [ ] **Probe 4:** `logs queue` with an `appmetrica:read` token.
- [ ] **Probe 5:** Data Stream and Push GETs with this token; record what the account allows.
- [ ] Save small real samples (`limit` ≤ 200, one day) per Logs table used (`events`, `crashes`, `sessions_starts`, `installations`) under `local/samples/logs/`; add `generated_logs_match_local_sample_columns` (CSV header set and per-column value kind) that skips when absent.
- [ ] Guide topics `logs` and `crashes` filled. Facts only in `docs/API-NOTES.md`. Commit.

## Verification Checklist

- [ ] fmt, clippy, tests green; CI green on three OSes; gitleaks green; private deny-list scan clean.
- [ ] The §4.3 `logs` and `crashes` examples run against an owner app by hand; a big export (`--wait 30m`) completes and its row count matches the summary.
- [ ] Every GET row of the coverage table is reachable; the GET-only assertion still holds.
