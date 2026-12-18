# appmetrica-cli-rs

A command-line client for the [AppMetrica](https://appmetrica.yandex.com/) API: reports, Logs API
exports, crashes and app management data, printed as compact TSV or JSON.

**Unofficial.** This project is not affiliated with, endorsed by or supported by Yandex.

**Read-only.** The CLI sends only HTTP `GET` requests; it has no command that creates, changes or
deletes anything. The Post API has no read endpoints and is not covered.

**Status:** under development; no release yet.

## License

MIT, see [LICENSE](LICENSE).

## Development

- Rust 1.89 or newer.
- Checks: `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`,
  `cargo test --locked`.
- Enable the pre-commit hook once per clone: `git config core.hooksPath scripts/hooks`.
  The hook needs [gitleaks](https://github.com/gitleaks/gitleaks) installed and refuses to commit
  without it.
