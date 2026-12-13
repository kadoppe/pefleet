#!/usr/bin/env bash
# pefleet: an orchestrator that drives parallel coding agents from a queue of goals.
# The workers run in terminal panes of Herdr or Rex. docs/PATTERN.md explains the design.
#
# Requires bash 3.2+, jq 1.6+, and herdr or rex
#
# This script does not use errexit (set -e). On the left side of `( work ) || cleanup` errexit is
# off, so work that should stop at a failure would silently carry on. Failures are checked explicitly.
# shellcheck disable=SC2016  # $var inside a jq filter is not a shell variable
set -uo pipefail
# Newer versions of bash read "&" in the text of ${var//pattern/text} as the match.
shopt -u patsub_replacement 2>/dev/null

PEFLEET_HOME="${PEFLEET_HOME:-$PWD/.pefleet}"
case "$PEFLEET_HOME" in /*) ;; *) PEFLEET_HOME="$PWD/$PEFLEET_HOME" ;; esac

# Where pefleet and the files that come with it are. The daemon runs from a snapshot elsewhere, so it
# gets the location from the process that made the snapshot.
if [ -z "${PEFLEET_SNAPSHOT:-}" ] || [ -z "${PEFLEET_DIR:-}" ]; then
  src="$0"
  while [ -L "$src" ]; do
    link=$(readlink "$src")
    case "$link" in /*) src="$link" ;; *) src="$(dirname "$src")/$link" ;; esac
  done
  PEFLEET_DIR=$(cd "$(dirname "$src")" && pwd -P)
fi

# --- snapshot self-exec -----------------------------------------------------
# bash reads a script while it runs it. Editing the script under a running daemon makes bash continue
# from the middle of the edited file. The daemon therefore execs a copy of itself, and edits take
# effect at the next start.
if [ -z "${PEFLEET_SNAPSHOT:-}" ] && [ "${1:-}" = "run" ]; then
  mkdir -p "$PEFLEET_HOME/snapshots" || exit 1
  snap="$PEFLEET_HOME/snapshots/pefleet.$$.sh"
  cp "$0" "$snap" || exit 1
  PEFLEET_SNAPSHOT="$snap" PEFLEET_DIR="$PEFLEET_DIR" exec bash "$snap" "$@"
fi

# --- Settings ---------------------------------------------------------------
# Every default is assigned only when the variable is unset. pefleet.conf is a shell file that runs after
# the environment is set, so a plain NAME=value there wins. Write : "${NAME:=value}" to let the environment win.
# shellcheck disable=SC1091
[ -f "$PEFLEET_HOME/pefleet.conf" ] && . "$PEFLEET_HOME/pefleet.conf"
: "${PEFLEET_QUEUE:=$PEFLEET_HOME/queue.json}"
: "${PEFLEET_LOG:=$PEFLEET_HOME/pefleet.log}"
: "${PEFLEET_VERDICT_DIR:=$PEFLEET_HOME/verdicts}"  # where external review tools put their gate verdicts
: "${PEFLEET_BACKEND:=herdr}"          # the terminal workers run in (herdr or rex). A goal's own backend wins
: "${PEFLEET_HERDR:=herdr}"            # the herdr CLI (tests replace it with a stub)
: "${PEFLEET_REX:=rex}"                # the rex CLI (tests replace it with a stub)
: "${PEFLEET_REX_READY_SECS:=60}"      # Rex: how long to wait for a started agent to accept input
: "${PEFLEET_REX_ENTER_DELAY:=1}"      # Rex: seconds between writing a prompt and pressing Enter
: "${PEFLEET_NOTIFY:=}"                # a command that shows a notification (gets title and body). Empty uses the terminal's own
: "${PEFLEET_AGENT_KIND:=claude}"      # herdr agent start --kind. Under Rex, the command to run
: "${PEFLEET_AGENT_ARGS:=}"            # extra arguments for the agent (separated by spaces)
: "${PEFLEET_MAX_PARALLEL:=2}"         # how many goals run at the same time
: "${PEFLEET_TICK_SECS:=20}"           # seconds between rounds
: "${PEFLEET_WAIT_HUMAN:=1}"           # keep the daemon running while goals wait for a person (gate, park) (1/0)
: "${PEFLEET_TIMEOUT_MIN:=60}"         # default timeout of a goal (minutes)
: "${PEFLEET_IDLE_GRACE_SECS:=120}"    # seconds of silence before a worker that went idle without a declaration counts as stalled
: "${PEFLEET_STALL_SECS:=300}"         # seconds of silence before a worker that still looks busy counts as stalled (0 turns this off)
: "${PEFLEET_COMMAND_WAIT:=1}"         # tell a worker that waits for a command apart from a stalled one (1/0)
: "${PEFLEET_STALL_COMMAND_SECS:=1800}" # seconds of silence before waiting for a command counts as a stall (0 means no limit)
: "${PEFLEET_PS:=ps}"                  # the command that lists processes (tests replace it)
: "${PEFLEET_TRANSCRIPT:=1}"           # measure silence from the session transcript (1/0)
: "${PEFLEET_TRANSCRIPT_ROOT:=${CLAUDE_CONFIG_DIR:-$HOME/.claude}/projects}"  # where Claude Code keeps its transcripts
: "${PEFLEET_TRANSCRIPT_TAIL:=200}"    # lines to read from the end of a transcript
: "${PEFLEET_VERIFY_SECS:=15}"         # seconds to wait for a status change after sending a prompt
: "${PEFLEET_READ_LINES:=400}"         # lines of output to search for the declaration
: "${PEFLEET_PARK_HOLDS:=1}"           # parked goals keep their resources (1/0)
: "${PEFLEET_WORKTREE:=1}"             # create a git worktree for each goal (1/0)
: "${PEFLEET_WORKTREE_ROOT:=}"         # where worktrees go. Empty means <repository>.worktrees next to the repository
: "${PEFLEET_WORKTREE_COPY:=}"         # untracked files to copy into a new worktree (colon-separated paths from the top of the repository)
: "${PEFLEET_WORKTREE_SETUP:=}"        # a command to run in a new worktree before the worker starts
: "${PEFLEET_SETUP_TIMEOUT_SECS:=600}" # time limit for that command in seconds. Exceeding it is a failure. 0 means no limit
: "${PEFLEET_MERGE_AFTER:=1}"          # start a goal with several "after" entries from a merge of their results (1/0)
: "${PEFLEET_BASE:=HEAD}"              # where goals start from, unless they have a base or an after
: "${PEFLEET_BRANCH_PREFIX:=pefleet/}" # prefix of the goals' branch names
: "${PEFLEET_REQUIRE_COMMIT:=1}"       # a goal is not done while its worktree has uncommitted changes (1/0)
: "${PEFLEET_EXTENSION_TIMEOUT_SECS:=60}" # time limit for one run of an extension in seconds. 0 means no limit
: "${PEFLEET_WATCH_SECS:=300}"         # seconds between two looks at a goal that waits at a gate with watchers. 0 means every round
: "${PEFLEET_MAX_ERRANDS:=2}"          # how many errands are open at the same time

BACKENDS="herdr rex"
CHECK_WAITS_MAX=10   # rounds in a row in which a check may put off its answer
DONE_MARK="PEFLEET_DONE"
HUMAN_MARK="PEFLEET_NEED_HUMAN"
STALL_IDLE_TEXT="Your work seems to have stopped. Carry on, and declare completion in the agreed format when you are done. If you cannot continue, ask for a human decision in the agreed format."
STALL_WORKING_TEXT="Nothing has been recorded from you for a while. If you are only waiting for something slow to finish, keep waiting. If you are stuck, ask for a human decision in the agreed format."
LOCK="$PEFLEET_QUEUE.lock"

now() { date +%s; }
log() { mkdir -p "$(dirname "$PEFLEET_LOG")"; printf '%s %s\n' "$(date '+%Y-%m-%d %H:%M:%S')" "$*" | tee -a "$PEFLEET_LOG" >&2; }
die() { printf 'pefleet: %s\n' "$*" >&2; exit 1; }
case " $BACKENDS " in *" $PEFLEET_BACKEND "*) ;; *) die "invalid PEFLEET_BACKEND: ${PEFLEET_BACKEND} (use one of: ${BACKENDS})" ;; esac
need_queue() { [ -f "$PEFLEET_QUEUE" ] || die "no queue at ${PEFLEET_QUEUE} (create it with: pefleet.sh init)"; }
# Find a file by name: first the user's own in PEFLEET_HOME, then the one that comes with pefleet.
# An absolute path stands for itself.
find_file() {
  local f
  case "$2" in /*) [ -f "$2" ] && printf '%s' "$2"; return ;; esac
  for f in "$PEFLEET_HOME/$1/$2" "$PEFLEET_DIR/$1/$2"; do
    [ -f "$f" ] && { printf '%s' "$f"; return 0; }
  done
  return 1
}
# The directory where the worker and the checks of a goal keep files that do not belong in the repository
goal_state() { mkdir -p "$PEFLEET_HOME/goals/$1" && printf '%s' "$PEFLEET_HOME/goals/$1"; }

# --- File lock and queue access ----------------------------------------------
# mkdir creates a directory atomically or fails, so it works as a lock where flock is missing.
# The owner writes its PID inside. A lock whose owner is dead is stale and gets removed.
lock_acquire() {
  local tries=0 owner
  while ! mkdir "$LOCK" 2>/dev/null; do
    owner=$(cat "$LOCK/pid" 2>/dev/null)
    if [ -n "$owner" ] && ! kill -0 "$owner" 2>/dev/null; then
      # Remove it with mv, not rm: of several processes that notice at once, only one succeeds.
      mv "$LOCK" "$LOCK.stale.$$" 2>/dev/null && rm -rf "$LOCK.stale.$$"
      continue
    fi
    tries=$((tries + 1))
    [ "$tries" -gt 150 ] && die "cannot get the lock ${LOCK} (owner PID: ${owner:-unknown})"
    sleep 0.2
  done
  echo "$$" > "$LOCK/pid"
}
lock_release() { rm -rf "$LOCK"; }

# Read. Writers replace the file with mv, so a reader never sees a half-written queue.
q() { jq "$@" "$PEFLEET_QUEUE"; }

# The write itself (the caller holds the lock). If jq fails, the queue is left untouched.
_qwrite() {
  local tmp="$PEFLEET_QUEUE.tmp.$$"
  if jq "$@" "$PEFLEET_QUEUE" > "$tmp" && [ -s "$tmp" ]; then
    mv "$tmp" "$PEFLEET_QUEUE"
  else
    rm -f "$tmp"; return 1
  fi
}
# Read, change and write under the lock. Usage: qset [jq options...] 'filter'
qset() {
  local rc
  lock_acquire
  still_guarded || { lock_release; overtaken; }
  _qwrite "$@"; rc=$?
  [ -z "$GUARDED" ] || GUARDED_AT=$(progress_of "$GUARDED")
  lock_release; return "$rc"
}
# Change a goal only if a condition holds, decided in the same write. Fails if it does not hold.
# Usage: goal_if <id> <condition> [jq options...] <filter>   Both work on the goal. $q is the whole queue.
goal_if() {
  local id="$1" cond="$2" rc=1; shift 2
  local n=$(($# - 1)) filter="${!#}"
  lock_acquire
  still_guarded || { lock_release; overtaken; }
  if q -e --arg id "$id" "${@:1:n}" "$JQ_DEFS . as \$q | .goals[] | select(.id == \$id) | ($cond)" >/dev/null; then
    _qwrite --arg id "$id" "${@:1:n}" "$JQ_DEFS . as \$q | (.goals[] | select(.id == \$id)) |= ($filter)"; rc=$?
    [ -z "$GUARDED" ] || GUARDED_AT=$(progress_of "$GUARDED")
  fi
  lock_release; return "$rc"
}

# Checks can take minutes, and meanwhile a person may finish, reset or resume the goal. Between guard
# and unguard, every write first makes sure that the goal is where it was after our last write.
# Otherwise the decision of the person stands, and this process (or subshell) ends.
GUARDED="" GUARDED_AT="" GUARDED_BY=""
progress_of() { q -c --arg id "$1" '[.goals[] | select(.id == $id) | .status, .token, .step, .marked_by_human_at, .workdir, .errand != null]'; }
guard() { GUARDED="$1"; GUARDED_AT=$(progress_of "$1"); GUARDED_BY="$2"; }
unguard() { GUARDED=""; }
still_guarded() { [ -z "$GUARDED" ] || [ "$(progress_of "$GUARDED")" = "$GUARDED_AT" ]; }
overtaken() {
  [ "$GUARDED_BY" != person ] || die "$GUARDED changed in the meantime, so nothing was done"
  log "INFO $GUARDED: changed by a person in the meantime, leaving it as it is"
  exit 0
}

get_field() { q -r --arg id "$1" "$JQ_DEFS .goals[] | select(.id == \$id) | $2"; }
# set_field <id> <key> <JSON value>
set_field() { qset --arg id "$1" --arg k "$2" --argjson v "$3" '(.goals[] | select(.id == $id))[$k] = $v'; }

# --- Scheduling (dependencies, exclusive resources) and steps ------------------
# after     : the goal does not start until every dependency is met. There are two forms:
#               "<id>"         met when that goal is done
#               "<id>@<step>"  met when that goal reaches that step (every step before it is
#                              complete). It stays met until the goal is done
# resources : goals that declare the same name never run at the same time. On a goal, the resource
#             is held for the whole run. On a step, only during that step.
# steps     : the stages a goal goes through in order. Without it, the goal is a single step.
#             A step of type gate is a planned stop where a person takes over.
# watch     : programs that look after a goal while it is stopped at a gate, or done and not cleaned.
#             They can send the worker an errand. The goal has the field errand exactly while one is
#             open. Its status stays gate or done. An errand uses the fields of a request (token,
#             started_at, nudges and so on) like a step does.
# All of these are functions of queue.json and nothing else.
# shellcheck disable=SC2016
JQ_DEFS='
def steps_of: if ((.steps // []) | length) > 0 then .steps
  else [{name: "main", prompt: .prompt, done_when: .done_when, timeout_min: .timeout_min}] end;
def has_steps: ((.steps // []) | length) > 0;
def step_idx: .step // 0;
def cur_step: steps_of[step_idx];
def step_label: if has_steps then "\(step_idx + 1)/\(steps_of | length) \(cur_step.name)" else "-" end;
def warned: [(.warnings // [])[].check] | unique | if length == 0 then "" else "warnings from " + join(", ") end;
def is_gate: (cur_step.type // "agent") == "gate";
# Positions of the work steps (type agent) before $i. These are the steps a rejection can go back to.
def agent_idxs_before($i): steps_of as $s | [range(0; $i) | select(($s[.].type // "agent") == "agent")];
# The gate whose watchers look after the goal now. A done goal has the last gate it passed. clean deletes .workdir.
def watch_gate: if .status == "gate" then cur_step
  elif .status == "done" and .workdir != null then steps_of as $s | [$s[:step_idx + 1][] | select(.type == "gate")] | last
  else null end;
def watchers: watch_gate.watch // [];
# What the current request demands of the worker. An errand may do what an earlier step was allowed to.
def duty: if .errand != null then steps_of[:step_idx + 1] as $past
    | {name: watch_gate.name, artifacts: [], checks: (watch_gate.watch_checks // []), timeout_min: .timeout_min,
       push: any($past[]; .push == true), any_branch: any($past[]; .any_branch == true)}
  else {name: (watch_gate // cur_step).name, artifacts: (cur_step.done_when.artifacts // []), checks: (cur_step.checks // []),
       timeout_min: (cur_step.timeout_min // .timeout_min), push: (cur_step.push == true), any_branch: (cur_step.any_branch == true)} end;
def needs: ((.resources // []) + (cur_step.resources // [])) | unique;
# May the worktree be on a branch other than that of the goal by now?
def may_stray: any(steps_of[:step_idx + 1][]; .any_branch == true);
# Split a dependency ("<id>" or "<id>@<step>")
def dep_goal: split("@")[0];
def dep_step: split("@") | if length > 1 then .[1] else null end;
def step_pos($name): steps_of | to_entries | map(select(.value.name == $name)) | .[0].key // null;
# Is a dependency met? Decided from the current state of the queue alone; arrivals are not remembered.
# A goal that was rejected back to an earlier step counts as not having arrived until it gets there again.
def dep_met($q):
  . as $dep | ([$q.goals[] | select(.id == ($dep | dep_goal))] | .[0]) as $g
  | if $g == null then false
    elif $g.status == "done" then true
    elif ($dep | dep_step) == null or $g.status == "pending" then false
    else ($g | step_pos($dep | dep_step)) as $i | $i != null and ($g | step_idx) >= $i end;
def unmet_after($q): [(.after // [])[] | select(dep_met($q) | not)];
# What an errand needs, and what a gate with hold keeps: the resources of the goal and of the last work step
def needs_after_work: ((.resources // []) + ((agent_idxs_before(step_idx + 1) | last) as $p
  | if $p == null then [] else (steps_of[$p].resources // []) end)) | unique;
# The resources a goal holds right now. A gate releases them by default. A gate with hold expects to
# resume on the same resources after a rejection, so it also keeps those of the preceding work step.
def holds($ph):
  if .errand != null then needs_after_work
  elif .status == "launching" or .status == "running" or ($ph and .status == "park") then needs
  elif .status == "gate" and cur_step.hold == true then needs_after_work
  elif .status == "waiting" and .reserved == true then needs
  else [] end;
def held_except($id; $ph): [.goals[] | select(.id != $id) | holds($ph)[]] | unique;
# Errands. These work on a goal, with the whole queue as $q.
# What keeps an errand from starting now
def errand_blockers($q; $ph; $max): .id as $id | ($q | held_except($id; $ph)) as $h
  | (if ([$q.goals[] | select(.errand != null)] | length) >= $max then ["limit"] else [] end)
    + (needs_after_work | map(select(IN($h[])) | "res:" + .));
# Is it time to run the watchers? An errand that could not start is looked at again as soon as it can.
def look_due($q; $ph; $max; $now; $secs): .errand == null and watchers != []
  and ($now - (.watched_at // 0) >= $secs or (.errand_wait == true and errand_blockers($q; $ph; $max) == []));
# A key is recorded before anything is sent, and stays for good. Nothing is sent twice for it.
def key_seen($key): any((.errands // [])[]; .key == $key);
def open_errand($e; $token): watch_gate.name as $g
  | .errand = ($e + {sent_at: null}) | .errands += [{key: $e.key, watcher: $e.watcher, gate: $g, at: $e.at}]
  | .token = $token | .started_at = $e.at | .nudges = 0
  | (if .warnings then .warnings |= map(select(.step != $g)) else . end)
  | del(.idle_since, .nudged_at, .command_wait, .check_state, .errand_wait, .watching[$e.watcher]);
def end_errand($result; $why; $now): if .errand == null then . else .errand.key as $k
  | .errands |= map(if .key == $k then . + {result: $result, ended_at: $now} + (if $why then {why: $why} else {} end) else . end)
  | .watched_at = $now | del(.errand, .nudges, .idle_since, .nudged_at, .command_wait, .check_state) end;
# Put a goal that pefleet has not run so far at the step $at. The commits at which it reached the steps
# before that are unknown, so all get the current one. Without ended_at, no request mentions the errands.
def adopted($at; $sha; $reason; $asked; $now): .step = $at
  | (if $at > 0 then .reached = ([steps_of[1:$at + 1][] | {(.name): {at: $now, commit: $sha}}] | add) else . end)
  | (if $asked != [] then .errands = ($asked | unique_by(.key) | map(. + {at: $now, result: "adopted"})) else . end)
  | if is_gate then .status = "gate" | .gate_since = $now
    elif $reason != "" then .status = "park" | .park_reason = $reason | .parked_at = $now
    else .status = "waiting" end;
# What the watchers found is about one stop.
def leave_stop: del(.watching, .watched_at, .errand_wait);
# Make a goal wait for its turn to resume. $kept is what it held until now, $others what other goals hold.
# If it held something and everything it needs next is free or its own, it reserves that until it
# resumes, so that no other goal takes it in between. Otherwise it releases everything: a goal that
# holds one resource while it waits for another could end in a deadlock.
def wait_turn($kept; $others):
  .status = "waiting" | .reserved = ($kept != [] and (needs | all(.[]; IN($others[]) | not)));
def done_ids: [.goals[] | select(.status == "done") | .id];
def active: [.goals[] | select(.status == "launching" or .status == "running")] | length;
# Goals that can start or resume. Those already under way (waiting) come before new ones (pending).
def claimable($ph): . as $q
  | ([.goals[] | select(.status == "waiting")]
     + [.goals[] | select(.status == "pending") | select(unmet_after($q) == [])])
  | map(select(.id as $id | ($q | held_except($id; $ph)) as $h | needs | all(.[]; IN($h[]) | not)));
def waiting_on($q; $ph): .id as $id | ($q | held_except($id; $ph)) as $h
  | (if .status == "pending" then (unmet_after($q) | map("after:" + .)) else [] end)
    + (needs | map(select(IN($h[])) | "res:" + .));
# Move a goal on after a completed step. The decision and the change happen in one write.
#   that was the last step              -> done
#   the next step is a gate             -> gate (a person takes over)
#   the next step has its resources     -> launching (held without a gap)
#   another goal holds one of them      -> waiting (releases everything meanwhile)
def advance($id; $ph; $now):
  held_except($id; $ph) as $h
  | (.goals[] | select(.id == $id)) |= (
      del(.idle_since, .park_reason)
      | if (step_idx + 1) >= (steps_of | length) then .status = "done" | .done_at = $now
        else .step = (step_idx + 1)
          | if is_gate then .status = "gate" | .gate_since = $now
            elif (needs | all(.[]; IN($h[]) | not)) then .status = "launching"
            else .status = "waiting" end
        end);
# Approve a gate. If a work step follows, the goal becomes waiting and the normal selection gives it
# a slot and, unless it has reserved them, its resources. $by says where the verdict came from
# ({source, via}) and is kept on record.
def approve($id; $ph; $now; $by):
  held_except($id; $ph) as $h
  | (.goals[] | select(.id == $id)) |= (holds($ph) as $kept
    | .approvals += [{gate: cur_step.name, at: $now} + $by] | del(.gate_since)
    | if (step_idx + 1) >= (steps_of | length) then .status = "done" | .done_at = $now
      else leave_stop | .step = (step_idx + 1)
        | if is_gate then .status = "gate" | .gate_since = $now else wait_turn($kept; $h) end
      end);
# Record the commit at which a goal arrived at a new step. Goals released by that arrival start from
# this commit. Does nothing when $sha is empty (no worktree).
def mark_reached($id; $sha; $now):
  (.goals[] | select(.id == $id)) |= (
    if .status != "done" and $sha != "" then .reached[cur_step.name] = {at: $now, commit: $sha} else . end);
# Reject. Saving the feedback and rewinding the step are one write, so feedback cannot get lost.
# This cancels an errand. Without prompted_step, no earlier declaration can pass for one of the step.
def reject($id; $to; $text; $ph; $now; $by):
  held_except($id; $ph) as $h
  | (.goals[] | select(.id == $id)) |= (holds($ph) as $kept
    | .feedback += [{step: steps_of[$to].name, from: cur_step.name, text: $text, at: $now} + $by]
    | watch_gate.name as $g | (if .warnings then .warnings |= map(select(.step != $g)) else . end)
    | end_errand("cancelled"; null; $now) | leave_stop
    | .step = $to | wait_turn($kept; $h) | .nudges = 0
    | del(.prompted_step, .gate_since, .idle_since, .park_reason));
# Is the goal stopped at this gate, since this time? Used to check that a verdict from outside is for
# the current stop and not for an earlier visit to the same gate.
def at_gate($id; $gate; $since):
  any(.goals[]; .id == $id and .status == "gate" and cur_step.name == $gate and .gate_since == $since);
# Feedback for the current step that the worker has not been given yet
def pending_feedback: cur_step.name as $n | [(.feedback // [])[] | select(.step == $n and .delivered_at == null)];
# Unfinished goals that would work on the same branch. Only add and check report this. It does not stop
# the rounds, because git refuses the second worktree and the goal is then parked.
def branch_clashes($prefix):
  [.goals[] | select(.status != "done") | {id, repo: (.repo // .cwd), branch: (.branch // ($prefix + .id))}]
  | group_by([.repo, .branch]) | map(select(length > 1) | "several goals use the branch \(.[0].branch): \(map(.id) | join(", "))");
def ext_name: type == "string" and test("^[a-z0-9][a-z0-9_.-]*(/[a-z0-9][a-z0-9_.-]*)*$");
def bad_checks: .[] | . as $c | (if type == "string" then {run: .} elif type == "object" then . else {} end)
  | select(((.run | ext_name) and ((.on_fail // "park") | IN("park", "warn"))) | not) | $c | tojson;
def problems:
  [.goals[].id] as $ids
  | [ ($ids | group_by(.) | map(select(length > 1) | "duplicate ID: \(.[0])"))[],
      (.goals[] | select(.id | test("^[a-z][a-z0-9-]{0,28}$") | not) | "malformed ID: \(.id)"),
      # A goal with a repository has a branch that git accepted.
      (.goals[] | select(.branch != null and .repo == null
          and ((.branch | type) != "string" or (.branch | test("^[A-Za-z0-9_][A-Za-z0-9._/-]*$") | not)))
        | "\(.id): malformed branch: \(.branch)"),
      (.goals[] | select(has("agent_args") and (.agent_args | type) != "string") | "\(.id): agent_args must be a string"),
      (.goals[] | .id as $g | (.copy // [])[] | select(. == "" or test("^/") or test("(^|/)\\.\\.(/|$)") or test("^\\.git(/|$)"))
        | "\($g): copy accepts only relative paths inside the repository: \(.)"),
      (.goals[] | select(has("backend") and (.backend | IN("herdr", "rex") | not)) | "\(.id): invalid backend: \(.backend)"),
      (.goals[] | select(has("setup") and (.setup | type) != "string") | "\(.id): setup must be a string (a shell command)"),
      (.goals[] | .id as $g | (.after // [])[] | select(test("^[^@]+(@[^@]+)?$") | not) | "\($g): malformed entry in after: \(.)"),
      (.goals[] | .id as $g | (.after // [])[] | select(dep_goal | IN($ids[]) | not) | "\($g): unknown goal in after: \(.)"),
      (. as $q | .goals[] | .id as $g | (.after // [])[] | select(dep_step != null) | . as $dep
        | ([$q.goals[] | select(.id == ($dep | dep_goal))] | .[0]) as $t | select($t != null)
        | ($t | if has_steps then step_pos($dep | dep_step) else null end) as $i
        | if $i == null then "\($g): unknown step in after: \($dep)"
          elif $i == 0 then "\($g): after cannot name the first step (it counts as reached before the goal starts): \($dep)"
          else empty end),
      (.goals[] | select(.steps != null) | .id as $g | .steps as $s
        | if ($s | type) != "array" or ($s | length) == 0 then "\($g): steps must be an array with at least one element"
          else ( ($s | map(.name) | group_by(.) | map(select(length > 1) | "\($g): duplicate step name: \(.[0])"))[],
                 ($s[] | select((.name // "") | test("^[a-z][a-z0-9-]{0,23}$") | not) | "\($g): malformed step name: \(.name)"),
                 ($s[] | select((.type // "agent") | IN("agent", "gate") | not) | "\($g): step \(.name) has an invalid type: \(.type)"),
                 ($s[] | select([.push, .any_branch] | any(.[]; . != null and (type != "boolean"))) | "\($g): step \(.name): push and any_branch must be true or false"),
                 ($s[] | select(.checks != null) | .name as $n
                   | if (.type // "agent") != "agent" then "\($g): \($n) is a gate and cannot have checks"
                     elif (.checks | type) != "array" then "\($g): step \($n): checks must be an array"
                     else (.checks | bad_checks | "\($g): step \($n) has an invalid check: \(.)") end),
                 ($s[] | select(.watch != null or .watch_checks != null) | .name as $n
                   | if (.type // "agent") != "gate" then "\($g): \($n) is not a gate and cannot have watch or watch_checks"
                     elif ((.watch // []) | type) != "array" or ((.watch_checks // []) | type) != "array" then "\($g): step \($n): watch and watch_checks must be arrays"
                     elif ((.watch // []) | length) == 0 then (select(.watch_checks != null) | "\($g): step \($n) has watch_checks but no watch")
                     else (.watch[] | select(ext_name | not) | "\($g): step \($n) has an invalid watcher: \(tojson)"),
                          ((.watch_checks // []) | bad_checks | "\($g): step \($n) has an invalid check: \(.)") end),
                 ($s[0] | select((.type // "agent") != "agent") | "\($g): the first step must be a work step"),
                 ($s[] | select((.type // "agent") == "agent" and (.prompt // "") == "" and (.prompt_file // "") == "") | "\($g): step \(.name) has no prompt"),
                 ($s[] | select((.prompt // "") != "" and (.prompt_file // "") != "") | "\($g): step \(.name) has both prompt and prompt_file"),
                 ($s[] | select(.prompt_file != null and ((.prompt_file | type) != "string" or (.prompt_file | test("(^|/)\\.\\.(/|$)")))) | "\($g): step \(.name): malformed prompt_file: \(.prompt_file)") )
          end),
      # Whichever step a dependency names, the other goal has to have started. A cycle between steps
      # therefore always shows up as a cycle between goals.
      ( { left: [.goals[] | {id, after: ((.after // []) | map(dep_goal) | unique)}], ok: [] }
        | until((.ok as $o | [.left[] | select((.after - $o) == [])] | length) == 0;
                .ok as $o | [.left[] | select((.after - $o) == []) | .id] as $r
                | .ok += $r | .left |= map(select(.id | IN($r[]) | not)))
        | .left | map(.id) | select(length > 0) | "dependencies form a cycle or cannot be resolved: \(join(", "))" ) ];
'
BY_CLI='{source: "human", via: "cli"}'   # the origin of approvals and rejections made with a command
ph() { [ "$PEFLEET_PARK_HOLDS" = 1 ] && echo true || echo false; }

validate_queue() {
  local out
  out=$(q -r "$JQ_DEFS problems | .[]") || die "cannot read queue.json"
  [ -z "$out" ] && return 0
  printf '%s\n' "$out" >&2; return 1
}

# Pick one goal that can start or resume, and mark it launching under the same lock.
# If picking and marking were separate, two processes could grab the same goal.
claim_next() {
  local id
  lock_acquire
  id=$(q -r --argjson ph "$(ph)" --argjson max "$PEFLEET_MAX_PARALLEL" \
    "$JQ_DEFS if active >= \$max then empty else (claimable(\$ph) | .[0].id // empty) end")
  if [ -n "$id" ]; then
    _qwrite --arg id "$id" --argjson now "$(now)" \
      '(.goals[] | select(.id == $id)) |= (.status = "launching" | .claimed_at = $now | del(.reserved))' || id=""
  fi
  lock_release
  printf '%s' "$id"
}

# --- Handing over to a person -------------------------------------------------
notify_human() { "${PEFLEET_NOTIFY:-${PEFLEET_BACKEND}_notify}" "$1" "$2" >/dev/null 2>&1 || true; }

# park: stop driving the goal and leave it to a person. The worker stays alive for inspection.
# Fails if the queue could not be written.
park() {
  local id="$1" reason="$2" by="${3:-}" rc
  qset --arg id "$id" --arg r "$reason" --arg by "$by" --argjson now "$(now)" \
    '(.goals[] | select(.id == $id)) |= (.status = "park" | .park_reason = $r | .parked_at = $now | del(.idle_since, .done_ready_at)
      | if $by == "" then del(.parked_by) else .parked_by = $by end)'; rc=$?
  log "PARK $id: $reason"
  notify_human "pefleet: $id is parked" "$reason"
  return "$rc"
}

# The worker cannot or must not go on with its current request. An errand ends, and the goal stays where it is.
give_up() {
  local id="$1" reason="$2"
  [ "$(get_field "$id" '.errand != null')" = true ] || { park "$@"; return; }
  goal_if "$id" '.errand != null' --arg r "$reason" --argjson now "$(now)" \
    '.errand.watcher as $w | end_errand("failed"; $r; $now) | .watching[$w].note = "its errand failed: " + $r' || return 1
  log "ERRAND $id: failed: $reason"
  notify_human "pefleet: an errand of $id failed" "$reason"
}

# give_up for functions whose caller has to stop as well: "hand_over ...; return". The exit status tells
# the caller that the failure has been dealt with and its reason is in the queue. Any other status means
# that something went wrong which nobody has dealt with. No command used here ends with this one.
HANDED_OVER=79
hand_over() { give_up "$@" || return 1; return "$HANDED_OVER"; }

# --- Workers ------------------------------------------------------------------
# Herdr allows 32 characters for this name, which is where the limit on goal IDs comes from.
agent_name() { printf 'pf-%s' "$1"; }
# Arguments for the agent: those of the setting, then those of the goal, so that the goal can override.
agent_args_of() {
  local own; own=$(get_field "$1" '.agent_args // empty')
  printf '%s' "$PEFLEET_AGENT_ARGS${own:+ $own}"
}
branch_of() { local b; b=$(get_field "$1" '.branch // empty'); printf '%s' "${b:-$PEFLEET_BRANCH_PREFIX$1}"; }

# --- Terminal backends --------------------------------------------------------
# Everything that touches a terminal goes through the term_* functions. Each one forwards to
# <backend>_* for the backend of the goal, so goals on different backends can run side by side.
# The backend is written to the goal at launch: changing PEFLEET_BACKEND later does not orphan
# the workers that are already running.
#
#   open ID DIR     open a place for the worker in DIR without taking focus, and store its handle
#                   in the goal (.workspace, .pane). On failure print the reason and return 1
#   start ID        start the agent there and wait until it accepts input. On failure print the
#                   reason and return 1 (worth retrying) or 2 (do not touch it again)
#   state ID        "<idle|working|blocked|done> <marker>". The marker changes whenever the status
#                   is reported again. Print nothing when there is no worker
#   send ID TEXT    type TEXT and press Enter. Says nothing about whether the agent received it
#   read ID         the recent output, with wrapped lines joined
#   group ID        the process group of the agent itself. Fail when it cannot be determined
#   close HANDLE    close a place by its .workspace handle
#   notify TITLE BODY
backend_of() { local b; b=$(get_field "$1" '.backend // empty'); printf '%s' "${b:-$PEFLEET_BACKEND}"; }
term_open()  { "$(backend_of "$1")_open" "$@"; }
term_start() { "$(backend_of "$1")_start" "$@"; }
term_state() { "$(backend_of "$1")_state" "$@"; }
term_send()  { "$(backend_of "$1")_send" "$@"; }
term_read()  { "$(backend_of "$1")_read" "$@"; }
term_group() { "$(backend_of "$1")_group" "$@"; }
term_close() { "$(backend_of "$1")_close" "$2"; }

# Herdr finds an agent by name.
herdr_cli() { "$PEFLEET_HERDR" "$@"; }
herdr_open() {
  local id="$1" out pane ws wt
  out=$(herdr_cli workspace create --cwd "$2" --label "pefleet:$id" --no-focus 2>&1)
  pane=$(jq -r '.result.root_pane.pane_id // empty' <<<"$out" 2>/dev/null)
  ws=$(jq -r '.result.workspace.workspace_id // empty' <<<"$out" 2>/dev/null)
  [ -n "$pane" ] || { printf '%s' "cannot create a workspace: $(head -c 200 <<<"$out")"; return 1; }
  set_field "$id" pane "\"$pane\""; set_field "$id" workspace "\"$ws\""
  # Herdr finds the workspace that is already open in this worktree and lists it under the one of the
  # repository. Opening the worktree without creating the workspace first would start at its top, even
  # if the goal works in a subdirectory. Only the display depends on this, so a failure does no harm.
  wt=$(get_field "$id" '.worktree // empty'); [ -n "$wt" ] || return 0
  herdr_cli worktree open --cwd "$(get_field "$id" .repo)" --path "$wt" --label "pefleet:$id" --no-focus >/dev/null 2>&1 \
    || log "INFO $id: Herdr could not list the workspace under its repository"
}
herdr_start() {
  local id="$1" out code args
  args=$(agent_args_of "$id")
  # shellcheck disable=SC2086
  out=$(herdr_cli agent start "$(agent_name "$id")" --kind "$PEFLEET_AGENT_KIND" --pane "$(get_field "$id" .pane)" ${args:+-- $args} 2>&1) && return 0
  code=$(jq -r '.error.code // empty' <<<"$out" 2>/dev/null)
  # The agent is up but sits at a dialog. Retrying would type into that dialog.
  if [ "$code" = "agent_not_ready" ]; then printf '%s' "the agent stopped at a dialog right after it started"; return 2; fi
  printf '%s' "cannot start the agent: ${code:-$(head -c 200 <<<"$out")}"; return 1
}
herdr_state() { herdr_cli agent get "$(agent_name "$1")" 2>/dev/null | jq -r '.result.agent // empty | "\(.agent_status) \(.state_change_seq // 0)"' 2>/dev/null; }
herdr_send()  { herdr_cli agent prompt "$(agent_name "$1")" "$2" >/dev/null 2>&1; }
herdr_read()  { herdr_cli agent read "$(agent_name "$1")" --source recent-unwrapped --lines "$PEFLEET_READ_LINES" 2>/dev/null; }
herdr_group() {
  local pane; pane=$(get_field "$1" '.pane // empty'); [ -n "$pane" ] || return 1
  herdr_cli pane process-info --pane "$pane" 2>/dev/null | jq -r '.result.process_info.foreground_process_group_id // empty' 2>/dev/null
}
# Only Herdr can hand over an agent that somebody else has started (see cmd_adopt). A target is a name or a
# pane ID. Both print the error code and fail if it does not work. They run under the queue lock, which the
# others wait for, so a Herdr that does not answer must not hold it for long.
herdr_limited() {
  local out="$PEFLEET_HOME/herdr.$$.out" rc
  : > "$out"; run_limited 10 "$out" "$out" "$PEFLEET_HERDR" "$@"; rc=$?
  cat "$out"; rm -f "$out"; return "$rc"
}
herdr_error() { jq -r '.error.code // empty' <<<"$1" 2>/dev/null | grep . || head -c 200 <<<"${1:-no answer from Herdr}"; }
herdr_agent() { # TARGET: print what Herdr knows about the agent, as JSON
  local out
  out=$(herdr_limited agent get "$1") && jq -ce '.result.agent // empty' <<<"$out" 2>/dev/null && return 0
  herdr_error "$out"; return 1
}
herdr_rename() { # TARGET NAME: an empty name takes the name away
  local out
  out=$(herdr_limited agent rename "$1" "${2:---clear}") && return 0
  herdr_error "$out"; return 1
}
herdr_close()  { herdr_cli workspace close "$1"; }
herdr_notify() { herdr_cli notification show "$1" --body "$2" --sound request; }

# Rex runs the agent as the only block of a session of its own. Blocks are addressed by the id
# stored in .pane, because labels need not be unique. A full block id also names its session, so
# the worker is still found after a person moves it to another session.
rex_cli() { "$PEFLEET_REX" "$@"; }
rex_call() { # ID METHOD
  local block; block=$(get_field "$1" '.pane // empty'); [ -n "$block" ] || return 1
  rex_cli block call -s "$block" -b "$block" "$2" 2>/dev/null
}
rex_alive() { rex_call "$1" process | jq -e '.child != null and .last_exit == null' >/dev/null 2>&1; }
rex_open() {
  local id="$1" old out block
  # --keep-open leaves the session of an agent that has exited. Nobody needs it once a new one starts.
  old=$(get_field "$id" '.workspace // empty')
  case "$old" in session:*) rex_alive "$id" || rex_cli kill "$old" >/dev/null 2>&1 ;; esac
  # shellcheck disable=SC2046
  out=$(rex_cli new "pefleet:$id" --cwd "$2" --keep-open --json -- "$PEFLEET_AGENT_KIND" $(agent_args_of "$id") 2>&1)
  block=$(jq -r '.initial_windows[0].block_ids[0] // empty' <<<"$out" 2>/dev/null)
  [ -n "$block" ] || { printf '%s' "cannot create a Rex session: $(head -c 200 <<<"$out")"; return 1; }
  set_field "$id" pane "\"$block\""; set_field "$id" workspace "$(jq -c .session_id <<<"$out")"
}
# The agent is already running. Wait until it reports that it accepts input.
rex_start() {
  local id="$1" i=0
  while [ "$i" -lt "$PEFLEET_REX_READY_SECS" ]; do
    case "$(rex_call "$id" program_status | jq -r '.records[0].state // empty' 2>/dev/null)" in
      idle|"done") return 0 ;;
      blocked) printf '%s' "the agent stopped at a dialog right after it started"; return 2 ;;
    esac
    if [ "$i" -gt 0 ] && ! rex_alive "$id"; then
      printf '%s' "cannot start the agent: $(rex_read "$id" | grep -v '^[[:space:]]*$' | tail -3 | tr '\n' ' ' | cut -c1-200)"; return 2
    fi
    sleep 1; i=$((i + 1))
  done
  printf '%s' "the agent did not accept input within ${PEFLEET_REX_READY_SECS}s"; return 2
}
# The time of the last report serves as the marker. A live agent without any report may be showing
# something Rex does not recognize, so it counts as blocked: a person looks, and nothing is typed.
rex_state() {
  local st; st=$(rex_call "$1" program_status | jq -r '.records[0] // empty | "\(.state) \(.updated_at)"' 2>/dev/null)
  if [ -n "$st" ]; then printf '%s\n' "$st"; elif rex_alive "$1"; then echo "blocked 0"; fi
}
# Enter goes separately. The agent needs a moment to take in a long paste, and an Enter that arrives
# before that is lost.
rex_send() {
  local block; block=$(get_field "$1" '.pane // empty'); [ -n "$block" ] || return 1
  printf '%s' "$2" | rex_cli send -s "$block" -b "$block" >/dev/null 2>&1 || return 1
  sleep "$PEFLEET_REX_ENTER_DELAY"
  rex_cli send-key -s "$block" -b "$block" enter >/dev/null 2>&1
}
rex_read() {
  local block; block=$(get_field "$1" '.pane // empty'); [ -n "$block" ] || return 1
  rex_cli capture -s "$block" -b "$block" --trim --unwrap 2>/dev/null | tail -n "$PEFLEET_READ_LINES"
}
rex_group() {
  local pid; pid=$(rex_call "$1" process | jq -r '.foreground.pid // empty' 2>/dev/null); [ -n "$pid" ] || return 1
  "$PEFLEET_PS" -e -o pid=,ppid=,pgid=,stat= 2>/dev/null | awk -v pid="$pid" '$1 == pid { print $3 }'
}
rex_close() { rex_cli kill "$1"; }
# Rex has no command for notifications, so use the desktop's.
rex_notify() {
  if command -v osascript >/dev/null; then
    osascript -e 'on run a' -e 'display notification (item 2 of a) with title (item 1 of a)' -e 'end run' "$1" "$2"
  else notify-send "$1" "$2"; fi
}

# --- Building and sending prompts ---------------------------------------------
new_token() { printf '%04x%04x' "$RANDOM" "$RANDOM"; }

# Print the files that the current step has to leave, one per line.
artifacts_of() {
  local a
  get_field "$1" 'duty.artifacts[]' | while IFS= read -r a; do
    a="${a//"{{state}}"/$(goal_state "$1")}"; printf '%s\n' "${a//"{{id}}"/$1}"
  done
}

# Add the completion protocol to the prompt of a goal.
# The prompt never contains the finished declaration (mark, id and token in a row). The terminal
# echoes the prompt, and the echo would be mistaken for a declaration. The token changes with every
# attempt, so a declaration from an earlier attempt does not count.
build_prompt() {
  local id="$1" token="$2" body="$3" arts branch wt rule cur what="step"
  arts=$(artifacts_of "$id" | sed 's/^/  - /')
  branch=$(get_field "$id" '.branch // empty')
  printf '%s\n\n' "$body"
  printf '%s\n' "--- Ground rules (from the orchestrator) ---"
  printf '%s\n' "- When all the work is finished, declare it on a line of its own at the end of your reply. The line is \`${DONE_MARK}\`, a colon and a space, then \`${id}\` and \`${token}\` separated by a space. Write it as plain text without backticks."
  printf '%s\n' "- When you need a human decision or cannot continue, do not guess. Stop, and write a line of its own: \`${HUMAN_MARK}\`, a colon and a space, then \`${token}\` and the reason. Plain text, no backticks."
  if [ "$(get_field "$id" '.errand != null')" = true ]; then
    what="errand"
    printf '%s\n' "- Do only what this errand asks for. It is not a step of the goal."
  elif [ "$(get_field "$id" has_steps)" = true ]; then
    printf '%s\n' "- Do only what this step asks for. Do not go on to the work of later steps."
  fi
  wt=$(get_field "$id" '.worktree // empty')
  if [ -n "$wt" ]; then
    rule="- The working directory is a git worktree used only for this goal (branch ${branch})."
    if [ "$(get_field "$id" duty.any_branch)" = true ]; then
      rule="$rule Commit your changes. In this $what you may create and switch to other branches."
    else
      rule="$rule Commit your changes to this branch. Do not switch branches."
      # An earlier step with any_branch may have left the worktree elsewhere.
      cur=$(git -C "$wt" symbolic-ref -q --short HEAD 2>/dev/null)
      [ "$cur" = "$branch" ] || rule="$rule The worktree is on ${cur:-a detached HEAD} now, so switch back to ${branch} first."
    fi
    if [ "$(get_field "$id" duty.push)" = true ]; then
      rule="$rule You may push, but push only what this $what asks for."
    else
      rule="$rule Do not push."
    fi
    printf '%s\n' "$rule Do not remove the worktree."
    [ "$PEFLEET_REQUIRE_COMMIT" = 1 ] && printf '%s\n' "- The work does not count as finished while there are uncommitted changes."
  fi
  if [ -n "$arts" ]; then
    printf '%s\n%s\n' "- These files must exist. The declaration alone does not count. A relative path starts at the working directory:" "$arts"
  fi
}

# Send a prompt and confirm from a status change that it arrived.
# Returns 0: the status moved / 1: no sign of movement / 2: not sent, the agent is blocked
send_prompt_verified() {
  local id="$1" text="$2" before cur i=0
  cur=$(term_state "$id"); [ -n "$cur" ] || return 1
  [ "${cur%% *}" = "blocked" ] && return 2
  before="${cur#* }"
  term_send "$id" "$text" || return 1
  while [ "$i" -lt "$PEFLEET_VERIFY_SECS" ]; do
    cur=$(term_state "$id")
    if [ -n "$cur" ]; then
      case "${cur%% *}" in working|blocked) return 0 ;; esac
      # A short turn can finish before we see "working". A new marker means the prompt arrived.
      [ "${cur#* }" != "$before" ] && return 0
    fi
    sleep 1; i=$((i + 1))
  done
  return 1
}

# Send at most twice. "It did not arrive" and "it arrived but we missed it" look the same, and beyond
# two attempts the risk of giving the same work twice outweighs the benefit.
deliver() {
  local id="$1" text="$2" rc n=0
  while [ "$n" -lt 2 ]; do
    n=$((n + 1))
    still_guarded || overtaken
    send_prompt_verified "$id" "$text"; rc=$?
    [ "$rc" -eq 0 ] && { set_field "$id" prompt_sends "$n"; return 0; }
    [ "$rc" -eq 2 ] && { hand_over "$id" "the agent is waiting for an approval or an answer (prompt not sent)"; return; }
    log "WARN $id: cannot confirm that the prompt arrived (attempt ${n})"
  done
  hand_over "$id" "cannot confirm that the prompt arrived (sent twice)"
}

# --- Running commands with a time limit -----------------------------------------
# run_limited LIMIT OUT ERR COMMAND...
# Runs COMMAND in the current directory without standard input, and appends its output to the files
# OUT and ERR (absolute paths, may be the same). Returns its exit code, or 124 when it exceeded LIMIT
# seconds (0 means no limit). The command gets its own process group, so that the limit also stops
# its children. What ignores the request to end is killed after 5 seconds. Children that outlive the
# command are stopped too, unless KEEP_CHILDREN is set.
run_limited() {
  local limit="$1" out="$2" err="$3"; shift 3
  (
    mark="$out.limit"; rm -f "$mark"
    set -m   # give the background command its own process group
    "$@" </dev/null >>"$out" 2>>"$err" &
    pid=$!; wd=""
    trap 'kill -TERM -- "-$pid" 2>/dev/null; exit 143' INT TERM
    if [ "$limit" -gt 0 ] 2>/dev/null; then
      ( sleep "$limit"; : > "$mark"; kill -TERM -- "-$pid"; sleep 5; kill -KILL -- "-$pid" ) >/dev/null 2>&1 &
      wd=$!
    fi
    wait "$pid"; rc=$?
    [ -z "$wd" ] || kill -TERM -- "-$wd" 2>/dev/null
    # Force whatever survived the time limit, or got stopped for reading the terminal, to end
    if [ -e "$mark" ] || kill -0 "$pid" 2>/dev/null; then kill -KILL -- "-$pid" 2>/dev/null; [ "$rc" -ne 0 ] || rc=1; fi
    [ -n "${KEEP_CHILDREN:-}" ] || kill -KILL -- "-$pid" 2>/dev/null
    [ "$rc" -ne 124 ] || rc=1   # the command's own 124 is an ordinary failure
    if [ -e "$mark" ]; then rm -f "$mark"; rc=124; fi
    exit "$rc"
  ) 2>/dev/null
}

# --- Separate working directories (git worktree) ------------------------------
# If the ref is a branch of a remote (origin/main), get its latest state. A remote that cannot be
# reached does not stop the goal: it starts from the last known commit, and the log says so.
fetch_base() {
  local id="$1" top="$2" ref="$3" remote logf="$PEFLEET_HOME/fetch.log"
  for remote in $(git -C "$top" remote 2>/dev/null); do
    case "$ref" in "$remote"/*) ;; *) continue ;; esac
    : > "$logf"
    run_limited 60 "$logf" "$logf" env GIT_TERMINAL_PROMPT=0 git -C "$top" fetch -q "$remote" "${ref#"$remote"/}" \
      || log "WARN $id: cannot fetch ${ref}, using the last known commit ($(grep -m 1 -i -e fatal -e error "$logf" || tail -1 "$logf"))"
    return 0
  done
}

# Decide what a goal starts from. Prints one "<commit> <label>" per line.
# The first line is the starting commit. The following ones are merged on top of it in order.
#   the goal has a base   -> only that (after is ignored)
#   the goal has an after -> the results of the goals listed there, in that order
#                              "<id>"         the tip of that goal's branch
#                              "<id>@<step>"  the commit at which that goal reached that step
#   neither               -> HEAD of the checkout in cwd
# Goals without a branch (for example, those that ran without a worktree) are skipped.
base_plan() {
  local id="$1" top="$2" ref sha n i=0 dep reached label lines=""
  ref=$(get_field "$id" '.base // empty')
  n=$(get_field "$id" '(.after // []) | length')
  [ "$n" -le 1 ] || [ "$PEFLEET_MERGE_AFTER" = 1 ] || n=0
  [ -z "$ref" ] || n=0
  while [ "$i" -lt "$n" ]; do
    dep=$(get_field "$id" ".after[$i]"); i=$((i + 1))
    # For a dependency on a step, use the commit at which the goal reached it. Work done after that is
    # left out even if the goal has moved on, so the starting point does not depend on when we launch.
    reached=$(q -r --arg dep "$dep" "$JQ_DEFS"'($dep | dep_step) as $s
      | .goals[] | select(.id == ($dep | dep_goal)) | if $s == null then empty else .reached[$s].commit // empty end')
    if [ -n "$reached" ] && sha=$(git -C "$top" rev-parse -q --verify "$reached^{commit}" 2>/dev/null); then
      label="$(branch_of "${dep%%@*}")@${dep#*@}"
    elif label=$(branch_of "${dep%%@*}") && sha=$(git -C "$top" rev-parse -q --verify "refs/heads/$label^{commit}" 2>/dev/null); then
      :
    else
      continue
    fi
    case "$lines" in *"$sha "*) continue ;; esac   # each commit only once
    lines="${lines}${sha} ${label}
"
  done
  if [ -n "$lines" ]; then printf '%s' "$lines"; return 0; fi
  [ -n "$ref" ] || ref="$PEFLEET_BASE"
  fetch_base "$id" "$top" "$ref"
  sha=$(git -C "$top" rev-parse -q --verify "$ref^{commit}" 2>/dev/null) || return 1
  printf '%s %s\n' "$sha" "$ref"
}

# A worktree contains only tracked files. Local settings, installed packages and other untracked files
# that the work needs are copied from the original checkout into a new worktree.
# PEFLEET_WORKTREE_COPY and the goal's copy list them one path at a time. Nothing is copied by default,
# and patterns are not accepted because they could pull in files nobody meant to copy.
# A path is copied only if all of these hold:
#   it is relative and stays inside the repository / it exists in the original checkout /
#   git ignores it / the worktree does not have it yet
# git has to ignore it because the worker could commit the copy otherwise.
supply_untracked() {
  local id="$1" top="$2" wt="$3" list path why copied="[]" skipped="[]"
  list=$( { tr ':' '\n' <<<"$PEFLEET_WORKTREE_COPY"; get_field "$id" '(.copy // [])[]'; } | sed 's:/*$::' | awk 'NF && !seen[$0]++')
  [ -n "$list" ] || return 0
  while IFS= read -r path; do
    why=""
    case "$path" in
      /*|..|../*|*/..|*/../*) why="points outside the repository" ;;
      .git|.git/*) why="belongs to git" ;;
    esac
    if [ -n "$why" ]; then :
    elif [ ! -e "$top/$path" ] && [ ! -L "$top/$path" ]; then why="not in the original checkout"
    elif ! git -C "$top" check-ignore -q -- "$path" 2>/dev/null; then why="not ignored by git (it could get committed)"
    elif [ -e "$wt/$path" ] || [ -L "$wt/$path" ]; then why="already in the worktree"
    elif ! { mkdir -p "$(dirname "$wt/$path")" && cp -Rp "$top/$path" "$wt/$path"; } 2>/dev/null; then why="copying failed"
    fi
    if [ -z "$why" ]; then
      copied=$(jq -c --arg p "$path" '. + [$p]' <<<"$copied")
    else
      skipped=$(jq -c --arg p "$path" --arg w "$why" '. + [{path: $p, reason: $w}]' <<<"$skipped")
      log "WARN $id: untracked file not copied: ${path} (${why})"
    fi
  done <<<"$list"
  qset --arg id "$id" --argjson c "$copied" --argjson k "$skipped" \
    '(.goals[] | select(.id == $id)) |= (.copied = $c | if ($k | length) > 0 then .copy_skipped = $k else del(.copy_skipped) end)'
  [ "$copied" = "[]" ] || log "INFO $id: copied untracked files into the worktree: $(jq -r 'join(", ")' <<<"$copied")"
}

# The main checkout of the repository that DIR is in, even if DIR is inside another worktree
main_checkout() { git -C "$1" worktree list --porcelain 2>/dev/null | sed -n '1s/^worktree //p'; }
# Where new worktrees go, for the main checkout $1
worktree_root() { printf '%s' "${PEFLEET_WORKTREE_ROOT:-$(dirname "$1")/$(basename "$1").worktrees}"; }

# Prepare the goal's own worktree and print the directory the worker starts in.
# An existing worktree is used as it is, so that unfinished work is not lost. The recorded one comes
# first: it may be somewhere else, because it was taken over or the setting for the place has changed.
prepare_worktree() {
  local id="$1" cwd="$2" top main prefix root wt branch plan first sha label labels files out cur fresh=1
  top=$(git -C "$cwd" rev-parse --show-toplevel 2>/dev/null) \
    || { hand_over "$id" "not a git repository: ${cwd} (set PEFLEET_WORKTREE=0 to work without worktrees)"; return; }
  prefix=$(git -C "$cwd" rev-parse --show-prefix); prefix="${prefix%/}"
  main=$(main_checkout "$top"); branch=$(branch_of "$id")
  wt=$(get_field "$id" '.worktree // empty')
  if [ ! -d "$wt" ] || ! git -C "$top" worktree list --porcelain | grep -F -x "worktree $wt" >/dev/null; then
    root=$(worktree_root "$main")
    if ! mkdir -p "$root" 2>/dev/null; then hand_over "$id" "cannot create the directory for worktrees: $root"; return; fi
    wt="$(cd "$root" && pwd -P)/$id"
  fi

  if git -C "$top" worktree list --porcelain | grep -F -x "worktree $wt" >/dev/null; then
    cur=$(git -C "$wt" symbolic-ref -q --short HEAD 2>/dev/null)
    [ "$cur" = "$branch" ] || { [ -n "$cur" ] && [ "$(get_field "$id" may_stray)" = true ]; } \
      || { hand_over "$id" "the existing worktree is on another branch: ${wt} (${cur:-detached})"; return; }
    log "INFO $id: reusing the existing worktree $wt"
    fresh=0
  elif [ -e "$wt" ]; then
    hand_over "$id" "something else is in the place of the worktree: $wt"; return
  elif [ "$(get_field "$id" '.adopted != null')" = true ] && ! git -C "$top" rev-parse -q --verify "refs/heads/$branch" >/dev/null 2>&1; then
    # A new branch under the name of, say, an open pull request would be a trap.
    hand_over "$id" "the branch $branch was taken over, but it does not exist any more"; return
  elif git -C "$top" rev-parse -q --verify "refs/heads/$branch" >/dev/null 2>&1; then
    # Only the branch is left (the worktree was cleaned up). Continue from the branch.
    out=$(git -C "$top" worktree add "$wt" "$branch" 2>&1) \
      || { hand_over "$id" "cannot create the worktree: $(tail -1 <<<"$out")"; return; }
    log "INFO $id: created the worktree $wt from the existing branch $branch"
    if [ -z "$(get_field "$id" '.base_commit // empty')" ] && plan=$(base_plan "$id" "$top") \
        && sha=$(git -C "$wt" merge-base HEAD "${plan%% *}" 2>/dev/null); then
      set_field "$id" base_commit "\"$sha\""
    fi
  else
    plan=$(base_plan "$id" "$top") || { branch=$(get_field "$id" '.base // empty'); hand_over "$id" "cannot resolve the starting commit: ${branch:-$PEFLEET_BASE}"; return; }
    first=$(sed -n 1p <<<"$plan"); labels="${first#* }"
    out=$(git -C "$top" worktree add -b "$branch" "$wt" "${first%% *}" 2>&1) \
      || { hand_over "$id" "cannot create the worktree: $(tail -1 <<<"$out")"; return; }
    # With several predecessors, merge the remaining results in order on the goal's own branch.
    # Conflicts are not resolved here: remove the new worktree and branch, and hand over to a person.
    while read -r sha label; do
      [ -n "$sha" ] || continue
      if out=$(git -C "$wt" merge --no-edit --no-verify -m "pefleet: merge $label into the base of $id" "$sha" 2>&1); then
        labels="$labels + $label"; continue
      fi
      files=$(git -C "$wt" diff --name-only --diff-filter=U 2>/dev/null | head -3 | tr '\n' ' ')
      git -C "$wt" merge --abort >/dev/null 2>&1
      git -C "$top" worktree remove "$wt" >/dev/null 2>&1 && git -C "$top" branch -D "$branch" >/dev/null 2>&1
      hand_over "$id" "cannot combine the starting point: merging ${label} into ${labels} failed (${files:+conflicts: ${files% }}${files:-$(tail -1 <<<"$out")}). Prepare a merged branch and set it as base"
      return
    done <<<"$(sed 1d <<<"$plan")"
    qset --arg id "$id" --arg sha "$(git -C "$wt" rev-parse HEAD)" --arg ref "$labels" \
      '(.goals[] | select(.id == $id)) |= (.base_commit = $sha | .base_ref = $ref)'
    log "INFO $id: created the worktree ${wt} (branch ${branch}, from ${labels})"
  fi
  set_field "$id" target "$(jq -n --arg t "$(target_of "$id")" '$t')"
  [ -d "$wt/$prefix" ] || { hand_over "$id" "the working directory does not exist in the worktree: $prefix"; return; }
  # Copy only into a new worktree. A reused one may hold unfinished work.
  [ "$fresh" = 0 ] || supply_untracked "$id" "$top" "$wt"
  # A new worktree has none of the results of an earlier setup, so forget that record too.
  qset --arg id "$id" --arg wt "$wt" --arg b "$branch" --arg repo "$main" --argjson fresh "$fresh" \
    '(.goals[] | select(.id == $id)) |= (.worktree = $wt | .branch = $b | .repo = $repo | if $fresh == 1 then del(.setup_run, .adopted.worktree) else . end)' || return 1
  printf '%s' "${wt}${prefix:+/$prefix}"
}

# Preparation differs between repositories (installing packages, generating code), so it is left to a
# command the user provides. This script only decides when and where to run it and what a failure means.
#   which   the goal's setup, or else PEFLEET_WORKTREE_SETUP. Nothing runs if both are missing or empty
#           (an empty setup on a goal turns it off for that goal even if the setting exists)
#   where   the top of the goal's worktree, with bash -c and no standard input
#   when    after the worktree is ready (merges, copied files) and before the worker starts
#           Never in a worktree that was taken over: whoever made it has prepared it
#   repeat  until it succeeds once per worktree. It does not run again when that worktree is reused
#   failure a nonzero exit or exceeding the time limit parks the goal without starting the worker
run_setup() {
  local id="$1" workdir="$2" cmd from="goal" wt limit logf start secs rc brief before after dirty="[]" timed_out=false tail_
  if [ "$(get_field "$id" 'has("setup")')" = true ]; then cmd=$(get_field "$id" .setup)
  else cmd="$PEFLEET_WORKTREE_SETUP"; from="config"; fi
  [ -n "$cmd" ] || return 0
  if [ "$(get_field "$id" '.adopted.worktree != null and .adopted.worktree == .worktree')" = true ]; then
    log "INFO $id: this worktree was taken over, so setup does not run"; return 0
  fi
  if [ "$(get_field "$id" '.setup_run.ok == true')" = true ]; then
    log "INFO $id: setup has already succeeded in this worktree (not run again)"; return 0
  fi
  wt=$(get_field "$id" .worktree); limit="$PEFLEET_SETUP_TIMEOUT_SECS"
  logf="$PEFLEET_HOME/setup/$id.log"
  mkdir -p "$PEFLEET_HOME/setup" && : > "$logf"
  brief=$(tr '\n' ' ' <<<"$cmd" | cut -c1-200)
  before=$(git -C "$wt" status --porcelain 2>/dev/null)
  log "SETUP $id: started (from the ${from}): $brief"
  start=$(now)
  (
    cd "$wt" || exit 126
    export PEFLEET_GOAL_ID="$id" PEFLEET_GOAL_WORKTREE="$wt" PEFLEET_GOAL_WORKDIR="$workdir"
    PEFLEET_GOAL_BRANCH=$(get_field "$id" .branch); PEFLEET_GOAL_REPO=$(get_field "$id" .repo)
    export PEFLEET_GOAL_BRANCH PEFLEET_GOAL_REPO
    KEEP_CHILDREN=1   # a setup may start a server for the worker
    run_limited "$limit" "$logf" "$logf" bash -c "$cmd"
  ); rc=$?
  secs=$(( $(now) - start ))
  [ "$rc" -ne 124 ] || timed_out=true
  # Files made by the setup that git does not ignore end up in the worker's commits or block completion
  # (no uncommitted changes). This does not stop the goal, but it leaves a trace.
  after=$(git -C "$wt" status --porcelain 2>/dev/null)
  if [ "$rc" -eq 0 ] && [ "$before" != "$after" ]; then
    dirty=$(grep -v -x -F -e "$before" <<<"$after" | head -5 | jq -R . | jq -c -s .)
    log "WARN $id: after setup the worktree has changes that git does not ignore: $(jq -r 'join(", ")' <<<"$dirty")"
  fi
  qset --arg id "$id" --arg cmd "$cmd" --arg from "$from" --arg log "$logf" --argjson rc "$rc" --argjson secs "$secs" \
    --argjson now "$(now)" --argjson to "$timed_out" --argjson dirty "$dirty" \
    '(.goals[] | select(.id == $id)).setup_run = ({command: $cmd, from: $from, ok: ($rc == 0), exit: $rc, timed_out: $to, secs: $secs, at: $now, log: $log}
       + (if ($dirty | length) > 0 then {dirty: $dirty} else {} end))'
  if [ "$rc" -eq 0 ]; then log "SETUP $id: succeeded (${secs}s)"; return 0; fi
  tail_=$(grep -v '^[[:space:]]*$' "$logf" 2>/dev/null | tail -3 | cut -c1-160 | awk '{ printf "%s%s", (NR > 1 ? " / " : ""), $0 }')
  if [ "$timed_out" = true ]; then
    hand_over "$id" "setup exceeded the time limit (${limit}s) and was stopped: ${brief}. End of the output: ${tail_:-(none)}. Full output: ${logf}"
  else
    hand_over "$id" "setup failed (exit code ${rc}, ${secs}s): ${brief}. End of the output: ${tail_:-(none)}. Full output: ${logf}"
  fi
}

# The branch that the work of a goal is meant for: the one it starts from, or PEFLEET_BASE for a goal that
# builds on others, without the name of the remote. Empty if that is not a branch. It is settled when the
# worktree is created, because a person may switch branches in the original checkout later.
target_of() {
  local ref
  ref=$(get_field "$1" '.target // empty'); [ -z "$ref" ] || { printf '%s' "$ref"; return; }
  ref=$(get_field "$1" '.base // empty')
  target_from "$(get_field "$1" '.cwd // "."')" "${ref:-$PEFLEET_BASE}"
}
# The same for the ref $2 in the directory $1
target_from() {
  local ref dir="$1" remote
  ref=$(git -C "$dir" rev-parse --symbolic-full-name "$2" 2>/dev/null)
  case "$ref" in
    refs/heads/*) printf '%s' "${ref#refs/heads/}" ;;
    refs/remotes/*)
      ref="${ref#refs/remotes/}"
      for remote in $(git -C "$dir" remote); do
        case "$ref" in "$remote"/*) printf '%s' "${ref#"$remote"/}"; return ;; esac
      done ;;
  esac
}

# Replace the placeholders in a prompt file or a rule. Text in the queue is never changed.
# On failure print the reason and return 1.
fill_in() {
  local name value branch base target
  branch=$(get_field "$1" '.branch // empty'); base=$(get_field "$1" '.base_commit // empty'); target=$(target_of "$1")
  [ -r "$2" ] || { printf 'cannot read %s' "$2"; return 1; }
  # A command with a gap in it, such as "git diff ..HEAD", would mislead the worker.
  for name in branch base target; do
    value="${!name}"
    [ -n "$value" ] || ! grep -q -F "{{$name}}" "$2" \
      || { printf '%s uses {{%s}}, but the goal has none' "$2" "$name"; return 1; }
  done
  jq -Rrs --arg id "$1" --arg state "$(goal_state "$1")" \
    --arg target "$target" --arg branch "$branch" --arg base "$base" '
    split("{{id}}") | join($id) | split("{{branch}}") | join($branch)
    | split("{{base}}") | join($base) | split("{{target}}") | join($target) | split("{{state}}") | join($state) | sub("\n+$"; "")' "$2"
}

# The rules that apply to a step: those for all steps, and its own. On failure print the reason and return 1.
rules_text() {
  local id="$1" file path rules=""
  for file in all "$2"; do
    path="$PEFLEET_HOME/rules/$file.md"
    [ -f "$path" ] || continue
    path=$(fill_in "$id" "$path") || { printf '\n%s' "$path"; return 1; }
    rules="$rules
$path"
  done
  [ -z "$rules" ] || printf '\n%s%s\n' "--- Rules ---" "$rules"
}

# The request for the current step. A goal with steps puts its own prompt before that of the step,
# so that a replaced worker has the full context at any step. Files are read now, not when the goal
# was added, so edits apply to the next request without a restart.
# On failure print the reason and return 1.
step_body() {
  local id="$1" step file path
  step=$(get_field "$id" cur_step.name)
  if [ "$(get_field "$id" has_steps)" = true ]; then
    get_field "$id" '.prompt + "\n\n--- This step (" + step_label + ") ---"'
    file=$(get_field "$id" 'cur_step.prompt_file // empty')
    if [ -z "$file" ]; then get_field "$id" cur_step.prompt
    elif path=$(find_file prompts "$file"); then fill_in "$id" "$path" || return 1
    else printf 'the prompt file does not exist: %s' "$file"; return 1; fi
  else
    get_field "$id" .prompt
  fi
  rules_text "$id" "$step" || return 1
  get_field "$id" 'pending_feedback | if length == 0 then empty else
    "\n--- Feedback ---\nThis step was rejected. Continue from your earlier work and address the following.\n"
    + (map("- (from " + .from + ") " + .text) | join("\n")) end'
  # pefleet cannot interrupt a worker, so it may still be on an errand that was given up or cancelled.
  get_field "$id" '(.step_started_at // 0) as $t | (.errands // []) | last // empty
    | select(.result != "done" and .ended_at > $t)
    | "\nIf you are still working on the errand you got while the goal was waiting, stop. It no longer counts. Do not declare it."'
}

# Give the current step to the worker. Every step and every attempt gets a new token.
# The second argument, if any, is appended as an extra instruction from a person.
start_step() {
  local id="$1" extra="${2:-}" name token body
  name=$(agent_name "$id"); token=$(new_token)
  # clean leaves an agent that was taken over running, but its worktree is gone.
  if [ "$PEFLEET_WORKTREE" = 1 ] && [ "$(get_field "$id" '.adopted != null and .worktree == null')" = true ]; then
    hand_over "$id" "the agent $name is still there, but its worktree was removed. Rename or close it, then use continue to start a new worker"; return
  fi
  qset --arg id "$id" --arg t "$token" --arg n "$name" "$JQ_DEFS"'
    (.goals[] | select(.id == $id)) |= (cur_step.name as $s | .token = $t | .agent = $n | .nudges = 0 | .attempts[$s] += 1
      | (if .warnings then .warnings |= map(select(.step != $s)) else . end)
      | del(.idle_since, .park_reason, .nudged_at, .command_wait, .check_state))' || return 1
  body=$(step_body "$id") || { hand_over "$id" "cannot build the request: $(tail -1 <<<"$body")"; return; }
  [ -z "$extra" ] || body="$body

--- Additional instructions ---
$extra"
  deliver "$id" "$(build_prompt "$id" "$token" "$body")" || return
  # Mark the feedback in this request as delivered, so that the next one does not repeat it.
  qset --arg id "$id" --argjson now "$(now)" "$JQ_DEFS"'
    (.goals[] | select(.id == $id)) |= (cur_step.name as $n | .status = "running" | .started_at = $now | .step_started_at = $now | .prompted_step = step_idx
      | if .feedback then .feedback |= map(if .step == $n and .delivered_at == null then .delivered_at = $now else . end) else . end)'
  log "START $id: ${name}$(get_field "$id" 'if has_steps then " (step " + step_label + ")" else "" end')"
}

# Create the worker if there is none, then give it the current step.
launch_goal() {
  local id="$1" name cwd workdir why rc try=0
  name=$(agent_name "$id")
  cwd=$(get_field "$id" '.cwd // empty'); [ -n "$cwd" ] || cwd="$PWD"
  [ -d "$cwd" ] || { hand_over "$id" "the working directory does not exist: $cwd"; return; }

  if [ -n "$(term_state "$id")" ]; then
    log "INFO $id: reusing the existing agent $name"
  else
    if [ "$PEFLEET_WORKTREE" = 1 ]; then
      workdir=$(prepare_worktree "$id" "$cwd") || return
      run_setup "$id" "$workdir" || return
    else
      workdir="$cwd"
    fi
    qset --arg id "$id" --arg w "$workdir" --arg b "$(backend_of "$id")" \
      '(.goals[] | select(.id == $id)) |= (.workdir = $w | .backend = $b)' || return 1
    why=$(term_open "$id" "$workdir") || { hand_over "$id" "$why"; return; }
    while :; do
      try=$((try + 1))
      why=$(term_start "$id"); rc=$?
      [ "$rc" -ne 0 ] || break
      if [ "$rc" -eq 2 ] || [ "$try" -ge 3 ]; then hand_over "$id" "$why"; return; fi
      sleep 2
    done
  fi

  start_step "$id"
}

# launch_goal parks the goal itself when it fails, and nothing is left to do. Only a crash leaves it in
# launching. Fails only after a crash.
launch_guarded() {
  local rc
  ( launch_goal "$1" ); rc=$?
  case "$rc" in 0|"$HANDED_OVER") return 0 ;; esac
  [ "$(get_field "$1" .status)" = "launching" ] && park "$1" "the launch crashed"
  return 1
}

# --- Measuring silence from the session transcript ------------------------------
# Claude Code appends to one file per session: <root>/<working directory with everything but letters
# and digits replaced by ->/<session id>.jsonl. Each line is a record, and messages and tool results
# carry a timestamp. The time of the last activity comes from those timestamps. The modification time
# of the file is not used, because bookkeeping records without a timestamp change it too.

# Print the path of the worker's transcript, or fail if there is none.
# Other sessions may have transcripts in the same directory, so only a file that contains the token of
# the current attempt counts (the token is in the prompt).
find_transcript() {
  local id="$1" token cached dir d f best="" seen=""
  [ "$PEFLEET_TRANSCRIPT" = 1 ] || return 1
  token=$(get_field "$id" '.token // empty'); [ -n "$token" ] || return 1
  cached=$(get_field "$id" 'select(.transcript_token == .token) | .transcript // empty')
  if [ -n "$cached" ] && [ -f "$cached" ]; then printf '%s' "$cached"; return 0; fi
  dir=$(get_field "$id" '.workdir // .cwd // empty'); [ -n "$dir" ] || return 1
  # The directory is named after the working directory as the agent saw it.
  # Try both the path with symlinks resolved and the path as given.
  for d in "$(cd "$dir" 2>/dev/null && pwd -P)" "$dir"; do
    [ -n "$d" ] && [ "$d" != "$seen" ] || continue
    seen="$d"
    d="$PEFLEET_TRANSCRIPT_ROOT/$(printf '%s' "$d" | sed 's/[^A-Za-z0-9]/-/g')"
    for f in "$d"/*.jsonl; do
      [ -f "$f" ] || continue
      grep -q -F -- "\`${token}\`" "$f" || continue
      if [ -z "$best" ] || [ "$f" -nt "$best" ]; then best="$f"; fi
    done
  done
  [ -n "$best" ] && printf '%s' "$best"
}

# Print the newest timestamp in a transcript as epoch seconds. Skips records without one and lines that
# are not valid JSON yet. Subagents write to files of their own (<session id>/subagents/), so those
# are read as well.
transcript_last_ts() {
  local f="$1" sub s ts
  local filter='fromjson? | .timestamp? // empty | strings | sub("\\.[0-9]+Z$"; "Z") | (try fromdateiso8601 catch empty)'
  sub="${f%.jsonl}/subagents"
  ts=$( { tail -n "$PEFLEET_TRANSCRIPT_TAIL" "$f"
          if [ -d "$sub" ]; then for s in "$sub"/*.jsonl; do [ -f "$s" ] && tail -n 20 "$s"; done; fi
        } 2>/dev/null | jq -R -r "$filter" 2>/dev/null | sort -n | tail -1 )
  # If the end holds only records without a timestamp, read the whole file
  [ -n "$ts" ] || ts=$(jq -R -r "$filter" "$f" 2>/dev/null | sort -n | tail -1)
  [ -n "$ts" ] && printf '%s' "$ts"
}

# Print "<seconds> <transcript path>" for how long the worker has been silent, or fail if unknown.
# Counts from the last record, the request or the nudge, whichever is newest. Otherwise the age of older
# records would count as a stall right after a request.
quiet_secs() {
  local id="$1" f ts base q
  f=$(find_transcript "$id") || return 1
  ts=$(transcript_last_ts "$f") || return 1
  base=$(get_field "$id" '[.started_at // 0, .nudged_at // 0] | max')
  [ "$ts" -ge "$base" ] || ts="$base"
  q=$(( $(now) - ts )); [ "$q" -ge 0 ] || q=0
  printf '%s %s' "$q" "$f"
}

# --- Telling a running command from a stall --------------------------------------
# Nothing is written to the transcript while a slow command runs, so silence alone does not tell
# whether the worker waits for a command or is stuck. Two sources are combined:
#   1. transcript: there is a tool call without a recorded result
#   2. processes:  a process started by the agent is alive
# Only when both hold is the worker "waiting for a command". One of them is not enough.

# Print the names of tool calls without a recorded result, separated by commas (empty if none).
transcript_pending_tools() {
  tail -n "$PEFLEET_TRANSCRIPT_TAIL" "$1" 2>/dev/null | jq -R -n -r '
    [inputs | fromjson? | objects] as $recs
    | [$recs[] | select(.type == "user") | .message.content? | arrays | .[] | objects
       | select(.type == "tool_result") | .tool_use_id] as $done
    | [$recs[] | select(.type == "assistant") | .message.content? | arrays | .[] | objects
       | select(.type == "tool_use") | select(.id | IN($done[]) | not) | .name // "?"]
    | unique | join(",")' 2>/dev/null
}

# Print how many processes started by the worker's agent are alive, or fail if unknown.
# The agent and its helper processes are in the foreground process group of the terminal. Commands that
# the agent runs as tools are descendants in other process groups (observed with Claude Code).
command_procs() {
  local id="$1" fg table
  fg=$(term_group "$id") || return 1
  case "$fg" in ""|*[!0-9]*) return 1 ;; esac
  table=$("$PEFLEET_PS" -e -o pid=,ppid=,pgid=,stat= 2>/dev/null) || return 1
  [ -n "$table" ] || return 1
  awk -v fg="$fg" '
    { ppid[$1] = $2; pgid[$1] = $3; stat[$1] = $4 }
    END {
      for (p in pgid) {
        if (pgid[p] == fg || stat[p] ~ /^Z/) continue      # skip the agent side and processes that have ended
        a = ppid[p]; hops = 0
        while (a in pgid && hops < 64) { if (pgid[a] == fg) { n++; break }; a = ppid[a]; hops++ }
      }
      print n + 0
    }' <<<"$table"
}

# Print the background commands of the worker that have not ended, separated by commas (empty if none).
# The call that starts one returns at once, with an id. A notification with this id, or a call that
# stops the command, marks the end. The start can be far back, so this reads the whole transcript.
open_background() {
  grep -F -e backgroundTaskId -e '<task-id>' -e TaskStop -e '"isAsync"' -e resumedAgentId "$1" 2>/dev/null | jq -R -n -r '
    reduce (inputs | fromjson? | objects) as $r ({};
      reduce ($r | tostring | scan("<task-id>([^<]+)</task-id>")[0]) as $t (.; del(.[$t]))
      | reduce ($r | select(.type == "assistant") | .message.content? | arrays | .[] | objects
          | select(.type == "tool_use" and .name == "TaskStop") | .input.task_id | strings) as $t (.; del(.[$t]))
      | reduce ($r | .toolUseResult? | objects | .backgroundTaskId | strings) as $t (.; .[$t] = $t)
      # An agent that has ended goes on when it gets another message.
      | reduce ($r | .toolUseResult? | objects | (select(.isAsync == true) | .agentId), .resumedAgentId | strings) as $t (.; .[$t] = "agent:" + $t))
    | [.[]] | unique | join(",")' 2>/dev/null
}

# Does the worker still wait for an agent in the background? Its declaration does not count until then.
# After PEFLEET_STALL_COMMAND_SECS of silence the agent is taken for lost.
agent_running() {
  local quiet
  [ "$PEFLEET_COMMAND_WAIT" = 1 ] && quiet=$(quiet_secs "$1") || return 1
  case "$(open_background "${quiet#* }")" in *agent:*) ;; *) return 1 ;; esac
  [ "$PEFLEET_STALL_COMMAND_SECS" -le 0 ] || [ "${quiet%% *}" -le "$PEFLEET_STALL_COMMAND_SECS" ]
}

# If the worker waits for a command, print the names of the tools and succeed.
# Fail when that is unclear or cannot be checked. The caller then applies the normal stall rule.
# The agent can also end its turn while a command it started goes on in the background, and continue by
# itself when that ends. The terminal then shows it as idle or still as busy (both observed). Here, too,
# both sources have to agree: idle agents can have helper processes that never end (observed).
waiting_on_command() {
  local id="$1" tr="$2" tools open n
  [ "$PEFLEET_COMMAND_WAIT" = 1 ] || return 1
  open=$(open_background "$tr")
  # An agent in the background is part of the worker's process, so there is no process to look for.
  case "$open" in *agent:*) printf 'an agent in the background'; return 0 ;; esac
  tools=$(transcript_pending_tools "$tr")
  [ -n "$tools" ] || [ -z "$open" ] || tools="in the background"
  [ -n "$tools" ] || return 1
  n=$(command_procs "$id") || return 1
  [ "$n" -gt 0 ] || return 1
  printf '%s' "$tools"
}

# Does a command explain the silence of a worker? Keeps .command_wait up to date, which holds what the
# worker waits for, and fails if it waits for nothing or for longer than the limit.
# $2: the transcript, $3: seconds of silence
excused_by_command() {
  local id="$1" tools
  if ! tools=$(waiting_on_command "$id" "$2"); then
    [ "$(get_field "$id" '.command_wait // empty')" = "" ] || qset --arg id "$id" '(.goals[] | select(.id == $id)) |= del(.command_wait)'
    return 1
  fi
  if [ "$(get_field "$id" '.command_wait // empty')" != "$tools" ]; then
    set_field "$id" command_wait "$(jq -n --arg t "$tools" '$t')"
    log "INFO $id: the transcript has been silent for $(fmt_secs "$3"), but the worker is waiting for a command (${tools})"
  fi
  [ "$PEFLEET_STALL_COMMAND_SECS" -le 0 ] || [ "$3" -le "$PEFLEET_STALL_COMMAND_SECS" ]
}

# Does a worker that looks busy show no sign of work? The status of an agent can stay "working" after
# its last reply (observed). Processes do not help here, because helpers may live on. The transcript
# has to be silent, without an open tool call and without a background command.
settled() {
  local quiet
  quiet=$(quiet_secs "$1") || return 1
  [ "${quiet%% *}" -gt "$PEFLEET_IDLE_GRACE_SECS" ] || return 1
  [ -z "$(transcript_pending_tools "${quiet#* }")" ] && [ -z "$(open_background "${quiet#* }")" ]
}

fmt_secs() {
  if [ "$1" -lt 60 ]; then printf '%ss' "$1"
  elif [ "$1" -lt 3600 ]; then printf '%sm%02ds' $(($1 / 60)) $(($1 % 60))
  else printf '%sh%02dm' $(($1 / 3600)) $(($1 % 3600 / 60)); fi
}

# --- Extensions -------------------------------------------------------------------
# An extension is an executable that answers one question about a goal. It runs in the goal's worktree,
# without standard input, and answers with its exit code:
#   0   fine
#   10  the worker has something to fix. The output says what
#   20  a person has to decide. The output says why
#   30  cannot tell yet, ask again in the next round
# Anything else means that the extension itself is broken. An ordinary failure such as 1 must not mean
# "fix this", because the output of a crashed script would then reach the worker as an instruction.

# Export what an extension may want to know. Call this in a subshell.
# shellcheck disable=SC2034
goal_env() {
  local id="$1"
  PEFLEET_GOAL_ID="$id"; PEFLEET_GOAL_STATE=$(goal_state "$id")
  PEFLEET_GOAL_BRANCH=$(get_field "$id" '.branch // empty'); PEFLEET_GOAL_REPO=$(get_field "$id" '.repo // empty')
  PEFLEET_GOAL_WORKTREE=$(get_field "$id" '.worktree // empty'); PEFLEET_GOAL_WORKDIR=$(get_field "$id" '.workdir // empty')
  PEFLEET_GOAL_BASE=$(get_field "$id" '.base_commit // empty'); PEFLEET_GOAL_TRANSCRIPT=$(find_transcript "$id")
  PEFLEET_STEP=$(get_field "$id" duty.name); PEFLEET_STEP_STARTED_AT=$(get_field "$id" '.errand.at // .step_started_at // empty')
  PEFLEET_ERRAND_KEY=$(get_field "$id" '.errand.key // empty'); PEFLEET_STEP_ATTEMPT=$(get_field "$id" '.attempts[duty.name] // 1')
  unset PEFLEET_SNAPSHOT
  # All of these, and the settings from pefleet.conf
  # shellcheck disable=SC2086,SC2163
  export ${!PEFLEET_@}
}

# Drop terminal control sequences and other control characters. The text may go to the worker's terminal,
# where they could act as keys. Line breaks and tabs stay.
plain() {
  jq -Rrs 'gsub("\u001b\\[[0-9;?]*[ -/]*[@-~]"; "") | gsub("\r\n?"; "\n")
    | explode | map(select(. == 9 or . == 10 or (. >= 32 and (. < 127 or . > 159)))) | implode' "$@"
}

# run_extension ID NAME: print the message. Return 0, 10, 20 or 30 as above, or 1 if it is broken.
run_extension() {
  local id="$1" name="$2" path dir base msg rc
  path=$(find_file extensions "$name") || { printf 'there is no such extension'; return 1; }
  dir=$(get_field "$id" '.worktree // .workdir // .cwd // "."')
  mkdir -p "$PEFLEET_HOME/extension-logs"
  base="$PEFLEET_HOME/extension-logs/$id.$(tr / . <<<"$name")"
  : > "$base.out"; : > "$base.err"
  ( cd "$dir" && goal_env "$id" && run_limited "$PEFLEET_EXTENSION_TIMEOUT_SECS" "$base.out" "$base.err" "$path" ); rc=$?
  msg=$(plain "$base.out" | jq -Rrs '.[:4000] | sub("\\s+$"; "")')
  case "$rc" in
    0|20|30) printf '%s' "$msg"; return "$rc" ;;
    10) [ -z "$msg" ] || { printf '%s' "$msg"; return 10; }
        printf 'it asked for a fix without saying what'; return 1 ;;
    124) printf 'it took longer than %ss' "$PEFLEET_EXTENSION_TIMEOUT_SECS"; return 30 ;;
    *) printf 'it is broken (exit code %s): %s' "$rc" "$(tail -3 "$base.err" | plain | tr '\n' ' ' | cut -c1-200)"; return 1 ;;
  esac
}

# --- Collecting results (deciding completion) ------------------------------------
# The last line that contains the text (0 if none)
last_line() { grep -n -F -- "$2" <<<"$1" | tail -1 | cut -d: -f1 | grep . || echo 0; }

# Print the completion conditions that are not met, one per line (nothing if all are met).
unmet_conditions() {
  local id="$1" dir a wt branch cur n
  dir=$(get_field "$id" '.workdir // .cwd // "."')
  artifacts_of "$id" | while IFS= read -r a; do
    case "$a" in /*) ;; *) a="$dir/$a" ;; esac
    [ -e "$a" ] || printf 'missing artifact: %s\n' "$a"
  done
  wt=$(get_field "$id" '.worktree // empty')
  [ -n "$wt" ] && [ "$PEFLEET_REQUIRE_COMMIT" = 1 ] || return 0
  # Later goals start from this branch. They cannot see uncommitted changes.
  branch=$(get_field "$id" .branch)
  cur=$(git -C "$wt" symbolic-ref -q --short HEAD 2>/dev/null)
  if [ -z "$cur" ]; then printf 'the worktree is not on any branch (detached HEAD)\n'
  elif [ "$cur" != "$branch" ] && [ "$(get_field "$id" duty.any_branch)" != true ]; then
    printf 'the worktree is not on the branch of the goal (%s) but on %s\n' "$branch" "$cur"
  fi
  n=$(git -C "$wt" status --porcelain 2>/dev/null | wc -l | tr -d ' ')
  [ "$n" -eq 0 ] || printf 'uncommitted changes: %s\n' "$n"
}

# Each step gets one follow-up at most. If it needs a second one, show it to a person.
# With a fourth argument, the worker has already declared completion. That declaration stays on the
# screen, so the goal gets a new token and the worker has to declare again.
nudge() {
  local id="$1" text="$2" why="$3" again="${4:-}" token
  if [ "$(get_field "$id" '.nudges // 0')" -ge 1 ]; then give_up "$id" "$why"; return; fi
  qset --arg id "$id" --argjson now "$(now)" '(.goals[] | select(.id == $id)) |= (.nudges = 1 | .nudged_at = $now | del(.idle_since))'
  if [ -n "$again" ]; then
    token=$(new_token); set_field "$id" token "\"$token\"" || return 1
    text=$(build_prompt "$id" "$token" "$text")
  fi
  log "NUDGE $id: $why"
  deliver "$id" "$text" || true
}

check_field() { get_field "$1" "duty.checks[$2] | if type == \"string\" then {run: .} else . end | $3"; }
add_warning() {
  qset --arg id "$1" --arg c "$2" --arg t "$3" --argjson now "$(now)" \
    "$JQ_DEFS"'(.goals[] | select(.id == $id)) |= (duty.name as $s
      | .warnings = ((.warnings // []) | map(select(.step != $s or .check != $c))) + [{step: $s, check: $c, text: $t, at: $now}])'
  log "WARN $1: going on although the check $2 fails: $(head -1 <<<"$3")"
}

# A message on one line, short enough for a notification and for list. The full one is in extension-logs/.
brief() { tr '\n' ' ' <<<"$1" | cut -c1-300; }

# Run the checks of the current step in order. Succeeds if all pass. Otherwise it has already done
# what follows from the answer. Each check can send the worker back once per attempt at the step.
run_checks() {
  local id="$1" i=0 n name msg rc token
  n=$(get_field "$id" 'duty.checks | length')
  while [ "$i" -lt "$n" ]; do
    name=$(check_field "$id" "$i" .run)
    msg=$(run_extension "$id" "$name"); rc=$?
    if [ "$rc" -eq 10 ] && [ "$(get_field "$id" ".check_state[\"$name\"].sent == true")" = true ]; then
      [ "$(check_field "$id" "$i" '.on_fail // "park"')" = warn ] || { give_up "$id" "the check $name still fails: $(brief "$msg")" check; return 1; }
      add_warning "$id" "$name" "$msg"; rc=0
    fi
    case "$rc" in
      0)
        # Only answers put off in a row count.
        [ "$(get_field "$id" ".check_state[\"$name\"].waits // 0")" -eq 0 ] \
          || qset --arg id "$id" --arg n "$name" 'del(.goals[] | select(.id == $id) | .check_state[$n].waits)'
        i=$((i + 1)); continue ;;
      10)
        # A new token, because the declaration that was just checked is still on the screen.
        token=$(new_token)
        qset --arg id "$id" --arg t "$token" --arg n "$name" '(.goals[] | select(.id == $id))
          |= (.token = $t | .nudges = 0 | .check_state[$n] = {sent: true} | del(.idle_since, .nudged_at, .command_wait))' || return 1
        log "CHECK $id: $name asks for a fix: $(head -1 <<<"$msg")"
        deliver "$id" "$(build_prompt "$id" "$token" "You declared completion, but a check found something to fix. Fix it, then declare completion again.

$msg")" && set_field "$id" started_at "$(now)"
        return 1 ;;
      20) give_up "$id" "the check $name needs a person: $(brief "$msg")" check; return 1 ;;
      30)
        qset --arg id "$id" --arg n "$name" '(.goals[] | select(.id == $id)).check_state[$n].waits += 1' || return 1
        n=$(get_field "$id" ".check_state[\"$name\"].waits")
        [ "$n" -gt 1 ] || log "CHECK $id: $name cannot tell yet: $(head -1 <<<"$msg")"
        [ "$n" -lt "$CHECK_WAITS_MAX" ] || give_up "$id" "the check $name could not answer ${n} times: $(brief "$msg")" check
        return 1 ;;
      *) give_up "$id" "cannot use the check $name: $(brief "$msg")" check; return 1 ;;
    esac
  done
  return 0
}

# The same checks for a person who wants to accept a goal. Nothing is sent to the worker.
checks_pass() {
  local id="$1" i=0 n name msg rc
  n=$(get_field "$id" 'duty.checks | length')
  while [ "$i" -lt "$n" ]; do
    name=$(check_field "$id" "$i" .run)
    msg=$(run_extension "$id" "$name"); rc=$?
    if [ "$rc" -eq 10 ] && [ "$(check_field "$id" "$i" '.on_fail // "park"')" = warn ]; then add_warning "$id" "$name" "$msg"
    elif [ "$rc" -ne 0 ]; then printf '%s: %s' "$name" "$msg"; return 1; fi
    i=$((i + 1))
  done
}

# Check whether a parked goal meets the completion conditions of its current step.
# Succeeds if it does. Otherwise prints the reason and fails. The conditions are the same as for a
# running goal: a declaration with the current token, the artifacts, and the commits.
park_ready() {
  local id="$1" st token out dline hline miss
  token=$(get_field "$id" '.token // empty')
  if [ -z "$token" ] || [ "$(get_field "$id" '.prompted_step == step_idx')" != true ]; then
    echo "the worker has not been given this step"; return 1
  fi
  st=$(term_state "$id"); [ -n "$st" ] || { echo "the worker is gone ($(agent_name "$id"))"; return 1; }
  # A busy worker is still writing, and may yet ask for a decision after its declaration.
  [ "${st%% *}" != "working" ] || settled "$id" || { echo "the worker is busy"; return 1; }
  out=$(term_read "$id")
  dline=$(last_line "$out" "$DONE_MARK: $id $token")
  hline=$(last_line "$out" "$HUMAN_MARK: $token")
  [ "$dline" -gt 0 ] || { echo "there is no declaration of completion"; return 1; }
  [ "$dline" -gt "$hline" ] || { echo "the worker asked for a human decision after declaring completion"; return 1; }
  ! agent_running "$id" || { echo "an agent of the worker is still running"; return 1; }
  miss=$(unmet_conditions "$id")
  [ -z "$miss" ] || { tr '\n' ' ' <<<"$miss"; return 1; }
}

# A parked goal belongs to a person, and the orchestrator sends it nothing. It keeps watching, though:
# when the worker meets the conditions after all, that is recorded and announced. A person decides
# whether it counts.
watch_parked() {
  local id="$1" was ready=0
  # The declaration of a goal parked by a check is in order, so there is nothing new to announce.
  [ "$(get_field "$id" '.parked_by // empty')" != check ] || return 0
  was=$(get_field "$id" '.done_ready_at // 0')
  park_ready "$id" >/dev/null && ready=1
  if [ "$ready" = 1 ] && [ "$was" -eq 0 ]; then
    # Do not write if a person acted on the goal in the meantime
    qset --arg id "$id" --argjson now "$(now)" '(.goals[] | select(.id == $id and .status == "park")).done_ready_at = $now' || return 1
    [ "$(get_field "$id" '.done_ready_at // 0')" -ne 0 ] || return 0
    log "READY $id: completion conditions met after parking (waiting for a person)"
    notify_human "pefleet: $id is parked, but now meets its completion conditions" "Check it, then accept (to move on) or done. Parked because: $(get_field "$id" '.park_reason // "-"')"
  elif [ "$ready" = 0 ] && [ "$was" -ne 0 ]; then
    qset --arg id "$id" '(.goals[] | select(.id == $id and .status == "park")) |= del(.done_ready_at)'
    log "INFO $id: completion conditions no longer met"
  fi
}

# The current commit of the goal's branch (empty if the goal has none). The worktree may be on another one.
head_commit() {
  local repo; repo=$(get_field "$1" '.repo // .worktree // empty')
  [ -z "$repo" ] || git -C "$repo" rev-parse -q --verify "refs/heads/$(get_field "$1" .branch)" 2>/dev/null
}

announce_gate() {
  log "GATE $1: waiting for a person at $(get_field "$1" step_label)"
  notify_human "pefleet: $1 is waiting at a gate" "$(get_field "$1" 'step_label + (if cur_step.note then "  " + cur_step.note else "" end) + (if warned != "" then "  (" + warned + ")" else "" end)')"
}

# Follow up on the result of advance. If the goal moves on to a work step, give it that step now.
after_advance() {
  local id="$1"
  unguard
  case "$(get_field "$id" .status)" in
    "done") log "DONE $id" ;;
    gate) announce_gate "$id" ;;
    launching) launch_guarded "$id" ;;
    waiting) log "WAIT $id: step $(get_field "$id" step_label) waits for its resources ($(q -r --arg id "$id" --argjson ph "$(ph)" "$JQ_DEFS . as \$q | .goals[] | select(.id == \$id) | waiting_on(\$q; \$ph) | join(\",\")"))" ;;
  esac
}

# The worker has met everything its current request demands.
complete() {
  local id="$1"
  if [ "$(get_field "$id" '.errand != null')" = true ]; then
    # The goal stays at its gate, now with the commit that contains the fix.
    qset --arg id "$id" --argjson now "$(now)" --arg sha "$(head_commit "$id")" \
      "$JQ_DEFS"'(.goals[] | select(.id == $id)) |= end_errand("done"; null; $now) | mark_reached($id; $sha; $now)' \
      && log "ERRAND $id: done"
    return
  fi
  qset --arg id "$id" --argjson ph "$(ph)" --argjson now "$(now)" --arg sha "$(head_commit "$id")" \
    "$JQ_DEFS advance(\$id; \$ph; \$now) | mark_reached(\$id; \$sha; \$now)"
  after_advance "$id"
}

reap_goal() {
  local id="$1" ast token out dline hline miss started limit idle_since reason quiet tr tools
  guard "$id" round
  # A person may have decided since the round picked this goal.
  [ "$(get_field "$id" '.status == "running" or .errand.sent_at != null')" = true ] || return 0
  ast=$(term_state "$id"); ast="${ast%% *}"
  [ -n "$ast" ] || { give_up "$id" "the worker is gone ($(agent_name "$id"))"; return; }
  token=$(get_field "$id" .token)

  # Look at the evidence first. After finishing and declaring, an agent can end up blocked by a dialog
  # that has nothing to do with the work (observed). Evidence outranks the status.
  if [ "$ast" != "working" ] || settled "$id"; then
    out=$(term_read "$id")
    dline=$(last_line "$out" "$DONE_MARK: $id $token")
    hline=$(last_line "$out" "$HUMAN_MARK: $token")
    if [ "$hline" -gt "$dline" ]; then
      # If both are there, the later one is what the worker finally meant
      reason=$(sed -n "${hline}p" <<<"$out" | sed "s/.*$HUMAN_MARK: $token *//" | cut -c1-200)
      give_up "$id" "needs a human decision: $reason"; return
    fi
    if [ "$dline" -gt 0 ] && ! agent_running "$id"; then
      miss=$(unmet_conditions "$id")
      if [ -z "$miss" ]; then
        run_checks "$id" || return 0
        complete "$id"; return
      fi
      nudge "$id" "You declared completion, but these conditions are not met. Fix them, then declare completion again:
