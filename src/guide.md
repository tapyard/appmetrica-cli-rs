# appmetrica-cli-rs guide

Read-only client for the AppMetrica API: every network request is a GET, so nothing on the
server is ever changed. `catalog` and `guide` work offline.
Topics: `guide filters`, `guide logs`, `guide crashes`, `guide install`.

## Ids and namespaces

- Ids are always the full `ym:<ns>:<name>` form the API, the docs and the AppMetrica UI use,
  e.g. `ym:ce:allEvents`. There are no short aliases; the CLI never rewrites an id.
- The namespace says which data an id reads: `ce` client events, `cr` crash events, `er` error
  events, `ge` generic events, `s` sessions, `i` installations, `u` users, `ts` traffic
  sources, `p` profiles, and more (`catalog` lists all 23; `ce2`, `cr2`, … are join variants).
- One request, one namespace: its metrics, dimensions and sort share one prefix. The CLI does
  not check this. The documented exception: a dimension filter may use another prefix to
  segment the data, e.g. `-m ym:ce:allEvents -f "ym:ge:regionCountry=='DE'"`.
- `catalog` lists the known ids offline, with the filter operators each dimension accepts:
  `catalog cr`, `catalog ce --grep version`. The official reference is incomplete, so the
  catalog also carries ids seen working but missing from it (e.g. `ym:cr:crashGroupName`).
- An id missing from the catalog prints `warning: <id> is not in the catalog; nearest: <id>`
  and the request still goes out. When the API rejects an id, the error ends with
  `hint: nearest: <id>`.
- Parametrised ids fill their placeholder: `ym:u:customStringAttribute1000`, or the
  any-string form `ym:ce2:sumParamValues{'duration.max'}`.

## Recipes

```
appmetrica-cli-rs report --app 1234567 -m ym:ce:allEvents,ym:ce:devices -d ym:ce:eventLabel,ym:ce:appVersionDetails \
  -f "ym:ce:eventLabel=@'Video_'" --from 2026-12-09 --to today --accuracy full --limit 50
appmetrica-cli-rs report --app 1234567 -m ym:cr:crashes,ym:cr:crashDevices -d ym:cr:crashGroupName \
  -f "ym:cr:operatingSystemInfo=='ios' AND ym:cr:appVersion=='2.4.0'" --sort -ym:cr:crashes --accuracy full
appmetrica-cli-rs series --app 1234567 -m ym:ce:allEvents -d ym:ce:eventLabel,ym:ce:operatingSystemInfo \
  -f "ym:ce:eventLabel=.('Ad_Impression','Ad_Loaded')" --group day --top 6 --accuracy full
appmetrica-cli-rs drill --app 1234567 -m ym:ce:allEvents -d ym:ce:eventLabel,ym:ce:paramsLevel1 --parent-id '["Purchase_"]'
appmetrica-cli-rs catalog cr --grep version
```

- Dates: `YYYY-MM-DD`, `today`, `yesterday`, `NdaysAgo`; default `7daysAgo` to `yesterday`.
- `--app` may be replaced by `APPMETRICA_APP` or `default_app` in the config file.

## Output and honesty

- TSV with a header (ids without the `ym:<ns>:` prefix) and one `# ` footer line: totals
  (`report`, `drill`), `rows N of M`, the period, accuracy and data lag.
- `SAMPLED share <x> — add --accuracy full`: the numbers are estimates from a sample.
- `rows A–B of M — add --offset/--limit`: rows are missing; page with `--offset`/`--limit`.
- `series N — the top N, more may exist: add --top`: `series` got as many series as `--top`
  asks for (7 by default, 30 at most), so more may exist; at 30, narrow the filter instead.
