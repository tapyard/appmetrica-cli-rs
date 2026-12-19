# appmetrica-cli-rs

A command-line client for the [AppMetrica](https://appmetrica.yandex.com/) API: reports, Logs API
exports, crashes and app management data, printed as compact TSV or JSON.

**Unofficial.** This project is not affiliated with, endorsed by or supported by Yandex.

**Read-only.** The CLI sends only HTTP `GET` requests; it has no command that creates, changes or
deletes anything. The Post API has no read endpoints and is not covered.

**Status:** under development; no release yet. Management commands, reports (`report`, `series`,
`drill`), the offline `catalog` and `guide`, Logs exports (`logs`), `crashes`, `stream`, `push`
and `get` work today.

## Install

From source (Rust 1.89 or newer):

```sh
cargo install --git https://github.com/tapyard/appmetrica-cli-rs --locked
```

## Token

The CLI needs a Yandex OAuth token with the `appmetrica:read` scope. It looks in two places, first
hit wins:

1. the `APPMETRICA_TOKEN` environment variable;
2. the token file written by `appmetrica-cli-rs auth set` (in the config directory below).

```sh
appmetrica-cli-rs auth set < token.txt   # reads one line from stdin, writes token.json (0600)
appmetrica-cli-rs auth status            # source, scope, expiry, then checks access
appmetrica-cli-rs auth logout            # deletes the token file
appmetrica-cli-rs auth login             # how to get a token by hand
```

No command prints the token.

## Config

`config.toml` in the config directory:

| OS | Config directory |
|---|---|
| macOS, Linux | `$XDG_CONFIG_HOME/appmetrica-cli-rs/`, else `~/.config/appmetrica-cli-rs/` |
| Windows | `%APPDATA%\appmetrica-cli-rs\` |

```toml
default_app = 1234567
host = "https://api.appmetrica.yandex.ru"
```

Precedence: flag, then environment (`APPMETRICA_APP`, `APPMETRICA_HOST`), then `config.toml`, then
the default host `https://api.appmetrica.yandex.ru`. The `push` commands use
`APPMETRICA_PUSH_HOST`, else `https://push.api.appmetrica.yandex.net`. Proxies from `HTTPS_PROXY`/`ALL_PROXY`/
`NO_PROXY` are followed; `APPMETRICA_NO_PROXY=1` bypasses them.

## Global flags

| Flag | Meaning |
|---|---|
| `--app <ID>` | Application id (or `APPMETRICA_APP`, or `default_app`) |
| `--json` | Columnar JSON instead of TSV |
| `--raw` | The API body as pretty JSON, secrets filtered |
| `--host <URL>` | API host |
| `-q`, `--quiet` | No footer line and no notes; sampling, truncation and unknown-id warnings stay |

## Commands

| Command | API | Example |
|---|---|---|
| `apps` | `GET /management/v1/applications` | `appmetrica-cli-rs apps` |
| `app [<ID>]` | `GET /management/v1/application/{id}` | `appmetrica-cli-rs app 1234567` |
| `app categories` | `GET /management/v1/metadata/application/categories` | `appmetrica-cli-rs app categories` |
| `partners` | `GET /management/v1/tracking/partners` | `appmetrica-cli-rs partners` |
| `events-list` | `GET /v1/traffic/sources/events` | `appmetrica-cli-rs events-list --app 1234567` |
| `certs` | `GET /management/v1/application/{id}/events_certs_fingerprints/android` | `appmetrica-cli-rs certs --app 1234567` |
| `report` | `GET /stat/v1/data` | `appmetrica-cli-rs report --app 1234567 -m ym:ce:allEvents,ym:ce:devices -d ym:ce:eventLabel -f "ym:ce:eventLabel=@'Video_'" --accuracy full` |
| `series` | `GET /stat/v1/data/bytime` | `appmetrica-cli-rs series --app 1234567 -m ym:ce:allEvents -d ym:ce:eventLabel --group day --top 6` |
| `drill` | `GET /stat/v1/data/drilldown` | `appmetrica-cli-rs drill --app 1234567 -m ym:ce:allEvents -d ym:ce:eventLabel,ym:ce:paramsLevel1 --parent-id '["Purchase_"]'` |
| `catalog [NS] [--grep TEXT]` | offline | `appmetrica-cli-rs catalog cr --grep version` |
| `catalog logs [TABLE]` | offline | `appmetrica-cli-rs catalog logs events` |
| `guide [TOPIC]` | offline | `appmetrica-cli-rs guide filters` |
| `logs <TABLE>` | `GET /logs/v1/export/{table}.{csv,json}` | `appmetrica-cli-rs logs events --app 1234567 --from yesterday --to yesterday -o events.csv` |
| `logs queue` | `GET /logs/v1/export/get_active_queries` | `appmetrica-cli-rs logs queue --app 1234567` |
| `logs status` | `GET /management/v1/logsapi/status` | `appmetrica-cli-rs logs status` |
| `crashes` | `report` + Logs `crashes` | `appmetrica-cli-rs crashes --app 1234567 --os ios --version 2.4.0` |
| `stream status` | `GET /datastream/v1/application/{id}/status` | `appmetrica-cli-rs stream status --app 1234567` |
| `stream download` | `GET /datastream/v1/application/{id}/data` | `appmetrica-cli-rs stream download --app 1234567 --type event --window 1767225600 -o events.csv` |
| `stream settings` | `GET /management/v1/application/{id}/datastream/settings` | `appmetrica-cli-rs stream settings --app 1234567` |
| `push groups` | `GET /push/v1/management/groups` (push host) | `appmetrica-cli-rs push groups --app 1234567` |
| `push status <TRANSFER_ID>` | `GET /push/v1/status/{transferId}` (push host) | `appmetrica-cli-rs push status 1234567` |
| `get <PATH>` | any GET | `appmetrica-cli-rs get /stat/v1/data --param ids=1234567 --param metrics=ym:ce:allEvents` |
| `auth set\|status\|logout\|login` | — | `appmetrica-cli-rs auth status` |

`app` takes the id as an argument, else `--app`, `APPMETRICA_APP` or `default_app`; an invalid
`APPMETRICA_APP` or `default_app` is an error only for commands that need an app. `app <ID>` and
`app categories` cannot be combined. Every command has examples in `--help`.

`report`, `series` and `drill` take full ids (`ym:<ns>:<name>`); filters are written
double-quoted outside and single-quoted inside (`-f "ym:ce:eventLabel=@'Video_'"`). Before
sending, every id is looked up in the embedded catalog; a miss prints
`warning: <id> is not in the catalog; nearest: <id>` on stderr and the request still goes out.
When the API rejects an id, the error carries `hint: nearest: <id>`. `catalog` and `guide` work
offline, without a token. `guide` covers ids, filters, recipes and exit codes.

`stream` needs Data Stream turned on for the organization and configured for the app.
`stream status` lists one row per 5-minute window; its `window` column is the value for
`stream download --window`, and `--type` is the stream's data type (`event`, `crash`, …).
`stream download` writes the window's file as sent (CSV or JSON, per `stream settings`) to a
temporary `FILE.<id>.part` and renames it to `FILE` when complete; `-o -` writes to stdout. A 404
there means the window has no data. `push` talks to `https://push.api.appmetrica.yandex.net` (the only push name whose
certificate matches), or to `APPMETRICA_PUSH_HOST` if set; `--host` does not apply to it.

## Logs exports and crashes

```
appmetrica-cli-rs logs events --app 1234567 --from yesterday --to yesterday -o events.csv
appmetrica-cli-rs logs events --app 1234567 --fields event_name,event_datetime,appmetrica_device_id \
  --where event_name=Video_Load --from 2026-12-01 --to 2026-12-07 -o video_load.csv --head 5
appmetrica-cli-rs logs crashes --app 1234567 --from 2daysAgo --format json -o crashes.json --wait 30m
appmetrica-cli-rs crashes --app 1234567 --from 2026-11-24 --to 2026-11-30 --os ios --version 2.4.0 --limit 3
```

- `logs <table>` needs `--from` and `-o FILE` (`-o -` for stdout); `--to` defaults to `now`. The
  file is written to a temporary `FILE.<id>.part` and renamed when complete; a cut download leaves
  no file (an existing `FILE` stays) and exits 7.
- The server prepares the file while the command polls the same request (5, 10, 20, then every
  30 s within `--wait`, default 90s). Exit 6 means still preparing: run the same command again
  (without `--fresh`); with relative dates the hint also prints the absolute window to pin.
- Dates are in the app's time zone; an end of `now`/`today` is rounded down to 10 minutes. A
  window that may still be open asks the server for a file at most 10 minutes old. A closed
  window reuses the server's file only if it was built after the window closed (for about 36 h
  after its end); after that, any file the server still keeps. `--fresh` forces a new one.
