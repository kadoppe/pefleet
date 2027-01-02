#!/usr/bin/env bash
# What the scripts of the daily release share. They read it with ".", and it does nothing by itself.
# Which repository it is comes from GITHUB_REPOSITORY alone, and never from the remotes of the one that you are in.
# shellcheck disable=SC2034  # the others use it
repository="repos/${GITHUB_REPOSITORY:?has to be owner/name, as in a workflow}"

# Say something to whoever looks at the run: $1 in a line, and $2 with the details below it, if there are any
note() {
  printf '%s\n' "$@" >&2
  [ -z "${GITHUB_STEP_SUMMARY:-}" ] || printf '%s\n\n' "$@" >> "$GITHUB_STEP_SUMMARY"
}

# The same, and give up. GitHub shows the line as the error of the run.
stop() {
  local why="${1//$'\n'/ }"
  shift
  [ -z "${GITHUB_ACTIONS:-}" ] || printf '::error::%s\n' "$why" >&2
  note "$why" "$@"
  exit 1
}

# Ask GitHub, with the arguments of "gh api". No answer is never taken for "there is none". $hint says what to do then.
hint=""
ask() {
  gh api "$@" || stop "GitHub has not answered, or refused: gh api $1.${hint:+ $hint}"
}

# Only CI of main in this repository can vouch for the base. Used for both
# discovery and individual run reads, including the last read before a retry.
# shellcheck disable=SC2016 # jq variables
ci_identity='
  def eligible:
    (.event == "push" or .event == "workflow_dispatch") and
    .repository.full_name == $repo and .head_repository.full_name == $repo and
    .head_branch == "main" and .head_sha == $sha and .path == ".github/workflows/ci.yml" and
    (.id | type == "number" and . > 0 and floor == .);'

ci_run() {
  gh api "$repository/actions/runs/$1" |
    jq -ce --arg repo "$GITHUB_REPOSITORY" --arg sha "$2" --arg id "$1" "$ci_identity"'
      select(eligible and (.id|tostring) == $id and (.run_attempt|type=="number" and .>0 and floor==.))'
}

# The newest run. One for a pull request has tested something else: the commit merged into its base.
latest_ci() {
  local base="$1"
  gh api "$repository/actions/workflows/ci.yml/runs?head_sha=$base&per_page=100" |
    jq -ser --arg repo "$GITHUB_REPOSITORY" --arg sha "$base" "$ci_identity"'
      select(length == 1) | .[0] |
      select((.workflow_runs | type == "array") and .total_count == (.workflow_runs|length)) |
      [.workflow_runs[] | select(eligible)] | max_by(.id) | if . then .id else "none" end'
}

# Failed-job reruns retain earlier successes. The latest jobs must account
# for every leg, including the ones that did not need another machine.
verified_ci_jobs() {
  local base="$1" id="$2" attempt="$3" jobs
  [[ "$id" =~ ^[1-9][0-9]*$ && "$attempt" =~ ^[1-9][0-9]*$ ]] || stop "Missing CI run or attempt."
  jobs=$(gh api "$repository/actions/runs/$id/jobs?filter=latest&per_page=100") || stop "Cannot read CI jobs."

  jq -se --arg sha "$base" --arg id "$id" --argjson attempt "$attempt" '
      length == 1 and (.[0] | .total_count == 8 and (.jobs|type == "array") and
      ([.jobs[].id]|unique|length) == 8 and
      ([.jobs[].name] | sort) == (["Rust (macos-latest)", "Rust (ubuntu-latest)",
        "Mac debug outside", "Mac inventory",
        "Outside, release build (macos-latest)", "Outside, release build (ubuntu-latest)",
        "Update from newest", "Update from v0.10.0"] | sort) and
      all(.jobs[]; (.id|type == "number" and . > 0 and floor == .) and
        (.run_attempt|type == "number" and . > 0 and floor == . and . <= $attempt) and
        .head_sha == $sha and (.run_id|tostring) == $id and
        .status == "completed" and .conclusion == "success"))' <<< "$jobs" >/dev/null || stop "Incomplete CI for $base."
  [ "$(latest_ci "$base")" = "$id" ] || stop "CI run $id is no longer current for $base."
  ci_run "$id" "$base" |
    jq -se --arg n "$attempt" 'length == 1 and (.[0] | (.run_attempt|tostring) == $n and .status == "completed" and .conclusion == "success")' >/dev/null ||
    stop "CI run $id attempt $attempt is no longer green for $base."
  printf '%s\n' "$jobs"
}
