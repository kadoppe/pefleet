//! What an answer of the person in `inbox` does. It goes into the card, where an agent finds it. Only a yes or no at a gate
//! goes to pefleet, as a verdict that the next round applies, and so does a question for the worker. A yes or no to a parked
//! goal that the person has reviewed goes to pefleet at once, as `accept` and a rejection, because no verdict names a parked
//! goal. The view only says which key was pressed, and everything that can be in the way is looked at here, at that moment.

pub mod selection;

use std::fs;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use pefleet_kernel::cards::{ANSWER, Answer, Card, Fit, Kind};
use pefleet_kernel::effect::Effect;
use pefleet_kernel::event::{Event, Stop};
use pefleet_kernel::review::Reviews;
use pefleet_kernel::{Goal, Status};
use serde_json::{Value, json};

use crate::cards::{Cards, Locked, id};
use crate::chain::Halt;
use crate::drivers::program::{Owner, Program};
use crate::engine::{Engine, now};
use crate::facts::{At, is_at, is_stopped_at};
use crate::inbox::{given, given_at_gate};
use crate::options::LONGEST;
use crate::reviews::{self, How, Review};
use crate::scratch::Scratch;
use crate::settings::Settings;
use crate::verdicts::{self, Back, Reviewed, Seen};
use crate::{daemon, facts, monitor, stop};

/// How long the view stands still for somebody else who changes the cards
const PATIENCE: Duration = Duration::from_secs(1);
/// The same for git, which has to say where the work is before a yes counts
const GIT_PATIENCE: Duration = Duration::from_secs(5);
/// The same for the comments of a review. No view waits for that.
const PATIENCE_OF_REVIEW: Duration = Duration::from_secs(20);
/// For the process that sends a parked goal back, with `pefleet review`: the time since when it is parked
pub const SEND_BACK: &str = "--send-back";
/// With it, the commit that the comments are about. They go only while the branch is there, and while no review is open.
pub const ABOUT: &str = "--about";
/// With it, a file with what the person has written besides the comments
pub const WRITTEN: &str = "--written";
/// What is below this line in the file for the editor is only for reading.
const END: &str = "------ >8 ------";

/// What the person has answered
pub enum Say<'a> {
    Action(crate::actions::Action),
    Yes,
    No,
    /// Back to the worker from a gate, with what has to change or with the answer to its questions
    Reject(&'a str),
    /// From 1 on
    Option(usize),
    Text(&'a str),
    /// For the worker of a goal at a gate, which answers and changes nothing
    Ask(&'a str),
    /// Take the last answer back.
    Back,
}

/// Where answers go: the cards, and each queue of the view with its home
pub struct Places {
    pub inbox: Engine,
    pub cards: Cards,
    pub queues: Vec<(String, Arc<Settings>)>,
}

fn action_settings<'a>(places: &'a Places, entry: &Value) -> Result<&'a Settings, String> {
    places
        .queues
        .iter()
        .find(|(home, _)| entry["card"]["home"] == *home)
        .map(|(_, settings)| settings.as_ref())
        .ok_or_else(|| "Unknown queue.".into())
}

pub fn preview_land(places: &Places, entry: &Value) -> Result<(), String> {
    crate::actions::preview_land(action_settings(places, entry)?, &places.cards, entry)
}

/// Answer this entry, as it was on the screen. Returns the answer as the view has it, or why nothing has changed, for the
/// person.
pub fn give(
    places: &Places,
    entry: &Value,
    say: Say,
    via: &str,
) -> Result<(Value, Option<String>), String> {
    let direct = |value| (value, None);
    if let Say::Action(action) = say {
        let settings = action_settings(places, entry)?;
        return crate::actions::record(settings, &places.cards, entry, action).map(direct);
    }
    let reply = |say| {
        let (answer, fallback, saved) = into_card(&places.cards, entry, say, via, |card| {
            needs_fallback(places, card)
        })?;
        // Only the view that saved the reply gets here. The cards lock
        // is gone and a failed notification cannot undo the answer.
        if fallback {
            notify_without_daemon(&places.inbox);
        }
        Ok((answer, saved.and_then(|card| handoff(places, &card))))
    };
    if !entry["verdict"].is_object() {
        return reply(say);
    }
    let gate = || AtGate::of(places, entry);
    if entry["no_pr"].is_object() {
        return gate()?.no_pr(say).map(direct);
    }
    if entry["verdict"]["parked"] == true {
        return match say {
            Say::Yes => gate()?.accept().map(direct),
            Say::Reject(feedback) => gate()?.send_back(feedback).map(direct),
            // The rest is for its card, as before the review.
            say => reply(say),
        };
    }
    match say {
        Say::Yes => gate()?.approve().map(direct),
        Say::Reject(feedback) => gate()?.reject(feedback).map(direct),
        Say::Ask(question) => gate()?.ask(question).map(direct),
        // It stands above what an agent has still to read.
        Say::Back if entry["answered"]["state"] == "to_apply" => gate()?.take_back().map(direct),
        say => reply(say),
    }
}

