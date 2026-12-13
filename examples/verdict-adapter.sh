#!/usr/bin/env bash
# An example of an adapter that passes gate verdicts from outside to pefleet.
#
# It assumes a made-up review tool called "example-review", which writes the result of each review
# to a text file of its own in this form:
#
#   <results directory>/<goal ID>.<gate name>.review
#     line 1: APPROVED or CHANGES_REQUESTED
#     the rest: the review comments (with CHANGES_REQUESTED they become the feedback as they are)
#
# For a real review tool, change only the part that reads the result.
# The part that talks to pefleet (reading gates, writing the verdict JSON) is the same for every tool.
#
# Usage: verdict-adapter.sh <results directory>
#   PEFLEET        path of the pefleet executable (default: the one in PATH)
#   PEFLEET_HOME   where pefleet keeps its state: the directory that "pefleet check" names
set -uo pipefail

results="${1:?usage: verdict-adapter.sh <results directory>}"
PEFLEET="${PEFLEET:-pefleet}"
: "${PEFLEET_HOME:?set it to the directory that \"pefleet check\" names}"
verdicts="${PEFLEET_VERDICT_DIR:-$PEFLEET_HOME/verdicts}"
export PEFLEET_HOME
mkdir -p "$verdicts" || exit 1

# Go through the gates that wait for a review, one by one
"$PEFLEET" gates | while IFS= read -r waiting; do
  goal=$(jq -r .goal <<<"$waiting"); gate=$(jq -r .gate <<<"$waiting"); since=$(jq -r .since <<<"$waiting")
  # pefleet is still asking the conditions of this gate (approve_if). A person is only needed if they do not open it
  case "$(jq -r '.conditions.state // ""' <<<"$waiting")" in due | asking) continue ;; esac
  review="$results/$goal.$gate.review"
  [ -f "$review" ] || continue                      # not reviewed yet

  # --- Read the result (change this part for your tool) ---
  case "$(sed -n 1p "$review")" in
    APPROVED) verdict="approve" ;;
    CHANGES_REQUESTED) verdict="reject" ;;
    *) continue ;;                                  # the review is still going on
  esac
  comments=$(sed 1d "$review")
  # Skip a result written before the current stop began (it belongs to the round before a rejection)
  written=$(date -r "$review" +%s 2>/dev/null || stat -c %Y "$review")
  [ "$written" -ge "$since" ] || continue

  # --- Write the verdict (the same for every tool) ---
  # Copy goal, gate and since from the output of gates. Write under another name first, then mv to *.json.
  name="example-review.$goal.$gate.$since"
  [ ! -e "$verdicts/$name.json" ] || continue
  jq -n --arg goal "$goal" --arg gate "$gate" --argjson since "$since" --arg verdict "$verdict" --arg feedback "$comments" \
    '{goal: $goal, gate: $gate, since: $since, verdict: $verdict, source: "example-review"}
     + (if $verdict == "reject" then {feedback: $feedback} else {} end)' > "$verdicts/$name.tmp" \
    && mv "$verdicts/$name.tmp" "$verdicts/$name.json" \
    && mv "$review" "$review.sent"                  # never pass on the same result twice
done
