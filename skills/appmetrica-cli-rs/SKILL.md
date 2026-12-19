---
name: appmetrica-cli-rs
description: Read AppMetrica (Yandex's analytics for mobile apps) with the read-only appmetrica-cli-rs CLI — event counts, app versions, audience, crash groups with stacks, raw Logs API exports. Use when the user says «проверь в метрике», «глянь в аппметрике», «посмотри в AppMetrica», «сколько событий / крэшей / пользователей», "check in AppMetrica", "check in metrica", "look it up in metrica", "look in AppMetrica", "AppMetrica crash logs", or asks for numbers about a mobile app's events, versions or crashes. Not for web Yandex Metrica counters (sites).
---

# AppMetrica with `appmetrica-cli-rs`

`appmetrica-cli-rs` is an unofficial, read-only command-line client for the AppMetrica API. The
binary carries its own guide, id catalog and help. This file holds only what the binary cannot
say; for everything else ask the binary.

## 1. Make sure the CLI is installed

Run `appmetrica-cli-rs --version`. If the command is missing, install it and tell the user what
you installed and from where.

macOS, Linux:

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/tapyard/appmetrica-cli-rs/releases/latest/download/appmetrica-cli-rs-installer.sh | sh
```

Windows:

```powershell
powershell -ExecutionPolicy Bypass -c "irm https://github.com/tapyard/appmetrica-cli-rs/releases/latest/download/appmetrica-cli-rs-installer.ps1 | iex"
```

When the installer cannot be used: `cargo binstall appmetrica-cli-rs` if `cargo binstall` is
already there, else, as the last resort (builds from source, needs Rust 1.89 or newer):

```sh
cargo install appmetrica-cli-rs --locked
```

The binary lands in Cargo's bin directory (`~/.cargo/bin`, or `$CARGO_HOME/bin`). If your shell
still cannot find it after the install, call it by that full path.

## 2. Check the token

Run `appmetrica-cli-rs auth status`. Exit 0: go on. Exit 3 (no token, invalid token or no
access): **stop and ask the user.** Tell them to run `appmetrica-cli-rs auth login` themselves to
see the steps for getting a token, then `appmetrica-cli-rs auth set` and paste it (the input is
visible; `appmetrica-cli-rs auth set < token.txt`, then deleting the file, keeps it off the
screen), or to set `APPMETRICA_TOKEN` in the environment. Exit 7: the network or a proxy is in
the way. Tell the user; do not retry in a loop.

- Never fetch, create or paste a token yourself, and never put one on a command line.
- Never read token files or `.env` files.
- Never run `auth login`: it is for the user.

## 3. Learn before you query

- `appmetrica-cli-rs guide`: ids and namespaces, recipes, the output footer, exit codes. Topics:
  `guide filters`, `guide logs`, `guide crashes`, `guide install`.
- `appmetrica-cli-rs catalog <ns> --grep <text>`: metric and dimension ids of a namespace (e.g.
  `catalog cr --grep version`), with the filter operators each dimension accepts.
- `appmetrica-cli-rs catalog logs` and `catalog logs <table>`: Logs tables and their fields.
- `appmetrica-cli-rs <command> --help`: flags and examples.

Never guess an id or a field name. Take the full `ym:<ns>:<name>` form from `catalog`, and Logs
fields from `catalog logs <table>`.

## 4. Recipes

`1234567` is a placeholder app id; event names and versions are examples.

Events by version:

```sh
appmetrica-cli-rs report --app 1234567 -m ym:ce:allEvents,ym:ce:devices -d ym:ce:eventLabel,ym:ce:appVersionDetails -f "ym:ce:eventLabel=@'Video_'" --from 2026-12-09 --to today --accuracy full --limit 50
```

Crash groups for a release, with sample stacks, or as plain counts:

```sh
appmetrica-cli-rs crashes --app 1234567 --from 2026-11-24 --to 2026-11-30 --os ios --version 2.4.0 --limit 3
appmetrica-cli-rs report --app 1234567 -m ym:cr:crashes,ym:cr:crashDevices -d ym:cr:crashGroupName -f "ym:cr:operatingSystemInfo=='ios' AND ym:cr:appVersion=='2.4.0'" --sort -ym:cr:crashes --accuracy full
```

Raw events to a file (create `tmp/` first, the CLI does not create directories; the file is new
and `tmp/` is git-ignored, see Rules):

```sh
appmetrica-cli-rs logs events --app 1234567 --from "2026-12-10 07:00:00" --to "2026-12-10 15:10:00" --by receive --where event_name=Video_LoadFailed --fields event_name,event_json,event_datetime,os_name,app_build_number -o tmp/video-failed.csv
```

Audience by version:

```sh
appmetrica-cli-rs report --app 1234567 -m ym:ge:users,ym:ge:devices -d ym:ge:appVersionDetails --from 7daysAgo --to yesterday --accuracy full
```

## 5. Rules

- **Always pass `--app <id>`.** Project runbooks name the app ids. If the user names an app,
  find its id with `appmetrica-cli-rs apps`. If the id is still unknown, ask; never pick one.
- **Exit 6 means the export is still being prepared: run the same command again**, without
  `--fresh`. When the `hint:` line prints a pinned `--from "…" --to "…"` (it does for relative
  dates such as `now`), use those in the re-run. Do not write polling loops. For a big export use
  `--wait 30m` in the background.
- **Exports go to a new file in a git-ignored directory**: `-o tmp/<new-name>.csv` under the
  project's `tmp/`, with a name that does not exist yet. Never write over an existing file: it
  may be tracked. In a git repo run two checks first: `git check-ignore -q tmp/` (the
  directory: an interrupted export leaves a `.part` file beside the target, which a `*.csv`
  rule does not cover) and `git check-ignore -q tmp/<new-name>.csv`. If either exits 1, add the
  line `tmp/` to the local exclude file (`git rev-parse --git-path info/exclude`) and run both
  again. Both must exit 0; if not, stop and ask the user. Never `git add` an export.
- Analyse the export with your own tools and report what you found; do not print export rows
  into the chat.
- **Device and profile identifiers never leave the machine**: `appmetrica_device_id`,
  `profile_id`, advertising ids and IP addresses are not pasted into issues, pull requests,
  chats or commit messages.
- **Every number you report states the period, the app and the sampling or accuracy.** The `# `
  footer line has the period and the accuracy; the app is the `--app` you passed.
  `SAMPLED share <x> — add --accuracy full` in it means estimates: run again with
  `--accuracy full`. `rows A–B of M — add --offset/--limit` means rows are missing: page with
  `--offset`/`--limit`. A plain `rows N of M` is a complete page.
- **Read-only.** No write commands exist, so do not look for one. Do not call the API by hand
  either: `appmetrica-cli-rs get <path>` reaches any GET endpoint with the same token handling.
- Exit codes: 0 ok, 2 usage, 3 no or invalid token / no access (ask the user), 4 the API
  rejected the request (read the `hint:` line), 5 quota, 6 export still preparing (run the same
  command again), 7 network.
