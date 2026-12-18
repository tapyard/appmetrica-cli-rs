# appmetrica-cli-rs

A command-line client for the [AppMetrica](https://appmetrica.yandex.com/) API: reports, Logs API
exports, crashes and app management data, printed as compact TSV or JSON.

**Unofficial.** This project is not affiliated with, endorsed by or supported by Yandex.

**Read-only.** The CLI sends only HTTP `GET` requests; it has no command that creates, changes or
deletes anything. The Post API has no read endpoints and is not covered.

**Status:** under development; no release yet. Management commands, reports (`report`, `series`,
`drill`), the offline `catalog` and `guide`, `logs status` and `get` work today; Logs exports and
crashes come next.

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
the default host `https://api.appmetrica.yandex.ru`. Proxies from `HTTPS_PROXY`/`ALL_PROXY`/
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
| `logs status` | `GET /management/v1/logsapi/status` | `appmetrica-cli-rs logs status` |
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
