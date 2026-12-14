#!/usr/bin/env bash
# Does pefleet work with the real terminal and the real Claude Code that are installed here?
#
#   tests/real-run.sh herdr|rex|tmux|orca [--trusted] [--keep]
#
# For a maintainer, before a release or after an update of one of them. All other tests use stand-ins. This starts a
# real agent in the real terminal, with one tiny goal that has two steps and a gate, approves the gate, and merges the
# result. It takes a few minutes and costs a few cents. It ends with YES and 0, with NO and 1, or with 2 if there is no
# answer, because something is missing, somebody has to do something first, or the run was cut off.
#
#   --trusted  do not look whether Claude Code trusts the directory. Use it if that answer is wrong
#   --keep     if something goes wrong, leave the worker open to look at it. The next run closes it
#
# Everything is in ~/pefleet-real-run, or in REAL_RUN_DIR. The path is always the same, because Claude Code and Orca
# remember repositories by their paths, so a person has to prepare it only once. What is in it is new in each run.
#
# It tests target/release/pefleet, or the executable in PEFLEET_UNDER_TEST. Of the other settings in the environment,
# only those that say where a program is count, such as PEFLEET_TMUX. Nothing may take longer than REAL_RUN_LIMIT_SECS.
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd -P)
say() { printf '%s\n' "$@"; }   # each argument is a line
usage() { say "usage: tests/real-run.sh herdr|rex|tmux|orca [--trusted] [--keep]" >&2; exit 2; }
# Nothing was started, so this says nothing about pefleet
not_ready() { say "NOT RUN: $*" >&2; exit 2; }

TERMINAL=""; trusted=""; keep=""
for word in "$@"; do
  case "$word" in
    herdr|rex|tmux|orca) [ -z "$TERMINAL" ] || usage; TERMINAL="$word" ;;
    --trusted) trusted=1 ;;
    --keep) keep=1 ;;
    *) usage ;;
  esac
done
[ -n "$TERMINAL" ] || usage
for program in jq git claude; do command -v "$program" >/dev/null || not_ready "$program is not in the PATH"; done

