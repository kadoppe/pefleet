//! What people decide, with a command or through a verdict from outside

use super::round::Look;
use super::{Done, Work};
use crate::effect::{Kind, Need, Refusal, What};
use crate::event::{Answer, By, CheckResult, Facts, Origin, Stop};
use crate::json::{self, get};
use crate::queue::{Check, Goal, Reading, Stamp};
use crate::review::{Pass, Reviews, State, short};
use crate::rules::dependency;
use crate::status::Status;
use crate::text;
use crate::waits::{Wait, in_words};
use serde_json::json;

const ANYWAY: &str = "(use done to finish it anyway, or continue to resume the work)";

/// Conditions and the follower have events of their own, which say for which commit they agree.
const NOT_SO: &str = "conditions and followers cannot approve or reject like a person";

/// A yes of a person or of a verdict
pub(super) struct Approval<'a> {
    pub id: &'a str,
    /// What the worker gets with its next step, or nothing
    pub said: &'a str,
    pub by: &'a Origin,
    pub stop: Option<&'a Stop>,
    pub commit: &'a str,
    pub reviews: Option<&'a Reviews>,
    pub without_review: bool,
}

impl Work<'_> {
    /// Is the goal stopped where a verdict from outside says? Checked so that a verdict does not count for a
    /// later visit to the same gate.
    pub(super) fn at_stop(&self, id: &str, stop: Option<&Stop>) -> Done {
        let Some(goal) = self.queue.goal(id) else {
            return Err(Refusal::no(format!("unknown goal: {id}")));
        };
        if !matches!(goal.status(), Status::Gate { .. }) {
            let status = goal.status_text();
            return Err(Refusal::no(format!(
                "{id} is not stopped at a gate (status: {status})"
            )));
        }
        let (gate, stop) = (
            goal.step_name(),
            stop.ok_or(Refusal::no("gate is missing"))?,
        );
        if gate != stop.gate {
            return Err(Refusal::no(format!(
                "{id} is stopped at another gate ({gate})"
            )));
        }
        if !json::same(json::alt(goal.get("gate_since"), &0.into()), &stop.since) {
            let why = format!("outdated verdict (not for the current stop of {id})");
            return Err(Refusal::no(why));
        }
        if goal.get("gate_since").is_null() {
            // The check above takes a missing time for 0, but a verdict never counts for such a stop.
            let why = format!("{id} changed just before the verdict was applied");
            return Err(Refusal::no(why));
        }
        Ok(())
    }

    /// Is the goal still at this gate, or parked in this step, since the same time? Only for what a person says, because a
    /// verdict of another program names a gate.
    fn still_stopped(&self, id: &str, stop: &Stop) -> Done {
        let goal = self.queue.goal(id);
        let since = goal.and_then(|goal| match goal.status() {
            Status::Gate { since, .. } => since,
            Status::Park { .. } => goal.time("parked_at"),
            _ => None,
        });
        let is_there = goal.is_some_and(|goal| goal.step_name() == stop.gate)
            && since.is_some_and(|since| json::same(&since.into(), &stop.since));
        match is_there {
            true => Ok(()),
            false => Err(Refusal::no(format!(
                "{id} has moved since, so nothing was done"
            ))),
        }
    }

    /// Is the branch still at the commit that was looked at, if the answer names one? If nobody knows where the branch
    /// is, the answer does not count either.
    fn at_commit(id: &str, stop: Option<&Stop>, now: &str) -> Done {
        let Some(seen) = stop.and_then(|stop| stop.commit.as_deref()) else {
            return Ok(());
        };
        if now.is_empty() {
            return Err(Refusal::no(format!(
                "nobody knows at which commit the branch of {id} is, and the verdict is for {seen}"
            )));
        }
        if seen != now {
            return Err(Refusal::no(format!(
                "the work of {id} has changed since: the verdict is for commit {seen}, and the branch is at {now}"
            )));
        }
        Ok(())
    }

    /// Open a gate. What the person says with it is kept for the next step that a worker does, in the same write.
    pub fn approve(&mut self, approval: &Approval) -> Done {
        let Approval {
            id,
            said,
            by,
            stop,
            commit,
            ..
        } = *approval;
        match by.kind() {
            By::Person => {}
            By::Verdict(_) => self.at_stop(id, stop)?,
            By::Conditions | By::Follower => return Err(Refusal::no(NOT_SO)),
        }
        let at_gate = |g: &&Goal| matches!(g.status(), Status::Gate { .. });
        let Some(goal) = self.queue.goal(id).filter(at_gate) else {
            return Err(Refusal::no(format!("{id} is not waiting at a gate")));
        };
        if goal.has_errand() {
            let watcher = json::text(get(goal.get("errand"), "watcher"));
            let what = match goal.reading() {
                Some(Reading::Card) => "is writing the card for this gate".into(),
                Some(Reading::Question) => "is answering a question about the work".into(),
                None => {
                    format!("is on an errand from {watcher}, which may still change the result")
                }
            };
            return Err(Refusal {
                // A verdict from outside is kept until the errand has ended.
                kind: match by.kind() {
                    By::Verdict(_) => Kind::Wait,
                    By::Person | By::Conditions | By::Follower => Kind::No,
                },
                text: format!(
                    "the worker of {id} {what}. Approve when it has ended (see list), or reject to cancel it"
                ),
            });
        }
        // After the errand, which can still change the commit
        Self::at_commit(id, stop, commit)?;
        if goal.reviewing_repair()
            && ((by.kind() != By::Person
                && !(by.is_inbox() && stop.and_then(|s| s.commit.as_deref()) == Some(commit)))
                || commit.is_empty()
                || commit != goal.reached_commit()
                || goal.get("step_repair")["head"] == commit
                || goal.get("step_repair")["approved"] == commit)
        {
            return Err(Refusal::no(
                "A repaired change needs personal approval of the revised commit that reached review.",
            ));
        }
        let pass = self.reviewed(goal, approval)?;
        let (label, gate) = (goal.step_label(), goal.step_name());
        let next = goal.next_work();
        if next.is_none() && !said.is_empty() {
            return Err(Refusal::no(format!(
                "{id} has no step for a worker after {label}, so nobody would read your text. Nothing was approved. Use approve without a text, or reject to have something changed"
            )));
        }
        let rejected = self.queue.rejected_base_note(goal);
        let last = goal.step_idx() + 1 >= goal.step_count();
        let now = self.now;
        // The goal ends here, and the commit that it ends with tells whether it has built something.
        if last && !commit.is_empty() {
            self.update(id, |g| g.mark_passed(&gate, commit, now));
        }
        self.queue.approve(id, self.config, now, by, &pass.record());
        self.update(id, |g| {
            g.mark_reached(commit, now);
            if let Some(next) = next {
                g.instruct(next, said, now);
            }
        });
        self.log(match by.kind() {
            By::Person | By::Conditions | By::Follower => {
                let how = match &pass {
                    Pass::Without if commit.is_empty() => " without a review".into(),
                    Pass::Without => format!(" without a review at {}", short(commit)),
                    Pass::Free | Pass::Reviewed { .. } => String::new(),
                };
                format!("APPROVE {id}: approved {label}{how}")
            }
            By::Verdict(file) => {
                let source = &by.source;
                format!("VERDICT {id}: approved gate {gate} (by {source}, {file})")
            }
        });
        if approval.without_review && pass != Pass::Without {
            self.reply(format!(
                "{id}: --without-review was not needed, so nothing is written down about it"
            ));
        }
        if let Some(rejected) = rejected.filter(|_| by.kind() == By::Person) {
            self.reply(format!(
                "{id}: {rejected}. If a check stops it for that, read why before you use accept"
            ));
        }
        match self.goal(id).status() {
            Status::Waiting { .. } if by.kind() == By::Person => self.reply_next_round(id),
            Status::Waiting { .. } => {}
            _ => {
                self.after_advance(id);
                if by.kind() == By::Person {
                    self.reply_if_due(id);
                }
            }
        }
        if let Some(next) = next.filter(|_| by.kind() == By::Person) {
            self.reply_who_reads(id, next, said);
        }
        Ok(())
    }

    /// Does the gate need a review, and is there one of this work?
    fn reviewed(&self, goal: &Goal, approval: &Approval) -> Result<Pass, Refusal> {
        let Approval {
            by,
            stop,
            commit,
            without_review,
            ..
        } = *approval;
        if let Some(pass) = goal.passes_unseen(self.config, by, stop, commit) {
            return Ok(pass);
        }
        let reviews = approval.reviews.ok_or(Refusal::need(Need::Reviews))?;
        let passed = reviews.allow(goal.id(), by, commit, without_review);
        passed.map_err(|missing| Refusal {
            // A verdict is tried again once git answers.
            kind: match (by.kind(), missing.state) {
                (By::Verdict(_), State::Silent) => Kind::Wait,
                _ => Kind::No,
            },
            text: missing.text,
        })
    }

    /// Say which step gets the text that came with an approval, and that older ones for it are still there. They can be
    /// from before a rejection.
    fn reply_who_reads(&mut self, id: &str, step: usize, said: &str) {
        let goal = self.goal(id);
        let label = goal.label_of(step);
        let later = match goal.step_idx() == step {
            true => "",
            false => ", which comes after another gate",
        };
        let older = goal.instructions_for(step);
        let older = older.iter().any(|it| it != said);
        if !said.is_empty() {
            self.reply(format!(
                "{id}: the worker gets your text with step {label}{later}"
            ));
        }
        if older {
            self.reply(format!(
                "{id}: with step {label}, the worker also gets what you said before, because it has not arrived yet"
            ));
        }
    }

    pub fn tell(&mut self, id: &str, text: &str, to: Option<&str>, commit: &str) -> Done {
        let goal = self.goal(id);
        if text.trim().is_empty() {
            return Err(Refusal::no("give the worker some instructions"));
        }
        if goal.has_errand() || goal.check_run().is_some() || goal.waits_for_reset().is_some() {
            return Err(Refusal::no(format!(
                "{id}: wait for the errand, check or usage limit to end"
            )));
        }
        match goal.status() {
            Status::Running { .. } if to.is_none() => {
                self.effects.push(crate::Effect::Instruct {
                    goal: id.into(),
                    text: text.into(),
                });
                return Ok(());
            }
            Status::Running { .. } => return Err(Refusal::no("--to is only for a done goal")),
            Status::Done { .. } => {}
            _ => return Err(Refusal::no(format!("{id} is neither running nor done"))),
        }
        let Some(to) = to else {
            return Err(Refusal::no(format!(
                "{id} is done. Choose a work step with --to STEP"
            )));
        };
        if !goal.get("cleaning").is_null() || goal.tidied() {
            return Err(Refusal::no(format!("{id}: cleaning up has not finished")));
        }
        let position = goal
            .step_pos(to)
            .filter(|i| *i <= goal.step_idx() && goal.step(*i).is_some_and(|step| step.is_work()))
            .ok_or_else(|| {
                Refusal::no(format!(
                    "{to} is not a work step at or before the current one"
                ))
            })?;
        let by = Origin {
            source: "human".into(),
            via: "cli".into(),
        };
        self.update(id, |g| {
            g.turn_down(commit);
            g.del(&["done_at", "cleaned_at", "kept"]);
        });
        self.queue
            .reject(id, position, text, self.config, self.now, &by);
        let clashes =
            crate::problems::branch_clashes(&self.queue.to_json(), &self.config.branch_prefix);
        if !clashes.is_empty() {
            return Err(Refusal::problems(&clashes));
        }
        self.log(format!("TELL {id}: reopened at {to}"));
        self.reply(format!("{id}: the next round resumes {to} with your feedback (use run or tick if no daemon is running)"));
        self.reply_limit(id);
        Ok(())
    }

    pub fn reject(
        &mut self,
        id: &str,
        feedback: &str,
        to: Option<&str>,
        by: &Origin,
        stop: Option<&Stop>,
        commit: &str,
    ) -> Done {
        match by.kind() {
            // A person who names the stop has seen the goal there, for example parked, and means that one.
            By::Person if let Some(stop) = stop => self.still_stopped(id, stop)?,
            By::Person => {}
            By::Verdict(_) => self.at_stop(id, stop)?,
            By::Conditions | By::Follower => return Err(Refusal::no(NOT_SO)),
        }
        Self::at_commit(id, stop, commit)?;
        let stopped = |g: &&Goal| matches!(g.status(), Status::Gate { .. } | Status::Park { .. });
        let Some(goal) = self.queue.goal(id).filter(stopped) else {
            let status = self.queue.goal(id).map_or("none".into(), Goal::status_text);
            let why = format!("{id} is neither at a gate nor parked (status: {status})");
            return Err(Refusal::no(why));
        };
        let gate = goal.step_name();
        let to = to.filter(|to| !to.is_empty());
        let position = match to {
            Some(to) => goal
                .step_pos(to)
                .filter(|i| *i <= goal.step_idx() && goal.step(*i).is_some_and(|s| s.is_work())),
            None => goal.agent_idxs_before(goal.step_idx()).pop(),
        };
        let Some(position) = position else {
            return Err(Refusal::no(match (to, by.kind()) {
                (to, By::Verdict(_)) => {
                    let to = to.unwrap_or("(not given)");
                    format!("not a work step at or before the current one: {to}")
                }
                (Some(to), _) => format!("{to} is not a work step at or before the current one"),
                (None, _) => format!(
                    "{id} has no work step before the current one (use continue to resume the same step)"
                ),
            }));
        };
        self.update(id, |g| g.turn_down(commit));
        self.queue
            .reject(id, position, feedback, self.config, self.now, by);
        let step = self.goal(id).step_label();
        match by.kind() {
            By::Person | By::Conditions | By::Follower => {
                self.log(format!("REJECT {id}: sent back to step {step}"));
                self.reply(format!(
                    "{id}: the next round resumes it with your feedback (use run or tick if no daemon is running)"
                ));
                self.reply_limit(id);
            }
            By::Verdict(file) => {
                let source = &by.source;
                self.log(format!(
                    "VERDICT {id}: rejected at gate {gate}, back to step {step} (by {source}, {file})"
                ));
            }
        }
        Ok(())
    }

    pub(super) fn parked(&self, id: &str) -> Result<&Goal, Refusal> {
        let parked = |g: &&Goal| matches!(g.status(), Status::Park { .. });
        let goal = self.queue.goal(id);
        if goal.filter(parked).is_some_and(Goal::writes_card) {
            return Err(Refusal::no(format!(
                "the worker of {id} is writing its card. Try again when it has finished"
            )));
        }
        goal.filter(parked).ok_or_else(|| {
            // The person may have read that it is parked, and that `accept` is the way on.
            let back = goal.filter(|g| g.look_again().is_some());
            Refusal::no(back.map_or(format!("{id} is not parked"), |goal| {
                let gate = goal.step_label();
                format!(
                    "{id} is not parked any more. It is back at {gate}, so use approve or reject"
                )
            }))
        })
    }

    /// If parked goals do not hold their resources, another one may have taken them.
    pub(super) fn resources_free(&self, goal: &Goal) -> Done {
        if goal.can_have(&self.queue.held_from(goal, self.config)) {
            return Ok(());
        }
        let id = goal.id();
        let taken = in_words(&self.queue.waiting_on(goal, self.config));
        Err(Refusal::no(format!(
            "{id} needs resources that another goal holds ({taken}). Try again when they are free"
        )))
    }

    /// The person has checked for detached writers too. Neither the screen nor
    /// an empty list of child processes alone can establish that.
    pub fn return_idle(&mut self, id: &str, request: &str, facts: &Facts) -> Done {
        use crate::event::{Record, Screen, Worker};
        let goal = self.parked(id)?;
        self.not_checked(goal)?;
        if request.is_empty() || goal.text("token") != Some(request) || !goal.permission_timeout() {
            return Err(Refusal::no(
                "No matching permission timeout for this request. Inspect the current worker.",
            ));
        }
        let approved_at = goal.permission_approval().ok_or(Refusal::no(
            "This must be an unfinished request immediately after an approved review gate.",
        ))?;
        let commit = facts.commit.as_deref().ok_or(Refusal::need(Need::Commit))?;
        let head = facts.head.as_deref().ok_or(Refusal::need(Need::Head))?;
        if facts.git_silent
            || commit.is_empty()
            || commit != head
            || commit != goal.reached_commit()
        {
            return Err(Refusal::no(
                "Cannot verify the approved commit. Inspect the branch and worktree.",
            ));
        }
        let record = facts.record.as_ref().ok_or(Refusal::need(Need::Record))?;
        if matches!(record, Record::Found(t) if t.background || t.agents || t.model || !t.tools.is_empty())
        {
            return Err(Refusal::no(
                "The worker may still be active. Inspect its open calls.",
            ));
        }
        let worker = facts.worker.as_ref().ok_or(Refusal::need(Need::Worker))?;
        let screen = facts.screen.as_ref().ok_or(Refusal::need(Need::Screen))?;
        if *worker != Worker::Idle
            || !matches!(screen, Screen::Human {human, after_done:false} if human == super::round::BEFORE_START)
        {
            return Err(Refusal::no(
                "Cannot confirm an idle worker with the same timeout. Inspect its terminal.",
            ));
        }
        let (Some(running), Some(changes)) = (facts.commands, facts.uncommitted) else {
            return Err(Refusal::need(Need::Quiescence));
        };
        if running || changes != 0 {
            return Err(Refusal::no(
                "A command may still be writing or the worktree has changes. Leave it parked and inspect it.",
            ));
        }
        let now = self.now;
        // Verdicts and reviews name a stop by gate and second. Never reuse
        // the previous stop, even after a clock adjustment.
        if approved_at >= now {
            return Err(Refusal::no(
                "Cannot distinguish this stop from the previous approval yet. Check the clock and confirm again later.",
            ));
        }
        let message = "Automatic permission review timed out before start. Fix the review route and recheck the base and scope before approving again.";
        self.update(id, |g| {
            g.set(
                "look",
                json!({"check":"permission", "text":message, "commit":commit, "at":now}),
            )
        });
        self.queue.back_to_gate(id, now);
        self.arrive_at_gate(id);
        self.reply(format!("{id} is back at its gate. {message}"));
        Ok(())
    }

    /// Resume a parked goal at the step where it stopped, with a new token. Also one that waits for the end of a usage
    /// limit, because a person can know better than the agent when that is. The message is kept in the queue until a
    /// worker has been given it: there may be none now, or the request may not arrive.
    pub fn resume(&mut self, id: &str, message: &str, alive: bool, token: &str) -> Done {
        let limit = self.waiting_for_reset(id)?;
        if let Some(limit) = limit.clone().filter(|_| self.goal(id).has_errand()) {
            return self.try_errand(id, limit, message);
        }
        let goal = &match limit {
            Some(_) => self.goal(id).clone(),
            None => self.parked(id)?.clone(),
        };
        self.not_checked(goal)?;
        self.update(id, Goal::forget_readings);
        let now = self.now;
        if !alive {
            self.update(id, |g| {
                g.instruct(g.step_idx(), message, now);
                // As for a parked goal, this says later that the step has begun.
                if limit.is_some() {
                    g.set("parked_at", now);
                }
            });
            // The next round starts a new worker. At the first step, that equals a fresh start.
            if goal.step_idx() == 0 {
                self.mark(id, "pending")?;
                self.reply(format!(
                    "{id}: the worker is gone, so the goal is pending again"
                ));
            } else {
                self.update(id, |g| {
                    g.set("status", "waiting");
                    g.del(&["idle_since", "park_reason", "look"]);
                });
                let step = self.goal(id).step_label();
                self.reply(format!(
                    "{id}: the worker is gone. The next round starts a new one at step {step}"
                ));
            }
            if !self.goal(id).pending_instructions().is_empty() {
                self.reply(format!("{id}: the new worker gets your text"));
            }
            self.reply_limit(id);
            return Ok(());
        }
        self.resources_free(goal)?;
        let earlier = goal.pending_instructions();
        if earlier.iter().any(|it| it != message) {
            self.reply(format!(
                "{id}: the worker also gets what you said before, because it is not certain that it arrived"
            ));
        }
        self.update(id, |g| g.instruct(g.step_idx(), message, now));
        let goal = self.goal(id);
        // If the worker was never given this step (parked before that) or there is undelivered feedback, send
        // the whole request for the step. Otherwise send only the instruction to continue.
        let prompted = json::same(goal.get("prompted_step"), &goal.step_idx().into());
        let whole = !prompted || !goal.pending_feedback().is_empty();
        self.update(id, |g| g.set("status", "launching"));
        if whole {
            self.start_step(id, token, What::ResumedStep)?;
            self.try_limit(id, limit);
            return Ok(());
        }
        self.use_token(id, token)?;
        self.try_limit(id, limit);
        self.update(id, |g| {
            g.set("nudges", 0);
            g.del(&[
                "idle_since",
                "park_reason",
                "nudged_at",
                "check_state",
                "look",
            ]);
        });
        let message = match &self.goal(id).pending_instructions()[..] {
            [] => text::CARRY_ON.into(),
            said => said.join("\n\n"),
        };
        self.send(id, What::CarryOn, &message);
        Ok(())
    }

    /// Accept the current step of a parked goal as complete. The goal moves on only if the conditions and the
    /// checks hold. Nothing is sent to the worker.
    pub fn accept(
        &mut self,
        id: &str,
        seen: Option<&Stamp>,
        facts: &Facts,
        checks: &[CheckResult],
    ) -> Done {
        // A goal that was parked when the person asked has changed. One that was not never qualified.
        if seen.is_some_and(Stamp::is_parked) {
            self.unmoved_for_person(id, seen)?;
        }
        let goal = self.parked(id)?.clone();
        self.unmoved_for_person(id, seen)?;
        // Another `accept`, or a check that was cancelled
        self.not_checked(&goal)?;
        let look = Look {
            goal: &goal,
            facts,
            config: self.config,
            sleeps: self.queue.sleeps(),
            now: self.now,
        };
        if let Err(why) = look.park_ready()? {
            let why = format!("{id} does not meet its completion conditions: {why} {ANYWAY}");
            return Err(Refusal::no(why));
        }
        let now = self.now;
        let duty = goal.duty();
        for i in 0..json::items(&duty.checks).len() {
            let Check { name, warns, .. } = duty.check(i).ok_or(Refusal::no("not a check"))?;
            // What the answers stand for, from before the first one
            let (commit, head) = (look.commit()?, look.head()?);
            let answer = checks.get(i).filter(|c| c.name == name);
            let answer = answer.ok_or(Refusal::need(Need::Check(i)))?;
            if answer.commit != commit || answer.head != head {
                return Err(Refusal::no(format!(
                    "the work of {id} has changed while it was checked, so nothing was done. Use accept again"
                )));
            }
            let message = &answer.message;
            match answer.answer {
                // `check_over` has logged what it said.
                Answer::Fine => {}
                Answer::Fix if warns => {
                    self.update(id, |g| g.warn(name, message, now));
                    let first = text::first_line(message);
                    self.log(format!(
                        "WARN {id}: going on although the check {name} fails: {first}"
                    ));
                }
                _ => {
                    return Err(Refusal::no(format!(
                        "{id} does not pass its checks: {name}: {message} {ANYWAY}"
                    )));
                }
            }
        }
        let commit = look.commit()?;
        let next = self.way_on(&goal, look.nothing_open()?.as_deref());

        // If a work step follows, let the normal selection give it resources and a slot (as approve does).
        let kept = goal.holds(self.config.park_holds);
        let taken = self.queue.taken_at(&goal, next, self.config);
        self.update(id, |g| {
            g.drop_instructions(Some(&goal.step_name()));
            facts.branch.iter().for_each(|on| g.ended_on(on));
        });
        self.log(format!(
            "ACCEPT {id}: a person accepted the completion reached while parked"
        ));
        self.go_on(id, next, commit);
        self.update(id, |g| {
            g.forget_readings();
            g.set("accepted_by_human_at", now);
            g.del(&["done_ready_at", "parked_at", "look"]);
            if g.status() == Status::Launching {
                g.wait_turn(&kept, &taken);
            }
        });
        match self.goal(id).status() {
            Status::Waiting { .. } => self.reply_next_round(id),
            _ => {
                self.after_advance(id);
                self.reply_if_due(id);
            }
        }
        Ok(())
    }

    /// Put a goal first in line, or take that back. Nothing is interrupted, and `after` stays in force.
    pub fn urgent(&mut self, id: &str, on: bool) -> Done {
        let Some(goal) = self.queue.goal(id) else {
            return Err(Refusal::no(format!("no such goal: {id}")));
        };
        if matches!(goal.status(), Status::Done { .. }) {
            return Err(Refusal::no(format!("{id} is done")));
        }
        let was = goal.is_urgent();
        let now = self.now;
        match on {
            // Saying it again only asks what the goal waits for.
            true if was => {}
            true => {
                self.update(id, |g| g.set("urgent_at", now));
                self.log(format!("URGENT {id}: marked by a person"));
            }
            false if was => {
                self.update(id, |g| g.del(&["urgent_at"]));
                self.log(format!("URGENT {id}: no longer urgent"));
            }
            false => {}
        }
        self.reply(match on {
            true => format!("{id} is urgent. {}", self.prospects(self.goal(id))),
            false => format!("{id} is not urgent"),
        });
        Ok(())
    }

    /// Pause a goal at its gate, or end the pause. Only a person does this. Approving, rejecting and removing work as
    /// before, and the pause ends with the stop.
    pub fn pause(&mut self, id: &str, on: bool, stop: Option<&Stop>) -> Done {
        if self.queue.goal(id).is_none() {
            return Err(Refusal::no(format!("no such goal: {id}")));
        }
        if stop.is_some() {
            self.at_stop(id, stop)?;
        }
        let goal = self.goal(id);
        let gate = goal.step_name();
        let since = goal.paused_since();
        let now = self.now;
        if !on {
            let Some(since) = since else {
                self.reply(format!("{id} is not paused"));
                return Ok(());
            };
            let took = text::fmt_secs((now - since).max(0));
            self.update(id, |g| {
                g.object("paused").insert("ended_at".into(), now.into());
            });
            self.log(format!(
                "PAUSE {id}: no longer paused at {gate} (after {took})"
            ));
            self.reply(format!(
                "{id} is no longer paused at {gate} (it was for {took}). The next round looks after it again"
            ));
            return Ok(());
        }
        if !matches!(goal.status(), Status::Gate { .. }) {
            return Err(Refusal::no(format!(
                "{id} is not at a gate. Only a goal at a gate can be paused"
            )));
        }
        if let Some(since) = since {
            let took = text::fmt_secs((now - since).max(0));
            self.reply(format!("{id} is paused already, for {took}"));
            return Ok(());
        }
        if goal.asks_conditions() {
            return Err(Refusal::no(format!(
                "{id}: the conditions of its gate are being asked. Try again in a moment"
            )));
        }
        // Resting for days with resources that other goals need is the waste that a pause is for.
        // An earlier pause at this stop may have given them up already, and they stay so.
        let released_before = goal.released_by_pause();
        let releases = goal.keeps_at_gate() || released_before;
        let given_up = match goal.keeps_at_gate() {
            true => goal.needs_after_work(),
            false => Vec::new(),
        };
        // What was asked for before the pause is not sent during it. Whoever wants it asks again by its ID.
        let dropped: Vec<Reading> = [Reading::Card, Reading::Question]
            .into_iter()
            .filter(|&reading| goal.wished(reading).is_some() && goal.reading() != Some(reading))
            .collect();
        let errand = goal.has_errand();
        let gate_since = goal.get("gate_since").clone();
        self.update(id, |g| {
            let mut record = json!({"at": now, "gate_since": gate_since});
            if releases {
                record["released"] = true.into();
                g.set("released", true);
            }
            g.set("paused", record);
            // An errand that waits for a resource is not sent later.
            g.del(&["errand_wait"]);
        });
        for &reading in &dropped {
            let why = "the goal was paused before its worker got the errand. Ask again by its ID if you want it anyway";
            self.reading_failed(id, reading, why);
        }
        self.log(format!("PAUSE {id}: paused by a person at {gate}"));
        let mut reply = format!(
            "{id} is paused at {gate}. No watcher runs and no errand is sent until: pause {id} --off. Approve, reject and rm work as before"
        );
        if errand {
            reply += ". Its worker finishes the errand that it is on, and gets no other";
        }
        if !given_up.is_empty() {
            let names = given_up.join(", ");
            let when = if errand {
                " when its errand has ended"
            } else {
                ""
            };
            reply += &format!(
                ". It gives up its resources {names}{when}, so that other goals can have them. They are not taken back when the pause ends"
            );
        }
        for reading in dropped {
            let what = match reading {
                Reading::Card => "card",
                Reading::Question => "question",
            };
            reply += &format!(". The {what} that was asked for is not sent now");
        }
        self.reply(reply);
        Ok(())
    }

    /// When an urgent goal goes on, for the person who has put it first
    fn prospects(&self, goal: &Goal) -> String {
        match goal.status() {
            Status::Pending | Status::Waiting { .. } => {}
            Status::Launching | Status::Running { .. } => {
                let last = goal.step_idx() + 1 >= goal.step_count();
                return match last {
                    true => "It is running, at its last step",
                    false => "It is running, and its next steps come first",
                }
                .into();
            }
            _ if goal.asks_conditions() => {
                return "Its gate has conditions that can open it, and it comes first when it goes on"
                    .into();
            }
            _ => return "It waits for a person, and comes first when it goes on".into(),
        }
        let waits = self.urgent_waits(goal);
        let only = |kind: &str| waits.iter().all(|on| on.starts_with(kind));
        let how = match () {
            _ if waits.is_empty() => {
                return "The next round starts it (use run or tick if no daemon is running)".into();
            }
            _ if only("after:") && self.queue.has_room(goal, self.config) => {
                "It starts as soon as these are done"
            }
            _ if only("res:") => "It is next for",
            _ => "It waits for",
        };
        format!("{how}: {}", waits.join(", "))
    }

    /// What an urgent goal waits for, as `list` names it, with more about each
    fn urgent_waits(&self, goal: &Goal) -> Vec<String> {
        let (queue, park_holds) = (&self.queue, self.config.park_holds);
        let next_round = queue.next_round(self.config);
        let reasons = queue.waits_for(goal, &next_round, self.config);
        if reasons.is_empty() {
            return Vec::new();
        }
        let mut waits = Vec::new();
        for on in reasons {
            let more = match &on {
                Wait::After(dep) => {
                    let first = queue.goal(dependency(dep).0);
                    let urgent = first.is_some_and(Goal::is_urgent);
                    if urgent { "urgent" } else { "not urgent" }.to_string()
                }
                // With several places, more than one goal can hold it.
                Wait::Resource { name, held_by } => {
                    let for_a_person = |id: &String| {
                        let holder = queue.goal(id);
                        let names = holder.map(|g| g.holds_for_a_person(park_holds));
                        names.is_some_and(|names| names.contains(name))
                    };
                    let holders = held_by.iter().map(|id| match for_a_person(id) {
                        true => format!("{id}, which waits for a person"),
                        false => id.clone(),
                    });
                    let holders: Vec<String> = holders.collect();
                    match holders.is_empty() {
                        true => "held by another goal".into(),
                        false => format!("held by {}", holders.join(", and by ")),
                    }
                }
                Wait::Check => "its own, which has not ended yet".into(),
                Wait::Disk => {
                    let shortage = queue.shortage();
                    shortage.map_or(String::new(), |shortage| shortage.in_words())
                }
                Wait::UsageLimit => self.held_by_limit(goal.id()).unwrap_or_default(),
                Wait::Slot if self.config.max_parallel > 0 => {
                    "only one urgent goal at a time goes beyond the limit".into()
                }
                Wait::Turn { .. } | Wait::Slot => continue, // These and a limit of 0 follow
            };
            waits.push(format!("{on} ({more})"));
        }
        for ahead in queue.urgent_before(goal, self.config) {
            waits.push(format!("turn:{} (urgent too, and ahead of it)", ahead.id()));
        }
        if self.config.max_parallel == 0 {
            waits.push("slot (no goal starts with a limit of 0)".into());
        }
        waits
    }

    /// Begin again. Unlike a goal whose worker is gone, this one owes nothing to what was done before.
    pub fn reset(&mut self, id: &str, commit: &str) -> Done {
        self.update(id, |g| g.turn_down(commit));
        self.mark(id, "pending")?;
        self.update(id, |g| g.del(&["parked_at"]));
        Ok(())
    }

    /// A person sets the state directly. The last resort when the code has nothing to decide by.
    pub fn mark(&mut self, id: &str, status: &str) -> Done {
        let Some(goal) = self.queue.goal(id) else {
            return Err(Refusal::no(format!("no such goal: {id}")));
        };
        // Nobody has approved anything then, so nothing asks for the review. But it has to be visible.
        let unseen = (status == "done" && goal.needs_review(self.config)).then(|| goal.step_name());
        let now = self.now;
        self.update(id, |g| {
            g.cancel_check();
            g.end_errand("cancelled", None, now);
            g.set("status", status);
            g.del(&["no_pr_request"]);
            g.set("marked_by_human_at", now);
            g.del(&[
                "idle_since",
                "dialog_since",
                "park_reason",
                "done_ready_at",
                "released",
                "paused",
                "kept",
                "conditions",
                "look",
            ]);
            g.del_in("adopted", "note");
            g.forget_readings();
            if status == "done" {
                g.del(&["urgent_at"]);
                g.drop_instructions(None);
            }
            if status == "pending" {
                g.leave_stop();
                // What was committed before says nothing about the work that begins now.
                if !g.get("base_commit").is_null() {
                    g.set("reset_at", now);
                }
                g.del(&[
                    "step",
                    "prompted_step",
                    "reached",
                    "attempts",
                    "check_state",
                    "warnings",
                    "cleaned_at",
                    "cleaning",
                    "tidied",
                ]);
            } else {
                g.forget_later_arrivals();
            }
        });
        let how = unseen.as_ref().map(|gate| {
            self.reply(format!(
                "{id}: its gate {gate} needs a finished review, and done does not ask for one"
            ));
            format!(", at {gate}, which needs a finished review")
        });
        let how = how.unwrap_or_default();
        self.log(format!("MARK {id}: set to {status} by a person{how}"));
        Ok(())
    }
}
