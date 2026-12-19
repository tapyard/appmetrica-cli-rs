#!/usr/bin/env bash
# Tags the version in Cargo.toml on main and pushes it; dist's release.yml builds the
# archives and installers and creates the GitHub Release. Run from the main checkout
# (the one with .env and local/), on main, equal to origin/main, with a clean tree.
#
#   scripts/release.sh            # every check, then tag v<version> and push main + tag
#   scripts/release.sh --dry-run  # every check, no tag, no push
#   scripts/release.sh --publish  # crates.io only, for v<version> already tagged at HEAD
#                                 # (the owner's explicit yes first; uses CARGO_REGISTRY_TOKEN from .env)
#
# --publish runs only while main is still at the tag: publish before anything else lands
# on main, or publish that version by hand from the tag later.
#
# Recovery: a release that fails after the tag push becomes the next patch version;
# tags are never deleted.
set -euo pipefail
# The registry token exists only in the environment of the one upload command.
unset CARGO_REGISTRY_TOKEN CARGO_REGISTRIES_CRATES_IO_TOKEN

mode=release
case "${1:-}" in
  "") ;;
  --dry-run) mode=dry ;;
  --publish) mode=publish ;;
  *) echo "usage: $0 [--dry-run | --publish]" >&2; exit 2 ;;
