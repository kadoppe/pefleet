#!/usr/bin/env bash
# Does pefleet work with the real terminal and the real Claude Code, or Codex CLI, that are installed here?
#
#   tests/real-run.sh herdr|rex|tmux|orca [--agent-kind codex] [--trusted] [--keep] [--unless <row>]
#
# For a maintainer, before a release or after an update of one of them. All other tests use stand-ins. This starts a
# real agent in the real terminal, with one tiny goal that has two steps and a gate, looks for the card that the agent has
# to write for the gate, approves it, and merges the result. It takes about a minute and costs a few cents. It ends with
# YES and 0, with NO and 1, or with 2 if there is no answer, because something is missing, somebody has to do something
# first, or the run was cut off.
#
#   --agent-kind codex  the goal gets Codex CLI instead of Claude Code, with --approve-for-me, so that its sandbox lets
#              the commits and the card through. Only on Herdr and Rex. Start `codex` once in the repository that the
#              script names, and trust it, before the first run
#   --trusted  do not look whether Claude Code trusts the directory. Use it if that answer is wrong
#   --keep     if something goes wrong, leave the worker open to look at it. The next run closes it
#   --unless   a row that an earlier run has printed. If the versions of the terminal and of Claude Code are still those,
#              no agent starts, and it ends with 3. tests/nightly-real-run.sh uses this
#
# Everything is in ~/pefleet-real-run, or in REAL_RUN_DIR. The path is always the same, because Claude Code and Orca
# remember repositories by their paths, so a person has to prepare it only once. What is in it is new in each run.
#
# It tests target/release/pefleet, or the executable in PEFLEET_UNDER_TEST. The agent has to call that one too, although it
# finds another one by the name. Of the other settings in the environment, only those that say where a program is count,
# such as PEFLEET_TMUX.
# It waits for each of the steps for REAL_RUN_LIMIT_SECS at most, which is 300. One run at a time.
#
# If the server of Rex does not run, it starts for this, and brings back the old sessions of the person. They stay.
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd -P)
# Each argument is a line. Nobody may be there to read it. bash 3.2 then keeps the text, and the next $(...) would have it
# in its result. So another line takes it to where it disturbs nobody
say() { printf '%s\n' "$@" 2>/dev/null || printf '\n' >/dev/null; }
usage() { say "usage: tests/real-run.sh herdr|rex|tmux|orca [--agent-kind codex] [--trusted] [--keep] [--unless <row>]" >&2; exit 2; }
# Nothing was started, so this says nothing about pefleet
not_ready() { say "NOT RUN: $*" >&2; exit 2; }

TERMINAL=""; trusted=""; keep=""; unless=""; AGENT=claude
while [ $# -gt 0 ]; do
  case "$1" in
    herdr|rex|tmux|orca) [ -z "$TERMINAL" ] || usage; TERMINAL="$1" ;;
    --agent-kind) [ $# -gt 1 ] && [ "$2" = codex ] || usage; AGENT=codex; shift ;;
    --trusted) trusted=1 ;;
    --keep) keep=1 ;;
    --unless) [ $# -gt 1 ] || usage; unless="$2"; shift ;;
    *) usage ;;
  esac
  shift
done
[ -n "$TERMINAL" ] || usage
case "$AGENT $TERMINAL" in "codex tmux" | "codex orca") not_ready "pefleet refuses Codex CLI in $TERMINAL. Use herdr or rex" ;; esac
for program in jq git "$AGENT"; do command -v "$program" >/dev/null || not_ready "$program is not in the PATH"; done

