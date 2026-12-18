# appmetrica-cli-rs Phase 2 — Reporting and Built-in Knowledge Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `report`, `series`, `drill` over the Reporting API with compact output and honest footers; an offline `catalog` generated from the official reference; id checks that warn with the nearest id; the embedded `guide`.

**Architecture:** `report.rs` turns the three Reporting response shapes into one `Table`. `catalog.rs` embeds `data/*.tsv` with `include_str!` and answers lookups, search and nearest-id. `guide.md` is embedded the same way. Phase 1's `Client`, `Settings`, `Table`, `AppError` are reused unchanged.

**Tech Stack:** as Phase 1. `scripts/gen-catalog.py` (Python 3 standard library only) regenerates `data/catalog.tsv`.

**Spec:** [`docs/superpowers/specs/2026-12-18-appmetrica-cli-rs-design.md`](../specs/2026-12-18-appmetrica-cli-rs-design.md) — §4.1 (`report`, `series`, `drill`, `catalog`, `guide`), §4.2, §4.3, §5, §8, §11 (live probes 2 and 3).

**Depends on:** Phase 1 merged into `main`.

## Global Constraints

- All of Phase 1's Global Constraints hold.
- Ids are always full `ym:ns:name`; no aliases. One namespace per query is the API's rule: the CLI does not rewrite ids.
- Report defaults: `--from 7daysAgo --to yesterday`, `--limit 100`. Dates pass through as the API takes them (`YYYY-MM-DD`, `today`, `yesterday`, `NdaysAgo`).
- Filters are passed verbatim; the documented quoting form is `-f "ym:ce:eventLabel=@'Video_'"`.
- Footer warnings, always when true: `SAMPLED share <x> — add --accuracy full`, `rows N of ~M — add --offset/--limit`.
- Unknown metric/dimension id → stderr `warning: <id> is not in the catalog; nearest: <id>`, request still sent. API 4001/4002 → exit 4 with `hint: nearest: <id>`.
- Examples use `--app 1234567` and generic event names only.

## Review Focus

- A dimension value containing a tab or newline (event params) → escaped in TSV, row count unchanged; tested with a generated row.
- `series` with several metrics and several dimensions → long format (`date`, dims…, `metric`, `value`); one metric → wide; both tested, including a series whose dimension value is `null` (rendered as empty, not `null`).
- `--limit` larger than total rows, and total larger than limit → footer `rows N of ~M` only in the second case.
- A catalog miss on an id that is valid (the reference is incomplete, e.g. `ym:cr:crashGroupName`) → warning only, request sent, numbers printed; `data/catalog-extras.tsv` silences it once verified live.
- Sampled response (`sampled: true`, `sample_share < 1`) without `--accuracy full` → footer warning present; with `accuracy=full` and `sampled: false` → absent.

---

### Task 1: Catalog data and generator

**Files:**
- Create: `scripts/gen-catalog.py`, `data/catalog.tsv`, `data/catalog-extras.tsv`, `data/logs-fields.tsv`, `src/catalog.rs`
- Test: unit tests in `src/catalog.rs`

**Interfaces:**
- `data/catalog.tsv` columns: `kind` (`metric`|`dimension`), `id`, `namespace` (`ce`, `cr`, `ge`, …), `title`, `filter_ops` (space-separated, e.g. `== != =@ !@ =. !.`), `description`. Source page `https://appmetrica.yandex.com/docs/en/mobile-api/stat/attrandmetr/dim_all` (≈2,000 dimensions and ≈200 metrics in 23 namespaces). `catalog-extras.tsv` same columns plus `verified` date. `logs-fields.tsv`: `table`, `field`, `type`, `description`, `in_default` (`1`/`0`), from `https://appmetrica.yandex.com/docs/en/mobile-api/logs/endpoints` and each table's ref page.
- Produces: `pub struct Entry { pub kind: Kind, pub id: &'static str, pub namespace: &'static str, pub title: &'static str, pub filter_ops: &'static str }`; `pub fn lookup(id: &str) -> Option<&'static Entry>`; `pub fn search(ns: Option<&str>, grep: Option<&str>) -> Vec<&'static Entry>`; `pub fn nearest(id: &str) -> Option<&'static str>` (same namespace first, then edit distance on the name part, ties by shortest); `pub fn logs_fields(table: &str) -> Vec<&'static LogsField>`; `pub fn logs_tables() -> Vec<&'static str>`.

