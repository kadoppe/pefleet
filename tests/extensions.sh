#!/usr/bin/env bash
# Automated tests for the scripts in extensions/ that are run as checks and watchers. They are programs of their own,
# and so these tests need no pefleet: they give a script the directory, the variables and the files that pefleet would
# give it. GitHub is tests/fake-gh. What pefleet does with the answer of a check is tested elsewhere.
#
# Usage: tests/extensions.sh [--slowest N] [part of a test name]...
#   Runs the tests whose names contain any of the parts, or all tests
#   --slowest N       list the N slowest ones at the end
#   TEST_JOBS         how many tests run at the same time (default: the number of cores)
#   TEST_SLOW_SECS    name the tests that took longer at the end, which is no failure (default: 15)
# Requires bash, jq and git
#
# The assertions and what runs the tests are in tests/lib.sh
set -uo pipefail
unset CDPATH   # with it, cd can print the directory

ROOT=$(cd "$(dirname "$0")/.." && pwd)
# shellcheck source-path=SCRIPTDIR source=lib.sh
. "$(dirname "$0")/lib.sh"

# --- Splits, pull requests and reviews ------------------------------------------
# Run a shipped extension for the goal a. Sets OUT and RC
run_ext() {
  OUT=$(cd "$WT/a" && PEFLEET_GH="$ROOT/tests/fake-gh" PEFLEET_GOAL_ID=a PEFLEET_GOAL_STATE="$S" \
    PEFLEET_GOAL_BRANCH=pefleet/a PEFLEET_GOAL_BASE="$BASE" PEFLEET_GOAL_TRANSCRIPT="${TRANSCRIPT:-}" \
    PEFLEET_STEP_STARTED_AT="${STARTED:-0}" PEFLEET_ERRAND_KEY="${ERRAND:-}" PEFLEET_GITHUB_RETRY_SECS=0 "$ROOT/extensions/$1" 2>&1); RC=$?
}
# What pefleet has made when a worker begins with the goal a: its branch from BASE, its worktree, and its state in S
goal() {
  BASE=$(tip main); git worktree add -q -b pefleet/a "$WT/a" main
  S="$T/.pefleet/goals/a"; mkdir -p "$S"
}
# The goal a with two commits on its branch: one.txt and ui/two.txt
goal_with_work() {
  repository; goal
  ( cd "$WT/a" && mkdir ui && echo 1 > one.txt && git add . && git commit -qm one && echo 2 > ui/two.txt && git add . && git commit -qm two )
}
# Three stacked pull requests of the goal a, 1 to 3, on the branches pefleet/a-1 to pefleet/a-3
stack_of_three() {
  local n; goal_with_work
  for n in 1 2 3; do git branch "pefleet/a-$n" pefleet/a; pull "pefleet/a-$n" "$n"; change_pull "$n" ".headRefOid = (\"$n\" * 40)"; done
  change_pull 2 '.baseRefName = "pefleet/a-1"'; change_pull 3 '.baseRefName = "pefleet/a-2"'
  write_prs
}
gh_calls() { cat "$STUB/gh-calls.log" 2>/dev/null | grep -c -- "$1" || true; }
key() { head -1 <<<"$OUT"; }