- `--fields default` (the default) is the table's preset (`catalog logs <table>`). `--where` filters
  on the server and several combine with AND; `--limit N` caps rows.
- Export bodies are written verbatim (no secrets filter): they are the rows you asked for, with
  device and profile ids. Keep them local.
- One summary line on stderr (also with `-q`): path · rows · size · prepared in · shards
  unavailable · window (app time zone).
- `crashes` takes the top groups from Reporting (`ym:cr:crashes`, `ym:cr:crashDevices` by
  `ym:cr:crashGroup`, filtered by `--os` (lowercased), `--version`, `--build`), so counts match the
  UI, and joins the latest samples from one Logs `crashes` export by crash group id. Stacks show the
  crashing thread, cut to `--stack-lines`; a group with none prints `no sample in export`.
  `--json` gives `{"groups":{"columns":…,"rows":…},"samples":[…]}`.

## API coverage

Every endpoint of the six AppMetrica APIs listed in the official docs
(`https://appmetrica.yandex.com/docs/en/mobile-api/` and its `llms.txt`, checked 2026-12-19).
A command in backticks reads the endpoint (`get <path>` = the raw escape hatch, JSON bodies only);
`not covered: write` marks endpoints that change data, which this read-only CLI never calls.
Paths are on the API host (`--host`), except Push, which lives on
`https://push.api.appmetrica.yandex.net`. The Post API has no read endpoints: all six are uploads.