$miss" "declared completion without meeting the conditions: $(tr '\n' ' ' <<<"$miss")" again
      return
    fi
  fi

  # Never answer an approval or a question: code cannot decide whether answering is safe.
  [ "$ast" = "blocked" ] && { give_up "$id" "the agent is waiting for an approval or an answer"; return; }

  started=$(get_field "$id" '.started_at // 0')
  limit=$(( $(get_field "$id" "duty.timeout_min // $PEFLEET_TIMEOUT_MIN") * 60 ))
  if [ $(( $(now) - started )) -gt "$limit" ]; then
    give_up "$id" "timed out ($((limit / 60)) min, agent status: ${ast})"; return
  fi

  # Stall detection. Silence is measured from the last timestamp in the transcript.
  #   idle again without a declaration          -> a stall after PEFLEET_IDLE_GRACE_SECS
  #   still looks busy, but nothing is recorded -> a stall after PEFLEET_STALL_SECS
  # Either one gets a single nudge, then park. A blocked agent (approval, question) has already been
  # parked above, so it never gets a nudge.
  if quiet=$(quiet_secs "$id"); then
    tr="${quiet#* }"; quiet="${quiet%% *}"
    if [ "$(get_field "$id" '.transcript // empty')" != "$tr" ] || [ "$(get_field "$id" '.transcript_token // empty')" != "$token" ]; then
      qset --arg id "$id" --arg f "$tr" --arg t "$token" \
        '(.goals[] | select(.id == $id)) |= (.transcript = $f | .transcript_token = $t | del(.idle_since))'
    fi
    case "$ast" in
      idle|"done")
        [ "$quiet" -gt "$PEFLEET_IDLE_GRACE_SECS" ] || return 0
        if excused_by_command "$id" "$tr" "$quiet"; then return 0; fi
        nudge "$id" "$STALL_IDLE_TEXT" "stalled: idle without a declaration, and the transcript has been silent for $(fmt_secs "$quiet")" ;;
      working)
        if [ "$PEFLEET_STALL_SECS" -le 0 ] || [ "$quiet" -le "$PEFLEET_STALL_SECS" ]; then
          [ "$(get_field "$id" '.command_wait // empty')" = "" ] || qset --arg id "$id" '(.goals[] | select(.id == $id)) |= del(.command_wait)'
          return 0
        fi
        if excused_by_command "$id" "$tr" "$quiet"; then return 0; fi
        tools=$(get_field "$id" '.command_wait // empty')
        if [ -n "$tools" ]; then
          nudge "$id" "$STALL_WORKING_TEXT" "stalled: waiting for a command (${tools}) for $(fmt_secs "$quiet")"
        else
          nudge "$id" "$STALL_WORKING_TEXT" "stalled: looks busy, but the transcript has been silent for $(fmt_secs "$quiet")"
        fi ;;
    esac
    return 0
  fi

  # A simpler check for when there is no transcript: track since when the worker has been idle without
  # a declaration. It cannot catch a worker that looks busy but is stuck. The timeout covers that.
  if [ "$ast" = "idle" ] || [ "$ast" = "done" ]; then
    idle_since=$(get_field "$id" '.idle_since // 0')
    if [ "$idle_since" -eq 0 ]; then
      set_field "$id" idle_since "$(now)"
    elif [ $(( $(now) - idle_since )) -gt "$PEFLEET_IDLE_GRACE_SECS" ]; then
      nudge "$id" "$STALL_IDLE_TEXT" "stalled: still idle without a declaration (no transcript)"
    fi
  elif [ "$(get_field "$id" '.idle_since // 0')" -ne 0 ]; then
    qset --arg id "$id" '(.goals[] | select(.id == $id)) |= del(.idle_since)'
  fi
}