/// Snapshot for the sender only. Neither a listener nor a cursor position proves
/// that the operator will read this card. Never fail an already completed write.
fn handoff(places: &Places, saved: &Card) -> Option<String> {
    if saved.to.is_some() {
        return None;
    }
    let index = places
        .queues
        .iter()
        .position(|(home, _)| saved.home.as_ref() == Some(home))?;
    let settings = &places.queues[index].1;
    settings.check_home().ok()?;
    let home = &settings.home;
    if monitor::read(home).ok()? == pefleet_kernel::monitor::State::Off {
        return None;
    }
    let key = crate::cards::answer_key(saved, saved.waiting_answer()?);
    let position = monitor::delivery::load(home)
        .ok()
        .map(|cursor| monitor::answer_position(&cursor, &key));
    let reason = match position {
        Some(monitor::AnswerPosition::Offered) => "Batch pending",
        Some(monitor::AnswerPosition::Committed) => "Check reply",
        Some(monitor::AnswerPosition::Neither)
            if monitor::listener_kind(home).as_deref() == Ok("absent") =>
        {
            "No listener"
        }
        _ => "Wake unverified",
    };
    let queue = settings.store().read().ok()?;
    queue.check_usable().ok()?;
    let card = places.cards.same(saved)?;
    if id(&card) != id(saved)
        || card.answers != saved.answers
        || !crate::cards::unresolved(&card, Some(&queue))
    {
        return None;
    }
    settings.check_home().ok()?;
    Some(if places.queues.len() > 1 {
        format!("Queue #{} · {reason}", index + 1)
    } else {
        reason.into()
    })
}

/// A daemon can exit at a gate. Its gap warning cannot run then, even
/// if the last listener ended without delivering anything.
fn needs_fallback(places: &Places, card: &Card) -> bool {
    let Some((_, settings)) = places
        .queues
        .iter()
        .find(|(home, _)| card.home.as_ref() == Some(home))
    else {
        return false;
    };
    let home = &settings.home;
    settings.check_home().is_ok()
        && daemon::running(home).is_none()
        && crate::monitor::read(home)
            .is_ok_and(|state| state != pefleet_kernel::monitor::State::Off)
}

fn notify_without_daemon(engine: &Engine) {
    // Relative commands of another queue would run in the wrong directory.
    // Do not wait for a repository lock in the interactive view.
    let trusted = engine
        .settings
        .notifier()
        .is_none_or(|program| !engine.is_in_home(program.path.as_ref()) || engine.has_own_home());
    engine.show(
        "pefleet: unread inbox reply",
        "The daemon is stopped. Return to the original conversation and check pefleet monitor status and pefleet inbox --here.",
        trusted,
    );
}

/// Pause the goal of an entry at its gate, or end the pause, and say what has come of it. Unlike a yes or no, this changes
/// the queue at once and needs no daemon, because nothing has to be sent. It counts only for the stop on the screen.
pub fn pause(places: &Places, entry: &Value, on: bool) -> Result<String, String> {
    let shown = &entry["verdict"];
    let home = shown["home"].as_str().unwrap_or_default();
    let queue = places.queues.iter().find(|(other, _)| other == home);
    let (_, settings) = queue.ok_or("This view does not know its queue.")?;
    let goal = entry["goal"].as_str().unwrap_or_default();
    let event = Event::Pause {
        goal: goal.into(),
        on,
        stop: Some(Stop {
            gate: shown["gate"].as_str().unwrap_or_default().into(),
            since: shown["since"].clone(),
            commit: None,
        }),
    };
    let engine = Engine::new(Settings::clone(settings));
    engine.settings.check_home()?;
    let mut settled = engine
        .settle(&event, &mut |_| Ok(()))
        .map_err(|refused| halt_in_words(Halt::from(refused)))?;
    // The view has the terminal, so the reply is for its note and not for the standard output.
    let mut said = Vec::new();
    settled.effects.retain(|effect| match effect {
        Effect::Reply(text) => {
            said.push(text.clone());
            false
        }
        _ => true,
    });
    let said = said.join(". ") + ".";
    // The queue has the change already, so only the log or a notification may be missing.
    engine
        .follow(settled)
        .map_err(|halt| format!("{said} But: {}", halt_in_words(halt)))?;
    Ok(said)
}

fn halt_in_words(halt: Halt) -> String {
    match halt {
        Halt::Refused(refusal) => format!("{}. Nothing was changed.", refusal.text),
        Halt::NoQueue(fault) => format!("The queue cannot be used: {}", fault.why),
        Halt::Overtaken(why) | Halt::Crash(why) => why,
        Halt::Stopped => "pefleet has to end.".into(),
    }
}