- `series` may split by the first `-d` dimension only (the API's choice); the footer then says
  `split by <dim> only: …`.
- `drill` prints an `id` column, the value for the next `--parent-id` (`name` when there is none).
- `-q` drops the other footer items, never these warnings, and never unknown-id warnings.
- `--json` gives `{"columns":[…],"rows":[[…]],"totals":[…],"meta":{"footer":[…]}}`;
  `--raw` prints the API body (secrets filtered).

## Filters

- `-f` takes the API's filter expression, sent verbatim. Write it double-quoted outside and
  single-quoted inside; the same line works in bash, zsh and PowerShell:
  `-f "ym:ce:eventLabel=@'Video_'"`.
- Operators: `==` equals, `!=` not equals, `=@` contains, `!@` does not contain,
  `=*` / `!*` equal / not equal with wildcards, `=~` / `!~` regular expression or not,
  `=.('a','b')` one of, `!.('a','b')` none of, and `>`, `<`, `>=`, `<=`.
  `catalog <ns>` shows which operators each dimension accepts.
- Combine with `AND` / `OR` and parentheses:
  `-f "ym:ce:eventLabel=='Purchase_' AND ym:ce:operatingSystemInfo=='android'"`.
- A dimension filter and a metric filter (e.g. `ym:ce:allEvents>10`) combine only at the top
  level, outside parentheses, and only with `AND`.
- Operating system values are lowercase: `'ios'`, `'android'`, though tables show `iOS`.
- In a value, `'` and `\` are escaped with a backslash: `'it\'s'`.
- Limits: 10 distinct ids, 20 conditions and 2000 characters per filter.

## Crashes

- Crash counts come from the `cr` namespace: `ym:cr:crashes`, `ym:cr:crashDevices`, grouped by
  `ym:cr:crashGroupName`, filtered by `ym:cr:operatingSystemInfo`, `ym:cr:appVersion`.
- Crash-free shares, verified live: `ym:cr2:crashesFreeDevicesPercentage`,
  `ym:cr2:crashesFreeSessionsPercentage`, e.g. per version:
  `appmetrica-cli-rs report --app 1234567 -m ym:cr2:crashesFreeDevicesPercentage,ym:cr2:crashesFreeSessionsPercentage -d ym:cr2:appVersionDetails --accuracy full`
- Crash counts per version mean little without that version's user base: a fresh rollout
  always looks stable.
- `crashes --app 1234567 --os ios --version 2.4.0` lists the top groups (Reporting counts, as
  the UI shows) with the latest sample stacks from one Logs export, cut to the crashing thread.
  Defaults: `--from 7daysAgo --to yesterday`, 5 groups, 3 samples, `--stack-lines 40`.
- `--match TEXT` filters samples locally; exit 6 works as for `logs` (re-run, or pin the period
  the hint prints).

## Logs

- `logs <table> --app 1234567 --from 2026-12-01 --to 2026-12-07 -o events.csv` exports raw rows;
  `-o -` streams to stdout. Tables: `catalog logs`; fields: `catalog logs <table>`
  (`--fields default` is the preset). Every table needs `--from`; `--to` defaults to `now`.
- Dates are in the app's time zone. `now`/`today` as the end round down to 10 minutes.
- The server prepares the file while the command polls (5, 10, 20, then every 30 s) within
  `--wait` (default 90s). Exit 6 = still preparing: run the same command again, without
  `--fresh`; with relative dates, pin the window the hint prints (`--from "…" --to "…"`).
- Big exports: `--wait 30m`, run in the background, check the summary line on stderr.
- A window that may still be open asks for a file at most 10 minutes old; a closed one reuses a
  file built after it closed (≈ 36 h after its end), later any file the server keeps. `--fresh`
  forces a new one. Exit 5 = queue of 3 exports per app is full: `logs queue --app 1234567`.
- `--where field=value` filters on the server (equality; several combine with AND); `--limit N`
  caps rows (which rows is not guaranteed).
- Rows carry device and profile ids: keep export files local, out of repos and chats.

## Install

- macOS, Linux:
  `curl --proto '=https' --tlsv1.2 -LsSf https://github.com/tapyard/appmetrica-cli-rs/releases/latest/download/appmetrica-cli-rs-installer.sh | sh`
- Windows:
  `powershell -ExecutionPolicy Bypass -c "irm https://github.com/tapyard/appmetrica-cli-rs/releases/latest/download/appmetrica-cli-rs-installer.ps1 | iex"`
- When an installer cannot be used, from crates.io: `cargo binstall appmetrica-cli-rs`
  (prebuilt, needs cargo-binstall), or with Rust 1.89 or newer:
  `cargo install appmetrica-cli-rs --locked`
- The installers put the prebuilt binary of the latest release in Cargo's bin directory
  (`~/.cargo/bin`, or `$CARGO_HOME/bin`). Check: `appmetrica-cli-rs --version`.
- Token: `appmetrica-cli-rs auth set` reads it from stdin into a file (best on your own
  machine); the `APPMETRICA_TOKEN` variable suits CI, as every child process can read it.
  `auth login` prints how to get a token; `auth status` checks it.

## Exit codes

- 0 ok, 2 usage, 3 no or invalid token / no access, 4 the API rejected the request,
  5 quota, 6 export still preparing (run the same command again), 7 network.
- Errors print `error: <kind>: <message>` and usually `hint: <next step>` on stderr.