test_split_check() {
  goal_with_work
  run_ext split/check; answers 10 "There is no"
  echo '{"segments": []}' > "$S/segments.json"; run_ext split/check; answers 10 "non-empty array"
  segments '{"name": "x"}'; run_ext split/check; answers 10 "segments[0] has no branch"
  segments "$(segment all pefleet/a main)"; run_ext split/check; answers 0
  git branch pefleet/a-1 pefleet/a~1; git branch pefleet/a-2 pefleet/a
  segments "$(segment one pefleet/a-1 main)" "$(segment two pefleet/a-2 pefleet/a-1)"; run_ext split/check; answers 0
  segments "$(segment two pefleet/a-2 pefleet/a-1)" "$(segment one pefleet/a-1 main)"; run_ext split/check; answers 10 "comes later"
  segments "$(segment one pefleet/a-1 nowhere)"; run_ext split/check; answers 10 "neither an earlier segment"
  segments "$(segment one pefleet/a-9 main)"; run_ext split/check; answers 10 "no branch pefleet/a-9"
  segments "$(segment one pefleet/a-1 main)"; run_ext split/check; answers 10 "ui/two.txt"
  segments "$(segment one pefleet/a-2 main)" "$(segment two pefleet/a pefleet/a-2)"; run_ext split/check; answers 10 "is empty"
  segments "$(segment one pefleet/a main)" "$(segment two pefleet/a main)"; run_ext split/check; answers 10 "Several segments"
  segments "$(segment all pefleet/a main)"
  OUT=$(cd "$WT/a" && PEFLEET_GOAL_STATE="$S" PEFLEET_GOAL_BRANCH=gone "$ROOT/extensions/split/check" 2>&1); RC=$?; answers 1 "cannot compare"
}

# A split of the goal a into pefleet/a-1 (one.txt) and pefleet/a-2 (everything)
two_segments() {
  git branch pefleet/a-1 pefleet/a~1; git branch pefleet/a-2 pefleet/a
  segments "$(segment one pefleet/a-1 "${1:-main}")" "$(segment two pefleet/a-2 pefleet/a-1)"
}
commit_on() { git worktree add -q "$T/wt-$2" "$1" && ( cd "$T/wt-$2" && echo "$2" > "$2" && git add . && git commit -qm "$2" ) && git worktree remove "$T/wt-$2"; }

test_split_check_wants_stacked_segments() {
  goal_with_work; two_segments; commit_on pefleet/a-1 extra
  run_ext split/check; answers 10 "does not contain the latest commits of pefleet/a-1"
}

test_split_check_after_the_first_merge() {
  goal_with_work; two_segments; git merge -q --no-ff -m merged pefleet/a-1
  run_ext split/check; answers 0
}

test_split_check_with_a_remote_of_another_name() {
  goal_with_work; git init -q --bare "$T/remote.git"; git remote add upstream "$T/remote.git"; git push -q upstream main:trunk
  two_segments trunk; git update-ref -d refs/remotes/upstream/trunk
  run_ext split/check; answers 10 "git fetch"
  git fetch -q upstream; run_ext split/check; answers 0
}

test_split_check_with_a_branch_named_like_a_directory() {
  goal_with_work; git branch sub pefleet/a; segments "$(segment all pefleet/a main)"
  OUT=$(cd "$WT/a" && PEFLEET_GOAL_STATE="$S" PEFLEET_GOAL_BASE="" PEFLEET_GOAL_BRANCH=sub "$ROOT/extensions/split/check" 2>&1); RC=$?; answers 0
}

test_github_pr_check_after_a_merge() {
  goal_with_work; pull pefleet/a 1 MERGED; run_ext github/pr; answers 0
  ( cd "$WT/a" && git commit -q --allow-empty -m more ); run_ext github/pr; answers 10 "was merged without"
  pull pefleet/a 2; run_ext github/pr; answers 0
}

test_github_pr_check_compares_the_base() {
  goal_with_work; two_segments; pull pefleet/a-1 1; pull pefleet/a-2 2
  run_ext github/pr; answers 10 "goes to main, but segments.json says pefleet/a-1"
  rm "$STUB/gh.json"; pull pefleet/a-1 1 MERGED; pull pefleet/a-2 2; run_ext github/pr; answers 0
}

