# The filters of pefleet.sh that are not in JQ_DEFS. The body of each definition (from the line after
# "def ...:" to the line before ";") is copied from there, and tests/bash.rs checks that it still occurs
# there, apart from blanks. Filters of goal_if work on the goal, as there.

def claim($id; $now):
(.goals[] | select(.id == $id)) |= (.status = "launching" | .claimed_at = $now | del(.reserved))
;
def park($id; $r; $by; $now):
(.goals[] | select(.id == $id)) |= (.status = "park" | .park_reason = $r | .parked_at = $now | del(.idle_since, .done_ready_at)
      | if $by == "" then del(.parked_by) else .parked_by = $by end)
;
def give_up($r; $now):
.errand.watcher as $w | end_errand("failed"; $r; $now) | .watching[$w].note = "its errand failed: " + $r
;
def start_step($id; $t; $n):
(.goals[] | select(.id == $id)) |= (cur_step.name as $s | .token = $t | .agent = $n | .nudges = 0 | .attempts[$s] += 1
      | (if .warnings then .warnings |= map(select(.step != $s)) else . end)
      | del(.idle_since, .park_reason, .nudged_at, .command_wait, .check_state))
;
def step_started($id; $now):
(.goals[] | select(.id == $id)) |= (cur_step.name as $n | .status = "running" | .started_at = $now | .step_started_at = $now | .prompted_step = step_idx
      | if .feedback then .feedback |= map(if .step == $n and .delivered_at == null then .delivered_at = $now else . end) else . end)
;
def nudge($id; $now):
(.goals[] | select(.id == $id)) |= (.nudges = 1 | .nudged_at = $now | del(.idle_since))
;
def warning($id; $c; $t; $now):
(.goals[] | select(.id == $id)) |= (duty.name as $s
      | .warnings = ((.warnings // []) | map(select(.step != $s or .check != $c))) + [{step: $s, check: $c, text: $t, at: $now}])
;
def answered($id; $n):
del(.goals[] | select(.id == $id) | .check_state[$n].waits)
;
def fix($id; $t; $n):
(.goals[] | select(.id == $id))
          |= (.token = $t | .nudges = 0 | .check_state[$n] = {sent: true} | del(.idle_since, .nudged_at, .command_wait))
;
def later($id; $n):
(.goals[] | select(.id == $id)).check_state[$n].waits += 1
;
def ready($id; $now):
(.goals[] | select(.id == $id and .status == "park")).done_ready_at = $now
;
def transcript($id; $f; $t):
(.goals[] | select(.id == $id)) |= (.transcript = $f | .transcript_token = $t | del(.idle_since))
;
def errand_done($id; $sha; $now):
(.goals[] | select(.id == $id)) |= end_errand("done"; null; $now) | mark_reached($id; $sha; $now)
;
def told($w; $k):
(.watching[$w].told // []) | index($k) == null
;
def tell($w; $k; $t):
.watching[$w] |= {note: $t, told: ((.told // []) + [$k])}
;
def errand_sent($id; $now):
(.goals[] | select(.id == $id)) |= (.errand.sent_at = $now | .started_at = $now)
;
def errand_possible($q; $k; $ph; $max):
.errand == null and watchers != [] and (key_seen($k) | not) and errand_blockers($q; $ph; $max) == []
;
def send_errand($w; $k; $x; $now; $pid; $t):
open_errand({watcher: $w, key: $k, text: $x, at: $now, sender: $pid}; $t)
;
def looked($now):
.watched_at = $now | del(.errand_wait)
;
def outlook($ph):
"\(active + (claimable($ph) | length) + ([.goals[] | select(.errand != null)] | length)) \([.goals[] | select(.status == "gate" or .status == "park")] | length) "
      + ([.goals[].status] | group_by(.) | map("\(.[0])=\(length)") | join(" "))
;
def cleaning:
(if .workdir then .cleaning = .workdir else . end) | del(.workdir)
;
def cleaned($id; $now):
(.goals[] | select(.id == $id)) |= (.cleaned_at = $now | del(.worktree, .workdir, .workspace, .pane, .cleaning, .adopted.worktree))
;
def kept:
(.workdir //= .cleaning) | del(.cleaning)
;
def mark($id; $st; $now):
(.goals[] | select(.id == $id)) |= (end_errand("cancelled"; null; $now) | .status = $st | .marked_by_human_at = $now | del(.idle_since, .park_reason, .done_ready_at)
                                           | if $st == "pending" then leave_stop | del(.step, .prompted_step, .reached, .attempts, .check_state, .warnings) else . end)
;
def without_worker($id):
(.goals[] | select(.id == $id)) |= (.status = "waiting" | del(.idle_since, .park_reason))
;
def resume($id; $ph):
held_except($id; $ph) as $h
    | (.goals[] | select(.id == $id and .status == "park" and (needs | all(.[]; IN($h[]) | not)))).status = "launching"
;
def whole_request:
(.prompted_step != step_idx) or ((pending_feedback | length) > 0)
;
def carry_on($id; $t):
(.goals[] | select(.id == $id)) |= (.token = $t | .nudges = 0 | del(.idle_since, .park_reason, .nudged_at, .check_state))
;
def carried_on($id; $now):
(.goals[] | select(.id == $id)) |= (.status = "running" | .started_at = $now)
;
def accept($id; $ph; $sha; $now):
([.goals[] | select(.id == $id) | holds($ph)[]]) as $kept | held_except($id; $ph) as $h
    | advance($id; $ph; $now) | mark_reached($id; $sha; $now)
    | (.goals[] | select(.id == $id)) |= (.accepted_by_human_at = $now | del(.done_ready_at, .parked_at)
        | if .status == "launching" then wait_turn($kept; $h) else . end)
;
