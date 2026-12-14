#!/usr/bin/env bash
# An example of an adapter that opens a review tool for a goal at a gate, and sends your comments back to the worker.
#
# The tool is crit (https://crit.md). It shows what the goal has changed in your browser. When you finish the review
# there, your open comments become the feedback of a rejection, each with its path and lines. An approval in crit counts
# only with --approve. If you end the review in another way, pefleet hears nothing.
#
# For another tool, replace the function "review". Everything below it is the same for every tool.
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

# review <base> <commit> <file>: let the person review what has changed between two commits, and wait until they are done.
# It runs at the top of the goal's worktree, and returns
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
verdicts="${PEFLEET_VERDICT_DIR:-$(jq -r .queue.home <<<"$state")/verdicts}"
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
(cd "$worktree" || exit 1; review "$base" "$commit" "$scratch/feedback")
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