| API | method | path | command |
|---|---|---|---|
| Reporting | GET | `/stat/v1/data` | `report` |
| Reporting | GET | `/stat/v1/data/bytime` | `series` |
| Reporting | GET | `/stat/v1/data/drilldown` | `drill` |
| Logs | GET | `/logs/v1/export/clicks.{csv,json}` | `logs clicks` |
| Logs | GET | `/logs/v1/export/installations.{csv,json}` | `logs installations` |
| Logs | GET | `/logs/v1/export/postbacks.{csv,json}` | `logs postbacks` |
| Logs | GET | `/logs/v1/export/events.{csv,json}` | `logs events` |
| Logs | GET | `/logs/v1/export/profiles_v2.{csv,json}` | `logs profiles_v2` |
| Logs | GET | `/logs/v1/export/revenue_events.{csv,json}` | `logs revenue_events` |
| Logs | GET | `/logs/v1/export/deeplinks.{csv,json}` | `logs deeplinks` |
| Logs | GET | `/logs/v1/export/crashes.{csv,json}` | `logs crashes` |
| Logs | GET | `/logs/v1/export/errors.{csv,json}` | `logs errors` |
| Logs | GET | `/logs/v1/export/push_tokens.{csv,json}` | `logs push_tokens` |
| Logs | GET | `/logs/v1/export/sessions_starts.{csv,json}` | `logs sessions_starts` |
| Logs | GET | `/logs/v1/export/ad_revenue_events.{csv,json}` | `logs ad_revenue_events` |
| Logs | GET | `/logs/v1/export/ecommerce_events.{csv,json}` | `logs ecommerce_events` |
| Logs | GET | `/logs/v1/export/get_active_queries` | `logs queue` |
| Logs | GET | `/management/v1/logsapi/status` | `logs status` |
| Logs | POST | `/logs/v1/export/{request_id}/cancel` | not covered: write |
| Data Stream | GET | `/datastream/v1/application/{id}/status` | `stream status` |
| Data Stream | GET | `/datastream/v1/application/{id}/data` | `stream download` |
| Data Stream | GET | `/management/v1/application/{id}/datastream/settings` | `stream settings` |
| Data Stream | POST | `/management/v1/application/{id}/datastream/settings` | not covered: write |
| Management | GET | `/management/v1/applications` | `apps` |
| Management | GET | `/management/v1/application/{id}` | `app` |
| Management | GET | `/management/v1/metadata/application/categories` | `app categories` |
| Management | GET | `/management/v1/tracking/partners` | `partners` |
| Management | GET | `/v1/traffic/sources/events` | `events-list` |
| Management | GET | `/management/v1/application/{id}/events_certs_fingerprints/android` | `certs` |
| Management | POST | `/management/v1/applications` | not covered: write |
| Management | PUT | `/management/v1/application/{id}` | not covered: write |
| Management | DELETE | `/management/v1/application/{id}` | not covered: write |
| Management | POST | `/management/v1/application/{id}/grants` | not covered: write |
| Management | PUT | `/management/v1/application/{id}/grant` | not covered: write |
| Management | DELETE | `/management/v1/application/{id}/grant` | not covered: write |
| Management | POST | `/management/v1/application/{id}/events_certs_fingerprints/android/add` | not covered: write |
| Management | DELETE | `/management/v1/application/{id}/events_certs_fingerprints/android/{fingerprint_id}` | not covered: write |
| Post | POST | `/logs/v1/import/events` | not covered: write |
| Post | POST | `/logs/v1/import/profiles` | not covered: write |
| Post | POST | `/logs/v1/import/revenue` | not covered: write |
| Post | POST | `/logs/v1/import/ecommerce` | not covered: write |
| Post | POST | `/logs/v1/import/adrevenue` | not covered: write |
| Post | POST | `/logs/v1/import/product_flow` | not covered: write |
| Push | GET | `/push/v1/management/groups` | `push groups` |
| Push | GET | `/push/v1/management/group/{groupId}` | `get --host https://push.api.appmetrica.yandex.net /push/v1/management/group/{groupId}` |
| Push | GET | `/push/v1/status/{transferId}` | `push status` |
| Push | GET | `/push/v1/status/{groupId}/{clientTransferId}` | `get --host https://push.api.appmetrica.yandex.net /push/v1/status/{groupId}/{clientTransferId}` |
| Push | POST | `/push/v1/management/groups` | not covered: write |
| Push | PUT | `/push/v1/management/group/{groupId}` | not covered: write |
| Push | DELETE | `/push/v1/management/group/{groupId}` | not covered: write |
| Push | POST | `/push/v1/management/group/{groupId}/restore` | not covered: write |
| Push | POST | `/push/v1/send-batch` | not covered: write |

