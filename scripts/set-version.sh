#!/usr/bin/env bash
# Set the EdgeTerm version in the workspace manifest and lockfile.
# Usage: scripts/set-version.sh <major.minor.patch>
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

raw_version="${1:-}"

# Accept CJK full stops that a CJK input method can emit in place of ".".
version="${raw_version//。/.}"
version="${version//．/.}"

semver_pattern='^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$'
if [[ ! "$version" =~ $semver_pattern ]]; then
  echo "Usage: scripts/set-version.sh <major.minor.patch>" >&2
  exit 1
fi

manifest="Cargo.toml"
tmp="${manifest}.tmp"
if ! awk -v ver="$version" '
  BEGIN { in_section = 0; done = 0 }
  $0 == "[workspace.package]" { in_section = 1; print; next }
  in_section && /^\[/ { in_section = 0 }
  in_section && !done && /^version[[:space:]]*=/ {
    print "version = \"" ver "\""
    done = 1
    next
  }
  { print }
  END { if (!done) exit 1 }
' "$manifest" > "$tmp"; then
  rm -f "$tmp"
  echo "Could not update [workspace.package].version in $manifest" >&2
  exit 1
fi
mv "$tmp" "$manifest"

lock="Cargo.lock"
tmp="${lock}.tmp"
if ! awk -v ver="$version" '
  BEGIN {
    split("edgeterm-core edgeterm-gui", names)
    for (i in names) updated[names[i]] = 0
  }
  /^\[\[package\]\]$/ { in_pkg = 1; pkg = ""; print; next }
  in_pkg && /^name = "/ {
    pkg = $0
    sub(/^name = "/, "", pkg)
    sub(/"$/, "", pkg)
    print
    next
  }
  in_pkg && /^version = "/ && (pkg in updated) {
    print "version = \"" ver "\""
    updated[pkg] = 1
    next
  }
  { print }
  END {
    ok = 1
    for (name in updated) {
      if (!updated[name]) {
        print "Could not update " name " in " lock > "/dev/stderr"
        ok = 0
      }
    }
    if (!ok) exit 1
  }
' "$lock" > "$tmp"; then
  rm -f "$tmp"
  exit 1
fi
mv "$tmp" "$lock"

echo "EdgeTerm version set to ${version}"
