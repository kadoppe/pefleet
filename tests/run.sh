#!/usr/bin/env bash
# Automated tests for pefleet. herdr, rex, tmux and orca are replaced by stubs (tests/fake-*), so neither they nor an agent is needed.
#
# Usage: tests/run.sh [--group GROUP | --all-on TERMINAL] [--slowest N] [part of a test name]...
#   Runs the tests whose names contain any of the parts, or all tests, each where its name says:
#     test_*            the group "general": the terminal is only there so that a goal gets on, or there is none.
#                       Once, on the stand-in that GENERAL_ON names. That does not make them tests of this terminal
#     terminal_test_*   the subject is what pefleet asks of the terminal, or what that answers. On every terminal
#     herdr_test_*, rex_test_*, tmux_test_*, orca_test_*   only this terminal can do it, or the test needs it. Only there
#   --group GROUP        only what belongs to general, herdr, rex, tmux or orca
#   --all-on TERMINAL    every test there is, on one of these terminals, for a release. Only a test that needs another
#                        terminal still uses that. TEST_BACKEND=TERMINAL in the environment means the same
#   --slowest N          list the N slowest ones at the end
#   PEFLEET_UNDER_TEST   path of the executable to test (default: target/debug/pefleet of this repository)
#   TEST_JOBS            how many tests run at the same time (default: the number of cores)
#   TEST_SLOW_SECS       name the tests that took longer at the end, which is no failure (default: 15)
# Requires bash, jq and git
#
# The tests see pefleet from outside: its commands, its files and its environment. The executable has to
#   - be a single file that can be copied, linked and replaced by a rename
#   - find pipelines/, prompts/ and extensions/ with the content of this repository
#   - stay the process that was started, also for run. A wrapper has to use exec
#   - call the programs named by PEFLEET_HERDR, PEFLEET_REX, PEFLEET_TMUX, PEFLEET_ORCA, PEFLEET_CLAUDE, PEFLEET_PS,
#     PEFLEET_STTY and PEFLEET_NOTIFY instead of the real ones, and the agent of a worker by its name in PATH
#   - read queue.json again for every decision, and replace it with a rename
#   - share the queue with other versions of pefleet. The lock is the directory queue.json.lock with the PID of
#     its owner in the file pid, and is stale only if that process is dead. The file comes a moment after the
#     directory, so a lock without it is not stale. daemon.pid has the PID of the daemon.
#     Workers of another version go on, so names, labels, tokens and the lines of the declaration are the same too
#   - write the lines of the log, the messages and the reasons for parking with the words that the tests look for.
#     If a failure inside a round does not end the round, the log says "crashed"
#
# The assertions and what runs the tests are in tests/lib.sh
set -uo pipefail
unset CDPATH   # with it, cd can print the directory

ROOT=$(cd "$(dirname "$0")/.." && pwd)
# shellcheck source-path=SCRIPTDIR source=lib.sh
. "$(dirname "$0")/lib.sh"
# pefleet passes every variable that starts with PEFLEET_ on to checks, so this one must not stay in the environment
PEFLEET="${PEFLEET_UNDER_TEST-$ROOT/target/debug/pefleet}"   # an empty path is an error, not the default
[ -n "${PEFLEET_UNDER_TEST+x}" ] || [ -e "$PEFLEET" ] || { echo "there is no $PEFLEET (build it with: cargo build)" >&2; exit 2; }
[ -f "$PEFLEET" ] && [ -x "$PEFLEET" ] || { echo "PEFLEET_UNDER_TEST is not an executable file: $PEFLEET" >&2; exit 2; }
PEFLEET="$(cd "$(dirname "$PEFLEET")" && pwd)/$(basename "$PEFLEET")"
unset PEFLEET_UNDER_TEST
TERMINALS="herdr rex tmux orca"
GENERAL_ON=herdr
# How many tests have a name that begins with test_, and a checksum of these names. A new one in this file changes it,
# and then nothing runs: so nobody forgets to think about which terminals it needs. Two branches that both add one
# get a conflict here.
GENERAL_TESTS=9-3394342525

