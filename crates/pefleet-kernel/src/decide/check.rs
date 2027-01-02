//! Checks: what happens between the declaration of a worker and the last answer about it. The record of that is
//! [`CheckRun`].

use super::round::Look;
use super::{Done, Work, stale};
use crate::config::{CHECK_LOST_MAX, CHECK_MOVES_MAX, CHECK_WAITS_MAX};
use crate::effect::{Effect, Refusal, What};
use crate::event::{Answer, Facts, Over};
use crate::json::{get, int};
use crate::queue::{Check, Goal, object_at};
use crate::status::{CheckRun, Phase, Time};
use crate::text::{brief, first_line};
use crate::times::ParkReason;
use serde_json::{Value, json};

/// What the caller has found after a check
pub(super) struct Checked<'a> {
    pub observation: Option<ParkReason>,
    pub id: &'a str,
    pub run: &'a str,
    /// For a new request
    pub token: &'a str,
    pub commit: &'a str,
    pub head: &'a str,
    pub uncommitted: usize,
    pub facts: &'a Facts,
}

pub(super) const GIT_IS_SILENT: &str = "git does not say at which commit the work is";

/// There was a commit, and now git names none. So nobody knows whether the work has changed.
fn is_silent(record: &CheckRun, commit: &str, head: &str) -> bool {
    let gone = |before: &str, now: &str| !before.is_empty() && now.is_empty();
    gone(&record.commit, commit) || gone(&record.head, head)
}

/// What a check has asked a person to look at, for the key `look`
fn asked_about(check: &str, message: &str, commit: &str, now: Time) -> Value {
    json!({"check": check, "text": brief(message).trim_end(), "commit": commit, "at": now})
}

/// The check that a record is about. `None` if a person has changed the checks of the goal.
fn named<'a>(checks: &'a crate::Duty, record: &CheckRun) -> Option<Check<'a>> {
    let check = checks.check(record.index);
    check.filter(|check| check.name == record.name)
}

