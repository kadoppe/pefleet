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

# The newest run. One for a pull request has tested something else: the commit merged into its base.
look() {
  gh api "$repository/actions/workflows/ci.yml/runs?head_sha=$base&per_page=100" |
    jq -er --arg repo "$GITHUB_REPOSITORY" --arg sha "$base" "$ci_identity"'
      select((.workflow_runs | type == "array") and .total_count == (.workflow_runs|length)) |
      [.workflow_runs[] | select(eligible)] | max_by(.id) | if . then .id else "none" end'
}

# Failed-job reruns retain earlier successes. The latest jobs must account
# for every leg, including the ones that did not need another machine.
verify() {
  local id="$1" attempt="$2"
  [[ "$id" =~ ^[1-9][0-9]*$ && "$attempt" =~ ^[1-9][0-9]*$ ]] || stop "Missing CI run or attempt."
  gh api "$repository/actions/runs/$id/jobs?filter=latest&per_page=100" |
    jq -se --arg sha "$base" --arg id "$id" '
      length == 1 and (.[0] | .total_count == 6 and
      ([.jobs[].name] | sort) == (["Rust (macos-latest)", "Rust (ubuntu-latest)",
        "Outside, release build (macos-latest)", "Outside, release build (ubuntu-latest)",
        "Update from newest", "Update from v0.10.0"] | sort) and
      all(.jobs[]; .head_sha == $sha and (.run_id|tostring) == $id and
        .status == "completed" and .conclusion == "success"))' >/dev/null || stop "Incomplete CI for $base."
  [ "$(look)" = "$id" ] || stop "CI run $id is no longer current for $base."
  ci_run "$id" "$base" |
    jq -se --arg n "$attempt" 'length == 1 and (.[0] | (.run_attempt|tostring) == $n and .status == "completed" and .conclusion == "success")' >/dev/null ||
    stop "CI run $id attempt $attempt is no longer green for $base."
}

if [ $# -eq 3 ]; then
  verify "$2" "$3"
  exit 0
fi

started="" silent=0
while :; do
  if id=$(look) && [ -n "$id" ]; then
    silent=0
    if [ "$id" != none ]; then
      attempt=$(CI_BASE="$base" packaging/repeat.sh "$id")
      verify "$id" "$attempt"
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
