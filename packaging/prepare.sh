#!/usr/bin/env bash
# Make the working tree that of a version: set it in Cargo.toml, bring it into Cargo.lock, and make its section in
# CHANGELOG.md out of changelog.d. Commits nothing. If anything fails, Cargo.toml and Cargo.lock are as before.
# Usage: packaging/prepare.sh <version>, for example the one that packaging/next-version.sh prints
set -euo pipefail

version="${1:-}"
[ $# -eq 1 ] && [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+[0-9A-Za-z.+-]*$ ]] \
  || { echo "usage: packaging/prepare.sh <version without v>" >&2; exit 2; }
cd "$(dirname "$0")/.."
packaging/collect.sh --check > /dev/null

before=$(mktemp -d)
changed=
finish() {
  if [ -n "$changed" ]; then
    cp "$before/Cargo.toml" "$before/Cargo.lock" .
    echo "Cargo.toml and Cargo.lock are as before" >&2
  fi
  rm -r "${before:?}"
}
trap finish EXIT
cp Cargo.toml Cargo.lock "$before/"
changed=1

VERSION="$version" awk '
  /^\[/ { inside = /^\[workspace\.package\]/ }
  inside && /^version *=/ { sub(/"[^"]*"/, "\"" ENVIRON["VERSION"] "\""); found = 1 }
  { print }
  END { if (!found) { print "Cargo.toml: [workspace.package] has no version" > "/dev/stderr"; exit 1 } }
' "$before/Cargo.toml" > Cargo.toml
cargo update --workspace

# The last step, because it removes files. If it refuses, it has changed nothing.
packaging/collect.sh "$version"
changed=
