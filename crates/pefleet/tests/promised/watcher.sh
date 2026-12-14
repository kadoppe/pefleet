#!/usr/bin/env bash
# A watcher that always finds the same. What that is depends on the ID of the goal.
# pefleet-needs: git
set -euo pipefail

wrong() { echo "watcher.sh: $*" >&2; exit 1; }
[ -z "$(cat)" ] || wrong "something is on the standard input"
[ "$(pwd -P)" = "$(cd "$PEFLEET_GOAL_WORKTREE" && pwd -P)" ] || wrong "this is not the top of the worktree"
[ "$PEFLEET_STEP" = look ] || wrong "this is the gate look, and not $PEFLEET_STEP"
[ "$PEFLEET_GOAL_STATUS" = gate ] || wrong "the goal is at its gate, and not $PEFLEET_GOAL_STATUS"
git merge-base --is-ancestor "$PEFLEET_STEP_COMMIT" HEAD || wrong "another commit: $PEFLEET_STEP_COMMIT"

case "$PEFLEET_GOAL_ID" in
  fix) printf 'names:1\nRepair the names\n'; exit 10 ;;
  person) echo "Somebody asks for you"; exit 20 ;;
  later) echo "Not known yet"; exit 30 ;;
  broken) echo "This is for nobody"; exit 7 ;;
esac
