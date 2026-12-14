#!/usr/bin/env bash
# An example of an adapter that opens a review tool for a goal at a gate, and sends your comments back to the worker.
#
# The tool is crit (https://crit.md). It shows what the goal has changed in your browser. When you finish the review
# there, your open comments become the feedback of a rejection, each with its path and lines. An approval in crit counts
# only with --approve. If you end the review in another way, pefleet hears nothing.
#
# If the worker has written a story about exactly these commits, crit shows the changes in its chapters.
# examples/crit-story.md asks the worker for one.
#
# For another tool, replace the function "review", and leave out "add_story". Everything below them is the same for every tool.
#
# Usage: crit-adapter.sh <goal ID> [--approve] [--base REF]
#   --approve      if you approve in crit, approve the gate
#   --base REF     show what has changed since the branch of the goal left REF (default: the branch that it is meant for)
#
#   PEFLEET        path of the pefleet executable (default: the one in PATH)
#   CRIT           path of crit (default: the one in PATH)
#   PEFLEET_VERDICT_DIR   set it here too if your pefleet.conf does
# Call it where you call pefleet. It ends with 0 only if it has passed on a verdict.
set -uo pipefail

PEFLEET="${PEFLEET:-pefleet}"
CRIT="${CRIT:-crit}"
say() { printf '%s\n' "$*" >&2; }
fail() { say "$*"; exit 1; }

# --- The review tool (replace this part for yours) ---

tool="crit"     # who has decided, for the queue and the log

# add_story <base> <commit> <state>: give crit the story of the worker about these commits, if there is one. The worker
# puts it into the state directory of the goal. The name of the file says which commits it is about, because crit would
# also take an older one if the same places have changed. Nothing here decides anything, and without a story the review
# goes on.
add_story() {
  local range="$1..$2" stories="$3/crit-story" said pid left bare tries=0
  [ -d "$stories" ] || return 0
  if [ ! -f "$stories/$range.json" ]; then
    say "The worker has written no story about exactly these commits, so crit gets none."; return 0
  fi
  say "Giving crit the story of the worker ..."
  # crit looks at the story, and says in JSON what it leaves out. --refresh takes the place of an earlier one about the
  # same commits, and keeps the comments. crit would also ask gh for a pull request and wait for it without a limit, so
  # gh gets no account here.
  if ! said=$(env -u GH_TOKEN -u GITHUB_TOKEN -u GH_ENTERPRISE_TOKEN -u GITHUB_ENTERPRISE_TOKEN GH_CONFIG_DIR=/dev/null \
    "$CRIT" story --no-ignore --range "$range" --story-file "$stories/$range.json" --refresh --no-open 2>&1); then
    say "crit did not take the story of the worker. The review opens all the same. crit said:"; say "$said"; return 0
  fi
  grep '^note: ' <<<"$said" >&2
  left=$(sed -n '/^{/p' <<<"$said" | jq -r '.missing // [] | length')
  [ "${left:-0}" = 0 ] || say "The story leaves out $left of the changed places. crit shows them under \"Support\"."
  # A story is made of changed lines, and crit does not miss a file that has none.
  bare=$(git diff-tree -r -M --numstat "$1" "$2" | sed -n -e 's/^-.-.//p' -e 's/^0.0.//p'
    git diff-tree -r -M --summary "$1" "$2" | sed -n 's/^ mode change/mode change/p')
  if [ -n "$bare" ]; then
    say "No story shows these changes, because they have no lines, such as a binary file, a new name or another mode."
    say "Files are in crit's view of the whole diff:"; say "$bare"
  fi
  # This has started a server, and opened nothing. crit keeps the story, so end that one, and let the review begin with
  # its own.
  pid=$(sed -n 's/^Started .*PID \([0-9]*\)).*/\1/p' <<<"$said")
  [ -n "$pid" ] || return 0
  kill "$pid"
  while [ "$tries" -lt 50 ] && kill -0 "$pid" 2>/dev/null; do sleep 0.1; tries=$((tries + 1)); done
  [ "$tries" -lt 50 ] || say "The server $pid of crit does not end. If the review does not open, start this again."
}

