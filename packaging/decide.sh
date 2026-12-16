#!/usr/bin/env bash
# Is it time for a release of this commit, which is checked out? Prints the version that it gets. It only looks.
# Whether CI is green is the question of packaging/wait-for-ci.sh, because that one can take long.
# Exit codes: 0 yes, 10 there is nothing to do, anything else a person has to look, and the last lines say why.
# READ=true: somebody has read what people have to do after the update. AGAIN=true: also if there was a release today.
# RELEASE_HOLD: the reason why there is to be no release, or nothing.
# Usage: GITHUB_REPOSITORY=owner/name packaging/decide.sh <commit>
set -euo pipefail

[ $# -eq 1 ] && [[ "$1" =~ ^[0-9a-f]{40}$ ]] || { echo "usage: packaging/decide.sh <commit, all 40 digits>" >&2; exit 2; }
base="$1"
cd "$(dirname "$0")/.."
. packaging/github.sh

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
[ -n "$version" ] || stop "Cargo.toml has no version"
releases=$(ask "$repository/releases?per_page=100" --jq '[.[] | select(.draft | not) | {tag_name, published_at}]')
published=$(jq --arg tag "v$version" 'any(.[]; .tag_name == $tag)' <<< "$releases")
if [ "$published" != true ]; then
  # packaging/commit.sh has put the address of its run below the subject
  run=$(git log -1 --format=%b --grep="^Release $version\$" "$base" | sed -n 's|.*\(https://[^ ]*/actions/runs/[0-9]*\).*|\1|p')
  if [ -n "$run" ]; then
    todo="Open $run and click on \"Re-run failed jobs\". If that does not help, publish the draft yourself: gh release edit v$version --draft=false --latest"
  else
    todo="Look at the runs of the workflow \"Daily release\" and at the drafts."
  fi
  stop "The release of $version is unfinished: main has the version, but it is not published. $todo"
fi

code=0
next=$(packaging/next-version.sh 2>&1) || code=$?
[ "$code" -ne 10 ] || { note "There is nothing to release: $next"; exit 10; }
[ "$code" -eq 0 ] && [[ "$next" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || stop "There is no next version: ${next%%$'\n'*}" "$next"

# The day is that of Japan, which is 9 hours ahead of UTC all year
today=$(jq -r 'def day: . + 9 * 3600 | strftime("%Y-%m-%d");
  (now | day) as $today | [.[] | select((.published_at | fromdateiso8601 | day) == $today) | .tag_name][0] // ""' <<< "$releases")
if [ -n "$today" ] && [ "${AGAIN:-}" != true ]; then
  note "There was a release today already: $today"
  exit 10
fi

[ -z "${RELEASE_HOLD:-}" ] || stop "No release of $next, because RELEASE_HOLD is set: $RELEASE_HOLD"

why=$(packaging/next-version.sh --why)
[ -z "$why" ] || [ "${READ:-}" = true ] \
  || stop "People have to do something after the update to $next. Read it, and start this workflow with \"read\" if it is right." "$why"

# GitHub gives the newest status of each context
runs=$(ask "$repository/commits/$base/status?per_page=100" \
  --jq '[.statuses[] | select(.context | startswith("real-run/")) | {terminal: (.context | ltrimstr("real-run/")), state}]')
said_no=$(jq -r 'map(select(.state == "failure") | .terminal) | join(", ")' <<< "$runs")
[ -z "$said_no" ] || stop "The real run of $base said no on: $said_no. Run it again if that was the fault of the trial."
said_yes=$(jq -r 'map(select(.state == "success") | .terminal) | join(", ")' <<< "$runs")

note "The next version is $next, made from $base. Real runs of this commit: ${said_yes:-none}"
echo "$next"
