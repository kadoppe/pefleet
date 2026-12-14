#!/usr/bin/env bash
# A check that gives each answer once. Which one depends on the ID of the goal. Before that, it looks at everything that
# pefleet tells it, and ends with 1 if something is not as it should be.
# pefleet-needs: git
# pefleet-changes: leaves a file in the state directory of the goal, so that the second answer is another one
set -euo pipefail

wrong() { echo "check.sh: $*" >&2; exit 1; }
for name in GOAL_ID GOAL_BRANCH GOAL_WORKTREE GOAL_WORKDIR GOAL_REPO GOAL_BASE GOAL_STATE GOAL_TARGET \
  GOAL_REJECTED_BASES GOAL_STATUS GOAL_TRANSCRIPT STEP STEP_ATTEMPT STEP_STARTED_AT STEP_COMMIT ERRAND_KEY; do
  variable="PEFLEET_$name"
  [ -n "${!variable+set}" ] || wrong "there is no $variable"
done

[ -z "$(cat)" ] || wrong "something is on the standard input"
real() { (cd "$1" && pwd -P); }
[ "$(pwd -P)" = "$(real "$PEFLEET_GOAL_WORKTREE")" ] || wrong "this is not the top of the worktree"
[ "$(pwd -P)" = "$(real "$PEFLEET_GOAL_WORKDIR")" ] || wrong "the worker has started somewhere else"
[ -d "$PEFLEET_GOAL_REPO/.git" ] || wrong "this is not the main checkout: $PEFLEET_GOAL_REPO"
[ "$(git symbolic-ref --short HEAD)" = "$PEFLEET_GOAL_BRANCH" ] || wrong "another branch: $PEFLEET_GOAL_BRANCH"
[ "$PEFLEET_GOAL_TARGET" = main ] || wrong "the goal is for main, and not for $PEFLEET_GOAL_TARGET"
[ "$PEFLEET_GOAL_BASE" = "$(git rev-parse --verify refs/heads/main)" ] || wrong "another base: $PEFLEET_GOAL_BASE"
[ -d "$PEFLEET_GOAL_STATE" ] || wrong "there is no such directory: $PEFLEET_GOAL_STATE"
[ -z "$PEFLEET_GOAL_TRANSCRIPT" ] || [ -f "$PEFLEET_GOAL_TRANSCRIPT" ] || wrong "no file: $PEFLEET_GOAL_TRANSCRIPT"
[ -z "$PEFLEET_GOAL_REJECTED_BASES" ] || wrong "nothing was rejected: $PEFLEET_GOAL_REJECTED_BASES"
[ "$PEFLEET_STEP_ATTEMPT" -ge 1 ] || wrong "attempt $PEFLEET_STEP_ATTEMPT"
now=$(date +%s)
[ "$PEFLEET_STEP_STARTED_AT" -le "$now" ] && [ "$PEFLEET_STEP_STARTED_AT" -gt $((now - 3600)) ] \
  || wrong "started at $PEFLEET_STEP_STARTED_AT"

case "$PEFLEET_GOAL_STATUS" in
  running | park)  # with "park", a person has used "accept"
    [ "$PEFLEET_STEP" = impl ] || wrong "this is the step impl, and not $PEFLEET_STEP"
    [ -z "$PEFLEET_STEP_COMMIT" ] || wrong "the first step has no commit: $PEFLEET_STEP_COMMIT"
    [ -z "$PEFLEET_ERRAND_KEY" ] || wrong "this is no errand: $PEFLEET_ERRAND_KEY" ;;
  gate)  # named in "watch_checks", after an errand of watcher.sh
    [ "$PEFLEET_STEP" = look ] || wrong "this is the gate look, and not $PEFLEET_STEP"
    git merge-base --is-ancestor "$PEFLEET_STEP_COMMIT" HEAD || wrong "another commit: $PEFLEET_STEP_COMMIT"
    [ "$PEFLEET_ERRAND_KEY" = names:1 ] || wrong "another errand: $PEFLEET_ERRAND_KEY"
    exit 0 ;;
  *) wrong "a check does not run for a goal that is $PEFLEET_GOAL_STATUS" ;;
esac

[ ! -e "$PEFLEET_GOAL_STATE/answered" ] || exit 0
touch "$PEFLEET_GOAL_STATE/answered"
case "$PEFLEET_GOAL_ID" in
  fix) echo "Give the file a better name"; exit 10 ;;
  person) echo "Is this name allowed?"; exit 20 ;;
  later) echo "The build is still running"; exit 30 ;;
  broken) echo "This is for nobody"; exit 7 ;;
esac