test_github_pr_check_accepts_what_a_person_closed_during_an_errand() {
  goal_with_work; git branch pefleet/a-1 pefleet/a~1; git branch pefleet/a-2 pefleet/a~1; git branch pefleet/a-3 pefleet/a
  segments "$(segment one pefleet/a-1 main)" "$(segment two pefleet/a-2 pefleet/a-1)" "$(segment three pefleet/a-3 pefleet/a-2)"
  pull pefleet/a-1 1; pull pefleet/a-2 2 CLOSED; pull pefleet/a-3 3; change_pull 2 '.headRefOid = "old"'
  run_ext github/pr; answers 10 "no pull request for the branch pefleet/a-2"
  ERRAND=ci:1; run_ext github/pr; answers 0; eq "OPEN CLOSED OPEN" "$(jq -r 'map(.state) | join(" ")' "$S/prs.json")"
  # An open or a merged one for the same branch counts more
  pull pefleet/a-2 4 MERGED; run_ext github/pr; answers 0; eq 4 "$(jq -r '.[1].url | split("/") | last' "$S/prs.json")"
  # The other demands are the same as in a step
  change_pull 1 '.headRefOid = "old"'; run_ext github/pr; answers 10 "pull/1 are at different commits"
}

test_github_pr_check_after_somebody_else_pushed_and_merged() {
  goal_with_work; git branch base pefleet/a; pull pefleet/a 1; run_ext github/pr; answers 0
  # The commit of the other person is not here
  change_pull 1 '.state = "MERGED" | .headRefOid = "f" * 40'; run_ext github/pr; answers 0; run_ext github/pr; answers 0
  ( cd "$WT/a" && git commit -q --allow-empty -m mine ); run_ext github/pr; answers 10 "was merged without"
  # It is here, and contains what the branch has
  git branch theirs pefleet/a; commit_on theirs other; change_pull 1 ".headRefOid = \"$(git rev-parse theirs)\""; run_ext github/pr; answers 0
}

test_github_pr_check_leaves_out_the_forks_of_strangers() {
  goal_with_work; git remote add origin https://github.invalid/Me/repo.git; pull pefleet/a 2; pull pefleet/a 1
  change_pull 2 '.isCrossRepository = true | .headRepositoryOwner.login = "stranger"'
  run_ext github/pr; answers 0; eq "https://github.invalid/pull/1" "$(jq -r '.[].url' "$S/prs.json")"
  # A fork of one's own is a remote
  change_pull 1 '.isCrossRepository = true | .headRepositoryOwner.login = "me"'; run_ext github/pr; answers 0
  change_pull 1 '.headRepositoryOwner = null'; run_ext github/pr; answers 10 "no pull request"
}

test_github_pr_closes_stale_drafts_only_if_asked() {
  goal_with_work; git branch pefleet/a-1 pefleet/a
  pull pefleet/a 1; run_ext github/pr; answers 0
  pull pefleet/a-1 2; segments "$(segment one pefleet/a-1 main)"
  cp "$S/prs.json" "$T/before"; run_ext github/pr; answers 0
  eq OPEN "$(jq -r '.[0].state' "$STUB/gh.json")" "nothing is closed by default"
  cp "$T/before" "$S/prs.json"; export PEFLEET_GITHUB_CLOSE_STALE=1; run_ext github/pr; answers 0
  eq "CLOSED OPEN" "$(jq -r 'map(.state) | join(" ")' "$STUB/gh.json")"
}

test_github_screenshots_check() {
  goal_with_work; pull pefleet/a 1 OPEN "text"; run_ext github/pr
  run_ext github/screenshots; answers 0
  export PEFLEET_SCREENSHOT_PATHS='^ui/'; run_ext github/screenshots; answers 10 "ui/two.txt"
  ng grep -q one.txt <<<"$OUT"
  PEFLEET_SCREENSHOT_IGNORE='two' ; export PEFLEET_SCREENSHOT_IGNORE; run_ext github/screenshots; answers 0
  unset PEFLEET_SCREENSHOT_IGNORE
  rm "$STUB/gh.json"; pull pefleet/a 1 OPEN "![x](https://github.com/user-attachments/assets/1)"; run_ext github/screenshots; answers 0
  rm "$STUB/gh.json"; pull pefleet/a 1 OPEN "text"
  export PEFLEET_SCREENSHOT_PATHS='('; run_ext github/screenshots; answers 1
  export PEFLEET_SCREENSHOT_PATHS='^ui/é'; ( cd "$WT/a" && echo x > ui/é.txt && git add . && git commit -qm accent )
  run_ext github/screenshots; answers 10 "ui/é.txt"
  rm "$S/prs.json"; run_ext github/screenshots; answers 1
}