# --- Watching goals that wait -------------------------------------------------------
# While a goal is stopped at a gate with watch, or done and not cleaned after it, its watchers run every
# PEFLEET_WATCH_SECS. A watcher is an extension, and uses the same exit codes:
#   10  the worker has something to fix. The first line of the output is a key, the rest the request
#   30  look again at the next interval, however often
# 20 and a broken watcher go to a person, once. The worker gets its request as an errand, which is
# decided like a step (reap_goal) but leaves the goal where it is.

# Can the worker take a request now? One that only looks busy can.
worker_free() {
  local st; st=$(term_state "$1")
  case "${st%% *}" in ""|blocked) return 1 ;; working) settled "$1" || return 1 ;; esac
  ! agent_running "$1"
}

# Tell a person about the answer of a watcher, but only once for each kind of trouble until the watcher
# finds nothing wrong. The time is recorded before the notification: a crash may lose it, not repeat it.
# $3: the kind (person or broken), $4: the message
tell_once() {
  local id="$1" name="$2" kind="$3" text; text=$(brief "$4")
  if goal_if "$id" '(.watching[$w].told // []) | index($k) == null' --arg w "$name" --arg k "$kind" --arg t "$text" \
      '.watching[$w] |= {note: $t, told: ((.told // []) + [$k])}'; then
    log "WATCH $id: $name: $text"
    notify_human "pefleet: $id needs a person" "$name: $text"
  else
    goal_if "$id" '.watching[$w].note != $t' --arg w "$name" --arg t "$text" '.watching[$w].note = $t' || true
  fi
}