PEFLEET="${PEFLEET_UNDER_TEST:-$ROOT/target/release/pefleet}"
case "$PEFLEET" in /*) ;; *) PEFLEET="$PWD/$PEFLEET" ;; esac
[ -x "$PEFLEET" ] || not_ready "there is no $PEFLEET. Run: cargo build --release"
LIMIT="${REAL_RUN_LIMIT_SECS:-300}"

# The settings of the person are about other queues, and git may have been told about another repository
for name in $(compgen -e); do
  case "$name" in
    PEFLEET_HERDR|PEFLEET_REX|PEFLEET_TMUX|PEFLEET_ORCA|PEFLEET_PS|PEFLEET_STTY) ;;
    PEFLEET_*|GIT_DIR|GIT_WORK_TREE|GIT_INDEX_FILE|GIT_COMMON_DIR|GIT_OBJECT_DIRECTORY) unset "$name" ;;
  esac
done

# Herdr has one list of agents for all queues, so no goal of somebody else may have this name
GOAL=two-step-trial

# --- The directory --------------------------------------------------------------
DIR="${REAL_RUN_DIR:-$HOME/pefleet-real-run}"
MARK=".made-by-real-run"
if [ -e "$DIR" ] && [ ! -e "$DIR/$MARK" ]; then
  not_ready "$DIR is there already, and this script has not made it. Set REAL_RUN_DIR to another path"
fi
{ mkdir -p "$DIR" && : > "$DIR/$MARK"; } || not_ready "cannot write into $DIR"
DIR=$(cd "$DIR" && pwd -P)
REPO="$DIR/repo"; WORKTREE="$DIR/repo.worktrees/$GOAL"; BRANCH="pefleet/$GOAL"
# With this, git is not asked for another place, and no other queue is touched
export PEFLEET_HOME="$REPO/.pefleet"
QUEUE="$PEFLEET_HOME/queue.json"; LOG="$PEFLEET_HOME/pefleet.log"

if ! mkdir "$DIR/lock" 2>/dev/null; then
  other=$(cat "$DIR/lock/pid" 2>/dev/null)
  if [ -z "$other" ] || kill -0 "$other" 2>/dev/null; then
    not_ready "another run seems to use $DIR (PID ${other:-unknown}). If there is none, remove $DIR/lock"
  fi
fi
echo $$ > "$DIR/lock/pid"
trap 'rm -rf "${DIR:?}/lock"' EXIT

# --- Looking --------------------------------------------------------------------
goal() { jq -r --arg id "$GOAL" --arg key "$1" '.goals[] | select(.id == $id) | .[$key] // empty' "$QUEUE" 2>/dev/null; }
commits() { git -C "$REPO" rev-list --count "main..$BRANCH" 2>/dev/null || echo 0; }

# Does the terminal have the place of the worker? It is asked directly, because pefleet could be wrong about it.
# $1: the workspace of the goal, $2: its pane, both as in the queue
has_place() {
  local answer
  case "$TERMINAL" in
    herdr) answer=$("${PEFLEET_HERDR:-herdr}" workspace list 2>/dev/null) ;;
    rex) answer=$("${PEFLEET_REX:-rex}" --autostart=false ls --json 2>/dev/null) ;;
    orca) answer=$(env -u ORCA_TERMINAL_HANDLE -u ORCA_ENVIRONMENT "${PEFLEET_ORCA:-orca}" terminal list --json 2>/dev/null) ;;
    tmux) "${PEFLEET_TMUX:-tmux}" -L "${1%%:*}" -f /dev/null list-panes -a -F '#{pane_id}' 2>/dev/null |
            cut -d '|' -f 1 | grep -qxF -e "$2"; return ;;
  esac
  # Wherever the name is in the answer
  jq -e --arg space "$1" --arg pane "$2" 'any(.. | strings; . == $space or . == $pane)' <<< "$answer" >/dev/null 2>&1
}

# --- Cleaning up ----------------------------------------------------------------
daemon=""
stop_daemon() {
  [ ! -d "$PEFLEET_HOME" ] || "$PEFLEET" stop >/dev/null 2>&1
  [ -z "$daemon" ] || wait "$daemon" 2>/dev/null
  daemon=""
}

# Close the worker of this run, or of one that was cut off, and remove its worktree. Fails if something of it is left.
close_worker() {
  local space pane try
  stop_daemon
  [ -n "$(goal id)" ] || return 0   # pefleet has cleaned up already, or there never was one
  space=$(goal workspace); pane=$(goal pane)
  "$PEFLEET" "done" "$GOAL" >/dev/null 2>&1
  for try in 1 2 3; do
    # pefleet keeps what is not committed. Here, nobody needs it. A worker can still write, so this is done again
    [ ! -d "$WORKTREE" ] || { git -C "$WORKTREE" reset -q --hard; git -C "$WORKTREE" clean -fdq; } >/dev/null 2>&1
    if "$PEFLEET" clean "$GOAL" > "$DIR/clean.txt" 2>&1; then break; fi
    [ "$try" -lt 3 ] || { cat "$DIR/clean.txt"; return 1; }
    sleep 1
  done
  [ -z "$space" ] || ! has_place "$space" "$pane"
}

# Each daemon leaves a note about its queue, for `pefleet top --all`
forget_queue() {
  local note state="$HOME/.local/state"
  case "${XDG_STATE_HOME:-}" in /*) state="$XDG_STATE_HOME" ;; esac
  for note in "$state"/pefleet/queues/*.json; do
    [ ! -f "$note" ] || ! jq -e --arg home "$PEFLEET_HOME" '.home == $home' "$note" >/dev/null 2>&1 || rm -f "$note"
  done
}

# A new repository with one commit. Its settings let the agent do what the goal needs, and nothing else.
new_repository() {
  rm -rf "${DIR:?}/repo" "${DIR:?}/repo.worktrees" "${DIR:?}/clean.txt"
  mkdir -p "$REPO/.claude" && cd "$REPO" && git init -q . && git symbolic-ref HEAD refs/heads/main &&
    git config user.name "pefleet real run" && git config user.email real-run@example.invalid &&
    git config commit.gpgsign false && git config core.hooksPath /dev/null &&
    echo '{"permissions": {"allow": ["Edit", "Write", "Bash(git add:*)", "Bash(git commit:*)"]}}' > .claude/settings.json &&
    echo '.pefleet/' > .gitignore && git add -f .gitignore .claude && git commit -q -m "Initial commit"
}

# --- What somebody has to do first ------------------------------------------------
say "pefleet with the real $TERMINAL and the real Claude Code, in $DIR"
if [ -e "$QUEUE" ]; then
  close_worker || not_ready "something of an earlier run is still there. Close its worker in $TERMINAL, remove $DIR/repo and $DIR/repo.worktrees, and try again"
fi
forget_queue
new_repository || not_ready "cannot make a repository in $DIR"

steps="$DIR/steps.json"
cat > "$steps" <<'JSON'
[
  { "name": "write", "prompt": "Create the file greeting.txt with the single line: one\nThen run `git add greeting.txt`, and after that, as a command of its own, `git commit -m one`. Do nothing else." },
  { "name": "look", "type": "gate", "note": "tests/real-run.sh approves this by itself" },
  { "name": "extend", "prompt": "Add a second line to greeting.txt: two\nThen run `git add greeting.txt`, and after that, as a command of its own, `git commit -m two`. Do nothing else." }
]
JSON
prepared() {
  "$PEFLEET" init && cat > "$PEFLEET_HOME/pefleet.conf" <<CONF &&
PEFLEET_BACKEND=$TERMINAL
PEFLEET_AGENT_ARGS="--model haiku"
PEFLEET_NOTIFY=true
PEFLEET_TICK_SECS=2
PEFLEET_DIALOG_SECS=30
CONF
    "$PEFLEET" add "$GOAL" "A trial of pefleet with a tiny text file" --steps-file "$steps" --artifact greeting.txt
}
out=$(prepared 2>&1) || not_ready "cannot add a goal: $out"

# All that is missing is said at once
missing=""
found=$("$PEFLEET" doctor 2>&1) || missing=1
fine=$(sed -n 's/^Fine: //p' <<< "$found")
version_of() { grep -oE "$1 [0-9][^ ;,]*" <<< "$fine" | head -n 1; }
terminal_version=$(version_of '(Herdr|Rex|tmux|Orca)'); claude_version=$(version_of 'Claude Code')
pefleet_version=$("$PEFLEET" --version)
[ -n "$terminal_version" ] && [ -n "$claude_version" ] || missing=1
if [ -n "$missing" ]; then say "" "$found"; fi
# pefleet does not read this file of Claude Code, and neither does it have to. Here, it only saves a minute
config="${CLAUDE_CONFIG_DIR:-$HOME}/.claude.json"
if [ -z "$trusted" ] && ! jq -e --arg repo "$REPO" '.projects | to_entries | any(.value.hasTrustDialogAccepted == true
    and (.key as $dir | $repo == $dir or ($repo | startswith($dir + "/"))))' "$config" >/dev/null 2>&1; then
  missing=1
  say "" "Claude Code does not seem to trust the repository of this script. Do this once, and say that you trust the folder:" \
    "  cd '$REPO' && claude" \
    "If you have done that already, add --trusted."
fi
if [ -n "$missing" ]; then
  rm -rf "${PEFLEET_HOME:?}"
  say ""
  not_ready "do what is said above, and start this again. No agent was started"
fi
say "  $pefleet_version, $terminal_version, $claude_version, $(uname -s)" \
  "  One agent (haiku) works for a few minutes, for a few cents. Nothing more is needed from you."

# --- The run --------------------------------------------------------------------
failed=0; cut=""
good() { say "ok    $*"; }
bad() { say "FAIL  $*"; failed=1; }
# $1: what is said if the last command succeeded, $2: if it failed
judge() { if [ "$?" -eq 0 ]; then good "$1"; else bad "$2"; fi; }

finish() {
  trap '' INT TERM HUP
  if [ "$failed" -eq 0 ]; then
    stop_daemon
  elif [ -n "$keep" ]; then
    stop_daemon
    say "" "The worker is left as it is. To go on by hand: export PEFLEET_HOME='$PEFLEET_HOME'"
  elif ! close_worker; then
    say "" "The worker could not be closed. Close it in $TERMINAL: $(goal agent) (its place: $(goal workspace))"
  fi
  forget_queue
  if [ "$failed" -ne 0 ]; then
    say "" "The last lines of the log:"; tail -n 8 "$LOG" 2>/dev/null | sed 's/^/  /'
    say "" "The log and the notes are in $PEFLEET_HOME until the next run."
    [ -z "$cut" ] || { say "NO ANSWER: the run was cut off"; exit 2; }
    say "NO: $pefleet_version does not work as expected with $terminal_version and $claude_version"
    exit 1
  fi
  # An empty one stays, because Claude Code and Orca know the path
  new_repository || say "cannot make the empty repository for the next run in $DIR"
  say "" "An empty repository stays in $DIR for the next run. Claude Code keeps the transcript of the worker." \
    "YES: $pefleet_version works with $terminal_version and $claude_version" "" \
    "For the table in docs/TERMINALS.md, in place of the row of this terminal:" \
    "| $terminal_version | ${claude_version##* } | ${pefleet_version##* } | $(uname -s | sed 's/Darwin/macOS/') | $(date +%Y-%m-%d) |"
  exit 0
}
# shellcheck disable=SC2329  # for trap
cut_off() { cut=1; bad "this run was cut off"; finish; }
trap cut_off INT TERM HUP

# Wait until a command succeeds. $1: what for. Ends the run if that cannot happen any more
wait_for() {
  local what="$1" begin=$SECONDS; shift
  until "$@"; do
    if [ "$(goal status)" = park ]; then bad "$what: the goal was parked: $(goal park_reason)"; finish; fi
    if ! kill -0 "$daemon" 2>/dev/null; then
      "$@" && break   # it did this last
      bad "$what: the daemon has ended: $(tail -n 3 "$PEFLEET_HOME/run.txt")"; finish
    fi
    if [ $((SECONDS - begin)) -ge "$LIMIT" ]; then bad "$what: not within $LIMIT s. The goal is at: $(goal status)"; finish; fi
    sleep 1
  done
  took=$((SECONDS - begin))
}
# shellcheck disable=SC2329  # for wait_for, like the other two
is() { [ "$(goal status)" = "$1" ]; }
# shellcheck disable=SC2329
started() { [ -n "$(goal prompted_step)" ]; }

"$PEFLEET" run > "$PEFLEET_HOME/run.txt" 2>&1 &
daemon=$!

wait_for "the agent starts and gets its first request" started
good "the agent has started and got its first request ($took s)"

wait_for "the first step" is gate
n=$(commits); [ "$n" -eq 1 ]
judge "the first step is done with one commit, and the goal waits at the gate ($took s)" \
  "the goal is at the gate with $n commits and not with one"
space=$(goal workspace); pane=$(goal pane)
seen=""; ! has_place "$space" "$pane" || seen=1

out=$("$PEFLEET" approve "$GOAL" 2>&1) || { bad "the gate cannot be approved: $out"; finish; }
wait_for "the second step" is "done"
n=$(commits); [ "$n" -eq 2 ]
judge "after the approval, the second step is done with another commit ($took s)" \
  "the goal is done with $n commits and not with two"
[ "$(goal pane)" = "$pane" ]
judge "one worker did both steps" "the second step was done by another worker"

# How long a worker is silent comes from the same file, the transcript of Claude Code
tokens=$("$PEFLEET" times "$GOAL" --tokens --json 2>/dev/null |
  jq -r '[.steps[] | select(.step != "look") | .tokens] | if length == 2 and all(. != null) then [.. | numbers] | add else empty end')
[ "${tokens:-0}" -gt 0 ]
judge "the transcript can be read: ${tokens:-0} tokens, with those from the cache" \
  "the tokens cannot be read from the transcript of Claude Code"

out=$(git -C "$REPO" merge -q "$BRANCH" 2>&1) || { bad "the branch cannot be merged: $out"; finish; }
# shellcheck disable=SC2329
gone() { [ -f "$QUEUE" ] && [ -z "$(goal id)" ] && ! kill -0 "$daemon" 2>/dev/null; }
wait_for "cleaning up after the merge" gone
wait "$daemon"; code=$?; daemon=""
[ "$code" -eq 0 ]
judge "after the merge, the goal has left the queue and the daemon has ended by itself ($took s)" \
  "the daemon has ended with $code"
[ ! -e "$WORKTREE" ] && ! git -C "$REPO" rev-parse -q --verify "refs/heads/$BRANCH" >/dev/null
judge "the worktree and the branch are gone" "the worktree or the branch is still there"
if [ -z "$seen" ]; then bad "$TERMINAL did not list the place of the worker ($space), so see yourself whether it is closed"
elif has_place "$space" "$pane"; then bad "$TERMINAL still has the place of the worker ($space)"
else good "$TERMINAL has closed the place of the worker"; fi

warnings=$(grep -E '^[^ ]+ [^ ]+ (WARN|ERROR) ' "$LOG")
[ -z "$warnings" ]
judge "no warnings in the log" "there are warnings in the log: $warnings"
finish