- [ ] **Step 1: failing tests:** `lookup_known_metric` (`ym:ce:allEvents` found), `nearest_for_guessed_metric` (`nearest("ym:ce:events")` → `Some("ym:ce:allEvents")`), `nearest_prefers_same_namespace`, `extras_are_found` (an id present only in extras resolves), `logs_fields_known_table` (`events` contains `event_name`, `event_json`, `appmetrica_device_id`), `search_by_grep` (`search(Some("cr"), Some("version"))` non-empty, all in `cr`).
- [ ] **Step 2:** FAIL. **Step 3:** Write the generator (HTML → TSV, deterministic sort by kind, namespace, id) and run it; commit its output. Seed `catalog-extras.tsv` with ids the research reference lists as verified but missing from the docs (builder brief). **Step 4:** PASS. Commit `feat: offline catalog generated from the reference`.

### Task 2: `catalog` command

**Files:** Modify `src/cli.rs`; Test `tests/cli_catalog.rs`

- `catalog [ns] [--grep <text>]` → TSV `kind id title filter_ops`; `catalog logs [table]` → tables, or the fields of one table with an `in_default` column. No network: tests run without `APPMETRICA_TOKEN`.
- [ ] Tests `catalog_runs_offline`, `catalog_ns_filter`, `catalog_logs_events` → FAIL → implement → PASS. Commit.

### Task 3: Reporting model and `report`

**Files:**
- Create: `src/report.rs`; Modify `src/cli.rs`, `tests/support/gen.rs` (add `gen::report(seed, dims, metrics, rows, sampled) -> Value`, `gen::bytime(...)`, `gen::drilldown(...)`); Test `tests/cli_report.rs`

**Interfaces:**
- Produces: `pub struct ReportArgs { pub metrics: Vec<String>, pub dimensions: Vec<String>, pub filters: Option<String>, pub sort: Option<String>, pub from: String, pub to: String, pub limit: u32, pub offset: u32, pub accuracy: Option<String>, pub timezone: Option<String>, pub include_undefined: bool, pub lang: Option<String> }`; `pub fn query(app: u64, a: &ReportArgs) -> Vec<(&'static str, String)>` mapping to API params (`ids`, `metrics`, `dimensions`, `filters`, `sort`, `date1`, `date2`, `limit`, `offset`, `accuracy`, `timezone`, `include_undefined`, `lang`); `pub fn data_to_table(body: &Value, a: &ReportArgs) -> Table` (columns: dimension names without the `ym:ns:` prefix, then metric names without the prefix; dimension cell = `name` field, falling back to `id`; footer from `total_rows`, `totals`, `query.date1/date2`, `sampled`/`sample_share`, `data_lag`).
- CLI: `report -m <ids,> [-d <ids,>] [-f <expr>] [--sort <id>] [--from] [--to] [--limit] [--offset] [--accuracy] [--timezone] [--include-undefined]` → `GET /stat/v1/data`.
- Before sending, every metric and dimension id goes through `catalog::lookup`; misses print the nearest-id warning.

- [ ] **Step 1: failing tests:** `report_sends_exact_params` (path `/stat/v1/data`, `ids=1234567`, `date1=7daysAgo`, `date2=yesterday`, `limit=100` by default), `report_tsv_strips_prefixes`, `report_footer_sampled_warning`, `report_footer_rows_of_total`, `unknown_metric_warns_and_sends`, `api_4002_hint_names_nearest` (fake returns 400 with `{"errors":[{"error_type":"invalid_parameter","message":"Incorrectly specified metric, value: ym:ce:events"}],"code":400,"message":"…"}` → exit 4, stderr `hint: nearest: ym:ce:allEvents`), `tab_in_dimension_value_escaped`.
- [ ] **Step 2–4:** FAIL → implement → PASS. Commit `feat: report command`.

