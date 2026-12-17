//! Conditions: programs that can open a gate in the place of a person, for one commit. The record of that is
//! [`Conditions`].
//!
//! Whatever is missing, has changed or is not clear leads to a person. Nothing is asked twice.

use super::check::GIT_IS_SILENT;
use super::round::Look;
use super::{Done, Work, stale};
use crate::effect::{Effect, Refusal};
use crate::event::{Answer, CheckResult, Facts, Origin};
use crate::json::{items, same};
use crate::problems::is_condition;
use crate::queue::{Goal, Stamp};
use crate::status::{Conditions, Status};
use crate::text::first_line;
use serde_json::{Value, json};

/// What the caller has found out after it ran the conditions
pub(super) struct Answered<'a> {
    pub id: &'a str,
    /// Which stop this is about, and which process has asked
    pub gate: &'a str,
    pub since: &'a Value,
    pub sender: u32,
    pub answers: &'a [CheckResult],
    pub commit: &'a str,
    pub head: &'a str,
    /// `None` if git does not say
    pub uncommitted: Option<usize>,
}

/// Why a gate is up to a person, and the condition that says so, if it was one
struct Objection {
    name: Option<String>,
    why: String,
}

impl Objection {
    fn of(why: impl Into<String>) -> Objection {
        Objection {
            name: None,
            why: why.into(),
        }
    }
    fn by(name: &str, why: &str) -> Objection {
        Objection {
            name: Some(name.into()),
            why: why.into(),
        }
    }
}

/// What a condition says goes into the log and into `list`, so it has to be one short line.
fn said(message: &str) -> String {
    first_line(message).trim().chars().take(300).collect()
}

/// What all conditions say, for the record
fn all_said(answers: &[CheckResult]) -> String {
    let all = answers.iter().map(|answer| match said(&answer.message) {
        words if words.is_empty() => answer.name.clone(),
        words => format!("{}: {words}", answer.name),
    });
    all.collect::<Vec<_>>().join("; ")
}

