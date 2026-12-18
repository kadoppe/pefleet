#!/usr/bin/env bash
# What somebody automates with pefleet when a goal names its agent: "add" takes the kind, and refuses an empty one.
set -uo pipefail

# Everything that this relies on, because a default can change
export PEFLEET_WORKTREE=1 PEFLEET_WAIT_HUMAN=1
fail() { echo "script-agent-kind.sh: $*" >&2; exit 1; }
did() { pefleet "$@" || fail "this has failed: pefleet $*"; }
refused() { ! pefleet "$@" || fail "this was not refused: pefleet $*"; }

did init
# Another agent than the default one, in a terminal that can run it
did add one "Write a parser" --agent-kind codex --agent-args '--approve-for-me' --backend herdr
refused add two "Something" --agent-kind ''
did check
echo "script-agent-kind.sh: all is well"
