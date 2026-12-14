#!/usr/bin/env bash
# An adapter that passes the results of a review tool to pefleet, as in examples/verdict-adapter.sh. For each goal at a
# gate, the tool writes a file <goal>.<gate>.review. Its first line is APPROVED, or CHANGES_REQUESTED and perhaps a step.
# The rest is the comment.
# Usage: adapter.sh <directory with the results>
set -uo pipefail

results="${1:?usage: adapter.sh <directory with the results>}"
verdicts="${PEFLEET_VERDICT_DIR:-${PEFLEET_HOME:?}/verdicts}"
mkdir -p "$verdicts" || exit 1

pefleet gates | while IFS= read -r waiting; do
  goal=$(jq -r .goal <<<"$waiting"); gate=$(jq -r .gate <<<"$waiting"); since=$(jq -r .since <<<"$waiting")
  review="$results/$goal.$gate.review"
  [ -f "$review" ] || continue
  read -r result step < "$review"
  case "$result" in
    APPROVED) verdict=approve ;;
    CHANGES_REQUESTED) verdict=reject ;;
    *) continue ;;
  esac
  name="review-tool.$goal.$gate.$since"
  jq -c --arg verdict "$verdict" --arg feedback "$(sed 1d "$review")" --arg step "$step" \
    '{goal, gate, since, commit, verdict: $verdict, source: "review-tool"}
     + (if $verdict == "reject" then {feedback: $feedback} else {} end)
     + (if $step != "" then {to: $step} else {} end)' <<<"$waiting" > "$verdicts/$name.tmp" \
    && mv "$verdicts/$name.tmp" "$verdicts/$name.json" \
    && mv "$review" "$review.sent"
done