# --- The environment of each test ---------------------------------------------
setup() {
  own_directory
  # The terminal in which this suite runs must not count either. pefleet would give its tab another name
  # shellcheck disable=SC2086
  unset ${!HERDR_@} ${!REX_@} ${!ORCA_@}
  export PEFLEET_HOME="$T/.pefleet" PEFLEET_HERDR="$ROOT/tests/fake-herdr" PEFLEET_REX="$ROOT/tests/fake-rex" PEFLEET_CLAUDE="$ROOT/tests/fake-claude"
  export PEFLEET_BACKEND="$TERMINAL" PEFLEET_REX_ENTER_DELAY=0 PEFLEET_REX_READY_SECS=3
  export PEFLEET_TMUX="$ROOT/tests/fake-tmux" PEFLEET_TMUX_ENTER_DELAY=0 PEFLEET_TMUX_READY_SECS=3
  export PEFLEET_ORCA="$ROOT/tests/fake-orca" PEFLEET_ORCA_READY_SECS=3
  # Under tmux and in Orca, pefleet also asks Claude Code itself. That must never be the real one, nor any real terminal
  mkdir "$T/agents"; ln -s "$ROOT/tests/fake-claude" "$T/agents/claude"; export PATH="$T/agents:$ROOT/tests/not-real:$PATH"
  # The variables by which an agent names its session, as each `session_variable` in crates/pefleet/src/drivers gives it
  unset CLAUDECODE CLAUDE_CODE_SESSION_ID CLAUDE_CONFIG_DIR CODEX_THREAD_ID
  # Every backend reports through the stub, so that no test raises a real desktop notification
  ln -s "$ROOT/tests/fake-notify" "$T/stand-in-notify"; export PEFLEET_NOTIFY="$T/stand-in-notify"
  export PEFLEET_VERIFY_SECS=1 PEFLEET_IDLE_GRACE_SECS=0 PEFLEET_TICK_SECS=1
  export PEFLEET_MAX_PARALLEL=2 PEFLEET_TIMEOUT_MIN=60 PEFLEET_PARK_HOLDS=1
  # Tests work without worktrees by default. Only the worktree tests turn them on, through setup_repo
  export PEFLEET_WORKTREE=0 PEFLEET_REQUIRE_COMMIT=1
  # The disk of whoever runs the tests can be nearly full
  export PEFLEET_MIN_FREE_GB=0
  # By default run ends once no goal can progress on its own, so that a test can wait for it to finish.
  # Staying up while goals wait for a person is the real default. Tests in crates/pefleet/tests/outside check it with PEFLEET_WAIT_HUMAN=1
  export PEFLEET_WAIT_HUMAN=0
  # Read only the made-up transcripts a test puts here, never the real ones of the user
  export PEFLEET_TRANSCRIPT_ROOT="$T/projects"
  # What the queues of a person share is none of a test's business, so each test is a sandbox. The second one is for
  # tests that leave it
  export PEFLEET_SANDBOX="$T" XDG_STATE_HOME="$T/state-home"
  # The process list also comes only from a table the test writes
  export PEFLEET_PS="$ROOT/tests/fake-ps" PEFLEET_STTY="$ROOT/tests/fake-stty"
  mkdir -p "$STUB/behavior"
  # Without this, tests that expect nothing but refusals would pass with an executable that can do nothing
  p init >/dev/null && [ -s "$PEFLEET_HOME/queue.json" ] || fail "init does not create a queue, so nothing can be tested"
}

# For the worktree tests
setup_repo() { export PEFLEET_WORKTREE=1; repository; }

p() { "$PEFLEET" "$@"; }
field() { jq -r --arg id "$1" ".goals[] | select(.id == \$id) | $2" "$PEFLEET_HOME/queue.json"; }
status() { field "$1" .status; }
# Change the queue as a person does who edits it by hand. Usage: set_queue <filter of jq>
set_queue() { jq "$1" "$PEFLEET_HOME/queue.json" > "$T/q.tmp" && mv "$T/q.tmp" "$PEFLEET_HOME/queue.json"; }

behave() { echo "$2" > "$STUB/behavior/pf-$1"; }
calls() { cat "$STUB/calls.log" 2>/dev/null | grep -c -- "$1" || true; }
rex_calls() { cat "$STUB/rex-calls.log" 2>/dev/null | grep -c -- "$1" || true; }
tmux_calls() { cat "$STUB/tmux-calls.log" 2>/dev/null | grep -c -- "$1" || true; }
orca_calls() { cat "$STUB/orca-calls.log" 2>/dev/null | grep -c -- "$1" || true; }
# Places opened for workers, whatever the backend
opened() { echo $(( $(calls '^workspace create') + $(rex_calls '^new ') + $(tmux_calls '^new-session ') + $(orca_calls '^terminal create ') )); }

# --- Validating the queue -----------------------------------------------------

test_stale_lock_is_recovered() {
  mkdir "$PEFLEET_HOME/queue.json.lock"
  # Leave the PID of a process that has ended as the owner
  ( exit 0 ) & local dead=$!; wait "$dead"
  echo "$dead" > "$PEFLEET_HOME/queue.json.lock/pid"
  ok quiet p add a "A"
  eq pending "$(status a)"
}

