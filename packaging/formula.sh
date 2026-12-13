#!/usr/bin/env bash
# Print the Homebrew formula for a release. Reads the SHA256SUMS of the release from standard input:
#   gh release download v1.2.3 --pattern SHA256SUMS --output - | packaging/formula.sh 1.2.3
# Usage: packaging/formula.sh <version>
set -euo pipefail

version="${1:-}"
[[ "$version" =~ ^[0-9][0-9A-Za-z.+-]*$ ]] \
  || { echo "usage: packaging/formula.sh <version without v> < SHA256SUMS" >&2; exit 2; }

# The first input has the checksums. In the formula, each sha256 belongs to the url before it.
formula=$(VERSION="$version" awk '
  function fail(why) { print why > "/dev/stderr"; failed = 1; exit 1 }
  FNR == 1 { input++ }
  input == 1 { sub(/^\*/, "", $2); sums[$2] = $1; next }
  $1 == "version" { sub(/"[^"]*"/, "\"" ENVIRON["VERSION"] "\"") }
  $1 == "url" {
    archive = $2
    gsub(/^.*\/|"$/, "", archive)
    sub(/#\{version\}/, ENVIRON["VERSION"], archive)
  }
  $1 == "sha256" {
    sum = sums[archive]
    if (sum == "") fail("SHA256SUMS has no " archive)
    if (length(sum) != 64 || sum ~ /[^0-9a-f]/ || sum ~ /^0+$/) fail("not a checksum of " archive ": " sum)
    sub(/"[^"]*"/, "\"" sum "\"")
  }
  { print }
  END { if (!failed && input < 2) fail("SHA256SUMS is empty") }
' - "$(dirname "$0")/Formula/pefleet.rb")
printf '%s\n' "$formula"
