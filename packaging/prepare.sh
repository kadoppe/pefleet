#!/usr/bin/env bash
# Make the working tree that of a version: set it in Cargo.toml, bring it into Cargo.lock, and make its section in
# CHANGELOG.md out of changelog.d. Commits nothing. If anything fails, it puts these files back as they were.
# Only one may run at a time, and nobody should edit these files meanwhile.
#
# <rows> is a file with rows for the table in docs/TERMINALS.md, one per line, as tests/real-run.sh prints them and
# tests/nightly-real-run.sh sends them to GitHub. They have to come from runs of the commit that becomes this version, so
# with the number from before. The new one takes its place here, because nothing else in the program changes. These rows
# come from outside and get into a document, so one that does not have exactly this form is left out. That is no failure. Of
# two for the same terminal, the first one counts, because GitHub gives the newest status first.
# Usage: packaging/prepare.sh <version> [<rows>], for example with the version that packaging/next-version.sh prints
set -euo pipefail
export LC_ALL=C  # a letter is one of a to z

version="${1:-}"
rows="${2:-}"
[ $# -ge 1 ] && [ $# -le 2 ] && [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+[0-9A-Za-z.+-]*$ ]] \
  || { echo "usage: packaging/prepare.sh <version without v> [<file with rows for docs/TERMINALS.md>]" >&2; exit 2; }
# Before the directory changes. Read only once
[ $# -eq 1 ] || rows=$(cat -- "$rows") || exit 2
cd "$(dirname "$0")/.."
packaging/collect.sh --check > /dev/null

before=$(mktemp -d)
changed=
finish() {
  if [ -n "$changed" ]; then
    cp "$before/Cargo.toml" "$before/Cargo.lock" "$before/CHANGELOG.md" .
    [ ! -f "$before/TERMINALS.md" ] || cp "$before/TERMINALS.md" docs/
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
[ -z "$rows" ] || cp docs/TERMINALS.md "$before/"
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

# Put one row in place of that of the same terminal, in the table of real runs
old=$(awk '/^\[/ { inside = /^\[workspace\.package\]/ } inside && /^version *=/ { split($0, quoted, "\""); print quoted[2] }' "$before/Cargo.toml")
name='[0-9][0-9A-Za-z.+_-]*'
form="^(\\| (Herdr|Rex|tmux|Orca) $name \\| $name \\| )($name)( \\| (macOS|Linux) \\| [0-9]{4}-[0-9]{2}-[0-9]{2} \\|)\$"
seen=" "
while IFS= read -r row; do
  [ -n "$row" ] || continue
  if ! [[ "$row" =~ $form ]] || [ "${BASH_REMATCH[3]}" != "$old" ]; then
    printf 'Left out, because this is no row of a real run with %s: %q\n' "$old" "$row" >&2
    continue
  fi
  row="${BASH_REMATCH[1]}$version${BASH_REMATCH[4]}"; terminal="${BASH_REMATCH[2]}"
  case "$seen" in *" $terminal "*) printf 'Left out, because there was a newer row for this terminal: %s\n' "$row" >&2; continue ;; esac
  seen="$seen$terminal "
  ROW="$row" NAME="$terminal" awk '
    /^\| Terminal \| Claude Code \| pefleet \| System \| Day \|$/ { inside = 1 }
    !/^\|/ { inside = 0 }
    inside && $2 == ENVIRON["NAME"] { print ENVIRON["ROW"]; found++; next }
    { print }
    END { exit (found != 1) }
  ' docs/TERMINALS.md > "$before/new.md" ||
    { printf 'Left out, because the table does not have one row for this terminal: %s\n' "$row" >&2; continue; }
  cat "$before/new.md" > docs/TERMINALS.md
done <<< "$rows"

# The last step, because it removes files
packaging/collect.sh "$version"
changed=
