#!/usr/bin/env bash
# Runs scripts/release.sh against a temp clone whose origin is a bare repo in a temp
# dir, with stub cargo, gitleaks and dist first on PATH. Nothing leaves the machine.
set -euo pipefail

repo="$(git rev-parse --show-toplevel)"
release="$repo/scripts/release.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
export STUB_LOG="$tmp/calls.log" STUB_TOKEN_SEEN="$tmp/token-seen"
secret="stub-registry-secret-4711"
failures=0

mkdir "$tmp/bin"
cat > "$tmp/bin/cargo" <<'EOF'
#!/usr/bin/env bash
echo "cargo $*" >> "$STUB_LOG"
case "$*" in
  "package --list"*) printf '%s\n' Cargo.toml Cargo.toml.orig Cargo.lock src/main.rs ;;
  "publish --locked") printf '%s' "${CARGO_REGISTRY_TOKEN-}" > "$STUB_TOKEN_SEEN" ;;
esac
EOF
cat > "$tmp/bin/gitleaks" <<'EOF'
#!/usr/bin/env bash
echo "gitleaks $*" >> "$STUB_LOG"
EOF
cat > "$tmp/bin/dist" <<'EOF'
#!/usr/bin/env bash
echo "dist $*" >> "$STUB_LOG"
[ "$1" != --version ] || echo "cargo-dist ${STUB_DIST_VERSION:-0.34.0}"
EOF
chmod +x "$tmp/bin/"*
export PATH="$tmp/bin:$PATH"
dist_pin="$(awk -F'"' '/^cargo-dist-version = "/ { print $2; exit }' "$repo/dist-workspace.toml")"
export STUB_DIST_VERSION="$dist_pin"

git init -q --bare -b main "$tmp/origin.git"
git clone -q "$repo" "$tmp/work"
cd "$tmp/work"
git checkout -q -B main
git tag -l | xargs -r git tag -d >/dev/null
git config user.name test && git config user.email test@example.invalid
git config core.hooksPath /dev/null
git remote set-url origin "$tmp/origin.git"
git push -q origin main
mkdir local && echo '# stub' > local/gitleaks-private.toml
version="$(awk -F'"' '/^\[/ { pkg = ($0 == "[package]") } pkg && /^version = "/ { print $2; exit }' Cargo.toml)"
tag="v$version"

fail() { echo "FAIL: $*"; failures=$((failures + 1)); }
origin_has_tag() { [ -n "$(git ls-remote --tags origin "refs/tags/$tag")" ]; }
# expect <exit code> <text in output> <release.sh args...>
expect() {
  local code="$1" text="$2" got=0
  shift 2
  : > "$STUB_LOG"
  "$release" "$@" > "$tmp/out" 2>&1 || got=$?
  if [ "$got" != "$code" ] || ! grep -qF -- "$text" "$tmp/out"; then
    fail "release.sh $* -> exit $got, want $code with '$text'"
    sed 's/^/    /' "$tmp/out"
  else
    echo "ok: release.sh $* -> exit $got ($text)"
  fi
}
no_tag_anywhere() {
  if git rev-parse -q --verify "refs/tags/$tag" >/dev/null || origin_has_tag; then
    fail "$1: a tag was created"
  fi
  # Tool probes (--version) are fine; a check that ran is not.
  if [ "${2:-}" != checks-ran ] && grep -qv -- '--version' "$STUB_LOG"; then
    fail "$1: checks ran before the refusal"
  fi
}

touch stray.txt
expect 1 "not clean"
no_tag_anywhere "dirty tree"
rm stray.txt

git checkout -q -b feature
expect 1 "not on main"
no_tag_anywhere "wrong branch"
git checkout -q main

git tag "$tag"
expect 1 "already exists locally"
git tag -d "$tag" >/dev/null

git tag "$tag" && git push -q origin "$tag" && git tag -d "$tag" >/dev/null
expect 1 "already exists on origin"
git push -q origin ":refs/tags/$tag"
no_tag_anywhere "tag on origin"

git clone -q "$tmp/origin.git" "$tmp/other"
git -C "$tmp/other" -c user.name=test -c user.email=test@example.invalid commit -q --allow-empty -m "ahead"
git -C "$tmp/other" push -q origin main
expect 1 "HEAD is not origin/main"
no_tag_anywhere "behind origin"
git pull -q --ff-only origin main

mv local/gitleaks-private.toml "$tmp/private.toml"
expect 1 "private gitleaks deny-list is missing"
no_tag_anywhere "missing deny-list"
expect 0 "WARNING (dry run): the private gitleaks deny-list is missing" --dry-run
mv "$tmp/private.toml" local/gitleaks-private.toml

STUB_DIST_VERSION=0.0.1 expect 1 "is not the pinned $dist_pin"
no_tag_anywhere "wrong dist"

expect 0 "dry run: all checks done" --dry-run
no_tag_anywhere "dry run" checks-ran
for check in "cargo fmt --check" "cargo test --locked" "check --locked --all-targets" \
  "gitleaks git" "local/gitleaks-private.toml" "cargo package --list" "dist plan --tag $tag" \
  "cargo publish --dry-run --locked"; do
  grep -qF -- "$check" "$STUB_LOG" || fail "dry run did not run: $check"
done

expect 1 "does not exist locally" --publish

expect 0 "pushed $tag"
[ "$(git ls-remote origin "refs/tags/$tag^{}" | cut -f1)" = "$(git rev-parse HEAD)" ] || fail "origin has no $tag at HEAD"
[ "$(git ls-remote origin refs/heads/main | cut -f1)" = "$(git rev-parse HEAD)" ] || fail "origin main is not HEAD"
expect 1 "already exists locally"

expect 1 "no CARGO_REGISTRY_TOKEN in .env" --publish
echo "CARGO_REGISTRY_TOKEN=$secret" > .env
expect 0 "published appmetrica-cli-rs $version" --publish
[ "$(cat "$STUB_TOKEN_SEEN" 2>/dev/null)" = "$secret" ] || fail "cargo publish did not get the token in its environment"
grep -qF -- "$secret" "$STUB_LOG" && fail "the token is in cargo's argv"
grep -qF -- "$secret" "$tmp/out" && fail "the token is in the output"

if [ "$failures" = 0 ]; then
  echo "test-release: all passed"
else
  echo "test-release: $failures failed"
  exit 1
fi
