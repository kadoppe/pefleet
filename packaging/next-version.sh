#!/usr/bin/env bash
# Print the version that comes after the one in Cargo.toml. What is in changelog.d and under "## Unreleased" in
# CHANGELOG.md decides which number goes up: the last one if there is only "Fixed", otherwise the one in the middle.
# The first one never goes up here, because 1.0 is for a person to choose. Changes nothing.
# With --why, it prints the section "What you have to do" instead, with its heading, or nothing if there is none.
# Exit codes, also with --why: 0 there is a next version, 10 nothing has changed, anything else something is wrong.
# Usage: packaging/next-version.sh [--why]
set -euo pipefail
export LC_ALL=C  # the same order of files as in collect.sh

[ $# -eq 0 ] || { [ $# -eq 1 ] && [ "$1" = --why ]; } || { echo "usage: packaging/next-version.sh [--why]" >&2; exit 2; }
why="${1:-}"
cd "$(dirname "$0")/.."

# After this, the form is right, so what follows does not look for mistakes
packaging/collect.sh --check > /dev/null || exit 1

version=$(awk '/^\[/ { inside = /^\[workspace\.package\]/ } inside && /^version *=/ { print }' Cargo.toml) || exit 1
[[ "$version" =~ ^version\ *=\ *\"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\" ]] \
  || { echo "Cargo.toml: [workspace.package] has no version like 1.2.3, but: ${version:-none}" >&2; exit 1; }
major="${BASH_REMATCH[1]}" minor="${BASH_REMATCH[2]}" patch="${BASH_REMATCH[3]}"

set --
for file in changelog.d/*.md; do
  [ ! -e "$file" ] || set -- "$@" "$file"
done

# The first line says which number goes up, and is empty if nothing has changed. The section comes after it. A heading
# without a point does not count, because collect.sh leaves it out.
found=$(awk '
  { sub(/\r$/, "") }
  FNR == 1 { title = ""; inside = FILENAME != ARGV[1] }
  FILENAME == ARGV[1] && /^## / { title = ""; inside = $2 == "Unreleased"; next }
  !inside { next }
  /^#/ { title = $0; sub(/^### +/, "", title); sub(/[ \t]+$/, "", title); blank = ""; begun = 0; next }
  /^[ \t]*$/ { if (begun) blank = blank "\n"; next }
  /^- / { begun = 1; if (title != "Fixed") number = "minor"; else if (number == "") number = "patch" }
  title == "What you have to do" { section = section blank $0 "\n" }
  { blank = "" }
  END {
    print number
    if (section != "") printf "### What you have to do\n\n%s", section
  }
' CHANGELOG.md "$@") || exit 1

case "${found%%$'\n'*}" in
  minor) next="$major.$((minor + 1)).0" ;;
  patch) next="$major.$minor.$((patch + 1))" ;;
  *) echo "nothing has changed since $major.$minor.$patch" >&2; exit 10 ;;
esac
if [ -z "$why" ]; then
  echo "$next"
elif [[ "$found" = *$'\n'* ]]; then
  echo "${found#*$'\n'}"
fi
