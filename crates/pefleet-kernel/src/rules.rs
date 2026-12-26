//! The rules that depend on the queue alone: what a goal holds, needs and waits for, and where it goes next.
//! Functions that change something work on a goal, or on the queue if they depend on other goals.

use crate::config::Config;
use crate::event::{By, Origin};
use crate::json::{Map, alt, get, int, items, same, text, truthy, unique};
use crate::queue::{Duty, Goal, Queue, Reading, Step, minutes, object_at};
use crate::sleeps::Sleeps;
use crate::status::{Phase, Status, Time};
use crate::waits::{Wait, sorted};
use serde_json::{Value, json};

pub(crate) const PERMISSION_TIMEOUT: &str = "Worker reports automatic permission review timed out before start. No decision. Check for writers and pending prompts. Change the review route before retrying.";

/// The blocker of an errand whose worker would meet a usage limit
const USAGE_LIMIT: &str = "usage-limit";

/// Split a dependency: `ID` or `ID@STEP`
pub(crate) fn dependency(dep: &str) -> (&str, Option<&str>) {
    let mut parts = dep.split('@');
    (parts.next().unwrap_or_default(), parts.next())
}

/// The resources without a free place. Each time that a name occurs in `taken`, it takes one.
pub(crate) fn full(taken: impl Iterator<Item = String>, config: &Config) -> Vec<String> {
    let mut taken: Vec<String> = taken.collect();
    taken.sort();
    let names = taken.chunk_by(|a, b| a == b);
    let full = names.filter(|same| same.len() >= config.places(&same[0]));
    full.map(|same| same[0].clone()).collect()
}

pub(crate) fn strings(value: &Value) -> impl Iterator<Item = String> {
    items(value).iter().map(text)
}

/// A gate that has opened without a person
#[derive(Clone, Debug, PartialEq)]
pub struct Opening<'a> {
    pub goal: String,
    /// The status that the goal has now, or `None` if it has been removed
    pub status: Option<String>,
    /// The repository of the goal, or null
    pub repo: &'a Value,
    /// The entry in `approvals`
    pub record: &'a Value,
}

impl Opening<'_> {
    pub fn at(&self) -> Time {
        int(get(self.record, "at"))
    }
}

// --- A goal by itself ---

impl Goal {
    pub fn step_label(&self) -> String {
        if self.at_no_pr() {
            return self.step_name();
        }
        self.label_of(self.step_idx())
    }

    /// The same for any step, by its position
    pub(crate) fn label_of(&self, step: usize) -> String {
        if !self.has_steps() {
            return "-".into();
        }
        let name = self.step(step).map_or("null".into(), |step| step.name());
        format!("{}/{} {name}", step + 1, self.step_count())
    }

    pub fn warned(&self) -> String {
        let checks = items(self.get("warnings")).iter();
        let checks = unique(checks.map(|w| text(get(w, "check"))).collect());
        if checks.is_empty() {
            return String::new();
        }
        format!("warnings from {}", checks.join(", "))
    }

    pub fn is_gate(&self) -> bool {
        self.cur_step().is_some_and(|s| s.is_gate())
    }

    /// Did the goal only plan the work? Its last step is a gate, and its branch had no commit of its own there: when it
    /// arrived, after an errand there, and when the gate was approved. It waits at that gate now, or it is done because
    /// the gate was approved. One goal with a gate after the design could have built it too. A design that was
    /// committed, or a worker that merged its base, is not noticed. A goal that ended in another way, with `done` or
    /// before its last gate, does not count: a person may have given it up.
    pub fn only_planned(&self) -> bool {
        let steps = items(self.get("steps"));
        let Some(last) = steps.last().filter(|step| get(step, "type") == "gate") else {
            return false;
        };
        let name = get(last, "name");
        let base = self.get("base_commit");
        let at_base = |commit: &Value| {
            commit
                .as_str()
                .is_none_or(|c| c.is_empty() || commit == base)
        };
        let reached = get(get(self.get("reached"), &text(name)), "commit");
        let arrived = reached.as_str().is_some_and(|commit| !commit.is_empty()) && reached == base;
        match self.status() {
            Status::Gate { .. } => arrived && self.step_idx() + 1 == steps.len(),
            Status::Done { .. } => {
                let approval = items(self.get("approvals")).last();
                let approval = approval.filter(|approval| get(approval, "gate") == name);
                approval.is_some_and(|approval| {
                    let commits = [
                        get(approval, "commit"),
                        get(get(approval, "reviewed"), "commit"),
                    ];
                    arrived && commits.into_iter().all(at_base)
                })
            }
            _ => false,
        }
    }

    /// Positions of the work steps before `i`. These are the steps a rejection can go back to.
    pub fn agent_idxs_before(&self, i: usize) -> Vec<usize> {
        let work = |i: &usize| self.step(*i).is_none_or(|s| s.is_work());
        (0..i).filter(work).collect()
    }

    /// Has no launch got as far as a place to work in? Dependencies and the prompt count until then. A goal can be parked
    /// like this, for example if the results of two others cannot be merged.
    pub fn not_started(&self) -> bool {
        match self.status() {
            Status::Pending => true,
            Status::Park { .. } => self.step_idx() == 0 && !self.has_traces(),
            _ => false,
        }
    }

    /// Has a launch got as far as a place to work in, or a worker?
    fn has_traces(&self) -> bool {
        // An agent of an earlier goal with the same ID is used where it is. Only the token shows that.
        let traces = ["workdir", "worktree", "token", "adopted"];
        traces.iter().any(|key| !self.get(key).is_null())
    }

    /// Can the goal have a branch or a place already that the next launch goes on with? Otherwise it starts from what the
    /// goals in `after` have then.
    pub(crate) fn has_a_start(&self) -> bool {
        // The base is recorded before the worktree.
        !self.get("base_commit").is_null() || self.has_traces()
    }

    /// The goals that were rejected after this one had started from their work, each with a commit of that work. The
    /// commit tells whether the work is still in this goal, and whether it has landed since. No rule can see that.
    pub fn rejected_bases(&self) -> impl Iterator<Item = (&str, &str)> {
        let bases = items(self.get("rejected_bases")).iter();
        bases.filter_map(|base| Some((get(base, "goal").as_str()?, get(base, "commit").as_str()?)))
    }

    fn add_rejected_base(&mut self, goal: &str, commit: &str, now: Time) {
        // It has started from the first one.
        if self.rejected_bases().all(|(known, _)| known != goal) {
            let base = json!({"goal": goal, "commit": commit, "at": now});
            self.push("rejected_bases", base);
        }
    }

    /// How many of its steps the goal has begun. These stay as they are if it gets another pipeline. A step that only
    /// waits for its turn has not begun. If that is not certain, it counts as begun, because what a worker has done for
    /// it must not get lost.
    pub fn begun(&self) -> usize {
        if self.not_started() {
            // After `continue` without its worker, a parked goal is pending again, with what was done. `reset` ends that.
            let lost_its_worker = self.has_traces() && !self.get("parked_at").is_null();
            return usize::from(lost_its_worker);
        }
        let current = self.step_idx();
        match self.status() {
            Status::Waiting { .. } if !self.may_have_begun() => current,
            _ => current + 1,
        }
    }