test_github_watchers_without_pull_requests() {
  local w bad; goal_with_work
  for w in conflicts ci; do
    run_ext "github/$w"; answers 0; echo '[]' > "$S/prs.json"; run_ext "github/$w"; answers 0; eq 0 "$(gh_calls .)"
    for bad in '' '{}' '[{"url": 1}]' 'no json'; do echo "$bad" > "$S/prs.json"; run_ext "github/$w"; answers 1 "is not what"; done
    rm "$S/prs.json"
  done
}

test_github_conflicts_watcher() {
  goal_with_work; pull pefleet/a 7; write_prs; run_ext github/conflicts; answers 0
  change_pull 7 '.mergeable = "CONFLICTING"'; run_ext github/conflicts; answers 10 "https://github.invalid/pull/7 conflicts"
  local first; first=$(key); eq "conflict:7@$(git rev-parse pefleet/a | cut -c1-12)+bbbbbbbbbbbb" "$first"
  has "$OUT" "- pefleet/a, merge main into it (https://github.invalid/pull/7)"; ng grep -q "Merge pefleet/a into" <<<"$OUT"
  run_ext github/conflicts; eq "$first" "$(key)"
  change_pull 7 '.baseRefOid = "old" | .baseTip = "c" * 40'; run_ext github/conflicts; ng test "$first" = "$(key)"; first=$(key)
  change_pull 7 '.headRefOid = "d" * 40'; run_ext github/conflicts; eq "conflict:7@dddddddddddd+cccccccccccc" "$(key)"
}

test_github_conflicts_waits_for_the_answer() {
  stack_of_three; change_pull 2 '.mergeable = ["UNKNOWN", "UNKNOWN", "CONFLICTING"]'
  run_ext github/conflicts; answers 10 "pull/2 conflicts"
  change_pull 1 '.mergeable = "UNKNOWN"'; run_ext github/conflicts; answers 30 "still computing"
  change_pull 1 '.state = "MERGED"'; run_ext github/conflicts; answers 10
}

test_github_conflicts_in_a_stack() {
  stack_of_three; change_pull 3 '.mergeable = "CONFLICTING"'; change_pull 1 '.mergeable = "CONFLICTING"'
  run_ext github/conflicts; answers 10; eq "conflict:1@111111111111+bbbbbbbbbbbb,3@333333333333+bbbbbbbbbbbb" "$(key)"
  eq "pefleet/a-1 main,pefleet/a-2 pefleet/a-1,pefleet/a-3 pefleet/a-2," "$(sed -n 's/^- \(.*\), merge \(.*\) into it (.*/\1 \2/p' <<<"$OUT" | tr '\n' ',')"
  has "$OUT" "Merge pefleet/a-3 into pefleet/a too"
  # The bottom one was merged since github/pr ran, and its branch deleted
  change_pull 1 '.state = "MERGED"'; change_pull 2 '.baseRefName = "main"'
  run_ext github/conflicts; answers 10 "- pefleet/a-2, merge main into it"; ng grep -q "pefleet/a-1" <<<"$OUT"; has "$(key)" "conflict:3@"
  # It is not asked about once prs.json knows
  write_prs; rm "$STUB/gh-calls.log"; run_ext github/conflicts; answers 10; eq 0 "$(gh_calls pull/1)"
}

