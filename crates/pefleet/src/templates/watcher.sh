#!/usr/bin/env bash
# Watcher: the branch has everything that is on the branch it is meant for, such as main. This does not fetch.
set -euo pipefail          # an error ends this with a code that pefleet calls broken, never with "fine"

if [ "$PEFLEET_GOAL_STATUS" = "done" ]; then exit 0; fi   # its work may be merged already
target=${PEFLEET_GOAL_TARGET:?the goal is meant for no branch}
commit=$(git rev-parse --verify "refs/heads/$target")
behind=$(git rev-list --count "HEAD..$commit")
if [ "$behind" != 0 ]; then
  echo "behind:$commit"    # the key names the problem. A goal never gets an errand for the same key twice
  echo "Your branch lacks the last commits of $target ($behind). Merge $target into it, and run the tests."
  exit 10                  # the worker gets everything after the first line
fi