    /// Can a worker have had the current step of a waiting goal before? It was given the step, or a person has sent it
    /// back there. Or the goal was parked, or taken over, at this step: then nobody knows what was done.
    fn may_have_begun(&self) -> bool {
        let prompted = same(self.get("prompted_step"), &self.step_idx().into());
        if prompted || !self.pending_feedback().is_empty() {
            return true;
        }
        // Within the same second, the arrival may have been first.
        let arrival = get(get(self.get("reached"), &self.step_name()), "at");
        let stops = [self.get("parked_at"), get(self.get("adopted"), "at")];
        let mut stops = stops.into_iter().filter(|at| !at.is_null());
        stops.any(|at| arrival.is_null() || int(arrival) <= int(at))
    }

    /// The steps of the goal with another pipeline: those that it has begun, and then what comes in the pipeline after
    /// the last of them that the pipeline has too. `None` if it has none of them. The second value says how many steps of
    /// the pipeline the goal is past.
    pub(crate) fn take_over(&self, pipeline: &[Value]) -> Option<(Vec<Value>, usize)> {
        let mut begun = items(self.get("steps")).to_vec();
        begun.truncate(self.begun());
        if begun.is_empty() {
            return Some((pipeline.to_vec(), 0));
        }
        let place = |step: &Value| {
            let name = get(step, "name");
            pipeline
                .iter()
                .position(|other| same(get(other, "name"), name))
        };
        let past = begun.iter().rev().find_map(place)? + 1;
        begun.extend(pipeline[past..].iter().cloned());
        Some((begun, past))
    }

    /// The current step is another one now, and the goal only waited for the old one. Nobody has worked since it came
    /// there, so it arrives at the new one with the same commit. `kept` and `held` are from before the change: what the
    /// goal held, and what others do. `taken` is what it cannot have.
    pub(crate) fn arrive_instead(
        &mut self,
        old: &str,
        kept: &[String],
        held: &[String],
        taken: &[String],
        now: Time,
    ) {
        let commit = get(get(self.get("reached"), old), "commit");
        let commit = commit.as_str().unwrap_or_default().to_string();
        self.drop_warnings(&old.into());
        self.del_in("reached", old);
        if self.is_gate() {
            self.del(&["reserved"]);
            self.enter_gate(now, held);
        } else {
            self.wait_turn(kept, taken);
        }
        self.mark_reached(&commit, now);
    }

    /// How often a person has put another goal ahead of this one since it came into the queue. The count ends when the
    /// goal starts. It is only for people who look at it: no rule depends on it, and a damaged one counts as none.
    pub fn passed(&self) -> i64 {
        match self.not_started() {
            true => self.int("passed").max(0),
            false => 0,
        }
    }

