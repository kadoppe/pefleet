#!/usr/bin/env bash
# Print the rows that the real runs of a commit have given for the table in docs/TERMINALS.md, for packaging/prepare.sh,
# which checks their form. tests/nightly-real-run.sh has put them into the statuses real-run/<terminal> of the commit.
# The table can also wait for the next release. So if GitHub does not answer, this says so, prints nothing and ends well.
# Usage: GITHUB_REPOSITORY=owner/name packaging/real-rows.sh <commit>
set -euo pipefail

[ $# -eq 1 ] && [[ "$1" =~ ^[0-9a-f]{40}$ ]] || { echo "usage: packaging/real-rows.sh <commit, all 40 digits>" >&2; exit 2; }
cd "$(dirname "$0")/.."
. packaging/github.sh

# GitHub gives the newest status of each context
if rows=$(gh api "$repository/commits/$1/status?per_page=100" \
  --jq '.statuses[] | select((.context | startswith("real-run/")) and .state == "success") | .description // empty'); then
  [ -z "$rows" ] || printf '%s\n' "$rows"
else
  note "GitHub has not said how the real runs of $1 went, so the table in docs/TERMINALS.md stays as it is."
fi
