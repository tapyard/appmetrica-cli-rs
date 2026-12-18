# appmetrica-cli-rs Phase 4 — Release, Installers and Skill Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Version 0.1.0 released as prebuilt binaries for Windows, macOS and Linux with shell and PowerShell installers, the `appmetrica-cli-rs` skill installable through `npx skills`, `auth login` settled, the README finished, and the 0.1.0 acceptance report delivered. Publishing to crates.io waits for the owner's explicit yes.

**Architecture:** `dist` (cargo-dist) generates `.github/workflows/release.yml`; a `v*` tag builds archives, checksums and installers and creates the GitHub Release. `scripts/release.sh` runs the local gates and tags; `cargo publish` runs only with `--publish`. The skill is one file under `skills/appmetrica-cli-rs/`.

**Tech Stack:** as before, plus `dist`; for `auth login` if viable: `sha2`, `base64`, `getrandom` (PKCE), a loopback `TcpListener`.

**Spec:** [`docs/superpowers/specs/2026-12-18-appmetrica-cli-rs-design.md`](../specs/2026-12-18-appmetrica-cli-rs-design.md) — §6.1 (`auth login`), §10, §11 (acceptance bar, probe 6), §12, §13 R5/R8/R9.

**Depends on:** Phase 3 merged into `main`.

## Global Constraints

- All earlier Global Constraints hold.
- Targets: `aarch64-apple-darwin`, `x86_64-apple-darwin`, `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`, `x86_64-pc-windows-msvc` (static CRT: `-C target-feature=+crt-static`).
- Install lines exactly as spec §10 (installer names confirmed by a `dist` dry run; fix the spec and README if they differ).
- Outward steps allowed without asking: push, push tag `v0.1.0`, the GitHub Release made by the workflow. **Not allowed: `cargo publish`** (only `--dry-run`). The Director asks the owner after the acceptance report.
- `CARGO_REGISTRY_TOKEN` only from the gitignored `.env`; never printed.
- Skill triggers in Russian and English; the skill owns only what the binary cannot say; no other tool's names.

## Review Focus

- `release.sh` run on a dirty tree, on a branch other than `main`, or with a version already tagged → stops before tagging; tested with `bash -n` plus a dry-run mode on a temp clone.
- Installer downloaded on Windows where `%APPDATA%` path contains spaces → token file path still resolves; covered by a Windows CI test of `config_dir()` with a spaced `APPDATA`.
- The skill on a machine without the binary → tells the agent to install per OS and to tell the user, never to fetch a token; checked in the agent trial.
- `auth login` loopback port already taken → falls back to the out-of-band code flow; tested with a pre-bound port (only if `auth login` ships).
- `cargo package --list` including `local/`, `.env` or test samples → `exclude`/`include` in `Cargo.toml` keeps the crate to `src/`, `data/`, `README.md`, `LICENSE`, `Cargo.*`; tested by asserting the list in CI.

---

### Task 1: `dist` release pipeline

**Files:** Create `.github/workflows/release.yml` (generated), `dist-workspace.toml` or `[workspace.metadata.dist]` (whichever `dist init` writes); Modify `Cargo.toml`

- [ ] `dist init` with the five targets, installers `shell` and `powershell`, `install-path = "CARGO_HOME"`; `dist plan` and `dist build --artifacts=local` (dry run) succeed; record the exact installer and archive names.
- [ ] Check `cargo binstall` compatibility of the archive names (binstall metadata in `Cargo.toml` if needed).
- [ ] CI step `cargo package --list --locked` asserts no `local/`, `.env`, `tests/` sample data inside.
- [ ] Commit `build: dist release pipeline`.

### Task 2: `scripts/release.sh`

- [ ] Adapt the owner's release script (path in the builder brief): require clean tree on `main`, version from `Cargo.toml` not yet tagged, run fmt, clippy, tests, `gitleaks git`, `cargo publish --dry-run --locked`; then `git tag v<version>`, `git push origin main v<version>`; `cargo publish --locked` only when `--publish` is passed, reading `CARGO_REGISTRY_TOKEN` from `.env` without echoing.
- [ ] `--dry-run` mode prints the steps without tagging or pushing; tested on a temp clone.
- [ ] Commit `build: release script`.