    /// The gate whose watchers look after the goal now. A done goal has the last gate it passed.
    /// `clean` takes the workdir away.
    pub fn watch_gate(&self) -> Option<Step<'_>> {
        match self.status() {
            Status::Gate { .. } => self.cur_step(),
            Status::Done { .. } if !self.get("workdir").is_null() => {
                self.steps_so_far().filter(Step::is_gate).last()
            }
            _ => None,
        }
    }
    pub(crate) fn watch_gate_name(&self) -> Value {
        self.watch_gate()
            .map_or(Value::Null, |gate| gate.get("name").clone())
    }

    pub fn watchers(&self) -> Vec<String> {
        self.watch_gate()
            .map_or(Vec::new(), |gate| strings(gate.get("watch")).collect())
    }

    /// The conditions of the gate at which the goal is
    pub fn approve_if(&self) -> Vec<String> {
        let gate = self.cur_step().filter(Step::is_gate);
        gate.map_or(Vec::new(), |gate| strings(gate.get("approve_if")).collect())
    }

    /// The commit with which the goal has arrived at the current step, or nothing
    pub(crate) fn reached_commit(&self) -> &str {
        let arrival = get(self.get("reached"), &self.step_name());
        get(arrival, "commit").as_str().unwrap_or_default()
    }

    /// The goal goes back, so the work at this commit was not good enough. If nobody knows where the branch is, that of
    /// the last arrival at any step counts.
    pub(crate) fn turn_down(&mut self, commit: &str) {
        if !commit.is_empty() {
            return self.set("turned_down", commit);
        }
        let arrivals = self.get("reached").as_object();
        let last = arrivals.and_then(|all| all.values().max_by_key(|it| int(get(it, "at"))));
        let commit = last.map_or(Value::Null, |it| get(it, "commit").clone());
        match commit.is_string() {
            true => self.set("turned_down", commit),
            false => self.del(&["turned_down"]),
        }
    }

    /// The commit at which the goal was rejected or reset the last time
    pub(crate) fn turned_down(&self) -> Option<&str> {
        self.get("turned_down").as_str()
    }

    /// The last gate that the goal has passed after its last step that may push. What it has pushed was the question
    /// there.
    pub(crate) fn gate_since_push(&self) -> Option<String> {
        let before = (0..self.step_idx()).rev().filter_map(|i| self.step(i));
        let mut since = before.take_while(|step| !step.flag("push"));
        let asks_about_it = |step: &Step| step.is_gate() && !step.is_only_if_asked();
        since.find(asks_about_it).map(|gate| gate.name())
    }

    /// Who approved the last gate. `None` before the first approval
    pub fn approved_by(&self) -> Option<By<'_>> {
        let last = items(self.get("approvals")).last()?;
        Some(By::of(get(last, "via").as_str().unwrap_or_default()))
    }

    /// The gates behind the goal that opened without a person, each with the names of its conditions or that of the
    /// follower. A gate that was passed again after a rejection counts as it was passed last.
    pub fn opened(&self) -> Vec<(String, String)> {
        // `done` at a gate does not approve it, and leaves the time of the stop.
        let passed_last =
            matches!(self.status(), Status::Done { .. }) && self.get("gate_since").is_null();
        let end = (self.step_idx() + usize::from(passed_last)).min(self.step_count());
        let gates = (0..end).filter_map(|i| self.step(i)).filter(Step::is_gate);
        gates
            .filter_map(|gate| {
                let mut approvals = items(self.get("approvals")).iter().rev();
                let last = approvals.find(|a| same(get(a, "gate"), gate.get("name")))?;
                let by = By::of(get(last, "via").as_str()?);
                by.is_nobody()
                    .then(|| (gate.name(), text(get(last, "source"))))
            })
            .collect()
    }

    /// Every approval that no person and no verdict has given, the oldest first. Unlike [`Goal::opened`], this is a
    /// history: it also has those of gates that the goal has to pass again.
    pub(crate) fn openings(&self) -> impl Iterator<Item = &Value> {
        let approvals = items(self.get("approvals")).iter();
        approvals.filter(|a| By::of(get(a, "via").as_str().unwrap_or_default()).is_nobody())
    }

    /// What the current request demands of the worker. An errand may do what an earlier step was allowed to.
    pub fn duty(&self) -> Duty {
        let none = json!([]);
        let gate = self.watch_gate();
        if self.only_reads() {
            // It only reads, so there is nothing to check or to push.
            return Duty {
                name: gate
                    .as_ref()
                    .map_or(&Value::Null, |g| g.get("name"))
                    .clone(),
                artifacts: none.clone(),
                checks: none.clone(),
                timeout_min: self.get("timeout_min").clone(),
                push: false,
                any_branch: self.may_stray(),
            };
        }
        if self.has_errand() {
            let gate = |key| gate.as_ref().map_or(&Value::Null, |g| g.get(key));
            return Duty {
                name: gate("name").clone(),
                artifacts: none.clone(),
                checks: alt(gate("watch_checks"), &none).clone(),
                timeout_min: self.get("timeout_min").clone(),
                push: self.may_have_pushed(),
                any_branch: self.may_stray(),
            };
        }
        let step = self.cur_step();
        let key = |key| step.as_ref().map_or(&Value::Null, |s| s.get(key));
        Duty {
            name: gate.as_ref().map_or(key("name"), |g| g.get("name")).clone(),
            artifacts: alt(get(key("done_when"), "artifacts"), &none).clone(),
            checks: alt(key("checks"), &none).clone(),
            timeout_min: alt(key("timeout_min"), self.get("timeout_min")).clone(),
            push: *key("push") == true,
            any_branch: *key("any_branch") == true,
        }
    }

    pub fn needs(&self) -> Vec<String> {
        let mut names: Vec<String> = strings(self.get("resources")).collect();
        if let Some(step) = self.cur_step() {
            names.extend(strings(step.get("resources")));
        }
        unique(names)
    }

    /// May the worktree be on a branch other than that of the goal by now?
    pub fn may_stray(&self) -> bool {
        self.steps_so_far().any(|s| s.flag("any_branch"))
    }

    /// The branches beside its own on which the worker has ended a request that allowed it. They outlast a rejection and
    /// `reset`, as the branches do.
    pub fn other_branches(&self) -> impl Iterator<Item = String> {
        strings(self.get("other_branches"))
    }

    /// The worker has met what its request demands, with the worktree on this branch.
    pub(crate) fn ended_on(&mut self, branch: &str) {
        let is_new = self.other_branches().all(|known| known != branch);
        if self.duty().any_branch && self.text("branch") != Some(branch) && is_new {
            self.push("other_branches", branch.into());
        }
    }

    pub fn step_pos(&self, name: &str) -> Option<usize> {
        (0..self.step_count()).find(|i| self.step(*i).is_some_and(|s| s.get("name") == name))
    }

    /// What an errand needs, and what a gate with hold keeps: the resources of the goal and of the last work step
    pub fn needs_after_work(&self) -> Vec<String> {
        let mut names: Vec<String> = strings(self.get("resources")).collect();
        let last = self.agent_idxs_before(self.step_idx() + 1).pop();
        if let Some(step) = last.and_then(|i| self.step(i)) {
            names.extend(strings(step.get("resources")));
        }
        unique(names)
    }

    /// Is the goal at a gate with hold, and did it get the resources for that? A gate after another gate, or after
    /// a park without resources, can come too late for them.
    pub fn keeps_at_gate(&self) -> bool {
        matches!(self.status(), Status::Gate { .. })
            && self.cur_step().is_some_and(|s| s.flag("hold"))
            && *self.get("released") != true
    }

    /// The resources a goal holds right now. A gate releases them by default. A gate with hold expects to
    /// resume on the same resources after a rejection, so it also keeps those of the preceding work step.
    /// As long as the program of a check may be alive, what the goal had then is taken too.
    pub fn holds(&self, park_holds: bool) -> Vec<String> {
        let mut names = self.holds_by_status(park_holds);
        names.extend(self.running_check().into_iter().flat_map(|c| c.holds));
        unique(names)
    }
    /// The same without the program of a check. This is what is left when that has ended.
    pub fn holds_by_status(&self, park_holds: bool) -> Vec<String> {
        if self.has_repair() {
            return self.needs_after_work();
        }
        match self.status() {
            Status::Launching | Status::Running { .. } => self.needs(),
            Status::Park { .. } if park_holds => self.needs(),
            Status::Gate { .. } if self.keeps_at_gate() => self.needs_after_work(),
            Status::Waiting { reserved: true } => self.needs(),
            Status::Waiting { reserved: false }
            | Status::Pending
            | Status::Park { .. }
            | Status::Gate { .. }
            | Status::Done { .. }
            | Status::Other(_) => Vec::new(),
        }
    }

    /// Only a report about this request, never a general timeout or a live dialog.
    pub fn permission_timeout(&self) -> bool {
        matches!(self.status(), Status::Park { .. })
            && self.get("park_reason") == PERMISSION_TIMEOUT
    }

    /// The approval this request could return to, subject to fresh observations.
    pub fn permission_approval(&self) -> Option<Time> {
        if !self.permission_timeout()
            || self.text("token").is_none()
            || self.get("prompted_step") != &json!(self.step_idx())
            || self.has_errand()
            || self.check_run().is_some()
            || !self.get("done_ready_at").is_null()
            || self.reached_commit().is_empty()
            || !self.cur_step()?.is_work()
        {
            return None;
        }
        let gate = self.step(self.step_idx().checked_sub(1)?)?;
        let approval = items(self.get("approvals")).last()?;
        if !gate.is_gate()
            || gate.flag("only_if_asked")
            || get(approval, "gate") != gate.get("name")
        {
            return None;
        }
        get(approval, "at").as_i64()
    }

    /// What a check has asked a person to look at again, as long as nobody has decided about it
    pub fn look_again(&self) -> Option<String> {
        let look = self.get("look");
        let about = |key| text(get(look, key));
        (!look.is_null()).then(|| format!("look again ({}): {}", about("check"), about("text")))
    }

    /// When this parked goal goes back to its gate, unless somebody looks before that. Never while a check runs:
    /// then somebody is using `accept`.
    pub fn goes_back_at(&self) -> Option<Time> {
        let asked = get(self.get("look"), "at");
        let parked = matches!(self.status(), Status::Park { .. }) && asked.is_number();
        if !parked || self.running_check().is_some() {
            return None;
        }
        self.step(self.step_idx().checked_sub(1)?)
            .filter(Step::is_gate)?;
        let step = self.cur_step().filter(Step::is_work)?;
        let wait = minutes(step.get("gate_again_min")).filter(|min| *min > 0.0)?;
        Some(int(asked).saturating_add((wait * 60.0) as i64))
    }

    /// Is everything the current step needs free? `taken` is what the goal cannot have.
    pub(crate) fn can_have(&self, taken: &[String]) -> bool {
        self.needs().iter().all(|r| !taken.contains(r))
    }

    /// Has the worker had an errand with this key before? Nothing is sent twice for it.
    pub fn key_seen(&self, key: &str) -> bool {
        let mut errands = items(self.get("errands")).iter();
        errands.any(|e| get(e, "key") == key)
    }

    /// May a new worker start for an errand if the one of this goal is gone? Once that has failed at this stop, no other
    /// one starts until a worker has done an errand. The key of an errand is no limit, because each commit can change it.
    pub fn may_get_new_worker(&self, config: &Config) -> bool {
        config.errand_new_worker
            && crate::cards::Stop::of(self).is_some()
            && !self.new_worker_failed()
    }

    /// Has an errand for a new worker failed at this stop, and has no worker done one since?
    pub fn new_worker_failed(&self) -> bool {
        let since = match self.status() {
            Status::Park { .. } => self.int("parked_at"),
            _ => self.int("gate_since"),
        };
        let errands = items(self.get("errands")).iter().rev();
        let mut here = errands.take_while(|e| int(get(e, "at")) >= since);
        let last = here.find(|e| *get(e, "new_worker") == true || get(e, "result") == "done");
        last.is_some_and(|e| get(e, "result") == "failed")
    }

    /// For how long the worker has been silent. Counts from the last record, the request or the nudge,
    /// whichever is newest. Otherwise the age of older records would count as a stall right after a request.
    /// The time that the machine slept is no silence.
    pub fn silence(&self, last_record: Time, now: Time, sleeps: &Sleeps) -> i64 {
        let asked = self.int("started_at").max(self.int("nudged_at"));
        sleeps.awake(last_record.max(asked), now)
    }

    /// Since when the worker has been seen at a dialog, if it is. During a check of its result, that does not matter.
    pub fn at_dialog(&self) -> Option<Time> {
        let matters = self.is_busy() && self.check_run().is_none();
        let since = self.int("dialog_since");
        (matters && since > 0).then_some(since)
    }

    /// A diagnostic may run at a parked work step, but can never advance it.
    pub fn allows_inbox_action(&self, opens_gate: bool) -> bool {
        let Some(step) = self.cur_step() else {
            return false;
        };
        if self.has_errand()
            || self.paused_since().is_some()
            || self.question_wished().is_some()
            || self.permission_timeout()
            || self.running_check().is_some()
        {
            return false;
        }
        match self.status() {
            Status::Park { .. } => !opens_gate && step.is_work() && !step.flag("push"),
            Status::Gate { .. } => {
                let next = self.step_idx() + 1;
                !step.is_only_if_asked()
                    && items(step.get("watch")).is_empty()
                    && items(step.get("approve_if")).is_empty()
                    && (!opens_gate
                        || (self.step_count() == next + 1
                            && self
                                .step(next)
                                .is_some_and(|work| work.is_work() && !work.flag("push"))
                            && self.undelivered("instructions", next).is_empty()
                            && self.undelivered("feedback", next).is_empty()))
            }
            _ => false,
        }
    }

    /// Feedback for the current step that the worker has not been given yet
    pub fn pending_feedback(&self) -> Vec<&Value> {
        self.undelivered("feedback", self.step_idx())
    }

    /// What a person has said about the current step, as far as the worker has not been given it yet: with `continue`, or
    /// when they approved a gate before it. This is no feedback: nobody has rejected anything, so the gates of the goal can
    /// still open by themselves.
    pub fn pending_instructions(&self) -> Vec<String> {
        self.instructions_for(self.step_idx())
    }

    /// The same for any step, by its position
    pub(crate) fn instructions_for(&self, step: usize) -> Vec<String> {
        let pending = self.undelivered("instructions", step).into_iter();
        let said = pending.filter_map(|it| get(it, "text").as_str());
        said.filter(|said| !said.is_empty())
            .map(String::from)
            .collect()
    }

    /// The position of the next step after the current one that a worker does, also if gates come before it
    pub fn next_work(&self) -> Option<usize> {
        let mut later = self.step_idx() + 1..self.step_count();
        later.find(|i| self.step(*i).is_some_and(|step| step.is_work()))
    }

    /// The entries for a step in one of the lists of what people have said
    fn undelivered(&self, key: &str, step: usize) -> Vec<&Value> {
        let step = self.step(step);
        let name = step.as_ref().map_or(&Value::Null, |s| s.get("name"));
        let said = items(self.get(key)).iter();
        said.filter(|it| same(get(it, "step"), name) && get(it, "delivered_at").is_null())
            .collect()
    }

    // --- Changes ---

    /// Keep what a person says about a step until a worker has been given it. Whoever repeats a text that did not arrive
    /// does not want to say it twice.
    pub(crate) fn instruct(&mut self, step: usize, said: &str, now: Time) {
        if !said.is_empty() && !self.instructions_for(step).iter().any(|it| it == said) {
            let step = self.step(step).map_or("null".into(), |step| step.name());
            let entry = json!({"step": step, "text": said, "at": now});
            self.push("instructions", entry);
        }
    }

    /// The worker has been given what was in one of these lists for the current step, so the next request does not
    /// repeat it.
    pub(crate) fn mark_delivered(&mut self, key: &str, now: Time) {
        let step = self.step_name();
        for it in self.entries(key) {
            let waits = it.get("delivered_at").is_none_or(Value::is_null);
            if waits && it.get("step").is_some_and(|s| *s == step) {
                it.insert("delivered_at".into(), now.into());
            }
        }
    }

    /// A person is content with this step, or with the whole goal. Nobody needs to hear any more what was to be done.
    pub(crate) fn drop_instructions(&mut self, step: Option<&str>) {
        if let Some(Value::Array(said)) = self.0.get_mut("instructions") {
            said.retain(|it| {
                let other = step.is_some_and(|step| get(it, "step") != step);
                other || !get(it, "delivered_at").is_null()
            });
        }
    }

    /// What a person has said about the step that a rejection leads to, and no worker has yet, becomes feedback. It is
    /// older than the rejection, so the worker has to read it before that.
    fn instructions_to_feedback(&mut self, step: &str) {
        let said: Vec<Value> = items(self.get("instructions"))
            .iter()
            .filter(|it| get(it, "step") == step && get(it, "delivered_at").is_null())
            .filter(|it| get(it, "text").is_string())
            .cloned()
            .collect();
        for mut it in said {
            it["from"] = step.into();
            self.push("feedback", it);
        }
        self.drop_instructions(Some(step));
    }

    /// Nobody wants the answer of the check any more. Its program may still be alive, so the record of a running
    /// one stays until that has ended.
    pub(crate) fn cancel_check(&mut self) {
        if self.running_check().is_some() {
            self.object("check_run")
                .insert("cancelled".into(), true.into());
        } else {
            self.del(&["check_run"]);
        }
    }

    /// Somebody looks at what a check has asked about, so the time until the goal goes back begins anew.
    pub(crate) fn is_looked_at(&mut self, now: Time) {
        if !self.get("look").is_null() {
            self.object("look").insert("at".into(), now.into());
        }
    }

    /// Forget the warnings of a step or gate. It gets another request.
    pub(crate) fn drop_warnings(&mut self, step: &Value) {
        if let Some(Value::Array(warnings)) = self.0.get_mut("warnings") {
            warnings.retain(|w| !same(get(w, "step"), step));
        }
    }

    /// The key is recorded before anything is started or sent, and stays for good. With `new_worker`, a worker has to be
    /// started first. The goal keeps that until a request has told the worker what it is about.
    pub(crate) fn open_errand(&mut self, errand: Map, token: &str, new_worker: bool) {
        let gate = self.watch_gate_name();
        let (key, watcher, at) = (
            errand.get("key").cloned().unwrap_or_default(),
            errand.get("watcher").cloned().unwrap_or_default(),
            errand.get("at").cloned().unwrap_or_default(),
        );
        let kind = errand.get("kind").cloned();
        self.set("errand", errand);
        self.object("errand").insert("sent_at".into(), Value::Null);
        let mut entry = json!({"key": key, "watcher": watcher, "gate": gate, "at": at});
        if let Some(kind) = kind {
            entry["kind"] = kind;
        }
        if new_worker {
            if matches!(self.status(), Status::Park { .. }) {
                // A replacement knows only the errand. On continue it needs the full step.
                self.del(&["prompted_step", "done_ready_at"]);
            }
            let errand = self.object("errand");
            errand.insert("launched_at".into(), Value::Null);
            entry["new_worker"] = true.into();
            self.set("new_worker", true);
        }
        self.push("errands", entry);
        self.set("token", token);
        self.set("started_at", at);
        self.set("nudges", 0);
        self.del(&["idle_since", "nudged_at", "command_wait", "check_state"]);
        // Every other wish waits for this errand now, and not for a worker that is busy.
        for other in Reading::ALL {
            self.del_in(other.wish(), "tried_at");
        }
        if let Some(reading) = self.reading() {
            // The work stays as it is, so what checks and watchers have found is still true.
            return self.forget(reading);
        }
        self.drop_warnings(&gate);
        self.del(&["errand_wait"]);
        self.del_in("watching", &text(&watcher));
    }

    pub(crate) fn end_errand(&mut self, result: &str, why: Option<&str>, now: Time) {
        if !self.has_errand() {
            return;
        }
        let key = get(self.get("errand"), "key").clone();
        for errand in self.entries("errands") {
            if same(errand.get("key").unwrap_or(&Value::Null), &key) {
                errand.insert("result".into(), result.into());
                errand.insert("ended_at".into(), now.into());
                if let Some(why) = why {
                    errand.insert("why".into(), why.into());
                }
            }
        }
        if let Some(token) = self.get("errand").get("step_token").cloned() {
            if token.is_null() {
                self.del(&["token"]);
            } else {
                self.set("token", token);
            }
        }
        if self.has_repair() {
            self.set("watched_at", now);
        }
        self.del(&[
            "errand",
            "nudges",
            "idle_since",
            "dialog_since",
            "nudged_at",
            "command_wait",
            "check_state",
        ]);
    }

    /// Put a goal that pefleet has not run so far at the step `at`. The commits at which it reached the steps
    /// before that are unknown, so all get the current one. Without ended_at, no request mentions the errands.
    /// `asked` are objects with a watcher and a key.
    pub(crate) fn adopted(
        &mut self,
        at: usize,
        commit: &str,
        reason: &str,
        note: Option<&str>,
        asked: &[Value],
        now: Time,
    ) {
        self.set("step", at);
        if at > 0 {
            let names: Vec<String> = (1..=at)
                .filter_map(|i| self.step(i))
                .map(|s| s.name())
                .collect();
            let arrival = json!({"at": now, "commit": commit});
            let reached: Map = names.into_iter().map(|n| (n, arrival.clone())).collect();
            self.set("reached", reached);
        }
        if !asked.is_empty() {
            // unique_by(.key) sorts, and keeps the first one of each key
            let mut asked = asked.to_vec();
            asked.sort_by(|a, b| crate::json::order(get(a, "key"), get(b, "key")));
            asked.dedup_by(|b, a| same(get(a, "key"), get(b, "key")));
            for errand in asked.iter_mut().filter_map(Value::as_object_mut) {
                errand.insert("at".into(), now.into());
                errand.insert("result".into(), "adopted".into());
            }
            self.set("errands", asked);
        }
        if self.is_gate() {
            // The caller refuses if another goal has what this one would hold.
            self.enter_gate(now, &[]);
            if let Some(note) = note {
                let note = json!({"gate": self.step_name(), "text": note});
                self.object("adopted").insert("note".into(), note);
            }
        } else if !reason.is_empty() {
            self.set("status", "park");
            self.set("park_reason", reason);
            self.set("parked_at", now);
        } else {
            self.set("status", "waiting");
        }
    }

    /// Stop at a gate. `taken` is what the goal cannot have because others hold it. If a gate with hold would keep
    /// any of that, the goal has lost its resources before, and stops there with empty hands. `released` says so,
    /// and is absent otherwise.
    pub(crate) fn enter_gate(&mut self, now: Time, taken: &[String]) {
        self.set("status", "gate");
        self.set("gate_since", now);
        if self.holds(false).iter().any(|r| taken.contains(r)) {
            self.set("released", true);
        }
    }
    pub(crate) fn enter_done(&mut self, now: Time) {
        self.set("status", "done");
        self.set("done_at", now);
        self.del(&["urgent_at", "paused"]);
    }

    /// What the watchers found is about one stop.
    pub(crate) fn leave_stop(&mut self) {
        self.del(&[
            "watching",
            "watched_at",
            "errand_wait",
            "next_move",
            "paused",
        ]);
        self.forget_readings();
    }

    pub(crate) fn is_done_with_words(&self) -> bool {
        let is_done = matches!(self.status(), Status::Done { .. });
        is_done && !(self.get("watching").is_null() && self.get("errand_wait").is_null())
    }

    /// Forget what the watchers have said.
    pub(crate) fn forget_words(&mut self) {
        self.del(&["watching", "errand_wait"]);
    }

    /// Nobody needs a card or an answer for this stop any more.
    pub(crate) fn forget_readings(&mut self) {
        for reading in Reading::ALL {
            self.forget(reading);
        }
    }
    /// What was asked for is there, or on its way.
    pub(crate) fn forget(&mut self, reading: Reading) {
        self.del(&[reading.wish(), reading.failed()]);
    }

    /// Wait for the turn to resume. `kept` is what the goal held until now, `taken` what it cannot have.
    /// If it held something and everything it needs next is free or its own, it reserves that until it
    /// resumes, so that no other goal takes it in between. Otherwise it releases everything: a goal that
    /// holds one resource while it waits for another could end in a deadlock.
    pub(crate) fn wait_turn(&mut self, kept: &[String], taken: &[String]) {
        self.set("status", "waiting");
        self.set("reserved", !kept.is_empty() && self.can_have(taken));
    }

    /// Record the commit at which the goal arrived at a new step. Goals released by that arrival start from
    /// this commit. Without one (no worktree, or git did not answer), no record of an earlier arrival stays.
    pub(crate) fn mark_reached(&mut self, commit: &str, now: Time) {
        if matches!(self.status(), Status::Done { .. }) {
            return;
        }
        self.mark_passed(&self.step_name(), commit, now);
    }

    /// The same for a step where the goal does not stop
    pub(crate) fn mark_passed(&mut self, step: &str, commit: &str, now: Time) {
        if commit.is_empty() {
            return self.del_in("reached", step);
        }
        let arrival = json!({"at": now, "commit": commit});
        self.object("reached").insert(step.into(), arrival);
    }

    /// Forget the arrivals at the steps after the current one. They come from before a rejection. A person has said
    /// `done`, so there is no other arrival, and goals that build on such a step start from the tip of the branch.
    /// Until then the records stay: a goal that starts during the rework must not start from a half-finished tip.
    pub(crate) fn forget_later_arrivals(&mut self) {
        let names = (self.step_idx() + 1..self.step_count()).filter_map(|i| self.step(i));
        let names: Vec<String> = names.map(|s| s.name()).collect();
        for name in names {
            self.del_in("reached", &name);
        }
    }

    /// Record a check that fails and does not stop the goal
    pub(crate) fn warn(&mut self, check: &str, message: &str, now: Time) {
        let step = self.duty().name;
        if let Some(Value::Array(warnings)) = self.0.get_mut("warnings") {
            warnings.retain(|w| !same(get(w, "step"), &step) || get(w, "check") != check);
        }
        self.push(
            "warnings",
            json!({"step": step, "check": check, "text": message, "at": now}),
        );
    }

    /// `.watching[watcher].note = note`
    pub(crate) fn note(&mut self, watcher: &str, note: &str) {
        object_at(self.object("watching"), watcher).insert("note".into(), note.into());
    }
}