# The watcher reports something for which the worker has already had an errand.
tell_repeat() {
  local id="$1" name="$2" key="$3" text; text="an errand did not fix this: $(brief "$4")"
  # The reason why an errand failed says more, so it stays in the list.
  goal_if "$id" '.watching[$w].note == null' --arg w "$name" --arg t "$text" '.watching[$w].note = $t' || true
  goal_if "$id" 'any(.errands[]; .key == $k and .told != true)' --arg k "$key" \
    '.errands |= map(if .key == $k then .told = true else . end)' || return 0
  log "WATCH $id: $name asks again for $key"
  notify_human "pefleet: $id needs a person" "$name: $text"
}

# The goal's own prompt is left out. An errand never goes to a new worker, so the worker knows it, unless
# it was taken over and has not had a step yet.
# On failure print the reason and return 1.
errand_body() {
  local id="$1" name="$2" text="$3"
  printf '%s\n' "This is an errand, not a step of the goal. $(get_field "$id" 'if .status == "done" then "The goal is done, but its result is still being watched." else "The goal waits for a person at the gate " + cur_step.name + "." end') Meanwhile $name found something to fix. Fix only this, on top of your earlier work, and then stop. Do not go on to other steps."
  if [ "$(get_field "$id" '.attempts == null')" = true ]; then
    printf '\n%s\n' "For context, this is the goal. Do not start on it:"
    get_field "$id" .prompt | awk '{ print "> " $0 }'
  fi
  printf '\n%s\n' "--- What $name found ---"
  awk '{ print "> " $0 }' <<<"$text"
  rules_text "$id" "$(get_field "$id" duty.name)"
}

