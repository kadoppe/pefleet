#!/usr/bin/env bash
# Check: the goal adds no TODO.
set -euo pipefail   # an error ends this with a code that pefleet calls broken, never with "fine"
export LC_ALL=C     # takes any file as text, whatever its encoding

# What has changed since the goal began. Unlike `git diff`, this does not depend on anybody's settings for git.
todos=$(git diff-index -p "$PEFLEET_GOAL_BASE" -- | awk '/^\+.*TODO/ && !/^\+\+\+ /')
if [ -n "$todos" ]; then
  echo "You added these lines. Do what they say, or take them out:"
  echo "$todos"
  exit 10           # the worker gets what this has printed
fi
