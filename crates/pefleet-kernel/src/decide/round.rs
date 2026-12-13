//! Collecting results: has the worker finished, does it need a person, has it stalled?

use super::{Done, Work, stale};
use crate::config::{CHECK_WAITS_MAX, Config};
use crate::effect::{Effect, Need, Refusal, What};
use crate::event::{Answer, Facts, Record, Screen, Transcript, Worker};
use crate::json::{get, int, items, truthy};
use crate::queue::{Goal, Stamp, minutes, object_at};
use crate::status::{ParkedBy, Status, Time};
use crate::text::{self, brief, first_line, fmt_secs, one_line};

/// The facts about the worker of a goal, and what follows from them. Asking for one that is missing ends the
/// decision with [`Refusal::need`], so the order of the questions is the order in which the caller looks.
pub(super) struct Look<'a> {
    pub goal: &'a Goal,
    pub facts: &'a Facts,
    pub config: &'a Config,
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

    /// The transcript, and for how long the worker has been silent
    fn silence(&self) -> Result<Option<(&Transcript, i64)>, Refusal> {
        match self
            .facts
            .record
            .as_ref()
            .ok_or(Refusal::need(Need::Record))?
        {
            Record::None => Ok(None),
            Record::Found(t) => Ok(Some((t, self.goal.silence(t.last, self.now)))),
        }
    }

    /// Does a worker that looks busy show no sign of work? The status of an agent can stay "working" after its
    /// last reply. The transcript has to be silent, without an open tool call and without a background command.
    pub fn settled(&self) -> Result<bool, Refusal> {
        Ok(self.silence()?.is_some_and(|(t, quiet)| {
            quiet > self.config.idle_grace_secs && t.tools.is_empty() && !t.background && !t.agents
        }))
    }

    /// Is the silence short enough to be explained by a command or an agent?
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

    /// What the worker waits for, if it waits for a command. Nothing if that is unclear.
    fn waiting_on_command(&self, transcript: &Transcript) -> Result<Option<String>, Refusal> {
        if !self.config.command_wait {
            return Ok(None);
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
            // A busy worker is still writing, and may yet ask for a decision after its declaration.
            Worker::Working if !self.settled()? => return why("the worker is busy"),
            _ => {}
        }
        match self.screen()? {
            Screen::Nothing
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
        let unmet = self.unmet()?;
        if !unmet.is_empty() {
            return Ok(Err(one_line(&unmet.join("\n"))));
        }
        Ok(Ok(()))
    }
}

