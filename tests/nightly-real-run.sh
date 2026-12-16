#!/usr/bin/env bash
# Try what is on GitHub with the real terminals, and tell GitHub how that went.
#
#   tests/nightly-real-run.sh [tmux|herdr|rex|orca]...
#
# For the Mac of a maintainer, where launchd starts it at night. See "Real runs at night" in CONTRIBUTING.md. Without an
# argument, it tries tmux. It fetches `main` into a clone of its own, builds it there, and calls tests/real-run.sh of that
# commit for one terminal after the other. The answer becomes a status of the commit, called real-run/<terminal>:
#
#   YES        success, with the row for the table in docs/TERMINALS.md as its text
#   NO, twice  failure, which stops the next release. After the first one, it waits some minutes and tries again, because
#              the trial itself can go wrong. A newer answer takes the place of this one, so you can start this again
#   no answer  no status
#
# A terminal that has a YES for this commit already, with the same versions of the terminal and of Claude Code, is left
# out. Ends with 0 if every terminal has a YES, with 1 if there was a second NO or GitHub did not take an answer, and otherwise
# with 2.
#
# Everything is in ~/pefleet-nightly, or in NIGHTLY_DIR: the clone, and what each terminal said last. The clone comes from
# the `origin` of the repository in which this script is. One run at a time. It calls gh, which has to be logged in.
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd -P)
say() { printf '%s\n' "$@" 2>/dev/null; }   # each argument is a line. Nobody may be there to read it
not_run() { say "NOT RUN: $*" >&2; exit 2; }

[ $# -gt 0 ] || set -- tmux
for terminal in "$@"; do
  case "$terminal" in tmux|herdr|rex|orca) ;; *) say "usage: tests/nightly-real-run.sh [tmux|herdr|rex|orca]..." >&2; exit 2 ;; esac
done
say "" "$(date '+%Y-%m-%d %H:%M') real runs of what is on GitHub: $*"
for program in git gh jq cargo; do command -v "$program" >/dev/null || not_run "$program is not in the PATH"; done

# Only the clone counts, and nothing else that somebody has set for another repository or another build. Nobody is there
# to answer a question either.
for name in $(compgen -e); do
  case "$name" in GIT_DIR|GIT_WORK_TREE|GIT_INDEX_FILE|GIT_COMMON_DIR|GIT_OBJECT_DIRECTORY) unset "$name" ;; esac
done
unset PEFLEET_UNDER_TEST CARGO_BUILD_TARGET GH_REPO
export GIT_TERMINAL_PROMPT=0 GH_PROMPT_DISABLED=1
origin=$(git -C "$ROOT" remote get-url origin) || not_run "$ROOT has no remote \"origin\""

# --- The directory --------------------------------------------------------------
DIR="${NIGHTLY_DIR:-$HOME/pefleet-nightly}"
MARK=".made-by-nightly-real-run"
if [ -e "$DIR" ] && [ ! -e "$DIR/$MARK" ]; then
  not_run "$DIR is there already, and this script has not made it. Set NIGHTLY_DIR to another path"
fi
{ mkdir -p "$DIR" && : > "$DIR/$MARK"; } || not_run "cannot write into $DIR"
DIR=$(cd "$DIR" && pwd -P)
REPO="$DIR/repo"
export CARGO_TARGET_DIR="$REPO/target"

# Never taken over: two runs could do that at the same moment
mkdir "$DIR/lock" 2>/dev/null ||
  not_run "another run uses $DIR, or was killed there (PID $(cat "$DIR/lock/pid" 2>/dev/null)). If it has ended, remove $DIR/lock"
echo $$ > "$DIR/lock/pid"
trap 'rm -rf "${DIR:?}/lock"' EXIT

# --- Programs that may not answer -------------------------------------------------
exec 3>&1   # what this script says, also while the output of a program goes to a file
running=""; starting=""; said=""
# shellcheck disable=SC2329  # for trap
cut_off() {
  trap '' INT TERM HUP PIPE
  # Between the start of a program and the line that keeps its PID
  [ -z "$starting" ] || running=$!
  # tests/real-run.sh closes its worker then
  [ -z "$running" ] || { kill "$running"; wait "$running"; } 2>/dev/null
  [ ! -f "$said" ] || cat "$said" >&3 2>/dev/null
  say "NO ANSWER: this run was cut off" >&3
  exit 2
}
trap cut_off INT TERM HUP PIPE

# Run a program, and tell it to end after $1 seconds. Otherwise, one that hangs would hold up all nights that follow. It
# gets some minutes to clean up. This has to be a program and not a function, or the signal does not reach it.
limited() {
  local limit="$1" begin=$SECONDS told="" code; shift
  starting=1
  "$@" 3>&- &
  running=$!; starting=""
  while kill -0 "$running" 2>/dev/null; do
    if [ $((SECONDS - begin)) -ge $((limit + 180)) ]; then kill -9 "$running" 2>/dev/null
    elif [ -z "$told" ] && [ $((SECONDS - begin)) -ge "$limit" ]; then told=1; kill "$running" 2>/dev/null; fi
    sleep 0.2
  done
  wait "$running" 2>/dev/null; code=$?
  running=""
  [ -z "$told" ] || say "$1 took longer than $limit s, and was told to end" >&2
  return "$code"
}
ANSWER_SECS="${NIGHTLY_ANSWER_SECS:-60}"   # for a question to GitHub