// --- A goal among the others ---

impl Queue {
    /// Is a dependency met? Decided from the current state of the queue alone; arrivals are not remembered.
    /// A goal that was rejected back to an earlier step counts as not having arrived until it gets there again.
    fn dep_met(&self, dep: &str) -> bool {
        let (id, step) = dependency(dep);
        let Some(goal) = self.goal(id) else {
            return false;
        };
        match (goal.status(), step) {
            (Status::Done { .. }, _) => true,
            (Status::Pending, _) | (_, None) => false,
            (_, Some(step)) => goal.step_pos(step).is_some_and(|i| goal.step_idx() >= i),
        }
    }

    pub fn unmet_after(&self, goal: &Goal) -> Vec<String> {
        let after = strings(goal.get("after"));
        after.filter(|dep| !self.dep_met(dep)).collect()
    }

    /// The way along `after` from one goal to another, with both ends. Goes on only from goals that `through` agrees to.
    pub(crate) fn chain(
        &self,
        from: &str,
        to: &str,
        through: &dyn Fn(&Goal) -> bool,
    ) -> Option<Vec<String>> {
        let mut ways = vec![vec![from.to_string()]];
        let mut seen: Vec<String> = Vec::new();
        while let Some(way) = ways.pop() {
            let last = way.last().cloned().unwrap_or_default();
            if last == to {
                return Some(way);
            }
            // The queue can have a cycle already.
            if seen.contains(&last) {
                continue;
            }
            let goal = self.goal(&last).filter(|g| through(g));
            let after = goal.map_or(&Value::Null, |g| g.get("after"));
            ways.extend(items(after).iter().rev().map(|dep| {
                let next = dependency(dep.as_str().unwrap_or_default()).0.to_string();
                way.iter().cloned().chain([next]).collect()
            }));
            seen.push(last);
        }
        None
    }

