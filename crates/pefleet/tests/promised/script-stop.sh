#!/usr/bin/env bash
# What a service manager relies on: "run" in the foreground ends with 0 after "stop", and not after a signal from
# somebody else.
set -uo pipefail

# Everything that this relies on, because a default can change
export PEFLEET_WAIT_HUMAN=1 PEFLEET_TICK_SECS=1 PEFLEET_WORKTREE=1
daemon=""
trap '[ -z "$daemon" ] || kill "$daemon"' EXIT
fail() { echo "script-stop.sh: $*" >&2; exit 1; }
did() { pefleet "$@" || fail "this has failed: pefleet $*"; }
begin() { # start "run", and wait until it is there
  local tries=0
  pefleet run & daemon=$!
  until pefleet state | jq -e --argjson pid "$daemon" '.daemon.pid == $pid' > /dev/null; do
    tries=$((tries + 1)); [ "$tries" -le 300 ] || fail "run does not begin"
    sleep 0.1
  done
}
ended() { # wait for its end, with the code in $code
  wait "$daemon"; code=$?
  daemon=""
}

did init
# With a gate, so that run stays
steps="${PEFLEET_HOME:-.pefleet}/steps.json"
echo '[ { "name": "build", "prompt": "Build it." }, { "name": "look", "type": "gate" } ]' > "$steps"
did add a "Wait for me" --steps-file "$steps"

begin
did stop
ended
[ "$code" = 0 ] || fail "run has ended with $code after stop"

begin
kill "$daemon"
ended
[ "$code" != 0 ] || fail "run has ended with 0 after a signal"
echo "script-stop.sh: all is well"
