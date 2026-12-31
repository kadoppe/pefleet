#!/usr/bin/env bash
# Wait until CI is green for a commit of main. If there is no run, it starts one: GitHub starts none for what a workflow
# has pushed. With a run ID and attempt, only verify the original result again.
# Exit codes: 0 green, anything else it is not, or there is no answer.
# CI_LOOK_EVERY, CI_WAIT and CI_APPEAR are seconds: between two looks, for each attempt, and until a run that was
# started is there. REPEAT_LIMIT is explained in packaging/repeat.sh.
# Usage: GITHUB_REPOSITORY=owner/name packaging/wait-for-ci.sh <commit>
set -euo pipefail

{ [ $# -eq 1 ] || [ $# -eq 3 ]; } && [[ "$1" =~ ^[0-9a-f]{40}$ ]] || { echo "usage: packaging/wait-for-ci.sh <commit, all 40 digits>" >&2; exit 2; }
base="$1"
cd "$(dirname "$0")/.."
. packaging/github.sh
every="${CI_LOOK_EVERY:-30}" to_appear="${CI_APPEAR:-600}"

if [ $# -eq 3 ]; then
  verified_ci_jobs "$base" "$2" "$3" >/dev/null
  exit 0
fi

started="" silent=0
while :; do
  if id=$(latest_ci "$base") && [ -n "$id" ]; then
    silent=0
    if [ "$id" != none ]; then
      attempt=$(CI_BASE="$base" packaging/repeat.sh "$id")
      verified_ci_jobs "$base" "$id" "$attempt" >/dev/null
      if [ -n "${GITHUB_OUTPUT:-}" ]; then
        printf 'run=%s\nattempt=%s\n' "$id" "$attempt" >> "$GITHUB_OUTPUT"
      fi
      exit 0
    fi
    if [ -z "$started" ]; then
      [ "$(ask "$repository/commits/main" --jq .sha)" = "$base" ] || stop "main has moved on."
      ask "$repository/actions/workflows/ci.yml/dispatches" --method POST -f ref=main > /dev/null
      started="$SECONDS"
    elif [ $((SECONDS - started)) -ge "$to_appear" ]; then
      stop "CI was started, but not for $base. Probably main has moved on, so begin again with what it has now."
    fi
  else
    silent=$((silent + 1))
    [ "$silent" -lt 10 ] || stop "GitHub has not said for a while whether CI is green for $base."
  fi
  sleep "$every"
done