/// An answer of a check. Its name and position have to fit the request.
pub(super) struct Check<'a> {
    pub id: &'a str,
    pub index: usize,
    pub name: &'a str,
    pub token: &'a str,
    /// The commit of the branch, in case the goal moves on
    pub commit: &'a str,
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
            now: self.now,
        };
        if goal.is_busy() {
            return self.reap(id, &look, token);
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
        let worker = look.worker()?;
        let give_up = |work: &mut Self, why: &str| {
            work.give_up(id, why, false);
            Ok(())
        };
        if *worker == Worker::Gone {
            let why = format!("the worker is gone ({})", text::agent_name(id));
            return give_up(self, &why);
        }

        // Look at the evidence first. After finishing and declaring, an agent can end up blocked by a dialog
        // that has nothing to do with the work. Evidence outranks the status.
        if *worker != Worker::Working || look.settled()? {
            match look.screen()? {
                Screen::Human { human, .. } => {
                    let reason: String = human.chars().take(200).collect();
                    return give_up(self, &format!("needs a human decision: {reason}"));
                }
                Screen::Done if !look.agent_running()? => {
                    let unmet = look.unmet()?.join("\n");
                    if unmet.is_empty() {
                        return self.run_check(id, 0, || look.commit());
                    }
                    let text = format!(
                        "You declared completion, but these conditions are not met. Fix them, then declare completion again:\n{unmet}"
                    );
                    let why = format!(
                        "declared completion without meeting the conditions: {}",
                        one_line(&unmet)
                    );
                    return self.nudge(id, What::DeclareAgain, &text, &why, token);
                }
                Screen::Done | Screen::Nothing => {}
            }
        }

        // Never answer an approval or a question: code cannot decide whether answering is safe.
        if *worker == Worker::Blocked {
            return give_up(self, "the agent is waiting for an approval or an answer");
        }

        let limit = match &look.goal.duty().timeout_min {
            min if truthy(min) => (minutes(min).unwrap_or(0.0) * 60.0) as i64,
            _ => self.config.timeout_min * 60,
        };
        if self.now - look.goal.int("started_at") > limit {
            let status = match worker {
                Worker::Gone => "gone",
                Worker::Idle => "idle",
                Worker::Done => "done",
                Worker::Working => "working",
                Worker::Blocked => "blocked",
                Worker::Other(status) => status,
            };
            let why = format!("timed out ({} min, agent status: {status})", limit / 60);
            return give_up(self, &why);
        }

        match look.silence()? {
            Some((transcript, quiet)) => self.check_silence(id, look, transcript, quiet, token),
            None => self.check_idleness(id, worker, token),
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
                    || self.excused_by_command(id, look, transcript, quiet)?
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
                if self.excused_by_command(id, look, transcript, quiet)? {
                    return Ok(());
                }
                let quiet = fmt_secs(quiet);
                let why = match self.goal(id).text("command_wait") {
                    Some(tools) => format!("stalled: waiting for a command ({tools}) for {quiet}"),
                    None => format!(
                        "stalled: looks busy, but the transcript has been silent for {quiet}"
                    ),
                };
                self.nudge(id, What::Nudge, text::STALL_WORKING, &why, token)
            }
            Worker::Gone | Worker::Blocked | Worker::Other(_) => Ok(()),
        }
    }

    /// Does a command explain the silence of a worker? Keeps `command_wait` up to date, which holds what the
    /// worker waits for. False if it waits for nothing or for longer than the limit.
    fn excused_by_command(
        &mut self,
        id: &str,
        look: &Look,
        transcript: &Transcript,
        quiet: i64,
    ) -> Result<bool, Refusal> {
        let known = look.goal.text("command_wait");
        let Some(tools) = look.waiting_on_command(transcript)? else {
            if known.is_some() {
                self.update(id, |g| g.del(&["command_wait"]));
            }
            return Ok(false);
        };
        if known != Some(&tools) {
            self.update(id, |g| g.set("command_wait", tools.as_str()));
            let quiet = fmt_secs(quiet);
            self.log(format!(
                "INFO {id}: the transcript has been silent for {quiet}, but the worker is waiting for a command ({tools})"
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
            Worker::Idle | Worker::Done if now - since > self.config.idle_grace_secs => {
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
            self.give_up(id, why, false);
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

    /// Go on with the check at this position, or complete the request if there is none.
    fn run_check<'c>(
        &mut self,
        id: &str,
        index: usize,
        commit: impl FnOnce() -> Result<&'c str, Refusal>,
    ) -> Done {
        match self.goal(id).duty().check(index) {
            Some((name, _)) => self.effects.push(Effect::RunCheck {
                goal: id.into(),
                index,
                name: name.into(),
            }),
            None => self.complete(id, commit()?),
        }
        Ok(())
    }

    /// Each check can send the worker back once per attempt at the step.
    pub fn check_answered(&mut self, check: &Check, answer: Answer, message: &str) -> Done {
        let &Check {
            id, index, name, ..
        } = check;
        let goal = self.goal(id);
        let duty = goal.duty();
        let warns = match duty.check(index) {
            Some((run, warns)) if goal.is_busy() && run == name => warns,
            _ => return Err(stale(id)),
        };
        let state = get(goal.get("check_state"), name);
        let (sent, waits) = (*get(state, "sent") == true, int(get(state, "waits")));
        let now = self.now;
        match answer {
            Answer::Fix if !sent => {
                // A new token, because the declaration that was just checked is still on the screen.
                self.use_token(id, check.token)?;
                self.update(id, |g| {
                    g.set("nudges", 0);
                    g.object("check_state")
                        .insert(name.into(), serde_json::json!({"sent": true}));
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
            Answer::Fix if !warns => {
                let why = format!("the check {name} still fails: {}", brief(message));
                self.give_up(id, &why, true);
                return Ok(());
            }
            Answer::Fix => {
                self.update(id, |g| g.warn(name, message, now));
                let first = first_line(message);
                self.log(format!(
                    "WARN {id}: going on although the check {name} fails: {first}"
                ));
            }
            Answer::Fine => self.log_passed(id, name, message),
            Answer::Person => {
                let why = format!("the check {name} needs a person: {}", brief(message));
                self.give_up(id, &why, true);
                return Ok(());
            }
            Answer::Broken => {
                let why = format!("cannot use the check {name}: {}", brief(message));
                self.give_up(id, &why, true);
                return Ok(());
            }
            Answer::Later => {
                let waits = waits + 1;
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
                    self.give_up(id, &why, true);
                }
                return Ok(());
            }
        }
        // Only answers put off in a row count.
        if waits != 0 {
            self.update(id, |g| {
                object_at(g.object("check_state"), name).shift_remove("waits");
            });
        }
        self.run_check(id, index + 1, || Ok(check.commit))
    }

    /// What a check says although it passes. It may have changed something, and the log has to show that.
    pub(super) fn log_passed(&mut self, id: &str, name: &str, message: &str) {
        let first = first_line(message);
        if !first.is_empty() {
            self.log(format!("CHECK {id}: {name}: {first}"));
        }
    }

    /// A parked goal belongs to a person, and the worker gets nothing. But when the worker meets the conditions
    /// after all, that is recorded and announced. A person decides whether it counts.
    fn watch_parked(&mut self, id: &str, look: &Look, was_ready: bool) -> Done {
        let ready = look.park_ready()?.is_ok();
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

    /// How many checks the current request has
    pub(super) fn check_count(&self, id: &str) -> usize {
        items(&self.goal(id).duty().checks).len()
    }
}
