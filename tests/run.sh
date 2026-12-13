#!/usr/bin/env bash
# Automated tests for pefleet. herdr, rex and tmux are replaced by stubs (tests/fake-*), so neither they nor an agent is needed.
#
# Usage: tests/run.sh [--group GROUP | --all-on TERMINAL] [--slowest N] [part of a test name]...
#   Runs the tests whose names contain any of the parts, or all tests, each where its name says:
#     test_*            the group "general": the terminal is only there so that a goal gets on, or there is none.
#                       Once, on the stand-in that GENERAL_ON names. That does not make them tests of this terminal
#     terminal_test_*   the subject is what pefleet asks of the terminal, or what that answers. On every terminal
#     herdr_test_*, rex_test_*, tmux_test_*   only this terminal can do it, or the test needs it. Only there
#   --group GROUP        only what belongs to general, herdr, rex or tmux
#   --all-on TERMINAL    every test there is, on herdr, rex or tmux, for a release. Only a test that needs another
#                        terminal still uses that. TEST_BACKEND=TERMINAL in the environment means the same
#   --slowest N          list the N slowest ones at the end
#   PEFLEET_UNDER_TEST   path of the executable to test (default: target/release/pefleet of this repository)
#   TEST_JOBS            how many tests run at the same time (default: the number of cores)
#   TEST_SLOW_SECS       name the tests that took longer at the end, which is no failure (default: 15)
# Requires bash, jq and git
#
# The tests see pefleet from outside: its commands, its files and its environment. The executable has to
#   - be a single file that can be copied, linked and replaced by a rename
#   - find pipelines/, prompts/ and extensions/ with the content of this repository
#   - stay the process that was started, also for run. A wrapper has to use exec
#   - call the programs named by PEFLEET_HERDR, PEFLEET_REX, PEFLEET_TMUX, PEFLEET_CLAUDE, PEFLEET_PS and PEFLEET_NOTIFY
#     instead of the real ones, and the agent of a worker by its name in PATH
#   - read queue.json again for every decision, and replace it with a rename
#   - share the queue with other versions of pefleet. The lock is the directory queue.json.lock with the PID of
#     its owner in the file pid, and is stale only if that process is dead. The file comes a moment after the
#     directory, so a lock without it is not stale. daemon.pid has the PID of the daemon.
#     Workers of another version go on, so names, labels, tokens and the lines of the declaration are the same too
#   - write the lines of the log, the messages and the reasons for parking with the words that the tests look for.
#     If a failure inside a round does not end the round, the log says "crashed"
set -uo pipefail
unset CDPATH   # with it, cd can print the directory

ROOT=$(cd "$(dirname "$0")/.." && pwd)
# pefleet passes every variable that starts with PEFLEET_ on to checks, so this one must not stay in the environment
PEFLEET="${PEFLEET_UNDER_TEST-$ROOT/target/release/pefleet}"   # an empty path is an error, not the default
[ -n "${PEFLEET_UNDER_TEST+x}" ] || [ -e "$PEFLEET" ] || { echo "there is no $PEFLEET (build it with: cargo build --release)" >&2; exit 2; }
[ -f "$PEFLEET" ] && [ -x "$PEFLEET" ] || { echo "PEFLEET_UNDER_TEST is not an executable file: $PEFLEET" >&2; exit 2; }
PEFLEET="$(cd "$(dirname "$PEFLEET")" && pwd)/$(basename "$PEFLEET")"
unset PEFLEET_UNDER_TEST
TERMINALS="herdr rex tmux"
GENERAL_ON=herdr
# How many tests have a name that begins with test_, and a checksum of these names. A new one in this file changes it,
# and then nothing runs: so nobody forgets to think about which terminals it needs. Two branches that both add one
# get a conflict here.
GENERAL_TESTS=382-3259443123

# --- The environment of each test ---------------------------------------------
# Each test runs in a subshell with a temporary directory of its own as the working directory.
setup() {
  T=$(mktemp -d "${TMPDIR:-/tmp}/pefleet-test.XXXXXX") || exit 1
  T=$(cd "$T" && pwd -P)
  cd "$T" || exit 1
  # Settings from outside, or from a check in which this suite runs, must not count
  # shellcheck disable=SC2086
  unset ${!PEFLEET_@}
  # Nor must the terminal in which this suite runs. pefleet would give its tab another name
  # shellcheck disable=SC2086
  unset ${!HERDR_@} ${!REX_@}
  # git finds no repository above this directory, wherever TMPDIR is. One at its top would be found
  export GIT_CEILING_DIRECTORIES="${T%/*}"
  export STUB="$T/stub" PEFLEET_HOME="$T/.pefleet" PEFLEET_HERDR="$ROOT/tests/fake-herdr" PEFLEET_REX="$ROOT/tests/fake-rex" PEFLEET_CLAUDE="$ROOT/tests/fake-claude"
  export PEFLEET_BACKEND="$TERMINAL" PEFLEET_REX_ENTER_DELAY=0 PEFLEET_REX_READY_SECS=3
  export PEFLEET_TMUX="$ROOT/tests/fake-tmux" PEFLEET_TMUX_ENTER_DELAY=0 PEFLEET_TMUX_READY_SECS=3
  # Under tmux, pefleet also asks Claude Code itself. That must never be the real one
  mkdir "$T/agents"; ln -s "$ROOT/tests/fake-claude" "$T/agents/claude"; export PATH="$T/agents:$PATH"
  unset CLAUDECODE CLAUDE_CONFIG_DIR
  # Every backend reports through the stub, so that no test raises a real desktop notification
  export PEFLEET_NOTIFY="$ROOT/tests/fake-notify"
  export PEFLEET_VERIFY_SECS=1 PEFLEET_IDLE_GRACE_SECS=0 PEFLEET_TICK_SECS=1
  export PEFLEET_MAX_PARALLEL=2 PEFLEET_TIMEOUT_MIN=60 PEFLEET_PARK_HOLDS=1
  # Tests work without worktrees by default. Only the worktree tests turn them on, through setup_repo
  export PEFLEET_WORKTREE=0 PEFLEET_REQUIRE_COMMIT=1
  # By default run ends once no goal can progress on its own, so that a test can wait for it to finish.
  # Staying up while goals wait for a person is the real default. Dedicated tests check it with PEFLEET_WAIT_HUMAN=1
  export PEFLEET_WAIT_HUMAN=0
  # Read only the made-up transcripts a test puts here, never the real ones of the user
  export PEFLEET_TRANSCRIPT_ROOT="$T/projects"
  # The process list also comes only from a table the test writes
  export PEFLEET_PS="$ROOT/tests/fake-ps"
  mkdir -p "$STUB/behavior"
  # Without this, tests that expect nothing but refusals would pass with an executable that can do nothing
  p init >/dev/null && [ -s "$PEFLEET_HOME/queue.json" ] || fail "init does not create a queue, so nothing can be tested"
}

# For the worktree tests: create a git repository $T/repo with one commit and move into it.
# No git config files are read, so that the settings of the user (signing, hooks) cannot interfere.
setup_repo() {
  export PEFLEET_WORKTREE=1
  export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
  export GIT_AUTHOR_NAME=pefleet-test GIT_AUTHOR_EMAIL=test@example.invalid
  export GIT_COMMITTER_NAME=pefleet-test GIT_COMMITTER_EMAIL=test@example.invalid
  mkdir -p "$T/repo/sub" && cd "$T/repo" || exit 1
  git init -q -b main . && echo base > README.txt && echo x > sub/keep.txt
  git add -A && git commit -q -m "initial"
  WT="$T/repo.worktrees"
}

p() { "$PEFLEET" "$@"; }
quiet() { "$@" >/dev/null 2>&1; }
field() { jq -r --arg id "$1" ".goals[] | select(.id == \$id) | $2" "$PEFLEET_HOME/queue.json"; }
status() { field "$1" .status; }
# The current step of a goal as list shows it, such as "2/3 review"
step() { field "$1" '"\((.step // 0) + 1)/\(.steps | length) \(.steps[.step // 0].name)"'; }

behave() { echo "$2" > "$STUB/behavior/pf-$1"; }
calls() { cat "$STUB/calls.log" 2>/dev/null | grep -c -- "$1" || true; }
rex_calls() { cat "$STUB/rex-calls.log" 2>/dev/null | grep -c -- "$1" || true; }
tmux_calls() { cat "$STUB/tmux-calls.log" 2>/dev/null | grep -c -- "$1" || true; }
# Places opened and closed for workers, whatever the backend
opened() { echo $(( $(calls '^workspace create') + $(rex_calls '^new ') + $(tmux_calls '^new-session ') )); }
closed() { echo $(( $(calls '^workspace close') + $(rex_calls '^kill ') + $(tmux_calls '^kill-pane ') )); }

# Write step definitions (a JSON array) to a file and print its path
steps_file() { printf '%s\n' "$1" > "$T/steps.json"; echo "$T/steps.json"; }
# Make a stub worker end a turn with this line. Usage: worker_says <id> <line>
worker_says() {
  local line="$2" file; echo "⏺ $line" >> "$STUB/out/pf-$1"
  for file in "$PEFLEET_HOME/workers/$1"/*/events.jsonl; do   # There are some only under tmux
    [ ! -e "$file" ] || echo "{\"hook_event_name\": \"Stop\", \"last_assistant_message\": \"$line\"}" | "$PEFLEET" worker-event "$file"
  done
}
# Make a stub worker that was left busy declare completion with its current token
finish() { worker_says "$1" "PEFLEET_DONE: $1 $(cat "$STUB/token.pf-$1")"; echo "idle 99" > "$STUB/agents/pf-$1"; }
# Take away every trace of what was sent to the worker of a goal.
forget_requests() {
  local file; : > "$STUB/out/pf-$1"
  for file in "$PEFLEET_HOME/workers/$1"/*/events.jsonl; do
    [ ! -e "$file" ] || { grep -v UserPromptSubmit "$file" > "$T/events"; cat "$T/events" > "$file"; }
  done
}
tokens() { grep -o "\`$1\` and \`[0-9a-f]*\`" "$STUB/out/pf-$1" | sort -u | wc -l | tr -d ' '; }

# Write a made-up transcript for the worker of a goal. Its last record with a timestamp is <seconds> old.
# Usage: transcript <id> <seconds> [file name] [token]
transcript_dir() { echo "$PEFLEET_TRANSCRIPT_ROOT/$(printf '%s' "$(field "$1" '.workdir // .cwd')" | sed 's/[^A-Za-z0-9]/-/g')"; }
transcript() {
  local id="$1" age="$2" name="${3:-session-$1}" tok="${4:-}" dir
  [ -n "$tok" ] || tok=$(field "$id" .token)
  dir=$(transcript_dir "$id"); mkdir -p "$dir"
  # As in real transcripts, bookkeeping records without a timestamp come last
  jq -cn --arg id "$id" --arg tok "$tok" --argjson age "$age" '
    def ts($a): (now - $a | floor | todate | sub("Z$"; ".000Z"));
    {type: "user", timestamp: ts($age + 30), message: {role: "user", content: "request `\($id)` and `\($tok)`"}},
    {type: "assistant", timestamp: ts($age), message: {role: "assistant", content: "working on it"}},
    {type: "last-prompt", sessionId: "fixture"},
    {type: "mode", sessionId: "fixture"}' > "$dir/$name.jsonl"
}
# Write a made-up transcript whose last record is a tool call (as it looks while a long command runs).
# Usage: transcript_tool <id> <seconds> [resolved]   With resolved, the result of the call is recorded too
transcript_tool() {
  local id="$1" age="$2" resolved="${3:-}" dir
  dir=$(transcript_dir "$id"); mkdir -p "$dir"
  jq -cn --arg id "$id" --arg tok "$(field "$id" .token)" --argjson age "$age" --arg r "$resolved" '
    def ts($a): (now - $a | floor | todate | sub("Z$"; ".000Z"));
    {type: "user", timestamp: ts($age + 30), message: {role: "user", content: "request `\($id)` and `\($tok)`"}},
    {type: "assistant", timestamp: ts($age + 20), message: {role: "assistant", content: [{type: "tool_use", id: "toolu_fixture_1", name: "Read", input: {}}]}},
    {type: "user", timestamp: ts($age + 19), message: {role: "user", content: [{type: "tool_result", tool_use_id: "toolu_fixture_1", content: "ok"}]}},
    {type: "assistant", timestamp: ts($age), message: {role: "assistant", content: [{type: "tool_use", id: "toolu_fixture_2", name: "Bash", input: {command: "make slow-check"}}]}},
    (if $r != "" then {type: "user", timestamp: ts($age), message: {role: "user", content: [{type: "tool_result", tool_use_id: "toolu_fixture_2", content: "ok"}]}} else empty end),
    {type: "mode", sessionId: "fixture"}' > "$dir/session-$id.jsonl"
}
# Set up the processes in the pane of a worker. The agent (pid 100) and its helper process (110) are in
# the foreground process group 100.
# Usage: procs <id> <running|none|zombie>
procs() {
  mkdir -p "$STUB/procinfo"; echo 100 > "$STUB/procinfo/$(field "$1" .pane)"
  { echo "  1   0   1 Ss"; echo " 50   1  50 Ss"; echo "100  50 100 S+"; echo "110 100 100 S+"
    case "$2" in
      running) echo "200 100 200 Ss"; echo "201 200 200 S" ;;
      zombie) echo "200 100 200 Z" ;;
    esac
    echo "900   1 900 S"; } > "$STUB/ps"
}

# Move the time of the nudge into the past (as if the worker stayed silent after it)
age_nudge() { jq --arg id "$1" '(.goals[] | select(.id == $id)).nudged_at -= 100000' "$PEFLEET_HOME/queue.json" > "$T/q.tmp" && mv "$T/q.tmp" "$PEFLEET_HOME/queue.json"; }
# Move the time of the request back by 50 minutes, so that the timestamps in the transcript decide and
# not the time since the request. This stays below the default timeout of 60 minutes
age_start() { jq --arg id "$1" '(.goals[] | select(.id == $id)).started_at -= 3000' "$PEFLEET_HOME/queue.json" > "$T/q.tmp" && mv "$T/q.tmp" "$PEFLEET_HOME/queue.json"; }
# Let time pass for a goal: move everything that says since when it is where it is. Usage: let_pass <id> <seconds>
let_pass() {
  jq --arg id "$1" --argjson secs "$2" '(.goals[] | select(.id == $id)) |= (
      (.claimed_at, .step_started_at, .parked_at, .gate_since, .times.since, .times.at, .errands[]?.at, .errands[]?.ended_at | numbers) -= $secs
      | if .errand then .errand.at -= $secs else . end)' "$PEFLEET_HOME/queue.json" > "$T/q.tmp" && mv "$T/q.tmp" "$PEFLEET_HOME/queue.json"
}

# Wait until a condition holds (about 15 seconds at most). Usage: wait_until <command...>
wait_until() { local i=0; until "$@" >/dev/null 2>&1; do i=$((i + 1)); [ "$i" -lt 300 ] || return 1; sleep 0.1; done; }
is_status() { [ "$(status "$1")" = "$2" ]; }
has_field() { [ "$(field "$1" "$2")" != "null" ]; }
prompts_at_least() { [ "$(calls "^agent prompt pf-$1")" -ge "$2" ]; }
# Start the daemon in the background. Its PID goes to RUN_PID. It is stopped even if the test fails.
# Call the executable directly: through the function p, the PID would be that of a subshell and the daemon could not be stopped
start_run() { "$PEFLEET" run >/dev/null 2>&1 & RUN_PID=$!; trap stop_started EXIT; }
# shellcheck disable=SC2086
stop_started() { kill ${RUN_PID:-} ${WAITERS:-} 2>/dev/null; }

fail() { echo "  NG: $*"; exit 1; }
eq() { [ "$1" = "$2" ] || fail "${3:-wrong value}: expected '$1', got '$2'"; }
ok() { "$@" || fail "should succeed: $*"; }
ng() { if "$@"; then fail "should fail: $*"; fi; }
has() { case "$1" in *"$2"*) ;; *) fail "${3:-missing text}: '$2' is not in '$1'" ;; esac; }