# Send the worker an errand. Fails if it could not start, so that the next watcher can have its turn.
# $5: true if an errand has had to wait before
start_errand() {
  local id="$1" name="$2" key="$3" text="$4" waited="$5" body token
  body=$(errand_body "$id" "$name" "$text") || { tell_once "$id" "$name" broken "cannot build the request: $(tail -1 <<<"$body")"; return 1; }
  token=$(new_token)
  # The watcher may have taken a while, so ask again whether the worker is free.
  if ! worker_free "$id" || ! goal_if "$id" '.errand == null and watchers != [] and (key_seen($k) | not) and errand_blockers($q; $ph; $max) == []' \
      --arg k "$key" --arg w "$name" --arg x "$text" --arg t "$token" --argjson ph "$(ph)" --argjson max "$PEFLEET_MAX_ERRANDS" --argjson now "$(now)" --argjson pid "$$" \
      'open_errand({watcher: $w, key: $k, text: $x, at: $now, sender: $pid}; $t)'; then
    goal_if "$id" '.errand == null' '.errand_wait = true' || true
    [ "$waited" = true ] || log "WAIT $id: an errand from $name has to wait"
    return 1
  fi
  log "ERRAND $id: from $name ($key): $(grep -m 1 '[^[:space:]]' <<<"$text")"
  deliver "$id" "$(build_prompt "$id" "$token" "$body")" || return 0
  qset --arg id "$id" --argjson now "$(now)" '(.goals[] | select(.id == $id)) |= (.errand.sent_at = $now | .started_at = $now)' || exit 1
}

