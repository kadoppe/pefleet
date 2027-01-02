#!/usr/bin/env bash
# Wait until a run of a workflow is green, and run its failed jobs again as long as the only reason is that GitHub had no
# machine for them. If a job has started and failed, or anything else is unclear, that is a failure of the run itself.
# GitHub counts the attempts of a run. So several of these can watch the same one without repeating it more often, and
# each looks again before it repeats anything.
# Exit codes: 0 green, 10 the run has failed by itself or the schedule has started a newer one, 1 machines were
# missing to the end or there is no answer, 2 wrong words.
# REPEAT_LIMIT: if machines were missing in an attempt up to this one, there is another. 3 if it is empty, and 0 is never.
# CI_BASE: Daily release may retry confirmed failed CI jobs once for this commit.
# On success print the attempt for the caller to verify.
# LOOK=true: only say what is wrong with the newest attempt.
# REPEAT_PAUSE, CI_LOOK_EVERY and CI_WAIT are seconds: before a repetition, between two looks, and for each attempt.
# Usage: GITHUB_REPOSITORY=owner/name packaging/repeat.sh <ID of the run>
set -euo pipefail

limit="${REPEAT_LIMIT:-3}"
[ $# -eq 1 ] && [[ "$1" =~ ^[0-9]+$ ]] || { echo "usage: packaging/repeat.sh <ID of the run>" >&2; exit 2; }
id="$1"
cd "$(dirname "$0")/.."
. packaging/github.sh
[[ "$limit" =~ ^[0-9]{1,2}$ ]] || stop "REPEAT_LIMIT has to be a number up to 99, and not: $limit"
limit=$((10#$limit))
run="$repository/actions/runs/$id"
every="${CI_LOOK_EVERY:-30}" wait="${CI_WAIT:-5400}" pause="${REPEAT_PAUSE:-600}"

# The state of the run: "attempt status conclusion path address name"
look() {
  if [ -n "${CI_BASE:-}" ]; then
    ci_run "$id" "$CI_BASE" | jq -r '"\(.run_attempt) \(.status) \(.conclusion) \(.path) \(.html_url) \(.name)"'
    return
  fi
  gh api "$run" --jq '"\(.run_attempt) \(.status) \(.conclusion) \(.path) \(.html_url) \(.name)"'
}

# Why is attempt $1 not green? 0: only machines were missing, 1: it has failed by itself, 2: GitHub does not say.
# $names gets the jobs. A job that somebody has cancelled before it began looks the same, except for the annotation.
# GitHub does not document that text. If it changes, nothing is repeated any more.
names="" confirmed=""
judge() {
  local jobs ids job said
  confirmed=""
  jobs=$(gh api "$run/attempts/$1/jobs?per_page=100" --jq '{total_count,
    complete: (.total_count == (.jobs|length)),
    skipped: any(.jobs[]; .conclusion == "skipped" and .name != "Mac inventory"),
    bad: [.jobs[] | select(.conclusion != "success" and .conclusion != "skipped") | {id, name, conclusion, steps}]}') || return 2
  names=$(jq -r '[.bad[].name] | join("; ")' <<< "$jobs") || return 2
  if jq -e '.complete and (.skipped|not) and .total_count <= 100 and (.bad | length > 0 and
      all(.conclusion == "failure" and (.steps | type == "array" and
        any(.conclusion == "failure") and
        all(.[] | select(.conclusion != "success" and .conclusion != "skipped");
          .conclusion == "failure" and (.name == "Test the workspace" or
            .name == "Test the workspace core" or .name == "Test the outside complement" or
            .name == "Build the release executables" or .name == "Test the release build" or
            .name == "Update from it")))))' <<< "$jobs" >/dev/null; then
    confirmed=true
    return 1
  fi
  jq -e '.complete and .total_count <= 100 and (.bad | length > 0 and all(.conclusion == "cancelled" and .steps == []))' \
    <<< "$jobs" > /dev/null || return 1
  ids=$(jq -r '.bad[].id' <<< "$jobs") || return 2
  for job in $ids; do
    said=$(gh api "$repository/check-runs/$job/annotations" \
      --jq 'any(.[]; .annotation_level == "failure" and (.message | contains("was not acquired by Runner")))') || return 2
    [ "$said" = true ] || return 1
  done
}

# Has an attempt before $1 failed by itself? Then the daily retry was spent. The codes are those of "judge".
failed_before() {
  local n code
  for ((n = 1; n < $1; n++)); do
    code=0
    judge "$n" || code=$?
    [ "$code" -eq 0 ] || return "$code"
  done
}

# If the daily release has begun anew, it has taken release/next, and the older one stays as it is: this ends. One that a
# person has started may be a rehearsal, which GitHub does not say, so then the person hears of the machines.
# Fails if GitHub does not answer.
leave_to_a_newer_one() {
  local newest
  [ "$path" = .github/workflows/daily.yml ] || return 0
  newest=$(gh api "$repository/actions/workflows/daily.yml/runs?per_page=5" \
    --jq "[.workflow_runs[] | select(.id > $id)] | max_by(.id) | if . then .event + \" \" + .html_url else \"none\" end") || return 1
  [ "$newest" != none ] || return 0
  if [[ "$newest" = "schedule "* ]]; then
    note "The schedule has started $name anew, so this run is not repeated: $url"
    exit 10
  fi
  stop "No test has failed, but GitHub had no machine for: $jobs. It is not repeated, because somebody has started $name anew. $url" \
    "If that was only a rehearsal, start the release again: ${newest#* }"
}

# Ask GitHub to repeat, with the last word of its address. A refusal can mean that somebody else was faster.
repeat() {
  if gh api "$run/$1" --method POST > /dev/null; then
    repeated="$attempt" refused=0 end=$((SECONDS + wait))
  else
    refused=$((refused + 1))
    [ "$refused" -lt 3 ] || stop "GitHub refuses to repeat the run: $url"
  fi
}

retried="" attempt="" repeated=0 refused=0 silent=0 url="run $id"
while :; do
  before="$attempt" verdict=""
  if state=$(look) && [ -n "$state" ]; then
    read -r attempt status conclusion path url name <<< "$state"
    [ "$attempt" = "$before" ] || { end=$((SECONDS + wait)); refused=0; }
    if [ "$status" != completed ] || [ "$attempt" -le "$repeated" ]; then
      [ "${LOOK:-}" != true ] || { note "Attempt $attempt has not ended yet: $url"; exit 0; }
      verdict=running # or GitHub still shows the attempt before
    elif [ "$conclusion" = success ]; then
      [ -z "$retried" ] || note "$retried"
      [ "$attempt" -eq 1 ] || note "$name was green only in attempt $attempt. If no machine was missing before, look whether a test is flaky: $url"
      if [ -n "${CI_BASE:-}" ]; then echo "$attempt"; fi
      exit 0
    else
      code=0
      judge "$attempt" || code=$?
      case "$code" in
        0) verdict=machines; [ "$conclusion" = failure ] || verdict=itself ;;
        1) verdict=itself ;;
      esac
    fi
  fi
  jobs="$names"

  if [ "${LOOK:-}" = true ] && [ -n "$verdict" ]; then
    case "$verdict" in
      machines) note "In attempt $attempt, only machines were missing, for: $jobs. $url" ;;
      *) note "Attempt $attempt has failed by itself ($conclusion): ${jobs:-no job}. $url" ;;
    esac
    exit 0
  fi

  if [ "$verdict" = itself ]; then
    if [ -z "${CI_BASE:-}" ]; then
      note "$name has failed by itself ($conclusion), so this repeats nothing: ${jobs:-no job}. $url"
      exit 10
    fi
    [ "$conclusion" = failure ] && [ "$confirmed" = true ] ||
      stop "$name has no confirmed retryable failure ($conclusion): $url"
    code=0
    failed_before "$attempt" || code=$?
    case "$code" in
      0)
        if state=$(look) && [[ "$state" = "$attempt completed failure "* ]]; then
          retried="Attempt $attempt failed: $jobs. Retrying failed jobs once: $url"
          echo "$retried" >&2
          # A lost reply may mean the POST succeeded. Never send it twice.
          repeated="$attempt"
          gh api "$run/rerun-failed-jobs" --method POST >/dev/null ||
            echo "No confirmation of the retry. Waiting for another attempt: $url" >&2
        fi ;;
      1) stop "$name is not green, also after a repetition ($conclusion): $url" "${jobs:-}" ;;
      *) verdict="" ;;
    esac
  elif [ "$verdict" = machines ] && ! leave_to_a_newer_one; then
    verdict=""
  elif [ "$verdict" = machines ]; then
    [ "$attempt" -le "$limit" ] || stop \
      "In attempt $attempt of $name, no test has failed, but GitHub had no machine for: $jobs. $url" \
      "Open the run later and click on \"Re-run failed jobs\", or wait for the next one."
    echo "GitHub had no machine for: $jobs. They run again in $pause seconds." >&2
    sleep "$pause"
    end=$((SECONDS + wait))
    # Somebody may have repeated it meanwhile
    if state=$(look) && [[ "$state" = "$attempt completed failure "* ]] && leave_to_a_newer_one; then
      repeat rerun-failed-jobs
    fi
  fi

  if [ -n "$verdict" ]; then
    silent=0
  else
    silent=$((silent + 1))
    [ "$silent" -lt 10 ] || stop "GitHub has not said for a while how this run has ended, or why: $url"
  fi
  [ "$SECONDS" -lt "${end:-$((SECONDS + 1))}" ] || stop "${name:-The run} has not ended within $((wait / 60)) minutes: $url"
  sleep "$every"
done