test_github_conflicts_after_a_merge_into_the_branch_below() {
  goal_with_work; two_segments; pull pefleet/a-1 1; pull pefleet/a-2 2 MERGED; change_pull 2 '.baseRefName = "pefleet/a-1"'; write_prs
  change_pull 1 '.mergeable = "CONFLICTING"'; run_ext github/conflicts; answers 10 "Merge pefleet/a-1 into pefleet/a too"
  ng grep -q "pefleet/a-2" <<<"$OUT"; has "$OUT" "take its segment out of $S/segments.json"
  # What the request asks for passes the checks
  git branch -f pefleet/a-1 pefleet/a-2; commit_on pefleet/a-1 fix; ( cd "$WT/a" && git merge -q pefleet/a-1 ); segments "$(segment one pefleet/a-1 main)"
  change_pull 1 ".headRefOid = \"$(git rev-parse pefleet/a-1)\""; ERRAND=x; run_ext split/check; answers 0; run_ext github/pr; answers 0
  eq 1 "$(jq length "$S/prs.json")"
}

test_github_conflicts_in_too_many_pull_requests() {
  goal_with_work; local n; for n in $(seq 10 69); do pull pefleet/a "$n"; done; write_prs
  change_pull 10 '.mergeable = "CONFLICTING"'; run_ext github/conflicts; answers 20 "too many for one request"
}

test_github_conflicts_and_closed_pull_requests() {
  stack_of_three; change_pull 1 '.mergeable = "CONFLICTING" | .state = "CLOSED"'; run_ext github/conflicts; answers 0
  change_pull 3 '.mergeable = "CONFLICTING"'; run_ext github/conflicts; answers 10 "- pefleet/a-2, merge"
  ng grep -q "^- pefleet/a-1" <<<"$OUT"
  change_pull 1 '.state = "OPEN" | .mergeable = "MERGEABLE"'; change_pull 2 '.state = "CLOSED"'
  run_ext github/conflicts; answers 10 "- pefleet/a-2, merge pefleet/a-1 into it (https://github.invalid/pull/2, closed)"; has "$OUT" "Do not reopen"
}

check_status() { jq -cn --arg n "$1" --arg s "$2" '{__typename: "StatusContext", context: $n, state: $s, targetUrl: "https://status.invalid/\($n)", createdAt: "2026-01-01T00:00:00Z"}'; }

test_github_ci_watcher() {
  goal_with_work; pull pefleet/a 1; write_prs; run_ext github/ci; answers 0
  set_checks 1 "$(check_run a SUCCESS)" "$(check_run b CANCELLED)" "$(check_run c SKIPPED)" "$(check_run d NEUTRAL)" "$(check_run e STALE)" "$(check_status f SUCCESS)"
  run_ext github/ci; answers 0
  # The failures are on later pages
  set_checks 1 "$(check_run a SUCCESS)" "$(check_run b CANCELLED)" "$(check_run lint FAILURE)" "$(check_run c SKIPPED)" "$(check_status deploy ERROR)"
  run_ext github/ci; answers 10 "- lint: https://ci.invalid/lint"; has "$OUT" "- deploy: https://status.invalid/deploy"
  eq "ci:$(git rev-parse pefleet/a | cut -c1-12)" "$(key)"; ng grep -q "ci.invalid/[abc]" <<<"$OUT"; ng grep -q "into pefleet/a" <<<"$OUT"
  local c; for c in TIMED_OUT ACTION_REQUIRED STARTUP_FAILURE; do set_checks 1 "$(check_run x "$c")"; run_ext github/ci; answers 10 "- x:"; done
  set_checks 1 "$(check_run x ODD)"; run_ext github/ci; answers 30 "unexpected state"
}

test_github_ci_waits_until_all_checks_have_ended() {
  stack_of_three; set_checks 1 "$(check_run a FAILURE)"; set_checks 3 "$(check_run b "")"
  run_ext github/ci; answers 30 "still running on https://github.invalid/pull/3"
  set_checks 3 "$(check_status b PENDING)"; run_ext github/ci; answers 30
  set_checks 3 "$(check_status b SUCCESS)"; run_ext github/ci; answers 10
  set_checks 1 "$(check_run a FAILURE)" "$(check_run c "")"; run_ext github/ci; answers 30
}