watch_goal() {
  local id="$1" name msg rc key text waited
  guard "$id" round
  worker_free "$id" || return 0
  waited=$(get_field "$id" '.errand_wait == true')
  # Of two processes, only one gets to look.
  goal_if "$id" 'look_due($q; $ph; $max; $now; $secs)' --argjson ph "$(ph)" --argjson max "$PEFLEET_MAX_ERRANDS" \
    --argjson now "$(now)" --argjson secs "$PEFLEET_WATCH_SECS" '.watched_at = $now | del(.errand_wait)' || return 0
  for name in $(get_field "$id" 'watchers[]'); do
    msg=$(run_extension "$id" "$name"); rc=$?
    still_guarded || overtaken
    case "$rc" in
      0) goal_if "$id" '.watching[$w] != null' --arg w "$name" 'del(.watching[$w])' || true ;;
      10)
        key=$(sed -n '1{s/^[[:space:]]*//;s/[[:space:]]*$//;p;}' <<<"$msg"); text=$(sed 1d <<<"$msg")
        if [ -z "$key" ] || ! grep -q '[^[:space:]]' <<<"$text"; then
          tell_once "$id" "$name" broken "it is broken: it asked for a fix without a key and a request"
        elif [ "$(q --arg id "$id" --arg k "$key" "$JQ_DEFS"'.goals[] | select(.id == $id) | key_seen($k)')" = true ]; then
          tell_repeat "$id" "$name" "$key" "$text"
        elif start_errand "$id" "$name" "$key" "$text" "$waited"; then return 0
        fi ;;
      20) tell_once "$id" "$name" person "$msg" ;;
      30) ;;
      *) tell_once "$id" "$name" broken "$msg" ;;
    esac
  done
  return 0
}

# If the round crashes while it sends an errand, nobody else would ever pick that errand up.
watch_guarded() {
  ( watch_goal "$1" ) && return 0
  log "ERROR $1: watching the goal crashed"
  [ "$(get_field "$1" '.errand != null and .errand.sent_at == null')" != true ] || give_up "$1" "sending the errand crashed"
}

# An errand that is still being sent, as far as the queue knows. If the process that sends it is gone, it
# is never sent again. If the worker shows it, it has arrived, and the rounds carry on with it.
recover_errand() {
  local id="$1" sender
  guard "$id" round
  [ "$(get_field "$id" '.errand != null and .errand.sent_at == null')" = true ] || return 0
  sender=$(get_field "$id" '.errand.sender // empty')
  # Long after any delivery has ended, the PID can only belong to another program.
  if [ -n "$sender" ] && [ "$sender" != "$$" ] && kill -0 "$sender" 2>/dev/null \
    && [ $(( $(now) - $(get_field "$id" .errand.at) )) -le $((2 * PEFLEET_VERIFY_SECS + 300)) ]; then return 0; fi
  if term_read "$id" | grep -F -- "\`$(get_field "$id" .token)\`" >/dev/null || find_transcript "$id" >/dev/null; then
    goal_if "$id" '.errand != null' --argjson now "$(now)" '.errand.sent_at = $now | .started_at = $now' || return 0
    log "INFO $id: carrying on with the errand that was being sent"
  else give_up "$id" "pefleet stopped while it sent the errand (it may or may not have arrived)"; fi
}

# Is there a done goal whose worker can still get an errand?
watching_done_goals() {
  local id
  for id in $(q -r "$JQ_DEFS"'.goals[] | select(.status == "done" and watchers != []) | .id'); do
    [ -z "$(term_state "$id")" ] || return 0
  done
  return 1
}

# --- Gate verdicts from outside --------------------------------------------------
# A review tool or any other program puts its verdict on a gate into PEFLEET_VERDICT_DIR as a JSON file.
# The next round picks it up and applies it with the same write as the approve and reject commands.
# pefleet never calls the tool, and the tool never writes to the queue.
#
#   {"goal": "search", "gate": "design-review", "since": 1795400000,
#    "verdict": "approve" | "reject", "feedback": "...", "to": "design", "source": "example-review"}
#
#   goal, gate, since  which stop the verdict is for. Copy them from the output of the gates command
#   verdict            approve or reject
#   feedback           what to fix (required for reject)
#   to                 the step to go back to on reject (default: the preceding work step)
#   source             the name of whoever decided (for the record)
#
# Write the file under another name first, then mv it to *.json, so that no half-written file is read.
# Applied files move to applied/. The others move to ignored/ along with the reason.

# Is this an approval for the current stop of a goal whose worker is on an errand? It has to wait, because
# the errand may still change what was approved.
verdict_waits() {
  local v
  v=$(jq -c -s 'select(length == 1) | .[0] | objects | select(.verdict == "approve")' "$1" 2>/dev/null); [ -n "$v" ] || return 1
  [ "$(q --argjson v "$v" "$JQ_DEFS"'any(.goals[]; .errand != null and .status == "gate" and .id == $v.goal and cur_step.name == $v.gate and .gate_since == $v.since)')" = true ]
}

