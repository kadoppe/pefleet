#!/usr/bin/env bash
# What somebody automates who lets a goal repair a pull request that exists: "add" with --pr and the branch of that
# pull request, in a repository with a branch "main".
set -uo pipefail

# Everything that this relies on, because a default can change
export PEFLEET_WORKTREE=1
fail() { echo "script-pr.sh: $*" >&2; exit 1; }
did() { pefleet "$@" || fail "this has failed: pefleet $*"; }
refused() { ! pefleet "$@" || fail "this was not refused: pefleet $*"; }

did init
pr=https://github.com/o/r/pull/12
refused add fix "Fix the tests there." --pr "$pr"
refused add fix "Fix the tests there." --branch feature/search --pr "$pr"
git branch feature/search || fail "git cannot make a branch"
did add fix "Fix the tests there." --branch feature/search --pr "$pr" --pipeline quick-pr
pefleet state --span 1h | jq -e '.goals[] | select(.goal == "fix")' > /dev/null || fail "fix is not in the queue"
echo "script-pr.sh: all is well"
