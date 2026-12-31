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