/// Send a goal back because the person has just finished a review with comments. If something is against that, nothing is
/// lost: the comments go along with the next no, and this says why they wait.
pub fn pass_on(settings: &Settings, review: &Review) -> Result<(), String> {
    let (at, shown) = (review.record.at(), &review.record.subject);
    if shown.part.is_some() {
        return Err("They are about one part, and there can be more.".into());
    }
    let is_parked = |goal: &Goal| matches!(goal.status(), Status::Park { .. });
    let is_there = |goal: &Goal| match is_at(goal, at) {
        false if is_parked(goal) && is_stopped_at(goal, at) => Ok(()),
        false => Err("The goal is not at this gate any more."),
        true if goal.cur_step().is_some_and(|gate| gate.is_only_if_asked()) => {
            Err("This gate is for questions, so they are for your answer.")
        }
        true => Ok(()),
    };
    let goal = || {
        let queue = settings.store().read()?;
        let goal = queue.goal(at.goal);
        let goal = goal.ok_or("The goal is not in the queue any more.")?;
        is_there(goal)?;
        Ok::<Goal, String>(goal.clone())
    };
    // Not under the lock, because git can take long. The verdict names the commit, so a later one is noticed too.
    let now = goal()?;
    if is_parked(&now) {
        // No verdict names a parked goal, so it goes back at once. That needs no daemon.
        let mut words = vec!["review", at.goal, SEND_BACK];
        let since = at.since.to_string();
        words.push(&since);
        words.extend([ABOUT, &*shown.to]);
        return pefleet(settings, &words).map(drop);
    }
    let has_moved = match shown.is_change() {
        true => facts::hear_branch_tip(settings, &now)? != shown.to,
        false => facts::artifacts(settings, &now) != shown.files,
    };
    if has_moved {
        return Err("The work has changed during the review.".into());
    }
    let cards = Cards::of(settings.given.as_ref())?;
    let begun = Instant::now();
    let _locked = cards.lock(|| begun.elapsed() > PATIENCE_OF_REVIEW)?;
    goal()?;
    if daemon::running(&settings.home).is_none() {
        return Err("No daemon is running.".into());
    }
    let all = reviews::of_stop(settings, at);
    if all.iter().any(|other| other.is_open) {
        return Err("Another review of this goal is open.".into());
    }
    // Also those that have waited until now. Nobody sees them any more once the goal is back.
    let commented = reviews::with_comments(&all);
    if commented.is_empty() {
        return Err("You have finished another review of the same without comments.".into());
    }
    let reviewed = Reviewed {
        comments: &all_comments(&commented)?,
        how_much: &reviews::how_much(&commented),
    };
    let commit = shown.is_change().then_some(&*shown.to);
    let tool = &review.record.tool;
    settings.check_home()?;
    verdicts::put_review(&settings.verdicts, at, tool, commit, &reviewed)?;
    Ok(())
}

/// Call this pefleet for the queue of these settings, as a person would, and wait for it. Returns what it has said, and fails
/// with that.
fn pefleet(settings: &Settings, words: &[&str]) -> Result<String, String> {
    let given = settings
        .given
        .as_ref()
        .ok_or("Nobody knows how pefleet was called.")?;
    let mut command = daemon::in_background(given);
    if let Some(home) = &settings.expected_home {
        command.arg(crate::settings::EXPECT_HOME).arg(home);
    }
    let output = command.args(words).stdin(Stdio::null()).output();
    let output = output.map_err(|error| format!("cannot start pefleet: {error}"))?;
    let said = String::from_utf8_lossy(&output.stdout).into_owned();
    let said = said + &String::from_utf8_lossy(&output.stderr);
    let said = said.trim().trim_start_matches("pefleet: ").to_string();
    match output.status.success() {
        true => Ok(said),
        false if said.is_empty() => Err(format!("pefleet {} has failed.", words.join(" "))),
        false => Err(said),
    }
}

/// What these reviews say, for the worker. Fails if a request cannot be so long.
pub fn all_comments(reviews: &[&Review]) -> Result<String, String> {
    let text = reviews::feedback(reviews);
    if text.len() <= LONGEST {
        return Ok(text);
    }
    let files = reviews.iter().map(|it| it.said().display().to_string());
    let files: Vec<String> = files.collect();
    Err(format!(
        "They are too long for a request ({} bytes, at most {LONGEST}). Shorten them, and use pefleet reject with --prompt-file. They are in {}.",
        text.len(),
        files.join(" and ")
    ))
}

/// The same for a review that has just ended, whatever came of it. What is in the way is written down.
pub fn after_review(settings: &Settings, review: Review) -> Review {
    match review.ended(How::Comments) {
        true => match pass_on(settings, &review) {
            Ok(()) => review,
            Err(why) => reviews::finish(&review, How::Comments, &why),
        },
        false => review,
    }
}