# Not while this works. macOS has this program, and it ends by itself.
if command -v caffeinate >/dev/null; then caffeinate -is -w $$ >/dev/null 2>&1 3>&- & fi
# Has the machine been asleep since $1, in seconds since 1970? Somebody can close it. Only macOS answers here
slept_since() {
  local last
  last=$(sysctl -n kern.sleeptime 2>/dev/null | sed -n 's/^{ sec = \([0-9]*\),.*/\1/p')
  [ "${last:-0}" -ge "$1" ]
}

# --- The commit -----------------------------------------------------------------
{ git init -q "$REPO" && cd "$REPO"; } || not_run "cannot make a repository in $DIR"
git remote add origin "$origin" 2>/dev/null || git remote set-url origin "$origin" || not_run "cannot set the remote of $REPO"
# After waking up, a Mac can take a moment to find its network
for try in 1 2 3; do
  limited 600 git fetch -q origin +refs/heads/main:refs/remotes/origin/main && break
  [ "$try" -lt 3 ] || not_run "cannot fetch main. If GitHub can be reached, the clone may be damaged: remove $DIR"
  sleep "${NIGHTLY_RETRY_SECS:-20}"
done
# From here on, everything is about this one, also if somebody pushes meanwhile
commit=$(git rev-parse --verify 'refs/remotes/origin/main^{commit}') || not_run "cannot find the commit of main"
git -c core.hooksPath=/dev/null checkout -q --force --detach "$commit" || not_run "cannot check out $commit. If that stays so, remove $DIR"

# Asked before anything is spent, because without GitHub there is nobody to tell. The newest status comes first. gh takes
# the names for {owner} and {repo} from the remote of this clone.
{ limited "$ANSWER_SECS" gh api "repos/{owner}/{repo}/commits/$commit/statuses?per_page=100" > "$DIR/statuses.json" &&
  jq -e 'type == "array"' "$DIR/statuses.json" >/dev/null; } || not_run "GitHub does not say what is known about $commit"

say "building $commit"
limited 3600 cargo build --release --locked --quiet || not_run "cannot build $commit"

# --- The runs -------------------------------------------------------------------
# $1: the terminal, $2: success or failure, $3: the text, for which GitHub has room for 140 characters.
# To send it twice does no harm, so it does not matter whether only the answer was lost.
tell() {
  local try
  for try in 1 2 3; do
    if limited "$ANSWER_SECS" gh api --method POST "repos/{owner}/{repo}/statuses/$commit" \
      -f "state=$2" -f "context=real-run/$1" -f "description=${3:0:140}" > "$DIR/answer.txt" 2>&1; then return 0; fi
    [ "$try" -eq 3 ] || sleep "${NIGHTLY_RETRY_SECS:-20}"
  done
  cat "$DIR/answer.txt"
  say "GitHub did not take this answer: $2 for real-run/$1 of $commit"
  return 1
}

# $1: the terminal, then options. Sets $answer to yes, no, same or none, and $text to what GitHub gets
try_terminal() {
  local code row why begin
  begin=$(date +%s)
  said="$DIR/$1.txt"
  limited 2400 tests/real-run.sh "$@" > "$said" 2>&1
  code=$?
  cat "$said"
  row=$(tail -n 1 "$said")
  why=$(grep '^NO: ' "$said" | tail -n 1)
  said=""
  answer=none; text=""
  # The exit code alone could be that of something else that went wrong
  case "$code" in
    0) if grep -q '^YES: ' "$DIR/$1.txt" && [[ "$row" = "| "*" |" ]]; then answer=yes; text="$row"; fi ;;
    1) if [ -n "$why" ] && slept_since "$begin"; then say "The machine has been asleep meanwhile, so this NO does not count"
      elif [ -n "$why" ]; then answer=no; text="$why"; fi ;;
    3) answer=same ;;
  esac
  [ "$answer" != none ] || say "No answer for $1 (exit code $code)"
}

no=0; silent=0
for terminal in "$@"; do
  before=$(jq -r --arg context "real-run/$terminal" \
    'map(select(.context == $context))[0] | select(.state == "success") | .description // empty' "$DIR/statuses.json")
  try_terminal "$terminal" ${before:+--unless "$before"}
  if [ "$answer" = no ]; then
    say "" "Once more in a while, because this can come from the trial itself"
    # In short steps, because bash hears a signal only between two programs, and launchd does not wait that long
    again=$((SECONDS + ${NIGHTLY_AGAIN_SECS:-300}))
    while [ "$SECONDS" -lt "$again" ]; do sleep 1; done
    try_terminal "$terminal"
  fi
  case "$answer" in
    yes) tell "$terminal" success "$text" || no=1 ;;
    no) tell "$terminal" failure "$text"; no=1 ;;
    none) silent=1 ;;
  esac
done
[ "$no" -eq 0 ] || exit 1
[ "$silent" -eq 0 ] || exit 2
