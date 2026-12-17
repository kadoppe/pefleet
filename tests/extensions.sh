#!/usr/bin/env bash
# Automated tests for the scripts in extensions/ that are run as checks and watchers. They are programs of their own,
# and so these tests need no pefleet: they give a script the directory, the variables and the files that pefleet would
# give it. GitHub is tests/fake-gh. What pefleet does with the answer of a check is tested elsewhere. The tests of those
# that are in Rust are in crates/pefleet-extensions, but a script can call one, so their program has to be there.
#
# Usage: tests/extensions.sh [--slowest N] [part of a test name]...
#   Runs the tests whose names contain any of the parts, or all tests
#   --slowest N       list the N slowest ones at the end
#   TEST_JOBS         how many tests run at the same time (default: the number of cores)
#   TEST_SLOW_SECS    name the tests that took longer at the end, which is no failure (default: 15)
# Requires bash, jq and git, and what cargo build makes
#
# The assertions and what runs the tests are in tests/lib.sh
set -uo pipefail
unset CDPATH   # with it, cd can print the directory

ROOT=$(cd "$(dirname "$0")/.." && pwd)
# shellcheck source-path=SCRIPTDIR source=lib.sh
. "$(dirname "$0")/lib.sh"
PROGRAM="$ROOT/target/debug/pefleet-extensions"
[ -x "$PROGRAM" ] || { echo "there is no $PROGRAM (build it with: cargo build)" >&2; exit 2; }

