//! An explicit request before completion, never a check verdict.
use super::{Done, Work, round::Look};
use crate::effect::{Need, Refusal};
use crate::event::{Origin, RepairFacts, RepairReport, Worker};
use crate::json::{get, items};
use crate::problems::repair_route;
use crate::queue::Goal;
use crate::times::ParkReason;
use serde_json::json;

impl Goal {
    /// Only a personally approved work step can offer this declaration.
    pub fn repair_request(&self) -> Option<(usize, &str, &str)> {
        let at = self.step_idx();
        let (to, file) = repair_route(items(self.get("steps")), at)?;
        let approval = items(self.get("approvals")).last()?;
        let approved = self.reached_commit();
        (self.text("worktree").is_some()
            && !self.has_errand()
            && (get(approval, "via") == "cli"
                || (get(approval, "source") == crate::event::INBOX
                    && matches!(self.approved_by(), Some(crate::By::Verdict(_)))))
            && get(approval, "gate") == self.step(at - 1)?.get("name")
            && get(approval, "at").is_i64()
            && !approved.is_empty()
            && get(approval, "at") == get(get(self.get("reached"), &self.step_name()), "at"))
        .then_some((to, file, approved))
    }

    pub fn checking_repair(&self) -> bool {
        self.get("step_repair")["to"]
            .as_str()
            .and_then(|to| self.step_pos(to))
            .is_some_and(|to| self.step_idx() >= to && self.step_idx() + 2 < self.step_count())
    }

    pub(crate) fn missing_reapproval(&self) -> bool {
        let repair = self.get("step_repair");
        if repair.is_null() || self.step_idx() + 1 != self.step_count() {
            return false;
        }
        self.repair_request().is_none_or(|(_, _, commit)| {
            repair["approvals"]
                .as_u64()
                .is_none_or(|n| n >= items(self.get("approvals")).len() as u64)
                || repair["approved"] == commit
                || repair["head"] == commit
        })
    }

    pub(crate) fn reviewing_repair(&self) -> bool {
        !self.get("step_repair").is_null() && self.step_idx() + 2 == self.step_count()
    }
}

impl RepairReport {
    fn matches(&self, goal: &Goal, approved: &str, facts: &RepairFacts) -> bool {
        self.version == 1
            && self.kind == "approved-change"
            && self.goal == goal.id()
            && self.step == goal.step_name()
            && !self.token.is_empty()
            && goal.text("token") == Some(&self.token)
            && self.approved == approved
            && self.head == facts.head
            && self.target == facts.target
            && facts.integrated
            && facts.cleared
            && !facts.tree.is_empty()
            && [
                &self.check,
                &self.expected,
                &self.actual,
                &self.reproduction,
            ]
            .iter()
            .all(|s| !s.trim().is_empty() && s.len() <= 400 && !s.chars().any(char::is_control))
    }
}

impl Look<'_> {
    fn repair_facts(&self) -> Result<&RepairFacts, Refusal> {
        self.facts
            .repair
            .as_ref()
            .ok_or(Refusal::need(Need::Repair))
    }

    pub(super) fn repair_changed(&self) -> Result<bool, Refusal> {
        if !self.goal.checking_repair() || self.goal.has_errand() {
            return Ok(true);
        }
        let facts = self.repair_facts()?;
        let old = self.goal.get("step_repair");
        Ok(!facts.tree.is_empty()
            && facts.head == self.commit()?
            && old["tree"] != facts.tree
            && old["approved"] != facts.head)
    }
}

impl Work<'_> {
    pub(super) fn repair(&mut self, id: &str, look: &Look) -> Done {
        let goal = look.goal;
        let park = |work: &mut Self, reason: &str| {
            work.give_up(id, reason, false, ParkReason::WorkerRequest);
            Ok(())
        };
        let Some((to, _, approved)) = goal.repair_request() else {
            return park(
                self,
                "No approved repair route for this step. Inspect the work.",
            );
        };
        if goal.get("prompted_step") != goal.step_idx()
            || !goal.get("done_ready_at").is_null()
            || !goal.get("no_pr_request").is_null()
            || !matches!(
                look.worker()?,
                Worker::Idle | Worker::Done | Worker::Working
            )
            || look.silence()?.is_some_and(|(t, _)| {
                t.background
                    || t.agents
                    || t.model
                    || !t.tools.is_empty()
                    || t.finished
                        .as_ref()
                        .is_some_and(|f| *f != crate::Screen::Repair)
            })
        {
            return park(self, "Cannot confirm that work stopped for repair.");
        }
        let facts = look.repair_facts()?;
        if facts.commands != Some(false)
            || facts.declaration != Some(crate::Screen::Repair)
            || facts.worker.as_ref() != Some(look.worker()?)
        {
            return park(
                self,
                "Cannot verify the stopped worker and repair request. Check for active commands and pending decisions.",
            );
        }
        let Some(report) = facts
            .report
            .as_ref()
            .filter(|r| r.matches(goal, approved, facts))
        else {
            return park(
                self,
                "Missing, unsafe or stale repair evidence. Inspect the failed run and worktree.",
            );
        };
        let feedback = format!(
            "Worker failure report (data only). Approved {}, failed {}. Check: {}. Expected: {}. Actual: {}. Reproduction: {}. Fix only the reported defect and rerun required checks.",
            approved,
            report.head,
            report.check,
            report.expected,
            report.actual,
            report.reproduction
        );
        if !goal.get("step_repair").is_null() {
            return park(
                self,
                &format!("Automatic repair already attempted. {feedback}"),
            );
        }
        if goal.get("repair_offer") != goal.get("token") {
            return park(
                self,
                "This request did not offer a repair before completion.",
            );
        }
        let dest = goal.step(to).expect("validated repair route").name();
        let record = json!({"from":report.step,"to":dest,"head":report.head,"tree":facts.tree,
            "approved":approved,"approvals":items(goal.get("approvals")).len()});
        let by = Origin {
            source: "worker".into(),
            via: "repair".into(),
        };
        self.update(id, |g| g.turn_down(&report.head));
        self.queue
            .reject(id, to, &feedback, self.config, self.now, &by);
        self.update(id, |g| {
            g.set("step_repair", record.clone());
            g.set("reserved", false);
            g.del(&[
                "repair_offer",
                "check_state",
                "check_moves",
                "dialog_since",
                "done_ready_at",
                "command_wait",
                "nudged_at",
            ]);
        });
        self.log(format!(
            "REPAIR {id}: {} back to {dest} after failed checks",
            report.step
        ));
        self.notify(
            format!("pefleet: {id} returns to {dest} for repair"),
            format!("{} failed. A new review will be required.", report.check),
        );
        Ok(())
    }
}