impl Work<'_> {
    /// A goal has come to a gate. If the gate has conditions, the next round asks them before a person hears of it.
    pub(super) fn arrive_at_gate(&mut self, id: &str) {
        self.update(id, |g| g.del(&["conditions"]));
        let goal = self.goal(id);
        if goal.approve_if().is_empty() {
            return self.announce_gate(id);
        }
        match self.obstacle(goal) {
            Some(why) => self.leave_to_person(id, Objection::of(why)),
            None => self.put_conditions(id, &json!({"state": "due"})),
        }
    }

    /// Write the record for the present stop.
    fn put_conditions(&mut self, id: &str, more: &Value) {
        self.update(id, |g| {
            let mut record = json!({"gate": g.step_name(), "since": g.get("gate_since")});
            for (key, value) in more.as_object().into_iter().flatten() {
                record[key] = value.clone();
            }
            g.set("conditions", record);
        });
    }

    fn leave_to_person(&mut self, id: &str, objection: Objection) {
        let mut record = json!({"state": "person"});
        if let Some(name) = objection.name {
            record["name"] = name.into();
        }
        record["why"] = objection.why.into();
        self.put_conditions(id, &record);
        self.announce_gate(id);
    }

    /// Why the conditions of the gate do not count for this goal, whatever they say. Asked on arrival, before they
    /// run and after that, because a person can change all of it in between.
    fn obstacle(&self, goal: &Goal) -> Option<String> {
        let names = goal.approve_if();
        let warned = goal.warned();
        if names.is_empty() {
            Some("the gate has no conditions any more".into())
        } else if !self.config.approve_if {
            Some("the settings turn conditions off".into())
        } else if goal.needs_review(self.config) {
            Some("the gate needs a finished review".into())
        } else if let Some(look) = goal.look_again() {
            Some(look)
        } else if goal.asks_person() {
            Some("a person wants to decide".into())
        } else if !items(goal.get("feedback")).is_empty() {
            Some("it has been rejected before".into())
        } else if !warned.is_empty() {
            Some(warned)
        } else if goal.reached_commit().is_empty() {
            Some("nobody knows at which commit it has arrived".into())
        } else {
            // `add` refuses such a name, but a person can write it into the queue. Other extensions may do more than
            // answer, and trunk/land would land the work.
            let wrong = names.iter().find(|name| !is_condition(name));
            wrong.map(|name| format!("{name} is not the name of a condition"))
        }
    }

    /// Two processes can both want to ask. The record decides who does.
    pub fn ask_conditions(&mut self, id: &str, seen: &Stamp, sender: u32, facts: &Facts) -> Done {
        self.unmoved(id, seen)?;
        let goal = self.goal(id).clone();
        if goal.conditions() != Some(Conditions::Due) {
            return Err(stale(id));
        }
        if let Some(why) = self.obstacle(&goal) {
            self.leave_to_person(id, Objection::of(why));
            return Ok(());
        }
        let look = Look {
            goal: &goal,
            facts,
            config: self.config,
            sleeps: self.queue.sleeps(),
            now: self.now,
        };
        let (commit, head) = (look.commit()?, look.head()?);
        if commit.is_empty() || head.is_empty() {
            self.leave_to_person(id, Objection::of(GIT_IS_SILENT));
            return Ok(());
        }
        if commit != goal.reached_commit() {
            self.leave_to_person(id, Objection::of("its branch has moved since it arrived"));
            return Ok(());
        }
        let record = json!({
            "state": "asking", "commit": commit, "head": head, "sender": sender, "at": self.now,
        });
        self.put_conditions(id, &record);
        self.effects.push(Effect::RunConditions {
            goal: id.into(),
            names: goal.approve_if(),
        });
        Ok(())
    }

    /// One of the two ways in which a gate opens without a person and without a verdict. The other one is an answer of
    /// the follower.
    pub fn conditions_answered(&mut self, answered: &Answered) -> Done {
        let id = answered.id;
        let goal = self.queue.goal(id).ok_or_else(|| stale(id))?.clone();
        let Some(Conditions::Asking {
            commit,
            head,
            sender,
            ..
        }) = goal.conditions()
        else {
            return Err(stale(id));
        };
        let ours = sender == answered.sender
            && goal.step_name() == answered.gate
            && same(goal.get("gate_since"), answered.since);
        if !ours {
            return Err(stale(id));
        }
        match self.objection(&goal, answered, &commit, &head) {
            Some(objection) => self.leave_to_person(id, objection),
            None => {
                let by = Origin::conditions(&goal.approve_if());
                self.open(&goal, &commit, &by, &all_said(answered.answers));
            }
        }
        Ok(())
    }

    /// `commit` and `head` are those of the record. They are what the conditions were asked about.
    fn objection(
        &self,
        goal: &Goal,
        answered: &Answered,
        commit: &str,
        head: &str,
    ) -> Option<Objection> {
        if let Some(why) = self.obstacle(goal) {
            return Some(Objection::of(why));
        }
        let answers = answered.answers;
        if let Some(no) = answers.iter().find(|a| a.answer != Answer::Fine) {
            let why = said(&no.message);
            let why = if why.is_empty() {
                "it does not say why"
            } else {
                &why
            };
            return Some(Objection::by(&no.name, why));
        }
        // The list as it is now
        let names = goal.approve_if();
        let silent = |name: &&String| !answers.iter().any(|a| a.name == **name);
        if let Some(name) = names.iter().find(silent) {
            let why = "there is no answer. Either pefleet has ended, or the list of conditions has changed";
            return Some(Objection::by(name, why));
        }
        if answered.commit.is_empty() || answered.head.is_empty() {
            return Some(Objection::of(GIT_IS_SILENT));
        }
        if answered.commit != commit || answered.head != head || goal.reached_commit() != commit {
            return Some(Objection::of(
                "its work has changed while the conditions were asked",
            ));
        }
        match answered.uncommitted {
            Some(0) => None,
            Some(count) => Some(Objection::of(format!("uncommitted changes: {count}"))),
            None => Some(Objection::of(
                "git does not say whether there are uncommitted changes",
            )),
        }
    }

    /// Open a gate without a person and without a verdict. `commit` is what the answer was about, and where the branch
    /// is. `said` is why, for the record.
    pub(super) fn open(&mut self, goal: &Goal, commit: &str, by: &Origin, said: &str) {
        let (id, label) = (goal.id(), goal.step_label());
        let more = json!({"commit": commit, "base": goal.get("base_commit"), "said": said});
        let now = self.now;
        self.queue.approve(id, self.config, now, by, &more);
        // This commit and no later one. Whoever takes the work further can see what came after it.
        self.update(id, |g| g.mark_reached(commit, now));
        let short: String = commit.chars().take(7).collect();
        self.log(format!(
            "OPEN {id}: {label} without a person at {short} ({said})"
        ));
        match self.goal(id).status() {
            // The same round goes on with it.
            Status::Waiting { .. } => {}
            _ => self.after_advance(id),
        }
    }

    /// From now on, no gate of this goal opens by itself. There is no way back: whoever has looked can approve.
    pub fn ask_person(&mut self, id: &str) -> Done {
        let Some(goal) = self.queue.goal(id) else {
            return Err(Refusal::no(format!("no such goal: {id}")));
        };
        let (is_new, asks) = (!goal.asks_person(), goal.asks_conditions());
        let is_done = matches!(goal.status(), Status::Done { .. });
        let opened = goal.opened();
        if is_new {
            self.update(id, |g| g.set("ask_person", true));
            self.log(format!(
                "MARK {id}: a person decides at each of its gates from now on"
            ));
        }
        if asks {
            let why = "a person wants to decide";
            self.leave_to_person(id, Objection::of(why));
        }
        self.reply(format!("{id}: a person decides at each gate from now on"));
        for (gate, source) in &opened {
            self.reply(format!(
                "{id}: {gate} has already opened without a person ({source})"
            ));
        }
        if !opened.is_empty() && !is_done {
            self.reply(format!(
                "{id}: use done to keep it from going any further, for example from landing. That does not stop what is already running"
            ));
        }
        Ok(())
    }

    /// What a command says when the next round asks the conditions of the gate to which it has brought a goal
    pub(super) fn reply_if_due(&mut self, id: &str) {
        let goal = self.goal(id);
        if goal.conditions() == Some(Conditions::Due) {
            let gate = goal.step_label();
            self.reply(format!(
                "{id}: the next round asks the conditions of {gate} (use run or tick if no daemon is running)"
            ));
        }
    }
}