### Task 3: `auth login` (live probe 6)

- [ ] By hand: try the candidate client id from the builder brief with PKCE and scope `appmetrica:read` (loopback redirect, then the out-of-band `verification_code` fallback). Record the result in `docs/API-NOTES.md` without the client id if it is not the owner's own.
- [ ] If it works: implement `auth login` (open the browser URL via the OS opener, print the URL too; store token, scope, expiry in `token.json`), tests for PKCE pair generation and the taken-port fallback. If not: `auth login` prints the manual steps (where to get a token, then `appmetrica-cli-rs auth set`), and the README says the same.
- [ ] Commit.

### Task 4: The skill

**Files:** Create `skills/appmetrica-cli-rs/SKILL.md`

- Frontmatter `name: appmetrica-cli-rs`; `description` names the triggers: «проверь в метрике», «глянь в аппметрике», «посмотри в AppMetrica», «сколько событий / крэшей / пользователей», "check in metrica", "look in AppMetrica", "AppMetrica crash logs", numbers about a mobile app's events, versions or crashes; and excludes web Yandex Metrica counters.
- Body (short): check `appmetrica-cli-rs --version`, install per OS if missing and tell the user; `appmetrica-cli-rs auth status`, on exit 3 ask the user (never fetch a token, never read token files); learn from `appmetrica-cli-rs guide`, `catalog`, `--help`; never guess ids; four recipes (events by version, crash groups for a release, raw events to a file, audience by version) with `--app 1234567`; rules: pass `--app` (project runbooks name ids), exit 6 = re-run the same command, exports go to files under the project's `tmp/` and are analysed not printed, device/profile identifiers never leave the machine, every reported number states period, app and sampling; read-only.
- [ ] `npx skills add <local path> -a claude-code -y` into a temp project with `DISABLE_TELEMETRY=1` installs it under `.agents/skills/appmetrica-cli-rs/`; record the exact command forms (`-g`, project-local) for the README. Commit.

### Task 5: README and guide `install`

- [ ] README: what it is (unofficial), install lines per OS, token setup (`APPMETRICA_TOKEN` or `auth set`), quick start with §4.3 recipes (placeholders), output and exit codes, skill install (`npx skills add tapyard/appmetrica-cli-rs`, `-g`, non-interactive form, copy-one-file fallback, `DISABLE_TELEMETRY=1` note), the one-line runbook snippet from spec §12, the coverage table, development (`core.hooksPath`, gitleaks), license.
- [ ] `guide install` matches the README lines; test asserts the shared install lines appear in both.
- [ ] Commit.

### Task 6: Release 0.1.0 and the acceptance report

- [ ] Set version `0.1.0`; `scripts/release.sh` (without `--publish`) → tag `v0.1.0` pushed; release workflow green; GitHub Release has five archives, checksums and two installers.
- [ ] Install from the Release with the shell installer on this Mac into a temp `CARGO_HOME`, and with the PowerShell installer on the Windows CI runner (a workflow job that runs the installer and `appmetrica-cli-rs --version`).
- [ ] Acceptance report (spec §11), each item with evidence:
  1. Coverage table complete, every GET row tested.
  2. Live probes 1–6 done, results in `docs/API-NOTES.md`.
  3. Typical queries (spec §4.3 shapes) against the owner's apps give the same numbers as the owner's current tool — a side-by-side table kept outside the public repo (in the phase tracking folder), only the verdict in the report.
  4. Agent trial: a fresh agent session in an empty temp project, with only "проверь в метрике …" style asks, installs the skill and the binary itself and answers three questions correctly (record the transcript link).
- [ ] Stop. The Director brings the report to the owner and asks for the `cargo publish` yes. After the yes: `scripts/release.sh --publish` for the already tagged version (publish step only), then `cargo install appmetrica-cli-rs --locked` in a temp `CARGO_HOME` succeeds.

## Verification Checklist

- [ ] CI and release workflows green; GitHub Release assets present; installers verified on macOS and Windows.
- [ ] `cargo publish --dry-run --locked` clean; `cargo package --list` clean.
- [ ] Skill installs project-locally and globally via `npx skills`.
- [ ] Acceptance report written; publish not run without the owner's yes.