# --- Several versions on one queue ------------------------------------------------
# Start a process that stays. Its PID goes to OTHER
other_process() { sleep 60 & OTHER=$!; trap 'kill "$OTHER" 2>/dev/null' EXIT; }

test_lock_of_another_process_is_respected() {
  local lock="${PEFLEET_HOME:?}/queue.json.lock" pid
  other_process; mkdir "$lock"
  quiet p add a "A" & pid=$!
  sleep 1; eq "" "$(status a)" "the owner has not written its PID yet"; ok test -d "$lock"
  echo "$OTHER" > "$lock/pid"
  sleep 1; eq "" "$(status a)" "the owner is alive"; eq "$OTHER" "$(cat "$lock/pid")"
  rm -r "$lock"; wait "$pid"; eq 0 "$?"; eq pending "$(status a)"; ng test -e "$lock"
}

# --- Deciding completion ------------------------------------------------------

terminal_test_need_human_parks() {
  quiet p add a "A"
  behave a human
  quiet p tick; quiet p tick
  eq park "$(status a)"
  has "$(field a .park_reason)" "please choose an approach"
  eq 1 "$(wc -l < "$STUB/notify.log" | tr -d ' ')" "a notification is shown"
}

# --- Handing over to a person -------------------------------------------------

terminal_test_lost_worker_parks() {
  quiet p add a "A"
  behave a working
  quiet p tick
  rm "$STUB/agents/pf-a"
  quiet p tick
  eq park "$(status a)"
}

# --- Separate working directories (git worktree) ------------------------------
herdr_test_lists_a_worktree_under_its_repository() {
  export PEFLEET_BACKEND=herdr; setup_repo
  quiet p add a "A"; quiet p tick
  eq running "$(status a)"
  eq 1 "$(calls '^worktree open ')"
  local call option; call="$(grep '^worktree open ' "$STUB/calls.log") "
  for option in "--cwd $T/repo" "--path $WT/a" "--label pefleet:a" --no-focus; do has "$call" " $option "; done
  touch "$STUB/no-worktree-open"
  quiet p add b "B"; quiet p tick
  eq running "$(status b)" "the goal runs even if Herdr cannot do it"
}

# --- Terminal backends --------------------------------------------------------

rex_test_backend_is_fixed_at_launch() {
  PEFLEET_BACKEND=rex quiet p add a "A"
  PEFLEET_BACKEND=rex quiet p tick
  eq rex "$(field a .backend)"
  PEFLEET_BACKEND=herdr quiet p tick
  eq "done" "$(status a)" "a worker is still found after the default backend changes"
}

tmux_test_takes_only_claude_code() {
  local out; export PEFLEET_BACKEND=herdr PEFLEET_AGENT_KIND=codex
  out=$(p add a "A" --backend tmux 2>&1); has "$out" "a: workers in tmux need Claude Code, which tells pefleet what it does, and not codex"
  eq 0 "$(jq '.goals | length' "$PEFLEET_HOME/queue.json")" "nothing is written"
  ok quiet p add a "A" --backend herdr
  export PEFLEET_AGENT_KIND=claude
  out=$(p add b "B" --backend tmux --agent-args "--settings mine.json" 2>&1); has "$out" "cannot have --settings"
  # Somebody wrote it into the queue by hand, or the setting has changed since
  set_queue '.goals = [{id: "c", prompt: "C", status: "pending", backend: "tmux", agent_args: "--settings=x", cwd: "'"$T"'"}]'
  quiet p tick; eq park "$(status c)"; has "$(field c .park_reason)" "cannot have --settings"; eq 0 "$(opened)"
}

# --- The suite itself -------------------------------------------------------------
# Run the suite against the executable $1 with the other arguments. Sets OUT and RC.
# The parts must not match the test that calls this, or the suite runs itself without end
suite() { local exe="$1"; shift; OUT=$(PEFLEET_UNDER_TEST="$exe" "$BASH" "$ROOT/tests/run.sh" "$@" 2>&1); RC=$?; }