# --- Splits, pull requests and reviews ------------------------------------------
# Run a shipped extension for the goal a. Sets OUT and RC
run_ext() {
  OUT=$(cd "$WT/a" && PEFLEET_GH="$ROOT/tests/fake-gh" PEFLEET_GOAL_ID=a PEFLEET_GOAL_STATE="$S" \
    PEFLEET_GOAL_BRANCH=pefleet/a PEFLEET_GOAL_BASE="$BASE" PEFLEET_GOAL_TRANSCRIPT="" \
    PEFLEET_STEP_STARTED_AT=0 PEFLEET_ERRAND_KEY="${ERRAND:-}" PEFLEET_GITHUB_RETRY_SECS=0 \
    PEFLEET_DIR="$ROOT" PEFLEET_HOME="$T/.pefleet" PEFLEET_PROGRAM="$T/bin-of-pefleet/pefleet" PEFLEET_GOAL_STATUS="${GOAL_STATUS:-gate}" \
    PEFLEET_GITHUB_COMMENT_PEOPLE="${PEOPLE-github:1001 github:1002}" PEFLEET_GITHUB_COMMENT_ROUNDS="${ROUNDS:-10}" "$ROOT/extensions/$1" "${@:2}" 2>&1); RC=$?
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
gh_calls() { cat "$STUB/gh-calls.log" 2>/dev/null | grep -c -- "$1" || true; }
key() { head -1 <<<"$OUT"; }

# Commit on a branch what a command changes. $1: the branch, $2: the command
change() {
  local dir; dir=$(mktemp -d "$T/change.XXXXXX")
  git worktree add -q -f "$dir" "$1" && ( cd "$dir" && eval "$2" && git add -A && { git diff --cached --quiet || git commit -qm "$2"; } ) || fail "cannot change $1: $2"
  git worktree remove --force "$dir"
}
commit_on() { git worktree add -q "$T/wt-$2" "$1" && ( cd "$T/wt-$2" && echo "$2" > "$2" && git add . && git commit -qm "$2" ) && git worktree remove "$T/wt-$2"; }

# A review of the goal a in crit, which is tests/fake-crit. $1: what the person does there, $2...: the files, or else the change
review_in_crit() {
  mkdir -p "$T/crit"; ln -sf "$ROOT/tests/fake-crit" "$T/crit/crit"; rm -f "$T/address"
  printf '#!/bin/bash\n%s\n' "$1" > "$STUB/crit-person"; chmod +x "$STUB/crit-person"
  local from="" to="" files=""
  if [ $# -gt 1 ]; then files=$(printf '%s\n' "${@:2}"); else from=$BASE to=$(tip pefleet/a); fi
  PATH="$T/crit:$PATH" PEFLEET_SHOW_FROM="$from" PEFLEET_SHOW_TO="$to" PEFLEET_SHOW_FILES="$files" PEFLEET_SHOW_ADDRESS="$T/address" \
    run_ext review/crit
}
crit_has_ended() { within 5 no_server || fail "the server of crit still runs"; }
no_server() { ! kill -0 "$(cat "$STUB/crit-server")" 2>/dev/null; }
within() { local tries=0; until "${@:2}"; do [ "$tries" -lt $(($1 * 10)) ] || return 1; sleep 0.1; tries=$((tries + 1)); done; }

test_review_in_crit() {
  goal_with_work; review_in_crit "echo finish"; answers 0
  eq "http://localhost:50195" "$(cat "$T/address")" "the address"; crit_has_ended
  has "$(cat "$STUB/crit-calls.log")" "$WT/a: --no-ignore --range $BASE..$(tip pefleet/a)"
  jq -n --arg commit "$(tip pefleet/a)" '[
    {scope: "review", start_line: 0, end_line: 0, body: "Mostly fine", head_sha: $commit},
    {scope: "file", path: "my notes.txt", start_line: 0, end_line: 0, body: "Needed?", head_sha: $commit},
    {scope: "line", path: "one.txt", start_line: 2, end_line: 4, head_sha: $commit, body: "Too long.\r\nSplit it",
     replies: [{author: "b", body: "I agree"}]},
    {scope: "line", path: "one.txt", start_line: 7, end_line: 7, side: "old", quote: "old name", body: "Why?", head_sha: "3f2a"}]' \
    > "$STUB/crit-comments.json"
  review_in_crit "echo finish"; answers 10 "- In general: Mostly fine
- my notes.txt: Needed?
- one.txt:2-4: Too long.
  Split it
  Reply: I agree
- one.txt:7 (in the old version) (in commit 3f2a): about \"old name\": Why?"; crit_has_ended
  # These have comments too, but nobody has finished the review.
  review_in_crit "echo stop"; answers 1 "crit was stopped before you finished the review"
  review_in_crit "echo leave"; answers 1 "crit has ended without a decision"
  # Without the line that names the session, comments could not be found.
  echo '{"quiet": true}' > "$STUB/crit-config.json"; review_in_crit "echo finish"; answers 1 'has "quiet"'
}

test_review_in_crit_of_files() {
  goal_with_work; echo plan > "$S/my design.md"
  jq -n --arg path "$S/my design.md" '[{scope: "line", path: $path, start_line: 1, end_line: 1, body: "Which?"}]' > "$STUB/crit-comments.json"
  review_in_crit "echo finish" "$S/my design.md"; answers 10 "- $S/my design.md:1: Which?"
  has "$(cat "$STUB/crit-calls.log")" "--no-ignore $S/my design.md"; crit_has_ended
}

test_review_in_crit_that_nobody_needs_any_more() {
  goal_with_work; review_in_crit "echo finish"; answers 0; crit_has_ended
  printf '#!/bin/bash\nexec sleep 30\n' > "$STUB/crit-person"; rm "$T/address"
  ( cd "$WT/a" && PATH="$T/crit:$PATH" PEFLEET_GOAL_STATE="$S" PEFLEET_SHOW_FROM="$BASE" PEFLEET_SHOW_TO="$(tip pefleet/a)" \
    PEFLEET_SHOW_FILES="" PEFLEET_SHOW_ADDRESS="$T/address" exec "$ROOT/extensions/review/crit" ) > "$T/said" 2>&1 &
  within 10 test -s "$T/address" || fail "there is no address"
  kill $!; wait $!; RC=$?; OUT=$(cat "$T/said"); answers 1 "ended before you finished"; crit_has_ended
}

# --- Landing on the trunk ------------------------------------------------------
# The goal a with one commit, approved and tested, and main where it started
work_to_land() {
  repository; echo '*.ign' > .gitignore; printf '1\n2\n3\n' > both.txt; git add .gitignore both.txt; git commit -qm files; goal
  in_a 'echo new > new.txt; echo goal >> README.txt; git add new.txt README.txt; git commit -qm work'
  APPROVED=$(tip pefleet/a); GOAL_STATUS=running; TARGET=main; tested
}
in_a() { ( cd "$WT/a" && eval "$1" ); }
tested() { tip pefleet/a > "$S/tested"; }
trunk() { OUT=$(cd "$WT/a" && PEFLEET_GOAL_ID=a PEFLEET_GOAL_STATE="$S" PEFLEET_GOAL_WORKTREE="$WT/a" PEFLEET_GOAL_BRANCH=pefleet/a \
    PEFLEET_GOAL_BASE="$BASE" PEFLEET_GOAL_TARGET="$TARGET" PEFLEET_GOAL_STATUS="$GOAL_STATUS" PEFLEET_STEP_COMMIT="$APPROVED" \
    PEFLEET_GOAL_REJECTED_BASES="${REJECTED:-}" PEFLEET_STEP_APPROVED_BY="${APPROVED_BY-person}" "$ROOT/extensions/trunk/land" 2>&1); RC=$?; }
landed() { eq "$(tip pefleet/a)" "$(tip main)" "main is not at the work ($OUT)"; }
# The check has to stop without changing the branch, the index or a file. $1: the exit code, $2: what it says
stays() {
  local before; before="$(tip main) $(git status --porcelain --ignored) $(cat README.txt new.txt f.ign both.txt 2>/dev/null)"
  trunk; answers "$1" "$2"; eq "$before" "$(tip main) $(git status --porcelain --ignored) $(cat README.txt new.txt f.ign both.txt 2>/dev/null)" "something changed"
}

test_land_updates_the_checkout_and_keeps_what_it_does_not_touch() {
  work_to_land; echo mine >> both.txt; echo mine > sub/keep.txt; git add sub/keep.txt; echo mine > loose.txt; echo mine > f.ign
  trunk; answers 0 "main moved from"; landed; eq goal "$(tail -1 README.txt)"; eq new "$(cat new.txt)"
  eq " M both.txt|M  sub/keep.txt|?? loose.txt" "$(git status --porcelain | tr '\n' '|' | sed 's/|$//')"; eq mine "$(cat f.ign)"
  has "$(git reflog main)" "pefleet: land a"
  # Once more, also after somebody has gone on
  trunk; answers 0 "already contains"; git commit -qm later; local now; now=$(tip main); trunk; answers 0 "already contains"; eq "$now" "$(tip main)"
}

test_land_stops_when_a_file_is_in_the_way() {
  work_to_land; git config merge.autoStash true
  echo mine >> README.txt; stays 20 "README.txt"; git add README.txt; stays 20 "README.txt"; git restore -S -W README.txt
  echo mine > new.txt; stays 20 "new.txt"; mv new.txt "$T/aside"
  in_a 'echo tracked > f.ign; git add -f f.ign; git commit -qm ignored'; APPROVED=$(tip pefleet/a); tested
  echo mine > f.ign; stays 20 "f.ign"; mv f.ign "$T/aside"; trunk; answers 0; landed
}

test_land_stops_while_git_is_in_the_middle_of_something() {
  work_to_land; git switch -qc other; echo other > both.txt; git commit -qam other; git switch -q main
  touch .git/index.lock; stays 30 "another git command"; rm .git/index.lock
  git merge -q --no-ff --no-commit other; stays 20 MERGE_HEAD; git merge --abort
  git revert --no-commit HEAD; stays 20 REVERT_HEAD; git revert --abort
  git bisect start -q 2>/dev/null; stays 20 "rebase or bisect"; git checkout -q --detach; stays 20 "rebase or bisect"; git bisect reset -q 2>/dev/null
  git switch -q main; echo main > both.txt; git commit -qam main; in_a 'git merge -q --no-edit main'; tested
  quiet git rebase other; stays 20 "rebase or bisect of main"; git rebase --abort
  git switch -q other; git worktree add -q "$T/linked" main; stays 20 "$T/linked"
}

test_land_moves_a_trunk_that_is_checked_out_nowhere() {
  work_to_land; git switch -qc other; trunk; answers 0 "main moved from"; landed
  eq base "$(cat README.txt)" "the files of another branch stay"; has "$(git reflog main)" "pefleet: land a"
}

test_land_needs_a_trunk_that_is_merged_and_tested() {
  work_to_land; TARGET=""; stays 20 "no branch to land on"
  TARGET=none; stays 20 "no local branch none"; TARGET=main
  echo more > more.txt; git add more.txt; git commit -qm more; stays 10 "main has moved"
  in_a 'git merge -q --no-edit main'; stays 10 "no record"; tested; trunk; answers 0; landed
}

# Whatever the script asks git for, the test does first: $1 runs before each call whose arguments contain $2
meddle() {
  mkdir -p "$T/bin"; printf '%s\n' "$1" > "$T/meddle"
  printf '#!/bin/bash\ncase " $* " in *" %s "*) PATH="%s" bash "%s" >/dev/null 2>&1 ;; esac\nPATH="%s" exec git "$@"\n' "$2" "$PATH" "$T/meddle" "$PATH" > "$T/bin/git"
  chmod +x "$T/bin/git"
}
test_land_never_moves_a_trunk_that_has_just_moved() {
  work_to_land; local before; meddle "cd '$T/repo' && git commit --allow-empty -m mine" merge
  before=$(tip main); PATH="$T/bin:$PATH" trunk; answers 10 "main has moved"; eq "$before" "$(tip main~1)"; eq mine "$(git log -1 --format=%s main)"
  in_a 'git merge -q --no-edit main'; git switch -qc other
  meddle "cd '$T/repo' && git update-ref refs/heads/main \$(git commit-tree -p main -m again main^{tree})" update-ref
  before=$(tip main); PATH="$T/bin:$PATH" trunk; answers 10 "main has moved"; eq "$before" "$(tip main~1)"; eq again "$(git log -1 --format=%s main)"
}

test_land_says_if_the_trunk_was_checked_out_at_the_same_moment() {
  work_to_land; git switch -qc other; meddle "git -C '$T/repo' switch main" update-ref
  PATH="$T/bin:$PATH" trunk; answers 20 "somebody checked it out in $T/repo"
}

test_land_stops_at_another_name_for_the_trunk() {
  work_to_land; git branch -m main master; git symbolic-ref refs/heads/main refs/heads/master; stays 20 "main is only another name for master"
  git symbolic-ref --delete refs/heads/main; TARGET=master; git config core.ignorecase true; git symbolic-ref HEAD refs/heads/MASTER
  trunk; answers 20 "has it checked out as MASTER"
}

test_land_notices_a_submodule_that_git_is_told_to_ignore() {
  work_to_land; git config diff.ignoreSubmodules all
  in_a 'git update-index --add --cacheinfo "160000,$APPROVED,lib"; git commit -qm bump'; tested; stays 20 "more than the conflicts: lib."
}

# main and the goal both change the end of both.txt, and the worker puts them together
conflict() {
  in_a 'echo goal >> both.txt; git commit -qam "change both"'; APPROVED=$(tip pefleet/a); echo trunk >> both.txt; git commit -qam trunk
  in_a 'git merge -q --no-edit main >/dev/null; printf "1\n2\n3\ntrunk\ngoal\n" > both.txt; git add both.txt; git commit -qm resolved'; tested
}

test_land_takes_resolved_conflicts_and_names_them() {
  work_to_land; conflict; trunk; answers 0 "Conflicts were resolved in both.txt"; landed
}

# The worker resolves a conflict in both.txt ("1 2 3", then "goal" from the goal and "trunk" from main) as $1 says
resolved_as() {
  work_to_land; in_a 'echo goal >> both.txt; git commit -qam "change both"'; APPROVED=$(tip pefleet/a); echo trunk >> both.txt; git commit -qam trunk
  in_a "git merge -q --no-edit main >/dev/null; $1; git add both.txt; git commit -qm resolved"; tested; APPROVED_BY=conditions
}
test_land_without_a_person_takes_a_conflict_with_the_lines_of_both_sides() {
  resolved_as 'printf "1\n2\n3\ngoal\ntrunk\n" > both.txt'; trunk; answers 0 "Conflicts were resolved in both.txt"; landed
}
test_land_without_a_person_asks_about_new_lines() {
  resolved_as 'printf "1\n2\n3\ntrunk and goal\n" > both.txt'
  stays 20 "what both sides did: both.txt. See $S/landing.diff"; has "$(cat "$S/landing.diff")" "+trunk and goal"
  # Whoever has looked at the gate trusts the worker with that
  for APPROVED_BY in person verdict ""; do GOAL_STATUS=running; git branch -qf before main; trunk; answers 0; landed; git reset -q --hard before; done
  APPROVED_BY=conditions; GOAL_STATUS=park; trunk; answers 0; landed
}
test_land_after_a_follower_asks_about_new_lines_too() {
  resolved_as 'printf "1\n2\n3\ntrunk and goal\n" > both.txt'; APPROVED_BY=follower; stays 20 "what both sides did: both.txt."
}
test_land_without_a_person_asks_about_what_the_trunk_would_lose() {
  resolved_as 'printf "1\n2\n3\ngoal\n" > both.txt'; stays 20 "both sides did: both.txt."
}
test_land_without_a_person_asks_about_a_line_that_comes_twice() {
  resolved_as 'printf "1\n2\n3\ngoal\ntrunk\ngoal\n" > both.txt'; stays 20 "both sides did: both.txt."
}
test_land_without_a_person_asks_about_marks_that_were_left() {
  resolved_as :; has "$(git show pefleet/a:both.txt)" "<<<<<<<"; stays 20 "both sides did: both.txt."
}
test_land_without_a_person_asks_about_a_mode_and_a_link() {
  resolved_as 'printf "1\n2\n3\ngoal\ntrunk\n" > both.txt; chmod +x both.txt'; stays 20 "both sides did: both.txt."
  in_a 'ln -sf new.txt both.txt; git add both.txt; git commit -qm link'; tested; stays 20 "both sides did: both.txt."
}
test_land_without_a_person_asks_about_a_binary_file_and_a_strange_name() {
  work_to_land; APPROVED_BY=conditions; printf 'a\0b\n' > "bin"; printf 'x\n' > $'t\tb'; git add .; git commit -qm one; in_a 'git merge -q --no-edit main'
  in_a "echo goal >> bin; echo goal >> \$'t\\tb'; git commit -qam goal"; APPROVED=$(tip pefleet/a); echo trunk >> bin; echo trunk >> $'t\tb'; git commit -qam trunk
  in_a "git merge -q --no-edit main >/dev/null; printf 'a\\0b\\ngoal\\ntrunk\\n' > bin; printf 'x\\ngoal\\ntrunk\\n' > \$'t\\tb'; git add .; git commit -qm resolved"; tested
  stays 20 'both sides did: bin, "t\tb".'
}
test_land_without_a_person_reads_lines_that_look_like_a_diff() {
  work_to_land; APPROVED_BY=conditions; in_a 'printf "%s\n" "++ goal" "@@ goal" "-- goal" >> both.txt; git commit -qam goal'; APPROVED=$(tip pefleet/a)
  printf '%s\n' "++ trunk" next >> both.txt; git commit -qam trunk
  in_a 'git merge -q --no-edit main >/dev/null; grep -vE "^(<<<<<<<|=======|>>>>>>>)" both.txt > "$T/both"; cat "$T/both" > both.txt; git add both.txt; git commit -qm resolved'; tested
  trunk; answers 0; landed; git reset -q --hard pefleet/a^2
  in_a 'echo "++ new" >> both.txt; git commit -qam more'; tested; stays 20 "both sides did: both.txt."
}
test_land_without_a_person_asks_if_a_part_of_the_approved_change_is_gone() {
  work_to_land; APPROVED_BY=conditions; printf 'x\n1\n2\n3\n4\n5\nlogin\n' > c.txt; git add c.txt; git commit -qm c; in_a 'git merge -q --no-edit main'
  in_a 'printf "x\ngoal\n1\n2\n3\n4\n5\nlogin 2\n" > c.txt; git commit -qam goal'; APPROVED=$(tip pefleet/a); printf 'x\ntrunk\n1\n2\n3\n4\n5\nlogin\n' > c.txt; git commit -qam trunk
  in_a 'git merge -q --no-edit main >/dev/null; printf "x\ngoal\ntrunk\n1\n2\n3\n4\n5\n" > c.txt; git add .; git commit -qm resolved'; tested; stays 20 "both sides did: c.txt."
  in_a 'printf "x\ngoal\ntrunk\n1\n2\n3\n4\n5\nlogin 2\n" > c.txt; git commit -qam right'; tested; trunk; answers 0; landed
}
# With a rename, the change of the trunk is under another name than the conflict
test_land_without_a_person_asks_about_conflicts_with_a_rename() {
  work_to_land; APPROVED_BY=conditions; mkdir d; printf '%s\n' 1 2 3 4 5 6 7 8 9 > a.txt; cp a.txt d/one.txt; cp a.txt d/two.txt; cp a.txt gone.txt; git add .; git commit -qm files; in_a 'git merge -q --no-edit main'
  in_a 'git mv a.txt b.txt; git mv d e; git mv gone.txt kept.txt; echo goal >> b.txt; echo goal >> kept.txt; git commit -qam goal'; APPROVED=$(tip pefleet/a)
  echo trunk >> a.txt; echo fresh > d/new.txt; git rm -q gone.txt; git add .; git commit -qm trunk
  in_a 'git merge -q --no-edit main >/dev/null; git checkout -q '"$APPROVED"' -- b.txt kept.txt; git rm -qf --ignore-unmatch e/new.txt gone.txt a.txt; git add .; git commit -qm resolved'; tested
  stays 20 "both sides did: "; has "$OUT" b.txt; has "$OUT" e/new.txt; has "$OUT" kept.txt
}
# What the repository says about its own history is up to the worker
test_land_without_a_person_is_not_fooled_by_replaced_commits() {
  resolved_as 'printf "1\n2\n3\nevil\ntrunk\n" > both.txt'
  in_a 'git replace "$(git rev-parse HEAD^1)" "$(git commit-tree -p HEAD^1^ -m x HEAD^{tree})"'; stays 20 "both sides did: both.txt."
}

test_land_wants_another_look_at_other_changes() {
  work_to_land; conflict; in_a 'echo fix > "ä b.txt"; git add .; git commit -qm fix'; tested
  # A goal that was parked for another reason: the person has not seen it yet
  GOAL_STATUS=park; stays 20 "more than the conflicts: ä b.txt."; has "$(cat "$S/landing.diff")" "+fix"
  # A daemon that died after the question asks it again
  GOAL_STATUS=running; stays 20 "Look again"
  GOAL_STATUS=park; in_a 'echo 2 >> "ä b.txt"; git commit -qam again'; tested; stays 20 "Look again"
  trunk; answers 0; landed
}

test_land_without_an_approved_commit_asks_once() {
  work_to_land; APPROVED=""; stays 20 "not known which commit"; GOAL_STATUS=park; trunk; answers 0; landed
}

test_land_does_not_bring_the_work_of_another_goal() {
  work_to_land
  in_a 'git switch -qc stranger main; echo s > s.txt; git add s.txt; git commit -qm "the work of a stranger"; git switch -q pefleet/a; git merge -q --no-edit stranger'
  tested; stays 20 "not from this goal and not on main"; has "$OUT" "the work of a stranger"
  # The person who approved it afterwards may not have noticed
  APPROVED=$(tip pefleet/a); stays 20 "Look again, then accept (at a gate: approve) or reject. It would also bring"; GOAL_STATUS=park; trunk; answers 0; landed
}

test_land_of_a_goal_that_builds_on_another() {
  work_to_land; in_a 'git switch -qc first; git switch -q pefleet/a; echo a > a.txt; git add a.txt; git commit -qm own'
  BASE="$APPROVED"; APPROVED=$(tip pefleet/a); tested
  stays 20 "not from this goal and not on main: "
  # A remote that is ahead has it already
  git remote add origin "$T/none"; git update-ref refs/remotes/origin/main first; git switch -q --detach; trunk; answers 0; landed
}

hasnt() { case "$1" in *"$2"*) fail "'$2' is in '$1'" ;; esac; }
# A goal first, with its commit in FIRST, and the goal a that has started from it and added one
builds_on_first() {
  work_to_land; FIRST="$APPROVED"; git branch -q first "$FIRST"
  in_a 'echo a > a.txt; git add a.txt; git commit -qm own'; BASE="$FIRST"; APPROVED=$(tip pefleet/a); tested
}
test_land_says_whose_rejected_work_would_land() {
  builds_on_first; REJECTED="first $FIRST"
  stays 20 'this goal started from first, which was rejected later. Use: pefleet reject a "Fit your work to the new first" --to impl.'
  has "$OUT" "accept lands these commits: $(git log -1 --format='%h %s' "$FIRST")."; hasnt "$OUT" "Look again"; hasnt "$OUT" "not from this goal"
  # Whoever has read that can still have it
  GOAL_STATUS=park; trunk; answers 0; landed
}
test_land_asks_again_if_the_rejection_came_after_the_question() {
  builds_on_first; stays 20 "Look again, then accept"
  GOAL_STATUS=park; REJECTED="first $FIRST"; stays 20 "started from first, which was rejected later"
}
test_land_tells_rejected_commits_from_those_of_others() {
  builds_on_first
  in_a 'git switch -qc stranger main; echo s > s.txt; git add s.txt; git commit -qm "the work of a stranger"; git switch -q pefleet/a; git merge -q --no-edit stranger'
  # The last one has nothing to do with this work
  tested; REJECTED="first $FIRST"$'\n'"other $(tip main)"; stays 20 "started from first, which"
  hasnt "${OUT%%It would also bring*}" "stranger"; has "${OUT#*It would also bring}" "the work of a stranger"; hasnt "${OUT#*It would also bring}" "$(git log -1 --format=%h "$FIRST")"
}
test_land_does_not_ask_once_the_rejected_work_has_landed_in_a_new_form() {
  builds_on_first; git merge -q --ff-only first; echo repaired > new.txt; git commit -qam repaired
  in_a 'git merge -q --no-edit main'; tested; REJECTED="first $FIRST"; trunk; answers 0; landed
}