PEFLEET="${PEFLEET_UNDER_TEST:-$ROOT/target/release/pefleet}"
case "$PEFLEET" in /*) ;; *) PEFLEET="$PWD/$PEFLEET" ;; esac
[ -x "$PEFLEET" ] || not_ready "there is no $PEFLEET. Run: cargo build --release"
LIMIT="${REAL_RUN_LIMIT_SECS:-300}"
# Stand-ins answer within a tick. Keep the same deadline for a missing answer.
tick=2 poll=1
if [ "${REAL_RUN_FAST:-}" = 1 ]; then tick=1 poll=0.2; fi

# The settings of the person are about other queues, and git may have been told about another repository
for name in $(compgen -e); do
  case "$name" in
    PEFLEET_HERDR|PEFLEET_REX|PEFLEET_TMUX|PEFLEET_ORCA|PEFLEET_PS|PEFLEET_STTY) ;;
    # From which terminal of Orca this was started. As in pefleet, Orca must not take that into account
    ORCA_AGENT_SESSION_ID|ORCA_PANE_KEY|ORCA_TAB_ID|ORCA_TERMINAL_HANDLE|ORCA_WORKSPACE_ID|ORCA_WORKTREE_ID) unset "$name" ;;
    ORCA_CLI_CWD|ORCA_ENVIRONMENT|ORCA_PAIRING_CODE|ORCA_REMOTE_PAIRING) unset "$name" ;;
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
case "$DIR" in *:*) not_ready "a directory with a colon cannot be in the PATH of the agent: $DIR. Set REAL_RUN_DIR to another path" ;; esac
REPO="$DIR/repo"; WORKTREE="$DIR/repo.worktrees/$GOAL"; BRANCH="pefleet/$GOAL"
# What the agent finds as `pefleet`, which is not the tested one, and one line with the arguments for each call of it
BIN="$DIR/bin"; CALLS="$DIR/calls.txt"
# With these, git is not asked for another place, no other queue is touched, and nobody gets a notification
export PEFLEET_SANDBOX="$DIR" PEFLEET_HOME="$REPO/.pefleet"
QUEUE="$PEFLEET_HOME/queue.json"; LOG="$PEFLEET_HOME/pefleet.log"

# Never taken over: two runs could do that at the same moment
mkdir "$DIR/lock" 2>/dev/null ||
  not_ready "another run uses $DIR, or was killed there (PID $(cat "$DIR/lock/pid" 2>/dev/null)). If it has ended, remove $DIR/lock"
echo $$ > "$DIR/lock/pid"
trap 'rm -rf "${DIR:?}/lock"' EXIT
# So that the line above counts for these too. There is no worker yet
trap 'exit 2' INT TERM HUP PIPE

# --- Looking --------------------------------------------------------------------
# Never the repository of somebody else around this directory, even if one of ours is damaged
git() { GIT_CEILING_DIRECTORIES="$DIR" command git "$@"; }
goal() { jq -r --arg id "$GOAL" --arg key "$1" '.goals[] | select(.id == $id) | .[$key] // empty' "$QUEUE" 2>/dev/null; }
commits() { git -C "$REPO" rev-list --count "main..$BRANCH" 2>/dev/null || echo 0; }

# Run a program for 10 seconds at most, with its output in $DIR/answer.txt. Ends with its exit code
limited() {
  local pid n=0
  "$@" > "$DIR/answer.txt" 2>&1 &
  pid=$!
  while kill -0 "$pid" 2>/dev/null; do
    [ "$n" -lt 50 ] || { kill -9 "$pid" 2>/dev/null; break; }
    n=$((n + 1)); sleep 0.2
  done
  wait "$pid" 2>/dev/null
}

# Does the terminal have the place of the worker? It is asked directly, because pefleet could be wrong about it.
# 0: yes, 1: no, 2: there is no answer that can be understood
# $1: the workspace of the goal, $2: its pane, both as in the queue
has_place() {
  local code filter
  case "$TERMINAL" in
    herdr) filter='.result.workspaces'; limited "${PEFLEET_HERDR:-herdr}" workspace list ;;
    rex) filter='.'; limited "${PEFLEET_REX:-rex}" --autostart=false ls --json ;;
    # One that is not connected has ended
    orca) filter='.result.terminals | map(select(.connected != false))'
      limited "${PEFLEET_ORCA:-orca}" terminal list --limit=100000 --json ;;
    tmux) limited "${PEFLEET_TMUX:-tmux}" -L "${1%%:*}" -f /dev/null list-panes -a -F '#{pane_id}' ;;
  esac
  code=$?
  # Without its last place, the server can end
  case "$TERMINAL $code" in
    "rex 4") return 1 ;;
    "tmux 1") if grep -qE 'no server running|No such file or directory' "$DIR/answer.txt"; then return 1; fi ;;
  esac
  [ "$code" -eq 0 ] || return 2
  if [ "$TERMINAL" = tmux ]; then cut -d '|' -f 1 "$DIR/answer.txt" | grep -qxF -e "$2"; return; fi
  # Wherever the name is in there
  code=$(jq -r --arg space "$1" --arg pane "$2" "$filter"' | if type == "array" or type == "object"
    then (if any(.. | strings; . == $space or . == $pane) then 0 else 1 end) else 2 end' "$DIR/answer.txt" 2>/dev/null)
  return "${code:-2}"
}

# --- Cleaning up ----------------------------------------------------------------
daemon=""
stop_daemon() {
  local n=0
  if [ -z "$daemon" ]; then
    # That of a run that was killed
    [ ! -d "$PEFLEET_HOME" ] || "$PEFLEET" stop >/dev/null 2>&1
    return 0
  fi
  # Not with `pefleet stop`, which does not find one that is only beginning. The second signal ends it at once
  kill "$daemon" 2>/dev/null
  while kill -0 "$daemon" 2>/dev/null; do
    n=$((n + 1)); sleep 0.2
    case "$n" in 100) kill "$daemon" 2>/dev/null ;; 150) kill -9 "$daemon" 2>/dev/null ;; esac
  done
  wait "$daemon" 2>/dev/null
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
  [ -n "$space" ] || return 0
  has_place "$space" "$pane"
  [ "$?" -eq 1 ]
}

# Herdr lists the worker under its repository. For that, it takes a workspace that is open there, or opens one, which
# stays. pefleet leaves it, because people work there. Here, nobody does.
# The IDs of all workspaces before the run. The file is there until that of the repository is closed, so the next run
# can do it if this one is killed
BEFORE="$DIR/workspaces-before.txt"
# $1: what to print of which workspaces, in jq. Fails without an answer
workspaces() {
  limited "${PEFLEET_HERDR:-herdr}" workspace list &&
    jq -er --arg repo "$REPO" ".result.workspaces | arrays | (.[] | $1), \"\"" "$DIR/answer.txt" 2>/dev/null
}
# Fails if the next run has to try again
close_repository() {
  local id panes why found again=0
  [ -e "$BEFORE" ] || return 0
  # shellcheck disable=SC2016  # $repo is a variable of jq
  if ! found=$(workspaces 'select(.worktree.checkout_path? == $repo) | "\(.workspace_id) \(.pane_count)"'); then
    say "" "Herdr does not answer. It may still have a workspace for $REPO, which this script has caused. The next run closes it."
    return 1
  fi
  while read -r id panes; do
    if [ -z "$id" ] || grep -qxF -e "$id" "$BEFORE"; then continue; fi
    why=""
    if [ "$id" = "${HERDR_WORKSPACE_ID:-}" ]; then why="this script runs in it"
    elif [ "$panes" != 1 ]; then why="it has $panes panes"
    elif limited "${PEFLEET_HERDR:-herdr}" workspace close "$id"; then say "      closed the workspace of the repository in Herdr ($id)"
    else why="Herdr has not closed it"; again=1; fi
    [ -z "$why" ] || say "" "Herdr has opened a workspace for $REPO, and it is still there: $id ($why). Close it yourself."
  done <<< "$found"
  [ "$again" -ne 0 ] || rm -f "$BEFORE"
  return "$again"
}

# The request has to lead the agent to the pefleet that is tested, whichever is installed. So the name `pefleet` leads it
# to a stand-in for an older one, which refuses every card. A terminal can start the agent with the PATH of its server, and
# the shell of the agent reads the files of the person. What is the same in all terminals is that Claude Code reads the
# settings of the repository. Before each command, it runs what a hook has written into CLAUDE_ENV_FILE, and that comes
# after those files.
settings_for_agent() {
  jq -n --arg bin "$BIN" '("export PATH=" + ($bin | @sh) + ":\"$PATH\"") as $line | {
    permissions: {allow: ["Edit", "Write", "Bash(git add:*)", "Bash(git commit:*)"]},
    hooks: {SessionStart: [{hooks: [{type: "command",
      command: ("printf \u0027%s\\n\u0027 " + ($line | @sh) + " >> \"$CLAUDE_ENV_FILE\"")}]}]}}'
}
older_for_agent() {
  mkdir -p "$BIN" && cat > "$BIN/pefleet" <<SCRIPT && chmod +x "$BIN/pefleet"
#!/usr/bin/env bash
# Made by tests/real-run.sh for the agent in the trial: an older pefleet, and a note of each call that needs a newer one
[ "\${1:-}" != --version ] || { echo "pefleet 0.0.0"; exit 0; }
echo "\$*" | tr '\n' ' ' >> $(printf %q "$CALLS")
echo >> $(printf %q "$CALLS")
echo "this is not the pefleet that the request names" >&2
exit 1
SCRIPT
}

# A new repository with one commit. Its settings let the agent do what the goal needs, and nothing else.
new_repository() {
  rm -rf "${DIR:?}/repo" "${DIR:?}/repo.worktrees" "${DIR:?}/clean.txt" "${DIR:?}/answer.txt" \
    "${DIR:?}/state" "${DIR:?}/tmp" "${DIR:?}/notifications.log" "${CALLS:?}" "${CALLS:?}".*
  older_for_agent && mkdir -p "$REPO/.claude" && cd "$REPO" && git init -q . && git symbolic-ref HEAD refs/heads/main &&
    git config user.name "pefleet real run" && git config user.email real-run@example.invalid &&
    git config commit.gpgsign false && git config core.hooksPath /dev/null &&
    settings_for_agent > .claude/settings.json &&
    echo '.pefleet/' > .gitignore && git add -f .gitignore .claude && git commit -q -m "Initial commit"
}

# --- What somebody has to do first ------------------------------------------------
case "$AGENT" in codex) AGENT_NAME="Codex CLI" ;; *) AGENT_NAME="Claude Code" ;; esac
say "pefleet with the real $TERMINAL and the real $AGENT_NAME, in $DIR"
if [ -e "$QUEUE" ]; then
  close_worker || not_ready "something of an earlier run is still there. Close its worker in $TERMINAL, remove $DIR/repo and $DIR/repo.worktrees, and try again"
fi
close_repository || [ "$TERMINAL" != herdr ] || not_ready "a workspace of an earlier run may still be there"
new_repository || not_ready "cannot make a repository in $DIR"

steps="$DIR/steps.json"
cat > "$steps" <<'JSON'
[
  { "name": "write", "prompt": "Create the file greeting.txt with the single line: one\nThen run `git add greeting.txt`, and after that, as a command of its own, `git commit -m one`. Do nothing else." },
  { "name": "look", "type": "gate", "note": "tests/real-run.sh approves this by itself" },
  { "name": "extend", "prompt": "Add a second line to greeting.txt: two\nThen run `git add greeting.txt`, and after that, as a command of its own, `git commit -m two`. Do nothing else." }
]
JSON
# The real agents write their records where they always do. Inside the sandbox, pefleet would look for them in it.
prepared() {
  "$PEFLEET" init && cat > "$PEFLEET_HOME/pefleet.conf" <<CONF &&
PEFLEET_BACKEND=$TERMINAL
PEFLEET_AGENT_ARGS="--model haiku"
PEFLEET_TRANSCRIPT_ROOT="${CLAUDE_CONFIG_DIR:-$HOME/.claude}/projects"
PEFLEET_CODEX_HOME="${CODEX_HOME:-$HOME/.codex}"
PEFLEET_TICK_SECS=$tick
PEFLEET_MIN_FREE_GB=0
PEFLEET_DIALOG_SECS=30
CONF
    "$PEFLEET" add "$GOAL" "A trial of pefleet with a tiny text file" --steps-file "$steps" --artifact greeting.txt \
      ${for_agent[@]+"${for_agent[@]}"}
}
# Codex gets neither the arguments of the settings, which are for Claude Code, nor the permissions that pefleet gives
# Claude Code. Its automatic reviewer decides about what its sandbox does not let through.
for_agent=()
[ "$AGENT" = claude ] || for_agent=(--agent-kind codex --agent-args --approve-for-me)
out=$(prepared 2>&1) || not_ready "cannot add a goal: $out"

# All that is missing is said at once
missing=""
found=$("$PEFLEET" doctor 2>&1) || missing=1
fine=$(sed -n 's/^Fine: //p' <<< "$found")
version_of() { grep -oE "$1 [0-9][^ ;,]*" <<< "$fine" | head -n 1; }
terminal_version=$(version_of '(Herdr|Rex|tmux|Orca)'); claude_version=$(version_of "$AGENT_NAME")
pefleet_version=$("$PEFLEET" --version)
[ -n "$terminal_version" ] && [ -n "$claude_version" ] || missing=1
if [ -n "$missing" ]; then say "" "$found"; fi
# pefleet does not read this file of Claude Code, and neither does it have to. Here, it only saves a minute
config="${CLAUDE_CONFIG_DIR:-$HOME}/.claude.json"
if [ -z "$trusted" ] && [ "$AGENT" = claude ] && ! jq -e --arg repo "$REPO" '.projects | to_entries | any(.value.hasTrustDialogAccepted == true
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
case "$unless" in "| $terminal_version | ${claude_version##* } | "*)
  rm -rf "${PEFLEET_HOME:?}"
  say "NOT NEEDED: there is a row for $terminal_version and $claude_version already. No agent was started"
  exit 3 ;;
esac

# --- The run --------------------------------------------------------------------
failed=0; cut=""; starting=""
good() { say "ok    $*"; }
bad() { say "FAIL  $*"; failed=1; }
# $1: what is said if the last command succeeded, $2: if it failed
judge() { if [ "$?" -eq 0 ]; then good "$1"; else bad "$2"; fi; }

finish() {
  trap '' INT TERM HUP PIPE
  if [ "$failed" -eq 0 ]; then
    stop_daemon
  elif [ -n "$keep" ]; then
    stop_daemon
    say "" "The worker is left as it is. To go on by hand: export PEFLEET_HOME='$PEFLEET_HOME'"
    [ ! -e "$BEFORE" ] || say "Herdr can have a workspace for $REPO too. The next run closes both."
  elif ! close_worker; then
    say "" "The worker could not be closed. Close it in $TERMINAL: $(goal agent) (its place: $(goal workspace))"
  fi
  [ "$failed" -ne 0 ] && [ -n "$keep" ] || close_repository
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
cut_off() {
  trap '' INT TERM HUP PIPE
  # Between the start of the daemon and the line that keeps its PID
  [ -z "$starting" ] || daemon=$!
  cut=1; bad "this run was cut off"; finish
}
# PIPE: whoever reads the output has gone, such as `tee` after Ctrl-C
trap cut_off INT TERM HUP PIPE

say "  $pefleet_version, $terminal_version, $claude_version, $(uname -s)" \
  "  One agent (haiku) works for about a minute, for a few cents. Nothing more is needed from you."
# After an update, the server of Herdr can still be the old one, and then that does the work
if [ "$TERMINAL" = herdr ] && limited "${PEFLEET_HERDR:-herdr}" status; then
  grep -i version "$DIR/answer.txt" | sed 's/^ */  herdr status: /'