test_suite_runs_against_another_executable() {
  mkdir "$T/other"; cd "$T/other" || exit 1
  # shellcheck disable=SC2016  # expanded by the wrapper
  printf '#!/bin/sh\n[ -z "${PEFLEET_UNDER_TEST+x}" ] || touch "%s/leaked"\nexec "%s" "$@"\n' "$T" "$PEFLEET" > another-name
  echo '#!/bin/sh' > nothing; chmod +x another-name nothing
  suite ./another-name stale_lock_is; answers 0 "1 passed, 0 failed"; ng test -e "$T/leaked"
  suite nothing stale_lock_is; answers 1 "0 passed, 1 failed"
  # shellcheck disable=SC2016  # expanded by the wrapper
  printf '#!/bin/sh\necho "#" >> "$0"\nexec "%s" "$@"\n' "$PEFLEET" > changes; chmod +x changes
  suite ./changes stale_lock_is; answers 1 "1 passed, 0 failed"; has "$OUT" "changes was built again meanwhile"
  suite ./absent stale_lock_is; answers 2 "not an executable file: ./absent"
  suite "" stale_lock_is; answers 2 "not an executable file"
}

test_suite_says_how_to_build_what_it_tests() {
  mkdir "$T/tests"; cp "$ROOT/tests/run.sh" "$ROOT/tests/lib.sh" "$T/tests/"
  OUT=$("$BASH" "$T/tests/run.sh" 2>&1); RC=$?; answers 2 "there is no $T/target/debug/pefleet (build it with: cargo build)"
}

test_suite_takes_several_parts() {
  suite "$PEFLEET" --group rex need_human_par lost_worker_par human_parks; answers 0 "2 passed, 0 failed (rex)"
  has "$OUT" "ok    terminal_test_need_human_parks on rex"; has "$OUT" "ok    terminal_test_lost_worker_parks on rex"
  has "$OUT" " s elapsed, "
  suite "$PEFLEET" need_human_par no_such_name; answers 2 "no test matches: no_such_name"
  ng grep -q "^ok " <<<"$OUT"
}

test_suite_runs_each_test_where_its_name_says() {
  # One test of each kind
  local all="stale_lock_is lost_worker_par lists_a_worktree_under backend_is_fixed takes_only_claude"
  ran() { grep '^ok ' <<<"$OUT" | sed 's/^ok *//' | sort | paste -s -d , -; }
  local lost=terminal_test_lost_worker_parks lock=test_stale_lock_is_recovered only=tmux_test_takes_only_claude_code
  # shellcheck disable=SC2086
  suite "$PEFLEET" $all; answers 0 "8 passed, 0 failed (general herdr rex tmux orca)"
  eq "herdr_test_lists_a_worktree_under_its_repository on herdr,rex_test_backend_is_fixed_at_launch on rex,$lost on herdr,$lost on orca,$lost on rex,$lost on tmux,$lock,$only on tmux" "$(ran)"
  # shellcheck disable=SC2086
  suite "$PEFLEET" --group tmux $all; answers 0 "2 passed"; eq "$lost on tmux,$only on tmux" "$(ran)"
  suite "$PEFLEET" --group general stale_lock_is lost_worker_par; answers 0 "1 passed"; eq "$lock" "$(ran)"
  suite "$PEFLEET" --all-on tmux stale_lock_is lost_worker_par; answers 0 "2 passed, 0 failed (all tests on tmux)"
  suite "$PEFLEET" --group general lost_worker_par; answers 2 "no test of this group matches"
  for all in "--group" "--group tmx" "--all-on general" "--group rex --all-on rex" "--gruop rex"; do
    # shellcheck disable=SC2086
    suite "$PEFLEET" $all stale_lock_is; answers 2 "usage: "
  done
  export TEST_BACKEND=tmux; suite "$PEFLEET" stale_lock_is lost_worker_par; answers 0 "2 passed, 0 failed (all tests on tmux)"
  suite "$PEFLEET" --group rex lost_worker_par; answers 2 "usage: "
}

test_suite_wants_to_know_where_a_new_test_runs() {
  local name why
  for name in test_new:"set GENERAL_TESTS to" terminl_test_new:"says no group" swapped:"set GENERAL_TESTS to"; do
    why="${name#*:}"; name="${name%%:*}"; mkdir "$T/$name"; cp "$ROOT/tests/lib.sh" "$T/$name/"
    if [ "$name" = swapped ]; then sed 's/^test_stale_lock_is/test_old_lock_is/' "$ROOT/tests/run.sh" > "$T/$name/run.sh"
    else awk -v new="$name() { :; }" '/^# --- Running the tests/ { print new } { print }' "$ROOT/tests/run.sh" > "$T/$name/run.sh"; fi
    OUT=$(PEFLEET_UNDER_TEST="$PEFLEET" "$BASH" "$T/$name/run.sh" stale_lock_is 2>&1); RC=$?; answers 2 "$why"
  done
}