/// Keep others from changing cards, and from answering at a gate in another view.
fn lock(cards: &Cards) -> Result<Locked<'_>, String> {
    let begun = Instant::now();
    let locked = cards.lock(|| begun.elapsed() > PATIENCE);
    locked.map_err(|why| match begun.elapsed() > PATIENCE {
        true => "Nothing was answered: somebody is changing the cards. Try again.".into(),
        false => why,
    })
}

/// A goal at a gate, as it was on the screen
struct AtGate<'a> {
    cards: &'a Cards,
    home: &'a str,
    settings: &'a Arc<Settings>,
    entry: &'a Value,
    at: At<'a>,
}

impl<'a> AtGate<'a> {
    fn of(places: &'a Places, entry: &'a Value) -> Result<AtGate<'a>, String> {
        let shown = &entry["verdict"];
        let text = |value: &'a Value| value.as_str().unwrap_or_default();
        let home = text(&shown["home"]);
        let queue = places.queues.iter().find(|(other, _)| other == home);
        let (_, settings) = queue.ok_or("This view does not know its queue.")?;
        let since = shown["since"].as_i64();
        Ok(AtGate {
            cards: &places.cards,
            home,
            settings,
            entry,
            at: At {
                goal: text(&entry["goal"]),
                gate: text(&shown["gate"]),
                since: since.ok_or("Nobody knows since when it waits.")?,
            },
        })
    }

    /// The goal, if an answer for this stop can still reach it. Without a daemon, the answer could lie there for days, and
    /// then count for something that nobody remembers.
    fn goal(&self) -> Result<Goal, String> {
        if daemon::running(&self.settings.home).is_none() {
            let start = self.settings.command("start");
            return Err(format!(
                "No daemon is running, so nothing was answered. Start one: {start}"
            ));
        }
        let queue = self.settings.store().read()?;
        let goal = queue.goal(self.at.goal);
        let goal = goal.filter(|goal| is_at(goal, self.at));
        goal.cloned()
            .ok_or_else(|| "It is not at this gate any more. Nothing was answered.".into())
    }

    fn approve(&self) -> Result<Value, String> {
        let no_errand = |goal: &Goal| match goal.has_errand() {
            true if goal.writes_card() => Err(
                "Its worker is on the errand for the card, which has to end first. Nothing was approved.",
            ),
            true if goal.answers_question() => Err(
                "Its worker is answering a question, and that has to end first. Nothing was approved.",
            ),
            true => Err(
                "Its worker is on an errand, which can still change the work. Nothing was approved.",
            ),
            false => Ok(()),
        };
        let goal = self.goal()?;
        no_errand(&goal)?;
        // Not under the lock, because git can take long.
        let (tip, files, reviews) = self.work(&goal)?;
        let seen = |key: &str| self.entry[key].as_str();
        if seen("commit") != Some(&tip) || seen("files") != Some(&files) {
            return Err(
                "The work has changed since you have seen it. Nothing was approved. Look at it again."
                    .into(),
            );
        }
        // Without a commit, the verdict would count for whatever is on the branch by then.
        let commit = Some(tip.as_str()).filter(|tip| !tip.is_empty());
        if commit.is_none() && goal.text("branch").is_some() {
            return Err("git does not find its branch. Nothing was approved.".into());
        }
        let config = &self.settings.kernel;
        let missing = reviews.and_then(|known| goal.review_missing(config, &known, &tip));
        if let Some(missing) = missing {
            return Err(format!("{}. Nothing was approved.", missing.text));
        }
        let _locked = lock(self.cards)?;
        let goal = self.goal()?;
        no_errand(&goal)?;
        self.same_card(&goal, &tip, &files)?;
        // The question has named it, and somebody can have given the goal other steps.
        let next = goal.step(goal.step_idx() + 1).map(|step| step.name());
        if next.as_deref() != self.entry["verdict"]["next"].as_str() {
            return Err("Another step comes next by now. Nothing was approved.".into());
        }
        let files = &files;
        self.put(Ok(Seen { commit, files }), None)
    }

    /// Sending work back is right also if there is more of it by now. So only the stop has to be the same. The comments of
    /// finished reviews go along, and are enough.
    fn reject(&self, feedback: &str) -> Result<Value, String> {
        let feedback = feedback.trim();
        // Under the lock, so that no review ends between the look and the answer
        let _locked = lock(self.cards)?;
        let all = reviews::of_stop(self.settings, self.at);
        let commented = reviews::with_comments(&all);
        let comments = all_comments(&commented)?;
        let how_much = reviews::how_much(&commented);
        let reviewed = (!commented.is_empty()).then_some(Reviewed {
            comments: &comments,
            how_much: &how_much,
        });
        if feedback.is_empty() && reviewed.is_none() {
            return Err("Nothing is written yet. Its worker has to know what to change.".into());
        }
        let asked;
        let back = match self.entry["verdict"]["asks"] == true {
            true => {
                asked = asked_in(&self.entry["card"]);
                Back::Answer {
                    typed: feedback,
                    asked: &asked,
                }
            }
            false => Back::Change(feedback),
        };
        self.goal()?;
        self.put(Err(back), reviewed.as_ref())
    }

    /// An answer about other work than that on the screen is still one, so only the stop has to be the same.
    fn ask(&self, question: &str) -> Result<Value, String> {
        let question = question.trim();
        if question.is_empty() {
            return Err("Nothing is written yet.".into());
        }
        if question.chars().count() > ANSWER {
            return Err(format!("The question has more than {ANSWER} characters."));
        }
        let _locked = lock(self.cards)?;
        let goal = self.goal()?;
        if goal.answers_question() || goal.question_wished().is_some() {
            return Err(
                "Its worker has another question to answer first. Nothing was asked.".into(),
            );
        }
        let result = self.put(Err(Back::Question(question)), None)?;
        // Still under the cards lock. A failed errand or crash must not
        // turn an unanswered question into a clear decision.
        if let Ok(shown) = serde_json::from_value::<Card>(self.entry["card"].clone())
            && let Some(mut card) = _locked.same(&shown)
            && let Some(mut e) = pefleet_kernel::card_times::clarification::Evidence::read(&card)
        {
            if shown.rest.get("clarification_v1") == card.rest.get("clarification_v1") {
                e.questions = e.questions.saturating_add(1);
            } else {
                e.incomplete = true
            }
            e.save(&mut card);
            let _ = _locked.write(&card);
        }
        Ok(result)
    }

    fn put(
        &self,
        answer: Result<Seen, Back>,
        reviewed: Option<&Reviewed>,
    ) -> Result<Value, String> {
        self.settings.check_home()?;
        if crate::actions::pending(self.settings, self.at) {
            return Err("An action is pending. Write a correction on the card first.".into());
        }
        let revision = self.entry["card"]["clarification_v1"]["revision"].as_str();
        let mut proposal = None;
        if let Some(target) = self.entry["proposal_target"].as_str() {
            let tip = self.entry["commit"]
                .as_str()
                .ok_or(verdicts::proposal::STALE)?;
            let files = self.entry["files"]
                .as_str()
                .ok_or(verdicts::proposal::STALE)?;
            self.same_card(&self.goal()?, tip, files)?;
            if verdicts::Files::of(&self.settings.verdicts)
                .waiting(self.at)
                .is_some()
            {
                return Err(verdicts::proposal::STALE.into());
            }
            proposal = Some((target, tip, files));
        }
        let own = verdicts::put(
            &self.settings.verdicts,
            self.at,
            answer,
            reviewed,
            revision,
            proposal,
        )?;
        Ok(given_at_gate(&own))
    }

    fn no_pr(&self, say: Say) -> Result<Value, String> {
        let feedback = match say {
            Say::Yes => None,
            Say::Reject(text) => Some(text),
            _ => return Err("Answer yes or send the proposal back.".into()),
        };
        let engine = Engine::new(Settings::clone(self.settings));
        engine.settings.check_home()?;
        let queue = engine.store.read()?;
        let request = &self.entry["no_pr"];
        let goal = queue
            .goal(self.at.goal)
            .filter(|g| g.at_no_pr() && g.get("no_pr_request") == request)
            .ok_or("This proposal is no longer current.")?;
        let evidence = facts::no_pr_evidence(self.settings, goal, &request["plan"])?;
        let event = Event::AnswerNoPr {
            goal: self.at.goal.into(),
            seen: goal.stamp(),
            request: request.clone(),
            since: self.entry["verdict"]["since"].clone(),
            evidence,
            feedback: feedback.map(String::from),
        };
        let settled = engine
            .settle(&event, &mut |_| Ok(()))
            .map_err(|e| halt_in_words(Halt::from(e)))?;
        let updated = engine.follow(settled).map_err(halt_in_words)?;
        let decision = updated
            .goal(self.at.goal)
            .and_then(|g| g.get("no_pr_decisions").as_array()?.last());
        match decision.and_then(|d| d["decision"].as_str()) {
            Some("approved") => Ok(self.given(Kind::Yes, "", "Finished without a PR.".into())),
            Some("rejected") => {
                Ok(self.given(Kind::No, feedback.unwrap_or_default(), "Sent back.".into()))
            }
            _ => Err("The work changed. The proposal expired and went back to the worker.".into()),
        }
    }

    /// The goal, if it is still parked where the person has seen it
    fn parked(&self) -> Result<Goal, String> {
        let queue = self.settings.store().read()?;
        let goal = queue.goal(self.at.goal);
        let is_there = |goal: &&Goal| {
            matches!(goal.status(), Status::Park { .. }) && is_stopped_at(goal, self.at)
        };
        goal.filter(is_there)
            .cloned()
            .ok_or_else(|| "It is not parked there any more. Nothing was answered.".into())
    }

    /// Accept a parked goal, as `accept` does, but only if its work is still the one on the screen.
    fn accept(&self) -> Result<Value, String> {
        let goal = self.parked()?;
        // Not under any lock, because git can take long.
        let (tip, _, _) = self.work(&goal)?;
        if self.entry["commit"].as_str() != Some(&tip) {
            return Err(
                "The work has changed since you have seen it. Nothing was accepted. Look at it again."
                    .into(),
            );
        }
        self.check_park_card()?;
        let since = self.at.since.to_string();
        let said = pefleet(
            self.settings,
            &["accept", "--inbox-park", &since, self.at.goal],
        )?;
        Ok(self.given(Kind::Yes, "", said))
    }

    /// A condition-only card may have replaced the proposal during the review.
    fn check_park_card(&self) -> Result<(), String> {
        let goal = self.parked()?;
        let _locked = lock(self.cards)?;
        let current = self.current_card(&goal)?;
        if current.is_some_and(|c| c.text.wait_only == Some(true)) {
            return Err("No decision requested while waiting for a condition.".into());
        }
        Ok(())
    }

    /// Send a parked goal back with what the person has written and the comments of their reviews. Like at a gate, that is
    /// right also if there is more work by now.
    fn send_back(&self, feedback: &str) -> Result<Value, String> {
        self.check_park_card()?;
        let feedback = feedback.trim();
        let scratch = Scratch::new("answer")?;
        let file = scratch.path().join("written");
        let failed = |error| format!("cannot write {}: {error}", file.display());
        fs::write(&file, feedback).map_err(failed)?;
        let file = file.to_string_lossy();
        let since = self.at.since.to_string();
        let words = ["review", self.at.goal, SEND_BACK, &since, WRITTEN, &file];
        let said = pefleet(self.settings, &words)?;
        Ok(self.given(Kind::No, feedback, said))
    }

    /// What the view shows of an answer that pefleet has already taken
    fn given(&self, answer: Kind, text: &str, said: String) -> Value {
        json!({"answer": answer, "option": null, "text": text, "at": now(), "via": "", "said": said})
    }

    /// This works without a daemon too.
    fn take_back(&self) -> Result<Value, String> {
        let given_at = self.entry["answered"]["given"]["at"].as_i64();
        let _locked = lock(self.cards)?;
        self.settings.check_home()?;
        verdicts::take_back(
            &self.settings.verdicts,
            self.at,
            given_at.unwrap_or_default(),
        )?;
        Ok(Value::Null)
    }

    /// The commit of the branch, the fingerprint of the files, and what is known about reviews if the gate needs one, as they
    /// are now
    fn work(&self, goal: &Goal) -> Result<(String, String, Option<Reviews>), String> {
        let (to, answer) = mpsc::channel();
        let needs_review = goal.needs_review(&self.settings.kernel);
        // A refusal can leave the view open. End this lookup with the attempt.
        let questions = Owner::new();
        let (mut settings, goal) = (self.settings.as_ref().clone(), goal.clone());
        settings.git_calls = Some(questions.calls.clone());
        let look = move || {
            let tip = facts::hear_branch_tip(&settings, &goal);
            let _ = to.send(tip.map(|tip| {
                let files = facts::artifacts(&settings, &goal);
                (tip, files, reviews::needed(&settings, &goal))
            }));
        };
        // Signals are for the thread that has the terminal.
        stop::without_signals(|| thread::spawn(look));
        // A helper may have to say which parts there are.
        let patience = match needs_review {
            true => GIT_PATIENCE + reviews::PARTS_LIMIT,
            false => GIT_PATIENCE,
        };
        let silent = |_| "git does not answer, so nothing was approved. Try again.".to_string();
        answer
            .recv_timeout(patience)
            .map_err(silent)?
            .map_err(|why| {
                format!("git does not say where the work is, so nothing was approved: {why}")
            })
    }

    /// Is the card still the one that the person has read, and about this work? If there was none, there is still none.
    fn current_card(&self, goal: &Goal) -> Result<Option<Card>, String> {
        let mut cards = self.cards.all().into_iter();
        let card = cards.find(|card| {
            card.home.as_deref() == Some(self.home)
                && card.goal.as_deref() == Some(goal.id())
                && card.fit(Some(goal), None, None) != Fit::Over
        });
        let shown: Option<Card> = serde_json::from_value(self.entry["card"].clone()).ok();
        if card.as_ref().map(id) != shown.as_ref().map(id) {
            return Err("The card has changed. Read it, and answer again.".into());
        }
        Ok(card)
    }

    fn same_card(&self, goal: &Goal, tip: &str, files: &str) -> Result<(), String> {
        let card = self.current_card(goal)?;
        match card.map(|card| card.fit(Some(goal), Some(tip), Some(files))) {
            None | Some(Fit::Now) => Ok(()),
            Some(_) => Err("The card is about other work. Nothing was approved.".into()),
        }
    }
}