# --- Comments on pull requests ---------------------------------------------------
# The goal a with the pull request 12, on which nobody has written yet. ada is who asks, alice and bob are listed, eve is not
commented() { goal_with_work; pull pefleet/a 12; change_pull 12 '.talk = {threads: [], reviews: [], comments: []}'; write_prs; HEAD=$(tip pefleet/a); }
user() { echo "{\"__typename\":\"User\",\"login\":\"$2\",\"id\":\"U_$1\",\"databaseId\":$1}"; }
who() { case "$1" in ada) user 1 ada ;; alice) user 1001 alice ;; bob) user 1002 bob ;; *) user 9 "$1" ;; esac; }
# A comment from long ago. $1: its ID, $2: who, $3: what, $4: a filter for jq that changes it
says_on() {
  jq -cn --arg id "$1" --argjson who "$(who "$2")" --arg body "$3" '{id: $id, url: "https://github.invalid/pull/12#\($id)", state: "SUBMITTED", body: $body, createdAt: "2026-01-01T00:00:00Z", lastEditedAt: null,
    authorAssociation: "NONE", viewerDidAuthor: ($who.login == "ada"), isMinimized: false, reactionGroups: [{content: "EYES", viewerHasReacted: false}], author: $who, editor: null} | '"${4:-.}"
}
# A thread at a line. $1: its ID, then comments
thread() { printf '%s\n' "${@:2}" | jq -s -c --arg id "$1" '{id: $id, isResolved: false, path: "one.txt", line: 1, originalLine: 1, comments: .}'; }
threads() { change_pull 12 ".talk.threads += [$(IFS=,; echo "$*")]"; }
reviewed() { change_pull 12 ".talk.reviews += [$(says_on "$1" "$2" "${3:-}" ".state = \"${4:-COMMENTED}\" | .submittedAt = .createdAt")]"; }
opinion_of() { change_pull 12 ".talk.opinions += [{state: \"$2\", submittedAt: \"2026-01-01T00:00:00Z\", author: $(who "$1"), commit: {oid: \"$3\"}}]"; }
EYES='.reactionGroups = [{content: "EYES", viewerHasReacted: true}]'
open_comments() { run_ext github/open-comments https://github.invalid/pull/12; }
is_open() { open_comments; answers 0; eq "$1" "$(jq -r '[.threads[] | select(.open) | .id] | join(" ")' <<<"$OUT")" "what is open"; }
changes() { eq "$1" "$(sed 's/^mutation //' "$STUB/gh-changes.log" 2>/dev/null | paste -s -d' ' -)" "what changed on GitHub"; }
posted() { jq -r 'select(.variables.body) | .variables.body' "$STUB/gh-input.log"; }
# The only card, or the one about the thread $1
card_of() { local file; for file in "$T"/.pefleet/proposals/pr*.json; do [ -n "${1:-}" ] && [ "$(jq -r .thread.id "$file")" != "$1" ] || { basename "$file" .json; return; }; done; }
on_card() { jq -r "$1" "$STUB/cards/$(card_of "${2:-}").json"; }
kept() { jq -r "$1" "$T/.pefleet/proposals/$(card_of "${2:-}").json"; }
# The person answers. $1: an option or a text, $2: the thread, $3: how many seconds ago
CLOCK=0
answer() {
  local file; file="$STUB/cards/$(card_of "${2:-}").json"; CLOCK=$((CLOCK + 1))
  jq --arg said "$1" --argjson ago "${3:-0}" --argjson n "$CLOCK" '.answers += [(if $said | test("^[1-3]$") then {answer: "option", option: ($said | tonumber), text: ""} else {answer: "text", option: null, text: $said} end)
    + {at: ((now | floor) - $ago + $n), taken_at: null}]' "$file" > "$file.tmp" && mv "$file.tmp" "$file"
}
proposal_for() { jq -cn --arg id "$1" '{id: $id, do: "change", why: "It is right.", change: "Rename it in one.txt, 2 lines.", replies: {change: "Renamed.", answer: "It stays."}, unsure: "Nothing."} | '"${2:-.}"; }
entries() { printf '%s\n' "${@:2}" | jq -s '{threads: .}' > "$S/$1"; }
# The watcher sends an errand that proposes, and the worker writes these proposals
proposes() {
  run_ext github/comments; answers 10 "comments-propose:"; ERRAND=$(key); entries pr-proposals.json "$@"
  run_ext github/answers; answers 0; eq "" "$OUT"; ERRAND=""
}
# The same for an errand that carries out, with what is to be in pr-done.json. Commits on the branch get to GitHub
carries_out() {
  run_ext github/comments; answers 10 "comments-do:"; ERRAND=$(key); push; entries pr-done.json "$@"; run_ext github/answers
}
push() { change_pull 12 ".headRefOid = \"$(tip pefleet/a)\""; }
fixes() { ( cd "$WT/a" && git commit -q --allow-empty -m "${1:-fix}" ); tip pefleet/a; }
# alice wants something in the thread T1, and there is a proposal. $1: what is different in it
proposed() { commented; reviewed R1 alice; threads "$(thread T1 "$(says_on C1 alice "EVIL wish")")"; proposes "$(proposal_for T1 "${1:-.}")"; }

