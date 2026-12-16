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