    /// What the other goals hold. A name occurs once for each place that is taken.
    pub(crate) fn places_taken(&self, id: &str, config: &Config) -> impl Iterator<Item = String> {
        let others = self.goals().iter().filter(move |g| g.id() != id);
        others.flat_map(|g| g.holds(config.park_holds))
    }

    /// The resources of which other goals hold all places
    pub(crate) fn held_except(&self, id: &str, config: &Config) -> Vec<String> {
        full(self.places_taken(id, config), config)
    }

    /// What the goal cannot have because others hold it
    pub(crate) fn held_from(&self, goal: &Goal, config: &Config) -> Vec<String> {
        let kept = goal.holds(config.park_holds);
        self.without_kept(
            self.held_except(goal.id(), config),
            goal.id(),
            &kept,
            config,
        )
    }

    /// Take out of `taken` what the goal can keep. `kept` is what it holds.
    ///
    /// After a person has lowered a number, or changed whether parked goals hold something, more goals can hold a
    /// resource than it has places. Then only those at work count against one that holds it too. They get on by
    /// themselves, so it waits for them. If it also waited for those that are not at work, two that have reserved
    /// the resource, or two parked ones, would wait for each other.
    pub(crate) fn without_kept(
        &self,
        mut taken: Vec<String>,
        id: &str,
        kept: &[String],
        config: &Config,
    ) -> Vec<String> {
        let others = self.goals().iter();
        let others = others.filter(|g| g.id() != id && g.is_at_work());
        let used = full(others.flat_map(|g| g.holds(config.park_holds)), config);
        taken.retain(|r| !kept.contains(r) || used.contains(r));
        taken
    }