fi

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
    sleep "$poll"
  done
  took=$((SECONDS - begin))
}
# shellcheck disable=SC2329  # for wait_for, like the other two
is() { [ "$(goal status)" = "$1" ]; }
# shellcheck disable=SC2329
started() { [ -n "$(goal prompted_step)" ]; }

if [ "$TERMINAL" = herdr ]; then
  out=$(workspaces .workspace_id) || not_ready "Herdr does not answer"
  { echo "$out" > "$BEFORE.new" && mv "$BEFORE.new" "$BEFORE"; } || not_ready "cannot write into $DIR"
fi

starting=1
# With the older one in its PATH too, pefleet can know that the name does not do
PATH="$BIN:$PATH" "$PEFLEET" run > "$PEFLEET_HOME/run.txt" 2>&1 &
daemon=$!; starting=""

wait_for "the agent starts and gets its first request" started
good "the agent has started and got its first request ($took s)"

wait_for "the first step" is gate
n=$(commits); [ "$n" -eq 1 ]
judge "the first step is done with one commit, and the goal waits at the gate ($took s)" \
  "the goal is at the gate with $n commits and not with one"
# Why the gate has no card that a person could decide from, or nothing. The card is in the sandbox, so it is of this run
card_fault() {
  local tip read by_name
  by_name="the agent has called another pefleet than the request names: pefleet $(tail -n 1 "$CALLS" 2>/dev/null)"
  tip=$(git -C "$REPO" rev-parse "$BRANCH" 2>/dev/null)
  if ! read=$(jq -er --arg goal "$GOAL" 'select(.goal == $goal) | .commit // "none"' "$DIR"/state/cards/*.json 2>/dev/null); then
    if [ -s "$CALLS" ]; then echo "there is none, and $by_name"
    else echo "there is none. The transcript of the agent says whether it was refused, or never written"; fi
  elif [ "$read" != "$tip" ]; then echo "it is about the commit $read, and the branch is at $tip"
  # Also if the agent has found the right one by itself after that
  elif [ -s "$CALLS" ]; then echo "$by_name"
  fi
}
fault=$(card_fault)
[ -z "$fault" ]
judge "the agent has written the card for the gate, and has not called the older pefleet" "the card for the gate is missing or wrong: $fault"
space=$(goal workspace); pane=$(goal pane)
has_place "$space" "$pane"; seen=$?

out=$("$PEFLEET" approve "$GOAL" 2>&1) || { bad "the gate cannot be approved: $out"; finish; }
wait_for "the second step" is "done"
n=$(commits); [ "$n" -eq 2 ]
judge "after the approval, the second step is done with another commit ($took s)" \
  "the goal is done with $n commits and not with two"
[ "$(goal pane)" = "$pane" ]
judge "one worker did both steps" "the second step was done by another worker"

# How long a worker is silent comes from the same file, the transcript of the agent
tokens=$("$PEFLEET" times "$GOAL" --tokens --json 2>/dev/null |
  jq -r '[.steps[] | select(.step != "look") | .tokens] | if length == 2 and all(. != null) then [.. | numbers] | add else empty end')
[ "${tokens:-0}" -gt 0 ]
judge "the transcript can be read: ${tokens:-0} tokens, with those from the cache" \
  "the tokens cannot be read from the transcript of $AGENT_NAME"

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
has_place "$space" "$pane"
case "$seen $?" in
  "0 1") good "$TERMINAL has closed the place of the worker" ;;
  "0 0") bad "$TERMINAL still has the place of the worker ($space)" ;;
  "0 "*) bad "$TERMINAL did not answer whether it has closed the place of the worker ($space)" ;;
  *) bad "$TERMINAL did not list the place of the worker at the gate ($space), so see yourself whether it is closed" ;;
esac

warnings=$(grep -E '^[^ ]+ [^ ]+ (WARN|ERROR) ' "$LOG")
# After such a line, a request is sent once more. If that does not arrive either, there is another warning or the goal is
# parked, so here the second attempt has arrived
once='cannot confirm that the prompt arrived \(attempt 1\)$'
again=$(grep -E "$once" <<< "$warnings")
warnings=$(grep -vE "$once" <<< "$warnings")
[ -z "$again" ] || say "      a request arrived only at the second attempt, which is no NO: $again"
[ -z "$warnings" ]
judge "no ${again:+other }warnings in the log" "there are warnings in the log: $warnings"
finish
