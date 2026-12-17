#!/usr/bin/env bash
# Wait until CI is green for a commit of main. If there is no run, it starts one: GitHub starts none for what a workflow
# has pushed. The rest is the work of packaging/repeat.sh: it runs jobs again that got no machine, and repeats the whole
# run once if it has failed by itself. Both is known to GitHub, so somebody who asks again later does not begin anew.
# Exit codes: 0 green, anything else it is not, or there is no answer.
# CI_LOOK_EVERY, CI_WAIT and CI_APPEAR are seconds: between two looks, for each attempt, and until a run that was
# started is there. REPEAT_LIMIT is explained in packaging/repeat.sh.
# Usage: GITHUB_REPOSITORY=owner/name packaging/wait-for-ci.sh <commit>
set -euo pipefail

[ $# -eq 1 ] && [[ "$1" =~ ^[0-9a-f]{40}$ ]] || { echo "usage: packaging/wait-for-ci.sh <commit, all 40 digits>" >&2; exit 2; }
base="$1"
cd "$(dirname "$0")/.."
. packaging/github.sh
every="${CI_LOOK_EVERY:-30}" to_appear="${CI_APPEAR:-600}"

# The newest run. One for a pull request has tested something else: the commit merged into its base.
look() {
  gh api "$repository/actions/workflows/ci.yml/runs?head_sha=$base&per_page=100" --jq '
    [.workflow_runs[] | select(.event != "pull_request")] | max_by(.id) | if . then .id else "none" end'
}

started="" silent=0
while :; do
  if id=$(look) && [ -n "$id" ]; then
    silent=0
    [ "$id" = none ] || WHOLE_ONCE=true exec packaging/repeat.sh "$id"
    if [ -z "$started" ]; then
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