test_github_ci_counts_only_the_latest_run() {
  goal_with_work; pull pefleet/a 1; write_prs; local old=2026-01-01T00:00:00Z new=2026-01-02T00:00:00Z
  set_checks 1 "$(check_run a FAILURE $old)" "$(check_run a SUCCESS $new)"; run_ext github/ci; answers 0
  set_checks 1 "$(check_run a FAILURE $new)" "$(check_run a SUCCESS $old)"; run_ext github/ci; answers 10
  set_checks 1 "$(check_run a "" | jq -c '.startedAt = null')" "$(check_run a FAILURE $old)"; run_ext github/ci; answers 30
  set_checks 1 "$(check_run a FAILURE $old push)" "$(check_run a SUCCESS $new)"; run_ext github/ci; answers 10
}

test_github_ci_ignores_checks_by_name() {
  goal_with_work; pull pefleet/a 1; write_prs; export PEFLEET_GITHUB_CI_IGNORE='^(cov|rev)'
  set_checks 1 "$(check_run coverage FAILURE)" "$(check_status review PENDING)"; run_ext github/ci; answers 0
  set_checks 1 "$(check_run coverage FAILURE)" "$(check_run discover FAILURE)"; run_ext github/ci; answers 10 "- discover"; ng grep -q "coverage" <<<"$OUT"
  PEFLEET_GITHUB_CI_IGNORE=""; run_ext github/ci; answers 10 "- coverage"
  PEFLEET_GITHUB_CI_IGNORE="("; run_ext github/ci; answers 1 "not a valid regular expression"
  change_pull 1 'del(.checks)'; run_ext github/ci; answers 1
}

test_github_ci_key_has_only_heads_with_failures() {
  stack_of_three; set_checks 2 "$(check_run a FAILURE)"; run_ext github/ci; answers 10; eq "ci:222222222222" "$(key)"
  has "$OUT" "into pefleet/a, which"; ng grep -q "segments.json" <<<"$OUT"
  change_pull 1 '.state = "MERGED"'; set_checks 1 "$(check_run a FAILURE)"; segments '{}'; run_ext github/ci; eq "ci:222222222222" "$(key)"
  has "$OUT" "in the order of $S/segments.json"
  set_checks 3 "$(check_run a FAILURE)"; run_ext github/ci; eq "ci:222222222222,333333333333" "$(key)"
  change_pull 2 '.state = "CLOSED"'; change_pull 3 '.state = "CLOSED"'; run_ext github/ci; answers 0
}

test_github_ci_passes_on_names_and_links_only() {
  goal_with_work; pull pefleet/a 1 OPEN "EVIL body"; write_prs
  set_checks 1 "$(check_run $'two\nlines\033[2J' FAILURE | jq -c '.description = "EVIL" | .detailsUrl = "javascript:EVIL"')" \
    "$(check_status spaced ERROR | jq -c '.description = "EVIL" | .targetUrl = "https://x.invalid/ EVIL"')"
  run_ext github/ci; answers 10; ng grep -q EVIL <<<"$OUT"
  ok grep -qx -- '- two lines \[2J' <<<"$OUT"; ok grep -qx -- "- spaced" <<<"$OUT"
}