# --- Static checks ------------------------------------------------------------
test_no_bare_variable_before_multibyte_char() {
  # When a multibyte character directly follows "$VAR", bash 3.2 takes its first byte as part of the name.
  # Search the scripts for expansions without braces that touch such a character.
  command -v perl >/dev/null || return 0
  local hits
  hits=$(perl -ne 'print "$ARGV:$.\n" if /\$[A-Za-z_][A-Za-z0-9_]*[\x80-\xff]/; close ARGV if eof' \
    "$ROOT"/tests/* "$ROOT"/extensions/*/* "$ROOT"/packaging/*.sh "$ROOT/examples/verdict-adapter.sh")
  eq "" "$hits" "a variable without braces touches a multibyte character"
}

# --- Validating the queue -----------------------------------------------------
test_add_rejects_invalid_goals() {
  quiet p add a "A"
  ng quiet p add a "duplicate ID"
  ng quiet p add b "unknown dependency" --after zzz
  ng quiet p add c "depends on itself" --after c
  ng quiet p add Bad_ID "malformed ID"
  eq 1 "$(jq '.goals | length' "$PEFLEET_HOME/queue.json")" "a rejected goal is not left in the queue"
}

terminal_test_id_length_follows_the_limit_for_agent_names() {
  # Herdr accepts 32 characters, and the name of the agent is pf-<id>
  local max="abcdefghij-abcdefghij-abcdefg"
  ok quiet p add "$max" "A"; ng quiet p add "${max}x" "too long"
  quiet p tick; eq running "$(status "$max")"
}

terminal_test_agent_args_are_per_goal_and_follow_the_setting() {
  export PEFLEET_AGENT_ARGS="--verbose"
  quiet p add a "A" --agent-args "--model opus"; quiet p add b "B"
  quiet p tick
  eq 1 "$(cat "$STUB"/*calls.log | grep -c -- '-- .*--verbose --model opus')"
  eq 2 "$(cat "$STUB"/*calls.log | grep -c -- '-- .*--verbose')" "a goal without its own arguments uses the setting alone"
}

test_goal_can_name_its_branch() {
  setup_repo
  quiet p add a "A" --branch me/feature-a; behave a commit:from-a.txt
  quiet p add b "B" --after a; behave b working
  quiet p tick; quiet p tick
  eq "done" "$(status a)"; ok git rev-parse -q --verify refs/heads/me/feature-a
  eq me/feature-a "$(field b .base_ref)" "a later goal finds the branch by its name"
  ok test -e "$WT/b/from-a.txt"
}

test_branch_names_are_validated() {
  quiet p add a "A" --branch me/one
  ng quiet p add b "B" --branch me/one
  ng quiet p add c "C" --branch "two words"
  ng quiet p add d "D" --branch "-x"
  eq 1 "$(jq '.goals | length' "$PEFLEET_HOME/queue.json")"
}

test_check_detects_dependency_cycle() {
  echo '{"version":1,"goals":[{"id":"a","prompt":"x","after":["b"],"status":"pending"},{"id":"b","prompt":"x","after":["a"],"status":"pending"}]}' \
    > "$PEFLEET_HOME/queue.json"
  ng quiet p check
  ng quiet p tick
}

test_concurrent_adds_are_serialized() {
  local i
  for i in 1 2 3 4 5 6 7 8; do quiet p add "g$i" "G" & done
  wait
  eq 8 "$(jq '.goals | length' "$PEFLEET_HOME/queue.json")" "concurrent adds lose nothing"
}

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

herdr_test_lock_names_its_owner() {
  # The agent is renamed under the lock
  with_agent; on_rename <<< "cp '$PEFLEET_HOME/queue.json.lock/pid' '$T/owner'"; local pid
  "$PEFLEET" adopt x "X" --steps-file "$T/steps.json" --branch feature/x --at impl --worktree "$OLD" --agent searcher >/dev/null 2>&1 & pid=$!
  wait "$pid"; eq 0 "$?"; eq "$pid" "$(cat "$T/owner")"
}

test_queue_is_replaced_and_not_rewritten() {
  # Readers take no lock, so they must never see half a file. The old file stays as it was, under its second name
  local before; before=$(cat "$PEFLEET_HOME/queue.json"); ln "$PEFLEET_HOME/queue.json" "$T/old"
  quiet p add a "A"; eq pending "$(status a)"; eq "$before" "$(cat "$T/old")"
}

test_unknown_keys_in_the_queue_survive() {
  add_gated a; set_queue '.later = {x: [1, null]} | .goals[0].later = {y: null} | .goals[0].steps[0].later = false'
  to_gate a; quiet p reject a "again"; to_gate a; quiet p approve a; quiet p tick; quiet p tick; eq "done" "$(status a)"
  eq '[{"x":[1,null]},{"y":null},false]' "$(jq -c '[.later, .goals[0].later, .goals[0].steps[0].later]' "$PEFLEET_HOME/queue.json")"
}

test_second_daemon_is_refused() {
  other_process; echo "$OTHER" > "$PEFLEET_HOME/daemon.pid"; quiet p add a "A"
  OUT=$(p run 2>&1); RC=$?; answers 1 "already running"; eq pending "$(status a)"; eq "$OTHER" "$(cat "$PEFLEET_HOME/daemon.pid")"
}

# --- Scheduling ---------------------------------------------------------------
test_next_respects_after_and_resources() {
  quiet p add a "A" --resources db
  quiet p add b "B" --resources db
  quiet p add c "C" --after a,b
  quiet p add d "D"
  eq "a d" "$(p next | tr '\n' ' ' | sed 's/ $//')" "b needs what a, which is ahead in line, needs too"
  has "$(p list)" "turn:a"
  quiet p tick
  eq running "$(status a)"; eq pending "$(status b)" "b waits for the same resource"; eq running "$(status d)"
  has "$(p list)" "res:db" "the reason for waiting is shown"
  has "$(p list)" "after:a,after:b"
}

test_resource_released_when_holder_finishes() {
  quiet p add a "A" --resources db
  quiet p add b "B" --resources db
  quiet p add c "C" --after b
  quiet p tick; eq pending "$(status b)"
  quiet p tick; eq "done" "$(status a)"; eq running "$(status b)" "b starts in the same round in which a finishes"
  eq pending "$(status c)"
  quiet p tick; eq "done" "$(status b)"; eq running "$(status c)"
}

test_max_parallel_limits_running_goals() {
  export PEFLEET_MAX_PARALLEL=1
  quiet p add a "A"; quiet p add b "B"
  behave a working
  quiet p tick
  eq running "$(status a)"; eq pending "$(status b)"
}

test_parked_goal_holds_resource_and_blocks_dependents() {
  quiet p add a "A" --resources db
  quiet p add b "B" --resources db
  quiet p add c "C" --after a
  behave a human
  quiet p tick; quiet p tick
  eq park "$(status a)"; eq pending "$(status b)" "a parked goal keeps its resources"; eq pending "$(status c)"
  PEFLEET_PARK_HOLDS=0 quiet p tick
  eq running "$(status b)" "PEFLEET_PARK_HOLDS=0 releases them"
  eq pending "$(status c)" "park does not release goals that come after"
}

# --- Deciding completion ------------------------------------------------------
terminal_test_declaration_without_artifact_is_nudged_once_then_parked() {
  quiet p add a "A" --artifact result.txt
  quiet p tick
  quiet p tick; eq running "$(status a)" "the first time, say what is missing and ask again"
  eq 2 "$(calls '^agent prompt pf-a')"
  quiet p tick; eq park "$(status a)"
  has "$(field a .park_reason)" "missing artifact"
  eq 2 "$(calls '^agent prompt pf-a')" "there is no second follow-up"
}

terminal_test_prompt_echo_is_not_a_declaration() {
  quiet p add a "A"
  behave a silent
  quiet p tick; quiet p tick
  has "$(cat "$STUB/out/pf-a")" "PEFLEET_DONE" "the terminal still shows the text of the prompt"
  eq running "$(status a)" "the text of the prompt is not read as a declaration"
}

terminal_test_need_human_parks() {
  quiet p add a "A"
  behave a human
  quiet p tick; quiet p tick
  eq park "$(status a)"
  has "$(field a .park_reason)" "please choose an approach"
  eq 1 "$(wc -l < "$STUB/notify.log" | tr -d ' ')" "a notification is shown"
}

terminal_test_later_declaration_wins() {
  quiet p add a "A"
  behave a human-done
  quiet p tick; quiet p tick
  eq "done" "$(status a)" "a declaration after asking for a person counts as completion"
}

terminal_test_declaration_wins_over_blocked_status() {
  quiet p add a "A"
  behave a done-blocked
  quiet p tick; quiet p tick
  eq "done" "$(status a)" "with a declaration and the artifacts, the goal is done even if the agent is blocked"
}

terminal_test_stale_declaration_is_ignored_after_continue() {
  quiet p add a "A" --artifact result.txt
  quiet p tick; quiet p tick; quiet p tick
  eq park "$(status a)"
  touch result.txt
  behave a silent
  quiet p continue a "please carry on"
  eq running "$(status a)"
  quiet p tick
  eq running "$(status a)" "a declaration from the previous attempt does not count, even with the artifacts in place"
  behave a "done"
  sleep 1; quiet p tick; quiet p tick
  eq "done" "$(status a)"
}

# --- Handing over to a person -------------------------------------------------
terminal_test_undelivered_prompt_parks_after_two_sends() {
  quiet p add a "A"
  behave a nodeliver
  quiet p tick
  eq park "$(status a)"
  # Under tmux it may have been typed, so once is all
  if [ "$PEFLEET_BACKEND" = tmux ]; then eq 1 "$(calls '^agent prompt pf-a')"; return; fi
  eq 2 "$(calls '^agent prompt pf-a')" "a prompt is sent twice at most"
}

# A goal whose next step cannot begin is parked on purpose. Only the log would show that the round took
# this for a crash. $@: more arguments for add
at_the_next_step() {
  echo "do it" | home_file prompts/later.md; behave a working
  quiet p add a "A" "$@" --steps-file "$(steps_file '[{"name": "plan", "prompt": "P"}, {"name": "impl", "prompt_file": "later.md"}]')"
  quiet p tick; eq running "$(status a)"
}
parked_without_crash() {
  eq park "$(status a)"; eq "2/2 impl" "$(step a)"; has "$(field a .park_reason)" "$1"
  has "$(plog)" "PARK a: $1"; ng grep -q "ERROR\|crash" "$PEFLEET_HOME/pefleet.log"
}

terminal_test_next_step_that_meets_a_dialog_is_no_crash() {
  at_the_next_step; finish a; echo "blocked 99" > "$STUB/agents/pf-a"; quiet p tick
  parked_without_crash "the agent is waiting for an approval or an answer (prompt not sent)"; eq 1 "$(prompts a)"
}

terminal_test_next_step_that_never_arrives_is_no_crash() {
  at_the_next_step; finish a; behave a nodeliver; quiet p tick
  if [ "$PEFLEET_BACKEND" = tmux ]; then
    parked_without_crash "cannot confirm that the prompt arrived (not sent again"; eq 2 "$(prompts a)"; return
  fi
  parked_without_crash "cannot confirm that the prompt arrived (sent twice)"; eq 3 "$(prompts a)"
}

test_next_step_that_cannot_begin_is_no_crash() {
  at_the_next_step; finish a; rm "$PEFLEET_HOME/prompts/later.md"; quiet p tick
  parked_without_crash "cannot build the request: the prompt file does not exist: later.md"; eq 1 "$(prompts a)"
}

test_next_step_without_its_directory_is_no_crash() {
  mkdir "$T/work"; at_the_next_step --cwd "$T/work"; finish a; rmdir "$T/work"; quiet p tick
  parked_without_crash "the working directory does not exist: $T/work"; eq 1 "$(prompts a)"
}

# The worker exits while the round decides about its step, so the next step needs a new one. Standard
# input: what else happens meanwhile
worker_exits_after_its_step() {
  { echo "rm '$STUB/agents/pf-a'"; cat; } | ext leave
  quiet p add a "A" "$@" --steps-file "$(steps_file '[{"name": "plan", "prompt": "P", "checks": ["leave"]}, {"name": "impl", "prompt": "I"}]')"
  quiet p tick; eq running "$(status a)"
}

terminal_test_next_step_without_a_new_worker_is_no_crash() {
  worker_exits_after_its_step < /dev/null; behave a start-blocked; quiet p tick
  parked_without_crash "the agent stopped at a dialog right after it started"; eq 1 "$(prompts a)"
}

terminal_test_next_step_without_a_place_for_its_worker_is_no_crash() {
  local tool; worker_exits_after_its_step < /dev/null
  for tool in herdr rex tmux; do
    printf '#!/usr/bin/env bash\ncase "$1 $*" in workspace*|new*|*new-session*) exit 1 ;; esac\nexec "%s" "$@"\n' "$ROOT/tests/fake-$tool" > "$T/$tool"; chmod +x "$T/$tool"
  done
  PEFLEET_HERDR="$T/herdr" PEFLEET_REX="$T/rex" PEFLEET_TMUX="$T/tmux" quiet p tick
  parked_without_crash "cannot create a "; eq 1 "$(opened)"; eq 1 "$(prompts a)"
}

test_next_step_without_its_worktree_is_no_crash() {
  setup_repo; echo 'git switch -q -c elsewhere' | worker_exits_after_its_step; quiet p tick
  parked_without_crash "the existing worktree is on another branch"; eq 1 "$(prompts a)"
}

test_next_step_whose_setup_fails_is_no_crash() {
  setup_repo; worker_exits_after_its_step --setup 'test ! -e ../fail' < /dev/null
  touch "$WT/fail"; set_queue 'del(.goals[0].setup_run)'; quiet p tick
  parked_without_crash "setup failed (exit code 1"; eq 1 "$(prompts a)"
}

terminal_test_idle_without_declaration_is_nudged_once_then_parked() {
  quiet p add a "A"
  behave a silent
  quiet p tick; quiet p tick
  sleep 1; quiet p tick
  eq running "$(status a)"; eq 2 "$(calls '^agent prompt pf-a')" "only one nudge"
  quiet p tick; sleep 1; quiet p tick
  eq park "$(status a)"; eq 2 "$(calls '^agent prompt pf-a')"
  has "$(field a .park_reason)" "stalled"
}

test_timeout_parks_working_agent() {
  quiet p add a "A" --timeout-min 0
  behave a working
  quiet p tick; sleep 1; quiet p tick
  eq park "$(status a)"
  has "$(field a .park_reason)" "timed out"
}

terminal_test_agent_blocked_at_startup_parks_without_retry() {
  quiet p add a "A"
  behave a start-blocked
  quiet p tick
  eq park "$(status a)"
  eq 1 "$(calls '^agent start pf-a')" "a start that stopped at a dialog is not retried"
  eq 0 "$(calls '^agent prompt pf-a')"
}

terminal_test_agent_start_failure_retries_then_parks() {
  quiet p add a "A"
  behave a start-fail
  quiet p tick
  eq park "$(status a)"
  # Herdr's shell may not be ready yet. Elsewhere the agent is the command of its place, so an exit is final
  if [ "$PEFLEET_BACKEND" = herdr ]; then eq 3 "$(calls '^agent start pf-a')"; else eq 1 "$(calls '^agent start pf-a')"; fi
}

terminal_test_lost_worker_parks() {
  quiet p add a "A"
  behave a working
  quiet p tick
  rm "$STUB/agents/pf-a"
  quiet p tick
  eq park "$(status a)"
}

terminal_test_continue_without_worker_resets_to_pending() {
  quiet p add a "A"
  behave a human
  quiet p tick; quiet p tick
  rm "$STUB/agents/pf-a"
  quiet p continue a
  eq pending "$(status a)"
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

terminal_test_worktree_is_created_per_goal() {
  setup_repo
  quiet p add a "A"; quiet p add b "B"
  behave a working; behave b working
  quiet p tick
  ok test -d "$WT/a"; ok test -d "$WT/b"
  eq "pefleet/a" "$(git -C "$WT/a" symbolic-ref --short HEAD)" "each goal has its own branch"
  eq "$WT/a" "$(cat "$STUB/cwd/pf-a")" "the worker starts inside the worktree"
  eq "$WT/a" "$(field a .worktree)"; eq "pefleet/a" "$(field a .branch)"; eq "$T/repo" "$(field a .repo)"
  eq "$(git rev-parse HEAD)" "$(field a .base_commit)" "the goal starts from HEAD at launch time"
  eq "" "$(git status --porcelain)" "nothing is added to the main checkout"
  has "$(cat "$STUB/out/pf-a")" "pefleet/a" "the prompt names the branch"
}

terminal_test_worktree_keeps_subdirectory_of_cwd() {
  setup_repo
  quiet p add a "A" --cwd "$T/repo/sub" --artifact made.txt
  behave a commit:made.txt
  quiet p tick
  eq "$WT/a/sub" "$(cat "$STUB/cwd/pf-a")" "if cwd is below the top of the repository, the worker starts at the same place in the worktree"
  quiet p tick
  eq "done" "$(status a)" "artifacts are looked up relative to the directory the worker started in"
  ok test -e "$WT/a/sub/made.txt"; ng test -e "$T/repo/sub/made.txt"
}

test_goals_in_separate_worktrees_do_not_collide() {
  setup_repo
  quiet p add a "A"; quiet p add b "B"
  behave a commit:same.txt; behave b commit:same.txt
  quiet p tick; quiet p tick
  eq "done" "$(status a)"; eq "done" "$(status b)" "goals that write the same path do not affect each other"
  ng test -e "$T/repo/same.txt"
}

test_done_requires_committed_worktree() {
  setup_repo
  quiet p add a "A" --artifact out.txt
  behave a make:out.txt
  quiet p tick
  quiet p tick; eq running "$(status a)" "with uncommitted changes, ask once to fix it"
  quiet p tick; eq park "$(status a)"
  has "$(field a .park_reason)" "uncommitted changes"
}

test_uncommitted_worktree_is_accepted_when_not_required() {
  setup_repo
  export PEFLEET_REQUIRE_COMMIT=0
  quiet p add a "A" --artifact out.txt
  behave a make:out.txt
  quiet p tick; quiet p tick
  eq "done" "$(status a)"
}

test_single_after_stacks_on_predecessor_branch() {
  setup_repo
  quiet p add a "A"
  quiet p add b "B" --after a
  behave a commit:from-a.txt; behave b working
  quiet p tick; quiet p tick
  eq running "$(status b)"
  ok test -e "$WT/b/from-a.txt"
  eq "pefleet/a" "$(field b .base_ref)" "with a single entry in after, the goal starts from that branch"
}

test_multiple_after_starts_from_merged_base() {
  setup_repo
  quiet p add a "A"; quiet p add b "B"
  quiet p add c "C" --after a,b
  behave a commit:from-a.txt; behave b commit:from-b.txt; behave c working
  quiet p tick; quiet p tick
  eq running "$(status c)"
  ok test -e "$WT/c/from-a.txt"; ok test -e "$WT/c/from-b.txt"
  eq "pefleet/a + pefleet/b" "$(field c .base_ref)" "what was merged is kept on record"
  eq "$(git -C "$WT/c" rev-parse HEAD)" "$(field c .base_commit)" "the merged commit is recorded as the starting point"
  eq 2 "$(git -C "$WT/c" rev-list --parents -n 1 HEAD | wc -w | tr -d ' ' | awk '{print $1 - 1}')" "the result is a merge commit"
  eq "pefleet/c" "$(git -C "$WT/c" symbolic-ref --short HEAD)" "the merge happens on the goal's own branch"
  eq "$(git rev-parse main)" "$(git -C "$T/repo" rev-parse HEAD)" "the original checkout is left alone"
}

test_merged_base_follows_declared_order() {
  setup_repo
  quiet p add a "A"; quiet p add b "B"; quiet p add x "X"
  quiet p add c "C" --after b,x,a
  behave a commit:from-a.txt; behave b commit:from-b.txt; behave x commit:from-x.txt; behave c working
  export PEFLEET_MAX_PARALLEL=3
  quiet p tick; quiet p tick; quiet p tick
  eq "pefleet/b + pefleet/x + pefleet/a" "$(field c .base_ref)"
  ok test -e "$WT/c/from-x.txt"
}

test_merge_conflict_in_base_parks_without_resolving() {
  setup_repo
  quiet p add a "A"; quiet p add b "B"
  quiet p add c "C" --after a,b
  behave a commit:same.txt; behave b commit:same.txt
  quiet p tick; quiet p tick
  eq park "$(status c)"
  has "$(field c .park_reason)" "cannot combine the starting point"; has "$(field c .park_reason)" "same.txt"; has "$(field c .park_reason)" "pefleet/b"
  eq 0 "$(calls '^agent prompt pf-c')" "the worker is not started"
  ng test -e "$WT/c"
  ng git rev-parse -q --verify refs/heads/pefleet/c
  eq "made by pf-a" "$(git show pefleet/a:same.txt)" "the predecessor's branch does not change"
  eq "" "$(git status --porcelain)" "the original checkout is left alone"
  # Once a person sets a merged branch as base, the goal starts from it
  git branch merged pefleet/a
  jq '(.goals[] | select(.id == "c")).base = "merged"' "$PEFLEET_HOME/queue.json" > "$T/q.tmp" && mv "$T/q.tmp" "$PEFLEET_HOME/queue.json"
  behave c working; quiet p continue c; quiet p tick
  eq running "$(status c)"; eq "merged" "$(field c .base_ref)"
}

test_explicit_base_wins_over_merging() {
  setup_repo
  quiet p add a "A"; quiet p add b "B"
  quiet p add c "C" --after a,b --base main
  behave a commit:from-a.txt; behave b commit:from-b.txt; behave c working
  quiet p tick; quiet p tick
  eq "main" "$(field c .base_ref)"; eq "$(git rev-parse main)" "$(field c .base_commit)"
  ng test -e "$WT/c/from-a.txt"; ng test -e "$WT/c/from-b.txt"
}

test_merging_can_be_disabled() {
  setup_repo
  export PEFLEET_MERGE_AFTER=0
  quiet p add a "A"; quiet p add b "B"
  quiet p add c "C" --after a,b
  behave a commit:from-a.txt; behave b commit:from-b.txt; behave c working
  quiet p tick; quiet p tick
  eq running "$(status c)"
  eq "HEAD" "$(field c .base_ref)" "with merging turned off, start from HEAD instead of picking one of them"
  ng test -e "$WT/c/from-a.txt"
}

test_merged_base_with_stacked_predecessors_needs_no_merge_commit() {
  setup_repo
  quiet p add a "A"; quiet p add b "B" --after a
  quiet p add c "C" --after a,b
  behave a commit:from-a.txt; behave b commit:from-b.txt; behave c working
  quiet p tick; quiet p tick; quiet p tick
  eq running "$(status c)"
  eq "$(git rev-parse pefleet/b)" "$(field c .base_commit)" "if one contains the other, a fast-forward is enough"
  ok test -e "$WT/c/from-a.txt"; ok test -e "$WT/c/from-b.txt"
}

test_merged_base_uses_step_arrival_commit() {
  setup_repo
  quiet p add a "A" --steps-file "$(steps_file '[
    {"name": "design", "prompt": "write a design note"},
    {"name": "review", "type": "gate"},
    {"name": "impl", "prompt": "implement it"}]')"
  quiet p add b "B"
  behave a commit:design.txt; behave b commit:from-b.txt
  quiet p tick; quiet p tick
  behave a commit:impl.txt; quiet p approve a; quiet p tick; quiet p tick
  eq "done" "$(status a)"; eq "done" "$(status b)"
  quiet p add c "C" --after a@review,b; behave c working; quiet p tick
  eq "pefleet/a@review + pefleet/b" "$(field c .base_ref)"
  ok test -e "$WT/c/design.txt"; ok test -e "$WT/c/from-b.txt"
  ng test -e "$WT/c/impl.txt"   # a dependency on a step brings in only the commit at which it was reached
}

test_merged_base_skips_predecessor_without_branch() {
  setup_repo
  quiet p add a "A"; quiet p add x "has no branch"
  quiet p "done" x
  quiet p add c "C" --after x,a
  behave a commit:from-a.txt; behave c working
  quiet p tick; quiet p tick
  eq running "$(status c)"; eq "pefleet/a" "$(field c .base_ref)"
}

# --- Copying untracked files into the worktree --------------------------------
# Put made-up local files that git ignores into the original checkout
local_files() {
  printf '%s\n' '.env.local' 'config/local.json' 'cache/' > .gitignore
  git add .gitignore && git commit -q -m "ignore local files"
  mkdir -p config cache/pkg
  echo "EXAMPLE_FLAG=1" > .env.local; echo '{"example": true}' > config/local.json
  echo fetched > cache/pkg/data.txt; echo note > scratch.txt
}

test_nothing_is_copied_without_explicit_setting() {
  setup_repo; local_files
  quiet p add a "A"; behave a working; quiet p tick
  eq running "$(status a)"
  ng test -e "$WT/a/.env.local"; ng test -e "$WT/a/config/local.json"; ng test -e "$WT/a/cache"
  eq "null" "$(field a .copied)"
}

test_listed_untracked_files_are_copied_into_worktree() {
  setup_repo; local_files
  export PEFLEET_WORKTREE_COPY=".env.local:config/local.json"
  quiet p add a "A"; behave a working; quiet p tick
  eq "EXAMPLE_FLAG=1" "$(cat "$WT/a/.env.local")"
  eq '{"example": true}' "$(cat "$WT/a/config/local.json")"
  ng test -e "$WT/a/cache"   # files that are not listed are not copied
  eq '[".env.local","config/local.json"]' "$(field a '.copied | tostring')" "the queue records what was copied"
  has "$(cat "$PEFLEET_HOME/pefleet.log")" "copied untracked files into the worktree: .env.local, config/local.json"
  ok test -e "$T/repo/.env.local"   # the original file stays (a copy, not a move)
}

test_goal_can_list_its_own_files_to_copy() {
  setup_repo; local_files
  export PEFLEET_WORKTREE_COPY=".env.local"
  quiet p add a "A" --copy cache/ --copy .env.local; behave a working
  quiet p add b "B"; behave b working
  quiet p tick
  eq fetched "$(cat "$WT/a/cache/pkg/data.txt")"   # a directory is copied with its contents
  eq '[".env.local","cache"]' "$(field a '.copied | tostring')" "the setting and the goal's list are combined without duplicates"
  ok test -e "$WT/b/.env.local"; ng test -e "$WT/b/cache"   # the list of a goal applies only to that goal
}

test_copy_from_subdirectory_cwd_uses_repository_root() {
  setup_repo; local_files
  export PEFLEET_WORKTREE_COPY="config/local.json"
  quiet p add a "A" --cwd "$T/repo/sub"; behave a working; quiet p tick
  ok test -e "$WT/a/config/local.json"
}

test_files_git_does_not_ignore_are_not_copied() {
  setup_repo; local_files
  export PEFLEET_WORKTREE_COPY="scratch.txt:README.txt:.env.local"
  quiet p add a "A"; behave a working; quiet p tick
  eq running "$(status a)" "the goal starts even if some files were not copied"
  ng test -e "$WT/a/scratch.txt"   # an untracked file that is not ignored could get committed, so it is not copied
  eq '[".env.local"]' "$(field a '.copied | tostring')"
  eq "scratch.txt,README.txt" "$(field a '.copy_skipped | map(.path) | join(",")')"
  has "$(field a '.copy_skipped[0].reason')" "not ignored by git"
  has "$(cat "$PEFLEET_HOME/pefleet.log")" "untracked file not copied: scratch.txt"
  eq base "$(cat "$WT/a/README.txt")" "a tracked file is not overwritten"
}

test_missing_and_outside_paths_are_not_copied() {
  setup_repo; local_files
  echo outside > "$T/outside.txt"
  export PEFLEET_WORKTREE_COPY="nosuch.local:../outside.txt:$T/outside.txt:.git/config:config/../../outside.txt"
  quiet p add a "A"; behave a working; quiet p tick
  eq running "$(status a)"; eq "[]" "$(field a '.copied | tostring')"
  eq 5 "$(field a '.copy_skipped | length')"
  has "$(field a '.copy_skipped | map(.reason) | join(" ")')" "not in the original checkout"
  has "$(field a '.copy_skipped | map(.reason) | join(" ")')" "outside the repository"
  has "$(field a '.copy_skipped | map(.reason) | join(" ")')" "belongs to git"
  ng test -e "$WT/outside.txt"; ng test -e "$WT/a/outside.txt"
  ng quiet p add b "points outside" --copy ../outside.txt
  ng quiet p add b "absolute path" --copy /etc/hosts
  ng quiet p add b "belongs to git" --copy .git/config
}

test_copied_files_do_not_block_completion_or_cleanup() {
  setup_repo; local_files
  export PEFLEET_WORKTREE_COPY=".env.local:cache"
  quiet p add a "A"; behave a commit:out.txt
  quiet p tick; quiet p tick
  eq "done" "$(status a)" "ignored files do not count as uncommitted changes"
  eq "" "$(git ls-tree -r --name-only pefleet/a | grep -E 'env|cache' || true)" "copied files do not end up in a commit"
  ok quiet p clean
  ng test -e "$WT/a"   # copied files go away with the worktree
  ok test -e "$T/repo/.env.local"
}

test_reused_worktree_is_not_supplied_again() {
  setup_repo; local_files
  export PEFLEET_WORKTREE_COPY=".env.local"
  quiet p add a "A"; behave a human; quiet p tick; quiet p tick
  eq park "$(status a)"
  rm "$WT/a/.env.local"; echo changed > .env.local
  rm "$STUB/agents/pf-a"; behave a working; quiet p continue a; quiet p tick
  eq running "$(status a)"
  ng test -e "$WT/a/.env.local"   # a reused worktree is left alone
}

# --- Worktree setup -----------------------------------------------------------
# Make git ignore deps/, where the setup puts its made-up dependencies
ignore_deps() { printf '%s\n' 'deps/' '.env.local' > .gitignore; git add .gitignore && git commit -q -m "ignore deps"; }
setup_runs() { wc -l < "$T/setup-runs" 2>/dev/null | tr -d ' ' || true; }
plog() { cat "$PEFLEET_HOME/pefleet.log"; }

test_setup_result_is_in_place_before_worker_starts() {
  setup_repo; ignore_deps
  # Whatever the setup prints, it must not break how the working directory is handed on
  # shellcheck disable=SC2016  # expanded inside the setup command
  export PEFLEET_WORKTREE_SETUP='echo "fetching example deps"; mkdir -p deps && echo fetched > deps/lib.txt; pwd > deps/where; ls "$PEFLEET_HOME/../stub/agents" 2>/dev/null | wc -l | tr -d " " > deps/agents-at-setup'
  quiet p add a "A"; behave a commit:out.txt; quiet p tick
  eq fetched "$(cat "$WT/a/deps/lib.txt")" "files made by the setup are where the worker works"
  eq "$WT/a" "$(cat "$WT/a/deps/where")" "the setup runs at the top of the worktree"
  eq "$WT/a" "$(cat "$STUB/cwd/pf-a")"
  eq 0 "$(cat "$WT/a/deps/agents-at-setup")" "the worker has not started yet during the setup"
  eq true "$(field a .setup_run.ok)"; eq config "$(field a .setup_run.from)"; eq 0 "$(field a .setup_run.exit)"
  eq number "$(field a '.setup_run.secs | type')"; eq number "$(field a '.setup_run.at | type')"
  has "$(cat "$(field a .setup_run.log)")" "fetching example deps"
  has "$(plog)" "SETUP a: started"; has "$(plog)" "SETUP a: succeeded"
  quiet p tick
  eq "done" "$(status a)" "ignored files made by the setup do not block completion"
  eq "null" "$(field a .setup_run.dirty)"
}

test_setup_sees_merged_base_and_copied_files() {
  setup_repo; ignore_deps; echo "EXAMPLE_FLAG=1" > .env.local
  quiet p add a "A"; quiet p add b "B"; behave a commit:from-a.txt; behave b commit:from-b.txt
  quiet p tick; quiet p tick
  export PEFLEET_WORKTREE_COPY=".env.local"
  export PEFLEET_WORKTREE_SETUP='mkdir -p deps; ls from-a.txt from-b.txt .env.local > deps/seen 2>&1'
  quiet p add c "C" --after a,b; behave c working; quiet p tick
  eq running "$(status c)"
  eq ".env.local from-a.txt from-b.txt" "$(tr '\n' ' ' < "$WT/c/deps/seen" | sed 's/ $//')" "the setup runs after merging and copying"
}

test_setup_receives_goal_context() {
  setup_repo; ignore_deps
  # shellcheck disable=SC2016  # expanded inside the setup command
  export PEFLEET_WORKTREE_SETUP='mkdir -p deps; echo "$PEFLEET_GOAL_ID|$PEFLEET_GOAL_BRANCH|$PEFLEET_GOAL_WORKTREE|$PEFLEET_GOAL_WORKDIR|$PEFLEET_GOAL_REPO|$PWD" > deps/env'
  quiet p add a "A" --cwd "$T/repo/sub"; behave a working; quiet p tick
  eq "a|pefleet/a|$WT/a|$WT/a/sub|$T/repo|$WT/a" "$(cat "$WT/a/deps/env")"
  eq "$WT/a/sub" "$(cat "$STUB/cwd/pf-a")"
}

test_failed_setup_parks_without_starting_worker() {
  setup_repo
  export PEFLEET_WORKTREE_SETUP='echo "resolving example deps"; echo "example-pkg: not found" >&2; exit 3'
  quiet p add a "A"; quiet p add b "B" --after a; quiet p tick
  eq park "$(status a)"
  eq 0 "$(opened)" "no place for the worker is created either"
  eq 0 "$(calls '^agent start')"; eq 0 "$(calls '^agent prompt')"
  has "$(field a .park_reason)" "setup failed (exit code 3"
  has "$(field a .park_reason)" 'exit 3'                    # the command that failed
  has "$(field a .park_reason)" "example-pkg: not found"    # the important part of the output
  eq false "$(field a .setup_run.ok)"; eq 3 "$(field a .setup_run.exit)"; eq false "$(field a .setup_run.timed_out)"
  has "$(cat "$PEFLEET_HOME/setup/a.log")" "resolving example deps"
  ok test -d "$WT/a"   # the worktree is kept for inspection
  eq pending "$(status b)"
}

test_no_setup_means_nothing_runs() {
  setup_repo
  quiet p add a "A"; behave a commit:out.txt; quiet p tick; quiet p tick
  eq "done" "$(status a)"
  eq "null" "$(field a .setup_run)"
  ng test -e "$PEFLEET_HOME/setup"
  ng grep -q SETUP "$PEFLEET_HOME/pefleet.log"
}

test_goal_setup_takes_precedence_over_config() {
  setup_repo; ignore_deps
  export PEFLEET_WORKTREE_SETUP='mkdir -p deps; echo config > deps/by-config'
  quiet p add a "A" --setup 'mkdir -p deps; echo goal > deps/by-goal'; behave a working
  quiet p add b "B"; behave b working
  quiet p add c "C" --setup ''; behave c working
  export PEFLEET_MAX_PARALLEL=3; quiet p tick
  ok test -e "$WT/a/deps/by-goal"; ng test -e "$WT/a/deps/by-config"   # the goal's setup replaces the setting and is not added to it
  eq goal "$(field a .setup_run.from)"
  ok test -e "$WT/b/deps/by-config"; eq config "$(field b .setup_run.from)"
  eq running "$(status c)"; ng test -e "$WT/c/deps"; eq "null" "$(field c .setup_run)"   # an empty setup means "do not run one for this goal"
}

test_goal_setup_works_without_config() {
  setup_repo; ignore_deps
  quiet p add a "A" --setup 'mkdir -p deps; echo goal > deps/by-goal'; behave a working; quiet p tick
  eq running "$(status a)"; ok test -e "$WT/a/deps/by-goal"
}

test_setup_over_time_limit_is_stopped_and_parked() {
  setup_repo
  export PEFLEET_SETUP_TIMEOUT_SECS=1
  export PEFLEET_WORKTREE_SETUP="echo started; sleep 61 & echo \$! > '$T/child.pid'; sleep 60; echo finished"
  quiet p add a "A"
  local t0; t0=$(date +%s); quiet p tick
  [ $(( $(date +%s) - t0 )) -lt 20 ] || fail "not stopped at the time limit"
  eq park "$(status a)"; eq 0 "$(calls '^agent start')"
  has "$(field a .park_reason)" "exceeded the time limit (1s)"
  eq true "$(field a .setup_run.timed_out)"; eq false "$(field a .setup_run.ok)"
  ng grep -q finished "$PEFLEET_HOME/setup/a.log"
  ng kill -0 "$(cat "$T/child.pid")" 2>/dev/null   # processes the command started in the background are stopped too
}

test_setup_time_limit_can_be_removed() {
  setup_repo; ignore_deps
  export PEFLEET_SETUP_TIMEOUT_SECS=0
  export PEFLEET_WORKTREE_SETUP='mkdir -p deps; sleep 2; echo ok > deps/ok'
  quiet p add a "A"; behave a working; quiet p tick
  eq running "$(status a)"; eq true "$(field a .setup_run.ok)"; eq false "$(field a .setup_run.timed_out)"
}

test_setup_that_ignores_termination_is_killed() {
  setup_repo
  export PEFLEET_SETUP_TIMEOUT_SECS=1
  export PEFLEET_WORKTREE_SETUP="trap '' TERM; echo \$\$ > '$T/setup.pid'; sleep 60; sleep 60"
  quiet p add a "A"
  local t0; t0=$(date +%s); quiet p tick
  [ $(( $(date +%s) - t0 )) -lt 20 ] || fail "the round should go on soon after the limit"
  eq park "$(status a)"; eq true "$(field a .setup_run.timed_out)"
  ng kill -0 "$(cat "$T/setup.pid")" 2>/dev/null
}

test_successful_setup_is_not_repeated_on_reused_worktree() {
  setup_repo; ignore_deps
  export PEFLEET_WORKTREE_SETUP="echo run >> '$T/setup-runs'; mkdir -p deps"
  quiet p add a "A"; behave a human; quiet p tick; quiet p tick
  eq park "$(status a)"; eq 1 "$(setup_runs)"
  rm "$STUB/agents/pf-a"; behave a working; quiet p continue a; quiet p tick
  eq running "$(status a)"
  eq 1 "$(setup_runs)" "a setup that succeeded is not repeated in the same worktree"
  has "$(plog)" "setup has already succeeded"
}

test_failed_setup_runs_again_on_continue() {
  setup_repo; ignore_deps
  export PEFLEET_WORKTREE_SETUP="echo run >> '$T/setup-runs'; test -e '$T/fixed' && mkdir -p deps && echo ok > deps/ok"
  quiet p add a "A"; behave a working; quiet p tick
  eq park "$(status a)"; eq 1 "$(setup_runs)"
  quiet p tick
  eq park "$(status a)"; eq 1 "$(setup_runs)" "a parked goal does not retry on its own"
  : > "$T/fixed"; quiet p continue a; quiet p tick
  eq running "$(status a)"; eq 2 "$(setup_runs)"
  eq true "$(field a .setup_run.ok)"; ok test -e "$WT/a/deps/ok"
  eq "$WT/a" "$(cat "$STUB/cwd/pf-a")"
}

test_setup_runs_again_on_recreated_worktree() {
  setup_repo; ignore_deps
  export PEFLEET_WORKTREE_SETUP="echo run >> '$T/setup-runs'; mkdir -p deps && echo ok > deps/ok"
  quiet p add a "A"; behave a human; quiet p tick; quiet p tick
  eq park "$(status a)"
  rm "$STUB/agents/pf-a"; git worktree remove --force "$WT/a"
  behave a working; quiet p continue a; quiet p tick
  eq running "$(status a)"
  eq 2 "$(setup_runs)" "a new worktree has none of the earlier results, so the setup runs again"
  ok test -e "$WT/a/deps/ok"
}

test_setup_is_not_run_without_worktree() {
  export PEFLEET_WORKTREE_SETUP="echo run >> '$T/setup-runs'"
  quiet p add a "A"; behave a working; quiet p tick
  eq running "$(status a)"
  eq "" "$(setup_runs)" "without worktrees, the command does not run in the user's working directory"
}

test_setup_leaving_unignored_changes_is_reported() {
  setup_repo
  export PEFLEET_WORKTREE_SETUP='echo generated > generated.txt; echo changed >> README.txt'
  quiet p add a "A"; behave a working; quiet p tick
  eq running "$(status a)" "the goal is not stopped"
  has "$(field a '.setup_run.dirty | join(" ")')" "generated.txt"
  has "$(field a '.setup_run.dirty | join(" ")')" "README.txt"
  has "$(plog)" "the worktree has changes that git does not ignore"
}

test_setup_must_be_a_string() {
  jq '.goals += [{id: "a", prompt: "A", status: "pending", setup: ["make", "deps"]}]' "$PEFLEET_HOME/queue.json" > "$T/q.tmp" && mv "$T/q.tmp" "$PEFLEET_HOME/queue.json"
  has "$(p check 2>&1 || true)" "setup must be a string"
}

test_explicit_base_takes_precedence() {
  setup_repo
  git branch release HEAD
  echo later > later.txt && git add -A && git commit -q -m "later"
  quiet p add a "A"
  quiet p add b "B" --after a --base release
  behave a commit:from-a.txt; behave b working
  quiet p tick; quiet p tick
  eq "release" "$(field b .base_ref)"
  ng test -e "$WT/b/later.txt"; ng test -e "$WT/b/from-a.txt"
}

# Give $T/repo a remote whose main is one commit ahead of what the repository knows
setup_remote() {
  setup_repo
  git clone -q --bare "$T/repo" "$T/remote.git"
  git remote add origin "$T/remote.git" && git fetch -q origin
  git clone -q "$T/remote.git" "$T/other"
  ( cd "$T/other" && echo new > from-remote.txt && git add from-remote.txt && git commit -q -m "newer" && git push -q origin main )
}

test_remote_base_is_fetched_before_the_goal_starts() {
  setup_remote
  export PEFLEET_BASE=origin/main
  quiet p add a "A"; behave a working; quiet p tick
  eq running "$(status a)"; ok test -e "$WT/a/from-remote.txt"
  eq origin/main "$(field a .base_ref)"
  eq "$(git -C "$T/remote.git" rev-parse main)" "$(field a .base_commit)"
}

test_unreachable_remote_falls_back_to_the_last_known_commit() {
  setup_remote
  git remote set-url origin "$T/gone.git"
  quiet p add a "A" --base origin/main; behave a working; quiet p tick
  eq running "$(status a)"; ng test -e "$WT/a/from-remote.txt"
  has "$(plog)" "WARN a: cannot fetch origin/main"
}

test_default_base_yields_to_after_and_to_the_goal() {
  setup_repo
  git branch other && export PEFLEET_BASE=other
  quiet p add a "A"; behave a commit:from-a.txt
  quiet p add b "B" --after a; behave b working
  quiet p add c "C" --base main; behave c working
  quiet p tick; quiet p tick
  eq other "$(field a .base_ref)"; eq pefleet/a "$(field b .base_ref)"; eq main "$(field c .base_ref)"
}

test_unresolvable_base_parks() {
  setup_repo
  quiet p add a "A" --base no-such-ref
  quiet p tick
  eq park "$(status a)"; ng test -e "$WT/a"
  eq 0 "$(opened)" "without a worktree the worker does not start either"
}

test_non_git_directory_parks_when_worktree_enabled() {
  export PEFLEET_WORKTREE=1
  quiet p add a "A"
  quiet p tick
  eq park "$(status a)"
  has "$(field a .park_reason)" "not a git repository"
  eq 0 "$(opened)"
}

test_occupied_worktree_path_parks() {
  setup_repo
  mkdir -p "$WT/a" && echo other > "$WT/a/file"
  quiet p add a "A"
  quiet p tick
  eq park "$(status a)"
  eq other "$(cat "$WT/a/file")" "what is already there is left alone"
}

test_worktree_root_is_configurable() {
  setup_repo
  export PEFLEET_WORKTREE_ROOT="$T/elsewhere" PEFLEET_BRANCH_PREFIX="goal/"
  quiet p add a "A"
  behave a working
  quiet p tick
  eq "$T/elsewhere/a" "$(field a .worktree)"; eq "goal/a" "$(field a .branch)"
}

test_goal_keeps_its_worktree_when_the_root_changes() {
  setup_repo; quiet p add a "A"; behave a working; quiet p tick
  rm -f "${STUB:?}/agents/pf-a"; quiet p tick; eq park "$(status a)"
  export PEFLEET_WORKTREE_ROOT="$T/elsewhere"; quiet p continue a; quiet p tick
  eq running "$(status a)"; eq "$WT/a" "$(field a .worktree)"; eq "$WT/a" "$(cat "$STUB/cwd/pf-a")"
}

test_relaunch_reuses_worktree_and_keeps_work() {
  setup_repo
  quiet p add a "A"
  behave a make:half-done.txt
  quiet p tick; quiet p tick; quiet p tick
  eq park "$(status a)"
  rm "$STUB/agents/pf-a"
  quiet p reset a
  behave a working
  quiet p tick
  eq running "$(status a)"
  ok test -e "$WT/a/half-done.txt"
  eq 1 "$(git worktree list | grep -c "$WT/a")" "the worktree is not created again"
}

test_clean_keeps_worktree_with_uncommitted_changes() {
  setup_repo
  quiet p add a "A"
  behave a make:left.txt
  quiet p tick; quiet p tick; quiet p tick
  quiet p "done" a
  ng quiet p clean a
  ok test -e "$WT/a/left.txt"
  eq "$WT/a" "$(field a .worktree)"
}

test_clean_keeps_commits_that_are_on_no_branch() {
  setup_repo; quiet p add a "A"; behave a commit:from-a.txt; quiet p tick; quiet p tick; eq "done" "$(status a)"
  git -C "$WT/a" switch -q --detach; git -C "$WT/a" commit -q --allow-empty -m "on no branch"
  has "$(p clean a 2>&1)" "a: worktree kept (its HEAD is detached at $(git -C "$WT/a" rev-parse --short=7 HEAD)"
  ok test -e "$WT/a/from-a.txt"; eq "$WT/a" "$(field a .worktree)"; ok has_field a .workdir; eq 0 "$(closed)"
  git -C "$WT/a" branch saved; ok quiet p clean a
  ng test -e "$WT/a"; eq null "$(field a .worktree)"; eq 1 "$(closed)"
}

# What a crash leaves after git has removed the worktree
test_clean_finishes_a_removal_that_was_cut_off() {
  setup_repo; quiet p add a "A"; behave a commit:from-a.txt; quiet p tick; quiet p tick; eq "done" "$(status a)"
  set_queue '.goals[0] |= (.cleaning = .workdir | del(.workdir))'; git worktree remove "$WT/a"
  has "$(p clean 2>&1)" "CLEAN a: removed the worktree $WT/a"
  eq null "$(field a .worktree)"; eq null "$(field a .cleaning)"; ok has_field a .cleaned_at; eq 1 "$(closed)"
  ok quiet git rev-parse --verify refs/heads/pefleet/a
}

test_rm_keeps_worktree_and_branch() {
  setup_repo
  quiet p add a "A"
  behave a commit:from-a.txt
  quiet p tick; quiet p tick
  has "$(p rm a)" "are kept"
  ok test -d "$WT/a"
}

# --- Steps --------------------------------------------------------------------
terminal_test_steps_run_in_order() {
  quiet p add a "build the search feature" --steps-file "$(steps_file '[
    {"name": "design", "prompt": "write a design note"},
    {"name": "impl", "prompt": "implement it"},
    {"name": "docs", "prompt": "write the usage guide"}]')"
  quiet p tick
  eq running "$(status a)"; eq "1/3 design" "$(step a)"
  has "$(cat "$STUB/out/pf-a")" "build the search feature" "the request for a step includes the prompt of the whole goal"
  has "$(cat "$STUB/out/pf-a")" "write a design note"
  has "$(cat "$STUB/out/pf-a")" "1/3 design"
  quiet p tick
  eq running "$(status a)" "the next step is given in the same round in which a step completes"
  eq "2/3 impl" "$(step a)"
  has "$(p list)" "2/3 impl" "the list shows the current step"
  quiet p tick; eq "3/3 docs" "$(step a)"
  quiet p tick; eq "done" "$(status a)"
  eq 3 "$(calls '^agent prompt pf-a')"
  eq 1 "$(calls '^agent start pf-a')" "all steps use the same worker"
  eq 3 "$(tokens a)" "every step has a new token"
}

test_goal_without_steps_shows_no_step() {
  quiet p add a "A"
  quiet p tick
  eq "null" "$(field a .step)"
  eq "running -" "$(p list | awk 'NR == 2 { print $2, $3 }')"
  ng grep -qi "this step" "$STUB/out/pf-a"
}

test_step_definition_is_validated() {
  ng quiet p add a "A" --steps-file "$(steps_file '[]')"
  ng quiet p add a "A" --steps-file "$(steps_file '[{"name": "x", "prompt": "p"}, {"name": "x", "prompt": "q"}]')"
  ng quiet p add a "A" --steps-file "$(steps_file '[{"name": "Bad Name", "prompt": "p"}]')"
  ng quiet p add a "A" --steps-file "$(steps_file '[{"name": "x"}]')"
  ng quiet p add a "A" --steps-file "$(steps_file '[{"name": "x", "prompt": "p", "type": "robot"}]')"
  ng quiet p add a "A" --steps-file "$T/no-such-file.json"
  eq 0 "$(jq '.goals | length' "$PEFLEET_HOME/queue.json")"
}

test_step_artifact_gates_progress() {
  quiet p add a "A" --steps-file "$(steps_file '[
    {"name": "design", "prompt": "design", "done_when": {"artifacts": ["design.md"]}},
    {"name": "impl", "prompt": "implement", "done_when": {"artifacts": ["impl.txt"]}}]')"
  behave a make:design.md
  quiet p tick; quiet p tick
  eq "2/2 impl" "$(step a)" "once the artifacts of a step exist, the goal moves on"
  has "$(cat "$STUB/out/pf-a")" "impl.txt" "the request lists only the artifacts of the current step"
  quiet p tick; eq running "$(status a)" "the goal is not done, because the artifact of the second step is missing"
  quiet p tick; eq park "$(status a)"
  eq "2/2 impl" "$(step a)" "a parked goal stays at the step where it stopped"
}

test_each_step_requires_commit_in_worktree() {
  setup_repo
  quiet p add a "A" --steps-file "$(steps_file '[
    {"name": "design", "prompt": "design"}, {"name": "impl", "prompt": "implement"}]')"
  behave a commit:design.md
  quiet p tick
  behave a make:impl.txt
  quiet p tick
  eq "2/2 impl" "$(step a)"
  quiet p tick; quiet p tick
  eq park "$(status a)"
  has "$(field a .park_reason)" "uncommitted changes"
  eq 1 "$(git worktree list | grep -c "$WT/a")" "all steps use the same worktree"
}

# The last request a stub worker received
last_request() { tac_ "$STUB/out/pf-$1" | sed '/^❯ /q' | tac_ /dev/stdin; }
tac_() { awk '{ l[NR] = $0 } END { for (i = NR; i > 0; i--) print l[i] }' "$1"; }

test_only_a_step_with_push_may_push() {
  setup_repo
  quiet p add a "A" --steps-file "$(steps_file '[{"name": "impl", "prompt": "I"}, {"name": "pr", "prompt": "P", "push": true}]')"
  behave a commit:one.txt; quiet p tick
  has "$(last_request a)" "Do not push."
  behave a working; quiet p tick
  has "$(last_request a)" "push only what this step asks for"
  case "$(last_request a)" in *"Do not push."*) fail "the step may push" ;; esac
}

test_a_step_can_end_on_another_branch_if_allowed() {
  setup_repo
  quiet p add a "A" --steps-file "$(steps_file '[{"name": "split", "prompt": "S", "any_branch": true}, {"name": "fix", "prompt": "F"}]')"
  behave a branch:part-1; quiet p tick
  has "$(last_request a)" "may create and switch to other branches"
  behave a "done"; quiet p tick
  eq "2/2 fix" "$(step a)"
  has "$(last_request a)" "Do not switch branches."
  has "$(last_request a)" "on part-1 now, so switch back to pefleet/a first"
  quiet p tick
  has "$(last_request a)" "not on the branch of the goal" "the next step is back to the rule"
}

test_a_detached_head_is_never_complete() {
  setup_repo
  quiet p add a "A" --steps-file "$(steps_file '[{"name": "split", "prompt": "S", "any_branch": true}]')"
  behave a "done"; quiet p tick
  git -C "$WT/a" checkout -q --detach; quiet p tick
  eq running "$(status a)"; has "$(last_request a)" "detached"
}

test_lost_worker_resumes_on_another_branch_if_allowed() {
  setup_repo
  quiet p add a "A" --steps-file "$(steps_file '[{"name": "split", "prompt": "S", "any_branch": true}, {"name": "fix", "prompt": "F"}]')"
  behave a human; quiet p tick; git -C "$WT/a" switch -q -c part-1; quiet p tick
  eq park "$(status a)"; rm "$STUB/agents/pf-a"
  behave a working; quiet p continue a; quiet p tick
  eq running "$(status a)" "the worktree is reused as it is"
}

test_branch_name_without_a_worktree_is_not_mentioned() {
  quiet p add a "A" --branch me/feature; quiet p tick
  case "$(last_request a)" in *"git worktree"*|*me/feature*) fail "there is no worktree" ;; esac
  quiet p tick; eq "done" "$(status a)"
}

test_step_permissions_must_be_booleans() {
  ng quiet p add a "A" --steps-file "$(steps_file '[{"name": "x", "prompt": "p", "push": "yes"}]')"
  ng quiet p add a "A" --steps-file "$(steps_file '[{"name": "x", "prompt": "p", "any_branch": 1}]')"
}

test_step_timeout_overrides_goal_timeout() {
  quiet p add a "A" --timeout-min 60 --steps-file "$(steps_file '[
    {"name": "design", "prompt": "design", "timeout_min": 0}, {"name": "impl", "prompt": "implement"}]')"
  behave a working
  quiet p tick; sleep 1; quiet p tick
  eq park "$(status a)"
  has "$(field a .park_reason)" "timed out"
}

test_reset_returns_to_first_step() {
  quiet p add a "A" --steps-file "$(steps_file '[
    {"name": "design", "prompt": "design"}, {"name": "impl", "prompt": "implement"}]')"
  quiet p tick; behave a human; quiet p tick; quiet p tick
  eq park "$(status a)"
  quiet p reset a
  eq pending "$(status a)"; eq "1/2 design" "$(step a)"
}

test_step_resource_is_held_only_during_the_step() {
  quiet p add a "A" --steps-file "$(steps_file '[
    {"name": "migrate", "prompt": "migrate", "resources": ["db"]},
    {"name": "docs", "prompt": "document"}]')"
  quiet p add b "B" --resources db
  quiet p tick
  eq running "$(status a)"; eq pending "$(status b)" "resources of a step are exclusive too"
  has "$(p list)" "res:db"
  behave a working
  quiet p tick
  eq "2/2 docs" "$(step a)"; eq running "$(status b)" "the resource is released after the step"
}

test_step_waits_for_resource_held_by_another_goal() {
  quiet p add a "A" --resources shared --steps-file "$(steps_file '[
    {"name": "design", "prompt": "design"},
    {"name": "migrate", "prompt": "migrate", "resources": ["db"]}]')"
  quiet p add b "B" --resources db
  export PEFLEET_MAX_PARALLEL=3
  behave b working
  quiet p tick; quiet p tick
  eq waiting "$(status a)" "wait until the resource of the next step is free"
  eq "2/2 migrate" "$(step a)"
  has "$(p list)" "res:db"
  eq 1 "$(calls '^agent prompt pf-a')" "nothing is requested while waiting"
  quiet p add c "C" --resources shared
  behave c working
  quiet p tick
  eq pending "$(status c)" "a new goal does not take what a goal ahead in line needs"; has "$(p list)" "turn:a"
  finish b; quiet p tick
  eq "done" "$(status b)"; eq running "$(status a)" "resume once all resources are free"
  eq 2 "$(tokens a)" "resuming issues a new token as well"
  quiet p tick; eq "done" "$(status a)"; eq running "$(status c)"
}

test_waiting_goal_resumes_before_pending_goal() {
  export PEFLEET_MAX_PARALLEL=2
  quiet p add a "A" --steps-file "$(steps_file '[
    {"name": "design", "prompt": "design"},
    {"name": "migrate", "prompt": "migrate", "resources": ["db"]}]')"
  quiet p add b "B" --resources db
  behave b working
  quiet p tick; quiet p tick
  eq waiting "$(status a)"
  quiet p add c "C" --resources db
  finish b; quiet p tick
  eq "done" "$(status b)"; eq running "$(status a)" "a goal under way resumes before a goal that has not started"
  eq pending "$(status c)"
}

test_waiting_goal_respects_max_parallel() {
  export PEFLEET_MAX_PARALLEL=1
  quiet p add a "A" --steps-file "$(steps_file '[
    {"name": "design", "prompt": "design"}, {"name": "impl", "prompt": "implement"}]')"
  jq '.goals[0].status = "waiting" | .goals[0].step = 1' "$PEFLEET_HOME/queue.json" > q.tmp && mv q.tmp "$PEFLEET_HOME/queue.json"
  quiet p add b "B"
  behave a working
  quiet p tick
  eq running "$(status a)"; eq pending "$(status b)"
}

test_dependents_wait_for_all_steps() {
  quiet p add a "A" --steps-file "$(steps_file '[
    {"name": "design", "prompt": "design"}, {"name": "impl", "prompt": "implement"}]')"
  quiet p add b "B" --after a
  quiet p tick; quiet p tick
  eq pending "$(status b)" "after is not released by a step along the way"
  quiet p tick
  eq "done" "$(status a)"; eq running "$(status b)"
}

# --- Prompt files and rules -----------------------------------------------------
home_file() { mkdir -p "$(dirname "$PEFLEET_HOME/$1")" && cat > "$PEFLEET_HOME/$1"; }

test_prompt_file_is_read_when_the_step_starts() {
  setup_repo
  echo "old text" | home_file prompts/impl.md
  quiet p add a "The goal" --steps-file "$(steps_file '[{"name": "impl", "prompt_file": "impl.md"}]')"
  echo 'Work on {{id}} in {{branch}} from {{base}}. Notes go to {{state}}. Keep {{other}}.' | home_file prompts/impl.md
  behave a working; quiet p tick
  has "$(last_request a)" "The goal"
  has "$(last_request a)" "Work on a in pefleet/a from $(git rev-parse main). Notes go to $PEFLEET_HOME/goals/a. Keep {{other}}."
  ok test -d "$PEFLEET_HOME/goals/a"
}

test_rules_are_added_to_every_step_and_to_the_named_one() {
  echo "Rule for all, goal {{id}}" | home_file rules/all.md
  echo "Rule for review" | home_file rules/review.md
  quiet p add a "A" --steps-file "$(steps_file '[{"name": "impl", "prompt": "I {{id}}"}, {"name": "review", "prompt": "R"}]')"
  quiet p tick
  has "$(last_request a)" "Rule for all, goal a"; has "$(last_request a)" "I {{id}}" "text in the queue is sent as it is"
  case "$(last_request a)" in *"Rule for review"*) fail "a rule for another step" ;; esac
  behave a working; quiet p tick
  has "$(last_request a)" "Rule for all, goal a"; has "$(last_request a)" "Rule for review"
}

test_missing_prompt_file_is_refused_at_add_and_parks_later() {
  local s; s=$(steps_file '[{"name": "impl", "prompt_file": "own.md"}]')
  ng quiet p add a "A" --steps-file "$s"
  eq 0 "$(jq '.goals | length' "$PEFLEET_HOME/queue.json")"
  echo text | home_file prompts/own.md
  quiet p add a "A" --steps-file "$s"; ok quiet p check
  rm "$PEFLEET_HOME/prompts/own.md"; ng quiet p check
  quiet p tick
  eq park "$(status a)"; has "$(field a .park_reason)" "own.md"; eq 0 "$(calls '^agent prompt')"
}

test_prompt_file_is_validated() {
  echo text | home_file prompts/x.md
  ng quiet p add a "A" --steps-file "$(steps_file '[{"name": "x", "prompt": "p", "prompt_file": "x.md"}]')"
  ng quiet p add a "A" --steps-file "$(steps_file '[{"name": "x", "prompt_file": "../prompts/x.md"}]')"
}

test_rm_forgets_the_files_of_the_goal() {
  echo "{{state}}" | home_file rules/all.md
  quiet p add a "A"; quiet p tick; quiet p tick
  ok test -d "$PEFLEET_HOME/goals/a"; quiet p rm a; ng test -e "$PEFLEET_HOME/goals/a"
}

test_daemon_finds_shipped_files_through_links() {
  # A prompt that comes with pefleet, and an executable started through two links
  local text; text=$(grep -v '{{' "$ROOT/prompts/design.md" | tail -1); ng test -z "$text"
  mkdir "$T/opt" "$T/bin"; ln -s "$PEFLEET" "$T/opt/current"; ln -s ../opt/current "$T/bin/pefleet"; PEFLEET="$T/bin/pefleet"
  quiet p add a "A" --steps-file "$(steps_file '[{"name": "impl", "prompt_file": "design.md"}]')"
  quiet p run
  eq "done" "$(status a)"; has "$(cat "$STUB/out/pf-a")" "$text"
}

# --- Pipelines ------------------------------------------------------------------
test_pipeline_is_copied_into_the_goal() {
  echo '[{"name": "design", "prompt": "D"}, {"name": "check", "type": "gate"}]' | home_file pipelines/night.json
  quiet p add a "A" --pipeline night
  echo '[{"name": "other", "prompt": "O"}]' | home_file pipelines/night.json
  eq "design check" "$(field a '.steps | map(.name) | join(" ")')" "later edits do not change goals already added"
}

test_unknown_or_broken_pipeline_is_refused() {
  has "$(p add a "A" --pipeline nope 2>&1)" "no such pipeline: nope"
  has "$(p add a "A" --pipeline ../queue 2>&1)" "malformed pipeline name"
  echo '[{"name": "x"' | home_file pipelines/broken.json
  has "$(p add a "A" --pipeline broken 2>&1)" "cannot read the pipeline"
  echo '[{"name": "x", "prompt": "p"}]' | home_file pipelines/fine.json
  has "$(p add a "A" --pipeline fine --steps-file "$(steps_file '[{"name": "y", "prompt": "q"}]')" 2>&1)" "use either"
  eq 0 "$(jq '.goals | length' "$PEFLEET_HOME/queue.json")"
}

# --- Checks -----------------------------------------------------------------------
# Write an extension into PEFLEET_HOME. Its script comes from standard input
ext() { { echo '#!/usr/bin/env bash'; cat; } | home_file "extensions/$1"; chmod +x "$PEFLEET_HOME/extensions/$1"; }
checked() { steps_file "[{\"name\": \"impl\", \"prompt\": \"I\", \"checks\": $1}]"; }
# The check passes once fixed.txt exists
ext_wants_file() { echo 'test -e fixed.txt || { echo "please create fixed.txt"; exit 10; }' | ext team/file; }

test_declaration_from_before_the_check_does_not_count_again() {
  ext_wants_file; quiet p add a "A" --steps-file "$(checked '["team/file"]')"
  quiet p tick; behave a silent; quiet p tick
  quiet p tick; sleep 1; quiet p tick   # idle without a transcript: the first round starts the clock
  ng test "$(field a .parked_by)" = check
  has "$(plog)" "NUDGE a" "the worker has to declare completion again"
}

test_check_that_fails_again_parks_and_accept_runs_it() {
  ext_wants_file; quiet p add a "A" --steps-file "$(checked '["team/file"]')"
  quiet p tick; quiet p tick; quiet p tick
  eq park "$(status a)"; has "$(field a .park_reason)" "team/file"; has "$(field a .park_reason)" "please create fixed.txt"
  quiet p tick; eq "null" "$(field a .done_ready_at)" "a goal parked by a check is not announced as ready"
  ng quiet p accept a; eq park "$(status a)"
  touch fixed.txt; ok quiet p accept a; eq "done" "$(status a)"
}

test_continue_gives_a_check_another_try() {
  ext_wants_file; quiet p add a "A" --steps-file "$(checked '["team/file"]')"
  quiet p tick; quiet p tick; quiet p tick; eq park "$(status a)"
  quiet p continue a; quiet p tick
  eq running "$(status a)" "the reason is sent once more"
}

test_warning_lets_the_goal_pass_and_is_shown_at_the_gate() {
  ext_wants_file
  quiet p add a "A" --steps-file "$(steps_file '[{"name": "impl", "prompt": "I", "checks": [{"run": "team/file", "on_fail": "warn"}]}, {"name": "look", "type": "gate"}]')"
  quiet p tick; quiet p tick; quiet p tick
  eq gate "$(status a)"; eq "please create fixed.txt" "$(field a '.warnings[0].text')"
  has "$(p list)" "warnings from team/file"
  quiet p reject a "again"; quiet p tick
  eq 0 "$(field a '.warnings | length')" "a new attempt starts without warnings"
}

test_warning_is_recorded_once_while_another_check_waits() {
  ext_wants_file; echo 'exit 30' | ext later
  quiet p add a "A" --steps-file "$(checked '[{"run": "team/file", "on_fail": "warn"}, "later"]')"
  local i; for i in 1 2 3 4; do quiet p tick; done
  eq running "$(status a)"; eq 1 "$(field a '.warnings | length')"
}

test_long_message_is_shortened_for_the_person() {
  echo 'for i in 1 2 3 4 5 6 7 8 9 10; do printf "%0100d\n" "$i"; done; exit 20' | ext long
  quiet p add a "A" --steps-file "$(checked '["long"]')"; quiet p tick; quiet p tick
  [ "$(field a '.park_reason | length')" -lt 400 ] || fail "too long for a notification"
  eq 10 "$(wc -l < "$PEFLEET_HOME/extension-logs/a.long.out" | tr -d ' ')"
}

test_every_check_has_its_own_try_and_all_run_again_after_a_fix() {
  ext_wants_file
  echo 'echo run >> "$PEFLEET_GOAL_STATE/second"; test -e fixed.txt && test -e more.txt || { echo "please create more.txt"; exit 10; }' | ext second
  quiet p add a "A" --steps-file "$(checked '["team/file", "second"]')"
  quiet p tick; behave a make:fixed.txt; quiet p tick; ng test -e "$PEFLEET_HOME/goals/a/second"
  behave a make:more.txt; quiet p tick; has "$(last_request a)" "please create more.txt"
  quiet p tick; eq "done" "$(status a)"
}

test_check_can_ask_for_a_person_or_for_time() {
  echo 'echo "the numbers look odd"; exit 20' | ext person
  echo 'echo run >> "$PEFLEET_GOAL_STATE/runs"; echo "service is down"; exit 30' | ext later
  quiet p add a "A" --steps-file "$(checked '["person"]')"; quiet p add b "B" --steps-file "$(checked '["later"]')"
  quiet p tick; quiet p tick
  eq park "$(status a)"; has "$(field a .park_reason)" "the numbers look odd"
  eq running "$(status b)"; eq 1 "$(calls '^agent prompt pf-b')" "nothing is sent to the worker"
  local i; for i in 2 3 4 5 6 7 8 9 10; do eq running "$(status b)"; quiet p tick; done
  eq park "$(status b)"; has "$(field b .park_reason)" "service is down"
  eq 10 "$(wc -l < "$PEFLEET_HOME/goals/b/runs" | tr -d ' ')"
}

test_broken_check_goes_to_a_person_not_to_the_worker() {
  echo 'echo "half a message"; no_such_command; exit 1' | ext crash
  echo 'exit 10' | ext mute
  echo 'exit 0' | home_file extensions/plain
  quiet p add a "A" --steps-file "$(checked '["crash"]')"; quiet p add b "B" --steps-file "$(checked '["mute"]')"
  quiet p tick; quiet p tick
  eq park "$(status a)"; has "$(field a .park_reason)" "no_such_command"; eq 1 "$(calls '^agent prompt pf-a')"
  eq park "$(status b)"; has "$(field b .park_reason)" "without saying what"; eq 1 "$(calls '^agent prompt pf-b')"
  quiet p add c "C" --steps-file "$(checked '["plain"]')"; quiet p tick; quiet p tick
  eq park "$(status c)" "a file that is not executable does not pass"
}

test_slow_check_is_stopped_and_tried_again() {
  export PEFLEET_EXTENSION_TIMEOUT_SECS=1
  echo 'sleep 60' | ext slow
  quiet p add a "A" --steps-file "$(checked '["slow"]')"; quiet p tick
  local t0; t0=$(date +%s); quiet p tick
  [ $(( $(date +%s) - t0 )) -lt 20 ] || fail "not stopped at the time limit"
  eq running "$(status a)"; eq 1 "$(field a '.check_state.slow.waits')"
}

test_check_receives_context_and_settings() {
  setup_repo
  cat > "$PEFLEET_HOME/pefleet.conf" <<< 'PEFLEET_EXAMPLE_NAME="from conf"'
  echo 'echo "$PWD|$PEFLEET_GOAL_ID|$PEFLEET_GOAL_BRANCH|$PEFLEET_GOAL_WORKTREE|$PEFLEET_GOAL_REPO|$PEFLEET_GOAL_BASE|$PEFLEET_STEP|$PEFLEET_STEP_ATTEMPT|$PEFLEET_GOAL_STATE|$PEFLEET_EXAMPLE_NAME|${PEFLEET_SNAPSHOT:-}" > "$PEFLEET_GOAL_STATE/env"
echo "$PEFLEET_STEP_STARTED_AT" > "$PEFLEET_GOAL_STATE/started"' | ext context
  quiet p add a "A" --steps-file "$(steps_file '[{"name": "impl", "prompt": "I", "checks": ["context"]}, {"name": "look", "type": "gate"}]')"
  quiet p tick; quiet p tick
  local s="$PEFLEET_HOME/goals/a"
  eq "$WT/a|a|pefleet/a|$WT/a|$T/repo|$(git rev-parse main)|impl|1|$s|from conf|" "$(cat "$s/env")"
  [ "$(cat "$s/started")" -gt 1000000000 ] || fail "the start of the step is missing"
  quiet p reject a "again"; quiet p tick; quiet p tick
  has "$(cat "$s/env")" "|impl|2|" "the attempt is counted"
}

test_own_extension_replaces_the_shipped_one() {
  # The shipped check asks for a person if there is no transcript
  quiet p add a "A" --steps-file "$(checked '["review/ran"]')"; quiet p tick; quiet p tick
  has "$(field a .park_reason)" "there is no transcript"
  echo 'exit 0' | ext review/ran; ok quiet p accept a
}

test_checks_are_validated() {
  echo 'exit 0' | ext fine
  ok quiet p add z "Z" --steps-file "$(checked '["fine"]')"
  local bad
  for bad in '"fine"' '[1]' '["../fine"]' '["missing"]' '[{"on_fail": "warn"}]' '[{"run": "fine", "on_fail": "ignore"}]'; do
    ng quiet p add a "A" --steps-file "$(checked "$bad")"
  done
  ng quiet p add a "A" --steps-file "$(steps_file '[{"name": "x", "prompt": "p"}, {"name": "g", "type": "gate", "checks": ["fine"]}]')"
  eq 1 "$(jq '.goals | length' "$PEFLEET_HOME/queue.json")"
}

# --- Gates and rejections -----------------------------------------------------
# Add a goal with three steps: design, review (gate), implementation
add_gated() { # add_gated <id> [more arguments for add...]
  local id="$1"; shift
  quiet p add "$id" "build the search feature" "$@" --steps-file "$(steps_file '[
    {"name": "design", "prompt": "write a design note"},
    {"name": "review", "type": "gate", "note": "check the design"},
    {"name": "impl", "prompt": "implement it"}]')"
}

test_run_exits_while_goal_is_at_gate() {
  add_gated a
  quiet p add b "B" --after a
  ok quiet p run
  eq gate "$(status a)"; eq pending "$(status b)" "a goal at a gate does not release the goals after it"
}

test_run_stays_at_gate_and_picks_up_approve() {
  export PEFLEET_WAIT_HUMAN=1
  add_gated a
  quiet p add b "B" --after a
  start_run
  ok wait_until is_status a gate
  sleep 2; ok kill -0 "$RUN_PID"
  eq gate "$(status a)" "the daemon keeps running while a goal waits at a gate"
  has "$(cat "$PEFLEET_HOME/pefleet.log")" "RUN waiting"; has "$(cat "$PEFLEET_HOME/pefleet.log")" "Stop with: PEFLEET_HOME=$PEFLEET_HOME pefleet stop"
  eq 1 "$(grep -c 'RUN waiting' "$PEFLEET_HOME/pefleet.log")" "the start of the wait is logged only once"
  quiet p approve a
  ok wait_until is_status b "done"
  eq "done" "$(status a)" "the next round picks up an approval without restarting the daemon"
  wait "$RUN_PID"; eq 0 "$?" "the daemon ends by itself when everything is done"
  ng test -e "$PEFLEET_HOME/daemon.pid"
}

test_running_daemon_picks_up_reject() {
  export PEFLEET_WAIT_HUMAN=1
  add_gated a
  start_run
  ok wait_until is_status a gate
  quiet p reject a "go with plan B"
  ok wait_until prompts_at_least a 2
  ok wait_until is_status a gate
  has "$(cat "$STUB/out/pf-a")" "go with plan B" "the next round of the daemon passes on the feedback"
  quiet p approve a
  ok wait_until is_status a "done"
  wait "$RUN_PID"; eq 0 "$?"
}

test_running_daemon_picks_up_continue() {
  export PEFLEET_WAIT_HUMAN=1
  quiet p add a "A"; behave a human
  start_run
  ok wait_until is_status a park
  behave a "done"; quiet p continue a
  ok wait_until is_status a "done"
  wait "$RUN_PID"; eq 0 "$?"
}

test_approve_proceeds_to_next_step() {
  add_gated a
  quiet p tick; quiet p tick
  quiet p approve a
  eq waiting "$(status a)"; eq "3/3 impl" "$(step a)"
  quiet p tick
  eq running "$(status a)"
  has "$(cat "$STUB/out/pf-a")" "implement it"
  quiet p tick; eq "done" "$(status a)"
  eq "review" "$(field a '.approvals[0].gate')" "the approval is kept on record"
}

test_approve_at_final_gate_completes_goal() {
  quiet p add a "A" --steps-file "$(steps_file '[
    {"name": "impl", "prompt": "implement"}, {"name": "accept", "type": "gate"}]')"
  quiet p tick; quiet p tick
  eq gate "$(status a)"
  quiet p approve a
  eq "done" "$(status a)"
}

test_approve_and_reject_require_stopped_goal() {
  add_gated a
  behave a working
  quiet p tick
  ng quiet p approve a
  ng quiet p reject a "do it again"
  eq running "$(status a)"
  ng quiet p approve no-such-goal
}

test_gate_must_not_be_first_step() {
  ng quiet p add a "A" --steps-file "$(steps_file '[
    {"name": "ok", "type": "gate"}, {"name": "impl", "prompt": "implement"}]')"
}

test_gate_releases_resources_by_default() {
  add_gated a --resources db
  quiet p add b "B" --resources db
  behave b working
  quiet p tick
  eq pending "$(status b)"
  quiet p tick
  eq gate "$(status a)"; eq running "$(status b)" "a goal at a gate releases its resources"
  quiet p approve a
  quiet p tick
  eq waiting "$(status a)" "even after approval, the goal does not resume until the resource is free"
  has "$(p list)" "res:db"
  finish b; quiet p tick
  eq running "$(status a)"
}

test_gate_with_hold_keeps_resources() {
  quiet p add a "A" --resources shared --steps-file "$(steps_file '[
    {"name": "migrate", "prompt": "migrate", "resources": ["db"]},
    {"name": "review", "type": "gate", "hold": true},
    {"name": "docs", "prompt": "document"}]')"
  quiet p add b "B" --resources db
  quiet p add c "C" --resources shared
  quiet p tick; quiet p tick
  eq gate "$(status a)"
  eq pending "$(status b)" "a gate with hold keeps the resources of the preceding work step"
  eq pending "$(status c)" "it also keeps the resources of the goal"
  has "$(p list)" "holding resources"
  quiet p reject a "fix the order of the migration"
  quiet p tick
  eq running "$(status a)"; eq "1/3 migrate" "$(step a)"
  eq pending "$(status b)" "after a rejection the goal resumes with the same resources"
}

test_gate_with_hold_takes_nothing_from_another_goal() {
  quiet p add a "A" --steps-file "$(steps_file '[
    {"name": "migrate", "prompt": "migrate", "resources": ["db"]},
    {"name": "review", "type": "gate"},
    {"name": "try", "type": "gate", "hold": true},
    {"name": "docs", "prompt": "document", "resources": ["db"]}]')"
  quiet p add b "B" --steps-file "$(steps_file '[
    {"name": "one", "prompt": "1", "resources": ["db"]}, {"name": "two", "prompt": "2", "resources": ["db"]}]')"
  behave b working
  quiet p tick; quiet p tick
  eq gate "$(status a)"; eq running "$(status b)" "the first gate has released the resource"
  quiet p approve a
  eq "3/4 try" "$(step a)"; has "$(p list)" "without its resources"; has "$(plog)" "another goal has db"
  finish b; behave b working; quiet p tick
  eq "2/2 two" "$(step b)"; eq running "$(status b)" "the other goal keeps the resource for its next step"
  quiet p approve a; quiet p tick
  eq waiting "$(status a)" "after the approval, the goal waits for the resource"
  finish b; quiet p tick; quiet p tick
  eq "done" "$(status b)"; eq "4/4 docs" "$(step a)"; ng test "$(status a)" = waiting
}

# Put b (first in the queue, waiting for db) next to a (which has db and is at a gate with hold)
hold_contest() { # hold_contest <last step of a, as JSON>
  local def='[{"name": "migrate", "prompt": "migrate", "resources": ["db"]}, {"name": "review", "type": "gate", "hold": true}, '"$1]"
  quiet p add b "B" --steps-file "$(steps_file '[{"name": "one", "prompt": "1"}, {"name": "two", "prompt": "2", "resources": ["db"]}]')"
  quiet p add a "A" --steps-file "$(steps_file "$def")"
  behave b working
  quiet p tick; quiet p tick
  eq gate "$(status a)"
  finish b; quiet p tick
  eq waiting "$(status b)" "b waits for the resource that a holds at its gate"
  behave a working; behave b working
}

test_hold_survives_rejection_until_the_goal_resumes() {
  hold_contest '{"name": "docs", "prompt": "document"}'
  quiet p reject a "fix it"
  eq b "$(p list | grep 'res:db' | cut -d' ' -f1)" "only b waits for the resource, a has it reserved"
  quiet p tick
  eq running "$(status a)" "a resumes with the resource it held"
  eq waiting "$(status b)" "a goal earlier in the queue does not take it in between"
  eq null "$(field a .reserved)" "the reservation ends when the goal resumes"
}

test_hold_survives_approval_if_the_next_step_needs_it() {
  hold_contest '{"name": "apply", "prompt": "apply", "resources": ["db"]}'
  verdict v1 "$(verdict_for a approve)"
  quiet p tick
  eq "3/3 apply" "$(step a)"
  eq running "$(status a)"; eq waiting "$(status b)"
}

test_hold_is_released_by_approval_if_the_next_step_does_not_need_it() {
  hold_contest '{"name": "docs", "prompt": "document"}'
  quiet p approve a
  quiet p tick
  eq running "$(status a)"; eq running "$(status b)" "the next step of a does not use the resource"
}

test_hold_is_released_if_the_next_step_also_needs_a_taken_resource() {
  # Holding one resource while waiting for another could end in a deadlock
  export PEFLEET_MAX_PARALLEL=3
  quiet p add c "C" --resources api; behave c human
  hold_contest '{"name": "apply", "prompt": "apply", "resources": ["db", "api"]}'
  eq park "$(status c)" "a parked goal keeps its resource"
  quiet p approve a
  quiet p tick
  eq waiting "$(status a)"; eq running "$(status b)" "a lets go of everything while it waits"
}

test_parked_goal_keeps_resources_across_rejection() {
  quiet p add b "B" --steps-file "$(steps_file '[{"name": "one", "prompt": "1"}, {"name": "two", "prompt": "2", "resources": ["db"]}]')"
  quiet p add a "A" --resources db --steps-file "$(steps_file '[{"name": "one", "prompt": "1"}, {"name": "two", "prompt": "2"}]')"
  behave b working; quiet p tick
  behave a human; quiet p tick; quiet p tick
  eq park "$(status a)"; finish b; quiet p tick; eq waiting "$(status b)"
  behave a working
  quiet p reject a "start over" --to one; quiet p tick
  eq running "$(status a)"; eq waiting "$(status b)"
}

# Run a command that frees resources. It has to succeed. What it printed goes to OUT
frees() { OUT=$(p "$@" 2>&1 >/dev/null); RC=$?; answers 0; }
# How many warnings about a busy worker the log has
busy_warnings() { grep -c 'WARN .* resources are free now' "$PEFLEET_HOME/pefleet.log"; }
# A goal with resources of its own and of its second step, parked there while its worker is busy
parked_and_busy() { # parked_and_busy <id>
  quiet p add "$1" "A" --resources "$1-all" --steps-file "$(steps_file '[
    {"name": "one", "prompt": "1"}, {"name": "two", "prompt": "2", "resources": ["'"$1"'-two"]}]')"
  quiet p tick; behave "$1" human; quiet p tick; quiet p tick
  eq park "$(status "$1")"; eq "2/2 two" "$(step "$1")"; echo "working 50" > "$STUB/agents/pf-$1"
}

terminal_test_done_and_reset_warn_about_a_busy_worker() {
  local id command
  for id in a b; do quiet p add "$id" "A" --resources "r$id,s$id"; behave "$id" working; done; quiet p tick
  for command in "done a" "reset b"; do
    id=${command#* }
    # shellcheck disable=SC2086
    frees $command
    has "$OUT" "WARN $id: its worker pf-$id is still working, but these resources are free now: r$id,s$id. Stop the worker"
    has "$(cat "$PEFLEET_HOME/pefleet.log")" "$OUT" "the log has the same"
  done
  eq "done" "$(status a)"; eq pending "$(status b)"; eq 2 "$(busy_warnings)"
  frees reset a; eq 2 "$(busy_warnings)" "it holds nothing any more, although its worker is still busy"
}

test_reject_warns_about_the_resources_that_a_busy_worker_loses() {
  parked_and_busy a; frees reject a "start over" --to one
  has "$OUT" "worker pf-a is still working, but these resources are free now: a-two. Stop" "the goal keeps its own"
  parked_and_busy b; frees reject b "again" --to two; eq 1 "$(busy_warnings)" "the same step needs the same resources"
}

terminal_test_only_a_worker_that_may_go_on_is_warned_about() {
  local id
  export PEFLEET_MAX_PARALLEL=4
  for id in dialog idle finished gone; do quiet p add "$id" "A" --resources "$id"; behave "$id" working; done; quiet p tick
  echo "blocked 50" > "$STUB/agents/pf-dialog"; echo "idle 50" > "$STUB/agents/pf-idle"
  echo "done 50" > "$STUB/agents/pf-finished"; rm "${STUB:?}/agents/pf-gone"
  for id in idle finished gone dialog; do eq running "$(status "$id")"; frees "done" "$id"; eq "done" "$(status "$id")"; done
  has "$OUT" "worker pf-dialog is blocked, maybe at a dialog, and may still go on, but these resources are free now: dialog."
  eq 1 "$(busy_warnings)" "the others do not work any more"
}

test_a_goal_beyond_its_last_step_can_still_be_marked() {
  # The steps before the current one are not looked through, because a damaged goal can have any number there
  quiet p add a "A" --resources db; behave a working; quiet p tick
  set_queue '.goals[0] += {status: "done", errand: {key: "k"}}'; cp "$PEFLEET_HOME/queue.json" "$T/queue"
  frees "done" a; eq null "$(field a .errand)"; has "$OUT" "free now: db." "the errand of a done goal held it"
  cp "$T/queue" "$PEFLEET_HOME/queue.json"; set_queue '.goals[0].step = 1000'
  frees "done" a; eq null "$(field a .errand)"; eq 1 "$(busy_warnings)"
}

terminal_test_a_terminal_that_does_not_answer_prevents_nothing() {
  local how began
  quiet p add a "A" --resources db; behave a working; quiet p tick
  for how in "exit 1" "touch '$T/asked'; exec sleep 20"; do
    printf '#!/usr/bin/env bash\n%s\n' "$how" > "$T/terminal"; chmod +x "$T/terminal"
    set_queue '.goals[0].status = "running"'; began=$SECONDS
    PEFLEET_HERDR="$T/terminal" PEFLEET_REX="$T/terminal" PEFLEET_TMUX="$T/terminal" frees "done" a
    eq "done" "$(status a)"; eq 0 "$(busy_warnings)"; eq "" "$(grep -v 'MARK a' <<< "$OUT")" "nothing else is said"
    [ $((SECONDS - began)) -lt 10 ] || fail "the command waits for the terminal"
  done
  ok test -e "$T/asked"
  set_queue '.goals[0].status = "running"'; frees "done" a; eq 1 "$(busy_warnings)" "with an answer there is a warning"
}

test_continue_refuses_while_another_goal_has_the_resource() {
  export PEFLEET_PARK_HOLDS=0
  quiet p add a "A" --resources db
  quiet p add b "B" --resources db
  behave a human; behave b working
  quiet p tick; quiet p tick
  eq park "$(status a)"; eq running "$(status b)" "the parked goal has released the resource"
  ng quiet p continue a
  has "$(p continue a 2>&1)" "db"
  eq park "$(status a)" "nothing changes"; eq 1 "$(calls '^agent prompt pf-a')" "nothing is sent to the worker"
  finish b; quiet p tick
  eq "done" "$(status b)"
  behave a working
  ok quiet p continue a
  eq running "$(status a)"
}

test_every_gate_notifies_even_right_after_an_approval() {
  quiet p add a "A" --steps-file "$(steps_file '[
    {"name": "one", "prompt": "1"}, {"name": "g1", "type": "gate"}, {"name": "g2", "type": "gate", "note": "second look"},
    {"name": "g3", "type": "gate", "note": "third look"}]')"
  quiet p tick; quiet p tick
  eq 1 "$(wc -l < "$STUB/notify.log" | tr -d ' ')"
  quiet p approve a
  eq 2 "$(wc -l < "$STUB/notify.log" | tr -d ' ')" "an approval by command leads to the next gate"
  eq 1 "$(calls "^notification show .*second look")"
  verdict v1 "$(verdict_for a approve)"; quiet p tick
  eq 3 "$(wc -l < "$STUB/notify.log" | tr -d ' ')" "so does a verdict from outside"
  eq 1 "$(calls "^notification show .*third look")"
}

terminal_test_reject_rewinds_with_feedback_and_new_token() {
  add_gated a
  quiet p tick; quiet p tick
  quiet p reject a "include tags in the search"
  eq waiting "$(status a)"; eq "1/3 design" "$(step a)"
  eq "include tags in the search" "$(field a '.feedback[0].text')" "the feedback is saved in the queue"
  eq "design" "$(field a '.feedback[0].step')"; eq "review" "$(field a '.feedback[0].from')"
  eq "null" "$(field a '.feedback[0].delivered_at')"
  has "$(p list)" "has feedback to address"
  quiet p tick
  eq running "$(status a)"
  has "$(cat "$STUB/out/pf-a")" "include tags in the search" "the request includes the feedback when work resumes"
  ng test "$(field a '.feedback[0].delivered_at')" = "null"
  eq 2 "$(tokens a)" "a new token is issued"
  eq 1 "$(calls '^agent start pf-a')" "the same worker continues"
  quiet p tick
  eq gate "$(status a)" "after the rework the goal stops at the gate again"
}

test_stale_declaration_is_ignored_after_reject() {
  add_gated a
  quiet p tick; quiet p tick
  behave a silent
  quiet p reject a "fix it"
  quiet p tick; quiet p tick
  eq running "$(status a)" "a declaration from before the rejection does not complete the rework"
  eq "1/3 design" "$(step a)"
}

test_feedback_is_delivered_once() {
  add_gated a
  quiet p tick; quiet p tick
  quiet p reject a "first feedback"
  quiet p tick; quiet p tick
  eq gate "$(status a)"
  quiet p reject a "second feedback"
  : > "$STUB/out/pf-a"
  quiet p tick
  has "$(cat "$STUB/out/pf-a")" "second feedback"
  ng grep -q "first feedback" "$STUB/out/pf-a"
  eq 2 "$(field a '.feedback | length')" "delivered feedback stays as history"
}

test_reject_reads_feedback_from_stdin() {
  add_gated a
  quiet p tick; quiet p tick
  printf 'line one\nline two\n' | quiet p reject a -
  has "$(field a '.feedback[0].text')" "line two"
  ng quiet p reject a ""
}

test_reject_targets_nearest_or_named_work_step() {
  local def='[
    {"name": "design", "prompt": "design"},
    {"name": "impl", "prompt": "implement"},
    {"name": "accept", "type": "gate"}]'
  quiet p add a "A" --steps-file "$(steps_file "$def")"
  quiet p add b "B" --steps-file "$(steps_file "$def")"
  quiet p tick; quiet p tick; quiet p tick
  eq gate "$(status a)"; eq gate "$(status b)"
  quiet p reject a "fix the implementation"
  eq "2/3 impl" "$(step a)" "by default the goal goes back to the preceding work step"
  quiet p reject b "start over from the design" --to design
  eq "1/3 design" "$(step b)"
  quiet p tick; quiet p tick
  eq "2/3 impl" "$(step b)" "from there the later steps run again in order"
}

test_reject_refuses_invalid_target() {
  add_gated a
  quiet p tick; quiet p tick
  ng quiet p reject a "x" --to impl
  ng quiet p reject a "x" --to review
  ng quiet p reject a "x" --to nowhere
  eq gate "$(status a)"; eq "null" "$(field a .feedback)" "a refused rejection writes nothing"
}

test_reject_from_park_rewinds_to_previous_work_step() {
  add_gated a
  quiet p tick; quiet p tick; quiet p approve a
  behave a human
  quiet p tick; quiet p tick
  eq park "$(status a)"; eq "3/3 impl" "$(step a)"
  behave a "done"
  quiet p reject a "the design was based on a wrong assumption"
  eq waiting "$(status a)"; eq "1/3 design" "$(step a)"
  quiet p tick; quiet p tick
  eq gate "$(status a)"
}

test_reject_from_first_step_is_refused() {
  quiet p add a "A"
  behave a human
  quiet p tick; quiet p tick
  eq park "$(status a)"
  ng quiet p reject a "do it again"
  eq park "$(status a)"
}

terminal_test_continue_sends_step_and_feedback_that_never_arrived() {
  add_gated a
  quiet p tick; quiet p tick
  quiet p reject a "include tags in the search"
  # The worker got stuck at an unrelated dialog before the request with the feedback was sent
  echo "blocked 50" > "$STUB/agents/pf-a"
  quiet p tick
  eq park "$(status a)"; eq "null" "$(field a '.feedback[0].delivered_at')" "feedback that did not arrive stays undelivered"
  echo "idle 51" > "$STUB/agents/pf-a"; : > "$STUB/out/pf-a"
  quiet p continue a
  eq running "$(status a)"
  has "$(cat "$STUB/out/pf-a")" "include tags in the search" "the feedback is passed on when the goal resumes"
  has "$(cat "$STUB/out/pf-a")" "write a design note" "the request for the step that never arrived is sent again"
  ng test "$(field a '.feedback[0].delivered_at')" = "null"
  quiet p tick; eq gate "$(status a)"
}

test_continue_without_worker_restarts_the_same_step() {
  add_gated a
  quiet p tick; quiet p tick; quiet p approve a
  behave a human
  quiet p tick; quiet p tick
  eq park "$(status a)"
  rm "$STUB/agents/pf-a"; behave a working
  quiet p continue a
  eq waiting "$(status a)"; eq "3/3 impl" "$(step a)" "the goal keeps its step even if the worker is lost"
  quiet p tick
  eq running "$(status a)"; eq 2 "$(calls '^agent start pf-a')"
  has "$(cat "$STUB/out/pf-a")" "build the search feature" "the new worker gets the prompt of the whole goal too"
}

test_rewind_keeps_worktree_contents() {
  setup_repo
  add_gated a
  behave a commit:design.md
  quiet p tick; quiet p tick
  eq gate "$(status a)"
  behave a commit:design-v2.md
  quiet p reject a "fix the chapter structure"
  quiet p tick
  ok test -e "$WT/a/design.md"; ok test -e "$WT/a/design-v2.md"
  eq 3 "$(git -C "$WT/a" rev-list --count HEAD)" "going back does not rewind the history, new commits go on top"
}

# --- The daemon ---------------------------------------------------------------
test_run_exits_when_nothing_can_progress() {
  quiet p add a "A" --resources x
  quiet p add b "B" --resources x --after a
  quiet p add c "C"
  quiet p add d "D" --after c
  behave c human
  ok quiet p run
  eq "done" "$(status a)"; eq "done" "$(status b)"; eq park "$(status c)"; eq pending "$(status d)"
  ng test -e "$PEFLEET_HOME/daemon.pid"
}

terminal_test_run_survives_an_update() {
  # Replace the executable under a running daemon, which must not notice
  local real="$PEFLEET"; cp "$PEFLEET" "$T/installed"; PEFLEET="$T/installed"
  quiet p add a "A"; quiet p add b "B" --after a
  start_run; ok wait_until test -e "$PEFLEET_HOME/daemon.pid"
  # Only the hooks of a worker in tmux call the new one. Every version answers them
  # shellcheck disable=SC2016  # expanded by the script
  printf '#!/bin/sh\n[ "$1" != worker-event ] || exec "%s" "$@"\nexit 99\n' "$real" > "$T/new"
  chmod +x "$T/new"; mv "$T/new" "$T/installed"
  ng is_status b "done"; ng quiet p list
  wait "$RUN_PID"; eq 0 "$?" "exit code of the daemon"
  eq "done" "$(status b)"
}

test_interrupted_launch_is_parked_on_next_run() {
  quiet p add a "A"
  jq '.goals[0].status = "launching"' "$PEFLEET_HOME/queue.json" > q.tmp && mv q.tmp "$PEFLEET_HOME/queue.json"
  quiet p run
  eq park "$(status a)"
  eq 0 "$(calls '^agent prompt')" "nothing is sent to a goal that may already have its prompt"
}

# --- Detecting a stall from the transcript ------------------------------------
# The default environment has PEFLEET_IDLE_GRACE_SECS=0 and no transcript. These tests set the thresholds themselves.
test_recent_transcript_is_not_a_stall() {
  export PEFLEET_IDLE_GRACE_SECS=60
  quiet p add a "A"; behave a silent
  quiet p tick; age_start a
  transcript a 5
  quiet p tick; quiet p tick
  eq running "$(status a)"; eq 1 "$(calls '^agent prompt pf-a')" "no nudge while the transcript is recent"
  eq 0 "$(field a '.nudges // 0')"
  has "$(field a .transcript)" "session-a.jsonl" "the queue records the path of the transcript"
}

test_old_transcript_is_nudged_once_then_parked() {
  export PEFLEET_IDLE_GRACE_SECS=60
  quiet p add a "A"; behave a silent
  quiet p tick; age_start a
  transcript a 300
  quiet p tick
  eq running "$(status a)"; eq 2 "$(calls '^agent prompt pf-a')" "only one nudge"
  quiet p tick
  eq running "$(status a)" "right after a nudge, time counts from the nudge"
  age_nudge a; quiet p tick
  eq park "$(status a)"; eq 2 "$(calls '^agent prompt pf-a')" "there is no second nudge"
  has "$(field a .park_reason)" "stalled"; has "$(field a .park_reason)" "the transcript has been silent for 5m"
}

test_request_time_bounds_quiet_time() {
  # Right after a request there is no stall, however old the records before it are
  export PEFLEET_IDLE_GRACE_SECS=60
  quiet p add a "A"; behave a silent
  quiet p tick
  transcript a 300
  quiet p tick; quiet p tick
  eq running "$(status a)"; eq 1 "$(calls '^agent prompt pf-a')"
}

test_missing_transcript_falls_back_to_idle_count() {
  quiet p add a "A"; behave a silent
  quiet p tick; quiet p tick
  eq "null" "$(field a .transcript)"
  [ "$(field a '.idle_since // 0')" -gt 0 ] || fail "the start of the idle time should be recorded"
  sleep 1; quiet p tick
  eq 2 "$(calls '^agent prompt pf-a')" "the simpler check sends a nudge"
  has "$(tail -3 "$PEFLEET_HOME/pefleet.log")" "no transcript"
}

test_transcript_can_be_disabled() {
  export PEFLEET_TRANSCRIPT=0 PEFLEET_IDLE_GRACE_SECS=60
  quiet p add a "A"; behave a silent
  quiet p tick; age_start a
  transcript a 300
  quiet p tick; quiet p tick
  eq 1 "$(calls '^agent prompt pf-a')" "the transcript is not read, and the grace period of the simpler check applies"
  eq "null" "$(field a .transcript)"
}

test_transcript_of_another_session_is_not_used() {
  # The transcript of another session in the same directory (with another token) is never used, old or new
  export PEFLEET_IDLE_GRACE_SECS=60
  quiet p add a "A"; behave a silent
  quiet p tick; age_start a
  transcript a 300 other-session 0000ffff
  quiet p tick; quiet p tick
  eq 1 "$(calls '^agent prompt pf-a')"; eq "null" "$(field a .transcript)"
}

test_transcript_of_previous_attempt_is_not_used() {
  export PEFLEET_IDLE_GRACE_SECS=60
  quiet p add a "A"; behave a human
  quiet p tick; transcript a 300; quiet p tick
  eq park "$(status a)"
  behave a silent; quiet p continue a
  age_start a; quiet p tick; quiet p tick
  eq 2 "$(calls '^agent prompt pf-a')" "a transcript that has only the token of the previous attempt does not count"
  transcript a 300; quiet p tick
  eq 3 "$(calls '^agent prompt pf-a')" "once the current token appears in the transcript, it counts"
}

test_file_mtime_is_not_used() {
  export PEFLEET_IDLE_GRACE_SECS=60
  quiet p add a "A"; behave a silent
  quiet p add b "B"; behave b silent
  quiet p tick; age_start a; age_start b
  # a: the records are old, but the file was just modified -> a stall
  transcript a 300; echo '{"type":"mode","sessionId":"fixture"}' >> "$(transcript_dir a)/session-a.jsonl"
  # b: the records are recent, but the file was modified long ago -> not a stall
  transcript b 5; touch -t 202001010000 "$(transcript_dir b)/session-b.jsonl"
  quiet p tick
  eq 2 "$(calls '^agent prompt pf-a')" "old records are a stall even if the file was just modified"
  eq 1 "$(calls '^agent prompt pf-b')" "recent records are not a stall even if the file was modified long ago"
}

test_unreadable_transcript_lines_are_skipped() {
  export PEFLEET_IDLE_GRACE_SECS=60 PEFLEET_TRANSCRIPT_TAIL=3
  quiet p add a "A"; behave a silent
  quiet p tick; age_start a
  transcript a 5
  # The file ends with a half-written line, a timestamp of the wrong type and a record without one (none in the last 3 lines)
  printf '%s\n' '{"type":"assistant","timestamp":"2026-' '{"type":"x","timestamp":12345}' '{"type":"mode"}' \
    >> "$(transcript_dir a)/session-a.jsonl"
  quiet p tick
  eq 1 "$(calls '^agent prompt pf-a')" "the newest timestamp among the readable records is used"
  has "$(p list)" "s " "QUIET shows the time"
}

test_latest_timestamp_wins_when_records_are_out_of_order() {
  # Records are not always in order of time (seen in real transcripts). Use the newest timestamp, not the last record
  export PEFLEET_IDLE_GRACE_SECS=60
  quiet p add a "A"; behave a silent
  quiet p tick; age_start a
  transcript a 5
  jq -cn '{type: "attachment", timestamp: (now - 900 | floor | todate)}' >> "$(transcript_dir a)/session-a.jsonl"
  quiet p tick
  eq 1 "$(calls '^agent prompt pf-a')"
}

test_working_agent_with_silent_transcript_is_a_stall() {
  export PEFLEET_STALL_SECS=600
  quiet p add a "A"; behave a working
  quiet p tick; age_start a
  transcript a 100; quiet p tick
  eq 1 "$(calls '^agent prompt pf-a')" "wait until the threshold"
  transcript a 700; quiet p tick
  eq running "$(status a)"; eq 2 "$(calls '^agent prompt pf-a')" "only one nudge"
  age_nudge a; quiet p tick
  eq park "$(status a)"; has "$(field a .park_reason)" "looks busy"
}

test_working_stall_detection_can_be_disabled() {
  export PEFLEET_STALL_SECS=0
  quiet p add a "A"; behave a working
  quiet p tick; age_start a
  transcript a 99999; quiet p tick
  eq running "$(status a)"; eq 1 "$(calls '^agent prompt pf-a')"
}

test_working_agent_without_transcript_is_left_to_timeout() {
  export PEFLEET_STALL_SECS=1
  quiet p add a "A"; behave a working
  quiet p tick; age_start a; sleep 2; quiet p tick
  eq running "$(status a)"; eq 1 "$(calls '^agent prompt pf-a')" "without a transcript, a busy worker is never considered stalled"
}

test_subagent_transcript_counts_as_activity() {
  export PEFLEET_STALL_SECS=600
  quiet p add a "A"; behave a working
  quiet p tick; age_start a
  transcript a 700
  mkdir -p "$(transcript_dir a)/session-a/subagents"
  jq -cn '{type: "assistant", isSidechain: true, timestamp: (now - 20 | floor | todate)}' \
    > "$(transcript_dir a)/session-a/subagents/agent-fixture.jsonl"
  quiet p tick
  eq 1 "$(calls '^agent prompt pf-a')" "not a stall while a subagent is active"
}

terminal_test_blocked_agent_is_parked_not_nudged_even_if_transcript_is_silent() {
  export PEFLEET_IDLE_GRACE_SECS=60 PEFLEET_STALL_SECS=600
  quiet p add a "A"; behave a blocked
  quiet p tick; age_start a
  transcript a 99999; quiet p tick
  eq park "$(status a)"; eq 1 "$(calls '^agent prompt pf-a')" "nothing is sent to an agent that waits at a dialog"
  has "$(field a .park_reason)" "an approval or an answer"
}

terminal_test_dialog_after_nudge_is_not_prompted_again() {
  # If the agent has reached a dialog by the time of the nudge, park the goal and send nothing
  export PEFLEET_IDLE_GRACE_SECS=60
  quiet p add a "A"; behave a silent
  quiet p tick; age_start a
  transcript a 300
  # A dialog that appears after the round has read the status cannot be staged here, so this checks only the sending side
  echo "blocked 9" > "$STUB/agents/pf-a"; quiet p tick
  eq park "$(status a)"; eq 1 "$(calls '^agent prompt pf-a')"
}

test_declaration_wins_over_silent_transcript() {
  export PEFLEET_IDLE_GRACE_SECS=60
  quiet p add a "A"; behave a working
  quiet p tick; age_start a
  transcript a 99999; finish a
  quiet p tick
  eq "done" "$(status a)" "with evidence of completion, the goal is done even if the transcript is silent"
}

test_list_shows_quiet_time() {
  export PEFLEET_IDLE_GRACE_SECS=600
  quiet p add a "A"; behave a working
  quiet p add b "B"; behave b working
  quiet p add c "C" --after a
  quiet p tick; age_start a
  transcript a 125
  local out; out=$(p list)
  has "$(head -1 <<<"$out")" "QUIET"
  has "$(grep '^a ' <<<"$out")" "2m0"
  eq "?" "$(grep '^b ' <<<"$out" | awk '{print $4}')" "a running goal without a transcript"
  eq "-" "$(grep '^c ' <<<"$out" | awk '{print $4}')" "a goal that is not running"
}

# --- Where the time goes ---------------------------------------------------------
# The row of a step, or of the total. The seconds of a short time depend on the machine, so they are cut off
times_of() { p times "$1" | awk -v step="$2" '$1 == step { print $2, $3, $4, $5, $6, $7 }' | sed -E 's/m0[0-9]s/m/g'; }

test_times_show_where_the_time_of_a_goal_went() {
  add_gated a; quiet p add b "B"
  has "$(p times | grep '^a ')" "not started"
  quiet p tick; eq running "$(status a)"; let_pass a 3600; has "$(p times | grep '^a ')" "now at design: working"
  quiet p tick; eq gate "$(status a)"; let_pass a 7200
  quiet p reject a "again"; eq waiting "$(status a)"; let_pass a 600; has "$(p times a | grep '^design ')" "now: waiting"
  quiet p tick; eq running "$(status a)"; let_pass a 1800; quiet p tick; eq gate "$(status a)"
  eq "2 1h30m 10m - - -" "$(times_of a design)" "both visits to the step are added up"
  has "$(times_of a review)" "2 - - - 2h00m"; has "$(p times a | grep '^review ')" "now: at the gate"
  has "$(times_of a total)" "- 1h30m 10m - 2h00m"; ng grep -q incomplete <<<"$(p times)"
  quiet p approve a; let_pass a 60; quiet p tick; behave a need_human; quiet p tick; quiet p tick; eq "done" "$(status a)"
  eq 1 "$(p times a --json | wc -l | tr -d ' ')"; eq 2 "$(p times --json | wc -l | tr -d ' ')"
  eq "true null design,review,impl 2,2,1" "$(p times a --json | jq -r '"\(.complete) \(.now) \(.steps | map(.step) | join(",")) \(.steps | map(.visits | tostring) | join(","))"')"
  ok jq -e '.steps[0] | .working >= 5400 and .waiting >= 600 and .parked == 0' <<<"$(p times a --json)"
  ng p times nobody 2>/dev/null
}

test_times_of_a_parked_goal_and_of_one_that_an_older_version_moved() {
  quiet p add a "A"; behave a need_human; quiet p tick; quiet p tick; eq park "$(status a)"; let_pass a 5400
  has "$(p times | grep '^a ')" "now at main: parked"
  behave a working; quiet p continue a; eq running "$(status a)"; has "$(times_of a main)" "1 "; has "$(times_of a main)" "1h30m - -"
  # An older version does not know the record: it keeps it, and moves the goal without it
  let_pass a 7300; set_queue '.goals[0] |= (.status = "gate" | .gate_since = now - 7230)'
  has "$(p times a)" "incomplete, recorded since"; has "$(p times a)" "2h00m"
}

test_list_shows_how_long_a_goal_has_waited_at_a_gate() {
  on_errand a; let_pass a 10800
  has "$(p list)" "waiting for review for 3h00m; working on an errand from ci"
  eq "?" "$(p list | awk 'NR == 2 { print $5 }')" "QUIET is about the worker on its errand, and there is no transcript"
  has "$(times_of a review)" "3h00m"; has "$(p times a)" "now: on an errand"
  finish a; quiet p tick; eq null "$(field a .errand)"
  has "$(p list)" "waiting for review for 3h00m"; eq "-" "$(p list | awk 'NR == 2 { print $5 }')" "QUIET stays empty at a gate"
  ng grep -q incomplete <<<"$(p times)"; has "$(p times a)" "now: at the gate"
}

# --- Waiting for something new ---------------------------------------------------
# What is new now, without waiting for more: the events and their goals, separated by commas
news() { p wait --json --timeout-min 0 | jq -r '"\(.event) \(.goal // "-")"' | paste -sd, -; }
# Wait in the background. The output goes to $T/news.<name>, and the PID to WAIT_PID
start_wait() { "$PEFLEET" wait --json > "$T/news.$1" & WAIT_PID=$!; WAITERS="${WAITERS:-} $WAIT_PID"; trap stop_started EXIT; }
# Three rounds without a daemon are reported. For tests about something else, this is far away
no_daemon_needed() { export PEFLEET_TICK_SECS=60; }
# As if the daemon had been gone for <seconds> more when the last call of wait ended. It fails if that call saw a daemon
gone_longer() {
  jq --argjson secs "$1" '.gone_since -= $secs' "$PEFLEET_HOME/wait.json" > "$T/w.tmp" || fail "wait has not seen that the daemon is gone"
  mv "$T/w.tmp" "$PEFLEET_HOME/wait.json"
}
daemons_started() { [ "$(grep -c "RUN started" "$PEFLEET_HOME/pefleet.log")" = "$1" ]; }

test_wait_tells_what_happened_between_two_calls() {
  no_daemon_needed; add_gated a; quiet p add b "B"; behave b human; eq "timeout -" "$(news)"
  local log="$PEFLEET_HOME/pefleet.log" before start; start=$(date +%s)
  quiet p tick; quiet p tick; eq "gate a" "$(status a) a"; eq park "$(status b)"
  before=$(cat "$PEFLEET_HOME/queue.json" "$log")
  has "$(p wait --json --timeout-min 0 | tee "$T/news")" '"goal":"a"'
  eq "gate a,park b" "$(jq -r '"\(.event) \(.goal)"' "$T/news" | sort | paste -sd, -)"
  ok jq -es --argjson start "$start" 'all(keys == ["at", "event", "goal", "text"] and .at >= $start and .at <= now and .text != "")' "$T/news"
  eq "timeout -" "$(news)" "nothing is told twice"
  eq "$before" "$(cat "$PEFLEET_HOME/queue.json" "$log")" "waiting changes neither the queue nor the log"
  has "$(p wait --timeout-min 0)" "a (gate for "; has "$(p wait --timeout-min 0)" "no daemon is running"
  # The goal is gone from the queue, so only the log still knows. A refused verdict has never been in the queue
  quiet p "done" b; quiet p rm b; mkdir -p "$PEFLEET_HOME/verdicts"; echo nonsense > "$PEFLEET_HOME/verdicts/v.json"
  quiet p tick; eq "done b,verdict_ignored -" "$(news)"
  ng p wait --timeout-min soon 2>/dev/null; ng p wait a 2>/dev/null
}

test_wait_begins_with_what_waits_already() {
  no_daemon_needed; add_gated a; quiet p add b "B"; behave b human; quiet p add c "C"; quiet p tick; quiet p tick; quiet p tick
  eq "done" "$(status c)"; eq "gate a,park b" "$(news)" "not all that has ever happened"
  eq "timeout -" "$(news)"
}

test_wait_ends_when_something_happens_and_tells_everybody_who_waits() {
  no_daemon_needed; quiet p add a "A"; behave a human; eq "timeout -" "$(news)"
  local first; start_wait 1; first=$WAIT_PID; start_wait 2
  quiet p tick; sleep 2; ok kill -0 "$first"; eq "" "$(cat "$T/news.1")" "a start is nothing to act on"
  quiet p tick; wait "$first"; eq 0 "$?"; wait "$WAIT_PID"; eq 0 "$?"
  eq "park a" "$(jq -r '"\(.event) \(.goal)"' "$T/news.1")"; eq "$(cat "$T/news.1")" "$(cat "$T/news.2")"
  eq "timeout -" "$(news)"
}

test_wait_loses_nothing_if_nobody_reads_it_or_the_log_is_new() {
  no_daemon_needed; quiet p add a "A"; eq "timeout -" "$(news)"; quiet p tick; quiet p tick; eq "done" "$(status a)"
  { sleep 1; p wait 2>/dev/null; echo "$?" > "$T/code"; } | true
  eq 1 "$(cat "$T/code")"; eq "done a" "$(news)" "what was not printed comes again"
  # As after a rotation. The new log has the same length as the old one, so it has a line end at the same place
  echo "2026-12-13 10:00:00 PARK z: why" > "$T/log"; echo "2026-12-13 10:00:01 PARK y: why" >> "$T/log"
  head -1 "$T/log" > "$PEFLEET_HOME/pefleet.log"; eq "park z" "$(news)"
  tail -1 "$T/log" > "$PEFLEET_HOME/pefleet.log"; eq "park y" "$(news)"
  echo "2026-12-13 10:00:02 DONE z" > "$PEFLEET_HOME/pefleet.log"; eq "done z" "$(news)"
  printf '2026-12-13 10:00:03 DO' >> "$PEFLEET_HOME/pefleet.log"; eq "timeout -" "$(news)"
  echo "NE y" >> "$PEFLEET_HOME/pefleet.log"; eq "done y" "$(news)" "a line that was being written"
}

test_wait_reports_a_daemon_that_is_gone_but_no_restart() {
  # Three rounds are 45 s, which pass only with gone_longer. So a slow machine has 10 s to spare
  export PEFLEET_WAIT_HUMAN=1 PEFLEET_TICK_SECS=15; quiet p add a "A"; behave a working; eq "timeout -" "$(news)"
  gone_longer 35; eq "timeout -" "$(news)" "a restart is not worth a message"
  gone_longer 40; start_run; ok wait_until daemons_started 1; eq "timeout -" "$(news)" "it is back"
  quiet p stop; wait "$RUN_PID"; eq "timeout -" "$(news)" "only the time since the last daemon counts"
  gone_longer 35; eq "timeout -" "$(news)"; gone_longer 15; eq "no_daemon -" "$(news)" "short calls add up"
  gone_longer 70; eq "timeout -" "$(news)" "it is told once"
  start_run; ok wait_until daemons_started 2; quiet p stop; wait "$RUN_PID"; eq "timeout -" "$(news)"
  gone_longer 70; eq "no_daemon -" "$(news)" "the next daemon counts again, also if nobody has seen it"
}

test_wait_ends_when_the_daemon_is_gone() {
  export PEFLEET_WAIT_HUMAN=1; quiet p add a "A"; behave a working
  start_run; ok wait_until daemons_started 1; start_wait 1; ok wait_until test -e "$PEFLEET_HOME/wait.json"
  quiet p stop; ok wait_until test -s "$T/news.1"; wait "$WAIT_PID"; eq 0 "$?"; eq no_daemon "$(jq -r .event "$T/news.1")"
}

test_wait_reports_goals_that_were_adopted_at_a_stop() {
  no_daemon_needed; existing_work; eq "timeout -" "$(news)"
  ok quiet adopt review --worktree "$OLD"; eq "gate x" "$(news)"
}

test_wait_tells_the_end_of_run_once() {
  quiet p add a "A"; eq "timeout -" "$(news)"; quiet p run
  eq "done a,run_finished -" "$(news)"; gone_longer 60
  eq "timeout -" "$(news)" "that the daemon is gone follows from its end"
}

# --- Gate verdicts from outside -----------------------------------------------
# Put a verdict file in place. Usage: verdict <file name> <JSON>
verdict() { mkdir -p "$PEFLEET_HOME/verdicts"; printf '%s\n' "$2" > "$PEFLEET_HOME/verdicts/$1.tmp" && mv "$PEFLEET_HOME/verdicts/$1.tmp" "$PEFLEET_HOME/verdicts/$1.json"; }
# Build a verdict for the current stop of a goal. Usage: verdict_for <id> <approve|reject> [fields to add, as jq]
verdict_for() {
  local extra="${3:-}"; [ -n "$extra" ] || extra='{}'
  p gates | jq -c --arg id "$1" --arg v "$2" "select(.goal == \$id) | {goal, gate, since, verdict: \$v, source: \"example-review\"} + ($extra)"
}
ignored() { find "$PEFLEET_HOME/verdicts/ignored" -name '*.json' 2>/dev/null | wc -l | tr -d ' '; }
applied() { find "$PEFLEET_HOME/verdicts/applied" -name '*.json' 2>/dev/null | wc -l | tr -d ' '; }
to_gate() { quiet p tick; quiet p tick; eq gate "$(status "$1")"; }

test_gates_lists_goals_waiting_for_review() {
  add_gated a; quiet p add b "B"
  eq "" "$(p gates)"
  to_gate a
  eq 1 "$(p gates | wc -l | tr -d ' ')"
  eq "a review check the design" "$(p gates | jq -r '[.goal, .gate, .note] | join(" ")')"
  eq "$(field a .gate_since)" "$(p gates | jq -r .since)"
}

test_verdict_approve_proceeds_to_next_step() {
  add_gated a; to_gate a
  verdict v1 "$(verdict_for a approve)"
  quiet p tick
  ng test "$(status a)" = gate
  eq "3/3 impl" "$(step a)" "an approval from outside moves the goal to the next step"
  quiet p tick; quiet p tick
  eq "done" "$(status a)"
  eq "example-review verdict:v1.json" "$(field a '.approvals[0] | .source + " " + .via')" "the queue records where the verdict came from"
  has "$(cat "$PEFLEET_HOME/pefleet.log")" "VERDICT a: approved gate review (by example-review, v1.json)"
  eq 1 "$(applied)"; eq 0 "$(ignored)"
  ng test -e "$PEFLEET_HOME/verdicts/v1.json"   # a processed file does not stay in the directory
}

test_verdict_reject_rewinds_with_feedback() {
  add_gated a; to_gate a
  local t1; t1=$(cat "$STUB/token.pf-a")
  behave a working
  verdict v1 "$(verdict_for a reject '{feedback: "it does not say how the index is updated"}')"
  quiet p tick
  eq running "$(status a)"; eq "1/3 design" "$(step a)"
  has "$(cat "$STUB/out/pf-a")" "it does not say how the index is updated" "the worker gets the feedback"
  ng test "$t1" = "$(cat "$STUB/token.pf-a")"   # a new token is issued
  eq "example-review verdict:v1.json review" "$(field a '.feedback[0] | .source + " " + .via + " " + .from')"
  [ "$(field a '.feedback[0].delivered_at // 0')" -gt 0 ] || fail "the time of delivery should be recorded"
  # Feedback is delivered only once
  finish a; quiet p tick; eq gate "$(status a)"
  quiet p approve a; behave a "done"; quiet p tick; quiet p tick
  eq "done" "$(status a)"
  eq 1 "$(grep -c 'it does not say how the index is updated' "$STUB/out/pf-a")"
  eq "human cli" "$(field a '.approvals[0] | .source + " " + .via')" "an approval by command records its origin too"
}

test_verdict_reject_can_name_target_step() {
  quiet p add a "A" --steps-file "$(steps_file '[
    {"name": "plan", "prompt": "plan"}, {"name": "impl", "prompt": "implement"}, {"name": "accept", "type": "gate"}]')"
  quiet p tick; quiet p tick; quiet p tick; eq gate "$(status a)"
  verdict bad "$(verdict_for a reject '{feedback: "x", to: "accept"}')"
  verdict bad2 "$(verdict_for a reject '{feedback: "x", to: "nosuch"}')"
  quiet p tick
  eq gate "$(status a)" "a rejection to an impossible step is not applied"; eq 2 "$(ignored)"
  behave a working
  verdict good "$(verdict_for a reject '{feedback: "rethink the plan", to: "plan"}')"
  quiet p tick
  eq "1/3 plan" "$(step a)"
}

test_verdict_for_goal_not_at_gate_is_ignored() {
  add_gated a; quiet p add b "B"; behave b working
  quiet p add c "C" --after b
  to_gate a
  local since; since=$(field a .gate_since)
  verdict running "{\"goal\": \"b\", \"gate\": \"review\", \"since\": $since, \"verdict\": \"approve\"}"
  verdict pending "{\"goal\": \"c\", \"gate\": \"review\", \"since\": $since, \"verdict\": \"approve\"}"
  verdict unknown "{\"goal\": \"zzz\", \"gate\": \"review\", \"since\": $since, \"verdict\": \"approve\"}"
  verdict othergate "{\"goal\": \"a\", \"gate\": \"impl\", \"since\": $since, \"verdict\": \"approve\"}"
  local before; before=$(jq -S 'del(.goals[].idle_since)' "$PEFLEET_HOME/queue.json")
  quiet p tick
  eq running "$(status b)"; eq pending "$(status c)"; eq gate "$(status a)"
  eq "$before" "$(jq -S 'del(.goals[].idle_since)' "$PEFLEET_HOME/queue.json")" "the queue does not change"
  eq 4 "$(ignored)"; eq 0 "$(applied)"
  eq 4 "$(grep -c 'VERDICT ignored' "$PEFLEET_HOME/pefleet.log")" "ignored verdicts are logged"
  has "$(cat "$PEFLEET_HOME"/verdicts/ignored/*running.json.reason)" "not stopped at a gate"
  has "$(cat "$PEFLEET_HOME"/verdicts/ignored/*unknown.json.reason)" "unknown goal"
  has "$(cat "$PEFLEET_HOME"/verdicts/ignored/*othergate.json.reason)" "stopped at another gate"
}

test_same_verdict_is_not_applied_twice() {
  quiet p add a "A" --steps-file "$(steps_file '[
    {"name": "one", "prompt": "1"}, {"name": "g1", "type": "gate"}, {"name": "g2", "type": "gate"}, {"name": "two", "prompt": "2"}]')"
  to_gate a
  local v; v=$(verdict_for a approve)
  verdict first "$v"; verdict second "$v"
  quiet p tick
  eq gate "$(status a)"; eq "3/4 g2" "$(step a)" "two copies of a verdict move the goal only one step"
  eq 1 "$(applied)"; eq 1 "$(ignored)"
  verdict third "$v"; quiet p tick
  eq "3/4 g2" "$(step a)" "a verdict that was already applied is not applied again"
  eq 1 "$(field a '.approvals | length')"
}

test_verdict_from_earlier_round_is_ignored() {
  add_gated a; to_gate a
  local old; old=$(verdict_for a approve)
  quiet p reject a "fix it"; sleep 1; quiet p tick; quiet p tick
  eq gate "$(status a)" "after the rejection, the goal reached the same gate again"
  verdict late "$old"; quiet p tick
  eq gate "$(status a)" "an approval for the earlier stop is not applied"
  has "$(cat "$PEFLEET_HOME"/verdicts/ignored/*late.json.reason)" "outdated verdict"
  verdict fresh "$(verdict_for a approve)"; quiet p tick
  ng test "$(status a)" = gate
}

test_verdict_after_manual_decision_is_ignored() {
  add_gated a; to_gate a
  local v; v=$(verdict_for a reject '{feedback: "feedback that came too late"}')
  behave a working; quiet p approve a; quiet p tick
  eq running "$(status a)"
  verdict late "$v"; quiet p tick
  eq running "$(status a)"; eq "3/3 impl" "$(step a)" "a goal a person has already decided on does not move"
  eq "null" "$(field a .feedback)"
}

test_broken_verdicts_do_not_damage_queue() {
  add_gated a; to_gate a
  local since; since=$(field a .gate_since)
  mkdir -p "$PEFLEET_HOME/verdicts"
  printf '{"goal": "a", "gate": "rev' > "$PEFLEET_HOME/verdicts/truncated.json"
  : > "$PEFLEET_HOME/verdicts/empty.json"
  verdict array '["a", "review"]'
  verdict twice "$(verdict_for a approve; verdict_for a approve)"
  verdict text '"approve"'
  verdict nogoal "{\"gate\": \"review\", \"since\": $since, \"verdict\": \"approve\"}"
  verdict nosince '{"goal": "a", "gate": "review", "verdict": "approve"}'
  verdict strsince "{\"goal\": \"a\", \"gate\": \"review\", \"since\": \"$since\", \"verdict\": \"approve\"}"
  verdict badverdict "{\"goal\": \"a\", \"gate\": \"review\", \"since\": $since, \"verdict\": \"maybe\"}"
  verdict nofeedback "{\"goal\": \"a\", \"gate\": \"review\", \"since\": $since, \"verdict\": \"reject\"}"
  verdict blankfeedback "{\"goal\": \"a\", \"gate\": \"review\", \"since\": $since, \"verdict\": \"reject\", \"feedback\": \"  \"}"
  verdict objgoal "{\"goal\": {\"id\": \"a\"}, \"gate\": \"review\", \"since\": $since, \"verdict\": \"approve\"}"
  verdict injection "{\"goal\": \"a\\\") | .status = \\\"done\", \"gate\": \"review\", \"since\": $since, \"verdict\": \"approve\"}"
  local before; before=$(jq -S . "$PEFLEET_HOME/queue.json")
  ok quiet p tick
  eq "$before" "$(jq -S . "$PEFLEET_HOME/queue.json")" "broken verdicts do not change a single character of the queue"
  eq 13 "$(ignored)"; eq 0 "$(applied)"
  eq "" "$(find "$PEFLEET_HOME/verdicts" -mindepth 1 -maxdepth 1 ! -name applied ! -name ignored)" "nothing is left in the directory"
  ok quiet p check
  # A valid verdict still works after broken ones
  verdict good "$(verdict_for a approve)"; quiet p tick
  ng test "$(status a)" = gate
}

test_verdict_files_other_than_json_are_left_alone() {
  add_gated a; to_gate a
  mkdir -p "$PEFLEET_HOME/verdicts"
  verdict_for a approve > "$PEFLEET_HOME/verdicts/writing.tmp"
  quiet p tick
  eq gate "$(status a)"; ok test -e "$PEFLEET_HOME/verdicts/writing.tmp"   # a file that is still being written under another name is not picked up
}

test_running_daemon_picks_up_verdict() {
  export PEFLEET_WAIT_HUMAN=1
  add_gated a
  start_run
  ok wait_until is_status a gate
  verdict v1 "$(verdict_for a approve)"
  ok wait_until is_status a "done"
  wait "$RUN_PID"; eq 0 "$?"
}

test_sample_adapter_turns_review_results_into_verdicts() {
  add_gated a; to_gate a
  mkdir -p "$T/reviews"
  export PEFLEET="$PEFLEET"
  ok "$ROOT/examples/verdict-adapter.sh" "$T/reviews"
  eq "" "$(ls "$PEFLEET_HOME/verdicts" 2>/dev/null)" "without a review result, nothing is put in place"
  printf '%s\n' "CHANGES_REQUESTED" "include notes in the search" > "$T/reviews/a.review.review"
  ok "$ROOT/examples/verdict-adapter.sh" "$T/reviews"
  behave a working; quiet p tick
  eq "1/3 design" "$(step a)"; has "$(cat "$STUB/out/pf-a")" "include notes in the search"
  finish a; sleep 1; quiet p tick; eq gate "$(status a)"
  printf '%s\n' "APPROVED" > "$T/reviews/a.review.review"
  ok "$ROOT/examples/verdict-adapter.sh" "$T/reviews"
  behave a "done"
  quiet p tick; quiet p tick; quiet p tick
  eq "done" "$(status a)"
  eq "example-review" "$(field a '.approvals[0].source')"
}

# --- Dependencies on a step ---------------------------------------------------
test_step_dependency_releases_before_goal_completes() {
  add_gated a
  quiet p add b "B" --after a@review
  quiet p add c "C" --after a
  quiet p tick; quiet p tick; quiet p tick; quiet p tick
  eq gate "$(status a)" "the predecessor is not done yet"
  eq "done" "$(status b)" "the later goal starts as soon as the named step is reached"
  eq pending "$(status c)" "a dependency on the whole goal waits until it is done"
  has "$(p list | grep '^c ')" "after:a"
  quiet p approve a; quiet p tick; quiet p tick; quiet p tick; quiet p tick
  eq "done" "$(status a)"; eq "done" "$(status c)"
}

test_step_dependency_waits_until_step_is_reached() {
  add_gated a; behave a working
  quiet p add b "B" --after a@review
  eq "a" "$(p next)" "cannot start before its predecessor has started"
  quiet p tick; quiet p tick
  eq running "$(status a)"; eq pending "$(status b)" "does not start while the predecessor works on an earlier step"
  has "$(p list | grep '^b ')" "after:a@review" "the list shows what it waits for"
  finish a; quiet p tick
  eq gate "$(status a)"; ng test "$(status b)" = pending
}

test_step_dependency_on_later_work_step() {
  add_gated a
  quiet p add b "B" --after a@impl
  quiet p tick; quiet p tick; quiet p tick
  eq gate "$(status a)"; eq pending "$(status b)" "the step after the gate has not been reached yet"
  behave a working; quiet p approve a
  eq "b" "$(p next | grep -x b)" "met once the approval takes the goal to the next step"
  quiet p tick; quiet p tick
  eq running "$(status a)"; eq "done" "$(status b)"
}

test_step_dependency_is_validated() {
  add_gated a
  quiet p add plain "no steps"
  ng quiet p add b1 "unknown step" --after a@nosuch
  ng quiet p add b2 "unknown goal" --after zzz@review
  ng quiet p add b3 "first step" --after a@design
  ng quiet p add b4 "goal without steps" --after plain@main
  ng quiet p add b5 "format" --after a@
  ng quiet p add b6 "format" --after a@review@impl
  ng quiet p add b7 "itself" --after b7@review
  eq 2 "$(jq '.goals | length' "$PEFLEET_HOME/queue.json")" "a rejected goal is not left in the queue"
  has "$(p add b8 "unknown step" --after a@nosuch 2>&1)" "unknown step in after: a@nosuch"
  ok quiet p add b "B" --after a@review,plain
  ok quiet p check
}

test_step_level_cycle_is_detected() {
  local steps='[{"name":"one","prompt":"x"},{"name":"two","prompt":"x"},{"name":"three","prompt":"x"}]'
  jq -n --argjson s "$steps" '{version: 1, goals: [
    {id: "a", prompt: "x", steps: $s, after: ["b@two"], status: "pending"},
    {id: "b", prompt: "x", steps: $s, after: ["a@three"], status: "pending"}]}' > "$PEFLEET_HOME/queue.json"
  ng quiet p check
  has "$(p check 2>&1)" "cycle"
  ng quiet p tick
  # A cycle across three goals, with dependencies on steps and on whole goals mixed
  jq -n --argjson s "$steps" '{version: 1, goals: [
    {id: "a", prompt: "x", steps: $s, after: ["c"], status: "pending"},
    {id: "b", prompt: "x", steps: $s, after: ["a@two"], status: "pending"},
    {id: "c", prompt: "x", steps: $s, after: ["b@three"], status: "pending"}]}' > "$PEFLEET_HOME/queue.json"
  ng quiet p check
  # Combinations without a cycle pass
  jq -n --argjson s "$steps" '{version: 1, goals: [
    {id: "a", prompt: "x", steps: $s, status: "pending"},
    {id: "b", prompt: "x", steps: $s, after: ["a@two"], status: "pending"},
    {id: "c", prompt: "x", steps: $s, after: ["a@three", "b@two"], status: "pending"}]}' > "$PEFLEET_HOME/queue.json"
  ok quiet p check
}

test_plain_dependency_meaning_is_unchanged() {
  # A dependency on the whole goal is not released while the predecessor is halfway through its steps or stopped
  add_gated a
  quiet p add b "B" --after a
  quiet p tick; quiet p tick; quiet p tick
  eq gate "$(status a)"; eq pending "$(status b)"; eq "" "$(p next)"
  behave a human; quiet p approve a; quiet p tick; quiet p tick; quiet p tick
  eq park "$(status a)"; eq pending "$(status b)" "park does not release it"
  quiet p "done" a; quiet p tick; quiet p tick
  eq "done" "$(status b)" "completion releases it"
}

test_step_dependency_follows_rewind_and_reset() {
  add_gated a
  quiet p add hold "stops while holding a resource" --resources x; behave hold human
  quiet p add b "B" --after a@review --resources x
  quiet p tick; quiet p tick; quiet p tick
  eq gate "$(status a)"; eq park "$(status hold)"; eq pending "$(status b)"
  eq "res:x" "$(p list | grep '^b ' | awk '{print $5}')" "the dependency is met, and only the resource is missing"
  behave a working; quiet p reject a "do it again"
  has "$(p list | grep '^b ')" "after:a@review" "after a rejection to an earlier step, the step counts as not reached"
  quiet p tick; finish a; quiet p tick
  eq gate "$(status a)"; eq "res:x" "$(p list | grep '^b ' | awk '{print $5}')" "met once the goal gets there again"
  quiet p reset a
  has "$(p list | grep '^b ')" "after:a@review" "not met after a reset"
  quiet p "done" a
  eq "res:x" "$(p list | grep '^b ' | awk '{print $5}')" "a goal that a person marked as done meets a dependency on any of its steps"
}

test_step_dependency_survives_park_of_predecessor() {
  # A dependency that is met stays met if the predecessor parks later (only its position counts)
  add_gated a
  quiet p tick; quiet p tick
  behave a human; quiet p approve a; quiet p tick; quiet p tick
  eq park "$(status a)"; eq "3/3 impl" "$(step a)"
  quiet p add b "B" --after a@review
  eq "b" "$(p next)"
}

test_step_dependency_base_is_commit_at_arrival() {
  setup_repo
  quiet p add a "A" --steps-file "$(steps_file '[
    {"name": "design", "prompt": "write a design note"},
    {"name": "review", "type": "gate"},
    {"name": "impl", "prompt": "implement it"}]')"
  quiet p add b "B" --after a@review
  behave a commit:design.txt; behave b working
  quiet p tick; quiet p tick; quiet p tick
  eq gate "$(status a)"; eq running "$(status b)"
  local at_review; at_review=$(git -C "$WT/a" rev-parse HEAD)
  eq "$at_review" "$(field a .reached.review.commit)" "the queue records the commit at which the step was reached"
  eq "$at_review" "$(field b .base_commit)" "the later goal starts from that commit"
  eq "pefleet/a@review" "$(field b .base_ref)"
  ok test -e "$WT/b/design.txt"
  # A goal that starts after the predecessor has moved on still starts from the step it named
  behave a commit:impl.txt; quiet p approve a; quiet p tick; quiet p tick
  eq "done" "$(status a)"; ok test -e "$WT/a/impl.txt"
  quiet p add c "C" --after a@review; behave c working
  quiet p add d "D" --after a; behave d working
  export PEFLEET_MAX_PARALLEL=3; quiet p tick
  eq "$at_review" "$(field c .base_commit)"; ng test -e "$WT/c/impl.txt"
  ok test -e "$WT/d/impl.txt"   # a dependency on the whole goal starts from the tip of the branch, as always
  eq "pefleet/a" "$(field d .base_ref)"
}

test_step_dependency_base_after_rewind_uses_latest_arrival() {
  setup_repo
  add_gated a; behave a commit:design.txt
  quiet p tick; quiet p tick
  local first; first=$(field a .reached.review.commit)
  behave a commit:design2.txt; quiet p reject a "fix it"; quiet p tick; quiet p tick
  eq gate "$(status a)"
  ng test "$first" = "$(field a .reached.review.commit)"
  quiet p add b "B" --after a@review; behave b working; quiet p tick
  ok test -e "$WT/b/design2.txt"   # after a rejection, the goal starts from the commit of the latest arrival
}

test_step_dependency_base_after_rewind_and_done_has_the_rework() {
  setup_repo
  add_gated a; behave a commit:design.txt
  quiet p tick; quiet p tick
  eq gate "$(status a)"
  behave a human; quiet p reject a "fix it"; quiet p tick; quiet p tick
  eq park "$(status a)"
  ( cd "$WT/a" && echo 2 > rework.txt && git add . && git commit -qm rework )
  quiet p "done" a
  eq "null" "$(field a .reached.review)" "the arrival from before the rejection does not count"
  quiet p add b "B" --after a@review; behave b working; quiet p tick
  ok test -e "$WT/b/rework.txt"   # the goal never got back to the review, so the tip of its branch counts
  eq "pefleet/a" "$(field b .base_ref)"
}

test_step_dependency_without_worktree() {
  add_gated a
  quiet p add b "B" --after a@review
  quiet p tick; quiet p tick; quiet p tick; quiet p tick
  eq "done" "$(status b)"; eq "null" "$(field a .reached)" "without a worktree, no commit is recorded"
}

# --- Telling a running command from a stall -----------------------------------
terminal_test_long_running_command_is_not_a_stall() {
  export PEFLEET_STALL_SECS=600
  quiet p add a "A"; behave a working
  quiet p tick; age_start a
  transcript_tool a 700; procs a running
  quiet p tick; quiet p tick
  eq running "$(status a)"; eq 1 "$(calls '^agent prompt pf-a')" "no nudge while waiting for a command"
  eq 0 "$(field a '.nudges // 0')"
  eq "Bash" "$(field a .command_wait)" "the queue records the tool it waits for"
  has "$(p list | grep '^a ')" "waiting for a command (Bash)"
  eq 1 "$(grep -c 'the worker is waiting for a command' "$PEFLEET_HOME/pefleet.log")" "logged only once"
}

test_silent_transcript_without_command_is_still_a_stall() {
  # The transcript waits for a tool result, but there is no process of a command (no sign of activity)
  export PEFLEET_STALL_SECS=600
  quiet p add a "A"; behave a working
  quiet p tick; age_start a
  transcript_tool a 700; procs a none
  quiet p tick
  eq running "$(status a)"; eq 2 "$(calls '^agent prompt pf-a')" "one nudge, as usual"
  eq "null" "$(field a .command_wait)"
  age_nudge a; quiet p tick
  eq park "$(status a)"; has "$(field a .park_reason)" "looks busy"
}

test_resolved_tool_call_is_not_a_command_wait() {
  export PEFLEET_STALL_SECS=600
  quiet p add a "A"; behave a working
  quiet p tick; age_start a
  transcript_tool a 700 resolved; procs a running
  quiet p tick
  eq 2 "$(calls '^agent prompt pf-a')" "a call with a recorded result is not waited for, even if a process is alive"
}

terminal_test_finished_command_process_is_not_a_command_wait() {
  export PEFLEET_STALL_SECS=600
  quiet p add a "A"; behave a working
  quiet p tick; age_start a
  transcript_tool a 700; procs a zombie
  quiet p tick
  eq 2 "$(calls '^agent prompt pf-a')" "a stall if the only process has already ended"
}

terminal_test_unavailable_process_info_falls_back_to_stall() {
  export PEFLEET_STALL_SECS=600
  quiet p add a "A"; behave a working
  quiet p add b "B"; behave b working
  quiet p add c "C"; behave c working
  export PEFLEET_MAX_PARALLEL=3
  quiet p tick; age_start a; age_start b; age_start c
  transcript_tool a 700; transcript_tool b 700; transcript_tool c 700
  # a: Herdr gives no process information for the pane
  procs b running; rm "$STUB/procinfo/$(field a .pane)" 2>/dev/null
  quiet p tick
  eq 2 "$(calls '^agent prompt pf-a')" "without process information, nudge as usual"
  eq 1 "$(calls '^agent prompt pf-b')" "goals with process information are still told apart"
  # c: the process list is not available
  mkdir -p "$STUB/procinfo"; echo 100 > "$STUB/procinfo/$(field c .pane)"
  export PEFLEET_PS=/nonexistent/ps
  age_nudge a; quiet p tick
  eq 2 "$(calls '^agent prompt pf-c')" "without the process list, nudge as usual"
}

test_command_wait_has_its_own_limit() {
  export PEFLEET_STALL_SECS=600 PEFLEET_STALL_COMMAND_SECS=650
  quiet p add a "A"; behave a working
  quiet p tick; age_start a
  transcript_tool a 640; procs a running
  quiet p tick
  eq 1 "$(calls '^agent prompt pf-a')" "wait until the limit"
  transcript_tool a 700; quiet p tick
  eq running "$(status a)"; eq 2 "$(calls '^agent prompt pf-a')" "one nudge after the limit"
  age_nudge a; quiet p tick
  eq park "$(status a)"; has "$(field a .park_reason)" "waiting for a command (Bash)"
}

test_command_wait_limit_can_be_removed() {
  export PEFLEET_STALL_SECS=600 PEFLEET_STALL_COMMAND_SECS=0
  quiet p add a "A"; behave a working
  quiet p tick; age_start a
  transcript_tool a 2900; procs a running
  quiet p tick
  eq running "$(status a)"; eq 1 "$(calls '^agent prompt pf-a')"
}

test_command_wait_distinction_can_be_disabled() {
  export PEFLEET_STALL_SECS=600 PEFLEET_COMMAND_WAIT=0
  quiet p add a "A"; behave a working
  quiet p tick; age_start a
  transcript_tool a 700; procs a running
  quiet p tick
  eq 2 "$(calls '^agent prompt pf-a')"
}

test_command_wait_mark_is_cleared_when_transcript_moves() {
  export PEFLEET_STALL_SECS=600
  quiet p add a "A"; behave a working
  quiet p tick; age_start a
  transcript_tool a 700; procs a running
  quiet p tick; eq "Bash" "$(field a .command_wait)"
  transcript_tool a 5 resolved
  case "$(p list | grep '^a ')" in *"waiting for a command"*) fail "once the transcript has moved, the old mark is not shown even before the next round" ;; esac
  quiet p tick
  eq "null" "$(field a .command_wait)" "the mark is cleared once the transcript moves"
}

test_timeout_still_parks_command_waiting_worker() {
  export PEFLEET_STALL_SECS=1
  quiet p add a "A" --timeout-min 0; behave a working
  quiet p tick
  transcript_tool a 5; procs a running
  sleep 1; quiet p tick
  eq park "$(status a)"; has "$(field a .park_reason)" "timed out"
}

test_blocked_agent_is_parked_even_if_command_is_running() {
  export PEFLEET_STALL_SECS=600
  quiet p add a "A"; behave a blocked
  quiet p tick; age_start a
  transcript_tool a 700; procs a running
  quiet p tick
  eq park "$(status a)"; eq 1 "$(calls '^agent prompt pf-a')" "nothing is sent to an agent that waits at a dialog"
  has "$(field a .park_reason)" "an approval or an answer"
}

test_worker_that_waits_for_the_model_is_not_nudged() {
  export PEFLEET_STALL_SECS=600
  quiet p add a "A"; behave a working
  quiet p tick; age_start a
  transcript_tool a 700 resolved
  local file; file="$(transcript_dir a)/session-a.jsonl"
  jq -cn '{type: "api-request", timestamp: (now - 700 | floor | todate)}' >> "$file"
  quiet p tick; quiet p tick
  eq running "$(status a)"; eq 1 "$(calls '^agent prompt pf-a')" "no nudge while waiting for the model"
  has "$(p list | grep '^a ')" "waiting for the model"
  eq 1 "$(grep -c 'the worker is waiting for the model' "$PEFLEET_HOME/pefleet.log")" "logged only once"
  jq -cn '{type: "assistant", timestamp: (now - 690 | floor | todate), message: {role: "assistant", content: [{type: "text", text: "ok"}]}}' >> "$file"
  quiet p tick
  eq 2 "$(calls '^agent prompt pf-a')" "a stall once the model has answered"
  eq "null" "$(field a .command_wait)"
}

# Write a made-up transcript of a worker that started a command in the background and ended its turn.
# Usage: transcript_background <id> <seconds> [notified|stopped]   With the third argument, the command has ended
transcript_background() {
  local id="$1" age="$2" ended="${3:-}" dir
  dir=$(transcript_dir "$id"); mkdir -p "$dir"
  jq -cn --arg id "$id" --arg tok "$(field "$id" .token)" --argjson age "$age" --arg e "$ended" '
    def ts($a): (now - $a | floor | todate | sub("Z$"; ".000Z"));
    {type: "user", timestamp: ts($age + 30), message: {role: "user", content: "request `\($id)` and `\($tok)`"}},
    {type: "assistant", timestamp: ts($age + 1), message: {role: "assistant", content: [{type: "tool_use", id: "toolu_fixture_1", name: "Bash", input: {command: "make slow-check", run_in_background: true}}]}},
    {type: "user", timestamp: ts($age), toolUseResult: {stdout: "", backgroundTaskId: "bfixture1"},
     message: {role: "user", content: [{type: "tool_result", tool_use_id: "toolu_fixture_1", content: "Command running in background with ID: bfixture1"}]}},
    (if $e == "notified" then {type: "queue-operation", timestamp: ts($age), content: "<task-notification>\n<task-id>bfixture1</task-id>"}
     elif $e == "stopped" then
       {type: "assistant", timestamp: ts($age), message: {role: "assistant", content: [{type: "tool_use", id: "toolu_fixture_2", name: "TaskStop", input: {task_id: "bfixture1"}}]}},
       {type: "user", timestamp: ts($age), message: {role: "user", content: [{type: "tool_result", tool_use_id: "toolu_fixture_2", content: "ok"}]}}
     else empty end)' > "$dir/session-$id.jsonl"
}

test_idle_worker_with_a_background_command_is_not_nudged() {
  export PEFLEET_IDLE_GRACE_SECS=60
  quiet p add a "A"; behave a silent
  quiet p tick; age_start a
  transcript_background a 700; procs a running
  quiet p tick; quiet p tick
  eq running "$(status a)"; eq 1 "$(calls '^agent prompt pf-a')"
  has "$(p list | grep '^a ')" "waiting for a command (in the background)"
  eq 1 "$(grep -c 'waiting for a command' "$PEFLEET_HOME/pefleet.log")" "logged only once"
}

test_busy_worker_with_a_background_command_is_not_nudged() {
  export PEFLEET_STALL_SECS=600
  quiet p add a "A"; behave a working
  quiet p tick; age_start a
  transcript_background a 700; procs a running
  quiet p tick; eq 1 "$(calls '^agent prompt pf-a')"
  transcript_background a 700 notified; quiet p tick
  eq 2 "$(calls '^agent prompt pf-a')" "a stall once the command has ended"
}

terminal_test_background_command_needs_both_signs() {
  export PEFLEET_IDLE_GRACE_SECS=60 PEFLEET_MAX_PARALLEL=4
  local g; for g in a b c d; do quiet p add "$g" "G"; behave "$g" silent; done
  quiet p tick; for g in a b c d; do age_start "$g"; done
  transcript_background a 700 notified; transcript_background b 700 stopped
  transcript_tool c 700 resolved; transcript_background d 700
  for g in a b c d; do procs "$g" running; done; rm "$STUB/procinfo/$(field d .pane)"
  quiet p tick
  eq 2 "$(calls '^agent prompt pf-a')" "the command has ended by itself"
  eq 2 "$(calls '^agent prompt pf-b')" "the worker has stopped the command"
  eq 2 "$(calls '^agent prompt pf-c')" "a helper process alone is no command"
  eq 2 "$(calls '^agent prompt pf-d')" "the processes are unknown"
}

test_background_command_that_never_ends_is_a_stall() {
  export PEFLEET_IDLE_GRACE_SECS=60 PEFLEET_STALL_COMMAND_SECS=650
  quiet p add a "A"; behave a silent
  quiet p tick; age_start a
  transcript_background a 700; procs a running
  quiet p tick; eq 2 "$(calls '^agent prompt pf-a')"
  age_nudge a; quiet p tick; eq park "$(status a)"
}

# A worker that has declared completion but still looks busy
declared_but_busy() {
  quiet p add "$1" "A"; behave "$1" working; quiet p tick; age_start "$1"
  echo "⏺ PEFLEET_DONE: $1 $(cat "$STUB/token.pf-$1")" >> "$STUB/out/pf-$1"
}

test_declaration_counts_when_the_worker_only_looks_busy() {
  export PEFLEET_IDLE_GRACE_SECS=60
  declared_but_busy a; transcript_tool a 100 resolved; procs a running
  quiet p tick; eq "done" "$(status a)" "a helper process does not keep the goal open"
}

test_declaration_waits_while_there_are_signs_of_work() {
  export PEFLEET_IDLE_GRACE_SECS=60 PEFLEET_STALL_SECS=600
  declared_but_busy a; transcript_tool a 5 resolved; quiet p tick
  eq running "$(status a)" "something was recorded a moment ago"
  transcript_tool a 100; quiet p tick
  eq running "$(status a)" "a tool call has no result yet"
  transcript_background a 100; quiet p tick
  eq running "$(status a)" "a background command has not ended"
}

# --- Decisions made while a check runs ---
# A check that tells that it has started, and then waits until the test lets it go. $1: how it ends
slow_check() { echo "touch '$T/started'; until [ -e '$T/go' ]; do sleep 0.1; done; $1" | ext slow; }
two_steps() { steps_file '[{"name": "impl", "prompt": "I", "checks": ["slow"]}, {"name": "two", "prompt": "T"}]'; }
# Start a command, act once its check runs, and let the check end. Usage: during_check "<command>" <action...>
during_check() {
  local pid
  # shellcheck disable=SC2086
  quiet p $1 & pid=$!; shift
  wait_until test -e "$T/started" || fail "the check did not start"
  quiet "$@"; touch "$T/go"; wait "$pid"
}

test_done_during_a_check_stands() {
  local end
  local sent=0
  for end in 'exit 0' 'echo no; exit 10' 'echo no; exit 20' 'exit 30' 'exit 1'; do
    rm -f "$T/started" "$T/go"; slow_check "$end"
    quiet p add a "A" --steps-file "$(two_steps)"; quiet p tick
    during_check tick p "done" a
    eq "done" "$(status a)" "after $end"; eq null "$(field a .step)"
    sent=$((sent + 1)); eq "$sent" "$(calls '^agent prompt pf-a')" "nothing more is sent after $end"
    quiet p rm a
  done
}

test_reset_during_a_check_starts_over() {
  slow_check 'exit 0'; quiet p add a "A" --steps-file "$(two_steps)"; quiet p tick
  during_check tick p reset a
  eq null "$(field a .step)" "still at the first step"
}

test_two_accepts_advance_one_step() {
  echo 'exit 20' | ext slow
  quiet p add a "A" --steps-file "$(two_steps)"; quiet p tick; quiet p tick; eq park "$(status a)"
  slow_check 'exit 0'; during_check "accept a" p "done" a
  eq "done" "$(status a)" "the later decision of the person stands"
}

test_done_goal_keeps_its_resources_until_its_check_has_ended() {
  local pid; slow_check 'exit 0'
  quiet p add a "A" --steps-file "$(two_steps)" --resources db; quiet p tick
  quiet p add b "B" --resources db
  quiet p tick & pid=$!
  wait_until test -e "$T/started" || fail "the check did not start"
  ok quiet p "done" a; eq "done" "$(status a)"
  quiet p tick; eq pending "$(status b)" "the check of a still uses the database"
  has "$(ng p rm a 2>&1)" "still runs"; eq "done" "$(status a)"
  touch "$T/go"; wait "$pid"
  eq null "$(field a .check_run)"; eq running "$(status b)" "it is free now"
}

test_worker_that_asks_for_a_person_during_a_check_stops_the_goal() {
  slow_check 'exit 0'; quiet p add a "A" --steps-file "$(two_steps)"; quiet p tick
  # shellcheck disable=SC2329  # during_check calls it
  ask() { worker_says a "PEFLEET_NEED_HUMAN: $(field a .token) the numbers are wrong"; }
  during_check tick ask
  eq park "$(status a)"; has "$(field a .park_reason)" "the numbers are wrong"; eq null "$(field a .step)"
}

test_what_a_check_did_is_in_the_log_although_its_goal_is_done() {
  slow_check 'echo "moved it"; exit 0'; quiet p add a "A" --steps-file "$(two_steps)"; quiet p tick
  during_check tick p "done" a; has "$(plog)" "CHECK a: slow: moved it"
  rm -f "${T:?}/started" "${T:?}/go"; echo 'exit 20' | ext slow
  quiet p add b "B" --steps-file "$(two_steps)"; quiet p tick; quiet p tick; eq park "$(status b)"
  slow_check 'echo "moved it"; exit 0'; during_check "accept b" p "done" b
  eq "done" "$(status b)"; eq null "$(field b .step)"; has "$(plog)" "CHECK b: slow: moved it"
  eq 1 "$(plog | grep -c "CHECK b: slow: moved it")"
}

test_done_during_a_check_warns_about_a_busy_worker() {
  slow_check 'exit 0'; quiet p add a "A" --steps-file "$(two_steps)" --resources db; quiet p tick
  # shellcheck disable=SC2329  # during_check calls it
  finish_busy() { echo "working 50" > "$STUB/agents/pf-a"; p "done" a; }
  during_check tick finish_busy
  has "$(plog)" "WARN a: its worker pf-a is still working, but these resources will be free when the check slow has ended: db. Stop"
}

test_goal_that_is_damaged_during_a_check_can_be_removed() {
  slow_check 'exit 0'; quiet p add a "A" --steps-file "$(two_steps)"; quiet p tick
  # shellcheck disable=SC2329  # during_check calls it
  damage() { jq '.goals[0].timeout_min = true' "$PEFLEET_HOME/queue.json" > "$T/q.tmp" && mv "$T/q.tmp" "$PEFLEET_HOME/queue.json"; }
  during_check tick damage
  has "$(plog)" "cannot read queue.json: a: timeout_min"
  ok quiet p "done" a; ok quiet p rm a
  : > "$PEFLEET_HOME/pefleet.log"   # the crash was expected
}

# --- What the answer of a check stands for ---
test_only_the_check_that_could_not_answer_is_asked_again() {
  echo 'echo run >> "$PEFLEET_GOAL_STATE/first"' | ext first
  echo 'echo run >> "$PEFLEET_GOAL_STATE/later"; test -e "$PEFLEET_HOME/ready" || exit 30' | ext later
  quiet p add a "A" --steps-file "$(checked '["first", "later", "first"]')"; quiet p tick
  quiet p tick; quiet p tick; eq running "$(status a)"
  eq 1 "$(grep -c run "$PEFLEET_HOME/goals/a/first")" "it has passed"
  eq 2 "$(grep -c run "$PEFLEET_HOME/goals/a/later")"
  touch "$PEFLEET_HOME/ready"; quiet p tick
  eq "done" "$(status a)"; eq 2 "$(grep -c run "$PEFLEET_HOME/goals/a/first")"
}

test_check_is_repeated_if_the_work_changes_and_parks_the_third_time() {
  setup_repo; echo 'echo run >> "$PEFLEET_GOAL_STATE/runs"; git commit -q --allow-empty -m more' | ext commits
  quiet p add a "A" --steps-file "$(checked '["commits"]')"; quiet p tick
  quiet p tick; eq running "$(status a)"; eq 1 "$(field a .check_moves)"; has "$(plog)" "has changed while it was checked"
  quiet p tick; eq running "$(status a)"
  quiet p tick; eq park "$(status a)"; has "$(field a .park_reason)" "changed 3 times"
  eq 3 "$(grep -c run "$PEFLEET_HOME/goals/a/runs")"
  has "$(ng p accept a 2>&1)" "has changed while it was checked"; eq park "$(status a)"
}

test_uncommitted_changes_of_a_check_are_logged() {
  setup_repo; echo 'echo report > report.txt' | ext reports
  quiet p add a "A" --steps-file "$(checked '["reports"]')"; quiet p tick
  quiet p tick; eq "done" "$(status a)"; has "$(plog)" "WARN a: after the check reports"
}

# --- Findings of a review ---
test_declaration_before_the_nudge_does_not_count() {
  export PEFLEET_IDLE_GRACE_SECS=60
  quiet p add a "A" --artifact out.txt; quiet p tick; behave a working; quiet p tick
  eq 1 "$(field a .nudges)"
  age_start a; age_nudge a; transcript_tool a 100 resolved; echo partial > out.txt
  quiet p tick; eq running "$(status a)"
}

test_recorded_branch_does_not_block_the_queue() {
  setup_repo; export PEFLEET_BRANCH_PREFIX=_wip/+
  quiet p add a "A"; behave a working; quiet p tick; eq running "$(status a)"
  ok quiet p check; ok quiet p tick
  has "$(p add b "B" --branch _wip/+a 2>&1)" "malformed branch"
}

test_branch_of_an_unfinished_goal_is_refused() {
  setup_repo; quiet p add a "A"
  has "$(p add b "B" --branch pefleet/a 2>&1)" "several goals use the branch pefleet/a: a, b"
  quiet p "done" a; ok quiet p add b "B" --branch pefleet/a
}

test_accept_works_while_the_worker_only_looks_busy() {
  export PEFLEET_IDLE_GRACE_SECS=60; echo 'exit 20' | ext slow
  quiet p add a "A" --steps-file "$(two_steps)"; behave a working; quiet p tick; age_start a
  echo "⏺ PEFLEET_DONE: a $(field a .token)" >> "$STUB/out/pf-a"
  transcript_tool a 100 resolved; quiet p tick; eq park "$(status a)"
  echo 'exit 0' | ext slow
  ok quiet p accept a
}

test_base_of_an_existing_branch() {
  setup_repo; local sha; sha=$(git rev-parse HEAD)
  git checkout -q -b feature; git commit -q --allow-empty -m more; git checkout -q -
  echo 'See {{base}}.' | home_file prompts/r.md
  quiet p add a "A" --branch feature --steps-file "$(steps_file '[{"name": "r", "prompt_file": "r.md"}]')"
  quiet p tick; has "$(last_request a)" "See $sha."
}

test_placeholder_without_a_value_parks() {
  echo 'See {{base}}.' | home_file prompts/r.md
  quiet p add a "A" --steps-file "$(steps_file '[{"name": "r", "prompt_file": "r.md"}]')"
  quiet p tick; eq park "$(status a)"; has "$(field a .park_reason)" "uses {{base}}"
}

test_new_worker_after_a_step_on_another_branch() {
  setup_repo
  quiet p add a "A" --steps-file "$(steps_file '[{"name": "split", "prompt": "S", "any_branch": true}, {"name": "g", "type": "gate"}, {"name": "fix", "prompt": "F"}]')"
  behave a branch:part-1; quiet p tick; quiet p tick; eq gate "$(status a)"
  rm "$STUB/agents/pf-a"; behave a working; quiet p approve a; quiet p tick
  eq running "$(status a)"; has "$(last_request a)" "switch back to pefleet/a first"
}

test_control_characters_of_a_check_are_dropped() {
  echo 'printf "\033[31mred\033[0m\rnext\033[201~ caf\303\251"; exit 20' | ext slow
  quiet p add a "A" --steps-file "$(two_steps)"; quiet p tick; quiet p tick
  eq "the check slow needs a person: red next café" "$(field a '.park_reason | sub(" +$"; "")')"
}

test_exit_code_124_of_a_check_is_not_a_timeout() {
  echo 'exit 124' | ext slow
  quiet p add a "A" --steps-file "$(two_steps)"; quiet p tick; quiet p tick
  has "$(field a .park_reason)" "it is broken"
}

test_check_leaves_no_process_behind() {
  echo "sleep 60 & echo \$! > '$T/child'; exit 0" | ext slow
  quiet p add a "A" --steps-file "$(two_steps)"; quiet p tick; quiet p tick
  ok test -s "$T/child"; sleep 0.5; ng kill -0 "$(cat "$T/child")" 2>/dev/null
}

# --- Agents in the background ---
# Like transcript_background, but the worker has started another agent. $3: "ended" once it is finished
transcript_agent() {
  local id="$1" age="$2" ended="${3:-}" type="${4:-reviewer}" dir
  dir=$(transcript_dir "$id"); mkdir -p "$dir"
  jq -cn --arg id "$id" --arg tok "$(field "$id" .token)" --argjson age "$age" --arg e "$ended" --arg type "$type" '
    def ts($a): (now - $a | floor | todate | sub("Z$"; ".000Z"));
    {type: "user", timestamp: ts($age + 30), message: {role: "user", content: "request `\($id)` and `\($tok)`"}},
    {type: "assistant", timestamp: ts($age + 1), message: {role: "assistant", content: [{type: "tool_use", id: "toolu_fixture_1", name: "Agent", input: {subagent_type: $type, prompt: "look"}}]}},
    {type: "user", timestamp: ts($age), toolUseResult: {isAsync: true, status: "async_launched", agentId: "afixture1"},
     message: {role: "user", content: [{type: "tool_result", tool_use_id: "toolu_fixture_1", content: "launched"}]}},
    (if $e == "ended" then {type: "queue-operation", timestamp: ts($age), content: "<task-notification>\n<task-id>afixture1</task-id>"} else empty end)' > "$dir/session-$id.jsonl"
}

test_worker_waiting_for_an_agent_is_not_nudged() {
  export PEFLEET_IDLE_GRACE_SECS=60
  quiet p add a "A"; behave a silent; quiet p tick; age_start a
  transcript_agent a 700; quiet p tick
  eq 1 "$(calls '^agent prompt pf-a')"; has "$(p list)" "waiting for a command (an agent in the background)"
  transcript_agent a 700 ended; quiet p tick
  eq 2 "$(calls '^agent prompt pf-a')" "a stall once the agent has ended"
}

test_agent_that_never_ends_is_a_stall() {
  export PEFLEET_IDLE_GRACE_SECS=60 PEFLEET_STALL_COMMAND_SECS=600
  quiet p add a "A"; behave a silent; quiet p tick; age_start a
  transcript_agent a 700; quiet p tick; eq 2 "$(calls '^agent prompt pf-a')"
}

test_declaration_of_a_busy_worker_waits_for_its_agent() {
  export PEFLEET_IDLE_GRACE_SECS=60 PEFLEET_STALL_SECS=600
  declared_but_busy a; transcript_agent a 100; quiet p tick; eq running "$(status a)"
  transcript_agent a 100 ended; quiet p tick; eq "done" "$(status a)"
}

test_declaration_of_an_idle_worker_waits_for_its_agent() {
  quiet p add a "A"; behave a working; quiet p tick; finish a
  transcript_agent a 5; quiet p tick; eq running "$(status a)" "the agent is still running"
  age_start a; transcript_agent a 1900; quiet p tick; eq "done" "$(status a)" "the agent is taken for lost"
}

test_parked_goal_is_not_ready_while_an_agent_runs() {
  quiet p add a "A"; behave a human; quiet p tick; quiet p tick; eq park "$(status a)"
  finish a; transcript_agent a 5; ng quiet p accept a
  transcript_agent a 5 ended; ok quiet p accept a
}

test_agent_that_gets_another_message_is_running_again() {
  export PEFLEET_IDLE_GRACE_SECS=60
  quiet p add a "A"; behave a silent; quiet p tick; age_start a
  transcript_agent a 700 ended
  jq -cn '{type: "user", timestamp: (now - 700 | floor | todate), toolUseResult: {success: true, resumedAgentId: "afixture1"}}' >> "$(transcript_dir a)/session-a.jsonl"
  quiet p tick; eq 1 "$(calls '^agent prompt pf-a')"
}

# --- Shipped extensions and pipelines ---
test_placeholders_in_artifacts_and_target() {
  setup_repo; git init -q --bare "$T/remote.git"; git remote add origin "$T/remote.git"; git push -q origin main:trunk; git fetch -q
  echo 'To {{target}}.' | home_file prompts/t.md
  quiet p add a "A" --base origin/trunk --steps-file "$(steps_file '[{"name": "x", "prompt_file": "t.md", "done_when": {"artifacts": ["{{state}}/{{id}}.md"]}}]')"
  quiet p add b "B" --steps-file "$(steps_file '[{"name": "x", "prompt_file": "t.md"}]')"
  quiet p tick; has "$(last_request a)" "To trunk."; has "$(last_request b)" "To main."
  quiet p tick; eq running "$(status a)"; has "$(last_request a)" "goals/a/a.md"; ng grep -q -F '{{' "$STUB/out/pf-a"
  touch "$PEFLEET_HOME/goals/a/a.md"; quiet p tick; eq "done" "$(status a)"
}

test_target_is_settled_when_the_worktree_is_created() {
  setup_repo; echo 'To {{target}}.' | home_file prompts/t.md; git branch feat; git worktree add -q "$T/linked" feat
  local s; s=$(steps_file '[{"name": "x", "prompt_file": "t.md"}, {"name": "y", "prompt_file": "t.md"}]')
  quiet p add a "A" --steps-file "$s"; quiet p add b "B" --cwd "$T/linked" --steps-file "$s"
  quiet p tick; has "$(last_request b)" "To feat."
  git switch -q -c other; quiet p tick; eq 1 "$(field a .step)"; has "$(last_request a)" "To main."
}

test_target_has_to_be_a_branch() {
  setup_repo; echo 'To {{target}}.' | home_file prompts/t.md; git tag v1
  git remote add origin "$T/none"; git remote add release "$T/none"; git update-ref refs/remotes/origin/release/1.0 main
  local s; s=$(steps_file '[{"name": "x", "prompt_file": "t.md"}]')
  quiet p add a "A" --base v1 --steps-file "$s"; quiet p tick
  eq park "$(status a)"; has "$(field a .park_reason)" "the goal has none"
  eq release/1.0 "$(quiet p add b "B" --base origin/release/1.0 --steps-file "$s"; quiet p tick; field b .target)"
}

test_reached_commit_is_that_of_the_goals_branch() {
  setup_repo; quiet p add a "A" --steps-file "$(steps_file '[{"name": "x", "prompt": "x", "any_branch": true}, {"name": "g", "type": "gate"}]')"
  behave a working; quiet p tick; ( cd "$WT/a" && echo 1 > 1.txt && git add . && git commit -qm 1 && git switch -q -c part HEAD~1 ); finish a; quiet p tick
  eq "$(git rev-parse pefleet/a)" "$(field a .reached.g.commit)"
}

test_home_with_an_ampersand() {
  mkdir -p "$T/a & b"; export PEFLEET_HOME="$T/a & b/state"; p init >/dev/null; setup_repo
  quiet p add a "A" --steps-file "$(steps_file '[{"name": "x", "prompt": "x", "done_when": {"artifacts": ["{{state}}/a.md"]}}]')"
  quiet p tick; mkdir -p "$PEFLEET_HOME/goals/a"; touch "$PEFLEET_HOME/goals/a/a.md"
  quiet p tick; eq "done" "$(status a)"
}

# --- Shipped extensions and pipelines ---
# Run a shipped extension for the goal a. Sets OUT and RC
run_ext() {
  OUT=$(cd "$WT/a" && PEFLEET_GH="$ROOT/tests/fake-gh" PEFLEET_GOAL_ID=a PEFLEET_GOAL_STATE="$PEFLEET_HOME/goals/a" \
    PEFLEET_GOAL_BRANCH=pefleet/a PEFLEET_GOAL_BASE="$(field a .base_commit)" PEFLEET_GOAL_TRANSCRIPT="${TRANSCRIPT:-}" \
    PEFLEET_STEP_STARTED_AT="${STARTED:-0}" PEFLEET_ERRAND_KEY="${ERRAND:-}" PEFLEET_GITHUB_RETRY_SECS=0 "$ROOT/extensions/$1" 2>&1); RC=$?
}
answers() { eq "$1" "$RC" "exit code ($OUT)"; [ -z "${2:-}" ] || has "$OUT" "$2"; }
# The goal a with two commits on its branch: one.txt and ui/two.txt
goal_with_work() {
  setup_repo; quiet p add a "A"; behave a working; quiet p tick
  ( cd "$WT/a" && mkdir ui && echo 1 > one.txt && git add . && git commit -qm one && echo 2 > ui/two.txt && git add . && git commit -qm two )
  S="$PEFLEET_HOME/goals/a"; mkdir -p "$S"
}
segment() { jq -n --arg n "$1" --arg b "$2" --arg base "$3" '{name: $n, branch: $b, base: $base, releasable_why: "w"}'; }
segments() { printf '%s\n' "$@" | jq -s '{segments: .}' > "$S/segments.json"; }
# $1 branch, $2 number, $3 state, $4 body
pull() {
  [ -e "$STUB/gh.json" ] || echo '[]' > "$STUB/gh.json"
  jq --arg b "$1" --arg u "https://github.invalid/pull/$2" --arg s "${3:-OPEN}" --arg body "${4:-}" --arg oid "$(git rev-parse "$1")" \
    '. + [{branch: $b, url: $u, state: $s, isDraft: true, headRefOid: $oid, baseRefName: "main", body: $body}]' "$STUB/gh.json" > "$T/gh" && mv "$T/gh" "$STUB/gh.json"
}
# Change a pull request. $1: number, $2: jq filter
change_pull() { jq "map(if (.url | endswith(\"/$1\")) then $2 else . end)" "$STUB/gh.json" > "$T/gh" && mv "$T/gh" "$STUB/gh.json"; }
# The prs.json that github/pr would write for the pull requests as they are now
write_prs() { jq 'map({branch, url, state, isDraft, headRefOid, baseRefName})' "$STUB/gh.json" > "$S/prs.json"; }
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

# A check of a pull request. $1: name, $2: conclusion (empty: still running), $3: start, $4: event
check_run() {
  jq -cn --arg n "$1" --arg c "$2" --arg s "${3:-2026-01-01T00:00:00Z}" --arg e "${4:-pull_request}" \
    '{__typename: "CheckRun", name: $n, status: (if $c == "" then "IN_PROGRESS" else "COMPLETED" end), conclusion: (if $c == "" then null else $c end),
      startedAt: $s, detailsUrl: "https://ci.invalid/\($n)", checkSuite: {workflowRun: {event: $e, workflow: {name: "w"}}}}'
}
check_status() { jq -cn --arg n "$1" --arg s "$2" '{__typename: "StatusContext", context: $n, state: $s, targetUrl: "https://status.invalid/\($n)", createdAt: "2026-01-01T00:00:00Z"}'; }
# Give a pull request checks. $1: number, $2...: checks
set_checks() { local n="$1"; shift; change_pull "$n" ".checks = [$(IFS=,; echo "$*")]"; }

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
  goal_with_work; transcript_agent a 100; TRANSCRIPT="$(transcript_dir a)/session-a.jsonl"
  run_ext review/ran; answers 0
  STARTED=$(date +%s); run_ext review/ran; answers 10 "in this step"
  STARTED=0; export PEFLEET_REVIEW_AGENT=reviewer; run_ext review/ran; answers 0
  export PEFLEET_REVIEW_AGENT=other; run_ext review/ran; answers 10 "No other agent"
  unset PEFLEET_REVIEW_AGENT
  jq -cn '{type: "user", message: {content: [{type: "tool_result", tool_use_id: "toolu_fixture_1", is_error: true}]}}' >> "$TRANSCRIPT"
  run_ext review/ran; answers 10 "No agent"
  transcript a 5; run_ext review/ran; answers 10 "No agent"
  TRANSCRIPT=""; run_ext review/ran; answers 20
}

test_shipped_pipelines_are_valid() {
  setup_repo; local f name n=0
  for f in "$ROOT"/pipelines/*.json; do
    name=$(basename "$f" .json); n=$((n + 1)); ok quiet p add "g$n" "G" --pipeline "$name"
  done
  ok quiet p check
}

# --- Watching goals that wait, and errands ----------------------------------------
# A goal with a work step and a gate that is watched by "ci". $1: ID, $2: more keys of the work step,
# $3: more keys of the gate, $4: steps after it, $5...: arguments for add
add_watched() {
  local id="$1" steps="[{\"name\": \"impl\", \"prompt\": \"IMPL\"${2:-}}, {\"name\": \"review\", \"type\": \"gate\", \"watch\": [\"ci\"]${3:-}}${4:-}]"
  shift; shift; shift; shift
  quiet p add "$id" "goal $id" "$@" --steps-file "$(steps_file "$steps")"
}
# The watcher "ci" counts its runs, and then does what the test says
ci() { { echo "echo x >> '$T/looks.'\$PEFLEET_GOAL_ID"; cat; } | ext ci; }
looks() { cat "$T/looks.$1" 2>/dev/null | wc -l | tr -d ' '; }
broken_build() { echo 'printf "ci:1\nThe build fails\n"; exit 10' | ci; }
# Bring a goal to its gate with a watcher that finds nothing. The worker is idle then.
at_watched_gate() {
  export PEFLEET_WATCH_SECS=0
  echo 'exit 0' | ci; add_watched "$@"; quiet p tick; quiet p tick; eq gate "$(status "$1")"
}
# The same, and the worker is busy with an errand
on_errand() { at_watched_gate "$@"; broken_build; behave "$1" working; quiet p tick; eq ci:1 "$(field "$1" .errand.key)"; }
prompts() { calls "^agent prompt pf-$1"; }
notices() { cat "$STUB/notify.log" 2>/dev/null | grep -c -- "${1:-}" || true; }
set_queue() { jq "$1" "$PEFLEET_HOME/queue.json" > "$T/q.tmp" && mv "$T/q.tmp" "$PEFLEET_HOME/queue.json"; }

test_watch_is_validated() {
  local gate
  add_watched a; eq "" "$(field a .id)" "the watcher has to exist"
  echo 'exit 0' | ci
  for gate in '"watch": "ci"' '"watch": ["../x"]' '"watch": [1]' '"watch": ["ci"], "watch_checks": [{"run": "ci", "on_fail": "no"}]' \
      '"watch": ["ci"], "watch_checks": "ci"' '"watch_checks": ["ci"]' '"watch": ["ci"], "watch_checks": ["absent"]' '"watch": ["absent"]'; do
    gate="[{\"name\": \"i\", \"prompt\": \"I\"}, {\"name\": \"g\", \"type\": \"gate\", $gate}]"
    ng quiet p add b "B" --steps-file "$(steps_file "$gate")"
  done
  ng quiet p add b "B" --steps-file "$(steps_file '[{"name": "i", "prompt": "I", "watch": ["ci"]}]')"
  add_watched a "" ', "watch_checks": ["ci", {"run": "ci", "on_fail": "warn"}]'; eq pending "$(status a)"
  ok quiet p check
}

test_errand_fixes_what_a_watcher_found() {
  export PEFLEET_WATCH_SECS=0
  echo 'test -e fixed.txt || { printf "conflict:1\nMerge main\n\nIt conflicts in a.txt\n"; exit 10; }' | ci
  add_watched a; quiet p tick; behave a make:fixed.txt; echo 'Be brief.' | home_file rules/all.md
  quiet p tick; eq gate "$(status a)"; eq conflict:1 "$(field a .errand.key)"
  has "$(p list)" "working on an errand from ci: Merge main"
  has "$(last_request a)" "not a step of the goal"; has "$(last_request a)" "> It conflicts in a.txt"; has "$(last_request a)" "Be brief."
  quiet p tick; eq gate "$(status a)"; eq null "$(field a .errand)"; eq "done" "$(field a '.errands[0].result')"
  quiet p tick; eq 2 "$(prompts a)"; eq 1 "$(notices)" "only the gate itself was announced"
  quiet p approve a; eq "done" "$(status a)"
}

test_errand_has_its_own_checks_and_the_permissions_of_earlier_steps() {
  setup_repo; export PEFLEET_WATCH_SECS=0
  echo 'echo "$PEFLEET_STEP $PEFLEET_ERRAND_KEY" > "$PEFLEET_GOAL_STATE/seen"; test -e ok.txt || { echo "please create ok.txt"; exit 10; }' | ext verify
  echo 'test -e fixed.txt || { printf "k\nFix it\n"; exit 10; }' | ci
  add_watched a ', "push": true, "any_branch": true' ', "watch_checks": ["verify"]'
  quiet p tick; behave a commit:fixed.txt; quiet p tick
  has "$(last_request a)" "You may push"; has "$(last_request a)" "switch to other branches"
  behave a commit:ok.txt; quiet p tick
  has "$(last_request a)" "please create ok.txt"; ok has_field a .errand; eq "review k" "$(cat "$PEFLEET_HOME/goals/a/seen")"
  quiet p tick; eq null "$(field a .errand)"; eq 3 "$(tokens a)"; eq gate "$(status a)"
  eq "$(git -C "$WT/a" rev-parse HEAD)" "$(p gates | jq -r .commit)" "a review tool sees the fix"
}

test_errand_must_not_push_unless_an_earlier_step_could() {
  setup_repo; on_errand a "" "" ', {"name": "pr", "prompt": "P", "push": true, "any_branch": true}'
  has "$(last_request a)" "Do not push"; has "$(last_request a)" "Do not switch branches"
}

test_failing_watch_check_ends_the_errand_or_warns() {
  echo 'echo "still bad"; exit 10' | ext verify
  at_watched_gate a "" ', "watch_checks": ["verify"]'; broken_build
  quiet p tick; quiet p tick; quiet p tick
  eq failed "$(field a '.errands[0].result')"; eq gate "$(status a)"; has "$(p list)" "still bad"; eq 3 "$(prompts a)"
  quiet p rm a; rm "$STUB/agents/pf-a"
  at_watched_gate a "" ', "watch_checks": [{"run": "verify", "on_fail": "warn"}]'; broken_build
  quiet p tick; quiet p tick; quiet p tick
  eq "done" "$(field a '.errands[0].result')"; has "$(p list)" "warnings from verify"
}

test_same_key_is_sent_once_and_reported_once() {
  at_watched_gate a; broken_build
  quiet p tick; quiet p tick; quiet p tick; quiet p tick; quiet p tick
  eq 2 "$(prompts a)"; eq 1 "$(notices 'needs a person')"; has "$(p list)" "an errand did not fix this: The build fails"
  echo 'exit 0' | ci; quiet p tick; ng grep -q "did not fix" <<<"$(p list)"
  quiet p reject a "again"; quiet p tick; broken_build; quiet p tick; quiet p tick
  eq gate "$(status a)"; eq 3 "$(prompts a)" "the key is remembered across a rejection"; eq 1 "$(notices 'needs a person')"
  echo 'printf "ci:2\nAnother one\n"; exit 10' | ci; quiet p tick; eq 4 "$(prompts a)"
}

test_approve_waits_for_the_errand() {
  on_errand a
  has "$(p approve a 2>&1)" "on an errand from ci"; eq gate "$(status a)"
  eq true "$(p gates | jq .errand)"
  finish a; echo 'exit 0' | ci; quiet p tick; ok quiet p approve a; eq "done" "$(status a)"
}

terminal_test_reject_cancels_the_errand() {
  on_errand a; local old; old=$(cat "$STUB/token.pf-a")
  quiet p reject a "use another index"
  eq waiting "$(status a)"; eq null "$(field a .errand)"; eq cancelled "$(field a '.errands[0].result')"
  finish a; quiet p tick; eq running "$(status a)"; eq 0 "$(field a .step)"
  has "$(last_request a)" "use another index"; has "$(last_request a)" "It no longer counts"
  echo "⏺ PEFLEET_DONE: a $old" >> "$STUB/out/pf-a"; echo "idle 200" > "$STUB/agents/pf-a"
  quiet p tick; eq 0 "$(field a .step)" "the old token completes nothing"
}

test_cancelled_errand_does_not_pass_for_the_step() {
  mkdir "$T/w"; at_watched_gate a "" "" "" --cwd "$T/w"; broken_build; behave a working; quiet p tick
  ok has_field a .errand; quiet p reject a "again"; finish a
  # The launch fails before the worker gets the step
  mv "$T/w" "$T/away"; quiet p tick; eq park "$(status a)"; mv "$T/away" "$T/w"
  ng quiet p accept a; eq park "$(status a)"
}

test_verdicts_during_an_errand() {
  on_errand a; verdict v "$(verdict_for a approve)"; local f; f=$(ls "$PEFLEET_HOME/verdicts/"*.json)
  quiet p tick; quiet p tick; ok test -e "$f"; eq gate "$(status a)"
  # The next finding is there already, but the approval comes first
  echo 'printf "ci:2\nMore\n"; exit 10' | ci; finish a; quiet p tick
  eq "done" "$(status a)"; eq 1 "$(applied)"; eq 0 "$(ignored)"
}

test_rejecting_verdict_cancels_the_errand() {
  on_errand a; verdict v "$(verdict_for a reject '{feedback: "not like this"}')"; quiet p tick
  eq cancelled "$(field a '.errands[0].result')"; eq running "$(status a)"; has "$(last_request a)" "not like this"
}

test_verdict_for_another_stop_does_not_wait() {
  on_errand a
  verdict old '{"goal": "a", "gate": "review", "since": 1, "verdict": "approve"}'; quiet p tick
  eq 1 "$(ignored)"
}

test_reject_during_a_watch_check_stands() {
  slow_check 'exit 0'; on_errand a "" ', "watch_checks": ["slow"]'; finish a
  during_check tick p reject a "stop"
  # The same round has already given the worker the step again
  eq running "$(status a)"; eq cancelled "$(field a '.errands[0].result')"; eq 0 "$(field a .step)"
}

test_reject_after_the_round_has_picked_the_goal() {
  slow_check 'exit 0'; export PEFLEET_TICK_SECS=60
  at_watched_gate a "" ', "watch_checks": ["slow"]'; at_watched_gate b; broken_build
  behave a working; behave b working; quiet p tick; finish a; finish b; behave b silent
  during_check tick p reject b "stop"
  eq 0 "$(field b .step)" "the finished errand does not complete the step"; eq 1 "$(field b '.feedback | length')"
}

test_approval_while_the_watcher_runs_stands() {
  at_watched_gate a "" "" ', {"name": "two", "prompt": "T"}'
  echo "touch '$T/started'; until [ -e '$T/go' ]; do sleep 0.1; done; printf 'k\nFix it\n'; exit 10" | ci
  during_check tick p approve a
  eq waiting "$(status a)"; eq null "$(field a .errand)"; eq 1 "$(prompts a)"
}

test_daemon_that_stops_during_an_errand() {
  at_watched_gate a; broken_build; behave a working
  start_run; wait_until has_field a .errand.sent_at; kill "$RUN_PID"; wait "$RUN_PID" 2>/dev/null
  start_run; sleep 2; ok kill -0 "$RUN_PID"; echo 'exit 0' | ci; finish a
  ok wait_until has_field a '.errands[0].result'; eq "done" "$(field a '.errands[0].result')"; eq 2 "$(prompts a)"
  ok wait_until test ! -e "$PEFLEET_HOME/daemon.pid"
}

terminal_test_errand_that_was_being_sent_when_the_daemon_stopped() {
  on_errand a; echo 'exit 0' | ci; set_queue ".goals[0].errand |= (.sent_at = null | .sender = $$)"
  quiet p tick; eq null "$(field a .errand.sent_at)" "another process is still sending it"
  set_queue '.goals[0].errand.at -= 100000'; quiet p tick; ok has_field a .errand.sent_at
  ( exit 0 ) & local dead=$!; wait "$dead"
  set_queue ".goals[0].errand |= (.sent_at = null | .sender = $dead)"
  start_run; ok wait_until has_field a .errand.sent_at; kill "$RUN_PID"; wait "$RUN_PID" 2>/dev/null
  set_queue ".goals[0].errand |= (.sent_at = null | .sender = $dead)"; forget_requests a
  quiet p run
  eq failed "$(field a '.errands[0].result')"; eq gate "$(status a)"; eq 2 "$(prompts a)"; eq 1 "$(notices 'errand of a failed')"
}

# The stand-in kills processes of pefleet while it gets the prompt. $1: how
killed_while_sending() {
  export PEFLEET_BACKEND=herdr; at_watched_gate a; broken_build
  printf '#!/usr/bin/env bash\n[ "$1 $2" != "agent prompt" ] || { %s; exit 1; }\nexec "%s" "$@"\n' "$1" "$ROOT/tests/fake-herdr" > "$T/herdr"
  chmod +x "$T/herdr"
  # With set -m, the round gets a process group of its own. Its PID is also that of the group
  # shellcheck disable=SC2016  # expanded by the inner bash
  ( set -m; PEFLEET_HERDR="$T/herdr" bash -c 'echo $$ > "$0/round.pid"; exec "$1" tick' "$T" "$PEFLEET" & wait $! ) >/dev/null 2>&1
}

test_process_that_is_killed_while_sending_an_errand() {
  killed_while_sending "kill -9 -- -\$(cat '$T/round.pid')"
  ok has_field a .errand; eq null "$(field a .errand.sent_at)"; ng quiet p approve a
  quiet p tick
  eq failed "$(field a '.errands[0].result')" "the next round notices"; eq 1 "$(prompts a)"; ok quiet p approve a
}

test_daemon_killed_hard_during_an_errand() {
  at_watched_gate a; broken_build; behave a working
  start_run; wait_until has_field a .errand.sent_at; kill -9 "$RUN_PID"; wait "$RUN_PID" 2>/dev/null
  echo 'exit 0' | ci; start_run; finish a; ok wait_until test ! -e "$PEFLEET_HOME/daemon.pid"
  eq "done" "$(field a '.errands[0].result')"; eq 2 "$(prompts a)"
}

test_run_does_not_end_during_an_errand() {
  on_errand a; echo 'exit 0' | ci
  start_run; sleep 2.5; ok kill -0 "$RUN_PID"; finish a
  ok wait_until test ! -e "$PEFLEET_HOME/daemon.pid"
}

test_run_stays_for_a_watched_done_goal_while_its_worker_lives() {
  at_watched_gate a; quiet p approve a; export PEFLEET_WAIT_HUMAN=1
  start_run; sleep 2.5; ok kill -0 "$RUN_PID"; rm "$STUB/agents/pf-a"
  ok wait_until test ! -e "$PEFLEET_HOME/daemon.pid"
}

# Moving the file away ends the silence: the worker is gone then, and only then the daemon ends
herdr_test_run_stays_for_a_watched_done_goal_whose_terminal_does_not_answer() {
  export PEFLEET_BACKEND=herdr
  at_watched_gate a; quiet p approve a; export PEFLEET_WAIT_HUMAN=1
  touch "$STUB/down"; rm "$STUB/agents/pf-a"; start_run; sleep 2.5; ok kill -0 "$RUN_PID"
  has "$(p list)" "not watched, because its terminal does not answer"
  mv "$STUB/down" "$T/down"; ok wait_until test ! -e "$PEFLEET_HOME/daemon.pid"
}

terminal_test_goal_is_not_watched_without_a_free_worker() {
  at_watched_gate a; local n st; n=$(looks a)
  for st in working blocked; do echo "$st 50" > "$STUB/agents/pf-a"; quiet p tick; eq "$n" "$(looks a)" "$st"; done
  rm "$STUB/agents/pf-a"; quiet p tick; eq "$n" "$(looks a)"; eq 1 "$(opened)" "no worker is started to watch"
  has "$(p list)" "not watched, because its worker is gone"
}

# Usage: errand_fails <gone|blocked|human|silent|nodeliver|timeout>
errand_fails() {
  local how="$1"
  at_watched_gate a; broken_build; behave a working
  case "$how" in human|silent|nodeliver) behave a "$how" ;; esac
  quiet p tick
  case "$how" in
    gone) rm "$STUB/agents/pf-a" ;;
    blocked) echo "blocked 70" > "$STUB/agents/pf-a" ;;
    timeout) set_queue '.goals[0].started_at -= 100000' ;;
    silent) quiet p tick; sleep 1; quiet p tick; age_nudge a; sleep 1; quiet p tick; sleep 1 ;;
  esac
  quiet p tick
  eq failed "$(field a '.errands[0].result')"; eq gate "$(status a)"; eq null "$(field a .park_reason)"
  eq 1 "$(notices 'errand of a failed')"; has "$(p list)" "its errand failed"
  echo "idle 80" > "$STUB/agents/pf-a"; ok quiet p approve a
}
terminal_test_errand_that_fails_leaves_the_goal_at_its_gate_gone() { errand_fails gone; }
terminal_test_errand_that_fails_leaves_the_goal_at_its_gate_blocked() { errand_fails blocked; }
test_errand_that_fails_leaves_the_goal_at_its_gate_human() { errand_fails human; }
test_errand_that_fails_leaves_the_goal_at_its_gate_silent() { errand_fails silent; }
terminal_test_errand_that_fails_leaves_the_goal_at_its_gate_nodeliver() { errand_fails nodeliver; }
test_errand_that_fails_leaves_the_goal_at_its_gate_timeout() { errand_fails timeout; }

test_watcher_that_never_knows_bothers_nobody() {
  local i; at_watched_gate a; echo 'echo "GitHub does not answer"; exit 30' | ci; i=$(looks a)
  for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15; do quiet p tick; done
  eq $((i + 15)) "$(looks a)"; eq 1 "$(notices)"; eq null "$(field a .watching)"; eq 1 "$(prompts a)"
}

# Usage: notified_once <what the watcher does>
notified_once() {
  at_watched_gate a; echo "$1" | ci
  quiet p tick; quiet p tick; quiet p tick
  eq 1 "$(notices 'needs a person')"; has "$(p list)" "; ci: "; eq 1 "$(prompts a)"
  echo 'exit 0' | ci; quiet p tick; echo "$1" | ci; quiet p tick; eq 2 "$(notices 'needs a person')"
}
test_person_is_notified_once_until_the_watcher_is_content_asking() { notified_once 'echo "decide this"; exit 20'; }
test_person_is_notified_once_until_the_watcher_is_content_crashing() { notified_once 'exit 1'; }
test_person_is_notified_once_until_the_watcher_is_content_without_text() { notified_once 'echo "only a key"; exit 10'; }
test_person_is_notified_once_until_the_watcher_is_content_without_key() { notified_once 'printf "\nno key\n"; exit 10'; }

test_person_is_notified_again_after_an_errand_and_at_another_stop() {
  at_watched_gate a; echo 'echo "look"; exit 20' | ci; quiet p tick; eq 1 "$(notices 'needs a person')"
  broken_build; quiet p tick; echo 'echo "look"; exit 20' | ci; quiet p tick; eq 2 "$(notices 'needs a person')"
  quiet p reject a "again"; quiet p tick; quiet p tick; quiet p tick
  eq gate "$(status a)"; eq 3 "$(notices 'needs a person')"
}

test_next_look_is_a_full_interval_after_the_errand() {
  on_errand a; export PEFLEET_WATCH_SECS=300; set_queue '.goals[0].watched_at = 0'; local n; n=$(looks a)
  finish a; quiet p tick; quiet p tick; eq null "$(field a .errand)"; eq "$n" "$(looks a)"
}

test_worker_that_only_looks_busy_is_watched_unless_its_agent_runs() {
  at_watched_gate a; local n; n=$(looks a); export PEFLEET_IDLE_GRACE_SECS=60
  age_start a; echo "working 50" > "$STUB/agents/pf-a"; transcript a 5; quiet p tick; eq "$n" "$(looks a)"
  transcript a 100; quiet p tick; eq $((n + 1)) "$(looks a)"
  echo "idle 51" > "$STUB/agents/pf-a"; transcript_agent a 100; quiet p tick; eq $((n + 1)) "$(looks a)"
}

test_worker_that_gets_busy_while_the_watcher_runs() {
  at_watched_gate a
  echo "echo 'working 50' > '$STUB/agents/pf-a'; printf 'k\nFix it\n'; exit 10" | ci; quiet p tick
  eq 1 "$(prompts a)"; eq null "$(field a .errands)"; eq true "$(field a .errand_wait)"
}

test_clean_while_the_watcher_runs() {
  setup_repo; at_watched_gate a; quiet p approve a
  echo "touch '$T/started'; until [ -e '$T/go' ]; do sleep 0.1; done; printf 'k\nFix it\n'; exit 10" | ci
  during_check tick p clean a
  ng test -d "$WT/a"; eq null "$(field a .errands)"; eq 1 "$(prompts a)"
}

test_slow_watchers_leave_the_rest_to_the_next_round() {
  local g; for g in a b c; do at_watched_gate "$g"; done
  echo 'sleep 2; exit 30' | ci; rm "$T"/looks.*; export PEFLEET_WATCH_SECS=2
  set_queue '.goals[].watched_at = 0'; quiet p tick; eq 1 "$(cat "$T"/looks.* | wc -l | tr -d ' ')"
  quiet p tick; quiet p tick; eq "1 1 1" "$(looks a) $(looks b) $(looks c)" "the one that waited longest comes first"
}

test_watchers_run_at_the_interval() {
  at_watched_gate a; export PEFLEET_WATCH_SECS=300; local n; n=$(looks a)
  quiet p tick; quiet p tick; eq "$n" "$(looks a)"
  set_queue '.goals[0].watched_at -= 301'; quiet p tick; quiet p tick; eq $((n + 1)) "$(looks a)"
}

test_number_of_errands_is_limited() {
  export PEFLEET_MAX_ERRANDS=1 PEFLEET_TICK_SECS=60
  at_watched_gate a; at_watched_gate b; broken_build; behave a working; behave b working
  export PEFLEET_WATCH_SECS=300; set_queue '.goals[].watched_at = 0'
  quiet p tick; ok has_field a .errand; eq null "$(field b .errand)"; eq null "$(field b .errands)"
  has "$(p list)" "an errand waits for limit"
  finish a; quiet p tick; ok has_field b .errand
}

test_errands_do_not_count_as_running_goals() {
  export PEFLEET_MAX_PARALLEL=1; on_errand a
  quiet p add b "B"; behave b working; quiet p tick; eq running "$(status b)"
  finish a; quiet p tick; eq null "$(field a .errand)"; echo 'printf "ci:9\nmore\n"; exit 10' | ci
  quiet p tick; eq ci:9 "$(field a .errand.key)" "a running goal leaves room for an errand"
}

test_errand_waits_for_a_resource_and_holds_it() {
  at_watched_gate a ', "resources": ["db"]'
  quiet p add b "B" --resources db; behave b working; quiet p tick; eq running "$(status b)"
  broken_build; export PEFLEET_WATCH_SECS=300; set_queue '.goals[0].watched_at = 0'; behave a working
  quiet p tick; eq null "$(field a .errands)" "the key is still unused"; has "$(p list)" "an errand waits for res:db"
  finish b; quiet p tick; ok has_field a .errand
  quiet p add c "C" --resources db; quiet p tick; eq pending "$(status c)"; has "$(p list)" "res:db"
  finish a; quiet p tick; eq running "$(status c)"
}

test_done_goal_is_watched_until_it_is_cleaned() {
  setup_repo; at_watched_gate a; quiet p approve a; eq "done" "$(status a)"
  broken_build; behave a working; quiet p tick
  eq "done" "$(status a)"; has "$(last_request a)" "The goal is done"; has "$(p list)" "working on an errand from ci"
  has "$(p clean a 2>&1)" "on an errand"; ok test -d "$WT/a"; ng quiet p rm a
  quiet p "done" a; eq cancelled "$(field a '.errands[0].result')"; finish a
  touch "$WT/a/junk"; ng quiet p clean a; ok has_field a .workdir; rm "$WT/a/junk"
  ok quiet p clean a; local n; n=$(looks a); quiet p tick; eq "$n" "$(looks a)"; eq 2 "$(prompts a)"
}

test_reset_and_rm_during_an_errand() {
  on_errand a; ng quiet p rm a; eq gate "$(status a)"
  quiet p reset a; eq pending "$(status a)"; eq null "$(field a .errand)"; eq null "$(field a .watched_at)"
  finish a; behave a silent; quiet p tick; quiet p tick; eq running "$(status a)"; has "$(cat "$STUB/out/pf-a")" "It no longer counts"
}

test_full_pr_gate_watches_the_pull_requests() {
  setup_repo; export PEFLEET_WATCH_SECS=0 PEFLEET_GH="$ROOT/tests/fake-gh" PEFLEET_GITHUB_RETRY_SECS=0; S="$PEFLEET_HOME/goals/a"; mkdir -p "$S"
  quiet p add a "A" --steps-file "$(steps_file "$(jq '[{name: "pr", prompt: "P", push: true, any_branch: true}, .[-1]]' "$ROOT/pipelines/full-pr.json")")"
  behave a commit:one.txt; quiet p tick
  segments "$(segment all pefleet/a main)"; pull pefleet/a 1; write_prs; quiet p tick; quiet p tick
  eq gate "$(status a)"; eq null "$(field a .errands)" "there is nothing to fix"
  touch "$STUB/gh-down"; quiet p tick; rm "$STUB/gh-down"; eq 1 "$(notices)" "only the gate itself was announced"

  change_pull 1 '.mergeable = "CONFLICTING"'; behave a working; quiet p tick
  has "$(field a .errand.key)" "conflict:1@"; has "$(last_request a)" "> - pefleet/a, merge main into it"; has "$(last_request a)" "You may push"
  ( cd "$WT/a" && git commit -q --allow-empty -m merged ); finish a; quiet p tick
  has "$(last_request a)" "are at different commits"; ok has_field a .errand
  # The fix also has to be in the branch of the goal
  ( cd "$WT/a" && git switch -q -c part && echo 2 > two.txt && git add two.txt && git commit -qm two ); segments "$(segment all part main)"; finish a; quiet p tick
  has "$(last_request a)" "has to contain the same files as pefleet/a"; ( cd "$WT/a" && git switch -q pefleet/a && git merge -q part ); segments "$(segment all pefleet/a main)"
  local head; head=$(git rev-parse pefleet/a); change_pull 1 ".headRefOid = \"$head\" | .mergeable = \"MERGEABLE\""; finish a; quiet p tick
  eq "done" "$(field a '.errands[0].result')"; eq gate "$(status a)"; eq "$head" "$(jq -r '.[0].headRefOid' "$S/prs.json")"

  set_checks 1 "$(check_run lint FAILURE)"; behave a human; quiet p tick; has "$(last_request a)" "> - lint: https://ci.invalid/lint"; quiet p tick
  eq "failed ci:${head:0:12}" "$(field a '.errands[1] | "\(.result) \(.key)"')"; eq 1 "$(notices 'errand of a failed')"; quiet p tick; eq 5 "$(prompts a)"
}

# --- Landing on the trunk ---------------------------------------------------------
# The goal a with one commit, approved and tested, and main where it started
work_to_land() {
  setup_repo; echo '*.ign' > .gitignore; printf '1\n2\n3\n' > both.txt; git add .gitignore both.txt; git commit -qm files
  quiet p add a "A"; behave a working; quiet p tick; S="$PEFLEET_HOME/goals/a"; mkdir -p "$S"
  in_a 'echo new > new.txt; echo goal >> README.txt; git add new.txt README.txt; git commit -qm work'
  APPROVED=$(tip pefleet/a); GOAL_STATUS=running; TARGET=main; tested
}
in_a() { ( cd "$WT/a" && eval "$1" ); }
tip() { git -C "$T/repo" rev-parse "$1"; }
tested() { tip pefleet/a > "$S/tested"; }
trunk() { OUT=$(cd "$WT/a" && PEFLEET_GOAL_ID=a PEFLEET_GOAL_STATE="$S" PEFLEET_GOAL_WORKTREE="$WT/a" PEFLEET_GOAL_BRANCH=pefleet/a \
    PEFLEET_GOAL_BASE="$(field a .base_commit)" PEFLEET_GOAL_TARGET="$TARGET" PEFLEET_GOAL_STATUS="$GOAL_STATUS" PEFLEET_STEP_COMMIT="$APPROVED" \
    PEFLEET_STEP_APPROVED_BY="${APPROVED_BY-person}" "$ROOT/extensions/${1:-trunk/land}" 2>&1); RC=$?; }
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
  work_to_land; TARGET=""; stays 20 "no branch to land on"; trunk trunk/merged; answers 20 "no branch to land on"
  TARGET=none; stays 20 "no local branch none"; trunk trunk/merged; answers 20 "no local branch none"; TARGET=main
  trunk trunk/merged; answers 0; echo more > more.txt; git add more.txt; git commit -qm more
  stays 10 "main has moved"; trunk trunk/merged; answers 10 "does not contain the latest commits of main"
  in_a 'git merge -q --no-edit main'; trunk trunk/merged; answers 0; stays 10 "no record"
  tested; trunk; answers 0; landed; trunk trunk/merged; answers 0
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

test_suite_ran_compares_the_files() {
  work_to_land; trunk suite/ran; answers 0
  in_a 'git commit -q --allow-empty -m empty'; trunk suite/ran; answers 0
  in_a 'echo x > x.txt; git add x.txt; git commit -qm x'; trunk suite/ran; answers 10 "no record"
  echo nonsense > "$S/tested"; trunk suite/ran; answers 10; mv "$S/tested" "$T/aside"; trunk suite/ran; answers 10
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
  APPROVED=$(tip pefleet/a); stays 20 "Look again, then use accept to land it, or reject. It would also bring"; GOAL_STATUS=park; trunk; answers 0; landed
}

test_land_of_a_goal_that_builds_on_another() {
  work_to_land; in_a 'git switch -qc first; git switch -q pefleet/a; echo a > a.txt; git add a.txt; git commit -qm own'
  set_queue ".goals[0].base_commit = \"$APPROVED\""; APPROVED=$(tip pefleet/a); tested
  stays 20 "not from this goal and not on main: "
  # A remote that is ahead has it already
  git remote add origin "$T/none"; git update-ref refs/remotes/origin/main first; git switch -q --detach; trunk; answers 0; landed
}

# A pipeline with the steps of quick-trunk, whose worker does what the test says. $1...: the goals, all at the gate at the end
at_trunk_gate() {
  local g; setup_repo; echo 'exit 0' | ext review/ran
  for g in "$@"; do
    quiet p add "$g" "goal $g" --pipeline quick-trunk; behave "$g" "commit:$g.txt"; quiet p tick; behave "$g" working; quiet p tick
    eq "2/4 suite" "$(step "$g")"; has "$(last_request "$g")" "Run all tests"; record "$g"; finish "$g"; quiet p tick; eq "3/4 await-review" "$(step "$g")"
  done
}
record() { local s="$PEFLEET_HOME/goals/$1"; echo "make test" > "$s/suite.md"; tip "pefleet/$1" > "$s/tested"; }

test_approved_goals_land_one_after_the_other() {
  at_trunk_gate a b; quiet p approve a; quiet p approve b; quiet p tick
  eq running "$(status a)"; eq waiting "$(status b)"; has "$(p list)" "res:suite"
  finish a; quiet p tick; eq "done" "$(status a)"; quiet p tick; eq running "$(status b)"
  # The worker has not seen that main has moved. That does not use up its fix for the tests
  finish b; quiet p tick; has "$(last_request b)" "does not contain the latest commits of main"
  ( cd "$WT/b" && git merge -q --no-edit main ); finish b; quiet p tick; has "$(last_request b)" "no record that all tests passed"
  record b; finish b; quiet p tick; eq "done" "$(status b)"; eq "$(tip pefleet/b)" "$(tip main)"; ok test -f a.txt; ok test -f b.txt
}

test_landing_goes_beyond_the_limit() {
  at_trunk_gate a; export PEFLEET_MAX_PARALLEL=1
  quiet p add busy "B"; behave busy working; quiet p tick; quiet p add more "M"; behave more working; quiet p approve a
  has "$(p list | grep '^a ')" "(ready)"; has "$(p list | grep '^more ')" " slot "
  quiet p tick; eq "running 4/4 land" "$(status a) $(step a)"; eq running "$(status busy)"; eq pending "$(status more)" "only a landing goes beyond the limit"
  finish busy; quiet p tick; eq "done" "$(status busy)"; eq pending "$(status more)" "the landing has the only slot now"
  finish a; quiet p tick; eq "done" "$(status a)"; eq running "$(status more)"
}

test_one_urgent_goal_goes_beyond_the_limit() {
  export PEFLEET_MAX_PARALLEL=1
  quiet p add busy "B"; behave busy working; quiet p tick; quiet p add more "M"; behave more working
  quiet p add u "U" --after busy; quiet p add v "V"; behave v working; quiet p add w "W"; behave w working
  has "$(p urgent u 2>/dev/null)" "u is urgent. It starts as soon as these are done: after:busy (not urgent)"
  has "$(p urgent v 2>/dev/null)" "The next round starts it"; has "$(p urgent w 2>/dev/null)" "It waits for: slot"
  has "$(p list | grep '^w ')" "slot"; has "$(p list | grep '^w ')" "urgent"
  quiet p tick; eq running "$(status v)"; eq running "$(status busy)"; eq "pending pending pending" "$(status more) $(status u) $(status w)" "only one goes beyond the limit, and after stays in force"
  finish v; quiet p tick; eq "done" "$(status v)"; eq null "$(field v .urgent_at)"; eq running "$(status w)"; eq pending "$(status more)" "the other urgent one comes first"
}

test_goal_under_way_lets_a_landing_pass() {
  at_trunk_gate a; quiet p add b "B" --pipeline quick-trunk; behave b "commit:b.txt"; quiet p tick; quiet p approve a
  # In one round, b would be the first to take suite, because the landing starts only at the end
  quiet p tick; eq "waiting 2/4 suite" "$(status b) $(step b)"; has "$(plog)" "WAIT b: step 2/4 suite waits for its resources (turn:a)"; eq running "$(status a)"
  has "$(p list | grep '^b ')" "res:suite"; finish a; quiet p tick; eq "done" "$(status a)"; eq running "$(status b)"
}

test_trunk_that_moves_again_and_again_ends_with_a_person() {
  at_trunk_gate a; quiet p approve a; quiet p tick; git commit -q --allow-empty -m one; finish a; quiet p tick
  has "$(last_request a)" "does not contain the latest commits"; ( cd "$WT/a" && git merge -q --no-edit main ); git commit -q --allow-empty -m two
  finish a; quiet p tick; eq park "$(status a)"; has "$(field a .park_reason)" "trunk/merged still fails"
  ( cd "$WT/a" && git merge -q --no-edit main ); quiet p continue a; finish a; quiet p tick; eq "done" "$(status a)"; eq "$(tip pefleet/a)" "$(tip main)"
}

test_parked_landing_goes_on_with_accept() {
  at_trunk_gate a; quiet p approve a; quiet p tick; echo mine > a.txt; finish a; quiet p tick
  eq park "$(status a)"; has "$(field a .park_reason)" "Move or stash"; ng quiet p accept a; eq mine "$(cat a.txt)"
  mv a.txt "$T/aside"; ok quiet p accept a; eq "done" "$(status a)"; eq "$(tip pefleet/a)" "$(tip main)"
  has "$(cat "$PEFLEET_HOME/pefleet.log")" "CHECK a: trunk/land: main moved from"
}

test_accept_lands_what_a_person_has_looked_at() {
  at_trunk_gate a; quiet p approve a; quiet p tick; ( cd "$WT/a" && echo late > late.txt && git add late.txt && git commit -qm late ); record a
  finish a; quiet p tick; eq park "$(status a)"; has "$(field a .park_reason)" "late.txt"; ng test -f late.txt
  ok quiet p accept a; eq "done" "$(status a)"; ok test -f late.txt
}

test_done_at_the_gate_lands_nothing() {
  at_trunk_gate a; local before; before=$(tip main); quiet p "done" a; quiet p tick; eq "done" "$(status a)"; eq "$before" "$(tip main)"
}

test_goal_without_a_branch_to_land_on_asks_a_person() {
  setup_repo; echo 'exit 0' | ext review/ran; git checkout -q --detach
  quiet p add a "A" --steps-file "$(steps_file "$(jq '[.[0], .[-1]]' "$ROOT/pipelines/quick-trunk.json")")"
  behave a commit:a.txt; quiet p tick; eq "" "$(field a .target)"
  # A branch that is checked out later is not what the goal is meant for
  git switch -qc unrelated; local before; before=$(tip unrelated); quiet p tick
  eq park "$(status a)"; has "$(field a .park_reason)" "land.md uses {{target}}, but the goal has none"; eq "$before" "$(tip unrelated)"
  set_queue '.goals[0].target = "main"'; behave a working; quiet p continue a; has "$(last_request a)" "refs/heads/main"
}

test_quick_pr_waits_at_a_watched_gate() {
  quiet p add a "A" --pipeline quick-pr
  eq "await-review github/conflicts github/ci github/pr" "$(field a '.steps[-1] | [.name, .watch[], .watch_checks[]] | join(" ")')"
}

test_old_pipeline_names_are_explained() {
  echo '[{"name": "x", "prompt": "p"}]' | home_file pipelines/mine.json
  has "$(p add a "A" --pipeline overnight 2>&1)" "no such pipeline: overnight (there are: full-pr, full-trunk, mine, quick-pr, quick-trunk)"
  ng quiet p add a "A" --pipeline quick
}

# --- Taking over existing work ----------------------------------------------------
# The branch feature/x with one commit, in a worktree outside the usual place
existing_work() {
  setup_repo; echo 'exit 0' | ci; OLD="$T/elsewhere"
  git worktree add -q -b feature/x "$OLD" && echo old > "$OLD/old.txt" && git -C "$OLD" add old.txt && git -C "$OLD" commit -q -m old
  TIP=$(git rev-parse feature/x)
  steps_file '[{"name": "design", "prompt": "DESIGN"}, {"name": "review", "type": "gate"}, {"name": "impl", "prompt": "IMPL"},
    {"name": "split", "prompt": "SPLIT", "any_branch": true}, {"name": "final", "type": "gate", "watch": ["ci"]}]' > /dev/null
}
# The existing work becomes the goal x. $1: the step, $2...: more arguments
adopt() { local at="$1"; shift; p adopt x "GOAL X" --steps-file "$T/steps.json" --branch "${ADOPT_BRANCH:-feature/x}" --at "$at" "$@"; }
# An agent that somebody else has started. $1: its name, or its pane w90:p1 if it has none, $2: where, $3: its status
foreign_agent() { echo "${3:-idle} 7" > "$STUB/agents/$1"; echo "$2" > "$STUB/cwd/$1"; : > "$STUB/out/$1"; echo w90:p1 > "$STUB/pane/$1"; }
agent_exits() { local d; for d in agents cwd out pane; do rm -f "${STUB:?}/$d/${1:?}"; done; }
with_agent() { export PEFLEET_BACKEND=herdr; mkdir -p "$STUB/agents" "$STUB/cwd" "$STUB/out" "$STUB/pane"; existing_work; foreign_agent searcher "$OLD"; }
on_rename() { cat > "$STUB/on-rename"; }
renames() { calls '^agent rename'; }
world() { cat "$PEFLEET_HOME/queue.json"; (cd "$STUB" && grep -r . agents pane 2>/dev/null | sort); git -C "$T/repo" for-each-ref; git -C "$T/repo" worktree list; }
# The command has to fail, say why, and leave everything as it was. $1: the reason, $2...: the command
refused() {
  local why="$1" before out n; shift
  before=$(world); n=$(renames)
  if out=$("$@" 2>&1); then fail "should be refused ($why): $*"; fi
  has "$out" "$why" "wrong reason"; eq "$before" "$(world)" "something changed ($why)"; eq "$n" "$(renames)" "renamed ($why)"
  ng test -e "$PEFLEET_HOME/queue.json.lock"
}

test_adopt_refuses_bad_arguments() {
  existing_work
  refused usage p adopt x
  refused usage p adopt x "X" --steps-file "$T/steps.json" --branch feature/x
  refused usage p adopt x "X" --branch feature/x --at review
  refused "there is no step zzz" adopt zzz
  refused "is a gate" adopt review --park "because"
  refused "needs a reason" adopt impl --park ""
  refused "unknown option: --after" adopt impl --after a
  refused "without a value: --base" adopt impl --base
  refused "option given twice: --base" adopt impl --worktree "$OLD" --base main --base feature/x
  refused "--agent needs --worktree" adopt impl --agent searcher
  refused "no gate has the watcher cj" adopt final --asked cj=k
  refused "needs WATCHER=KEY" adopt final --asked ci
  refused "needs WATCHER=KEY" adopt final --asked "ci= "
  refused "malformed ID" p adopt X "X" --steps-file "$T/steps.json" --branch feature/x --at impl --worktree "$OLD"
  refused "cannot parse" adopt impl --worktree "$OLD" --timeout-min soon
  PEFLEET_WORKTREE=0 refused "needs worktrees" adopt impl
  echo '[{"name": "impl", "prompt_file": "absent.md"}]' > "$T/steps.json"
  refused "no such file in prompts: absent.md" adopt impl --worktree "$OLD"
}

test_adopt_refuses_a_branch_or_worktree_it_cannot_use() {
  existing_work
  git update-ref refs/remotes/origin/only-there main
  ADOPT_BRANCH=only-there refused "no local branch only-there" adopt impl
  ADOPT_BRANCH=FEATURE/x refused "no local branch FEATURE/x" adopt impl --worktree "$OLD"
  refused "Use --worktree" adopt impl
  refused "not a worktree of" adopt impl --worktree "$T"
  git init -q "$T/other"; refused "not a worktree of" adopt impl --worktree "$T/other"
  refused "main checkout cannot" adopt impl --worktree "$T/repo"
  ADOPT_BRANCH=main refused "main checkout is on the branch main" adopt impl
  refused "not a git repository" adopt impl --worktree "$OLD" --cwd "$T"
  git -C "$OLD" switch -q -c part-1
  refused "on another branch" adopt impl --worktree "$OLD"
  refused "on another branch" adopt review --worktree "$OLD"
  git -C "$OLD" checkout -q --detach; refused "detached HEAD" adopt split --worktree "$OLD"
  mkdir -p "$WT/x"; refused "in the place of the worktree" adopt impl; rmdir "$WT/x"
  git -C "$OLD" switch -q feature/x; mv "$OLD" "$OLD.gone"; refused "git worktree prune" adopt impl
}

test_adopt_accepts_another_branch_after_any_branch() {
  existing_work; git -C "$OLD" switch -q -c part-1
  ok quiet adopt final --worktree "$OLD"; eq gate "$(status x)"; quiet p rm x
  ok quiet adopt split --worktree "$OLD" --park "halfway"; eq "$TIP" "$(field x .reached.split.commit)"
  behave x working; quiet p continue x; quiet p tick; eq "$OLD" "$(cat "$STUB/cwd/pf-x")"
}

test_adopt_settles_the_base_and_the_target() {
  existing_work; git branch unrelated "$(git commit-tree -m alone 'main^{tree}')"
  refused "cannot tell which branch" adopt impl --worktree "$OLD" --base feature/x
  refused "cannot tell which branch" adopt impl --worktree "$OLD" --base "$TIP"
  refused "no commit in common" adopt impl --worktree "$OLD" --base unrelated
  refused "not an ancestor" adopt impl --worktree "$OLD" --base-commit unrelated
  refused "no such commit" adopt impl --worktree "$OLD" --base-commit zzz
  # From inside the worktree, where HEAD is the branch of the goal
  cd "$OLD" || exit 1; has "$(adopt impl --worktree . 2>/dev/null)" "meant for main"; cd "$T/repo" || exit 1
  eq "$(git rev-parse main) HEAD main $T/repo" "$(field x '"\(.base_commit) \(.base_ref) \(.target) \(.cwd)"')"; quiet p rm x
  git update-ref refs/remotes/origin/next main; git remote add origin "$T/nowhere"
  quiet adopt impl --worktree "$OLD" --base origin/next --base-commit "$TIP"
  eq "$TIP next" "$(field x '"\(.base_commit) \(.target)"')"
}

test_adopt_refuses_what_another_goal_uses() {
  existing_work; export PEFLEET_MAX_PARALLEL=1
  quiet p add b "B" --branch feature/x --cwd "$T/repo/sub"
  refused "the goal b uses the branch" adopt impl --worktree "$OLD"; quiet p rm b
  # clean would remove the worktree of a done goal
  quiet adopt impl --worktree "$OLD"; quiet p "done" x
  refused "the goal x uses this worktree" p adopt y "Y" --steps-file "$T/steps.json" --branch feature/x --at impl --worktree "$OLD"
  refused "duplicate ID" adopt impl --worktree "$OLD"; quiet p rm x
  quiet p add b "B" --resources db; behave b working; quiet p tick
  refused "holds resources that x would hold from now on: db" adopt impl --worktree "$OLD" --resources db --park "stuck"
  ok quiet adopt impl --worktree "$OLD" --resources db --resources api; quiet p tick; eq waiting "$(status x)"
  eq '["db","api"]' "$(jq -c '.goals[] | select(.id == "x") | .resources' "$PEFLEET_HOME/queue.json")"
}

herdr_test_adopt_refuses_an_agent_it_cannot_take() {
  with_agent; local st
  refused "cannot find the agent nobody: agent_not_found" adopt impl --worktree "$OLD" --agent nobody
  refused "only Herdr" adopt impl --worktree "$OLD" --agent searcher --backend rex
  PEFLEET_BACKEND=rex refused "only Herdr" adopt impl --worktree "$OLD" --agent searcher
  refused "only Herdr" adopt impl --worktree "$OLD" --agent searcher --backend tmux
  PEFLEET_AGENT_KIND=codex refused "workers in tmux need Claude Code" adopt impl --worktree "$OLD" --backend tmux
  for st in working blocked unknown; do
    foreign_agent searcher "$OLD" "$st"; refused "not free (status: $st)" adopt impl --worktree "$OLD" --agent searcher
  done
  foreign_agent searcher "$T/repo"; refused "does not work in the worktree" adopt impl --worktree "$OLD" --agent searcher
  git worktree add -q -b inner "$OLD/inner"
  foreign_agent searcher "$OLD/inner"; refused "does not work in the worktree" adopt impl --worktree "$OLD" --agent searcher
  : > "$STUB/cwd/searcher"; refused "does not work in the worktree" adopt impl --worktree "$OLD" --agent searcher
  foreign_agent searcher "$OLD"
  echo "idle 1" > "$STUB/agents/pf-x"; echo w91:p1 > "$STUB/pane/pf-x"
  refused "an agent named pf-x already" adopt impl --worktree "$OLD" --agent searcher
  refused "--agent pf-x" adopt impl --worktree "$OLD"
  quiet p add y "Y"; agent_exits searcher; foreign_agent pf-y "$OLD"
  refused "is the worker of the goal y" adopt impl --worktree "$OLD" --agent w90:p1
}

herdr_test_adopt_gives_the_name_back_if_the_queue_cannot_be_written() {
  local key before out
  with_agent; agent_exits searcher
  # The queue is gone while the agent is being renamed
  on_rename <<< "case \"\$2\" in pf-x) mv '$PEFLEET_HOME/queue.json' '$T/aside' ;; *) mv '$T/aside' '$PEFLEET_HOME/queue.json' ;; esac"
  for key in searcher w90:p1; do
    foreign_agent "$key" "$OLD"; before=$(world); rm -f "${STUB:?}/calls.log"
    has "$(adopt impl --worktree "$OLD" --agent "$key" 2>&1)" "so nothing was changed"
    eq "$before" "$(world)"; eq 2 "$(renames)"; agent_exits "$key"
  done
  foreign_agent searcher "$OLD"
  on_rename <<< "[ \"\$2\" = pf-x ] && mv '$PEFLEET_HOME/queue.json' '$T/aside'"
  out=$(adopt impl --worktree "$OLD" --agent searcher 2>&1)
  has "$out" "(rename_failed)"; has "$out" "the pane w90:p1 is still called pf-x"; has "$out" "herdr agent rename w90:p1 searcher"
  # That agent can still be taken over
  mv "$T/aside" "$PEFLEET_HOME/queue.json"; rm -f "${STUB:?}/on-rename"
  ok quiet adopt impl --worktree "$OLD" --agent pf-x; eq waiting "$(status x)"
}

herdr_test_adopt_refuses_if_the_agent_cannot_be_renamed() {
  with_agent; on_rename <<< 'exit 1'; local before; before=$(world)
  has "$(adopt impl --worktree "$OLD" --agent searcher 2>&1)" "cannot rename the agent searcher: rename_failed"
  eq "$before" "$(world)"; ng test -e "$PEFLEET_HOME/queue.json.lock"
}

herdr_test_adopt_when_the_answer_to_the_rename_is_lost() {
  with_agent; echo 'exit 1' > "$STUB/after-rename"
  ok quiet adopt impl --worktree "$OLD" --agent searcher; eq waiting "$(status x)"; ok test -e "$STUB/agents/pf-x"
  quiet p rm x; agent_exits pf-x; foreign_agent searcher "$OLD"
  echo "touch '$STUB/down'; exit 1" > "$STUB/after-rename"
  local out; out=$(adopt impl --worktree "$OLD" --agent searcher 2>&1)
  has "$out" "It is unknown whether"; has "$out" "herdr agent rename w90:p1 searcher"; eq "" "$(status x)"
  rm -f "${STUB:?}/down" "${STUB:?}/after-rename"
  has "$(adopt impl --worktree "$OLD" --agent searcher 2>&1)" "use --agent pf-x"
  ok quiet adopt impl --worktree "$OLD" --agent pf-x
}

herdr_test_adopt_gives_up_if_herdr_does_not_answer() {
  with_agent; on_rename <<< 'sleep 100'; local start; start=$(date +%s)
  has "$(adopt impl --worktree "$OLD" --agent searcher 2>&1)" "no answer from Herdr"
  ok test $(($(date +%s) - start)) -lt 25; eq "" "$(status x)"; ok test -e "$STUB/agents/searcher"
  ng test -e "$PEFLEET_HOME/queue.json.lock"
}

test_adopt_refuses_the_future_worktree_of_another_goal() {
  existing_work; mkdir -p "$WT"; git worktree move "$OLD" "$WT/y"; quiet p add y "Y"
  refused "the goal y will use this worktree" adopt impl --worktree "$WT/y"
  quiet p "done" y; ok quiet adopt impl --worktree "$WT/y"
}

test_adopt_refuses_what_git_would_refuse_later() {
  existing_work
  # A rebase that stops at a conflict
  echo new > old.txt; git add old.txt; git commit -q -m new; ng quiet git -C "$OLD" rebase main
  refused "in the middle of a rebase" adopt impl; git -C "$OLD" rebase --abort
  git -C "$OLD" switch -q -c part-1; git worktree add -q -b part-2 "$WT/x"; mv "$WT/x" "$T/gone"
  refused "git still lists it" adopt impl; git worktree prune; ok quiet adopt impl
}

test_adopt_in_a_bare_repository_needs_a_cwd() {
  existing_work; git clone -q --bare "$T/repo" "$T/bare.git"; git -C "$T/bare.git" worktree add -q "$T/fx" feature/x; cd "$T/fx" || exit 1
  if adopt impl --worktree . >/dev/null 2>&1; then fail "a worker could not be started there later"; fi
  has "$(adopt impl --worktree . 2>&1)" "Say with --cwd"
}

herdr_test_adopt_looks_at_subdirectories() {
  with_agent; git branch side; git worktree add -q "$T/side" side; mkdir "$OLD/only-here"
  refused "there is no only-here in the main checkout" adopt impl --worktree "$OLD" --cwd "$OLD/only-here"
  mkdir "$T/side/new"; refused "does not exist in the worktree: new" adopt impl --worktree "$OLD" --cwd "$T/side/new"
  foreign_agent searcher "$OLD/sub"; touch "$OLD/junk"
  # The base comes from the main checkout, not from the one in --cwd
  local out; out=$(adopt impl --worktree "$OLD" --cwd "$T/side" --agent searcher 2>/dev/null)
  has "$out" "meant for main"; has "$out" "has uncommitted changes"; eq "$OLD/sub" "$(field x .workdir)"
}

test_adopt_refuses_a_gate_that_holds_what_is_taken() {
  existing_work; quiet p add b "B" --resources db; behave b working; quiet p tick
  echo '[{"name": "impl", "prompt": "I", "resources": ["db"]}, {"name": "review", "type": "gate", "hold": true}]' > "$T/steps.json"
  refused "would hold from now on: db" adopt review --worktree "$OLD"
}

herdr_test_agent_of_a_cleaned_goal_gets_nothing_more() {
  with_agent; quiet adopt final --worktree "$OLD" --agent searcher; quiet p approve x; ok quiet p clean x; quiet p reset x; quiet p tick
  eq park "$(status x)"; has "$(field x .park_reason)" "its worktree was removed"; eq 0 "$(prompts x)"
  quiet p continue x; eq park "$(status x)"; eq 0 "$(prompts x)"
  agent_exits pf-x; quiet p continue x; quiet p tick; eq running "$(status x)"; eq "$WT/x" "$(cat "$STUB/cwd/pf-x")"
}

herdr_test_adopted_agent_goes_on_after_approve() {
  with_agent; export PEFLEET_WORKTREE_SETUP="touch ran-setup"
  local out; out=$(adopt review --worktree "$OLD" --agent searcher 2>/dev/null)
  has "$out" "Adopted x at 2/5 review (gate)"; has "$out" "To go back: PEFLEET_HOME=$PEFLEET_HOME pefleet rm x, then: herdr agent rename pf-x searcher"
  eq 0 "$(prompts x)"; ng test -e "$STUB/agents/searcher"
  eq "w90:p1 pf-x herdr $OLD null searcher" "$(field x '"\(.pane) \(.agent) \(.backend) \(.workdir) \(.workspace) \(.adopted.agent.name)"')"
  eq "$TIP" "$(p gates | jq -r .commit)"
  quiet p tick; eq 0 "$(prompts x)" "nothing is sent at the gate"
  behave x commit:new.txt; quiet p approve x; quiet p tick; eq running "$(status x)"
  has "$(last_request x)" "GOAL X"; has "$(last_request x)" "IMPL"; ok test -e "$OLD/new.txt"
  behave x "done"; quiet p tick; quiet p tick; eq gate "$(status x)"; eq 0 "$(opened)"; ng test -e "$OLD/ran-setup"
  eq "$(git rev-parse feature/x)" "$(field x .reached.final.commit)"
}

herdr_test_adopted_agent_without_a_name_is_taken_by_its_pane() {
  with_agent; agent_exits searcher; foreign_agent w90:p1 "$OLD"
  has "$(adopt impl --worktree "$OLD" --agent w90:p1 2>/dev/null)" "herdr agent rename pf-x --clear"
  quiet p tick; quiet p tick; eq 0 "$(opened)"; eq "4/5 split" "$(step x)"
}

test_adopted_goal_without_agent_starts_one_in_the_worktree() {
  existing_work; export PEFLEET_WORKTREE_SETUP="touch ran-setup"
  adopt review --worktree "$OLD" --cwd "$T/repo/sub" >/dev/null 2>&1
  eq "$OLD/sub" "$(field x .workdir)"; quiet p tick; eq 0 "$(opened)"
  quiet p approve x; quiet p tick; eq 1 "$(opened)"; eq "$OLD/sub" "$(cat "$STUB/cwd/pf-x")"
  quiet p tick; eq "4/5 split" "$(step x)"
  ng test -e "$OLD/ran-setup"; ng test -e "$WT"
}

herdr_test_adopted_goal_can_be_rejected() {
  local agent
  with_agent
  for agent in searcher ""; do
    quiet adopt review --worktree "$OLD" ${agent:+--agent "$agent"}; behave x working
    quiet p reject x "More detail"; quiet p tick; eq running "$(status x)"
    has "$(last_request x)" "More detail"; has "$(last_request x)" "GOAL X"; has "$(last_request x)" "DESIGN"
    eq "$OLD" "$(cat "$STUB/cwd/pf-x")"; finish x; quiet p tick; eq gate "$(status x)"
    quiet p "done" x; quiet p rm x; agent_exits pf-x
  done
  eq 1 "$(opened)" "only the second one needed a new worker"
}

test_adopted_branch_gets_a_worktree_of_its_own() {
  existing_work; git worktree remove "$OLD"; export PEFLEET_WORKTREE_SETUP="touch ran-setup"
  quiet adopt review; eq null "$(field x .worktree)"
  quiet p approve x; eq "$TIP" "$(field x .reached.impl.commit)" "the commit is known without a worktree"
  quiet p tick; ok test -e "$WT/x/old.txt"; ok test -e "$WT/x/ran-setup"
  eq "$(git rev-parse main)" "$(field x .base_commit)"; eq feature/x "$(git -C "$WT/x" symbolic-ref --short HEAD)"
}

test_adopted_branch_is_never_created_again() {
  existing_work; git worktree remove "$OLD"; quiet adopt impl
  git branch -q -D feature/x; quiet p tick; eq park "$(status x)"; has "$(field x .park_reason)" "does not exist any more"
  ng git rev-parse -q --verify refs/heads/feature/x
}

test_adopted_branch_may_have_a_name_that_add_refuses() {
  existing_work; git branch 'x+y' feature/x
  ADOPT_BRANCH='x+y' quiet adopt review; eq gate "$(status x)"; ok quiet p check; ok quiet p tick
}

herdr_test_adopted_parked_goal_continues() {
  local agent
  with_agent
  for agent in searcher ""; do
    quiet adopt impl --worktree "$OLD" --park "waits for an answer" ${agent:+--agent "$agent"}
    has "$(p list)" "waits for an answer"; quiet p tick; eq park "$(status x)"; eq 0 "$(prompts x)"
    has "$(p accept x 2>&1)" "has not been given this step"; eq park "$(status x)"
    behave x working; quiet p continue x "Use the first one"; quiet p tick; eq running "$(status x)"; eq 1 "$(prompts x)"
    has "$(last_request x)" "IMPL"
    [ -z "$agent" ] || has "$(last_request x)" "Use the first one"
    set_queue '.goals[0].started_at = 0'; quiet p tick; eq park "$(status x)"
    finish x; ok quiet p accept x; eq "4/5 split" "$(step x)"
    quiet p "done" x; quiet p rm x; agent_exits pf-x; rm -f "${STUB:?}/calls.log"
  done
  quiet adopt design --worktree "$OLD" --park "first step"; quiet p continue x; quiet p tick
  eq running "$(status x)"; eq "$OLD" "$(field x .worktree)"
}

herdr_test_clean_of_an_adopted_goal_leaves_its_terminal() {
  with_agent; quiet adopt final --worktree "$OLD" --agent searcher; quiet p approve x; eq "done" "$(status x)"
  touch "$OLD/junk"; ng quiet p clean x; ok test -d "$OLD"; rm "$OLD/junk"
  has "$(p clean x 2>/dev/null)" "herdr agent rename pf-x searcher"
  ng test -e "$OLD"; ok quiet git rev-parse --verify refs/heads/feature/x; eq 0 "$(closed)"; ok test -e "$STUB/agents/pf-x"
  has "$(p rm x)" "herdr agent rename pf-x searcher"
}

herdr_test_clean_closes_the_worker_that_replaced_an_adopted_agent() {
  with_agent; quiet adopt final --worktree "$OLD" --agent searcher; agent_exits pf-x
  quiet p reject x "again"; quiet p tick; eq 1 "$(opened)"; eq "$OLD" "$(cat "$STUB/cwd/pf-x")"
  quiet p "done" x; eq "" "$(p clean x 2>/dev/null)"; eq 1 "$(closed)"; ng test -e "$OLD"
}

test_adopted_goal_starts_over_after_clean() {
  existing_work; export PEFLEET_WORKTREE_SETUP="touch ran-setup"
  # At the usual place, and run from inside the worktree
  mkdir -p "$WT" && git worktree move "$OLD" "$WT/x"
  cd "$WT/x/sub" || exit 1; quiet adopt final --worktree "$WT/x"; cd "$T/repo" || exit 1
  quiet p approve x; ok quiet p clean x; ng test -e "$WT/x"
  quiet p reset x; quiet p tick; eq running "$(status x)"; eq "$WT/x/sub" "$(cat "$STUB/cwd/pf-x")"
  ok test -e "$WT/x/ran-setup"
}

herdr_test_goals_after_an_adopted_one_start_from_its_tip() {
  with_agent; quiet adopt final --worktree "$OLD" --agent searcher
  echo more > "$OLD/more.txt"; git -C "$OLD" add more.txt; git -C "$OLD" commit -q -m more
  quiet p add b "B" --after x@final; quiet p add c "C" --after x@impl; behave b working; behave c working; quiet p tick
  eq "$TIP" "$(field b .base_commit)"; eq "$TIP" "$(field c .base_commit)"
  quiet p "done" b; quiet p "done" c; quiet p approve x; quiet p add d "D" --after x; behave d working; quiet p tick
  eq "$(git rev-parse feature/x)" "$(field d .base_commit)"
}

herdr_test_adopted_errands_are_not_sent_again() {
  with_agent; export PEFLEET_WATCH_SECS=0
  echo 'printf "conflict:a=b c\nMerge main\n"; exit 10' | ci
  quiet adopt final --worktree "$OLD" --agent searcher --asked "ci= conflict:a=b c" --asked "ci=conflict:a=b c" --asked ci=other
  eq 2 "$(field x '.errands | length')"
  quiet p tick; quiet p tick; eq 0 "$(prompts x)"; eq 1 "$(notices)"
  broken_build; quiet p tick; eq 1 "$(prompts x)"; has "$(last_request x)" "> GOAL X"; has "$(last_request x)" "The build fails"
  quiet p tick; quiet p reject x "More" --to impl; behave x working; quiet p tick; has "$(last_request x)" "IMPL"
  case "$(last_request x)" in *"still working on the errand"*) fail "an errand from before is mentioned" ;; esac
}

herdr_test_adopted_errands_are_not_mentioned_in_the_first_step() {
  with_agent; quiet adopt impl --worktree "$OLD" --agent searcher --asked ci=old; behave x working; quiet p tick
  has "$(last_request x)" "IMPL"
  case "$(last_request x)" in *"still working on the errand"*) fail "an errand from before is mentioned" ;; esac
}

test_errand_leaves_out_the_goal_if_the_worker_knows_it() {
  at_watched_gate a; broken_build; quiet p tick; has "$(last_request a)" "The build fails"
  case "$(last_request a)" in *"this is the goal"*) fail "the worker knows the goal" ;; esac
}

test_verdict_applies_to_an_adopted_gate() {
  existing_work; quiet adopt review --worktree "$OLD"
  verdict v "$(verdict_for x approve)"; behave x working; quiet p tick
  eq 1 "$(applied)"; eq running "$(status x)"; eq "3/5 impl" "$(step x)"
}

herdr_test_adopt_while_a_daemon_runs() {
  with_agent; export PEFLEET_WAIT_HUMAN=1; add_gated g; existing_steps="$T/steps.json"; start_run; wait_until is_status g gate
  # add_gated has written its own steps. Rounds take place between the rename and the write
  echo '[{"name": "impl", "prompt": "IMPL"}, {"name": "final", "type": "gate"}]' > "$existing_steps"
  on_rename <<< 'sleep 3'
  behave x working; ok quiet adopt impl --worktree "$OLD" --agent searcher
  wait_until is_status x running; sleep 1.5
  eq 1 "$(prompts x)"; eq 1 "$(opened)" "only for the other goal"; finish x
  wait_until is_status x gate; eq 1 "$(prompts x)"
}

herdr_test_two_adopts_of_one_agent() {
  with_agent; on_rename <<< 'sleep 0.5'; local a b won=0
  quiet adopt impl --worktree "$OLD" --agent w90:p1 & a=$!
  quiet p adopt y "Y" --steps-file "$T/steps.json" --branch feature/x --at impl --worktree "$OLD" --agent w90:p1 & b=$!
  wait "$a" && won=$((won + 1)); wait "$b" && won=$((won + 1))
  eq 1 "$won"; eq 1 "$(jq '.goals | length' "$PEFLEET_HOME/queue.json")"; eq 1 "$(renames)"
  ok test -e "$STUB/agents/pf-$(jq -r '.goals[0].id' "$PEFLEET_HOME/queue.json")"
}

herdr_test_adopt_is_not_interrupted_between_rename_and_write() {
  with_agent; on_rename <<< "touch '$T/renaming'; sleep 1"; local pid
  "$PEFLEET" adopt x "X" --steps-file "$T/steps.json" --branch feature/x --at impl --worktree "$OLD" --agent searcher >/dev/null 2>&1 & pid=$!
  wait_until test -e "$T/renaming"; kill "$pid"; wait "$pid"
  ok test -e "$STUB/agents/pf-x"; eq waiting "$(status x)"
}

# --- Completion after parking -------------------------------------------------
# Park the goal through a timeout. The worker declares completion afterwards
park_by_timeout() { quiet p tick; sleep 1; quiet p tick; eq park "$(status "$1")"; }

test_late_declaration_on_parked_goal_is_flagged_not_completed() {
  quiet p add a "A" --timeout-min 0; behave a working
  quiet p add b "B" --after a
  park_by_timeout a
  quiet p tick
  eq "null" "$(field a .done_ready_at)" "no mark without a declaration"
  finish a; quiet p tick
  eq park "$(status a)" "the goal does not become done by itself"
  eq pending "$(status b)" "later goals are not released either"
  [ "$(field a '.done_ready_at // 0')" -gt 0 ] || fail "should be recorded in the queue"
  has "$(p list | grep '^a ')" "meets its completion conditions"
  has "$(p list | grep '^a ')" "timed out" "the reason for parking is shown too"
  has "$(cat "$STUB/notify.log")" "now meets its completion conditions"
  eq 1 "$(calls '^agent prompt pf-a')" "nothing is sent to the worker of a parked goal"
  local n; n=$(wc -l < "$STUB/notify.log")
  quiet p tick; quiet p tick
  eq "$n" "$(wc -l < "$STUB/notify.log")" "only one notification"
  quiet p "done" a
  eq "done" "$(status a)" "a person decides that the goal is done"; eq "null" "$(field a .done_ready_at)"
}

test_late_declaration_needs_artifact_too() {
  quiet p add a "A" --timeout-min 0 --artifact out.txt; behave a working
  park_by_timeout a
  finish a; quiet p tick
  eq "null" "$(field a .done_ready_at)" "no mark without the artifact"
  echo x > out.txt; quiet p tick
  [ "$(field a '.done_ready_at // 0')" -gt 0 ] || fail "the goal should be marked once the artifact exists"
  rm out.txt; quiet p tick
  eq "null" "$(field a .done_ready_at)" "the mark is cleared when a condition no longer holds"
  eq park "$(status a)"
}

test_late_declaration_needs_committed_worktree() {
  setup_repo
  quiet p add a "A" --timeout-min 0; behave a working
  park_by_timeout a
  echo wip > "$WT/a/wip.txt"; finish a; quiet p tick
  eq "null" "$(field a .done_ready_at)" "no mark while there are uncommitted changes"
  git -C "$WT/a" add -A && git -C "$WT/a" commit -q -m wip
  quiet p tick
  [ "$(field a '.done_ready_at // 0')" -gt 0 ] || fail "the goal should be marked once the changes are committed"
}

test_parked_goal_is_not_flagged_by_other_evidence() {
  quiet p add a "A" --timeout-min 0; behave a working
  park_by_timeout a
  # A declaration with the token of an earlier attempt
  echo "⏺ PEFLEET_DONE: a 0000ffff" >> "$STUB/out/pf-a"; echo "idle 99" > "$STUB/agents/pf-a"; quiet p tick
  eq "null" "$(field a .done_ready_at)" "a declaration with the wrong token"
  # A declaration of completion, followed by a request for a human decision
  local tok; tok=$(cat "$STUB/token.pf-a")
  printf '%s\n' "⏺ PEFLEET_DONE: a $tok" "⏺ PEFLEET_NEED_HUMAN: $tok please check this after all" >> "$STUB/out/pf-a"; quiet p tick
  eq "null" "$(field a .done_ready_at)" "the worker asked for a human decision afterwards"
  # There is a declaration, but the worker is still busy
  echo "⏺ PEFLEET_DONE: a $tok" >> "$STUB/out/pf-a"; echo "working 100" > "$STUB/agents/pf-a"; quiet p tick
  eq "null" "$(field a .done_ready_at)" "the output of a busy worker is not judged"
  echo "idle 101" > "$STUB/agents/pf-a"; quiet p tick
  [ "$(field a '.done_ready_at // 0')" -gt 0 ] || fail "the goal should be marked once the worker is idle again"
}

test_accept_completes_parked_goal_with_evidence() {
  quiet p add a "A" --timeout-min 0; behave a working
  quiet p add b "B" --after a
  park_by_timeout a
  ng quiet p accept a
  eq park "$(status a)" "not accepted unless the conditions are met"
  finish a
  ok quiet p accept a
  eq "done" "$(status a)" "accept checks the conditions itself, even before a round has set the mark"
  quiet p tick; quiet p tick; eq "done" "$(status b)"
  ng quiet p accept b
}

test_accept_advances_parked_step_instead_of_finishing_goal() {
  quiet p add a "A" --steps-file "$(steps_file '[
    {"name": "design", "prompt": "write a design note", "timeout_min": 0},
    {"name": "review", "type": "gate"},
    {"name": "impl", "prompt": "implement it"}]')"
  behave a working
  park_by_timeout a
  finish a; quiet p tick
  ok quiet p accept a
  eq gate "$(status a)" "the goal moves on to the next step (a gate) and is not done as a whole"
  eq "2/3 review" "$(step a)"
  quiet p approve a; behave a "done"; quiet p tick; quiet p tick
  eq "done" "$(status a)"
}

test_accept_hands_next_work_step_to_the_patrol() {
  quiet p add a "A" --steps-file "$(steps_file '[
    {"name": "one", "prompt": "first part", "timeout_min": 0},
    {"name": "two", "prompt": "second part"}]')"
  behave a working
  park_by_timeout a
  finish a
  ok quiet p accept a
  eq waiting "$(status a)"; eq "2/2 two" "$(step a)"
  eq 1 "$(calls '^agent prompt pf-a')" "the next round makes the request"
  behave a "done"; quiet p tick; quiet p tick
  eq "done" "$(status a)"; eq 2 "$(tokens a)" "the next step is requested with a new token"
}

test_running_daemon_flags_late_declaration() {
  export PEFLEET_WAIT_HUMAN=1
  quiet p add a "A" --timeout-min 0; behave a working
  start_run
  ok wait_until is_status a park
  finish a
  ok wait_until has_field a .done_ready_at
  eq park "$(status a)"; ok kill -0 "$RUN_PID"
  quiet p accept a
  wait "$RUN_PID"; eq 0 "$?" "the daemon ends once everything is accepted and done"
  eq "done" "$(status a)"
}

# --- Terminal backends --------------------------------------------------------
rex_test_goals_on_different_backends_run_side_by_side() {
  export PEFLEET_BACKEND=herdr
  quiet p add a "A"; quiet p add b "B" --backend rex
  quiet p tick
  eq 1 "$(calls '^workspace create')"; eq 1 "$(rex_calls '^new pefleet:b')"
  eq "session:2 block:2" "$(field b '"\(.workspace) \(.pane)"')"
  quiet p tick; eq "done" "$(status a)"; eq "done" "$(status b)"
}

rex_test_backend_is_fixed_at_launch() {
  PEFLEET_BACKEND=rex quiet p add a "A"
  PEFLEET_BACKEND=rex quiet p tick
  eq rex "$(field a .backend)"
  PEFLEET_BACKEND=herdr quiet p tick
  eq "done" "$(status a)" "a worker is still found after the default backend changes"
}

test_unknown_backend_is_rejected() {
  ng quiet p add a "A" --backend zellij
  eq 0 "$(jq '.goals | length' "$PEFLEET_HOME/queue.json")"
  PEFLEET_BACKEND=zellij ng quiet p list
}

tmux_test_takes_only_claude_code() {
  local out; export PEFLEET_BACKEND=herdr PEFLEET_AGENT_KIND=codex
  out=$(p add a "A" --backend tmux 2>&1); has "$out" "a: workers in tmux need Claude Code (PEFLEET_AGENT_KIND=claude), not codex"
  eq 0 "$(jq '.goals | length' "$PEFLEET_HOME/queue.json")" "nothing is written"
  ok quiet p add a "A" --backend herdr
  export PEFLEET_AGENT_KIND=claude
  out=$(p add b "B" --backend tmux --agent-args "--settings mine.json" 2>&1); has "$out" "cannot have --settings"
  # Somebody wrote it into the queue by hand, or the setting has changed since
  set_queue '.goals = [{id: "c", prompt: "C", status: "pending", backend: "tmux", agent_args: "--settings=x", cwd: "'"$T"'"}]'
  quiet p tick; eq park "$(status c)"; has "$(field c .park_reason)" "cannot have --settings"; eq 0 "$(opened)"
}

# What the worker says itself counts, and its directory goes away with the goal
tmux_test_worker_reports_by_itself() {
  export PEFLEET_BACKEND=tmux; local place
  ln -s "$PEFLEET" "$T/link"; PEFLEET="$T/link"
  quiet p add a "A"; quiet p tick
  place=$(field a .workspace); [[ "$place" =~ ^pefleet-[0-9a-f]{8}:pf-a:[0-9]+-[0-9]+$ ]] || fail "unexpected place: $place"
  has "$(plog)" "INFO a: to look at the worker: $PEFLEET_TMUX -L ${place%%:*} -f /dev/null attach -t '=pf-a'"
  echo "nothing" > "$STUB/out/pf-a"   # The screen has lost the declaration
  quiet p tick; eq "done" "$(status a)"
  ok test -s "$PEFLEET_HOME/workers/a/${place##*:}/events.jsonl"
  # An upgrade replaces the link, and may remove what is behind it
  eq "$T/link" "$(jq -r '.hooks.Stop[0].hooks[0].command' "$PEFLEET_HOME/workers/a/${place##*:}/settings.json")"
  quiet p rm a; ng test -e "$PEFLEET_HOME/workers/a"
}

tmux_test_agent_that_reports_nothing_parks_without_a_prompt() {
  export PEFLEET_BACKEND=tmux; touch "$STUB/no-hooks"
  quiet p add a "A"; quiet p tick
  eq park "$(status a)"; has "$(field a .park_reason)" "no hook has reported"
  ng quiet p continue a; eq park "$(status a)"; eq 0 "$(tmux_calls '^paste-buffer')"
}

rex_test_agent_that_reports_nothing_parks_without_a_prompt() {
  export PEFLEET_BACKEND=rex
  mkdir -p "$STUB/mute"; touch "$STUB/mute/pf-a"
  quiet p add a "A"; quiet p tick
  eq park "$(status a)"; eq 0 "$(rex_calls '^send')" "nothing is typed into an unknown screen"
  ng quiet p continue a
  eq park "$(status a)"; eq 0 "$(rex_calls '^send')"
}

rex_test_session_of_an_exited_agent_is_closed_on_relaunch() {
  export PEFLEET_BACKEND=rex
  quiet p add a "A"; behave a working; quiet p tick
  rm "$STUB/agents/pf-a"; quiet p tick; eq park "$(status a)"
  behave a "done"; quiet p continue a; quiet p tick
  eq 1 "$(rex_calls '^kill session:1$')"; eq "session:2" "$(field a .workspace)"
  quiet p tick; eq "done" "$(status a)"
}

test_custom_notifier_receives_title_and_body() {
  printf '#!/bin/sh\nprintf "%%s|%%s\\n" "$1" "$2" > "$STUB/custom"\n' > "$T/notify"; chmod +x "$T/notify"
  export PEFLEET_NOTIFY="$T/notify"
  quiet p add a "A"; behave a blocked; quiet p tick; quiet p tick
  has "$(cat "$STUB/custom")" "pefleet: a"; has "$(cat "$STUB/custom")" "|$(field a .park_reason)"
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
  suite ./absent stale_lock_is; answers 2 "not an executable file: ./absent"
  suite "" stale_lock_is; answers 2 "not an executable file"
}

test_suite_says_how_to_build_what_it_tests() {
  mkdir "$T/tests"; cp "$ROOT/tests/run.sh" "$T/tests/"
  OUT=$("$BASH" "$T/tests/run.sh" 2>&1); RC=$?; answers 2 "there is no $T/target/release/pefleet (build it with: cargo build --release)"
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
  suite "$PEFLEET" $all; answers 0 "7 passed, 0 failed (general herdr rex tmux)"
  eq "herdr_test_lists_a_worktree_under_its_repository on herdr,rex_test_backend_is_fixed_at_launch on rex,$lost on herdr,$lost on rex,$lost on tmux,$lock,$only on tmux" "$(ran)"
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
    why="${name#*:}"; name="${name%%:*}"; mkdir "$T/$name"
    if [ "$name" = swapped ]; then sed 's/^test_stale_lock_is/test_old_lock_is/' "$ROOT/tests/run.sh" > "$T/$name/run.sh"
    else awk -v new="$name() { :; }" '/^# --- Running the tests/ { print new } { print }' "$ROOT/tests/run.sh" > "$T/$name/run.sh"; fi
    OUT=$(PEFLEET_UNDER_TEST="$PEFLEET" "$BASH" "$T/$name/run.sh" stale_lock_is 2>&1); RC=$?; answers 2 "$why"
  done
}

test_suite_lists_the_slowest() {
  # One of them sleeps for a second, and the other takes a few commands
  suite "$PEFLEET" --slowest 1 timeout_parks_working stale_lock_is; answers 0 "2 passed, 0 failed"
  eq test_timeout_parks_working_agent "$(sed -n 's/^ *[0-9][0-9.]* s  //p' <<<"$OUT")"
  suite "$PEFLEET" --slowest need_human_par; answers 2 "usage: "
  suite "$PEFLEET" --slowest 0; answers 2 "usage: "
}

test_suite_names_tests_that_take_long() {
  # The test sleeps for a second
  export TEST_SLOW_SECS=1; suite "$PEFLEET" timeout_parks_working; answers 0 "longer than 1 s"
  has "$OUT" " test_timeout_parks_working_agent ("
  export TEST_SLOW_SECS=1000; suite "$PEFLEET" timeout_parks_working; answers 0 "1 passed, 0 failed"
  ng grep -q "longer than" <<<"$OUT"
}

# --- The place of the queue ---------------------------------------------------
# A repository with a linked worktree $T/linked, and pefleet without PEFLEET_HOME. Only the helpers above use that
# variable. The queue that every test begins with is above the repository, so it must never be used here.
setup_unwrapped() {
  setup_repo; echo .pefleet/ > .gitignore; git add .gitignore; git commit -qm ignore
  git worktree add -q -b linked "$T/linked"; PEFLEET_HOME="$T/repo/.pefleet"
}
# Call pefleet in a directory below $T.
in_dir() { local dir="$1"; shift; ( cd "$T/$dir" && exec env -u PEFLEET_HOME "$PEFLEET" "$@" ); }

test_one_queue_for_the_whole_repository() {
  setup_unwrapped
  eq "Created $T/repo/.pefleet/queue.json" "$(in_dir repo/sub init | head -1)"
  has "$(in_dir linked init 2>&1)" "already exists: $T/repo/.pefleet/queue.json"
  quiet in_dir repo add a "A"; quiet in_dir repo/sub add b "B"; quiet in_dir linked/sub add c "C"; quiet in_dir linked add d "D" --cwd sub
  for id in a b c; do eq "$T/repo" "$(field "$id" .cwd)" "$id means the same as from the top"; done
  eq "$T/repo/sub" "$(field d .cwd)"
  # What a copy of the state in a worktree says does not count
  cp -R "$T/repo/.pefleet" "$T/linked/.pefleet"; jq '.goals = []' "$PEFLEET_HOME/queue.json" > "$T/linked/.pefleet/queue.json"
  has "$(in_dir linked list 2>/dev/null)" "c   pending"
  has "$(in_dir linked list 2>&1 >/dev/null)" "There is another queue in $T/linked/.pefleet"
  in_dir linked rm d >/dev/null 2>&1; eq null "$(field d .id | grep . || echo null)"
}

test_a_goal_runs_without_a_wrapper() {
  setup_unwrapped; quiet in_dir repo init; mkdir "$PEFLEET_HOME/extensions"
  printf '%s\n' 'PEFLEET_LOG=a.log' 'PEFLEET_WORKTREE_ROOT=../places' "PEFLEET_WORKTREE_SETUP='echo \"\$PEFLEET_HOME\" > \"$T/setup\"'" > "$PEFLEET_HOME/pefleet.conf"
  # shellcheck disable=SC2016  # expanded inside the check
  printf '#!/bin/sh\necho "$PEFLEET_HOME" > "%s"\n' "$T/check" > "$PEFLEET_HOME/extensions/mine"; chmod +x "$PEFLEET_HOME/extensions/mine"
  steps_file '[{"name": "one", "prompt": "x", "checks": ["mine"]}]' >/dev/null
  mv "$T/steps.json" "$T/linked/sub/steps.json"
  quiet in_dir linked/sub add a "A" --steps-file steps.json; behave a commit:made.txt
  quiet in_dir linked/sub tick; quiet in_dir repo/sub tick
  eq "done" "$(status a)"; eq "$T/places/a" "$(field a .worktree)" "a relative path in the settings starts at the main checkout"
  eq "$PEFLEET_HOME" "$(cat "$T/setup")"; eq "$PEFLEET_HOME" "$(cat "$T/check")"
  ok test -s "$T/repo/a.log"; ng test -e "$T/linked/sub/a.log"; ng test -e "$T/repo/sub/a.log"
}

test_daemon_is_stopped_from_another_worktree() {
  setup_unwrapped; quiet in_dir repo init; export PEFLEET_WAIT_HUMAN=1
  quiet in_dir repo add a "A"; behave a human
  cd "$T/repo/sub" || exit 1
  env -u PEFLEET_HOME "$PEFLEET" run >/dev/null 2>&1 & RUN_PID=$!; trap 'kill "$RUN_PID" 2>/dev/null' EXIT
  ok wait_until grep -q "RUN waiting" "$PEFLEET_HOME/pefleet.log"
  ok grep -q "Stop with: pefleet stop$" "$PEFLEET_HOME/pefleet.log"
  has "$(in_dir linked stop)" "Stopped the daemon (PID $RUN_PID)"; wait "$RUN_PID"
  ng test -e "$PEFLEET_HOME/daemon.pid"
}

test_old_queue_in_a_subdirectory_is_not_lost() {
  setup_unwrapped; quiet env PEFLEET_HOME="$T/repo/sub/.pefleet" "$PEFLEET" init
  local command out
  for command in list init stop run; do
    if out=$(in_dir repo/sub "$command" 2>&1); then fail "$command should fail: $out"; fi
    has "$out" "there is one in $T/repo/sub/.pefleet"
  done
  ng test -e "$PEFLEET_HOME"
  command=$(sed -n 's/^To use that one in the whole repository: //p' <<< "$out"); ( cd "$T/repo/sub" && ok eval "$command" )
  eq "OK: $T/repo/sub/.pefleet" "$(in_dir linked check 2>&1)"
}

terminal_test_doctor() {
  setup_repo; export HERDR_ENV=1
  # There may be no agent on this machine, and a real one must not be called
  mkdir "$T/bin"; printf '#!/bin/sh\necho "2.1.346 (Claude Code)"\n' > "$T/bin/claude"; chmod +x "$T/bin/claude"
  PATH="$T/bin:$PATH"
  local out before; before=$(find "$T" | grep -v "^$STUB" | sort)
  out=$(p doctor) || fail "doctor fails although nothing is missing: $out"
  has "$out" "Claude Code 2.1.346"; has "$out" "State: $PEFLEET_HOME"
  eq "Nothing found that would stop a goal." "$(tail -1 <<< "$out")"
  eq "$before" "$(find "$T" | grep -v "^$STUB" | sort)" "it leaves nothing behind"
  # What stops every goal comes before what stops only some
  p add a "A" --base gone >/dev/null; p add b "B" >/dev/null
  rm "$T/bin/claude"
  out=$(PEFLEET_AGENT_KIND="$T/bin/claude" p doctor); eq 1 $?
  eq "Stops every goal:|Stops only some goals:|pefleet cannot tell whether this is fine, so look yourself:" \
    "$(grep '^[^-].*:$' <<< "$out" | paste -s -d '|' -)"
  has "$out" "- a: there is no gone in $T/repo to start from"
  eq "2 things would stop a goal." "$(tail -1 <<< "$out")"
  eq pending "$(status a)"; eq 0 "$(opened)"
}

test_adopt_from_inside_the_worktree() {
  existing_work; PEFLEET_HOME="$T/repo/.pefleet"; quiet in_dir repo init; echo 'exit 0' | ci
  mkdir "$OLD/below"
  local out; out=$(in_dir elsewhere/below adopt x "X" --steps-file ../../steps.json --branch feature/x --at impl --worktree .. 2>&1)
  has "$out" "worktree  $OLD"; has "$out" "To go back: pefleet rm x"
  eq "$T/repo" "$(field x .cwd)"; eq "$OLD" "$(field x .worktree)"
}

# --- The session for a person ---------------------------------------------------

test_orchestrate_starts_one_session() {
  setup_unwrapped; quiet in_dir repo init
  in_dir linked/sub orchestrate "How is it going?" </dev/null; eq 7 $? "the exit code is that of the agent"
  has "$(cat "$STUB/claude-started")" "pefleet: repo"; has "$(cat "$STUB/claude-started")" "How is it going?"
  mv "$STUB/claude-started" "$STUB/before"
  echo '[{"name": "pefleet: repo", "cwd": "/somewhere", "pid": 23, "sessionId": "0a1b"}]' > "$STUB/claude-sessions.json"
  has "$(in_dir repo orchestrate 2>&1 </dev/null)" "running already, in /somewhere (process 23)"
  ng test -e "$STUB/claude-started"
}

# --- Running the tests --------------------------------------------------------
# A round survives a crash while it handles one goal, and only the log tells. Every executable has to write this word then.
no_crash() { if grep crashed "$PEFLEET_HOME/pefleet.log" 2>/dev/null; then fail "pefleet crashed"; fi; }

command -v jq >/dev/null || { echo "jq is required" >&2; exit 2; }
# Each test runs in a process of its own (--one NAME TERMINAL), so that several can run at the same time.
if [ "${1:-}" = --one ]; then
  TERMINAL="$3"
  case "$2" in test_*) title="$2" ;; *) title="$2 on $3" ;; esac
  # "time" writes one line, and everything the test prints is in $out
  TIMEFORMAT="%R $title"
  { time out=$( ( setup; "$2"; no_crash ) 2>&1 ); rc=$?; } 2>> "${TMPDIR:-/tmp}/times"
  if [ "$rc" -eq 0 ]; then printf 'ok    %s\n' "$title"
  else printf 'FAIL  %s\n%s\n' "$title" "$(sed 's/^/      /' <<<"$out")"; fi
  exit 0
fi
usage() { echo "usage: tests/run.sh [--group general|herdr|rex|tmux | --all-on herdr|rex|tmux] [--slowest N] [part of a test name]..." >&2; exit 2; }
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
[ $# -gt 0 ] || set -- ""   # every name contains the empty part
export TMPDIR; TMPDIR=$(mktemp -d "${TMPDIR:-/tmp}/pefleet-tests.XXXXXX") || exit 1
trap 'rm -rf "${TMPDIR:?}"' EXIT
declare -F | awk '$3 ~ /test_/ {print $3}' > "$TMPDIR/names"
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
parts=()
for part in "$@"; do
  grep -q -F -- "$part" "$TMPDIR/names" || { echo "no test matches: $part" >&2; exit 2; }
  parts+=(-e "$part")
done
# Only the names count, and not the terminal behind them
cut -d ' ' -f 1 "$TMPDIR/runs" | grep -n -F "${parts[@]}" | cut -d : -f 1 > "$TMPDIR/lines"
awk 'NR == FNR { chosen[$1]; next } FNR in chosen' "$TMPDIR/lines" "$TMPDIR/runs" > "$TMPDIR/selected"
[ -s "$TMPDIR/selected" ] || { echo "no test of this group matches: $*" >&2; exit 2; }
# On macOS, /usr/bin/git only looks up the real one and starts it. That doubles the cost of every call.
# A link to the real one would not do: git finds its other files from the path by which it was started
if [ "$(command -v git)" = /usr/bin/git ] && real=$(xcrun -f git 2>/dev/null) && [ -x "$real" ]; then
  PATH="$(dirname "$real"):$PATH"
fi
cores=$(getconf _NPROCESSORS_ONLN 2>/dev/null); case "$cores" in ""|0*|*[!0-9]*) cores=8 ;; esac
jobs="${TEST_JOBS:-$cores}"
< "$TMPDIR/selected" PEFLEET_UNDER_TEST="$PEFLEET" xargs -P "$jobs" -n 2 "$BASH" "$0" --one | tee "$TMPDIR/results"
n_failed=$(grep -c '^FAIL  ' "$TMPDIR/results"); n_passed=$(grep -c '^ok    ' "$TMPDIR/results")
n_lost=$(( $(wc -l < "$TMPDIR/selected") - n_passed - n_failed ))
echo "---"
[ -z "$all_on" ] || groups="all tests on $all_on"
echo "$n_passed passed, $n_failed failed ($groups)"
[ "$n_lost" -eq 0 ] || echo "$n_lost ended without a result"
# Not in a pipe or $( ), where times would tell about the subshell. Its second line is about the finished children
times > "$TMPDIR/cpu"
cpu=$(awk -F '[ms ]+' 'NR == 2 { printf "%d", ($1 + $3) * 60 + $2 + $4 }' "$TMPDIR/cpu")
echo "$SECONDS s elapsed, $cpu s of CPU time, $jobs at a time"
# One long test can hold up all the others. On a quiet machine none takes as long as the default
limit="${TEST_SLOW_SECS:-15}"
slow=$(sort -rn "$TMPDIR/times" | awk -v limit="$limit" '$1 + 0 > limit + 0 { secs = $1; sub(/^[^ ]* /, ""); printf " %s (%.1f s)", $0, secs }')
[ -z "$slow" ] || echo "longer than $limit s, so shorten them unless the machine is busy:$slow"
[ "$slowest" -eq 0 ] || sort -rn "$TMPDIR/times" | head -n "$slowest" | awk '{ secs = $1; sub(/^[^ ]* /, ""); printf "%6.1f s  %s\n", secs, $0 }'
[ "$n_failed" -eq 0 ] && [ "$n_lost" -eq 0 ]