/// The questions that the person has read and the recommendations for them, quoted below their answer. Nothing without a card
fn asked_in(card: &Value) -> String {
    let mut asked = String::new();
    for (title, key) in [
        ("This is what was asked", "decide"),
        ("This was recommended", "recommend"),
        ("Reason", "reason"),
    ] {
        let text = card[key].as_str().unwrap_or_default().trim();
        if !text.is_empty() {
            let lines = text.lines().map(|line| format!("\n> {line}"));
            asked += &format!("\n\n{title}:\n{}", lines.collect::<String>());
        }
    }
    asked
}

/// Put an answer into the card of this entry, for an agent.
fn into_card(
    cards: &Cards,
    entry: &Value,
    say: Say,
    via: &str,
    needs_fallback: impl FnOnce(&Card) -> bool,
) -> Result<(Value, bool, Option<Card>), String> {
    let shown: Card = serde_json::from_value(entry["card"].clone())
        .map_err(|_| "There is no card that can be answered.".to_string())?;
    // What was answered since then is not in the `id`.
    let is_as_shown = |card: &Card| card.answers == shown.answers;
    let locked = lock(cards)?;
    let Some(mut card) = locked.same(&shown) else {
        return Err("It is not open any more.".into());
    };
    if id(&card) != id(&shown) {
        return Err("The card has changed. Read it, and answer again.".into());
    }
    if matches!(say, Say::Back) {
        if !is_as_shown(&card) {
            // Reading the displayed answer changes its receipt, not its identity.
            let mut displayed = shown.answers.clone();
            if let (Some(last), Some(current)) = (displayed.last_mut(), card.answers.last())
                && current.taken_at.is_some()
            {
                last.taken_at = current.taken_at;
                last.taken_by.clone_from(&current.taken_by);
                if displayed == card.answers {
                    return Err("Too late: somebody has read it already.".into());
                }
            }
            return Err("There is another answer now. Look at that first.".into());
        }
        if card.waiting_answer().is_none() {
            return Err(match card.answers.is_empty() {
                true => "There is nothing to take back.".into(),
                false => "Too late: somebody has read it already.".into(),
            });
        }
        card.answers.pop();
        locked.write(&card)?;
        return Ok((Value::Null, false, None));
    }
    let mut answer = make_answer(&card, say, via)?;
    if card.to.is_none() {
        answer
            .rest
            .insert("reply_id".into(), json!(monitor::wake::id()?));
    }
    // Somebody has read an answer that this person has not seen, or their own one. They could say the opposite of it, or
    // the same for a second time.
    if !is_as_shown(&card) {
        return Err("Somebody has read an answer in the meantime. Look at that first.".into());
    }
    // Check after waiting for the cards lock. Publish the decision with
    // the answer so a starting daemon cannot also claim the same reply.
    let fallback = card.to.is_none() && needs_fallback(&card);
    if fallback {
        answer
            .rest
            .insert(crate::monitor::FALLBACK.into(), json!(true));
    }
    let given = given(&answer);
    card.answers.push(answer);
    locked.write(&card)?;
    Ok((given, fallback, Some(card)))
}

