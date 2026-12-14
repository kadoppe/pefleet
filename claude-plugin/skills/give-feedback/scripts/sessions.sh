#!/usr/bin/env bash
# Print what a person has typed in the sessions of Claude Code in this repository, and the calls of pefleet that failed
# there. Reads only, and needs bash, git and jq 1.6.
#
# Usage: sessions.sh --since "YYYY-MM-DD HH:MM" [--root DIR] [DIRECTORY...]
#   --since      a local time, as for `pefleet insights`
#   --root       where Claude Code keeps its sessions. Without it, PEFLEET_TRANSCRIPT_ROOT, or else "projects" in
#                CLAUDE_CONFIG_DIR or ~/.claude
#   DIRECTORY    look also for sessions that were started there, besides the worktrees of this repository
#
# Ends with 0 if it could read the sessions, also if there are none, with 2 if it could not look at all, and with 3 if
# it did not understand some of them. Then what it did understand is there, and the standard error says the rest.
#
# The format belongs to Claude Code, and nobody has promised it. drivers/claude.rs of pefleet knows it too, for workers.
# So this looks whether a session has what each one has to have, and says so if not, rather than finding nothing.
set -uo pipefail

stop() { echo "sessions.sh: $*" >&2; exit 2; }

since='' root='' more=()
while [ $# -gt 0 ]; do
  case "$1" in
    --since | --root)
      [ -n "${2:-}" ] || stop "$1 needs a value"
      if [ "$1" = --since ]; then since=$2; else root=$2; fi
      shift 2 ;;
    -*) stop "unknown option: $1" ;;
    *) more+=("$1"); shift ;;
  esac
done
form='^[0-9]{4}-[0-9]{2}-[0-9]{2} [0-9]{2}:[0-9]{2}$'
[[ "$since" =~ $form ]] || stop 'usage: sessions.sh --since "YYYY-MM-DD HH:MM" [--root DIR] [DIRECTORY...]'
for program in git jq; do
  command -v "$program" > /dev/null || stop "$program is missing"
done
# The first is for macOS, whose date takes seconds that are not given from the clock. The second is for GNU.
from=$(date -j -f '%Y-%m-%d %H:%M:%S' "$since:00" +%s 2> /dev/null || date -d "$since" +%s 2> /dev/null) ||
  stop "this is no time: $since"
until=$(date '+%Y-%m-%d %H:%M')

: "${root:=${PEFLEET_TRANSCRIPT_ROOT:-${CLAUDE_CONFIG_DIR:-$HOME/.claude}/projects}}"
[ -d "$root" ] && [ -r "$root" ] || stop "cannot read the directory of the sessions: $root"

# The directories of the sessions, named after those in which they were started
# Claude Code may know a place by a link that leads there, and git may name that of its own files.
places=$(git worktree list --porcelain 2> /dev/null | sed -n 's/^worktree //p'; git rev-parse --show-toplevel 2> /dev/null; echo "$PWD")
dirs=()
while IFS= read -r name; do
  [ -d "$root/$name" ] && dirs+=("$root/$name")
done < <(printf '%s\n' "$places" ${more[@]+"${more[@]}"} | jq -Rr 'gsub("[^A-Za-z0-9]"; "-")' | sort -u)

echo "since $since until $until"
if [ ${#dirs[@]} = 0 ]; then
  echo "no session found: $root has no directory for this repository"
  exit 0
fi
printf 'looked into %s\n' "${dirs[@]}"

scripts=$(cd "$(dirname "$0")" && pwd) || stop "cannot find its own directory"
files=$(find "${dirs[@]}" -maxdepth 1 -type f -name '*.jsonl' -newermt "$since:00") || stop "cannot look into the directories of the sessions"
others='' number=0 workers=0 said=0 failed=0 lost=0 version='' lost_version='' lost_why=''
while IFS= read -r file; do
  # The session of a worker begins with a request. The others in this directory are people.
  first=$(jq -L "$scripts" -Rrn 'include "common"; first(inputs | fromjson? | objects | typed | select(. != "") | is_request)' < "$file" 2> /dev/null)
  if [ "$first" = true ]; then workers=$((workers + 1)); continue; fi
  number=$((number + 1))
  size=$(wc -c < "$file" 2> /dev/null)
  if ! found=$(jq -L "$scripts" -Rn --argjson from "$from" --argjson size "${size:-0}" -f "$scripts/sessions.jq" < "$file" 2> /dev/null) || [ -z "$found" ]; then
    found='{"version": "unknown", "problem": "it cannot be read", "others": [], "said": 0, "failed": 0, "lines": []}'
  fi
  { IFS= read -r its_version; IFS= read -r its_problem; IFS= read -r its_said; IFS= read -r its_failed; } < <(
    jq -r '.version, .problem // "", .said, .failed' <<< "$found")
  if [ -n "$its_problem" ]; then
    lost=$((lost + 1)) lost_version=$its_version lost_why=$its_problem
  else
    version=$its_version
  fi
  others+=$(jq -r '.others[]' <<< "$found")$'\n'
  said=$((said + its_said)) failed=$((failed + its_failed))
  jq -r --arg name "session $number" 'if .lines == [] then empty else "", $name, .lines[] end' <<< "$found"
done < <([ -z "$files" ] || sort <<< "$files")

echo
echo "$number sessions, $workers of workers left out, $said messages, $failed failed calls of pefleet, Claude Code ${version:-unknown}"
# In the form "task-notification (3)"
others=$(printf '%s' "$others" | grep . | sort | uniq -c | awk '{ n = $1; $1 = ""; printf "%s%s (%d)", sep, $0, n; sep = "," }')
[ -z "$others" ] || echo "left out, because Claude Code says that no person has sent them:$others"
if [ "$lost" -gt 0 ]; then
  echo "sessions.sh: cannot read $lost of $number sessions ($lost_why), written by Claude Code $lost_version. Its format may have changed" >&2
  exit 3
fi