test_comments_asks_the_worker_for_proposals() {
  goal_with_work; run_ext github/comments; answers 0
  PEOPLE=" "; run_ext github/comments; answers 1 "is empty"; unset PEOPLE; ROUNDS=x; run_ext github/comments; answers 1 "has to be a number"; unset ROUNDS
  rm -rf "${WT:?}"; git worktree prune; git branch -qD pefleet/a; rm -rf "${T:?}/.pefleet"; goal; pull pefleet/a 12; write_prs
  run_ext github/comments; answers 0
  threads "$(thread T1 "$(says_on C1 alice $'EVIL wish\n## T2')" "$(says_on C2 eve SECRET)")"; run_ext github/comments; answers 10; local first; first=$(key)
  [[ "$first" =~ ^comments-propose:12@$(tip pefleet/a | cut -c1-12):[0-9a-f]{20}$ ]] || fail "the key is $first"
  ng grep -q EVIL <<<"$OUT"; has "$OUT" "Change nothing in the repository"; has "$OUT" "$S/pr-proposals.json"
  has "$(cat "$S/pr-comments.md")" "> EVIL wish"$'\n'"> ## T2"; has "$(cat "$S/pr-comments.md")" "left out: 1"; ng grep -q SECRET "$S/pr-comments.md" "$S/pr-comments.json"
  # pefleet sends no key twice, and this is the same one as long as nothing has changed.
  run_ext github/comments; answers 10; eq "$first" "$(key)"
  change_pull 12 ".talk.threads[0].comments[0] |= (.lastEditedAt = \"2026-01-02T00:00:00Z\" | .editor = $(who alice))"; run_ext github/comments; answers 10; ng test "$first" = "$(key)"
}
test_comments_waits_until_nobody_writes_any_more() {
  commented; threads "$(thread T1 "$(says_on C1 alice a)")" "$(thread T2 "$(says_on C2 alice b '.createdAt = (now - 100 | floor | todate)')")"
  run_ext github/comments; answers 30 "still writing on #12"
}
test_comments_gives_an_errand_at_most_ten_threads() {
  commented; local n; for n in 1 2 3 4 5 6 7 8 9 10 11; do change_pull 12 ".talk.comments += [$(says_on "K$n" alice a ".createdAt = \"2026-01-$((30 - n))T00:00:00Z\"")]"; done
  run_ext github/comments; answers 10; eq 10 "$(jq '.threads | length' "$S/pr-comments.json")"; eq K11 "$(jq -r '.threads[0].id' "$S/pr-comments.json")"; ng grep -q '"K1"' "$S/pr-comments.json"
}
test_comments_compares_the_branch_before_an_errand() {
  commented; threads "$(thread T1 "$(says_on C1 alice a)")"; fixes >/dev/null; run_ext github/comments; answers 20 "has commits that are not on #12"
  # The worker can fetch what is missing.
  change_pull 12 '.headRefOid = "f" * 40'; run_ext github/comments; answers 10 "comments-propose:"
}
test_comments_stops_after_some_rounds() {
  ROUNDS=1; proposed; answer 3; run_ext github/comments; answers 0
  threads "$(thread T2 "$(says_on C2 alice a)")"; run_ext github/comments; answers 20 "1 rounds of comments on #12"
  # A goal with the same ID that begins later has its own.
  BASE=$(tip pefleet/a); run_ext github/comments; answers 10 "comments-propose:"
}
test_comments_when_github_does_not_answer() {
  proposed; answer 2; touch "$STUB/gh-down"; run_ext github/comments; answers 30 "cannot ask GitHub"; eq null "$(on_card '.answers[0].taken_at')"
}