fn make_answer(card: &Card, say: Say, via: &str) -> Result<Answer, String> {
    let (answer, option, text) = match say {
        Say::Back | Say::Action(_) => return Err("There is no answer to record.".into()),
        Say::Yes => (Kind::Yes, None, ""),
        Say::No => (Kind::No, None, ""),
        Say::Reject(_) | Say::Ask(_) => return Err("It is not at a gate.".into()),
        Say::Option(number) => {
            let options = &card.text.options;
            let option = number.checked_sub(1).and_then(|at| options.get(at));
            let text = option.map(String::as_str).unwrap_or_default();
            (Kind::Option, Some(number), text)
        }
        Say::Text(text) => (Kind::Text, None, text),
    };
    // No two answers of a card have the same time, because that tells them apart.
    let last = card.answers.last().map_or(0, |last| last.at);
    let answer = Answer {
        answer,
        option,
        text: text.trim().into(),
        at: now().max(last + 1),
        via: via.into(),
        taken_at: None,
        taken_by: None,
        rest: Default::default(),
    };
    card.may_answer(&answer)?;
    Ok(answer)
}

/// Let the person go on with their text in an editor, with the card below it. `editor` is a command as the shell takes it,
/// like that of git. The terminal has to be free for it.
pub fn edit(editor: &str, entry: &Value, text: &str) -> Result<String, String> {
    let scratch = Scratch::new("answer")?;
    let file = scratch.path().join("answer.md");
    let card = &entry["card"];
    let part = |key: &str| card[key].as_str().unwrap_or_default().trim();
    let mut below = [
        "title",
        "about",
        "purpose",
        "progress",
        "obstacle",
        "decide",
        "recommend",
        "reason",
        "waits",
        "until",
        "unsure",
    ]
    .map(part)
    .into_iter()
    .filter(|v| !v.is_empty())
    .map(str::to_owned)
    .collect::<Vec<_>>();
    for (key, label) in [("options", "Option"), ("more", "Source")] {
        if let Some(list) = card[key].as_array() {
            for (i, value) in list.iter().enumerate() {
                if let Some(line) = value.as_str() {
                    below.push(format!("{label} {}: {line}", i + 1));
                }
            }
        }
    }
    // A goal at a gate can have no card.
    let below = match card.is_object() {
        true => below.join("\n\n"),
        false => entry["first_line"].as_str().unwrap_or_default().into(),
    };
    let whole = format!(
        "{text}\n\n{END}\nOnly what is above that line is your answer. Nothing is sent yet when you leave the editor.\n\n{below}\n"
    );
    fs::write(&file, whole).map_err(|error| format!("cannot write {}: {error}", file.display()))?;
    run(editor, &file)?;
    let written = fs::read(&file);
    let written = written.map_err(|error| format!("cannot read {}: {error}", file.display()))?;
    let Ok(written) = String::from_utf8(written) else {
        return Err("The text from the editor is not UTF-8, so it was not taken.".into());
    };
    let mut lines = written.lines();
    let own: Vec<&str> = lines.by_ref().take_while(|line| *line != END).collect();
    Ok(own.join("\n").trim_end().into())
}

