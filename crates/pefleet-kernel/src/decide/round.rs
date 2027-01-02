//! Collecting results: has the worker finished, does it need a person, has it stalled?

use super::{Done, Work};
use crate::cards::Asks;
use crate::config::Config;
use crate::effect::{Need, Refusal, What};
use crate::event::{Facts, Record, Said, Screen, Transcript, Worker};
use crate::json::{int, truthy};
use crate::queue::{Goal, Stamp, minutes};
use crate::sleeps::Sleeps;
use crate::status::{CheckRun, ParkedBy, Phase, Status, Time};
use crate::text::{self, fmt_secs, one_line};
use crate::times::ParkReason;

/// The facts about the worker of a goal, and what follows from them. Asking for one that is missing ends the
/// decision with [`Refusal::need`], so the order of the questions is the order in which the caller looks.
pub(super) struct Look<'a> {
    pub goal: &'a Goal,
    pub facts: &'a Facts,
    pub config: &'a Config,
    pub sleeps: Sleeps,
    pub now: Time,
}

impl Look<'_> {
    pub fn worker(&self) -> Result<&Worker, Refusal> {
        self.facts
            .worker
            .as_ref()
            .ok_or(Refusal::need(Need::Worker))
    }
    fn screen(&self) -> Result<&Screen, Refusal> {
        self.facts
            .screen
            .as_ref()
            .ok_or(Refusal::need(Need::Screen))
    }
    fn unmet(&self) -> Result<&[String], Refusal> {
        self.facts
            .unmet
            .as_deref()
            .ok_or(Refusal::need(Need::Unmet))
    }
    pub fn commit(&self) -> Result<&str, Refusal> {
        self.facts
            .commit
            .as_deref()
            .ok_or(Refusal::need(Need::Commit))
    }

    /// The gate after the step, if the worker has said that nothing is open there. It is only asked about a gate where that
    /// makes a difference.
    pub fn nothing_open(&self) -> Result<Option<String>, Refusal> {
        let Some(gate) = self.goal.next_question() else {
            return Ok(None);
        };
        let asks = self.facts.asks.ok_or(Refusal::need(Need::Asks))?;
        Ok((asks == Asks::Nothing).then(|| gate.name()))
    }

    pub fn head(&self) -> Result<&str, Refusal> {
        self.facts.head.as_deref().ok_or(Refusal::need(Need::Head))
    }

    /// The transcript, and for how long the worker has been silent
    pub(super) fn silence(&self) -> Result<Option<(&Transcript, i64)>, Refusal> {
        match self
            .facts
            .record
            .as_ref()
            .ok_or(Refusal::need(Need::Record))?
        {
            Record::None => Ok(None),
            Record::Found(t) => {
                let quiet = self.goal.silence(t.last, self.now, &self.sleeps);
                Ok(Some((t, quiet)))
            }
        }
    }

    /// What the model has said last to the worker, if the agent shows that
    pub fn said(&self) -> Result<Option<Said>, Refusal> {
        Ok(self.silence()?.and_then(|(transcript, _)| transcript.said))
    }

    /// Does a worker that looks busy show no sign of work? The status of an agent can stay "working" after its
    /// last reply. The transcript has to be silent, without an open tool call and without a background command.
    pub fn settled(&self) -> Result<bool, Refusal> {
        Ok(self.silence()?.is_some_and(|(t, quiet)| {
            quiet > self.config.idle_grace_secs && t.tools.is_empty() && !t.background && !t.agents
        }))
    }

    /// A command may outlive the reply. In that case both the finished reply and
    /// the screen must say done. A later question on the screen wins.
    fn declaration(&self) -> Result<Option<&Screen>, Refusal> {
        if *self.worker()? != Worker::Working || self.settled()? {
            return self.screen().map(Some);
        }
        let Some((t, quiet)) = self.silence()? else {
            return Ok(None);
        };
        if !t.background
            || quiet <= self.config.idle_grace_secs
            || !t.tools.is_empty()
            || t.agents
            || t.model
            || matches!(t.said, Some(Said::Limit { .. }))
            || !matches!(t.finished, Some(Screen::Done | Screen::Human { .. }))
        {
            return Ok(None);
        }
        let screen = self.screen()?;
        Ok(match screen {
            Screen::Human { .. } => Some(screen),
            Screen::Done if t.finished == Some(Screen::Done) => Some(screen),
            _ => None,
        })
    }

    /// Has the worker done anything since then, as far as anybody can tell?
    pub fn active_since(&self, then: Time) -> Result<bool, Refusal> {
        if *self.worker()? == Worker::Working && !self.settled()? {
            return Ok(true);
        }
        Ok(self.silence()?.is_some_and(|(t, _)| t.last > then))
    }

    /// What the worker wants a person to decide, as the reason for a park
    pub fn human_decision(&self) -> Result<Option<String>, Refusal> {
        // During checks a question can arrive between the transcript and screen reads.
        // Either can veto a pass, even before the worker has been quiet for long.
        let finished = match self.worker()? {
            Worker::Gone | Worker::NoAnswer => return Ok(None),
            Worker::Working if !self.settled()? => match self.silence()? {
                Some((t, _)) if t.background => t.finished.as_ref(),
                _ => return Ok(None),
            },
            _ => None,
        };
        Ok(match (self.screen()?, finished) {
            (Screen::Human { human, .. }, _) | (_, Some(Screen::Human { human, .. })) => {
                Some(human_decision(human))
            }
            (Screen::Repair, _) | (_, Some(Screen::Repair)) => {
                Some("Repair requested during checks. Inspect the work.".into())
            }
            _ => None,
        })
    }

    /// Is the silence short enough to be explained by a command, an agent or the model?
    fn within_command_limit(&self, quiet: i64) -> bool {
        self.config.stall_command_secs <= 0 || quiet <= self.config.stall_command_secs
    }

    /// Does the worker still wait for an agent in the background? Its declaration does not count until then.
    /// After a long silence the agent is taken for lost.
    pub fn agent_running(&self) -> Result<bool, Refusal> {
        if !self.config.command_wait {
            return Ok(false);
        }
        let silence = self.silence()?;
        Ok(silence.is_some_and(|(t, quiet)| t.agents && self.within_command_limit(quiet)))
    }

    /// What the worker waits for, if it waits for its model or a command. Nothing if that is unclear.
    fn waiting_on(&self, transcript: &Transcript) -> Result<Option<String>, Refusal> {
        if !self.config.command_wait {
            return Ok(None);
        }
        // An idle worker waits for no answer, whatever its record says. A person may have interrupted it.
        if transcript.model && *self.worker()? == Worker::Working {
            return Ok(Some(text::MODEL.into()));
        }
        // An agent in the background is part of the worker's process, so there is no process to look for.
        if transcript.agents {
            return Ok(Some("an agent in the background".into()));
        }
        let tools = match &transcript.tools {
            tools if !tools.is_empty() => tools.clone(),
            _ if transcript.background => "in the background".into(),
            _ => return Ok(None),
        };
        let runs = self.facts.commands.ok_or(Refusal::need(Need::Commands))?;
        Ok(runs.then_some(tools))
    }

    /// Does a parked goal meet the completion conditions of its current step? Otherwise the reason why not.
    /// The conditions are those of a running goal.
    pub fn park_ready(&self) -> Result<Result<(), String>, Refusal> {
        let why = |why: &str| Ok(Err(why.to_string()));
        let goal = self.goal;
        let prompted = goal.get("prompted_step");
        if goal.text("token").is_none()
            || prompted.is_null()
            || int(prompted) != goal.step_idx() as i64
        {
            return why("the worker has not been given this step");
        }
        match self.worker()? {
            Worker::Gone => {
                let name = text::agent_name(goal.id());
                return Ok(Err(format!("the worker is gone ({name})")));
            }
            Worker::NoAnswer => return why("the terminal does not answer"),
            _ => {}
        }
        let Some(screen) = self.declaration()? else {
            return why("the worker is busy");
        };
        match screen {
            Screen::Nothing
            | Screen::Repair
            | Screen::Human {
                after_done: false, ..
            } => {
                return why("there is no declaration of completion");
            }
            Screen::Human {
                after_done: true, ..
            } => {
                return why("the worker asked for a human decision after declaring completion");
            }
            Screen::Done => {}
        }
        if self.agent_running()? {
            return why("an agent of the worker is still running");
        }
        if !self.repair_changed()? {
            return why("repair work is unchanged or unreadable");
        }
        let unmet = self.unmet()?;
        if self.facts.git_silent {
            return why("git does not answer");
        }
        if !unmet.is_empty() {
            return Ok(Err(one_line(&unmet.join("\n"))));
        }
        Ok(Ok(()))
    }
}

