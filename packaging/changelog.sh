#!/usr/bin/env bash
# Print what the changelog says about a version, for the text of its release. The section begins with a line
# "## 1.2.3", which can go on after a blank, as in "## 1.2.3 - 2027-01-31". It ends at the next "## ".
# Usage: packaging/changelog.sh <version> [file]
set -euo pipefail

[ $# -ge 1 ] && [ -n "$1" ] || { echo "usage: packaging/changelog.sh <version> [file]" >&2; exit 2; }
file="${2:-$(dirname "$0")/../CHANGELOG.md}"
[ -f "$file" ] || { echo "there is no changelog: $file" >&2; exit 1; }

# Blank lines are printed only once something follows them. A section with nothing but headings is empty.
VERSION="$1" awk '
  { sub(/\r$/, "") }
  /^## / { inside = ($2 "" == ENVIRON["VERSION"] ""); if (inside) found = 1; next }
  !inside { next }
  /^[ \t]*$/ { if (text != "") blank = blank "\n"; next }
  { text = text blank $0 "\n"; blank = "" }
  !/^#+ / { filled = 1 }
  END {
    version = ENVIRON["VERSION"]
    if (!found) why = "no section \"## " version "\""
    else if (!filled) why = "nothing in the section \"## " version "\""
    if (why != "") { print "the changelog has " why > "/dev/stderr"; exit 1 }
    printf "%s", text
  }
' "$file"