fn run(editor: &str, file: &Path) -> Result<(), String> {
    let command = format!("{editor} \"$@\"");
    let args = [
        "-c".as_ref(),
        command.as_ref(),
        editor.as_ref(),
        file.as_os_str(),
    ];
    let ended = Program::new("/bin/sh").on_terminal(&args)?;
    match ended.success() {
        true => Ok(()),
        false => Err(format!(
            "The editor \"{editor}\" has failed ({ended}), so the text is as it was."
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Given;
    use serde_json::json;

    /// The directory of a user with one open card, and what the view has of that
    fn one_card(scratch: &Scratch) -> (Cards, Value) {
        let given = Given {
            environment: [("XDG_STATE_HOME".into(), scratch.path().into())].into(),
            executable: "pefleet".into(),
            arguments: Vec::new(),
            dir: scratch.path().into(),
        };
        let cards = Cards::of(Some(&given)).unwrap();
        let card = json!({"name": "ask", "goal": null, "home": null, "dir": "/somewhere", "from": "me", "by": null,
            "asked_at": 5, "title": "T", "about": "A", "decide": "D", "recommend": "R", "unsure": "U",
            "stop": null, "commit": null, "files": ""});
        let card: Card = serde_json::from_value(card).unwrap();
        cards.lock(|| false).unwrap().write(&card).unwrap();
        let shown = shown(&cards);
        (cards, shown)
    }

    fn shown(cards: &Cards) -> Value {
        json!({"card": cards.all()[0]})
    }

    fn take(cards: &Cards) {
        let mut card = cards.all().remove(0);
        card.answers.last_mut().unwrap().taken_at = Some(now());
        cards.lock(|| false).unwrap().write(&card).unwrap();
    }

    #[test]
    fn nobody_answers_without_having_seen_the_answer_before() {
        let scratch = Scratch::new("test").unwrap();
        let (cards, old) = one_card(&scratch);
        into_card(&cards, &old, Say::No, "", |_| false).unwrap();
        let refused = into_card(&cards, &old, Say::Yes, "", |_| false).unwrap_err();
        assert!(refused.contains("already"), "{refused}");
        let waiting = shown(&cards);
        take(&cards);
        // Neither the opposite nor the same once more
        for say in [Say::Yes, Say::No, Say::Text("a")] {
            let refused = into_card(&cards, &old, say, "", |_| false).unwrap_err();
            assert!(refused.contains("Look at that first"), "{refused}");
        }
        let late = into_card(&cards, &waiting, Say::Back, "", |_| false).unwrap_err();
        assert!(late.contains("Too late"), "{late}");
        assert_eq!(cards.all()[0].answers.len(), 1);
        // Whoever has seen it can say more.
        into_card(&cards, &shown(&cards), Say::Text("a"), "", |_| false).unwrap();
        // This is not the answer that was on the screen.
        let refused = into_card(&cards, &waiting, Say::Back, "", |_| false).unwrap_err();
        assert!(refused.contains("another answer"), "{refused}");
        into_card(&cards, &shown(&cards), Say::Back, "", |_| false).unwrap();
        assert_eq!(cards.all()[0].answers.len(), 1);
    }
}