impl Work<'_> {
    pub fn observed(&mut self, id: &str, seen: &Stamp, facts: &Facts, token: &str) -> Done {
        self.unmoved(id, seen)?;
        // The facts are about this goal, which changes below.
        let goal = self.goal(id).clone();
        let look = Look {
            goal: &goal,
            facts,
            config: self.config,
            sleeps: self.queue.sleeps(),
            now: self.now,
        };
        if goal.is_busy() {
            return match goal.check_run() {
                Some(check) => self.watch_checked(id, &look, &check),
                None => self.reap(id, &look, token),
            };
        }
        if goal.goes_back_at().is_some_and(|at| at <= self.now) {
            self.back_to_gate(id);
            return Ok(());
        }
        match goal.status() {
            Status::Park {
                by: ParkedBy::Other,
                ready_at,
                ..
            } => self.watch_parked(id, &look, ready_at.is_some()),
            // The declaration of a goal parked by a check is in order, so there is nothing new to announce.
            _ => Ok(()),
        }
    }

    fn reap(&mut self, id: &str, look: &Look, token: &str) -> Done {
        // Before the worker can be gone or done, or the others that wait for the same would never hear of it.
        let goal;
        let look = match self.has_answered(id, look)? {
            true => {
                goal = self.goal(id).clone();
                &Look {
                    goal: &goal,
                    sleeps: look.sleeps.clone(),
                    ..*look
                }
            }
            false => look,
        };
        let worker = look.worker()?;
        let give_up = |work: &mut Self, why: &str, code| {
            work.give_up(id, why, false, code);
            Ok(())
        };
        if *worker == Worker::Gone {
            let why = format!("the worker is gone ({})", text::agent_name(id));
            return give_up(self, &why, ParkReason::WorkerGone);
        }
        self.leave_dialog(id, worker);

        // Look at the evidence first. After finishing and declaring, an agent can end up blocked by a dialog
        // that has nothing to do with the work. Evidence outranks the status.
        // Without an answer there is no evidence either.
        let silent = *worker == Worker::NoAnswer || look.facts.git_silent;
        if !silent && let Some(screen) = look.declaration()? {
            // The worker can say so before the record of its agent does.
            let limit = look.goal.usage_limit();
            let is_trying = limit.is_some_and(|limit| limit.again_at.is_none());
            let declared = match screen {
                Screen::Human { .. } | Screen::Repair => true,
                // With an agent in the background, the declaration can be from before the limit.
                Screen::Done => is_trying && !look.agent_running()?,
                Screen::Nothing => false,
            };
            if is_trying && declared {
                self.limit_is_over(id, look.goal.time("started_at").unwrap_or(self.now));
            }
            match screen {
                Screen::Human { human, .. } => {
                    return give_up(self, &human_decision(human), ParkReason::WorkerRequest);
                }
                Screen::Repair => return self.repair(id, look),
                Screen::Done if !look.agent_running()? => {
                    if !look.repair_changed()? {
                        return give_up(
                            self,
                            "Repair work is unchanged or unreadable. Inspect the failed check.",
                            ParkReason::WorkerRequest,
                        );
                    }
                    let unmet = look.unmet()?.join("\n");
                    if unmet.is_empty() {
                        if !look.goal.get("no_pr_request").is_null() {
                            return self.stop_for_no_pr(id, look.facts, token);
                        }
                        return self.begin_checks(id, look);
                    }
                    // Nothing can be typed at a dialog, so the worker hears of it after that.
                    if *worker != Worker::Blocked {
                        let text = format!(
                            "You declared completion, but these conditions are not met. Fix them, then declare completion again:\n{unmet}"
                        );
                        let why = format!(
                            "declared completion without meeting the conditions: {}",
                            one_line(&unmet)
                        );
                        return self.nudge(id, What::DeclareAgain, &text, &why, token);
                    }
                }
                Screen::Done | Screen::Nothing => {}
            }
        }

        // Before the timeout, because the time at the limit is not that of the worker, and before the dialog, because an
        // agent can show the limit as one.
        if self.at_limit(id, look)? {
            return Ok(());
        }

        let limit = match &look.goal.duty().timeout_min {
            min if truthy(min) => (minutes(min).unwrap_or(0.0) * 60.0) as i64,
            _ => self.config.timeout_min * 60,
        };
        if self.awake_since(look.goal.int("started_at")) > limit {
            let status = match worker {
                Worker::Gone => "gone",
                Worker::NoAnswer => "no answer",
                Worker::Idle => "idle",
                Worker::Done => "done",
                Worker::Working => "working",
                Worker::Blocked => "blocked",
                Worker::Other(status) => status,
            };
            let git = match look.facts.git_silent {
                true => ", git does not answer",
                false => "",
            };
            let why = format!(
                "timed out ({} min, agent status: {status}{git})",
                limit / 60
            );
            return give_up(self, &why, ParkReason::WorkerTimeout);
        }
        if silent {
            return Ok(());
        }
        if *worker == Worker::Blocked {
            return self.wait_at_dialog(id, look);
        }

        match look.silence()? {
            Some((transcript, quiet)) => self.check_silence(id, look, transcript, quiet, token),
            None => self.check_idleness(id, worker, token),
        }
    }

    /// Never answer an approval or a question: code cannot decide whether answering is safe. But the agent may refuse
    /// it by itself after a while and go on, or a person may answer it. So tell them at once, and give up only if it
    /// lasts. The deadline goes on meanwhile.
    fn wait_at_dialog(&mut self, id: &str, look: &Look) -> Done {
        let limit = self.config.dialog_secs;
        let now = self.now;
        if limit > 0 {
            let Some(since) = look.goal.at_dialog() else {
                self.update(id, |g| {
                    g.set("dialog_since", now);
                    g.del(&["idle_since"]);
                });
                let what = match look.goal.has_errand() {
                    true => "the errand fails",
                    false => "parked",
                };
                let limit = fmt_secs(limit);
                let text = format!(
                    "{} ({what} if this lasts longer than {limit})",
                    text::AT_DIALOG
                );
                self.log(format!("DIALOG {id}: {text}"));
                self.notify(format!("pefleet: {id} is at a dialog"), text);
                return Ok(());
            };
            if self.awake_since(since) <= limit {
                return Ok(());
            }
            // If something was recorded since then, this can be another dialog, right after the one that was seen.
            if look.silence()?.is_some_and(|(_, quiet)| quiet <= limit) {
                return Ok(());
            }
        }
        self.give_up(id, text::AT_DIALOG, false, ParkReason::Dialog);
        Ok(())
    }

    /// Note that a worker is no longer at a dialog, if the terminal says so.
    fn leave_dialog(&mut self, id: &str, worker: &Worker) {
        let Some(since) = self.goal(id).at_dialog() else {
            return;
        };
        if matches!(worker, Worker::Idle | Worker::Done | Worker::Working) {
            self.update(id, |g| g.del(&["dialog_since"]));
            let lasted = fmt_secs((self.now - since).max(0));
            self.log(format!("INFO {id}: the dialog is gone after {lasted}"));
        }
    }

    /// Stall detection. Either kind gets a single nudge, then the goal is parked.
    ///
    /// - idle again without a declaration: a stall after `idle_grace_secs` of silence
    /// - still looks busy, but nothing is recorded: a stall after `stall_secs`
    fn check_silence(
        &mut self,
        id: &str,
        look: &Look,
        transcript: &Transcript,
        quiet: i64,
        token: &str,
    ) -> Done {
        let goal = look.goal;
        let own = goal.get("token").clone();
        if goal.get("transcript") != &transcript.path || *goal.get("transcript_token") != own {
            self.update(id, |g| {
                g.set("transcript", transcript.path.as_str());
                g.set("transcript_token", own.clone());
                g.del(&["idle_since"]);
            });
        }
        match look.worker()? {
            Worker::Idle | Worker::Done => {
                if quiet <= self.config.idle_grace_secs
                    || self.excused(id, look, transcript, quiet)?
                {
                    return Ok(());
                }
                let quiet = fmt_secs(quiet);
                let why = format!(
                    "stalled: idle without a declaration, and the transcript has been silent for {quiet}"
                );
                self.nudge(id, What::Nudge, text::STALL_IDLE, &why, token)
            }
            Worker::Working => {
                if self.config.stall_secs <= 0 || quiet <= self.config.stall_secs {
                    if goal.text("command_wait").is_some() {
                        self.update(id, |g| g.del(&["command_wait"]));
                    }
                    return Ok(());
                }
                if self.excused(id, look, transcript, quiet)? {
                    return Ok(());
                }
                let quiet = fmt_secs(quiet);
                let why = match self.goal(id).text("command_wait") {
                    Some(wait) => format!("stalled: {} for {quiet}", text::waiting_for(wait)),
                    None => format!(
                        "stalled: looks busy, but the transcript has been silent for {quiet}"
                    ),
                };
                self.nudge(id, What::Nudge, text::STALL_WORKING, &why, token)
            }
            Worker::Gone | Worker::NoAnswer | Worker::Blocked | Worker::Other(_) => Ok(()),
        }
    }

    /// Does a command or the model explain the silence of a worker? Keeps `command_wait` up to date, which
    /// holds what the worker waits for. False if it waits for nothing or for longer than the limit.
    fn excused(
        &mut self,
        id: &str,
        look: &Look,
        transcript: &Transcript,
        quiet: i64,
    ) -> Result<bool, Refusal> {
        let known = look.goal.text("command_wait");
        let Some(wait) = look.waiting_on(transcript)? else {
            if known.is_some() {
                self.update(id, |g| g.del(&["command_wait"]));
            }
            return Ok(false);
        };
        if known != Some(&wait) {
            self.update(id, |g| g.set("command_wait", wait.as_str()));
            let quiet = fmt_secs(quiet);
            self.log(format!(
                "INFO {id}: the transcript has been silent for {quiet}, but the worker is {}",
                text::waiting_for(&wait)
            ));
        }
        Ok(look.within_command_limit(quiet))
    }

    /// A simpler check for when there is no transcript: since when has the worker been idle without a
    /// declaration? It cannot catch a worker that looks busy but is stuck. The timeout covers that.
    fn check_idleness(&mut self, id: &str, worker: &Worker, token: &str) -> Done {
        let now = self.now;
        let since = self.goal(id).int("idle_since");
        match worker {
            Worker::Idle | Worker::Done if since == 0 => {
                self.update(id, |g| g.set("idle_since", now));
            }
            Worker::Idle | Worker::Done
                if self.awake_since(since) > self.config.idle_grace_secs =>
            {
                let why = "stalled: still idle without a declaration (no transcript)";
                return self.nudge(id, What::Nudge, text::STALL_IDLE, why, token);
            }
            Worker::Idle | Worker::Done => {}
            _ if since != 0 => self.update(id, |g| g.del(&["idle_since"])),
            _ => {}
        }
        Ok(())
    }

    /// Each request gets one follow-up at most. If it needs a second one, show it to a person.
    /// A worker that has declared completion needs a new token, because that declaration stays on the screen.
    fn nudge(&mut self, id: &str, what: What, text: &str, why: &str, token: &str) -> Done {
        if self.goal(id).int("nudges") >= 1 {
            self.give_up(
                id,
                why,
                false,
                if what == What::DeclareAgain {
                    ParkReason::UnmetConditions
                } else {
                    ParkReason::WorkerStalled
                },
            );
            return Ok(());
        }
        let now = self.now;
        self.update(id, |g| {
            g.set("nudges", 1);
            g.set("nudged_at", now);
            g.del(&["idle_since"]);
        });
        if what == What::DeclareAgain {
            self.use_token(id, token)?;
        }
        self.log(format!("NUDGE {id}: {why}"));
        self.send(id, what, text);
        Ok(())
    }

    /// The result of the worker is being checked, so only one thing matters: has it asked for a human decision
    /// after its declaration? Its work is committed, so a stall, a dialog or its end can wait.
    fn watch_checked(&mut self, id: &str, look: &Look, check: &CheckRun) -> Done {
        if check.cancelled {
            // Only after an older version. Whatever the worker has done, the program has to end first.
            return Ok(());
        }
        if let Some(asked) = look.human_decision()? {
            self.give_up(id, &asked, false, ParkReason::WorkerRequest);
        } else if check.phase == Phase::Later {
            self.put_check(id, Phase::Queued, check);
        }
        Ok(())
    }

    /// Nobody has looked at what a check has asked about. A gate holds nothing, so there the goal can wait without
    /// keeping others from going on. An approval is for the work as it is then.
    fn back_to_gate(&mut self, id: &str) {
        let goal = self.goal(id);
        let held = goal.holds(self.config.park_holds).join(", ");
        let step = goal.cur_step();
        let waited = step.map_or(String::new(), |s| {
            crate::json::text(s.get("gate_again_min"))
        });
        let gives_up = match held.is_empty() {
            true => String::new(),
            false => format!(" and gives up {held}"),
        };
        self.log(format!(
            "INFO {id}: nobody has looked for {waited} min, so it goes back to its gate{gives_up}"
        ));
        let now = self.now;
        self.queue.back_to_gate(id, now);
        self.arrive_at_gate(id);
    }

    /// A parked goal belongs to a person, and the worker gets nothing. But when the worker meets the conditions
    /// after all, that is recorded and announced. A person decides whether it counts.
    fn watch_parked(&mut self, id: &str, look: &Look, was_ready: bool) -> Done {
        let ready = look.park_ready()?.is_ok();
        if look.facts.worker == Some(Worker::NoAnswer) || look.facts.git_silent {
            // What was announced may still be true. Otherwise the same would be announced again later.
            return Ok(());
        }
        let now = self.now;
        if ready && !was_ready {
            self.update(id, |g| g.set("done_ready_at", now));
            self.log(format!(
                "READY {id}: completion conditions met after parking (waiting for a person)"
            ));
            let reason = self.goal(id).or_dash("park_reason");
            self.notify(
                format!("pefleet: {id} is parked, but now meets its completion conditions"),
                format!("Check it, then accept (to move on) or done. Parked because: {reason}"),
            );
        } else if !ready && was_ready {
            self.update(id, |g| g.del(&["done_ready_at"]));
            self.log(format!("INFO {id}: completion conditions no longer met"));
        }
        Ok(())
    }
}

pub(super) const BEFORE_START: &str = "permission-timeout-before-start";

fn human_decision(asked: &str) -> String {
    if asked == BEFORE_START {
        return crate::rules::PERMISSION_TIMEOUT.into();
    }
    let reason: String = asked.chars().take(200).collect();
    format!("needs a human decision: {reason}")
}
