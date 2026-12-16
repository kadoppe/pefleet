#!/usr/bin/env bash
# Wait until CI is green for a commit of main. If there is no run, it starts one: GitHub starts none for what a workflow
# has pushed. If the first attempt is not green, it repeats the whole run once, because sometimes there is no machine.
# How often there was an attempt is known to GitHub, so somebody who asks again later does not repeat it once more.
# Exit codes: 0 green, anything else it is not, or there is no answer.
# CI_LOOK_EVERY, CI_WAIT and CI_APPEAR are seconds: between two looks, for each attempt, and until a run that was
# started is there.
# Usage: GITHUB_REPOSITORY=owner/name packaging/wait-for-ci.sh <commit>
set -euo pipefail

[ $# -eq 1 ] && [[ "$1" =~ ^[0-9a-f]{40}$ ]] || { echo "usage: packaging/wait-for-ci.sh <commit, all 40 digits>" >&2; exit 2; }
base="$1"
cd "$(dirname "$0")/.."
. packaging/github.sh
every="${CI_LOOK_EVERY:-30}" wait="${CI_WAIT:-5400}"
to_appear="${CI_APPEAR:-600}"

# The newest run. One for a pull request has tested something else: the commit merged into its base.
look() {
  gh api "$repository/actions/workflows/ci.yml/runs?head_sha=$base&per_page=100" --jq '
    [.workflow_runs[] | select(.event != "pull_request")] | max_by(.id)
    | if . then "\(.id) \(.run_attempt) \(.status) \(.conclusion) \(.html_url)" else "none" end'
}

started="" repeated="" silent=0
end=$((SECONDS + wait))
while :; do
  if run=$(look) && [ -n "$run" ]; then
    silent=0
    read -r id attempt status conclusion url <<< "$run"
    if [ "$id" = none ]; then
      url="there is no run"
      if [ -z "$started" ]; then
        ask "$repository/actions/workflows/ci.yml/dispatches" --method POST -f ref=main > /dev/null
        started="$SECONDS"
      elif [ $((SECONDS - started)) -ge "$to_appear" ]; then
        stop "CI was started, but not for $base. Probably main has moved on, so begin again with what it has now."
      fi
    elif [ "$status" = completed ] && [ "$conclusion" = success ]; then
      [ "$attempt" -eq 1 ] || note "CI was green only after a repetition, so look whether a test is flaky: $url"
      exit 0
    elif [ "$status" = completed ] && [ "$attempt" -gt 1 ]; then
      stop "CI is not green, also after a repetition ($conclusion): $url"
    elif [ "$status" = completed ] && [ -z "$repeated" ]; then
      ask "$repository/actions/runs/$id/rerun" --method POST > /dev/null
      repeated=1
      end=$((SECONDS + wait))
    fi # else it runs, or GitHub still shows the attempt before
  else
    silent=$((silent + 1))
    [ "$silent" -lt 10 ] || stop "GitHub has not said for a while whether CI is green for $base."
  fi
  [ "$SECONDS" -lt "$end" ] || stop "CI has not ended within $((wait / 60)) minutes: ${url:-no answer}"
  sleep "$every"
done