# Apply one verdict. Succeeds if it was applied. Otherwise prints the reason and fails.
apply_verdict() {
  local file="$1" name="$2" v why id gate since verdict text to src st idx by at
  # The whole file has to be exactly one JSON object
  v=$(jq -c -s 'if length == 1 and (.[0] | type) == "object" then .[0] else error("not a single object") end' "$file" 2>/dev/null) \
    || { echo "not a single JSON object"; return 1; }
  why=$(jq -r '
    if (.goal | type) != "string" then "goal is missing"
    elif (.gate | type) != "string" then "gate is missing"
    elif (.since | type) != "number" then "since is missing"
    elif (.verdict | IN("approve", "reject") | not) then "verdict is neither approve nor reject"
    elif .verdict == "reject" and ((.feedback | type) != "string" or (.feedback | test("\\S") | not)) then "reject without feedback"
    elif (.to != null and (.to | type) != "string") then "to is not a string"
    elif (.source != null and (.source | type) != "string") then "source is not a string"
    else "" end' <<<"$v")
  [ -z "$why" ] || { echo "$why"; return 1; }
  id=$(jq -r .goal <<<"$v"); gate=$(jq -r .gate <<<"$v"); since=$(jq -r .since <<<"$v")
  verdict=$(jq -r .verdict <<<"$v"); text=$(jq -r '.feedback // ""' <<<"$v")
  to=$(jq -r '.to // ""' <<<"$v"); src=$(jq -r '.source // "unknown"' <<<"$v")

  # These checks only find the right reason. The write below checks again whether the verdict applies.
  st=$(get_field "$id" .status)
  [ -n "$st" ] || { echo "unknown goal: $id"; return 1; }
  [ "$st" = "gate" ] || { echo "$id is not stopped at a gate (status: ${st})"; return 1; }
  [ "$(get_field "$id" cur_step.name)" = "$gate" ] || { echo "$id is stopped at another gate ($(get_field "$id" cur_step.name))"; return 1; }
  [ "$(get_field "$id" '.gate_since // 0')" = "$since" ] || { echo "outdated verdict (not for the current stop of $id)"; return 1; }

  by=$(jq -cn --arg s "$src" --arg f "$name" '{source: $s, via: ("verdict:" + $f)}')
  if [ "$verdict" = "approve" ]; then
    at=$(now)
    qset --arg id "$id" --arg gate "$gate" --argjson since "$since" --argjson ph "$(ph)" --argjson now "$at" --arg sha "$(head_commit "$id")" --argjson by "$by" \
      "$JQ_DEFS"'if at_gate($id; $gate; $since) and (any(.goals[]; .id == $id and .errand != null) | not) then approve($id; $ph; $now; $by) | mark_reached($id; $sha; $now) else . end' \
      || { echo "cannot write the queue"; return 1; }
    # A tool may use one file name for several verdicts, so the name alone does not tell.
    [ "$(get_field "$id" '(.approvals // []) | last | "\(.via) \(.gate) \(.at)"')" = "verdict:$name $gate $at" ] \
      || { echo "$id changed just before the verdict was applied"; return 1; }
    log "VERDICT $id: approved gate ${gate} (by ${src}, ${name})"
    case "$(get_field "$id" .status)" in
      "done") log "DONE $id" ;;
      gate) announce_gate "$id" ;;
    esac
  else
    if [ -n "$to" ]; then
      idx=$(q -r --arg id "$id" --arg to "$to" "$JQ_DEFS"'.goals[] | select(.id == $id) | step_idx as $c | steps_of | to_entries[]
        | select(.value.name == $to and (.value.type // "agent") == "agent" and .key <= $c) | .key')
    else
      idx=$(get_field "$id" 'agent_idxs_before(step_idx) | last // empty')
    fi
    [ -n "$idx" ] || { echo "not a work step at or before the current one: ${to:-(not given)}"; return 1; }
    qset --arg id "$id" --arg gate "$gate" --argjson since "$since" --argjson to "$idx" --arg text "$text" --argjson ph "$(ph)" --argjson now "$(now)" --argjson by "$by" \
      "$JQ_DEFS"'if at_gate($id; $gate; $since) then reject($id; $to; $text; $ph; $now; $by) else . end' \
      || { echo "cannot write the queue"; return 1; }
    [ "$(get_field "$id" '(.feedback // []) | last | .via // empty')" = "verdict:$name" ] \
      || { echo "$id changed just before the verdict was applied"; return 1; }
    log "VERDICT $id: rejected at gate ${gate}, back to step $(get_field "$id" step_label) (by ${src}, ${name})"
  fi
}

# Process all verdicts in the directory. Each file is claimed with mv first, so that a daemon and a
# tick running at the same time do not apply one verdict twice.
apply_verdicts() {
  local dir="$PEFLEET_VERDICT_DIR" f name work why dest stamp
  [ -d "$dir" ] || return 0
  for f in "$dir"/*.json; do
    [ -f "$f" ] || continue
    ! verdict_waits "$f" || continue
    name=$(basename "$f"); work="$dir/.taking.$$.$name"
    mv "$f" "$work" 2>/dev/null || continue
    if why=$(apply_verdict "$work" "$name"); then dest="applied"; else dest="ignored"; fi
    # An errand started after we looked. Put the file back, unless there is a newer one by now.
    if [ "$dest" = ignored ] && verdict_waits "$work" && [ ! -e "$f" ]; then mv "$work" "$f"; continue; fi
    stamp=$(date +%Y%m%d-%H%M%S)
    mkdir -p "$dir/$dest" && mv "$work" "$dir/$dest/$stamp-$name"
    if [ "$dest" = "ignored" ]; then
      printf '%s\n' "$why" > "$dir/ignored/$stamp-$name.reason"
      log "VERDICT ignored: ${name} (${why})"
    fi
  done
}

# Print the goals waiting at a gate, one JSON object per line. Outside programs learn from this what to
# review, and copy goal, gate and since into their verdict.
cmd_gates() {
  need_queue
  q -c "$JQ_DEFS"'.goals[] | select(.status == "gate")
    | {goal: .id, gate: cur_step.name, since: .gate_since, note: (cur_step.note // null), hold: (cur_step.hold == true),
       branch: (.branch // null), worktree: (.worktree // null), commit: (.reached[cur_step.name].commit // null),
       errand: (.errand != null)}'
}

# --- Rounds ---------------------------------------------------------------------
tick() {
  local id ids start
  ( apply_verdicts ) || log "ERROR processing verdicts crashed"
  for id in $(q -r '.goals[] | select(.errand != null and .errand.sent_at == null) | .id'); do
    ( recover_errand "$id" ) || log "ERROR $id: recovering the errand crashed"
  done
  ids=$(q -r '.goals[] | select(.errand.sent_at != null) | .id')
  for id in $ids; do
    ( reap_goal "$id" ) || log "ERROR $id: collecting the result of the errand crashed"
  done
  # Approvals that waited for an errand come before anything that could start another one.
  [ -z "$ids" ] || ( apply_verdicts ) || log "ERROR processing verdicts crashed"
  # One failure must not stop everything, so each goal runs in its own subshell.
  for id in $(q -r '.goals[] | select(.status == "running") | .id'); do
    ( reap_goal "$id" ) || log "ERROR $id: collecting the result crashed"
  done
  for id in $(q -r '.goals[] | select(.status == "park") | .id'); do
    ( watch_parked "$id" ) || log "ERROR $id: watching the parked goal crashed"
  done
  while id=$(claim_next) && [ -n "$id" ]; do
    launch_guarded "$id"
  done
  # Last, because watchers take time, and so that goals get their resources before errands do. When they
  # take long, the rest waits for the next round, so that slow watchers cannot hold up everything else.
  start=$(now)
  for id in $(q -r --argjson ph "$(ph)" --argjson max "$PEFLEET_MAX_ERRANDS" --argjson now "$(now)" --argjson secs "$PEFLEET_WATCH_SECS" \
      "$JQ_DEFS"'. as $q | [.goals[] | select(look_due($q; $ph; $max; $now; $secs))] | sort_by(.watched_at // 0) | .[].id'); do
    [ $(( $(now) - start )) -le "$PEFLEET_TICK_SECS" ] || break
    watch_guarded "$id"
  done
}

cmd_run() {
  need_queue; validate_queue || die "queue.json has problems"
  local pidfile="$PEFLEET_HOME/daemon.pid" id
  if [ -f "$pidfile" ] && kill -0 "$(cat "$pidfile")" 2>/dev/null; then die "already running (PID $(cat "$pidfile"))"; fi
  echo "$$" > "$pidfile"
  # shellcheck disable=SC2064
  trap "rm -f '$pidfile' '${PEFLEET_SNAPSHOT:-}'" EXIT
  trap 'exit 130' INT TERM
  # If the last daemon died during a launch, nobody knows whether the prompt was sent.
  for id in $(q -r '.goals[] | select(.status == "launching") | .id'); do
    park "$id" "the last launch was interrupted (the prompt may or may not have been sent)"
  done
  log "RUN started (up to ${PEFLEET_MAX_PARALLEL} goals, every ${PEFLEET_TICK_SECS}s)"
  local waiting_human=0 busy human summary
  while :; do
    tick
    # With nothing running and nothing to start, there is no more progress without a person. Decide from
    # a single look at the queue: a person may hand a goal back at any moment, and between two looks it
    # would be missing from both.
    read -r busy human summary <<<"$(q -r --argjson ph "$(ph)" "$JQ_DEFS"'
      "\(active + (claimable($ph) | length) + ([.goals[] | select(.errand != null)] | length)) \([.goals[] | select(.status == "gate" or .status == "park")] | length) "
      + ([.goals[].status] | group_by(.) | map("\(.[0])=\(length)") | join(" "))')"
    if [ "$busy" = 0 ]; then
      # A person can hand a gated or parked goal back at any time. Keep going while there are any, so
      # that the next round picks up an approval or a rejection. Log the wait once, when it begins.
      # A done goal with watchers is not finished either until a person cleans it.
      if [ "$PEFLEET_WAIT_HUMAN" != 1 ] || { [ "$human" = 0 ] && ! watching_done_goals; }; then
        log "RUN finished: nothing left to do without a person (${summary})"
        break
      fi
      [ "$waiting_human" = 1 ] || log "RUN waiting: only goals that need a person or are being watched are left (${summary}). Stop with: pefleet.sh stop"
      waiting_human=1
    else
      waiting_human=0
    fi
    # Respond to a termination signal at once, even during the sleep
    sleep "$PEFLEET_TICK_SECS" &
    wait $!
  done
}

cmd_stop() {
  local pidfile="$PEFLEET_HOME/daemon.pid" pid
  pid=$(cat "$pidfile" 2>/dev/null)
  if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
    kill "$pid" && echo "Stopped the daemon (PID ${pid}). Workers and the queue are left as they are"
  else
    echo "No daemon is running"
  fi
}

# --- Queue commands ---------------------------------------------------------------
cmd_init() {
  mkdir -p "$PEFLEET_HOME"
  [ -f "$PEFLEET_QUEUE" ] && die "already exists: $PEFLEET_QUEUE"
  echo '{"version": 1, "goals": []}' | jq . > "$PEFLEET_QUEUE"
  echo "Created $PEFLEET_QUEUE"
}

# Print the steps from a file, or those of a pipeline. On failure print the reason and return 1.
read_steps() {
  local json
  json=$(jq -c . "$1" 2>/dev/null) || { printf 'cannot read the %s: %s' "${2:-step definitions}" "$1"; return 1; }
  printf '%s' "$json"
}
read_pipeline() {
  local file
  case "$1" in *[!a-z0-9-]*|"") printf 'malformed pipeline name: %s' "$1"; return 1 ;; esac
  file=$(find_file pipelines "$1.json") || { printf 'no such pipeline: %s' "$1"; return 1; }
  read_steps "$file" pipeline
}

csv_json() { jq -cn --arg s "$1" '$s | split(",") | map(select(length > 0))'; }

# Print the files that goals refer to and that do not exist. Reads an array of goals.
# This is checked when a goal is added, because otherwise it would come up hours later.
missing_files() {
  local id kind name
  jq -r '.[] | select(.status != "done") | .id as $g | (.steps // [])[]
      | ((.prompt_file // empty | [$g, "prompts", .]),
         ((.watch // [])[] | [$g, "extensions", .]),
         ((.checks // [])[], (.watch_checks // [])[] | [$g, "extensions", (if type == "string" then . else .run end)])) | @tsv' \
    | while IFS="$(printf '\t')" read -r id kind name; do
        find_file "$kind" "$name" >/dev/null || printf '%s: no such file in %s: %s\n' "$id" "$kind" "$name"
      done
}

cmd_check() {
  local out
  need_queue; validate_queue || exit 1
  out=$(q -r --arg p "$PEFLEET_BRANCH_PREFIX" "$JQ_DEFS branch_clashes(\$p) | .[]"; q .goals | missing_files)
  [ -z "$out" ] || die "$out"
  echo "OK"
}

cmd_add() {
  need_queue
  local id="${1:-}" prompt="${2:-}" after="" res="" tmo="null" cwd="$PWD" arts="[]" base="" steps="null" copy="[]" setup="null" backend="" branch="" agent_args=""
  [ -n "$id" ] && [ -n "$prompt" ] || die "usage: add <id> <prompt> [--after a,b@STEP] [--resources r,s] [--timeout-min N] [--cwd DIR] [--base REF] [--branch NAME] [--agent-args ARGS] [--artifact PATH]... [--copy PATH]... [--setup CMD] [--backend herdr|rex] [--steps-file JSON | --pipeline NAME]"
  shift 2
  while [ $# -gt 0 ]; do
    case "$1" in
      --after) after="$2"; shift 2 ;;
      --resources) res="$2"; shift 2 ;;
      --timeout-min) tmo="$2"; shift 2 ;;
      --cwd) cwd="$2"; shift 2 ;;
      --base) base="$2"; shift 2 ;;
      --pipeline)
        [ "$steps" = null ] || die "use either --pipeline or --steps-file"
        steps=$(read_pipeline "$2") || die "$steps"; shift 2 ;;
      --steps-file) [ "$steps" = null ] || die "use either --pipeline or --steps-file"
        steps=$(read_steps "$2") || die "$steps"; shift 2 ;;
      --artifact) arts=$(jq -c --arg a "$2" '. + [$a]' <<<"$arts"); shift 2 ;;
      --copy) copy=$(jq -c --arg a "$2" '. + [$a]' <<<"$copy"); shift 2 ;;
      --setup) setup=$(jq -cn --arg a "$2" '$a'); shift 2 ;;
      --backend) backend="$2"; shift 2 ;;
      --branch) branch="$2"; shift 2 ;;
      --agent-args) agent_args="$2"; shift 2 ;;
      *) die "unknown option: $1" ;;
    esac
  done
  local goal problems
  goal=$(jq -cn --arg id "$id" --arg p "$prompt" --arg cwd "$cwd" --arg base "$base" --arg backend "$backend" --arg branch "$branch" --arg args "$agent_args" --argjson tmo "$tmo" \
    --argjson after "$(csv_json "$after")" --argjson res "$(csv_json "$res")" --argjson arts "$arts" --argjson steps "$steps" --argjson copy "$copy" --argjson setup "$setup" \
    '{id: $id, prompt: $p, cwd: $cwd, after: $after, resources: $res, status: "pending"}
     + (if $tmo != null then {timeout_min: $tmo} else {} end)
     + (if $base != "" then {base: $base} else {} end)
     + (if $backend != "" then {backend: $backend} else {} end)
     + (if $branch != "" then {branch: $branch} else {} end)
     + (if $args != "" then {agent_args: $args} else {} end)
     + (if $steps != null then {steps: $steps} else {} end)
     + (if ($copy | length) > 0 then {copy: $copy} else {} end)
     + (if $setup != null then {setup: $setup} else {} end)
     + (if ($arts | length) > 0 then {done_when: {artifacts: $arts}} else {} end)') || die "cannot parse the arguments"
  # Add and validate under one lock. Nothing is written if there is a problem.
  lock_acquire
  problems=$(q -r --argjson g "$goal" --arg p "$PEFLEET_BRANCH_PREFIX" "$JQ_DEFS .goals += [\$g] | problems + branch_clashes(\$p) | .[]")
  [ -n "$problems" ] || problems=$(jq -cn --argjson g "$goal" '[$g]' | missing_files)
  if [ -n "$problems" ]; then lock_release; printf '%s\n' "$problems" >&2; exit 1; fi
  _qwrite --argjson g "$goal" '.goals += [$g]'
  lock_release
  echo "Added $id"
}

# --- Taking over existing work ----------------------------------------------------
# Put work that was started without pefleet into the queue at a later step, as if pefleet had brought it
# there. Everything is checked before anything changes. The rename of the agent and the write happen
# under the queue lock, the rename first: if the goal were visible before its worker has the name that
# pefleet looks for, a daemon would start a second worker.
cmd_adopt() {
  need_queue
  local id="${1:-}" prompt="${2:-}" res="" tmo=null cwd="$PWD" base="" base_commit="" steps=null copy="[]" setup=null backend="" branch="" agent_args=""
  local at="" given="" target="" parked="" reason="" asked="[]" usage
  usage="usage: adopt <id> <prompt> --pipeline NAME|--steps-file JSON --branch NAME --at STEP [--worktree PATH] [--agent NAME|PANE] [--park REASON] [--base REF] [--base-commit SHA] [--asked WATCHER=KEY]... [--resources r,s] [--timeout-min N] [--cwd DIR] [--agent-args ARGS] [--copy PATH]... [--setup CMD] [--backend herdr|rex]"
  [ -n "$id" ] && [ -n "$prompt" ] || die "$usage"
  shift 2
  while [ $# -gt 0 ]; do
    [ $# -ge 2 ] || die "unknown option, or one without a value: $1"
    case "$1" in
      --pipeline) [ "$steps" = null ] || die "use either --pipeline or --steps-file"; steps=$(read_pipeline "$2") || die "$steps" ;;
      --steps-file) [ "$steps" = null ] || die "use either --pipeline or --steps-file"; steps=$(read_steps "$2") || die "$steps" ;;
      --branch) branch="$2" ;;
      --at) at="$2" ;;
      --worktree) given="$2"; [ -n "$2" ] || die "--worktree is empty" ;;
      --agent) target="$2"; [ -n "$2" ] || die "--agent is empty" ;;
      --park) parked=1; reason="$2" ;;
      --base) base="$2" ;;
      --base-commit) base_commit="$2" ;;
      --asked) asked=$(jq -c --arg a "$2" '. + [$a]' <<<"$asked") ;;
      --resources) res="$2" ;;
      --timeout-min) tmo="$2" ;;
      --cwd) cwd="$2" ;;
      --agent-args) agent_args="$2" ;;
      --copy) copy=$(jq -c --arg a "$2" '. + [$a]' <<<"$copy") ;;
      --setup) setup=$(jq -cn --arg a "$2" '$a') ;;
      --backend) backend="$2" ;;
      *) die "unknown option: $1" ;;
    esac
    shift 2
  done
  [ "$steps" != null ] && [ -n "$branch" ] && [ -n "$at" ] || die "$usage"
  [ "$PEFLEET_WORKTREE" = 1 ] || die "adopt needs worktrees, but PEFLEET_WORKTREE turns them off"
  if [ -n "$target" ]; then
    [ -n "$given" ] || die "--agent needs --worktree, the worktree the agent works in"
    [ "${backend:-$PEFLEET_BACKEND}" = herdr ] || die "only Herdr can hand over an agent. Leave out --agent to start a new worker"
    backend=herdr
  fi

  # The step, and the errands that were tried before
  local idx why
  idx=$(jq -r --arg at "$at" 'if type == "array" then [.[] | .name?] | index([$at]) // empty else empty end' <<<"$steps")
  [ -n "$idx" ] || die "there is no step $at"
  if [ -n "$parked" ]; then
    [ -n "$reason" ] || die "--park needs a reason"
    [ "$(jq -r --argjson i "$idx" '.[$i].type // "agent"' <<<"$steps")" != gate ] || die "$at is a gate, where the goal waits for a person anyway. Leave out --park"
  fi
  # A key can contain "=". Blanks around it do not count, as in the output of a watcher.
  asked=$(jq -c 'map(split("=") | {watcher: .[0], key: (.[1:] | join("=") | sub("^\\s+"; "") | sub("\\s+$"; ""))})' <<<"$asked")
  why=$(jq -r --argjson steps "$steps" '[$steps[] | .watch? // [] | .[]?] as $w | [.[]
    | if .key == "" or (.key | test("\n")) then "--asked needs WATCHER=KEY with a key on one line: \(.watcher)"
      elif .watcher | IN($w[]) | not then "--asked: no gate has the watcher \(.watcher)" else empty end] | .[0] // empty' <<<"$asked")
  [ -z "$why" ] || die "$why"

  # The repository. None of this depends on the queue, and it can take a while.
  local main top prefix wt="" cur place ref meant tip start dir other
  cwd=$(cd "$cwd" 2>/dev/null && pwd) || die "the working directory does not exist"
  top=$(git -C "$cwd" rev-parse --show-toplevel 2>/dev/null) && main=$(main_checkout "$cwd") && [ -n "$main" ] || die "not a git repository: $cwd"
  prefix=$(git -C "$cwd" rev-parse --show-prefix); prefix="${prefix%/}"
  # Compare the whole name: where the file system ignores case, git finds a branch under a wrong spelling too.
  git -C "$main" for-each-ref --format='%(refname)' refs/heads | grep -F -x -- "refs/heads/$branch" >/dev/null \
    || die "there is no local branch $branch (adopt never creates one)"
  place=$(git -C "$main" worktree list --porcelain | awk -v b="branch refs/heads/$branch" '/^worktree / { w = substr($0, 10) } $0 == b { print w; exit }')
  if [ -n "$given" ]; then
    wt=$(git -C "$given" rev-parse --show-toplevel 2>/dev/null)
    git -C "$main" worktree list --porcelain | grep -F -x -- "worktree ${wt:-?}" >/dev/null || die "not a worktree of $main: $given"
    [ "$wt" != "$main" ] || die "the main checkout cannot be the worktree of a goal: $wt"
    cur=$(git -C "$wt" symbolic-ref -q --short HEAD 2>/dev/null)
    [ -n "$cur" ] || die "the worktree is not on any branch (detached HEAD): $wt"
    [ "$cur" = "$branch" ] || [ "$(jq -n --argjson s "$steps" --argjson i "$idx" "$JQ_DEFS"'{steps: $s, step: $i} | may_stray')" = true ] \
      || die "the worktree is on another branch: $wt ($cur)"
    [ -d "$wt/$prefix" ] || die "the working directory does not exist in the worktree: $prefix"
    # The directory has to outlive the worktree.
    if [ "$top" = "$wt" ]; then
      cwd="$main${prefix:+/$prefix}"
      [ "$(git -C "$cwd" rev-parse --is-inside-work-tree 2>/dev/null)" = true ] || die "there is no ${prefix:-working tree} in the main checkout. Say with --cwd where a new worker would start"
    fi
  else
    cur=$(worktree_root "$main"); cur="$(cd "$cur" 2>/dev/null && pwd -P || printf '%s' "$cur")/$id"
    if [ ! -e "$cur" ] && git -C "$main" worktree list --porcelain | grep -F -x -- "worktree $cur" >/dev/null; then
      die "the worktree $cur is gone, but git still lists it. Run git worktree prune first"
    fi
    [ ! -e "$cur" ] && [ ! -L "$cur" ] || [ "$cur" -ef "$place" ] || die "something is in the place of the worktree: $cur"
  fi
  if [ -n "$place" ] && [ "$place" != "$wt" ]; then
    if [ "$place" = "$main" ]; then die "the main checkout is on the branch $branch. Switch it to another one first: $main"
    elif [ ! -d "$place" ]; then die "the worktree of the branch $branch is gone: $place. Run git worktree prune first"
    else die "the branch $branch is checked out in $place. Use --worktree to take that over too"; fi
  fi
  # During a rebase, git does not list the branch, but does not let anybody else check it out either.
  dir=$(cd "$main" && cd "$(git rev-parse --git-common-dir)" && pwd)
  other=$(cat "$dir"/rebase-*/head-name "$dir"/worktrees/*/rebase-*/head-name 2>/dev/null)
  if grep -F -x -- "refs/heads/$branch" <<<"$other" >/dev/null; then
    die "the branch $branch is in the middle of a rebase. Finish that first"
  fi
  # Look at the base from the main checkout. In the worktree of the goal, HEAD would be the goal itself.
  ref="${base:-$PEFLEET_BASE}"; meant=$(target_from "$main" "$ref")
  [ -n "$meant" ] && [ "$meant" != "$branch" ] || die "cannot tell which branch the work is meant for (from $ref). Name one with --base"
  tip=$(git -C "$main" rev-parse -q --verify "refs/heads/$branch^{commit}") || die "cannot read the branch $branch"
  if [ -n "$base_commit" ]; then
    start=$(git -C "$main" rev-parse -q --verify "$base_commit^{commit}" 2>/dev/null) || die "no such commit: $base_commit"
    git -C "$main" merge-base --is-ancestor "$start" "$tip" || die "the base commit is not an ancestor of $branch: $base_commit"
  else
    start=$(git -C "$main" merge-base "$tip" "$ref" 2>/dev/null) || die "$branch and $ref have no commit in common. Name the start with --base-commit"
  fi

  local goal problems agent="" pane="" old="" name
  name=$(agent_name "$id")
  goal=$(jq -cn --arg id "$id" --arg p "$prompt" --arg cwd "$cwd" --arg base "$base" --arg backend "$backend" --arg branch "$branch" --arg args "$agent_args" \
    --argjson tmo "$tmo" --argjson res "$(csv_json "$res")" --argjson steps "$steps" --argjson copy "$copy" --argjson setup "$setup" \
    --arg repo "$main" --arg wt "$wt" --arg workdir "${wt:+$wt${prefix:+/$prefix}}" --arg start "$start" --arg ref "$ref" --arg meant "$meant" \
    --argjson at "$idx" --arg sha "$tip" --arg reason "$reason" --argjson asked "$asked" --argjson now "$(now)" "$JQ_DEFS"'
    {id: $id, prompt: $p, cwd: $cwd, after: [], resources: $res, steps: $steps, branch: $branch, repo: $repo,
       base_commit: $start, base_ref: $ref, target: $meant, adopted: {at: $now}}
     + (if $tmo != null then {timeout_min: $tmo} else {} end)
     + (if $base != "" then {base: $base} else {} end)
     + (if $backend != "" then {backend: $backend} else {} end)
     + (if $args != "" then {agent_args: $args} else {} end)
     + (if $copy != [] then {copy: $copy} else {} end)
     + (if $setup != null then {setup: $setup} else {} end)
     + (if $wt != "" then {worktree: $wt, workdir: $workdir} else {} end)
     | (if $wt != "" then .adopted.worktree = $wt else . end) | adopted($at; $sha; $reason; $asked; $now)') || die "cannot parse the arguments"

  lock_acquire
  problems=$(q -r --argjson g "$goal" "$JQ_DEFS .goals += [\$g] | problems | .[]") || refuse "cannot read queue.json"
  [ -n "$problems" ] || problems=$(jq -cn --argjson g "$goal" '[$g]' | missing_files)
  [ -z "$problems" ] || refuse "$problems"
  # A done goal counts here, because clean would remove the worktree.
  other=$(q -r --arg wt "$wt" '[.goals[] | select(.worktree != null and .worktree == $wt) | .id] | .[0] // empty')
  [ -z "$other" ] || refuse "the goal $other uses this worktree: $wt"
  # A goal that has not started would find the worktree at its own place, and use it.
  other=$(basename "${wt:-/}")
  if [ "$(get_field "$other" '.status != "done" and .worktree == null')" = true ] \
    && [ "$(worktree_root "$(main_checkout "$(get_field "$other" '.cwd // "."')")")/$other" -ef "$wt" ]; then
    refuse "the goal $other will use this worktree: $wt"
  fi
  for other in $(q -r --arg b "$branch" --arg p "$PEFLEET_BRANCH_PREFIX" '.goals[] | select(.status != "done" and (.branch // ($p + .id)) == $b) | .id'); do
    [ "$(main_checkout "$(get_field "$other" '.repo // .cwd // "."')")" != "$main" ] || refuse "the goal $other uses the branch $branch"
  done
  other=$(q -r --argjson g "$goal" --argjson ph "$(ph)" "$JQ_DEFS"'held_except($g.id; $ph) as $h | $g | holds($ph) | map(select(IN($h[]))) | join(", ")')
  [ -z "$other" ] || refuse "another goal holds resources that $id would hold from now on: $other"

  if [ -n "$target" ]; then
    if ! agent=$(herdr_agent "$target"); then
      ! herdr_agent "$name" >/dev/null || agent="$agent. There is one named $name. If that is the one you mean, use --agent $name"
      refuse "cannot find the agent $target: $agent"
    fi
    pane=$(jq -r '.pane_id // empty' <<<"$agent"); old=$(jq -r '.name // empty' <<<"$agent")
    [ -n "$pane" ] || refuse "Herdr does not say in which pane the agent $target is"
    [ "$(q --arg n "$old" 'any(.goals[]; "pf-" + .id == $n)')" != true ] || refuse "the agent $target is the worker of the goal ${old#pf-}"
    case "$(jq -r .agent_status <<<"$agent")" in
      idle|"done") ;;
      *) refuse "the agent $target is not free (status: $(jq -r .agent_status <<<"$agent")). Wait until it is idle" ;;
    esac
    dir=$(jq -r '.foreground_cwd // .cwd // empty' <<<"$agent")
    [ -n "$dir" ] && [ "$(git -C "$dir" rev-parse --show-toplevel 2>/dev/null)" = "$wt" ] || refuse "the agent $target does not work in the worktree, but in ${dir:-an unknown directory}"
  fi
  # A worker that is there already would get the next step, whoever started it.
  if [ "${backend:-$PEFLEET_BACKEND}" = herdr ] && other=$(herdr_agent "$name") && [ "$(jq -r .pane_id <<<"$other")" != "$pane" ]; then
    refuse "there is an agent named $name already$([ -n "$target" ] || printf ' (take it over with --agent %s, or rename it)' "$name")"
  fi

  # From here on, a signal must not leave the agent renamed without a goal. It is taken, but does nothing.
  trap : HUP INT TERM
  if [ -n "$target" ]; then
    if [ "$old" = "$name" ]; then old=""
    elif ! why=$(herdr_rename "$pane" "$name"); then
      # A missing answer does not mean that nothing happened.
      other=$(herdr_agent "$pane") || refuse "cannot rename the agent $target: $why. It is unknown whether the agent in the pane $pane is called $name now. The goal is not in the queue. To give the agent its name back: herdr agent rename $pane ${old:---clear}"
      [ "$(jq -r '.name // empty' <<<"$other")" = "$name" ] || refuse "cannot rename the agent $target: $why"
    fi
    goal=$(jq -c --arg pane "$pane" --arg old "$old" --arg name "$name" --arg dir "$dir" \
      '. + {agent: $name, pane: $pane, workdir: $dir} | .adopted.agent = {name: (if $old == "" then null else $old end), pane: $pane}' <<<"$goal")
  fi
  if ! _qwrite --argjson g "$goal" '.goals += [$g]'; then
    if [ -n "$target" ] && [ "$(jq -r '.name // empty' <<<"$agent")" != "$name" ] && ! why=$(herdr_rename "$pane" "$old"); then
      refuse "cannot write the queue, and cannot give the agent its name back ($why). The goal is not in the queue, but the agent in the pane $pane is still called $name. ${old:+Its name was $old. }Run: herdr agent rename $pane ${old:---clear}"
    fi
    refuse "cannot write the queue, so nothing was changed"
  fi
  lock_release
  trap - HUP INT TERM

  why=$(jq -r "$JQ_DEFS"'"\(step_label) (\(.status))"' <<<"$goal")
  log "ADOPT $id: at $why, branch $branch${target:+, agent ${old:-$pane} is now $name}"
  echo "Adopted $id at $why"
  echo "  branch    $branch at ${tip:0:12}, from ${start:0:12}, meant for $meant"
  [ -z "$wt" ] || echo "  worktree  $wt$([ -z "$(git -C "$wt" status --porcelain 2>/dev/null)" ] || printf ' (has uncommitted changes)')"
  [ -z "$target" ] || echo "  agent     ${old:-$pane} is now $name"
  echo "To go back: pefleet.sh rm $id${target:+, then: herdr agent rename $name ${old:---clear}}"
}
# Give up while holding the queue lock
refuse() { lock_release; die "$@"; }