impl Work<'_> {
    /// Write the record of a check that does not run.
    pub(super) fn put_check(&mut self, id: &str, phase: Phase, check: &CheckRun) {
        let phase = match phase {
            Phase::Later => "later",
            _ => "queued",
        };
        self.update(id, |g| {
            let mut record = json!({
                "phase": phase, "index": check.index, "name": check.name, "since": check.since,
                "commit": check.commit, "head": check.head, "token": g.get("token"),
            });
            if check.lost > 0 {
                record["lost"] = check.lost.into();
            }
            if let Some(gate) = &check.nothing_open {
                record["nothing_open"] = gate.as_str().into();
            }
            g.set("check_run", record);
        });
    }

    /// Write the record of a check whose program is about to run, and have it run.
    fn run_check(&mut self, id: &str, run: &str, index: usize, check: Check) {
        let name = check.name;
        let now = self.now;
        self.update(id, |g| {
            let holds = match g.has_errand() {
                true => g.needs_after_work(),
                false => g.needs(),
            };
            let token = g.get("token").clone();
            let record = g.object("check_run");
            for (key, value) in [
                ("phase", "running".into()),
                ("index", index.into()),
                ("name", name.into()),
                ("run", run.into()),
                ("token", token),
                ("started_at", now.into()),
                ("holds", holds.into()),
            ] {
                record.insert(key.into(), value);
            }
            // So that a change of the steps cannot change it while the program runs
            match check.exclusive {
                Some(exclusive) => record.insert("exclusive".into(), exclusive.into()),
                None => record.shift_remove("exclusive"),
            };
        });
        self.effects.push(Effect::RunCheck {
            goal: id.into(),
            run: run.into(),
            name: name.into(),
        });
    }

    /// The worker has met the conditions. The checks come next, or the goal moves on if it has none.
    pub(super) fn begin_checks(&mut self, id: &str, look: &Look) -> Done {
        let commit = look.commit()?;
        // With a declaration that asks nothing, the last answer only has to find that this is still so.
        let nothing_open = look.nothing_open()?;
        let duty = look.goal.duty();
        // It had nothing to do with the work, which is finished.
        self.update(id, |g| {
            g.del(&["dialog_since", "repair_offer"]);
            look.facts.branch.iter().for_each(|on| g.ended_on(on));
        });
        let Some(first) = duty.check(0) else {
            self.complete(id, nothing_open.as_deref(), commit);
            return Ok(());
        };
        let record = CheckRun {
            phase: Phase::Queued,
            index: 0,
            name: first.name.into(),
            since: self.now,
            commit: commit.into(),
            head: look.head()?.into(),
            run: String::new(),
            started_at: 0,
            holds: Vec::new(),
            cancelled: false,
            lost: 0,
            stuck: false,
            nothing_open,
            exclusive: None,
        };
        self.put_check(id, Phase::Queued, &record);
        Ok(())
    }

    /// Two processes can both want to start it. The record decides who does.
    pub fn start_check(&mut self, id: &str, run: &str, facts: &Facts) -> Done {
        let goal = self.queue.goal(id).ok_or_else(|| stale(id))?.clone();
        let queued = goal.check_run().filter(|c| c.phase == Phase::Queued);
        let record = queued.ok_or_else(|| stale(id))?;
        let duty = goal.duty();
        let Some(check) = named(&duty, &record) else {
            self.forget_changed(id);
            return Ok(());
        };
        // Another process has begun one with this name in the meantime. It stays due.
        if check
            .exclusive
            .is_some_and(|name| self.queue.uses_exclusive(name).is_some())
        {
            return Ok(());
        }
        let look = Look {
            goal: &goal,
            facts,
            config: self.config,
            sleeps: self.queue.sleeps(),
            now: self.now,
        };
        // It may have waited for long.
        let (commit, head) = (look.commit()?, look.head()?);
        if is_silent(&record, commit, head) {
            self.put_off(id, record, GIT_IS_SILENT);
            return Ok(());
        }
        if record.commit != commit || record.head != head {
            self.work_changed(id, &record);
            return Ok(());
        }
        self.run_check(id, run, record.index, check);
        Ok(())
    }

    /// `accept` runs the checks of a parked goal one by one, and decides after the last one.
    pub fn start_accepting(&mut self, id: &str, run: &str, index: usize) -> Done {
        let goal = self.parked(id)?;
        self.not_checked(goal)?;
        self.resources_free(goal)?;
        let duty = goal.duty();
        let check = duty.check(index);
        let check = check.ok_or_else(|| Refusal::no(format!("{id} has no check {index}")))?;
        // This one and those after it, so that no check runs for nothing
        let mut used = (index..).map_while(|i| duty.check(i)).filter_map(|later| {
            let name = later.exclusive?;
            Some((later.name, name, self.queue.uses_exclusive(name)?))
        });
        if let Some((needs, name, user)) = used.next() {
            let other = user.running_check().map(|c| c.name).unwrap_or_default();
            return Err(Refusal::no(format!(
                "the check {other} of {} uses {name}, which the check {needs} needs alone. Try again when it has ended",
                user.id()
            )));
        }
        let now = self.now;
        self.update(id, |g| {
            g.set("check_run", json!({"since": now}));
            g.is_looked_at(now);
        });
        self.run_check(id, run, index, check);
        Ok(())
    }

    /// The record of a run, if the goal still has it
    fn record_of(&self, id: &str, run: &str) -> Result<(Goal, CheckRun), Refusal> {
        let goal = self.queue.goal(id).ok_or_else(|| stale(id))?;
        let record = goal.running_check().filter(|check| check.run == run);
        Ok((goal.clone(), record.ok_or_else(|| stale(id))?))
    }

    /// Each check can send the worker back once per attempt at the step.
    pub fn check_answered(&mut self, checked: &Checked, answer: Answer, message: &str) -> Done {
        let id = checked.id;
        let (goal, record) = self.record_of(id, checked.run)?;
        let name = &*record.name;
        // The program has ended, whatever its answer is worth.
        self.update(id, |g| g.del(&["check_run"]));
        let wanted = !record.cancelled && goal.is_busy();
        self.log_end(id, name, answer, message, wanted);
        if !wanted {
            return Ok(());
        }
        let duty = goal.duty();
        let Some(check) = named(&duty, &record) else {
            self.forget_changed(id);
            return Ok(());
        };
        let look = Look {
            goal: &goal,
            facts: checked.facts,
            config: self.config,
            sleeps: self.queue.sleeps(),
            now: self.now,
        };
        // The worker may have asked between the last round and the answer.
        if let Some(asked) = look.human_decision()? {
            self.give_up(id, &asked, false, ParkReason::WorkerRequest);
            return Ok(());
        }
        if is_silent(&record, checked.commit, checked.head) {
            self.put_off(id, record, GIT_IS_SILENT);
            return Ok(());
        }
        let moved = record.commit != checked.commit || record.head != checked.head;
        if moved || (checked.uncommitted > 0 && look.active_since(record.since)?) {
            self.work_changed(id, &record);
            return Ok(());
        }
        // There were none when the checks began, and the worker has done nothing since.
        if checked.uncommitted > 0 && answer != Answer::Later {
            let count = checked.uncommitted;
            self.log(format!(
                "WARN {id}: after the check {name} the worktree has changes that git does not ignore: {count}"
            ));
        }

        let state = get(goal.get("check_state"), name);
        let (sent, waits) = (*get(state, "sent") == true, int(get(state, "waits")));
        let now = self.now;
        match answer {
            Answer::Fix if !sent => {
                // A new token, because the declaration that was just checked is still on the screen.
                self.use_token(id, checked.token)?;
                self.update(id, |g| {
                    g.set("nudges", 0);
                    g.object("check_state")
                        .insert(name.into(), json!({"sent": true}));
                    g.del(&["idle_since", "nudged_at", "command_wait"]);
                });
                let first = first_line(message);
                self.log(format!("CHECK {id}: {name} asks for a fix: {first}"));
                let text = format!(
                    "You declared completion, but a check found something to fix. Fix it, then declare completion again.\n\n{message}"
                );
                self.send(id, What::Fix, &text);
                return Ok(());
            }
            Answer::Fix if !check.warns => {
                let why = format!("the check {name} still fails: {}", brief(message));
                self.give_up(id, &why, true, ParkReason::CheckFailed);
                return Ok(());
            }
            Answer::Fix => {
                self.update(id, |g| g.warn(name, message, now));
                let first = first_line(message);
                self.log(format!(
                    "WARN {id}: going on although the check {name} fails: {first}"
                ));
            }
            Answer::Fine => {}
            Answer::Person => {
                let why = format!("the check {name} needs a person: {}", brief(message));
                self.give_up(
                    id,
                    &why,
                    true,
                    checked
                        .observation
                        .filter(|code| ParkReason::CHECK_OBSERVATIONS.contains(code))
                        .unwrap_or(ParkReason::CheckPerson),
                );
                // A failed errand leaves the goal where it is.
                if !goal.has_errand() {
                    let asked = asked_about(name, message, &record.commit, now);
                    self.update(id, |g| g.set("look", asked.clone()));
                }
                return Ok(());
            }
            Answer::Broken => {
                let why = format!("cannot use the check {name}: {}", brief(message));
                self.give_up(id, &why, true, ParkReason::CheckBroken);
                return Ok(());
            }
            Answer::Later => {
                self.put_off(id, record, message);
                return Ok(());
            }
        }
        // Only answers put off in a row count.
        if waits != 0 {
            self.update(id, |g| {
                object_at(g.object("check_state"), name).shift_remove("waits");
            });
        }
        let index = record.index + 1;
        match duty.check(index) {
            Some(next) => {
                let next = CheckRun {
                    index,
                    name: next.name.into(),
                    lost: 0,
                    ..record
                };
                self.put_check(id, Phase::Queued, &next);
            }
            // The commit that was checked. The branch is still there.
            None => {
                // Its worker can have thought of a question during the checks, and have written a card.
                let nothing_open = match record.nothing_open {
                    Some(_) => look.nothing_open()?,
                    None => None,
                };
                self.complete(id, nothing_open.as_deref(), &record.commit);
            }
        }
        Ok(())
    }

    /// What a check says although it passes, or although nobody needs its answer any more. It may have changed
    /// something, and nothing else would show that.
    fn log_end(&mut self, id: &str, name: &str, answer: Answer, message: &str, wanted: bool) {
        let first = first_line(message);
        if !first.is_empty() && (answer == Answer::Fine || !wanted) {
            self.log(format!("CHECK {id}: {name}: {first}"));
        }
        if !wanted {
            self.log(format!(
                "INFO {id}: the check {name} has ended. Nobody needs its answer any more"
            ));
        }
    }

    /// The next round asks this check again, but not for ever.
    fn put_off(&mut self, id: &str, record: CheckRun, message: &str) {
        let name = &*record.name;
        let state = get(self.goal(id).get("check_state"), name);
        let waits = int(get(state, "waits")) + 1;
        self.update(id, |g| {
            object_at(g.object("check_state"), name).insert("waits".into(), waits.into());
        });
        if waits <= 1 {
            let first = first_line(message);
            self.log(format!("CHECK {id}: {name} cannot tell yet: {first}"));
        }
        if waits >= CHECK_WAITS_MAX {
            let message = brief(message);
            let why = format!("the check {name} could not answer {waits} times: {message}");
            self.give_up(id, &why, true, ParkReason::CheckWaitLimit);
            return;
        }
        let again = CheckRun { lost: 0, ..record };
        self.put_check(id, Phase::Later, &again);
    }

    /// An answer stands for the commit at which the first check of this pass began. The goal is plain `running`
    /// again, and the next round looks at it as always.
    fn work_changed(&mut self, id: &str, record: &CheckRun) {
        // Checks take nothing from the time of the worker, so it has as much left as when they began.
        let sleeps = self.queue.sleeps();
        let spent = sleeps.awake(self.goal(id).int("started_at"), record.since);
        let started_at = sleeps.back(self.now, spent);
        let moves = self.goal(id).int("check_moves") + 1;
        self.update(id, |g| {
            g.del(&["check_run"]);
            g.set("check_moves", moves);
            g.set("started_at", started_at);
        });
        if moves >= CHECK_MOVES_MAX {
            let why = format!("its work has changed {moves} times while it was checked");
            return self.give_up(id, &why, true, ParkReason::CheckWorkChanged);
        }
        self.log(format!(
            "CHECK {id}: its work has changed while it was checked, so the checks begin again"
        ));
    }

    fn forget_changed(&mut self, id: &str) {
        self.update(id, |g| g.del(&["check_run"]));
        self.log(format!(
            "CHECK {id}: the list of its checks has changed, so they begin again"
        ));
    }

    pub fn check_over(&mut self, id: &str, run: &str, why: &Over) -> Done {
        let (goal, record) = self.record_of(id, run)?;
        let name = &*record.name;
        let wanted = !record.cancelled && goal.is_busy();
        match why {
            Over::Stuck(_) if record.stuck => {}
            Over::Stuck(group) => {
                let group = group.map_or("unknown".into(), |group| group.to_string());
                let why = format!(
                    "the check {name} has lost its pefleet and does not end. End by hand whatever still uses check-runs/{run}.lock (process group {group})"
                );
                self.update(id, |g| {
                    g.object("check_run").insert("stuck".into(), true.into());
                });
                if wanted {
                    self.give_up(id, &why, true, ParkReason::CheckStuck);
                } else {
                    self.log(format!("WARN {id}: {why}"));
                    self.notify(format!("pefleet: {id} needs a person"), why);
                }
            }
            Over::Stopped if wanted => self.put_check(id, Phase::Queued, &record),
            Over::Crashed if wanted => {
                let lost = record.lost + 1;
                if lost >= CHECK_LOST_MAX {
                    let why = format!(
                        "the answer of the check {name} was lost {lost} times, because pefleet ended or could not write it. The check may be the reason"
                    );
                    self.update(id, |g| g.del(&["check_run"]));
                    self.give_up(id, &why, true, ParkReason::CheckLost);
                    return Ok(());
                }
                self.log(format!(
                    "INFO {id}: the answer of the check {name} is lost, because pefleet ended or could not write it. It begins again"
                ));
                self.put_check(id, Phase::Queued, &CheckRun { lost, ..record });
            }
            // From here on, it was cancelled or belongs to `accept`, so nobody runs it again.
            Over::Answered {
                answer,
                message,
                commit,
            } => {
                let asked = asked_about(name, message, commit, self.now);
                self.update(id, |g| {
                    g.del(&["check_run"]);
                    // The work may have changed since the goal was parked, and then there is more to look at.
                    if *answer == Answer::Person && !g.get("look").is_null() {
                        g.set("look", asked.clone());
                    }
                });
                self.log_end(id, name, *answer, message, !record.cancelled);
            }
            Over::Stopped | Over::Crashed => {
                self.update(id, |g| g.del(&["check_run"]));
                self.log(format!(
                    "INFO {id}: the answer of the check {name} is lost, because pefleet ended or could not write it. The check may have done its work"
                ));
            }
        }
        // It may have taken long, and the person who uses `accept` is still there.
        let now = self.now;
        self.update(id, |g| g.is_looked_at(now));
        Ok(())
    }

    /// Refuse what would disturb a check whose program may be alive.
    pub(super) fn not_checked(&self, goal: &Goal) -> Done {
        match goal.running_check() {
            None => Ok(()),
            Some(check) => Err(Refusal::no(format!(
                "the check {} of {} still runs. Try again when it has ended",
                check.name,
                goal.id()
            ))),
        }
    }
}