Totals: 31 GET endpoints (29 with a typed command, 2 through `get`), 21 write endpoints. `crashes`
is a composition of `report` and the Logs `crashes` export, not an endpoint of its own. The
Reporting `.csv` forms (`/stat/v1/data.csv` and siblings) are not reachable, as `get` reads JSON
only; the JSON forms above return the same data.
The obsolete `POST /push/v1/send`, named on the send-batch page, is a write too and is not
covered.

## Output

- **TSV** (default): a header line, one line per row, then one footer line starting with `# `,
  e.g. `# rows 20`, or `# rows 20 of 40 — add --limit` when the API returned fewer rows than it
  counts. `app` and `logs status` print `field`/`value` rows without a footer. Inside cells a
  backslash is written as `\\`, a tab as `\t`, a line feed as `\n` and a carriage return as `\r`,
  so every backslash starts an escape. Empty cell = no value. Whole numbers have no `.0`.
- **Honesty footer** (`report`, `series`, `drill`): totals (`report` and `drill`), `rows A–B of M — add
  --offset/--limit` when rows are missing, the period, `accuracy full` or
  `SAMPLED share <x> — add --accuracy full`, and the data lag. `-q` drops the rest of the footer
  but keeps the sampling and truncation warnings: missing rows, and for `series` a possible cut
  (`series N — the top N, more may exist: add --top` when as many series came back as `--top`
  asks for, 7 by default, 30 at most) and `split by <dim> only: …` when the API split by the first
  dimension only. `drill`'s `id` column is the value for the next `--parent-id` (`name` when there is no id).
- **`--json`**: one object, rows as arrays:
  `{"columns":[…],"rows":[[…],…],"totals":[…]|null,"meta":{"footer":[…]}}`.
- **`--raw`**: the API body, pretty-printed.

Keys and columns keep the order the API sends them in, except `apps`, whose TSV/JSON columns are
fixed: `id`, `name`, `permission`, `time_zone_name`, `create_date`.

**Secrets and app fields.** Every JSON body, in every mode, passes a secrets filter: the value of
any key named `api_key128`, `import_token`, `post_api_key`, or containing `token`, `secret`,
`password`, `apikey` or `api_key` (any case) becomes `"<redacted>"`; inside string values, URL
query parameters with such names (`?token=…`) get the same treatment. App objects from `apps` and
`app` additionally keep only a fixed list of fields (`id`, `name`, `owner_login`, `permission`,
`permission_date`, `time_zone_name`, `time_zone_offset`, `create_date`, `bundle_id`, `category`,
`label`, `label_id`, `gdpr_agreement_accepted`, `hide_address`, `features`), also with `--raw`.
`get` applies the secrets filter only.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | OK |
| 2 | Usage error (bad flags, missing app id, bad config file) |
| 3 | No token, invalid token or no access |
| 4 | The API rejected the request |
| 5 | Quota exceeded (after retries) |
| 6 | Export still preparing: run the same command again |
| 7 | Network error or unexpected response |

Errors go to stderr as `error: <kind>: <message>`, often followed by `hint: <what to do>`.

## License

MIT, see [LICENSE](LICENSE).

## Development

- Rust 1.89 or newer.
- Checks: `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`,
  `cargo test --locked`.
- Enable the pre-commit hook once per clone: `git config core.hooksPath scripts/hooks`.
  The hook needs [gitleaks](https://github.com/gitleaks/gitleaks) installed and refuses to commit
  without it.