cmd_list() {
  need_queue
  # QUIET: for running goals, the time since the last timestamp in the transcript, or ? without one.
  # Rounds set and clear the mark for waiting on a command. A mark older than the last record is not shown.
  # An idle worker that waits for a background command gets its mark earlier than a busy one.
  local id quiet qmap="{}" limit gone="[]"
  for id in $(q -r '.goals[] | select(.status == "running" or .errand != null) | .id'); do
    if quiet=$(quiet_secs "$id"); then
      quiet="${quiet%% *}"
      limit="$PEFLEET_STALL_SECS"
      case "$(get_field "$id" '.command_wait // empty')" in *"in the background") limit="$PEFLEET_IDLE_GRACE_SECS" ;; esac
      if [ "$quiet" -gt "$limit" ]; then quiet="$(fmt_secs "$quiet") *"; else quiet=$(fmt_secs "$quiet"); fi
    else quiet="?"; fi
    qmap=$(jq -c --arg id "$id" --arg v "$quiet" '.[$id] = $v' <<<"$qmap")
  done
  for id in $(q -r "$JQ_DEFS"'.goals[] | select(watchers != [] and .errand == null) | .id'); do
    [ -n "$(term_state "$id")" ] || gone=$(jq -c --arg id "$id" '. + [$id]' <<<"$gone")
  done
  q -r --argjson ph "$(ph)" --argjson quiet "$qmap" --argjson gone "$gone" --argjson max "$PEFLEET_MAX_ERRANDS" "$JQ_DEFS"'
    def watch_notes($q): .id as $id | if watchers == [] then empty else
      (.errand // empty | "working on an errand from \(.watcher): \(.text | split("\n") | map(select(test("\\S"))) | .[0] | .[:100])"),
      (select(.errand_wait == true) | errand_blockers($q; $ph; $max) | select(. != []) | "an errand waits for " + join(",")),
      ((.watching // {}) | to_entries[] | "\(.key): \(.value.note)"),
      (select(IN($gone[]; $id)) | "not watched, because its worker is gone") end;
    . as $q | (["ID", "STATUS", "STEP", "QUIET", "WAITING-ON", "NOTE"] | @tsv),
    (.goals[] | ($quiet[.id] // "-") as $qt | [ .id, .status, step_label, ($qt | sub(" \\*$"; "")),
        (if .status == "pending" or .status == "waiting"
         then (waiting_on($q; $ph) | join(",") | if . == "" then "(ready)" else . end) else "-" end),
        ((if .status == "park" and .done_ready_at != null and .park_reason != null
          then "meets its completion conditions (check, then accept or done). Parked because: " + .park_reason else null end)
         // .park_reason
         // (if .status == "gate" then "waiting for review" + (if cur_step.hold == true then " (holding resources)" else "" end)
                                       + (if cur_step.note then ": " + cur_step.note else "" end)
                                       + (if warned != "" then " (" + warned + ")" else "" end)
                                       + ([watch_notes($q)] | map("; " + .) | join("")) else null end)
         // (if .status == "waiting" and (pending_feedback | length) > 0 then "has feedback to address" else null end)
         // (if .status == "running" and .command_wait != null and ($qt | endswith("*")) then "waiting for a command (" + .command_wait + ")" else null end)
         // (if .status == "done" then [(warned | select(. != "")), watch_notes($q)] | if . == [] then null else join("; ") end else null end)
         // "-") ] | @tsv)' | column -t -s "$(printf '\t')"
}

cmd_rm() {
  need_queue; local id="${1:?usage: rm <id>}"
  guard "$id" person
  case "$(get_field "$id" .status)" in
    "") die "no such goal: $id" ;;
    launching|running) die "$id is running. Stop it first (done or reset)" ;;
  esac
  [ "$(get_field "$id" '.errand != null')" != true ] || die "the worker of $id is on an errand. Cancel it first (reject, done or reset)"
  local wt note; wt=$(get_field "$id" '.worktree // empty'); note=$(adopted_note "$id")
  qset --arg id "$id" 'del(.goals[] | select(.id == $id))' || die "cannot write the queue"
  rm -rf "${PEFLEET_HOME:?}/goals/$id"
  echo "Removed $id"
  [ -z "$wt" ] || echo "The worktree and its branch are kept: $wt"
  [ -z "$note" ] || echo "$note"
}
# What a person has to know about an agent that was taken over: pefleet did not open its terminal, so it
# does not close it. A goal with a workspace has another worker by now, one that pefleet started.
adopted_note() {
  [ "$(get_field "$1" '.adopted.agent != null and .workspace == null')" = true ] && [ -n "$(term_state "$1")" ] || return 0
  get_field "$1" '"The agent pf-\(.id) was taken over, so it keeps running. "
    + (if .adopted.agent.name then "To give it its old name back: herdr agent rename pf-\(.id) \(.adopted.agent.name)"
       else "To take its name away: herdr agent rename pf-\(.id) --clear" end)'
}

# Remove the worktrees of finished goals. Branches stay, and so do the results on them.
# git does the removal, without --force: it refuses if there are uncommitted changes or untracked files.
cmd_clean() {
  need_queue
  local ids id wt repo ws out note rc=0
  if [ $# -gt 0 ]; then ids="$*"; else ids=$(q -r '.goals[] | select(.status == "done" and .worktree != null) | .id'); fi
  for id in $ids; do
    [ "$(get_field "$id" .status)" = "done" ] || { echo "$id: kept, because it is not done" >&2; rc=1; continue; }
    wt=$(get_field "$id" '.worktree // empty'); [ -n "$wt" ] || { echo "$id: has no worktree"; continue; }
    repo=$(get_field "$id" .repo); ws=$(get_field "$id" '.workspace // empty')
    # Without .workdir the goal is no longer watched, so no errand can start while the worktree goes away.
    goal_if "$id" '.status == "done" and .errand == null' '(if .workdir then .cleaning = .workdir else . end) | del(.workdir)' \
      || { echo "$id: kept, because its worker is on an errand (done cancels it)" >&2; rc=1; continue; }
    note=$(adopted_note "$id")
    if out=$(git -C "$repo" worktree remove "$wt" 2>&1); then
      # The worker's place has lost its working directory, so close it too
      [ -z "$ws" ] || term_close "$id" "$ws" >/dev/null 2>&1 || true
      qset --arg id "$id" --argjson now "$(now)" \
        '(.goals[] | select(.id == $id)) |= (.cleaned_at = $now | del(.worktree, .workdir, .workspace, .pane, .cleaning, .adopted.worktree))'
      log "CLEAN $id: removed the worktree ${wt} (branch $(get_field "$id" .branch) is kept)"
      [ -z "$note" ] || echo "$note"
    else
      goal_if "$id" '.cleaning != null' '(.workdir //= .cleaning) | del(.cleaning)'
      echo "$id: worktree kept ($(tail -1 <<<"$out"))" >&2; rc=1
    fi
  done
  return "$rc"
}

# A person sets the state directly. The last resort when the code has nothing to decide by.
cmd_mark() {
  need_queue; local st="$1" id="${2:?an ID is required}"
  [ -n "$(get_field "$id" .status)" ] || die "no such goal: $id"
  qset --arg id "$id" --arg st "$st" --argjson now "$(now)" \
    "$JQ_DEFS"'(.goals[] | select(.id == $id)) |= (end_errand("cancelled"; null; $now) | .status = $st | .marked_by_human_at = $now | del(.idle_since, .park_reason, .done_ready_at)
                                           | if $st == "pending" then leave_stop | del(.step, .prompted_step, .reached, .attempts, .check_state, .warnings) else . end)'
  log "MARK $id: set to $st by a person"
}

# Resume a parked goal at the step where it stopped, with a new token.
cmd_continue() {
  need_queue; local id="${1:?usage: continue <id> [extra instructions]}" msg="${2:-}" token
  [ "$(get_field "$id" .status)" = "park" ] || die "$id is not parked"
  if [ -z "$(term_state "$id")" ]; then
    # The worker is gone. The next round starts a new one. At the first step, that equals a fresh start.
    if [ "$(get_field "$id" step_idx)" -eq 0 ]; then
      cmd_mark pending "$id"; echo "$id: the worker is gone, so the goal is pending again"
    else
      qset --arg id "$id" '(.goals[] | select(.id == $id)) |= (.status = "waiting" | del(.idle_since, .park_reason))'
      echo "$id: the worker is gone. The next round starts a new one at step $(get_field "$id" step_label)"
    fi
    return
  fi
  # With PEFLEET_PARK_HOLDS=0 another goal may have taken the resources of this one. The check and the
  # change are one write, so that no round can hand them out in between.
  qset --arg id "$id" --argjson ph "$(ph)" "$JQ_DEFS"'held_except($id; $ph) as $h
    | (.goals[] | select(.id == $id and .status == "park" and (needs | all(.[]; IN($h[]) | not)))).status = "launching"' \
    || die "cannot write the queue"
  [ "$(get_field "$id" .status)" = "launching" ] \
    || die "$id needs resources that another goal holds ($(q -r --arg id "$id" --argjson ph "$(ph)" "$JQ_DEFS . as \$q | .goals[] | select(.id == \$id) | waiting_on(\$q; \$ph) | join(\",\")")). Try again when they are free"
  # If the worker was never given this step (parked before that) or there is undelivered feedback, send
  # the whole request for the step. Otherwise send only the instruction to continue.
  if [ "$(get_field "$id" '(.prompted_step != step_idx) or ((pending_feedback | length) > 0)')" = true ]; then
    start_step "$id" "$msg" || exit 1
    log "CONTINUE $id"; return
  fi
  token=$(new_token)
  qset --arg id "$id" --arg t "$token" \
    '(.goals[] | select(.id == $id)) |= (.token = $t | .nudges = 0 | del(.idle_since, .park_reason, .nudged_at, .check_state))'
  deliver "$id" "$(build_prompt "$id" "$token" "${msg:-Carry on from where you stopped.}")" || exit 1
  qset --arg id "$id" --argjson now "$(now)" '(.goals[] | select(.id == $id)) |= (.status = "running" | .started_at = $now)'
  log "CONTINUE $id"
}

# Approve a gate and move on to the next step (the next round gives it to the worker).
cmd_approve() {
  need_queue; local id="${1:?usage: approve <id>}" name
  guard "$id" person
  [ "$(get_field "$id" .status)" = "gate" ] || die "$id is not waiting at a gate"
  name=$(get_field "$id" '.errand.watcher // empty')
  [ -z "$name" ] || die "the worker of $id is on an errand from $name, which may still change the result. Approve when it has ended (see list), or reject to cancel it"
  local gate; gate=$(get_field "$id" step_label)
  qset --arg id "$id" --argjson ph "$(ph)" --argjson now "$(now)" --arg sha "$(head_commit "$id")" \
    "$JQ_DEFS approve(\$id; \$ph; \$now; $BY_CLI) | mark_reached(\$id; \$sha; \$now)" || die "cannot write the queue"
  log "APPROVE $id: approved $gate"
  case "$(get_field "$id" .status)" in
    "done") log "DONE $id" ;;
    gate) announce_gate "$id" ;;
    waiting) echo "$id: the next round starts step $(get_field "$id" step_label) (use run or tick if no daemon is running)" ;;
  esac
}

# Accept the current step of a parked goal as complete. The conditions are checked again, and the goal
# moves on only if they hold (done after the last step). The done command ignores the conditions.
cmd_accept() {
  need_queue; local id="${1:?usage: accept <id>}" why
  [ "$(get_field "$id" .status)" = "park" ] || die "$id is not parked"
  guard "$id" person
  why=$(park_ready "$id") || die "$id does not meet its completion conditions: ${why} (use done to finish it anyway, or continue to resume the work)"
  why=$(checks_pass "$id") || { [ -n "$why" ] || exit 1; die "$id does not pass its checks: ${why} (use done to finish it anyway, or continue to resume the work)"; }
  # If a work step follows, let the normal selection give it resources and a slot (as approve does).
  qset --arg id "$id" --argjson ph "$(ph)" --argjson now "$(now)" --arg sha "$(head_commit "$id")" "$JQ_DEFS"'
    ([.goals[] | select(.id == $id) | holds($ph)[]]) as $kept | held_except($id; $ph) as $h
    | advance($id; $ph; $now) | mark_reached($id; $sha; $now)
    | (.goals[] | select(.id == $id)) |= (.accepted_by_human_at = $now | del(.done_ready_at, .parked_at)
        | if .status == "launching" then wait_turn($kept; $h) else . end)' || die "cannot write the queue"
  unguard
  log "ACCEPT $id: a person accepted the completion reached while parked"
  case "$(get_field "$id" .status)" in
    waiting) echo "$id: the next round starts step $(get_field "$id" step_label) (use run or tick if no daemon is running)" ;;
    *) after_advance "$id" ;;
  esac
}

# Reject: send a goal at a gate, or a parked goal, back to an earlier work step.
# The working tree is left alone. The worker addresses the feedback on top of its earlier results.
cmd_reject() {
  need_queue
  local id="${1:-}" text="${2:-}" to="" idx st
  [ -n "$id" ] && [ -n "$text" ] || die "usage: reject <id> <feedback, or - to read standard input> [--to STEP]"
  shift 2
  while [ $# -gt 0 ]; do case "$1" in --to) to="$2"; shift 2 ;; *) die "unknown option: $1" ;; esac; done
  [ "$text" != "-" ] || text=$(cat)
  [ -n "$text" ] || die "the feedback is empty"
  st=$(get_field "$id" .status)
  [ "$st" = "gate" ] || [ "$st" = "park" ] || die "$id is neither at a gate nor parked (status: ${st:-none})"
  if [ -n "$to" ]; then
    idx=$(q -r --arg id "$id" --arg to "$to" "$JQ_DEFS"'.goals[] | select(.id == $id) | step_idx as $c | steps_of | to_entries[]
      | select(.value.name == $to and (.value.type // "agent") == "agent" and .key <= $c) | .key')
    [ -n "$idx" ] || die "$to is not a work step at or before the current one"
  else
    idx=$(get_field "$id" 'agent_idxs_before(step_idx) | last // empty')
    [ -n "$idx" ] || die "$id has no work step before the current one (use continue to resume the same step)"
  fi
  qset --arg id "$id" --argjson to "$idx" --arg text "$text" --argjson ph "$(ph)" --argjson now "$(now)" \
    "$JQ_DEFS reject(\$id; \$to; \$text; \$ph; \$now; $BY_CLI)" || die "cannot write the queue"
  log "REJECT $id: sent back to step $(get_field "$id" step_label)"
  echo "$id: the next round resumes it with your feedback (use run or tick if no daemon is running)"
}

usage() {
  cat <<'EOF'
pefleet: drive parallel coding agents from a queue of goals

Usage: pefleet.sh <command> [arguments]
  init                     create an empty queue.json
  add <id> <prompt> [...]  add a goal. Options:
                             --after a,b@STEP    wait for goal a, and for b to reach STEP
                             --resources r,s     never run together with goals that use r or s
                             --steps-file JSON   steps and gates
                             --pipeline NAME     steps from pipelines/NAME.json
                             --artifact PATH     a file that must exist at the end (repeatable)
                             --timeout-min N     --cwd DIR      --base REF
                             --copy PATH         --setup CMD    --backend herdr|rex
                             --branch NAME       --agent-args ARGS
  adopt <id> <prompt> --branch NAME --at STEP [...]
                           take over existing work at a later step. Options:
                             --pipeline NAME, --steps-file JSON (one of them is required)
                             --worktree PATH     a worktree that exists
                             --agent NAME|PANE   a running agent of Herdr that works in it
                             --park REASON       park it there instead of going on
                             --base-commit SHA   where the branch started
                             --asked WATCHER=KEY an errand that was tried before (repeatable)
                             and from add: --resources --timeout-min --cwd --base --copy --setup
                             --backend --agent-args
  list                     show status, step, time without activity (QUIET) and what a goal waits for
  check                    validate queue.json (duplicate IDs, unknown goals or steps, cycles)
  next                     print the goals that could start or resume now, without starting them
  tick                     run a single round
  run                      run rounds until every goal is done. Goals at a gate, parked or watched keep it waiting
  stop                     stop the daemon (workers and the queue are left as they are)
  continue <id> [text]     resume a parked goal at the step where it stopped
  approve <id>             approve the gate a goal is waiting at and move on (not during an errand)
  gates                    print the goals waiting at a gate as JSON (for review tools)
  reject <id> <feedback> [--to STEP]
                           send a goal at a gate, or a parked one, back to an earlier work step. Cancels an errand
  accept <id>              accept a parked goal that has met its conditions since, and move on
  done <id> / reset <id>   set a goal to done / to pending at its first step. Cancels an errand
  rm <id>                  remove a goal (its worktree and branch are kept)
  clean [id...]            remove the worktrees of finished goals (branches are kept)

State lives in ${PEFLEET_HOME} (default ./.pefleet). Settings come from pefleet.conf there, or from
PEFLEET_* environment variables.
EOF
}

cmd="${1:-help}"; [ $# -gt 0 ] && shift
case "$cmd" in
  init) cmd_init ;;
  add) cmd_add "$@" ;;
  adopt) cmd_adopt "$@" ;;
  list|ls) cmd_list ;;
  check) cmd_check ;;
  next) need_queue; q -r --argjson ph "$(ph)" "$JQ_DEFS claimable(\$ph) | .[].id" ;;
  tick) need_queue; validate_queue || die "queue.json has problems"; tick ;;
  run) cmd_run ;;
  stop) cmd_stop ;;
  continue) cmd_continue "$@" ;;
  approve) cmd_approve "$@" ;;
  gates) cmd_gates ;;
  reject) cmd_reject "$@" ;;
  accept) cmd_accept "$@" ;;
  "done") cmd_mark "done" "$@" ;;
  reset) cmd_mark pending "$@" ;;
  rm) cmd_rm "$@" ;;
  clean) cmd_clean "$@" ;;
  help|-h|--help) usage ;;
  *) usage >&2; exit 2 ;;
esac