test_github_ci_output_fits() {
  stack_of_three; local n i long checks; long=$(printf 'n%.0s' {1..78})
  for n in 1 2 3; do
    checks=(); for i in 10 11 12 13 14 15 16 17 18 19; do
      checks+=("$(check_run "$i$long" FAILURE | jq -c '.detailsUrl = "https://ci.invalid/" + "l" * 180 + "E"')"); done
    set_checks "$n" "${checks[@]}"
  done
  run_ext github/ci; answers 10; ok test "${#OUT}" -le 3800; local shown; shown=$(grep -c '^- 1' <<<"$OUT")
  ok test "$shown" -gt 5; eq "- and $((30 - shown)) more" "$(tail -1 <<<"$OUT")"; eq "$shown" "$(grep -c '^- 1.*: https.*lE$' <<<"$OUT")"
}

test_github_ci_with_unexpected_answers() {
  goal_with_work; pull pefleet/a 1; write_prs
  local page='{"data":{"resource":{"number":1,"state":"OPEN","commits":{"nodes":[{"commit":{"oid":"h","statusCheckRollup":null}}]}}}}'
  echo "$page" > "$STUB/gh-answer"; run_ext github/ci; answers 0
  local oid='"h"' other='"pushed"' broken='{"contexts":{"nodes":null}}'
  nonsense github/ci '{"data":{"resource":{"number":1,"state":"OPEN"}}}' "$page${page/$oid/$other}" "${page/null/$broken}"
}

# Answers of gh that make no sense. $1: the watcher
nonsense() {
  local a
  for a in '' 'no json' '{}' '{"data":{"resource":null}}' '{"data":{"resource":{}}}' '{"data":{"resource":{"number":1,"state":"ODD"}}}' "${@:2}"; do
    echo "$a" > "$STUB/gh-answer"; run_ext "$1"; answers 30 "unexpected answer"
  done
  rm "$STUB/gh-answer"; mv "$STUB/gh.json" "$T/away"; run_ext "$1"; answers 30 "unexpected answer"; mv "$T/away" "$STUB/gh.json"
  touch "$STUB/gh-down"; run_ext "$1"; answers 30 "error connecting"; rm "$STUB/gh-down"
}

test_github_conflicts_with_unexpected_answers() {
  goal_with_work; pull pefleet/a 1; write_prs
  local open='"number":1,"state":"OPEN","headRefOid":"h","baseRefName":"main"'
  nonsense github/conflicts "{\"data\":{\"resource\":{$open,\"mergeable\":\"ODD\",\"baseRef\":{\"target\":{\"oid\":\"b\"}}}}}" \
    "{\"data\":{\"resource\":{$open,\"mergeable\":\"CONFLICTING\",\"baseRef\":null}}}"
}

test_review_ran_check() {
  goal_with_work; TRANSCRIPT="$T/session.jsonl"
  jq -cn '(now - 100 | floor | todate | sub("Z$"; ".000Z")) as $at
    | {type: "user", timestamp: $at, message: {role: "user", content: "request"}},
      {type: "assistant", timestamp: $at, message: {role: "assistant", content: [{type: "tool_use", id: "toolu_fixture_1", name: "Agent", input: {subagent_type: "reviewer", prompt: "look"}}]}},
      {type: "user", timestamp: $at, message: {role: "user", content: [{type: "tool_result", tool_use_id: "toolu_fixture_1", content: "launched"}]}}' > "$TRANSCRIPT"
  run_ext review/ran; answers 0
  STARTED=$(date +%s); run_ext review/ran; answers 10 "in this step"
  STARTED=0; export PEFLEET_REVIEW_AGENT=reviewer; run_ext review/ran; answers 0
  export PEFLEET_REVIEW_AGENT=other; run_ext review/ran; answers 10 "No other agent"
  unset PEFLEET_REVIEW_AGENT
  jq -cn '{type: "user", message: {content: [{type: "tool_result", tool_use_id: "toolu_fixture_1", is_error: true}]}}' >> "$TRANSCRIPT"
  run_ext review/ran; answers 10 "No agent"
  jq -cn '{type: "assistant", message: {role: "assistant", content: "working on it"}}' > "$TRANSCRIPT"; run_ext review/ran; answers 10 "No agent"
  TRANSCRIPT=""; run_ext review/ran; answers 20
}

# --- Running the tests --------------------------------------------------------
whole_test() { own_directory; "$1"; }

if [ "${1:-}" = --one ]; then one_test "$2" "$2"; exit 0; fi
usage() { echo "usage: tests/extensions.sh [--slowest N] [part of a test name]..." >&2; exit 2; }
slowest=0
while :; do
  case "${1:-}" in
    --slowest) case "${2:-}" in ""|0*|*[!0-9]*) usage ;; esac; slowest="$2" ;;
    --*) usage ;;
    *) break ;;
  esac
  shift 2
done
collect_tests
cp "$TMPDIR/names" "$TMPDIR/runs"
choose_tests "$@"
run_tests extensions "$slowest"
