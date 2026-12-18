#!/usr/bin/env bash
# Replace CJK/fullwidth full stops that a CJK input method can emit in place
# of "." when a version is edited by hand. Flatpak and archive names derive
# from this version, so a stray "。" would end up in the release assets.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

normalize() {
  local value="$1"
  value="${value//。/.}"
  value="${value//．/.}"
  printf '%s' "$value"
}

raw_version="$(awk -F '"' '
  /^\[workspace\.package\]$/ { in_package=1; next }
  in_package && /^\[/ { in_package=0 }
  in_package && /^version[[:space:]]*=/ { print $2; exit }
' Cargo.toml)"

if [[ -z "$raw_version" ]]; then
  echo "Could not read [workspace.package].version from Cargo.toml" >&2
  exit 1
fi

normalized="$(normalize "$raw_version")"
if [[ "$raw_version" == "$normalized" ]]; then
  exit 0
fi

echo "Normalizing version separators: ${raw_version} -> ${normalized}"
scripts/set-version.sh "$normalized"