# review <base> <commit> <file> <state>: let the person review what has changed between two commits, and wait until they
# are done. <state> is the directory for files of this goal. It runs at the top of the goal's worktree, and returns
#   0  if they have approved
#   10 if they want changes. What they want is in <file> then
#   anything else if there is no decision. It has said why
review() {
  local base="$1" commit="$2" file="$3" said session comments
  said="$file.said"
  # With "quiet", crit does not say which session it has opened.
  if [ "$("$CRIT" config | jq -r .quiet)" = true ]; then
    say "Your configuration of crit has \"quiet\". This script needs it switched off."; return 2
  fi
  add_story "$base" "$commit" "$4"
  # crit ends with 0 whatever happens, and says on its standard error what it was. The standard output is a request for
  # an agent. -i lets tee live until crit has ended, also after Ctrl-C. crit also reads a configuration in the worktree,
  # and with --no-ignore, the worker cannot hide files from you there.
  "$CRIT" --no-ignore --range "$base..$commit" 2>&1 >/dev/null | tee -i "$said" >&2
  case "$(sed -n 's/^approved: //p' "$said")" in
    true) return 0 ;;
    false) ;;
    *) say "crit has ended without a decision."; return 2 ;;
  esac

  # It also says "approved: false" if it was stopped before the end of the review. But after a real one, its server stays
  # for another round, and only then does it know the session.
  session=$(sed -n 's/.*(session \([0-9a-f]*\).*/\1/p' "$said")
  if ! comments=$("$CRIT" comments --json --session "$session"); then
    say "crit was stopped before you finished the review. Your comments are still there if you start again."; return 2
  fi
  # The next round is about other commits and gets a server of its own, so end this one if it was started here.
  local pid; pid=$(sed -n 's/^Started .*PID \([0-9]*\)).*/\1/p' "$said")
  if [ -n "$pid" ]; then kill "$pid"; else say "The server of crit ran before, so it was left running."; fi

  # These are the comments that are not resolved. One can be about a single commit that was chosen in crit.
  jq -r --arg commit "$commit" '
    def indented: gsub("\r"; "") | gsub("\n"; "\n  ");
    def place:
      if .scope == "line" then
        "\(.path):\(.start_line)" + (if .end_line > .start_line then "-\(.end_line)" else "" end)
        + (if .side == "old" then " (in the old version)" else "" end)
      else .path // "In general" end
      + (if .head_sha == $commit then "" elif .head_sha then " (in commit \(.head_sha))" else " (not about a commit)" end);
    .[] | "- \(place): "
      + (if (.quote // "") != "" then "about \"\(.quote | indented)\": " else "" end)
      + (.body | indented)
      + ([.replies // [] | .[] | "\n  Reply: \(.body | indented)"] | add // "")' <<<"$comments" > "$file" || return 2
  [ -s "$file" ] || { say "There is no open comment in crit."; return 2; }
  return 10
}

# --- pefleet (the same for every tool) ---

goal="" approve="" from=""
while [ $# -gt 0 ]; do
  case "$1" in
    --approve) approve=1 ;;
    --base) from="${2:?--base needs a branch or a commit}"; shift ;;
    -*) fail "unknown option: $1" ;;
    *) [ -z "$goal" ] || fail "one goal at a time"; goal="$1" ;;
  esac
  shift
done
[ -n "$goal" ] || fail "usage: crit-adapter.sh <goal ID> [--approve] [--base REF]"

# The line of the goal in gates, or nothing if it is not at a gate
waiting() { "$PEFLEET" gates | jq -c --arg goal "$goal" 'select(.goal == $goal)'; }
stop=$(waiting) || exit 1
[ -n "$stop" ] || fail "$goal is not at a gate."
case "$(jq -r '.conditions.state // ""' <<<"$stop")" in
  due | asking) fail "pefleet is still asking the conditions of this gate. Perhaps nobody is needed. Try again later." ;;
esac
worktree=$(jq -r '.worktree // ""' <<<"$stop")
branch=$(jq -r '.branch // ""' <<<"$stop")
[ -n "$worktree" ] && [ -n "$branch" ] || fail "$goal has no worktree or no branch, so there is nothing to show."

# Review the newest commit. "commit" in gates is where the goal has arrived, and somebody may have added others since.
tip() { git -C "$worktree" rev-parse --verify --quiet "refs/heads/$branch^{commit}"; }
commit=$(tip) || fail "There is no branch $branch in $worktree."

state=$("$PEFLEET" state) || exit 1
home=$(jq -r .queue.home <<<"$state")
verdicts="${PEFLEET_VERDICT_DIR:-$home/verdicts}"
if [ -z "$from" ]; then
  from=$(jq -r --arg goal "$goal" '.goals[] | select(.goal == $goal) | .target // ""' <<<"$state")
  [ -n "$from" ] || fail "$goal is not meant for a branch. Say with --base what to compare it with."
  from="refs/heads/$from"
fi
base=$(git -C "$worktree" merge-base "$from" "$commit") ||
  fail "$from and the work of $goal have no commit in common. Say with --base what to compare it with."
[ "$base" != "$commit" ] || fail "$goal has no commits that are not in $from."

scratch=$(mktemp -d) || exit 1
trap 'rm -rf "${scratch:?}"' EXIT
(cd "$worktree" || exit 1; review "$base" "$commit" "$scratch/feedback" "$home/goals/$goal")
case $? in
  0) verdict="approve" ;;
  10) verdict="reject" ;;
  *) fail "Nothing was passed on. $goal stays at its gate." ;;
esac

# A review can take long. pefleet looks at all of this again when it applies the verdict, but then only its log says so.
now=$(waiting)
if [ "$(jq -c '[.gate, .since]' <<<"$now")" != "$(jq -c '[.gate, .since]' <<<"$stop")" ] || [ "$(tip)" != "$commit" ]; then
  say "Nothing was passed on: $goal has moved on during the review, or pefleet does not answer. You have seen commit $commit."
  [ "$verdict" = approve ] || { say "Your comments were:"; cat "$scratch/feedback" >&2; }
  exit 1
fi
if [ "$verdict" = approve ] && [ -z "$approve" ]; then
  fail "You have approved in $tool, but not asked for --approve, so $goal stays at its gate. To open it: pefleet approve $goal"
fi

# Copy goal, gate and since from gates, and name the commit that was shown. Write under another name first, then mv to *.json.
mkdir -p "$verdicts" || exit 1
touch "$scratch/feedback"
name="$verdicts/$tool.$(jq -r '"\(.goal).\(.gate).\(.since)"' <<<"$stop")"
if jq --arg commit "$commit" --arg verdict "$verdict" --arg source "$tool" --rawfile feedback "$scratch/feedback" \
  '{goal, gate, since, $commit, $verdict, $source}
   + (if $verdict == "reject" then {feedback: "These are the comments of a review of commit \($commit), with the lines as they were there:\n\($feedback)"}
      else {} end)' <<<"$stop" > "$name.$$.tmp" &&
  mv "$name.$$.tmp" "$name.json"
then
  say "Passed on to pefleet: $verdict $goal. The next round applies it."
else
  fail "The verdict could not be written to $verdicts."
fi
