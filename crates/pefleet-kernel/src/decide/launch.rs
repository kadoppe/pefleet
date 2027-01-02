//! Starting goals, and what became of the prompts that were sent

use super::{Done, Work, stale};
use crate::effect::{Effect, Need, Refusal, What};
use crate::event::Fact;
use crate::json::{get, int, text};
use crate::line::START_AGAIN_SECS;
use crate::queue::Stamp;
use crate::status::Status;
use crate::text::{agent_name, fmt_secs, one_line};
use crate::times::ParkReason;
use serde_json::json;

impl Work<'_> {
    /// Pick one goal that can start or resume. Picking and marking are one decision: otherwise two processes
    /// could grab the same goal.
    pub fn start(&mut self) {
        let again = self.queue.next_start_again(self.config, self.now);
        if let Some(id) = again.map(|g| g.id().to_string()) {
            self.update(&id, |g| g.del_in("failed_start", "again_at"));
            self.effects.push(Effect::Launch { goal: id });
            return;
        }
        let next = self.queue.next_start(self.config);
        let Some(id) = next.map(|g| g.id().to_string()) else {
            return;
        };
        let now = self.now;
        self.queue.settle_rejected_bases(&id, now);
        self.update(&id, |g| {
            g.set("status", "launching");
            g.set("claimed_at", now);
            g.del(&["reserved"]);
        });
        self.effects.push(Effect::Launch { goal: id });
    }

    pub fn learned(&mut self, id: &str, fact: &Fact) -> Done {
        self.queue.goal(id).ok_or_else(|| stale(id))?;
        self.update(id, |g| match fact {
            Fact::Base { commit, from } => {
                g.set("base_commit", commit.as_str());
                if let Some(from) = from {
                    g.set("base_ref", from.as_str());
                }
            }
            Fact::Target(target) => g.set("target", target.as_str()),
            Fact::Copied { copied, skipped } => {
                g.set("copied", copied.clone());
                if skipped.is_empty() {
                    g.del(&["copy_skipped"]);
                } else {
                    g.set("copy_skipped", skipped.clone());
                }
            }
            Fact::Worktree {
                worktree,
                branch,
                repo,
                fresh,
            } => {
                g.set("worktree", worktree.as_str());
                g.set("branch", branch.as_str());
                g.set("repo", repo.as_str());
                // Older versions leave this after `reset`.
                g.del(&["cleaned_at", "kept", "tidied"]);
                // A new worktree has none of the results of an earlier setup.
                if *fresh {
                    g.del(&["setup_run"]);
                    g.del_in("adopted", "worktree");
                }
            }
            Fact::Setup(record) => g.set("setup_run", record.clone()),
            Fact::Place {
                workdir,
                backend,
                agent_kind,
            } => {
                g.set("workdir", workdir.as_str());
                g.set("backend", backend.as_str());
                if !agent_kind.is_empty() {
                    g.set("agent_kind", agent_kind.as_str());
                }
                // A worker starts only once the terminal knows no agent with its name. This one is for pefleet to close.
                g.del_in("adopted", "agent");
            }
            Fact::Opened { pane, workspace } => {
                g.set("pane", pane.as_str());
                g.set("workspace", workspace.clone());
            }
            // Somebody else may have opened another one meanwhile.
            Fact::Closed { workspace } => {
                if g.get("workspace").as_str() == Some(workspace.as_str()) {
                    g.del(&["pane", "workspace"]);
                }
            }
        });
        Ok(())
    }

    /// Is the goal still being launched by whoever sends this answer?
    fn launching(&self, id: &str, seen: &Stamp) -> Done {
        self.unmoved(id, seen)?;
        let goal = self.goal(id);
        match goal.is_launching() && !goal.waits_to_start_again() {
            true => Ok(()),
            false => Err(stale(id)),
        }
    }

    pub fn launched(&mut self, id: &str, seen: &Stamp, token: &str) -> Done {
        self.launching(id, seen)?;
        if !self.goal(id).errand_launching() {
            return self.start_step(id, token, What::Step);
        }
        // The errand has its token already.
        let now = self.now;
        self.update(id, |g| {
            g.set("agent", agent_name(id));
            g.object("errand").insert("launched_at".into(), now.into());
        });
        let request = text(get(self.goal(id).get("errand"), "text"));
        self.send(id, What::Errand, &request);
        Ok(())
    }

    /// If the reason may pass, there is one more attempt a while later. The goal keeps its slot until then: another one
    /// in its place would most likely fail in the same way, and an agent that is only late takes it already.
    pub fn launch_failed(&mut self, id: &str, seen: &Stamp, reason: &str, may_pass: bool) -> Done {
        self.launching(id, seen)?;
        if !may_pass || self.goal(id).failed_start().is_some() {
            self.give_up(id, reason, false, ParkReason::LaunchFailed);
            return Ok(());
        }
        let again_at = self.now + START_AGAIN_SECS;
        self.update(id, |g| {
            let token = g.get("token").clone();
            let record = json!({"token": token, "again_at": again_at, "why": reason});
            g.set("failed_start", record);
        });
        self.log(format!(
            "INFO {id}: the agent did not start, but that may pass, so there is another attempt in {}: {}",
            fmt_secs(START_AGAIN_SECS),
            one_line(reason).trim_end()
        ));
        Ok(())
    }

    /// The goal is under way, so it waits for its turn and does not become pending again. It keeps its resources. An
    /// errand has no turn to wait for, and its key is used up. That also goes for one that waits for the other attempt.
    ///
    /// If this was the other attempt, the next one has to know that, because the first agent may still be coming.
    pub fn launch_put_off(&mut self, id: &str, seen: &Stamp) -> Done {
        self.unmoved(id, seen)?;
        if !self.goal(id).errand_launching() {
            self.launching(id, seen)?;
        }
        if self.goal(id).errand_launching() {
            let why = "pefleet had to stop before it was sent";
            self.give_up(id, why, false, ParkReason::LaunchInterrupted);
            return Ok(());
        }
        if self.goal(id).failed_start().is_some() {
            let now = self.now;
            self.update(id, |g| {
                g.object("failed_start")
                    .insert("again_at".into(), now.into());
            });
            self.log(format!("INFO {id}: the launch was put off"));
            return Ok(());
        }
        let (goal, park_holds) = (self.goal(id), self.config.park_holds);
        let taken = self.queue.held_from(goal, self.config);
        self.update(id, |g| {
            let kept = g.holds(park_holds);
            g.wait_turn(&kept, &taken);
        });
        self.log(format!("INFO {id}: the launch was put off"));
        Ok(())
    }

    /// Does the goal have the request that this answer is about?
    fn sending(&self, id: &str, seen: &Stamp, what: What) -> Done {
        self.unmoved(id, seen)?;
        let goal = self.goal(id);
        let fits = match what {
            What::Step | What::ResumedStep | What::CarryOn => goal.status() == Status::Launching,
            What::Nudge | What::DeclareAgain | What::Fix => goal.is_busy(),
            What::Errand => goal.errand_sending(),
        };
        if fits { Ok(()) } else { Err(stale(id)) }
    }

    pub fn delivered(&mut self, id: &str, seen: &Stamp, what: What, sends: u32) -> Done {
        self.sending(id, seen, what)?;
        let now = self.now;
        self.update(id, |g| {
            g.set("prompt_sends", sends);
            g.request_arrived();
            match what {
                What::Step | What::ResumedStep => {
                    let position = g.step_idx();
                    g.set("status", "running");
                    g.set("started_at", now);
                    g.set("step_started_at", now);
                    g.set("prompted_step", position);
                    if g.repair_request().is_some() && g.get("step_repair").is_null() {
                        g.set("repair_offer", g.get("token").clone());
                    }
                    g.mark_delivered("feedback", now);
                    g.mark_delivered("instructions", now);
                    g.del(&["new_worker"]);
                }
                What::CarryOn => {
                    g.mark_delivered("instructions", now);
                    g.set("status", "running");
                    g.set("started_at", now);
                }
                What::Nudge | What::DeclareAgain => {}
                What::Fix => g.set("started_at", now),
                What::Errand => {
                    g.object("errand").insert("sent_at".into(), now.into());
                    g.set("started_at", now);
                    g.del(&["new_worker"]);
                }
            }
        });
        if matches!(what, What::Step | What::ResumedStep) {
            let goal = self.goal(id);
            let step = match goal.has_steps() {
                true => format!(" (step {})", goal.step_label()),
                false => String::new(),
            };
            self.log(format!("START {id}: {}{step}", agent_name(id)));
        }
        if matches!(what, What::ResumedStep | What::CarryOn) {
            self.log(format!("CONTINUE {id}"));
        }
        Ok(())
    }

    pub fn not_delivered(&mut self, id: &str, seen: &Stamp, what: What, reason: &str) -> Done {
        self.sending(id, seen, what)?;
        self.give_up(id, reason, false, ParkReason::DeliveryFailed);
        Ok(())
    }

    /// Nobody knows how far the last process got. What may have been sent is never sent again.
    pub fn recovered(
        &mut self,
        id: &str,
        seen: &Stamp,
        sender_alive: bool,
        arrived: Option<bool>,
    ) -> Done {
        self.unmoved(id, seen)?;
        let goal = self.goal(id);
        // The last process had ended its attempt, and wrote down when the other one is due.
        if goal.waits_to_start_again() {
            return Ok(());
        }
        if goal.status() == Status::Launching {
            let why = "the last launch was interrupted (the prompt may or may not have been sent)";
            self.give_up(id, why, false, ParkReason::LaunchInterrupted);
            return Ok(());
        }
        // As with a launch for a step, whoever asks knows that nobody is at it any more.
        if goal.errand_launching() {
            let why =
                "pefleet stopped while it started a new worker for the errand (nothing was sent)";
            self.give_up(id, why, false, ParkReason::LaunchInterrupted);
            return Ok(());
        }
        if !goal.errand_sending() {
            return Ok(());
        }
        // Long after any delivery has ended, the PID can only belong to another program. Starting a worker for it can
        // have taken longer than that.
        let errand = goal.get("errand");
        let sending_since = int(get(errand, "at")).max(int(get(errand, "launched_at")));
        let age = self.awake_since(sending_since);
        if sender_alive && age <= 2 * self.config.verify_secs + 300 {
            return Ok(());
        }
        let now = self.now;
        if arrived.ok_or(Refusal::need(Need::Arrival))? {
            self.update(id, |g| {
                g.object("errand").insert("sent_at".into(), now.into());
                g.set("started_at", now);
                g.del(&["new_worker"]);
                g.request_arrived();
            });
            self.log(format!(
                "INFO {id}: carrying on with the errand that was being sent"
            ));
        } else {
            let why = "pefleet stopped while it sent the errand (it may or may not have arrived)";
            self.give_up(id, why, false, ParkReason::DeliveryFailed);
        }
        Ok(())
    }
}