    pub fn open_errands(&self) -> usize {
        self.goals().iter().filter(|g| g.has_errand()).count()
    }

    /// What keeps an errand that only reads from starting now. It needs no resources.
    pub fn reading_blockers(&self, goal: &Goal, config: &Config) -> Vec<&'static str> {
        let mut blockers = self.busy_blockers(goal, config);
        // A new worker would meet it, and so would the one that is there.
        blockers.extend(self.limit_for(goal, config).map(|_| USAGE_LIMIT));
        blockers
    }

    /// What keeps every errand from starting, whatever it is for, as far as that is about the work of others
    fn busy_blockers(&self, goal: &Goal, config: &Config) -> Vec<&'static str> {
        let full = self.open_errands() >= config.max_errands;
        let limit = full.then_some("limit");
        let check = goal.running_check().map(|_| "check");
        limit.into_iter().chain(check).collect()
    }

    /// What keeps an errand that repairs something from starting now
    pub fn errand_blockers(&self, goal: &Goal, config: &Config) -> Vec<String> {
        let held = self.held_from(goal, config);
        let general = self.busy_blockers(goal, config).into_iter();
        let usage = self.limit_for(goal, config);
        let taken = goal
            .needs_after_work()
            .into_iter()
            .filter(|r| held.contains(r));
        general
            .map(String::from)
            .chain(taken.map(|r| format!("res:{r}")))
            .chain(usage.map(|_| USAGE_LIMIT.to_string()))
            .collect()
    }

    /// The same queue for whoever shows it, without what watchers have said about done goals whose directory is gone: nothing
    /// can be done about that any more. The next look takes it out for good, but perhaps no daemon runs.
    pub fn without_lost_words(&self, is_there: impl Fn(&Goal) -> bool) -> Queue {
        let mut queue = self.clone();
        for goal in &mut queue.goals {
            if goal.is_done_with_words() && !is_there(goal) {
                goal.forget_words();
            }
        }
        queue
    }

    /// Is it time to look after a goal that is watched, or at a gate? An errand that could not start is looked at again as
    /// soon as it can.
    pub fn look_due(&self, goal: &Goal, config: &Config, now: Time) -> bool {
        !goal.has_errand()
            && !goal.asks_conditions()
            && goal.paused_since().is_none()
            && (!goal.watchers().is_empty() || matches!(goal.status(), Status::Gate { .. }))
            && (now - goal.int("watched_at") >= config.watch_secs
                || (*goal.get("errand_wait") == true
                    && self.errand_blockers(goal, config).is_empty()))
    }

    /// The goals that are due for a look, the one that has waited longest first
    pub fn watch_order(&self, config: &Config, now: Time) -> Vec<&str> {
        let due = |g: &&Goal| self.look_due(g, config, now);
        let mut goals: Vec<&Goal> = self.goals().iter().filter(due).collect();
        goals.sort_by_key(|g| g.int("watched_at"));
        goals.iter().map(|g| g.id()).collect()
    }

    pub fn active(&self) -> usize {
        self.goals().iter().filter(|g| g.is_active()).count()
    }

    /// The goal whose check begins next: the one that has waited longest, unless the exclusive name of its check is
    /// in use
    pub fn next_check(&self) -> Option<&Goal> {
        let queued = self.goals().iter().filter_map(|g| {
            let check = g.check_run().filter(|c| c.phase == Phase::Queued)?;
            let duty = g.duty();
            let named = duty.check(check.index).filter(|c| c.name == check.name);
            let exclusive = named.and_then(|c| c.exclusive);
            if exclusive.is_some_and(|name| self.uses_exclusive(name).is_some()) {
                return None;
            }
            Some((check.since, g))
        });
        queued.min_by_key(|(since, _)| *since).map(|(_, g)| g)
    }

    /// The goal whose check with this exclusive name runs. A cancelled check counts too, because its program may still
    /// run.
    pub fn uses_exclusive(&self, name: &str) -> Option<&Goal> {
        let uses = |g: &&Goal| {
            let check = g.running_check();
            check.is_some_and(|c| c.exclusive.as_deref() == Some(name))
        };
        self.goals().iter().find(uses)
    }

    /// What keeps a goal from going on, apart from the limit
    pub fn waiting_on(&self, goal: &Goal, config: &Config) -> Vec<Wait> {
        let held = self.held_from(goal, config);
        let after = match goal.status() {
            Status::Pending => self.unmet_after(goal),
            _ => Vec::new(),
        };
        let in_turn = matches!(goal.status(), Status::Pending | Status::Waiting { .. });
        let kept = goal.holds(config.park_holds);
        let taken = goal.needs().into_iter().filter_map(|r| {
            if held.contains(&r) {
                let holds =
                    |g: &&Goal| g.id() != goal.id() && g.holds(config.park_holds).contains(&r);
                let held_by = self.goals().iter().filter(holds);
                let held_by = held_by.map(|g| g.id().into()).collect();
                return Some(Wait::Resource { name: r, held_by });
            }
            let turn = in_turn && !kept.contains(&r);
            let ahead = turn.then(|| self.turn_before(goal, &r, config))??;
            let ahead = ahead.id().into();
            Some(Wait::Turn { name: r, ahead })
        });
        let after = after.into_iter().map(Wait::After);
        let check = goal.running_check().map(|_| Wait::Check);
        sorted(after.chain(check).chain(taken).collect())
    }

    /// What a goal cannot have at another step. What it holds now, it can keep.
    pub(crate) fn taken_at(&self, goal: &Goal, step: usize, config: &Config) -> Vec<String> {
        let kept = goal.holds(config.park_holds);
        // Its place in line and its needs depend on the step.
        let mut goal = goal.clone();
        goal.set("step", step);
        self.taken_for(&goal, &kept, config)
    }

    /// Move a goal on to another step after a completed one. The decision and the change happen in one write. Usually, that
    /// is the next step. If it goes past a gate, the goal never was there, so it has given nothing up.
    ///
    /// - there is no such step: done
    /// - the next step is a gate: gate (a person takes over). With hold, it keeps the resources unless others
    ///   have them by now
    /// - the next step has its resources: launching (held without a gap)
    /// - its agent has reached a usage limit: waiting (with its resources, if it can have them all)
    /// - others hold all places of one of them, or need them and are ahead in line: waiting (releases everything
    ///   meanwhile)
    pub(crate) fn advance(&mut self, id: &str, to: usize, config: &Config, now: Time) {
        let Some(goal) = self.goal(id) else { return };
        let held = self.held_from(goal, config);
        let taken = self.taken_at(goal, to, config);
        let kept = goal.holds(config.park_holds);
        let limited = self.limit_for(goal, config).is_some();
        self.update(id, |g| {
            g.del(&["idle_since", "park_reason"]);
            if to >= g.step_count() {
                // A done goal is at its last step, also if that is a gate that it has passed.
                if to > g.step_idx() + 1 {
                    g.set("step", to - 1);
                }
                return g.enter_done(now);
            }
            g.set("step", to);
            if g.is_gate() {
                g.enter_gate(now, &held);
            } else if limited {
                g.wait_turn(&kept, &taken);
            } else if g.can_have(&taken) {
                g.set("status", "launching");
            } else {
                g.set("status", "waiting");
            }
        });
    }

    /// Every gate that has opened without a person, the newest last, also those of goals that have been removed. Fails
    /// if some of them cannot be read, because nobody would miss them.
    pub fn openings(&self) -> Result<Vec<Opening<'_>>, String> {
        self.check_openings()?;
        let removed = self.opened_before().iter().map(|record| Opening {
            goal: text(get(record, "goal")),
            status: None,
            repo: get(record, "repo"),
            record,
        });
        let there = self.goals.iter().flat_map(|goal| {
            goal.openings().map(|record| Opening {
                goal: goal.id().into(),
                status: Some(goal.status_text()),
                repo: goal.get("repo"),
                record,
            })
        });
        let mut all: Vec<Opening> = removed.chain(there).collect();
        // Two gates in a row can open in the same second. They stay in their order.
        all.sort_by_key(Opening::at);
        Ok(all)
    }

    /// Approve a gate. If a work step follows, the goal becomes waiting and the normal selection gives it
    /// a slot and, unless it has reserved them, its resources. `by` is kept on record, with what else `more` says
    /// about it.
    pub(crate) fn approve(
        &mut self,
        id: &str,
        config: &Config,
        now: Time,
        by: &Origin,
        more: &Value,
    ) {
        let Some(goal) = self.goal(id) else { return };
        let held = self.held_from(goal, config);
        let taken = self.taken_at(goal, goal.step_idx() + 1, config);
        self.update(id, |g| {
            let kept = g.holds(config.park_holds);
            let gate = g.step_name();
            let mut approval = json!({"gate": gate, "at": now, "source": by.source, "via": by.via});
            for (key, value) in more.as_object().into_iter().flatten() {
                approval[key] = value.clone();
            }
            g.push("approvals", approval);
            g.del(&[
                "gate_since",
                "released",
                "conditions",
                "look",
                "next_move",
                "paused",
            ]);
            g.del_in("adopted", "note");
            g.forget_readings();
            if g.step_idx() + 1 >= g.step_count() {
                return g.enter_done(now);
            }
            g.leave_stop();
            g.set("step", g.step_idx() + 1);
            if g.is_gate() {
                g.enter_gate(now, &held);
            } else {
                g.wait_turn(&kept, &taken);
            }
        });
    }

    /// Put a parked goal back to the gate before its step, with empty hands. What it was parked for stays in `look`.
    /// Without prompted_step, no earlier declaration can pass for one of the step.
    pub(crate) fn back_to_gate(&mut self, id: &str, now: Time) {
        self.update(id, |g| {
            g.forget_readings();
            g.set("step", g.step_idx().saturating_sub(1));
            g.set("status", "gate");
            g.set("gate_since", now);
            if g.cur_step().is_some_and(|s| s.flag("hold")) {
                g.set("released", true);
            }
            let commit = text(get(g.get("look"), "commit"));
            if !commit.is_empty() {
                g.mark_reached(&commit, now);
            }
            g.del(&[
                "prompted_step",
                "paused",
                "park_reason",
                "parked_at",
                "parked_by",
                "done_ready_at",
                "idle_since",
            ]);
        });
    }

    /// Reject. Saving the feedback and rewinding the step are one write, so feedback cannot get lost.
    /// This cancels an errand. Without prompted_step, no earlier declaration can pass for one of the step.
    pub(crate) fn reject(
        &mut self,
        id: &str,
        to: usize,
        feedback: &str,
        config: &Config,
        now: Time,
        by: &Origin,
    ) {
        let Some(goal) = self.goal(id) else { return };
        let taken = self.taken_at(goal, to, config);
        for (other, commit) in self.started_from(id, to) {
            self.update(&other, |g| g.add_rejected_base(id, &commit, now));
        }
        self.update(id, |g| {
            let kept = g.holds(config.park_holds);
            let target = g.step(to).map_or("null".into(), |s| s.name());
            let from = g.step_name();
            g.instructions_to_feedback(&target);
            g.push(
                "feedback",
                json!({"step": target, "from": from, "text": feedback, "at": now,
                       "source": by.source, "via": by.via}),
            );
            let gate = g.watch_gate_name();
            g.drop_warnings(&gate);
            g.cancel_check();
            g.end_errand("cancelled", None, now);
            g.leave_stop();
            g.set("step", to);
            g.wait_turn(&kept, &taken);
            g.set("nudges", 0);
            g.del(&[
                "prompted_step",
                "gate_since",
                "released",
                "conditions",
                "look",
                "idle_since",
                "park_reason",
            ]);
            g.del_in("adopted", "note");
        });
    }

    /// The goals that have started from work of this one that a rejection back to `to` is about, or from another such
    /// goal. Each comes with the commit at which this one had reached the step that they waited for.
    fn started_from(&self, id: &str, to: usize) -> Vec<(String, String)> {
        let Some(rejected) = self.goal(id) else {
            return Vec::new();
        };
        // What passed a gate after it was there is still approved if the goal only goes back to a step after that. Without
        // a gate in between, the rejection can be about all that was done so far: the last work step is often one that
        // only tests. At a gate that is only for questions, nobody may have seen it.
        let is_meant = |at: usize| {
            let mut between = (at..rejected.step_idx()).filter_map(|i| rejected.step(i));
            to < at || !between.any(|step| step.is_gate() && !step.is_only_if_asked())
        };
        let directly = |goal: &Goal| {
            let after = strings(goal.get("after")).filter_map(|dep| {
                let (other, step) = dependency(&dep);
                let at = rejected.step_pos(step.filter(|_| other == id)?)?;
                let commit = get(get(rejected.get("reached"), step?), "commit").as_str()?;
                (is_meant(at) && !commit.is_empty()).then(|| (at, commit.to_string()))
            });
            // With several, the latest has the others in it.
            after.max_by_key(|(at, _)| *at).map(|(_, commit)| commit)
        };
        let mut found: Vec<(String, String)> = Vec::new();
        loop {
            let next = self.goals().iter().find_map(|goal| {
                let begun = goal.has_a_start() || goal.status() == Status::Launching;
                let new = goal.id() != id && found.iter().all(|(known, _)| known != goal.id());
                // With a base of its own, it only waits for the goals in `after`.
                if !begun || !new || goal.text("base").is_some() {
                    return None;
                }
                let through = || {
                    let mut after = strings(goal.get("after"));
                    after.find_map(|dep| {
                        let mut known = found.iter();
                        known.find(|(known, _)| known == dependency(&dep).0)
                    })
                };
                let commit = directly(goal).or_else(|| through().map(|(_, commit)| commit.clone()));
                Some((goal.id().to_string(), commit?))
            });
            match next {
                Some(next) => found.push(next),
                None => return found,
            }
        }
    }

    /// A goal starts for the first time, or with nothing left of an earlier start. What it starts from was not
    /// rejected since, unless another goal has brought that along.
    pub(crate) fn settle_rejected_bases(&mut self, id: &str, now: Time) {
        let Some(goal) = self.goal(id).filter(|g| !g.has_a_start()) else {
            return;
        };
        let after = strings(goal.get("after")).filter(|_| goal.text("base").is_none());
        let others = after.filter_map(|dep| self.goal(dependency(&dep).0));
        let brought = others.flat_map(Goal::rejected_bases);
        let brought: Vec<(String, String)> = brought
            .map(|(goal, commit)| (goal.into(), commit.into()))
            .collect();
        self.update(id, |g| {
            g.del(&["rejected_bases"]);
            for (goal, commit) in &brought {
                g.add_rejected_base(goal, commit, now);
            }
        });
    }

    /// The goals from whose rejected work this one has started, separated by commas, and whether new work can still come
    /// from all of them. One that went through to its end does not count any more: its new work is there to be merged.
    fn rejected_below(&self, goal: &Goal) -> Option<(String, bool)> {
        let is_done = |g: &Goal| matches!(g.status(), Status::Done { .. });
        // `done` by a person leaves no `done_at`, or one from before.
        let is_through =
            |g: &Goal| is_done(g) && g.int("done_at") >= g.int("marked_by_human_at").max(1);
        let bases = goal.rejected_bases().map(|(id, _)| (id, self.goal(id)));
        // One that is gone was removed by a person: cleaning up leaves those that others name in `after`.
        let left = bases.filter(|(_, other)| !other.is_some_and(is_through));
        let left: Vec<_> = left.collect();
        let names: Vec<&str> = left.iter().map(|(id, _)| *id).collect();
        let go_on = left
            .iter()
            .all(|(_, other)| other.is_some_and(|g| !is_done(g)));
        (!names.is_empty()).then(|| (names.join(", "), go_on))
    }

    /// What a person has to know before they approve a goal that was built on rejected work
    pub fn rejected_base_note(&self, goal: &Goal) -> Option<String> {
        let (names, go_on) = self.rejected_below(goal)?;
        let what = format!("it started from work of {names} that was rejected later");
        Some(match go_on {
            true => format!("{what}. Better approve it when {names} is done"),
            false => what,
        })
    }

    /// What `run` has to know at the end of a round, from one look at the queue
    pub fn outlook(&self, config: &Config) -> Outlook {
        let mut names: Vec<String> = self.goals().iter().map(|g| text(g.get("status"))).collect();
        // It gives up its resources then, and others may be able to go on.
        let goes_back = |g: &&Goal| g.goes_back_at().is_some();
        let human = |g: &&Goal| {
            matches!(g.status(), Status::Gate { .. } | Status::Park { .. })
                && !g.asks_conditions()
                && !goes_back(g)
        };
        let returning = self.goals().iter().filter(goes_back).count();
        let asking = self.goals().iter().filter(|g| g.asks_conditions()).count();
        let waiting = self.goals().iter().filter(human).count();
        // Whatever the goal does now, somebody has to see the end of the program. It may hold up others.
        let left = |g: &&Goal| g.check_run().is_some() && !g.is_active() && !g.has_errand();
        let checks = self.goals().iter().filter(left).count();
        // An errand for it begins, or a person hears why not.
        let wishes = self.goals().iter();
        let wishes = wishes
            .filter(|g| Reading::ALL.iter().any(|it| g.wished(*it).is_some()) && !g.has_errand())
            .count();
        names.sort();
        let groups = names.chunk_by(|a, b| a == b);
        let summary: Vec<String> = groups.map(|g| format!("{}={}", g[0], g.len())).collect();
        Outlook {
            busy: self.active()
                // There can be room on the disk again without a person.
                + self.with_room().claimable(config).len()
                + self.open_errands()
                + wishes
                + checks
                + asking
                + returning,
            waiting_for_a_person: waiting,
            summary: summary.join(" "),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Outlook {
    /// Goals, errands, also those that only read and have not begun, checks and conditions that get on without a person, also parked goals that go back to their
    /// gate
    pub busy: usize,
    /// The other goals at a gate, and the other parked ones
    pub waiting_for_a_person: usize,
    /// How many goals have each status: `done=2 gate=1`
    pub summary: String,
}

impl Goal {
    /// Has the worker been given a step or an errand that it has not ended?
    pub fn is_busy(&self) -> bool {
        matches!(self.status(), Status::Running { .. }) || self.errand_sent()
    }
    /// Does it take one of the slots for goals?
    pub(crate) fn is_active(&self) -> bool {
        matches!(self.status(), Status::Launching | Status::Running { .. })
    }
    /// Is something going on that ends without a person, and not only a wait?
    fn is_at_work(&self) -> bool {
        let check = self.running_check().is_some_and(|check| !check.stuck);
        self.is_active() || self.has_repair() || check
    }
    pub(crate) fn status_text(&self) -> String {
        text(self.get("status"))
    }
    /// `.key // "-"`, for a person
    pub(crate) fn or_dash(&self, key: &str) -> String {
        let value = self.get(key);
        if truthy(value) {
            text(value)
        } else {
            "-".into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_counts_from_the_newest_sign() {
        let goal = |value: Value| match value {
            Value::Object(map) => Goal(map),
            _ => unreachable!(),
        };
        let none = Sleeps::default();
        let asked = goal(json!({"id": "a", "started_at": 100}));
        assert_eq!(asked.silence(150, 160, &none), 10);
        assert_eq!(asked.silence(50, 160, &none), 60);
        let nudged = goal(json!({"id": "a", "started_at": 100, "nudged_at": 155}));
        assert_eq!(nudged.silence(150, 160, &none), 5);
        assert_eq!(nudged.silence(170, 160, &none), 0);
    }
}