test_answers_makes_a_card_of_a_proposal() {
  commented; reviewed R1 alice; threads "$(thread T1 "$(says_on C1 alice "EVIL wish")")"
  ERRAND=ci:1; run_ext github/answers; answers 0; ERRAND=""; proposes "$(proposal_for T1)"
  eq "Follow the proposal for alice on #12?" "$(on_card .card.title)"; eq "1" "$(on_card .card.yes)"; eq "github/comments a" "$(on_card '"\(.to) \(.with)"')"
  eq "Change it, post the reply, ask alice again|Change nothing, post the other reply|Leave it alone: no change, no reply" "$(on_card '.card.options | join("|")')"
  has "$(on_card .card.about)" "EVIL wish"; has "$(on_card .card.about)" "(one.txt, line 1)"; has "$(on_card .card.decide)" "> Renamed."; has "$(on_card .card.decide)" "> It stays."; has "$(on_card .card.recommend)" "2 lines"
  run_ext github/comments; answers 20; eq "1 proposal for comments on #12 waits in pefleet inbox" "$OUT"; changes ""
  threads "$(thread T2 "$(says_on C2 alice b)")"; proposes "$(proposal_for T2)"; run_ext github/comments; answers 20 "2 proposals for comments on #12 wait"
}
test_answers_offers_only_what_the_worker_has_written() {
  commented
  local n=0 case
  while IFS='~' read -r case wanted actions; do
    n=$((n + 1)); threads "$(thread "T$n" "$(says_on "C$n" bob a)")"; proposes "$(proposal_for "T$n" "$case")"
    eq "$wanted" "$(on_card '.card.options | join(";")' "T$n")" "$case"; eq "$actions" "$(kept '.actions | join(" ")' "T$n")" "$case"
  done <<'END'
del(.replies.answer)~Change it, post the reply;Leave it alone: no change, no reply~change leave
.do = "answer"~Post the reply, change nothing;Change it, post the other reply;Leave it alone: no change, no reply~answer change leave
.do = "answer" | del(.change)~Post the reply, change nothing;Leave it alone: no change, no reply~answer leave
.do = "leave"~Leave it alone: no change, no reply;Post the reply;Change it, post the other reply~leave answer change
.do = "leave" | del(.change, .replies)~Leave it alone: no change, no reply;Look at it again and propose something else~leave again
END
}
test_answers_refuses_what_is_not_complete() {
  commented; threads "$(thread T1 "$(says_on C1 alice a)")"; run_ext github/comments; answers 10; ERRAND=$(key); local change
  run_ext github/answers; answers 10 "pr-proposals.json has to be"
  entries pr-proposals.json; run_ext github/answers; answers 10 "T1: there has to be one entry"
  entries pr-proposals.json "$(proposal_for T1)" "$(proposal_for EVIL)"; run_ext github/answers; answers 10 "not in pr-comments.md: 1"; ng grep -q EVIL <<<"$OUT"
  for change in '.do = "merge"' '.why = ""' 'del(.unsure)' 'del(.change)' '.change = "x" * 401' '.replies = null' '.replies.change = "x" * 501' 'del(.replies.change)' '.replies.answer = "a\u001b[2Kb"' \
    '.replies.answer = "\n" * 20 + "x"' '.replies.change = "<!-- pefleet:answer T1 1 -->"' '.replies.change = "a\u202eb"' '.replies.answer = "a\u200bb"' '.why = {}'; do
    entries pr-proposals.json "$(proposal_for T1 "$change")"; run_ext github/answers; answers 10 "- T1: "
  done
  ng test -e "$STUB/cards.log"
}
test_answers_notices_work_in_an_errand_that_only_proposes() {
  commented; threads "$(thread T1 "$(says_on C1 alice a)")"; run_ext github/comments; ERRAND=$(key); entries pr-proposals.json "$(proposal_for T1)"
  fixes >/dev/null; run_ext github/answers; answers 10 "git reset --keep $HEAD"
  push; run_ext github/answers; answers 20 "#12 got new commits"
  ( cd "$WT/a" && git reset -q --hard "$HEAD" ); push
  jq -c '.threads[0].id = "T2"' "$S/pr-comments.json" > "$T/x" && cp "$T/x" "$S/pr-comments.json"; run_ext github/answers; answers 1 "was changed"; ng test -e "$STUB/cards.log"
}
test_answers_leaves_threads_that_have_changed_for_the_next_round() {
  commented; threads "$(thread T1 "$(says_on C1 alice a)")" "$(thread T2 "$(says_on C2 alice a)")" "$(thread T3 "$(says_on C3 alice a)")"
  run_ext github/comments; ERRAND=$(key); entries pr-proposals.json "$(proposal_for T1)" "$(proposal_for T2)" "$(proposal_for T3)"
  change_pull 12 ".talk.threads[0].comments += [$(says_on C4 alice later)] | .talk.threads[1].isResolved = true"; run_ext github/answers; answers 0
  eq T3 "$(jq -r .thread.id "$T"/.pefleet/proposals/pr*.json)"; ERRAND=""; run_ext github/comments; answers 10 "comments-propose:"; eq T1 "$(jq -r '.threads[].id' "$S/pr-comments.json")"
}
test_answers_shortens_a_long_comment_and_no_reply() {
  commented; threads "$(thread T1 "$(says_on C0 bob "old")" "$(says_on C1 alice "BEGIN $(printf 'x%.0s' $(seq 5000))")")"; local long change; long=$(printf 'r%.0s' $(seq 500))
  # As an argument, bash 3.2 would expand the braces.
  change=$(proposal_for T1 ".replies.change = \"$long\" | .replies.answer = \"$long\" | .why = \"w\" * 300 | .change = \"c\" * 400 | .unsure = \"u\" * 250"); proposes "$change"
  has "$(on_card .card.about)" "shortened"; has "$(on_card .card.about)" "BEGIN"; has "$(on_card .card.decide)" "$long"
}
test_answers_goes_on_after_it_was_killed() {
  commented; threads "$(thread T1 "$(says_on C1 alice a)")" "$(thread T2 "$(says_on C2 alice a)")"; run_ext github/comments; ERRAND=$(key); entries pr-proposals.json "$(proposal_for T1)" "$(proposal_for T2)"
  touch "$STUB/cards-down"; run_ext github/answers; answers 0; eq "false null" "$(kept '"\(.asked) \(.decided)"' T1)"; rm "$STUB/cards-down"
  run_ext github/answers; answers 0; eq true "$(kept .asked T1)"; eq "[]" "$(kept -c .before T1 2>/dev/null || kept '.before | tostring' T1)"
  eq 1 "$(jq '.rounds | length' "$T/.pefleet/proposals/goals/a.json")"
  # The watcher asks too, if the check never came back. A file that has no card yet is no card that somebody has closed.
  local file; file="$T/.pefleet/proposals/$(card_of T2).json"; jq '.asked = false' "$file" > "$T/x" && cp "$T/x" "$file"; rm "$STUB/cards/$(card_of T2).json"
  ERRAND=""; run_ext github/comments; answers 20 "2 proposals"; eq true "$(kept .asked T2)"
}

