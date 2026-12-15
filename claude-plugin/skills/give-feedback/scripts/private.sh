#!/usr/bin/env bash
# Look for private things in the draft of an issue. Reads only, and needs bash, git and jq 1.6.
#
# Usage: private.sh STATE FILE...
#   STATE    the directory with the state of pefleet, as `pefleet check` prints it. Call this in the repository
#
# Prints a line for each hit. Ends with 0 without any, with 1 if there are some, and with 2 if it could not look, which
# does not mean that a draft is clean. It knows names only from this queue, this repository and this machine. A goal
# can be called "search", so a hit on a name is a question. And nothing here knows the name of a customer.
set -uo pipefail

stop() { echo "private.sh: $*" >&2; exit 2; }

[ $# -ge 2 ] || stop "usage: private.sh STATE FILE..."
for program in git jq; do
  command -v "$program" > /dev/null || stop "$program is missing"
done
state=$1
shift
for file in "$@"; do
  [ -f "$file" ] && [ -r "$file" ] || stop "cannot read $file"
done

# Goals that are over leave the queue soon, but stay in the history.
git rev-parse --git-dir > /dev/null 2>&1 || stop "git finds no repository here, so its names are not known"

goals=$(jq -r '.goals[] | .id, .branch, (.resources // [])[], ((.steps // [])[] | (.resources // [])[]) | strings' "$state/queue.json" 2> /dev/null) ||
  stop "cannot read the queue in $state"
gone=''
if [ -e "$state/history.jsonl" ]; then
  gone=$(jq -Rr 'fromjson? | objects | .goal | strings' "$state/history.jsonl" | sort -u) || stop "cannot read the history in $state"
fi
mail=$(git config user.email)
names=$(
  printf '%s\n' "$goals" "$gone"
  top=$(git worktree list --porcelain | sed -n '1s/^worktree //p')
  basename "${top:-$PWD}"
  # A bare one can be in a hidden directory, and then the one above has the name.
  case "$top" in (*/.*) basename "$(dirname "$top")" ;; esac
  basename "$(git rev-parse --show-toplevel 2> /dev/null || echo "$PWD")"
  git for-each-ref --format='%(refname:short)' refs/heads
  # Each part of an address can be the name of a company, also in that of the server.
  git config --get-regexp '^remote\..*\.url$' | cut -d ' ' -f 2- | sed -E 's|/*$||; s|\.git$||' | awk '{ gsub(/[\/:@]/, "\n"); print; gsub(/\./, "\n"); print }'
  id -un
  person=$(git config user.name)
  printf '%s\n' "$person"
  tr ' ' '\n' <<< "$person"
  uname -n | cut -d . -f 1
  # The domain can be that of a company, unless everybody can have an address there.
  case "$mail" in
    (*@gmail.* | *@googlemail.* | *@outlook.* | *@hotmail.* | *@icloud.* | *@yahoo.* | *@proton* | *@*github.com) printf '%s\n' "${mail%@*}" ;;
    (*@*) printf '%s\n' "${mail%@*}" "${mail#*@}"; printf '%s\n' "${mail#*@}" | cut -d . -f 1 ;;
  esac
)

scripts=$(cd "$(dirname "$0")" && pwd) || stop "cannot find its own directory"
hits=$(
  for file in "$@"; do
    jq -L "$scripts" -Rnr --arg file "$file" --arg names "$names" -f "$scripts/private.jq" "$file" || exit 2
  done
) || stop "cannot look into the drafts"

[ -z "$hits" ] && exit 0
printf '%s\n' "$hits"
exit 1