test_suite_lists_the_slowest() {
  # One of them sleeps twice for a second, and the other takes a few commands
  suite "$PEFLEET" --slowest 1 lock_of_another_process stale_lock_is; answers 0 "2 passed, 0 failed"
  eq test_lock_of_another_process_is_respected "$(sed -n 's/^ *[0-9][0-9.]* s  //p' <<<"$OUT")"
  suite "$PEFLEET" --slowest need_human_par; answers 2 "usage: "
  suite "$PEFLEET" --slowest 0; answers 2 "usage: "
}

test_suite_names_tests_that_take_long() {
  # The test sleeps twice for a second
  export TEST_SLOW_SECS=1; suite "$PEFLEET" lock_of_another_process; answers 0 "longer than 1 s"
  has "$OUT" " test_lock_of_another_process_is_respected ("
  export TEST_SLOW_SECS=1000; suite "$PEFLEET" lock_of_another_process; answers 0 "1 passed, 0 failed"
  ng grep -q "longer than" <<<"$OUT"
}

# --- Running the tests --------------------------------------------------------
# A round survives a crash while it handles one goal, and only the log tells. Every executable has to write this word then.
no_crash() { if grep crashed "$PEFLEET_HOME/pefleet.log" 2>/dev/null; then fail "pefleet crashed"; fi; }

whole_test() { setup; "$1"; no_crash; }

if [ "${1:-}" = --one ]; then
  TERMINAL="$3"
  case "$2" in test_*) title="$2" ;; *) title="$2 on $3" ;; esac
  one_test "$2" "$title"; exit 0
fi
usage() { echo "usage: tests/run.sh [--group general|herdr|rex|tmux|orca | --all-on herdr|rex|tmux|orca] [--slowest N] [part of a test name]..." >&2; exit 2; }
one_of() { case " $2 " in *" $1 "*) [ -n "$1" ] ;; *) false ;; esac; }
# The older way to say --all-on. It must not come to mean a group: who still uses it would miss the general tests
if [ -n "${TEST_BACKEND:-}" ]; then set -- --all-on "$TEST_BACKEND" "$@"; fi
unset TEST_BACKEND   # some tests run this script again
slowest=0; groups="general $TERMINALS"; all_on=""
while :; do
  case "${1:-}" in
    --slowest) case "${2:-}" in ""|0*|*[!0-9]*) usage ;; esac; slowest="$2" ;;
    --group) one_of "${2:-}" "general $TERMINALS" || usage; groups="$2" ;;
    --all-on) one_of "${2:-}" "$TERMINALS" || usage; all_on="$2" ;;
    --*) usage ;;
    *) break ;;
  esac
  shift 2
done
[ -z "$all_on" ] || [ "$groups" = "general $TERMINALS" ] || usage
collect_tests
stray=$(grep -vE "^((terminal|${TERMINALS// /|})_)?test_" "$TMPDIR/names" | paste -s -d ' ' -)
[ -z "$stray" ] || { echo "the beginning of these names says no group, see the top of this file: $stray" >&2; exit 2; }
general=$(grep '^test_' "$TMPDIR/names" | LC_ALL=C sort)
found="$(grep -c . <<< "$general")-$(cksum <<< "$general" | cut -d ' ' -f 1)"
[ "$found" = "$GENERAL_TESTS" ] || { cat >&2 <<END
The tests whose names begin with test_ are no longer those that GENERAL_TESTS stands for ($GENERAL_TESTS).
Such a test runs on one terminal only. If a new one is about what the terminal is asked or answers, call it
terminal_test_... instead. If not, or if you have removed or renamed one, set GENERAL_TESTS to $found.
END
  exit 2; }
# One line for each run of a test: its name and the terminal
for group in ${all_on:-$groups}; do
  if [ -n "$all_on" ]; then pattern=.
  elif [ "$group" = general ]; then pattern='^test_'
  else pattern="^(terminal|$group)_test_"; fi
  terminal="$group"; [ "$group" != general ] || terminal="$GENERAL_ON"
  grep -E "$pattern" "$TMPDIR/names" | sed "s/\$/ $terminal/"
done > "$TMPDIR/runs"
choose_tests "$@"
[ -z "$all_on" ] || groups="all tests on $all_on"
# Every cargo build and cargo test replaces the debug build, also while it is tested here
before=$(cksum < "$PEFLEET"); code=0
PEFLEET_UNDER_TEST="$PEFLEET" run_tests "$groups" "$slowest" || code=1
[ "$(cksum < "$PEFLEET")" = "$before" ] || { echo "$PEFLEET was built again meanwhile, so this says nothing about either version. Run the tests again" >&2; code=1; }
exit "$code"