esac
[ $# -le 1 ] || { echo "usage: $0 [--dry-run | --publish]" >&2; exit 2; }

cd "$(git rev-parse --show-toplevel)"
die() { echo "release: $*" >&2; exit 1; }
note() { echo "release: $*"; }
run() { note "\$ $*"; "$@"; }
# A missing tool or file fails a real run and is only reported in a dry run.
require() {
  if [ "$mode" = dry ]; then
    note "WARNING (dry run): $*"
  else
    die "$*"
  fi
}

clean() { [ -z "$(git status --porcelain)" ] || die "the working tree is not clean"; }
clean
[ "$(git branch --show-current)" = main ] || die "not on main"
git fetch -q origin main
[ "$(git rev-parse HEAD)" = "$(git rev-parse origin/main)" ] || die "HEAD is not origin/main (pull or push first)"

version="$(awk -F'"' '/^\[/ { pkg = ($0 == "[package]") } pkg && /^version = "/ { print $2; exit }' Cargo.toml)"
[ -n "$version" ] || die "no [package] version in Cargo.toml"
tag="v$version"
msrv="$(awk -F'"' '/^rust-version = "/ { print $2; exit }' Cargo.toml)"
dist_pin="$(awk -F'"' '/^cargo-dist-version = "/ { print $2; exit }' dist-workspace.toml)"
[ -n "$msrv" ] && [ -n "$dist_pin" ] || die "no rust-version in Cargo.toml or cargo-dist-version in dist-workspace.toml"
head="$(git rev-parse HEAD)"
# The commit a tag on origin points at (peeled for annotated tags), empty when absent.
remote_tag_commit() {
  local refs
  refs="$(git ls-remote --tags origin "refs/tags/$tag" "refs/tags/$tag^{}")"
  printf '%s\n' "$refs" | awk -v t="refs/tags/$tag" '$2 == t "^{}" { p = $1 } $2 == t { l = $1 } END { print (p != "" ? p : l) }'
}

if [ "$mode" = publish ]; then
  git rev-parse -q --verify "refs/tags/$tag" >/dev/null || die "$tag does not exist locally; release it first"
  [ "$(git rev-parse "$tag^{commit}")" = "$head" ] || die "$tag does not point at HEAD"
  [ "$(remote_tag_commit)" = "$head" ] || die "$tag is not on origin at HEAD"
  grep -qs '^CARGO_REGISTRY_TOKEN=.' .env ||
    die "no CARGO_REGISTRY_TOKEN in .env (hint: add a line CARGO_REGISTRY_TOKEN=<crates.io token> to the gitignored .env)"
  env_file="$PWD/.env"
  # Both cargo steps run in a private detached checkout of the verified commit, so a commit or
  # edit in this checkout meanwhile cannot change what is uploaded. Nothing private is copied.
  pinned_dir="$(mktemp -d)"
  pinned="$pinned_dir/appmetrica-cli-rs"
  trap 'git worktree remove --force "$pinned" >/dev/null 2>&1; rm -rf "$pinned_dir"' EXIT
  git worktree add -q --detach "$pinned" "$head"
  (cd "$pinned" && run cargo publish --dry-run --locked)
  [ "$(remote_tag_commit)" = "$head" ] || die "$tag on origin moved during the dry run"
  [ "$(git -C "$pinned" rev-parse HEAD)" = "$head" ] || die "the pinned checkout moved during the dry run"
  [ -z "$(git -C "$pinned" status --porcelain)" ] || die "the pinned checkout is not clean"
  # Tracing would print the token; it stays off to the end of the script.
  { set +x; } 2>/dev/null
  # The dry run just built this commit; --no-verify keeps the token away from every build script.
  note "\$ cargo publish --locked --no-verify (in $pinned at $head; CARGO_REGISTRY_TOKEN from .env)"
  (cd "$pinned" && CARGO_REGISTRY_TOKEN="$(sed -n 's/^CARGO_REGISTRY_TOKEN=//p' "$env_file" | head -1)" cargo publish --locked --no-verify)
  note "published appmetrica-cli-rs $version on crates.io"
  exit 0
fi

git rev-parse -q --verify "refs/tags/$tag" >/dev/null && die "$tag already exists locally"
remote_tags="$(git ls-remote --tags origin "refs/tags/$tag")"
[ -z "$remote_tags" ] || die "$tag already exists on origin"

# Tools and files first, so a real run fails before the long checks.
private="$(git rev-parse --path-format=absolute --git-common-dir)/../local/gitleaks-private.toml"
[ -f "$private" ] || { require "the private gitleaks deny-list is missing: $private"; private=""; }
has_msrv=1
cargo "+$msrv" --version >/dev/null 2>&1 || { require "toolchain $msrv is not installed (rustup toolchain install $msrv)"; has_msrv=0; }
has_dist=1
if ! command -v dist >/dev/null 2>&1; then
  require "dist is not installed (want $dist_pin)"; has_dist=0
elif [ "$(dist --version | awk '{ print $2 }')" != "$dist_pin" ]; then
  require "dist $(dist --version | awk '{ print $2 }') is not the pinned $dist_pin"
fi

note "checks for $tag at $head"
run cargo fmt --check
run cargo clippy --all-targets --locked -- -D warnings
run cargo test --locked
if [ "$has_msrv" = 1 ]; then
  run cargo "+$msrv" check --locked --all-targets
else
  note "skipped: cargo +$msrv check"
fi
run gitleaks git --redact --no-banner --log-opts=--all --config .gitleaks.toml .
if [ -n "$private" ]; then
  run gitleaks git --redact --no-banner --log-opts=--all --config "$private" .
else
  note "skipped: gitleaks with the private deny-list"
fi
run scripts/check-package.sh
if [ "$has_dist" = 1 ]; then
  run dist plan --tag "$tag"
else
  note "skipped: dist plan"
fi
run cargo publish --dry-run --locked
clean
[ "$(git rev-parse HEAD)" = "$head" ] || die "HEAD moved during the checks"

if [ "$mode" = dry ]; then
  note "dry run: all checks done; would run: git tag -a $tag -m \"appmetrica-cli-rs $version\" $head && git push --atomic origin $head:refs/heads/main refs/tags/$tag"
  exit 0
fi
# Tag and push exactly the checked commit; --atomic: no tag on origin unless main moves too.
run git tag -a "$tag" -m "appmetrica-cli-rs $version" "$head"
run git push --atomic origin "$head:refs/heads/main" "refs/tags/$tag"
note "pushed $tag; dist's Release workflow builds it. crates.io waits for the owner's yes: $0 --publish"
