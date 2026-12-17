#!/usr/bin/env bash
# Automated tests for the scripts in extensions/ that are run as checks and watchers. They are programs of their own,
# and so these tests need no pefleet: they give a script the directory, the variables and the files that pefleet would
# give it. What pefleet does with the answer of a check is tested elsewhere. The tests of those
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

# --- Reviews --------------------------------------------------------------------
# Run a shipped extension for the goal a. Sets OUT and RC
run_ext() {
  OUT=$(cd "$WT/a" && PEFLEET_GOAL_ID=a PEFLEET_GOAL_STATE="$S" \
    PEFLEET_GOAL_BRANCH=pefleet/a PEFLEET_GOAL_BASE="$BASE" PEFLEET_GOAL_TRANSCRIPT="" PEFLEET_STEP_STARTED_AT=0 \
    PEFLEET_DIR="$ROOT" PEFLEET_HOME="$T/.pefleet" PEFLEET_PROGRAM="$T/bin-of-pefleet/pefleet" PEFLEET_GOAL_STATUS="${GOAL_STATUS:-gate}" \
    "$ROOT/extensions/$1" "${@:2}" 2>&1); RC=$?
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

# Commit on a branch what a command changes. $1: the branch, $2: the command
change() {
  local dir; dir=$(mktemp -d "$T/change.XXXXXX")
  git worktree add -q -f "$dir" "$1" && ( cd "$dir" && eval "$2" && git add -A && { git diff --cached --quiet || git commit -qm "$2"; } ) || fail "cannot change $1: $2"
  git worktree remove --force "$dir"
}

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
