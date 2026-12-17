#!/usr/bin/env bash
# What somebody automates with pefleet: a few goals from "init" to "clean", in a repository with a branch "main".
# It knows the exit codes and the JSON, and reads no text for people.
set -uo pipefail

home="${PEFLEET_HOME:-.pefleet}"
# Everything that this relies on, because a default can change
export PEFLEET_WORKTREE=1 PEFLEET_REQUIRE_COMMIT=1 PEFLEET_MAX_PARALLEL=4 PEFLEET_PARK_HOLDS=1
export PEFLEET_TIDY=0 PEFLEET_WAIT_HUMAN=1 PEFLEET_TICK_SECS=1 PEFLEET_IDLE_GRACE_SECS=1
fail() { echo "script.sh: $*" >&2; exit 1; }
did() { pefleet "$@" || fail "this has failed: pefleet $*"; }
refused() { ! pefleet "$@" || fail "this was not refused: pefleet $*"; }
about() { # about <goal> <what, for jq>: something that "state" says about a goal
  pefleet state --span 1h | jq -r --arg goal "$1" ".goals[] | select(.goal == \$goal) | $2"
}
until_it_is() { # until_it_is <goal> <status>
  local rounds=0
  until [ "$(about "$1" .status)" = "$2" ]; do
    rounds=$((rounds + 1))
    [ "$rounds" -le 100 ] || fail "$1 is not $2 but $(about "$1" .status)"
    did tick
  done
}
hear() { # everything that has happened since the last time, into $events
  did wait --json --timeout-min 0 >> "$events"
}
heard() { # heard <event> <goal>
  jq -se --arg event "$1" --arg goal "$2" 'any(.[]; .event == $event and .goal == $goal)' "$events" > /dev/null \
    || fail "no event $1 about $2"
}

[[ "$(did --version)" == "pefleet "[0-9]* ]] || fail "no version"
did help > /dev/null
did init
refused init
events="$home/events"
hear
jq -se 'any(.[]; .event == "timeout" and .goal == null)' "$events" > /dev/null || fail "no timeout"

# Files of one's own, where pefleet looks for them
mkdir -p "$home/pipelines" "$home/prompts" "$home/rules" "$home/extensions"
cat > "$home/pipelines/mine.json" <<'END'
[ { "name": "design", "prompt_file": "mine.md" },
  { "name": "look", "type": "gate" },
  { "name": "build", "prompt": "Build it.", "checks": ["agreed"] } ]
END
echo 'Design {{id}}.' > "$home/prompts/mine.md"
echo 'Write in English.' > "$home/rules/all.md"
cat > "$home/extensions/agreed" <<'END'
#!/usr/bin/env bash
[ ! -e "$PEFLEET_HOME/agreed" ] || exit 0
echo "Does a person agree?"
exit 20
END
chmod +x "$home/extensions/agreed"
echo '[ { "name": "work", "prompt": "Do it." }, { "name": "look", "type": "gate" } ]' > "$home/steps.json"
echo 'Write down what you find.' > "$home/prompt.md"

# Files that git does not track
printf '%s\n' /notes.txt /prepared.txt >> "$(git rev-parse --git-path info/exclude)"
echo "my notes" > notes.txt

did add one "Write a parser" --pipeline mine
did add two --prompt-file "$home/prompt.md" --steps-file "$home/steps.json" --after one --base main \
  --branch work/two --copy notes.txt --setup 'echo ready > prepared.txt' --timeout-min 45 --cwd . \
  --agent-kind claude --agent-args '--model opus' --backend "${PEFLEET_BACKEND:-herdr}"
did add three "Write result.txt" --resources db,line --artifact result.txt
refused add one "The same again"
refused add four "Something" --pipeline there-is-none
refused add four "Something" --there-is-none
refused approve one
did check

# Through the gate, with one rejection
until_it_is one gate
hear; heard gate one
[ "$(did gates | jq -r 'select(.goal == "one") | .gate')" = look ] || fail "gates does not have it"
[ "$(about two '.status == "pending" and any(.waits_for[]; .kind == "after" and .goals == ["one"])')" = true ] \
  || fail "two does not wait for one"
did reject one "Say what happens to errors" --to design
[ "$(about one .step)" = design ] || fail "it is not back at its first step"
until_it_is one gate
did approve one

# The check asks for a person
until_it_is one park
hear; heard park one
refused accept one
did continue one "Think of empty files too"
until_it_is one park
touch "$home/agreed"
did accept one
until_it_is one "done"
hear; heard "done" one
did times --json | jq -se 'any(.[]; .goal == "one" and (.steps | length) == 3)' > /dev/null || fail "no times"

# The second one has begun after that, as its options say
until_it_is two gate
worktree=$(about two .worktree)
[ "$(cat "$worktree/notes.txt")" = "my notes" ] || fail "nothing was copied"
[ "$(cat "$worktree/prepared.txt")" = ready ] || fail "there was no setup"
[ "$(git -C "$worktree" symbolic-ref --short HEAD)" = work/two ] || fail "it has another branch"
did approve two
until_it_is two "done"

# "clean" leaves what nobody else has
echo "not committed" > "$worktree/new.txt"
refused clean two
[ -e "$worktree/new.txt" ] || fail "work is lost"
rm "$worktree/new.txt"
tries=0
until pefleet clean two; do
  tries=$((tries + 1)); [ "$tries" -le 100 ] || fail "clean goes on refusing"
  sleep 0.1
done
[ ! -e "$worktree" ] || fail "the worktree is still there"
git rev-parse --quiet --verify refs/heads/work/two > /dev/null || fail "the branch is gone"

# By hand
[ "$(about three '.holds | sort | join(" ")')" = "db line" ] || fail "it does not hold its resources"
[ "$(about three .status)" != "done" ] || fail "it is done without its file"
did reset three
[ "$(about three .status)" = pending ] || fail "it does not begin again"
did "done" three
[ "$(about three .status)" = "done" ] || fail "it is not done"
did rm three
[ -z "$(about three .status)" ] || fail "it is still there"

# The daemon
did add last "Wait for me" --steps-file "$home/steps.json"
did start
tries=0
until [ "$(about last .status)" = gate ]; do
  tries=$((tries + 1)); [ "$tries" -le 300 ] || fail "the daemon does nothing"
  sleep 0.1
done
pefleet state --work | jq -e '.daemon.pid | type == "number"' > /dev/null || fail "no daemon"
did stop
tries=0
until pefleet state | jq -e '.daemon == null' > /dev/null; do
  tries=$((tries + 1)); [ "$tries" -le 300 ] || fail "the daemon is still there"
  sleep 0.1
done
did stop
did approve last
PEFLEET_WAIT_HUMAN=0 did run
[ "$(about last .status)" = "done" ] || fail "run has not finished it"
did doctor
echo "script.sh: all is well"
