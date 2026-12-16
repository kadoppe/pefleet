#!/usr/bin/env bash
# Make the working tree that of a version: set it in Cargo.toml, bring it into Cargo.lock, and make its section in
# CHANGELOG.md out of changelog.d. Commits nothing. If anything fails, it puts these files back as they were.
# Only one may run at a time, and nobody should edit these files meanwhile.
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
    cp "$before/Cargo.toml" "$before/Cargo.lock" "$before/CHANGELOG.md" .
    # Only those that were removed
    mkdir -p changelog.d
    for file in "$before"/changelog.d/*; do
      [ ! -f "$file" ] || [ -e "changelog.d/${file##*/}" ] || cp "$file" changelog.d/
    done
    echo "The version and the changelog are as before" >&2
  fi
  rm -r "${before:?}"
}
trap finish EXIT
cp Cargo.toml Cargo.lock CHANGELOG.md "$before/"
[ ! -d changelog.d ] || cp -R changelog.d "$before/"
changed=1

VERSION="$version" awk '
  /^\[/ { inside = /^\[workspace\.package\]/ }
  inside && /^version *=/ {
    split($0, quoted, "\"")
    split(quoted[2], old, "."); split(ENVIRON["VERSION"], new, ".")
    for (i = 1; i < 3 && old[i] + 0 == new[i] + 0; i++);
    if (new[i] + 0 < old[i] + 0) {
      print ENVIRON["VERSION"] " is lower than " quoted[2] ", and nobody would get it as an update" > "/dev/stderr"
      exit failed = 1
    }
    sub(/"[^"]*"/, "\"" ENVIRON["VERSION"] "\"")
    found = 1
  }
  { print }
  END { if (failed) exit 1; if (!found) { print "Cargo.toml: [workspace.package] has no version" > "/dev/stderr"; exit 1 } }
' "$before/Cargo.toml" > Cargo.toml
cargo update --workspace

# The last step, because it removes files
packaging/collect.sh "$version"
changed=
