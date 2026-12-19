#!/usr/bin/env bash
# Fails when the crate package would hold anything beyond the sources, data, README,
# LICENSE and Cargo files (no local/, .env, tests/, scripts/, docs/, skills/ ...).
# Used by CI and scripts/release.sh. --allow-dirty: the list reflects the working tree.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
list="$(cargo package --list --locked --allow-dirty)"
extra="$(printf '%s\n' "$list" | grep -Ev '^(src/.+|data/.+|README\.md|LICENSE|Cargo\.toml|Cargo\.toml\.orig|Cargo\.lock|\.cargo_vcs_info\.json)$' || true)"
if [ -n "$extra" ]; then
    echo "check-package: files outside the allowlist would be published:" >&2
    printf '%s\n' "$extra" >&2
    exit 1
fi
echo "check-package: $(printf '%s\n' "$list" | wc -l | tr -d ' ') files, all allowed"