### Task 4: `series` and `drill`

**Files:** Modify `src/report.rs`, `src/cli.rs`; Test `tests/cli_series.rs`

**Interfaces:**
- `pub fn bytime_to_table(body: &Value, a: &ReportArgs) -> Table`: one metric → wide (`date` + one column per series, named by joined dimension values); several metrics → long (`date`, dims…, `metric`, `value`). Dates from `time_intervals` when present, else computed from `date1`, `date2` and `group` (live probe 3 decides; keep both code paths only until the probe, then delete the unused one).
- `series … --group <day|week|month|hour> [--top N]` → `GET /stat/v1/data/bytime` with `group`, `top_keys`.
- `drill … [--parent-id <json-array>]` → `GET /stat/v1/data/drilldown` with `parent_id`; rendered by `data_to_table`.
- [ ] Tests `series_one_metric_wide`, `series_many_metrics_long`, `series_null_dimension_empty_cell`, `drill_sends_parent_id` → FAIL → implement → PASS. Commit.

### Task 5: Guide and help examples

**Files:** Create `src/guide.md`; Modify `src/cli.rs`; Test `tests/cli_guide.rs`

- `guide [topic]`, topics `filters`, `logs`, `crashes`, `install`; whole guide 80–120 lines: namespaces and the one-namespace rule, filter operators and the quoting form, lowercase OS values (`ios`, `android`), crash-free metrics (`ym:cr2:*` only if probe 2 confirms), exit codes, recipes from spec §4.3 with placeholders. `logs` and `crashes` topics are stubs that Phase 3 fills; `install` is filled in Phase 4.
- Every subcommand's `--help` ends with one or two examples from spec §4.3.
- [ ] Tests `guide_offline`, `guide_topic_filters`, `help_has_example` (each command's `--help` contains `appmetrica-cli-rs `). Commit.

### Task 6: Live probes 2 and 3, real-shape check, Windows quoting

- [ ] **Probe 2 (by hand, owner token, one-day `limit=1` requests, bounded):** check the typical ids (`ym:ce:allEvents`, `ym:ce:users`, `ym:ce:devices`, `ym:cr:crashes`, `ym:cr:crashDevices`, `ym:ge:users`; dimensions `eventLabel`, `appVersionDetails`, `buildNumber`, `paramsLevel1`, `paramsLevel2`, `operatingSystemInfo`, `crashGroupName`) and every `cr2` id in the catalog. Ids that work but are missing from the reference go to `catalog-extras.tsv` with today's date.
- [ ] **Probe 3:** whether `bytime` returns `time_intervals`; delete the unused date path.
- [ ] Save one real body per shape (`data`, `bytime`, `drilldown`) under `local/samples/reporting/`; add `generated_report_matches_local_sample_shape` using Phase 1's `json_shape` (skips when absent).
- [ ] Record facts only (no app ids, event names) in `docs/API-NOTES.md`.
- [ ] Windows CI test `powershell_quoted_filter_roundtrip`: on `windows-latest`, run the binary through `powershell -Command` with `-f "ym:ce:eventLabel=@'Video_'"` against the fake and assert the fake received exactly `ym:ce:eventLabel=@'Video_'`.
- [ ] Commit `test: live-verified catalog extras and real-shape checks`.

## Verification Checklist

- [ ] fmt, clippy `-D warnings`, `cargo test --locked` green; CI green on three OSes, gitleaks green.
- [ ] `catalog`, `guide`, `--help` work without a token or network.
- [ ] The six §4.3 Reporting/Series/Catalog examples run against an owner app (by hand) and print a TSV with a footer; numbers spot-checked against the same query in the AppMetrica UI or the owner's current tool (report the comparison without app ids in the public repo).
- [ ] `gitleaks dir . --config <main checkout>/local/gitleaks-private.toml` → no leaks.