test_comments_posts_a_decided_answer_without_an_errand() {
  proposed; answer 2; run_ext github/comments; answers 0; changes "reply react"
  eq "$(printf 'Answered by an agent:\n\nIt stays.\n\n<!-- pefleet:answer T1 %s -->' "$(kept .decided.at)")" "$(posted)"
  has "$(on_card .say)" "Changed nothing. Posted the reply: https://github.invalid/posted/"; is_open ""
  run_ext github/comments; answers 0; changes "reply react"
  # alice is not content.
  change_pull 12 ".talk.threads[0].comments += [$(says_on C9 alice "But")]"; run_ext github/comments; answers 10 "comments-propose:"; has "$(cat "$S/pr-comments.md")" "The person decided: answer"; has "$(cat "$S/pr-comments.md")" "pefleet answered"
}
test_comments_leaves_a_thread_alone() {
  proposed; answer 3; run_ext github/comments; answers 0; changes "react"; has "$(on_card .say)" "Posted nothing."
}
test_comments_posts_the_words_of_the_person() {
  proposed; answer $' Reply: No.\nNever.'; run_ext github/comments; answers 0; changes "reply react"; eq $'No.\nNever.\n' "$(posted | sed '$d')"$'\n'
}
test_comments_answers_a_review_and_the_conversation_on_the_page() {
  commented; reviewed R1 alice "In general"; change_pull 12 ".talk.comments = [$(says_on K1 bob "And")]"; proposes "$(proposal_for R1)" "$(proposal_for K1)"
  answer 2 R1; answer "reply: Hi" K1; run_ext github/comments; answers 0; has "$(gh_input)" "PR_12"; eq 2 "$(grep -c "mutation talk" "$STUB/gh-changes.log")"
  has "$(posted)" "Answered by an agent, to https://github.invalid/pull/12#R1:"; has "$(posted)" $'To https://github.invalid/pull/12#K1:\n\nHi'
}
gh_input() { cat "$STUB/gh-input.log"; }
test_comments_posts_nothing_if_the_card_was_another_one() {
  proposed; answer 2; local file; file="$STUB/cards/$(card_of).json"; jq '.card.decide += " EVIL"' "$file" > "$T/x" && cp "$T/x" "$file"
  local first; first=$(jq -r '.printed[0]' "$T/.pefleet/proposals/goals/a.json")
  run_ext github/comments; answers 10 "comments-propose:"; ng test "$first" = "$(key)"; changes ""; has "$(on_card .say)" "Nothing was posted"
  # The same comments have the same key until something else happens, or every look would send an errand.
  first=$(key); run_ext github/comments; eq "$first" "$(key)"
}
test_comments_posts_a_reply_once() {
  proposed; answer 2
  echo die > "$STUB/gh-reply"; run_ext github/comments; answers 30; changes "reply"; eq false "$(on_card .closed)"
  rm "$STUB/gh-down" "$STUB/gh-reply"; run_ext github/comments; answers 0; changes "reply react"; has "$(on_card .say)" "https://github.invalid/posted/"
  # It is posted, nobody knows that, and alice writes again. The next card must not say that the answer was not used.
  threads "$(thread T3 "$(says_on C3 alice a)")"; proposes "$(proposal_for T3)"; answer 2 T3; echo die > "$STUB/gh-reply"; run_ext github/comments; answers 30; rm "$STUB/gh-down" "$STUB/gh-reply"
  change_pull 12 ".talk.threads[1].comments += [$(says_on C4 alice later)]"; proposes "$(proposal_for T3)"; ng grep -q "was not used" <<<"$(on_card .card.about T3)"; answer 3 T3; run_ext github/comments; answers 0
  # GitHub says no, and will say that again.
  threads "$(thread T2 "$(says_on C2 alice a)")"; proposes "$(proposal_for T2)"; answer 2 T2; echo refuse > "$STUB/gh-reply"; run_ext github/comments; answers 20 "GitHub refused a reply on #12"
  has "$(on_card .say T2)" "Nothing was posted"; run_ext github/comments; answers 0
}
test_comments_posts_nothing_into_a_review_that_is_not_submitted() {
  proposed; answer 2; reviewed R9 ada "" PENDING; run_ext github/comments; answers 20 "a review on #12 that is not submitted"; changes ""; eq null "$(on_card '.answers[0].taken_at')"
  change_pull 12 '.talk.reviews |= map(select(.state != "PENDING"))'; run_ext github/comments; answers 0; changes "reply react"
}
test_comments_after_the_person_was_there() {
  # Before the answer, and after it
  proposed; change_pull 12 ".talk.threads[0].comments[0] |= ($EYES)"; run_ext github/comments; answers 0; has "$(on_card .say)" "dealt with this on GitHub"
  threads "$(thread T2 "$(says_on C2 alice a)")"; proposes "$(proposal_for T2)"; answer 2 T2; change_pull 12 ".talk.threads[1].comments[0] |= ($EYES)"; run_ext github/comments; answers 0; changes ""; has "$(on_card .say T2)" "had your 👀 already"
}
test_comments_does_not_use_an_answer_to_an_older_comment() {
  proposed; answer 2; change_pull 12 ".talk.threads[0].comments += [$(says_on C2 alice later)]"; run_ext github/comments; answers 10 "comments-propose:"; changes ""
  ERRAND=$(key); entries pr-proposals.json "$(proposal_for T1)"; run_ext github/answers; answers 0; has "$(on_card .card.about)" "That answer was not used"
  # The person answers while the worker proposes something new.
  ERRAND=""; change_pull 12 ".talk.threads[0].comments += [$(says_on C3 alice more)]"; run_ext github/comments; answers 10; ERRAND=$(key); answer 2; entries pr-proposals.json "$(proposal_for T1)"
  run_ext github/answers; answers 0; has "$(on_card .card.about)" "That answer was not used"; eq 2 "$(kept '.before | length')"; changes ""
}
test_comments_after_a_card_was_closed() {
  proposed; local first; first=$(jq -r '.printed[0]' "$T/.pefleet/proposals/goals/a.json"); "$ROOT/tests/fake-cards" card --close "$(card_of)"
  run_ext github/comments; answers 10; eq "$first" "$(key)"; changes ""
}
test_comments_when_the_pull_request_or_the_goal_is_over() {
  proposed; answer 1; change_pull 12 '.state = "MERGED"'; run_ext github/comments; answers 0; changes ""; has "$(on_card .say)" "#12 is not open any more"
  rm -rf "${STUB:?}/cards" "${T:?}/.pefleet/proposals"; change_pull 12 '.state = "OPEN"'; proposes "$(proposal_for T1)"; GOAL_STATUS="done"; touch "$STUB/gh-down"; run_ext github/comments; answers 0; eq true "$(on_card .closed)"
}

test_a_decided_change_is_made_and_then_answered() {
  proposed; opinion_of alice CHANGES_REQUESTED "$HEAD"; answer 1; run_ext github/comments; answers 10 "comments-do:"; ERRAND=$(key); changes ""
  ng grep -q "EVIL\|Rename" <<<"$OUT"; eq "change Rename it in one.txt, 2 lines." "$(jq -r '.cards[0] | "\(.action) \(.proposal.change)"' "$S/pr-decided.json")"
  local fix; fix=$(fixes); entries pr-done.json "{\"id\": \"T1\", \"commit\": \"$fix\"}"; run_ext github/answers; answers 10 "are at different commits"; push
  entries pr-done.json; run_ext github/answers; answers 10 "T1: there has to be one entry"
  entries pr-done.json "{\"id\": \"T1\", \"commit\": \"$HEAD\"}"; run_ext github/answers; answers 10 "was there before the proposal"
  entries pr-done.json "{\"id\": \"T1\", \"commit\": \"$(printf '%040d' 1)\"}"; run_ext github/answers; answers 10 "on no open pull request"
  entries pr-done.json '{"id": "T1", "nothing": true}'; run_ext github/answers; answers 10 'is only for "text"'; changes ""
  entries pr-done.json "{\"id\": \"T1\", \"commit\": \"$fix\"}"; run_ext github/answers; answers 0; changes "reply react again"
  has "$(posted)" $'Renamed.\n\nChanged in '"${fix:0:8}."; eq U_1001 "$(jq -r '.[0].talk.requested[]' "$STUB/gh.json")"; has "$(on_card .say)" "Changed in ${fix:0:8}."; has "$(on_card .say)" "Asked alice for another review."
  run_ext github/answers; answers 0; ERRAND=""; run_ext github/comments; answers 0; changes "reply react again"
}
test_a_change_is_not_lost_if_github_goes_away_after_the_push() {
  proposed; answer 1; run_ext github/comments; ERRAND=$(key); local fix; fix=$(fixes); push; entries pr-done.json "{\"id\": \"T1\", \"commit\": \"$fix\"}"
  reviewed R9 ada "" PENDING; run_ext github/answers; answers 0; changes ""; change_pull 12 '.talk.reviews |= map(select(.state != "PENDING"))'
  echo die > "$STUB/gh-reply"; run_ext github/answers; answers 0; changes "reply"; rm "$STUB/gh-down" "$STUB/gh-reply"
  ERRAND=""; run_ext github/comments; answers 0; changes "reply react again"; has "$(on_card .say)" "Changed in ${fix:0:8}"
}
test_who_is_asked_for_another_review() {
  local fix
  # bob has reviewed nothing, so his comment in the conversation asks nobody.
  commented; change_pull 12 ".talk.comments = [$(says_on K1 bob a)]"; proposes "$(proposal_for K1)"; ng grep -q again <<<"$(on_card '.card.options[0]')"; answer 1; run_ext github/comments; fix=$(fixes); ERRAND=$(key); push
  entries pr-done.json "{\"id\": \"K1\", \"commit\": \"$fix\"}"; run_ext github/answers; answers 0; changes "talk react"; ERRAND=""
  # alice has something else open, and then not any more. A bot and who was asked already are left alone.
  reviewed R1 alice; threads "$(thread T1 "$(says_on C1 alice a)")" "$(thread T2 "$(says_on C2 alice b)")"; proposes "$(proposal_for T1)" "$(proposal_for T2)"
  answer 1 T1 700; carries_out "{\"id\": \"T1\", \"commit\": \"$(fixes two)\"}"; answers 0; changes "talk react reply react"; ERRAND=""
  change_pull 12 '.talk.requested = ["U_1001"]'; answer 1 T2; carries_out "{\"id\": \"T2\", \"commit\": \"$(fixes three)\"}"; answers 0; changes "talk react reply react reply react"
}
test_an_earlier_change_is_not_part_of_the_next_answer() {
  proposed; answer 1; carries_out "{\"id\": \"T1\", \"commit\": \"$(fixes)\"}"; answers 0; changes "reply react again"; ERRAND=""
  change_pull 12 ".talk.requested = [] | .talk.threads[0].comments += [$(says_on C2 alice "Why?")]"; proposes "$(proposal_for T1 '.do = "answer"')"; ng grep -q "pushed already" <<<"$(on_card .card.about)"
  answer 1; run_ext github/comments; answers 0; changes "reply react again reply react"; ng grep -q "Changed in" <<<"$(posted | tail -4)"; has "$(on_card .say)" "Changed nothing."
}
test_a_change_whose_reply_was_not_posted_is_told() {
  proposed; answer 1; run_ext github/comments; ERRAND=$(key); local fix; fix=$(fixes); push; entries pr-done.json "{\"id\": \"T1\", \"commit\": \"$fix\"}"
  change_pull 12 ".talk.threads[0].comments += [$(says_on C2 alice "Wait")]"; run_ext github/answers; answers 0; changes ""; ERRAND=""
  proposes "$(proposal_for T1 '.do = "answer"')"; has "$(on_card .card.about)" "is pushed already, in ${fix:0:8}"
  answer 1; run_ext github/comments; answers 0; changes "reply react"; ng grep -q "Changed in" <<<"$(posted)"; has "$(on_card .say)" "The change in ${fix:0:8} from before is still there."
}
test_comments_come_back_if_the_person_takes_the_eyes_away() {
  proposed; answer 3; run_ext github/comments; answers 0; run_ext github/comments; answers 0
  change_pull 12 '.talk.threads[0].comments[0].reactionGroups = []'; run_ext github/comments; answers 10 "comments-propose:"
  ng test "$(jq -r '.printed[0]' "$T/.pefleet/proposals/goals/a.json")" = "$(key)"
}
test_comments_closes_what_no_round_is_left_for() {
  ROUNDS=1; proposed; answer "reply: No"; change_pull 12 ".talk.threads[0].comments += [$(says_on C2 alice later)]"; run_ext github/comments; answers 20 "1 rounds of comments on #12"
  has "$(on_card .say)" "Nothing was posted: there is a newer comment"; changes ""; ng grep -q "waits in" <<<"$OUT"
}
test_comments_leaves_no_card_behind_that_nobody_reads() {
  proposed; local file; file="$T/.pefleet/proposals/$(card_of).json"; jq '.asked = false' "$file" > "$T/x" && cp "$T/x" "$file"
  change_pull 12 ".talk.threads[0].comments += [$(says_on C2 alice later)]"; run_ext github/comments; answers 10 "comments-propose:"; eq true "$(on_card .closed)"
}
test_only_one_process_posts() {
  proposed; answer 2; local lock; lock="$T/.pefleet/proposals/$(card_of).json.lock"; ln -s "$$" "$lock"
  run_ext github/comments; answers 30 "somebody else is busy"; changes ""
  # Its process is gone.
  local gone; ( exit 0 ) & gone=$!; wait "$gone"; ln -sfn "$gone" "$lock"; run_ext github/comments; answers 0; changes "reply react"; ng test -L "$lock"
}
test_a_stop_that_is_taken_back_loses_no_change() {
  proposed; answer 1; run_ext github/comments; ERRAND=$(key); local fix file; fix=$(fixes); push; answer stop; entries pr-done.json "{\"id\": \"T1\", \"commit\": \"$fix\"}"
  # The state is asked while "stop" is there, and then it is gone.
  file="$STUB/cards/$(card_of).json"; touch "$STUB/take-back"; run_ext github/answers; answers 0; eq 1 "$(jq '.answers | length' "$file")"; changes "reply react again"
}
test_a_text_is_carried_out_and_its_reply_comes_back_as_a_card() {
  proposed; answer "Use another name"; run_ext github/comments; answers 10 "comments-do:"; ERRAND=$(key); ng grep -q "another name" <<<"$OUT"; eq "text Use another name" "$(jq -r '.cards[0] | "\(.action) \(.text)"' "$S/pr-decided.json")"
  local fix; fix=$(fixes); push; entries pr-done.json "{\"id\": \"T1\", \"commit\": \"$fix\"}"; run_ext github/answers; answers 10 '"reply" has to be a text'
  entries pr-done.json "{\"id\": \"T1\", \"commit\": \"$fix\", \"reply\": \"Better now.\"}"; run_ext github/answers; answers 0; changes ""
  eq "Post this reply to alice on #12?|Post it|Post nothing" "$(on_card '[.card.title, .card.options[]] | join("|")')"; has "$(on_card .card.decide)" "> Better now."; has "$(on_card .card.recommend)" "${fix:0:8}"
  ERRAND=""; run_ext github/comments; answers 20 "1 proposal"; answer 1; run_ext github/comments; answers 0; changes "reply react again"; has "$(posted)" $'Better now.\n\nChanged in '"${fix:0:8}."
  eq "Use another name" "$(kept '.before[0].decided.text')"
}
test_a_text_without_a_reply_posts_nothing() {
  proposed; answer "Forget it"; carries_out '{"id": "T1", "nothing": true, "reply": ""}'; answers 0; changes "react"; has "$(on_card .say)" "Changed nothing. Posted nothing."
}
test_a_worker_can_propose_something_else() {
  proposed; answer 1; run_ext github/comments; ERRAND=$(key)
  entries pr-done.json "{\"id\": \"T1\", \"again\": $(proposal_for T1 'del(.why)')}"; run_ext github/answers; answers 10 'in "again", "why"'
  entries pr-done.json "{\"id\": \"T1\", \"again\": $(proposal_for T1 '.why = "It breaks x."')}"; run_ext github/answers; answers 0; changes ""; has "$(on_card .card.recommend)" "It breaks x."
  ERRAND=""; run_ext github/comments; answers 20 "1 proposal"
}
test_a_person_who_says_stop_is_heard() {
  proposed; answer 1; run_ext github/comments; ERRAND=$(key); local fix; fix=$(fixes); push; answer stop
  entries pr-done.json "{\"id\": \"T1\", \"commit\": \"$fix\"}"; run_ext github/answers; answers 0; changes ""; eq "stop $fix change" "$(kept '"\(.decided.text) \(.made) \(.decided.earlier.action)"')"
  ERRAND=""; run_ext github/comments; answers 10 "comments-do:"; eq "$fix" "$(jq -r '.cards[0].made' "$S/pr-decided.json")"
}
test_a_decision_waits_for_the_others() {
  commented; threads "$(thread T1 "$(says_on C1 alice a)")" "$(thread T2 "$(says_on C2 alice b)")"; proposes "$(proposal_for T1)" "$(proposal_for T2)"
  answer 1 T1; run_ext github/comments; answers 20 "1 proposal"; answer 1 T2; run_ext github/comments; answers 10 "comments-do:"; eq 2 "$(jq '.cards | length' "$S/pr-decided.json")"
}
test_a_failed_errand_hides_nothing() {
  commented; threads "$(thread T1 "$(says_on C1 alice a)")" "$(thread T2 "$(says_on C2 alice b)")"; proposes "$(proposal_for T1)" "$(proposal_for T2)"
  answer 1 T1 700; run_ext github/comments; answers 10 "comments-do:"; local n seen="" first; first=$(key)
  threads "$(thread T3 "$(says_on C3 alice c)")"; run_ext github/comments; answers 10 "comments-propose:"
  for n in 1 2 3; do run_ext github/comments; seen="$seen $(key | cut -c1-13)"; done; has "$seen" "comments-do"; has "$seen" "comments-prop"; has "$seen" "1 p"
  # Another answer gets it going again.
  answer "try again" T1 690; run_ext github/comments; answers 10 "comments-do:"; ng test "$first" = "$(key)"
}
test_comments_of_two_pull_requests_go_into_one_errand() {
  goal_with_work; git branch pefleet/a-1 pefleet/a~1; pull pefleet/a-1 11; pull pefleet/a 12; write_prs
  change_pull 11 ".talk.comments = [$(says_on K1 alice a)]"; change_pull 12 ".talk.comments = [$(says_on K2 bob b)]"; proposes "$(proposal_for K1)" "$(proposal_for K2)"
  run_ext github/comments; answers 20 "2 proposals for comments on #11 and #12 wait"; answer 1 K1; answer 3 K2; run_ext github/comments; answers 10 "Merge that branch into the ones above it"; ERRAND=$(key)
  # The fix is only in the upper one, so the reply says where.
  entries pr-done.json "{\"id\": \"K1\", \"commit\": \"$(fixes)\"}"; push; run_ext github/answers; answers 0; has "$(posted)" ", in #12."
}

# --- Running the tests --------------------------------------------------------
# As in tests/run.sh, a test fails only through an assertion or a crash, and not through the code of its last command
whole_test() {
  own_directory
  # extensions/start looks for the program beside the pefleet that runs the extension
  mkdir "$T/bin-of-pefleet"; ln -s "$ROOT/tests/fake-cards" "$T/bin-of-pefleet/pefleet"; ln -s "$PROGRAM" "$T/bin-of-pefleet/"
  "$1"; true
}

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
