//! The one place where a decision of the kernel gets into the queue. What follows from it is in [`crate::chain`].

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, IsTerminal, Write};
use std::mem::ManuallyDrop;
use std::os::fd::FromRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use pefleet_kernel::queue::{AnswerRoute, is_of_newer};
use pefleet_kernel::text::fmt_secs;
use pefleet_kernel::times::{moves, turns};
use pefleet_kernel::{Decision, Effect, Event, Kind, Queue, Refusal, Time, decide};
use serde_json::{Value, json};

use crate::asleep::Sleeper;
use crate::beside::Beside;
use crate::drivers::{self, program::Program};
use crate::history;
use crate::settings::Settings;
use crate::store::{Locked, Store};

/// With hardly any space left, writing can work and fail in turns. A person hears of another outage only if it is still
/// there so long after the last notification. The log has each of them.
const TELL_AGAIN: Duration = Duration::from_secs(5 * 60);

/// How long a queue that cannot be read gets before another look. Somebody may be saving it, and then only a part of it
/// is there for a moment.
const SECOND_LOOK: Duration = Duration::from_secs(1);

/// Why a command ends without success
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    Told(String),
    /// Problems of the queue, one per line
    Lines(String),
    /// There is no such command.
    Usage,
    /// End with this code. Everything has been said.
    Exit(i32),
}

impl From<String> for Failure {
    fn from(why: String) -> Self {
        Failure::Told(why)
    }
}

/// What keeps the queue from being used
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The queue can be read, but not locked or written.
    Write,
    Read,
    /// It cannot be read, because a newer pefleet has written it.
    Newer,
    /// The file can be read, but the rules cannot work with what is in there.
    Damaged,
}

/// The queue could not be used. This says what was found then, since another look can find something else.
#[derive(Clone, Debug)]
pub struct Fault {
    pub trouble: Trouble,
    pub why: String,
}

impl Fault {
    pub fn new(trouble: Trouble, why: String) -> Self {
        Fault { trouble, why }
    }

    /// For what goes wrong with the lock or with a write
    pub fn write(why: String) -> Self {
        Fault::new(Trouble::Write, why)
    }
}

#[derive(Debug)]
pub enum Refused {
    /// Nothing was decided.
    Kernel(Refusal),
    /// The queue could not be locked, read or replaced, so it is as it was.
    NoQueue(Fault),
    /// It could not be read under the lock, and nobody has looked a second time yet.
    Unreadable(String),
    Failure(Failure),
}

impl Refused {
    /// What is wrong with the queue, if that is the reason. Then the same can work later.
    pub fn outage(&self) -> Option<Fault> {
        match self {
            Refused::NoQueue(fault) => Some(fault.clone()),
            Refused::Unreadable(why) => Some(Fault::new(Trouble::Read, why.clone())),
            Refused::Kernel(refusal) if refusal.kind == Kind::Damaged => {
                Some(Fault::new(Trouble::Damaged, refusal.text.clone()))
            }
            Refused::Kernel(_) | Refused::Failure(_) => None,
        }
    }
}

impl From<Failure> for Refused {
    fn from(failure: Failure) -> Self {
        Refused::Failure(failure)
    }
}

impl From<String> for Refused {
    fn from(why: String) -> Self {
        Refused::Failure(why.into())
    }
}

/// A decision that has been written
pub struct Settled {
    /// The queue before it, as it was under the lock
    pub before: Queue,
    pub queue: Queue,
    /// What to do now, in this order
    pub effects: Vec<Effect>,
    /// It answers a command, as [`Decision::own`] says.
    pub own: bool,
}

/// Evidence for one settlement only. Never inherited by follow-up events.
#[derive(Clone, Copy)]
pub(crate) enum AnswerSource<'a> {
    Migrated {
        verify: &'a dyn Fn(&Queue) -> Result<(), String>,
        snapshot: &'a str,
        reference: &'a str,
        revision: &'a str,
    },
    Operator(&'a str),
    PrepareLogin(&'a pefleet_kernel::Goal, &'a str),
    Inbox(Option<Time>, AnswerRoute),
    Park,
}

struct CardGuard {
    preparing: bool,
    cards: crate::cards::Cards,
    card: pefleet_kernel::cards::Card,
    goal: pefleet_kernel::Goal,
}

impl CardGuard {
    fn login(
        engine: &Engine,
        goal: &pefleet_kernel::Goal,
        alive: bool,
        reference: &str,
    ) -> Result<Self, Refused> {
        let settings = &engine.settings;
        let cards = crate::cards::Cards::of(settings.given.as_ref())?;
        let place = crate::cards::Place::of(settings)?;
        let stale = || "Check the current login request in inbox before preparing it.".to_string();
        let card = cards
            .same(&place.card(goal.id(), true, 0))
            .ok_or_else(stale)?;
        if !place.has(&card) || crate::cards::id(&card) != reference {
            return Err(stale().into());
        }
        let page = card.login_page(goal).ok_or_else(stale)?;
        if !crate::facts::login::verified(settings, goal, &card) {
            return Err(stale().into());
        }
        if !crate::facts::login::check(&page).failed() {
            return Err("The page already answers. Check inbox.".to_string().into());
        }
        // Neither a worker nor the terminal it occupied is reserved during the probe.
        let unchanged = match crate::facts::presence(settings, goal) {
            drivers::Presence::Gone => !alive,
            drivers::Presence::Alive {
                status: drivers::Status::Idle | drivers::Status::Done,
                ..
            } => alive && matches!(crate::facts::intruder(settings, goal), Ok(None)),
            _ => false,
        };
        if !unchanged {
            return Err("The worker changed or is no longer idle. Check inbox."
                .to_string()
                .into());
        }
        Ok(Self {
            preparing: true,
            cards,
            card,
            goal: goal.clone(),
        })
    }

    fn check(engine: &Engine, id: &str, reference: &str, event: &Event) -> Result<Self, Refused> {
        let settings = &engine.settings;
        let cards = crate::cards::Cards::of(settings.given.as_ref())?;
        let place = crate::cards::Place::of(settings)?;
        let stale =
            || "The answer or work changed. Check the latest answer and stop again.".to_string();
        let card = cards.same(&place.card(id, true, 0)).ok_or_else(stale)?;
        let queue = engine.read()?;
        let goal = queue.goal(id).ok_or_else(stale)?;
        let tip = crate::facts::hear_branch_tip(settings, goal)?;
        let files = crate::facts::artifacts(settings, goal);
        if crate::cards::answer_ref(&card, settings).as_deref() != Some(reference)
            || card.name != id
            || !place.has(&card)
            || card.goal.as_deref() != Some(id)
            || card.fit(Some(goal), Some(&tip), Some(&files)) != pefleet_kernel::cards::Fit::Now
            || matches!(event,Event::Approve{commit,..}|Event::Reject{commit,..} if *commit!=tip)
        {
            return Err(stale().into());
        }
        Ok(Self {
            preparing: false,
            cards,
            card,
            goal: goal.clone(),
        })
    }
}

pub struct Engine {
    pub settings: Settings,
    pub store: Store,
    /// Has the log said that the history cannot be written?
    history_fails: AtomicBool,
    /// Why notifications may not have reached anybody, as far as the log has said it
    unheard: Mutex<BTreeSet<String>>,
    outage: Mutex<Option<Outage>>,
    /// When a person was last told of one
    told_outage: Mutex<Option<Instant>>,
    /// What shows that the home is still the same: the home, or its `daemon.lock` in the daemon, which another process
    /// would leave alone. With its number in the file system, if it was there
    anchor: (PathBuf, Option<(u64, u64)>),
    /// Only in the daemon: two processes would write down the same sleep twice
    sleeper: Option<Sleeper>,
    /// Only in the daemon: the checks whose programs run beside the rounds
    pub(crate) beside: Beside,
}

/// The queue cannot be used, and the log says so.
struct Outage {
    since: Time,
    why: String,
    trouble: Trouble,
    /// Has a person been told?
    told: bool,
}

impl Engine {
    pub fn new(settings: Settings) -> Self {
        let store = settings.store();
        let home = settings.home.clone();
        let number = number_of(&home).ok();
        Engine {
            settings,
            store,
            history_fails: AtomicBool::new(false),
            unheard: Mutex::default(),
            outage: Mutex::new(None),
            told_outage: Mutex::new(None),
            anchor: (home, number),
            sleeper: None,
            beside: Beside::default(),
        }
    }

    /// For the daemon: notice from now on when the machine sleeps.
    pub fn notice_sleep(&mut self) {
        self.sleeper = Some(Sleeper::new());
    }

    /// Write down now that the machine has slept, if it has. Every decision does that too, so this is for what the
    /// queue tells without one. Should it fail, the next one tries again.
    pub fn write_sleep(&self) {
        let news = self.sleeper.as_ref().and_then(Sleeper::news);
        if news.is_some()
            && let Ok(lock) = self.lock()
        {
            let _ = self.write_sleep_in(&lock);
        }
    }

    pub(crate) fn write_sleep_in(&self, lock: &Locked) -> Result<(), Refused> {
        let Some(sleeper) = &self.sleeper else {
            return Ok(());
        };
        let Some(news) = sleeper.news() else {
            return Ok(());
        };
        let event = Event::Slept { secs: news.secs };
        // The kernel refuses a damaged queue. Nothing else is decided then either, apart from what a person wants.
        let queue = lock.read().map_err(Refused::Unreadable)?;
        let Ok(decision) = decide(&queue, &event, &self.settings.kernel, now()) else {
            return Ok(());
        };
        #[expect(
            clippy::disallowed_methods,
            reason = "the kernel has decided that the machine slept"
        )]
        lock.replace(&decision.queue)
            .map_err(|why| Refused::NoQueue(Fault::write(why)))?;
        sleeper.is_written(&news);
        for effect in decision.effects {
            if let Effect::Log(text) = effect {
                self.log(&text);
            }
        }
        Ok(())
    }

    /// For the daemon: it has lost its home also if only the content is gone. `number` is that of the file which it has
    /// open. By now, another one can be at the path.
    pub fn hold_on_to(&mut self, file: PathBuf, number: Option<(u64, u64)>) {
        self.anchor = (file, number);
    }

    /// Has the home been removed, moved or replaced since this process began? Then nothing more is to be done in it.
    fn is_lost(&self) -> bool {
        let (path, then) = &self.anchor;
        match number_of(path) {
            Ok(now) => then.is_some_and(|then| then != now),
            Err(error) => error.kind() == ErrorKind::NotFound,
        }
    }

    /// Was there a home when this process began, and is it lost?
    pub(crate) fn has_lost_its_home(&self) -> bool {
        self.anchor.1.is_some() && self.is_lost()
    }

    /// Should a round begin nothing more? Either this process has to end, or its home is another one.
    pub fn is_over(&self) -> bool {
        self.settings.stopped() || self.has_lost_its_home()
    }

    /// The lock of the queue, but only if that is still the queue of our home. Whatever changes the queue gets the lock
    /// here and not from the [`Store`].
    ///
    /// It asks once it has the lock, because an answer from before would say nothing about the home that the lock is in.
    /// If somebody replaces the home afterwards, the lock goes with the old one, and [`Locked::replace`] refuses, also if
    /// the new one is a copy with a lock in it.
    pub fn lock(&self) -> Result<Locked<'_>, String> {
        #[expect(clippy::disallowed_methods, reason = "all others get the lock here")]
        let lock = self.store.lock()?;
        self.checked_home(lock)
    }

    /// Reprobe the external evidence next round if a writer has the queue.
    pub(crate) fn lock_now(&self) -> Result<Locked<'_>, String> {
        #[expect(
            clippy::disallowed_methods,
            reason = "the engine checks the home under the lock"
        )]
        let lock = self.store.lock_within(0, Duration::ZERO)?;
        self.checked_home(lock)
    }

    fn checked_home<'a>(&self, lock: Locked<'a>) -> Result<Locked<'a>, String> {
        if self.has_lost_its_home() {
            let home = self.settings.home.display();
            return Err(format!(
                "{home} has been removed, moved or replaced meanwhile, so nothing is written there"
            ));
        }
        Ok(lock)
    }

    /// The queue, for whatever a round does. Nobody hears of one that can be read again a moment later. In an outage,
    /// there is no second look, because it would hold up each part of a round.
    ///
    /// It can be damaged all the same. The kernel says what can still be decided then, see [`Refused::outage`].
    pub fn read(&self) -> Result<Queue, Refused> {
        let mut found = self.store.read();
        let is_known = self.outage().is_some();
        if found.is_err() && !is_known && self.pause(SECOND_LOOK) {
            found = self.store.read();
        }
        let was_unusable = |outage: &Outage| outage.trouble != Trouble::Write;
        let is_usable = |queue: &Queue| queue.check_usable().is_ok();
        if self.outage().as_ref().is_some_and(was_unusable) && found.as_ref().is_ok_and(is_usable) {
            self.end_outage();
        }
        found.map_err(|why| Refused::NoQueue(Fault::new(Trouble::Read, why)))
    }

    /// What is wrong with the queue now, whether or not it can be written
    fn unusable(&self) -> Option<Fault> {
        let why = match self.store.read() {
            Ok(queue) => return Some(Fault::new(Trouble::Damaged, queue.check_usable().err()?)),
            Err(why) => why,
        };
        let newer = self.store.json().is_ok_and(|queue| is_of_newer(&queue));
        let trouble = if newer { Trouble::Newer } else { Trouble::Read };
        Some(Fault::new(trouble, why))
    }

    /// Decide on the queue as it is under the lock, and write the result. `before_write` gets the new queue
    /// once the kernel has agreed, and can still prevent the write. It runs under the lock, which others
    /// wait for, so it must not take long. The lock is gone when this returns.
    pub fn settle(
        &self,
        event: &Event,
        before_write: &mut dyn FnMut(&Queue) -> Result<(), Failure>,
    ) -> Result<Settled, Refused> {
        self.settle_checked(event, &mut |_, after| before_write(after))
    }

    /// Check the observation on which a command was based against the locked queue.
    pub(crate) fn settle_checked(
        &self,
        event: &Event,
        before_write: &mut dyn FnMut(&Queue, &Queue) -> Result<(), Failure>,
    ) -> Result<Settled, Refused> {
        self.settle_observed(event, None, before_write)
    }

    pub(crate) fn settle_answer(
        &self,
        event: &Event,
        source: Option<AnswerSource<'_>>,
    ) -> Result<Settled, Refused> {
        self.settle_observed(event, source, &mut |_, _| Ok(()))
    }

    fn settle_observed(
        &self,
        event: &Event,
        source: Option<AnswerSource<'_>>,
        before_write: &mut dyn FnMut(&Queue, &Queue) -> Result<(), Failure>,
    ) -> Result<Settled, Refused> {
        let settled = loop {
            let taken = if let Some(AnswerSource::Operator(reference)) = source {
                let id = match event {
                    Event::Approve { goal, .. }
                    | Event::Reject { goal, .. }
                    | Event::Continue { goal, .. }
                    | Event::Accept { goal, .. } => goal,
                    _ => return Err("Unexpected answer reference".to_string().into()),
                };
                Some(CardGuard::check(self, id, reference, event)?)
            } else if let Some(AnswerSource::PrepareLogin(goal, reference)) = source {
                let Event::Continue {
                    goal: id, alive, ..
                } = event
                else {
                    return Err("Unexpected login request".to_string().into());
                };
                if id != goal.id() {
                    return Err("The login request changed.".to_string().into());
                }
                Some(CardGuard::login(self, goal, *alive, reference)?)
            } else {
                None
            };
            let refused = |why| Refused::NoQueue(Fault::write(why));
            let lock = self.lock().map_err(refused)?;
            let settled =
                self.settle_checked_in(&lock, event, before_write, taken.as_ref(), source);
            drop(lock);
            match settled {
                // The second look comes without the lock, for which others wait.
                Err(Refused::Unreadable(_)) => drop(self.read()?),
                settled => break settled,
            }
        };
        // Some things can be written next to a damaged goal, and the others still wait.
        let works = |s: &Settled| s.queue != s.before && s.queue.check_usable().is_ok();
        if settled.as_ref().is_ok_and(works) {
            self.end_outage();
        }
        settled
    }

    /// The same for a caller that has the lock from [`Engine::lock`] and keeps it.
    pub fn settle_in(
        &self,
        lock: &Locked,
        event: &Event,
        before_write: &mut dyn FnMut(&Queue) -> Result<(), Failure>,
    ) -> Result<Settled, Refused> {
        self.settle_checked_in(lock, event, &mut |_, after| before_write(after), None, None)
    }

    pub(crate) fn settle_inbox_in(
        &self,
        lock: &Locked,
        event: &Event,
        saved: Option<Time>,
    ) -> Result<Settled, Refused> {
        self.settle_checked_in(
            lock,
            event,
            &mut |_, _| Ok(()),
            None,
            Some(AnswerSource::Inbox(saved, AnswerRoute::Inbox)),
        )
    }

    fn settle_checked_in(
        &self,
        lock: &Locked,
        event: &Event,
        before_write: &mut dyn FnMut(&Queue, &Queue) -> Result<(), Failure>,
        taken: Option<&CardGuard>,
        source: Option<AnswerSource<'_>>,
    ) -> Result<Settled, Refused> {
        // The time comes first. So no sleep is in it that the queue does not know of.
        let now = now();
        self.write_sleep_in(lock)?;
        let before = lock.read().map_err(Refused::Unreadable)?;
        let mut decision =
            decide(&before, event, &self.settings.kernel, now).map_err(Refused::Kernel)?;
        // A concurrent correction either wins here or is written after the decision.
        let _held = if let Some(taken) = taken {
            let lock = taken.cards.lock(|| true)?;
            let card = &taken.card;
            let stop = card
                .goal
                .as_deref()
                .and_then(|id| before.goal(id))
                .and_then(pefleet_kernel::cards::Stop::of);
            if before.goal(taken.goal.id()) != Some(&taken.goal)
                || lock.same(card).as_ref() != Some(card)
                || stop.is_none()
                || (!taken.preparing
                    && card.answers.last().and_then(|a| a.rest.get("taken_stop"))
                        != Some(&json!(stop)))
            {
                return Err("The answer or stop changed. Recheck before acting."
                    .to_string()
                    .into());
            }
            if let Some(stop) = stop
                && stop.gate.is_some()
                && let Some(since) = stop.since
                && crate::files::has_verdict(&self.settings.verdicts, &card.name, since)
                    .unwrap_or(true)
            {
                return Err(
                    "A gate answer may already be waiting. Check inbox before acting."
                        .to_string()
                        .into(),
                );
            }
            Some(lock)
        } else {
            None
        };
        let answer = taken
            .filter(|t| !t.preparing)
            .and_then(|t| t.card.answers.last());
        let (route, saved) = match source {
            Some(AnswerSource::Migrated { verify, .. }) => {
                verify(&before)?;
                (Some(AnswerRoute::Operator), None)
            }
            Some(AnswerSource::Inbox(at, route)) => (Some(route), Some(at)),
            Some(AnswerSource::Park) => (Some(AnswerRoute::Inbox), None),
            Some(AnswerSource::Operator(_)) => {
                (Some(AnswerRoute::Operator), answer.map(|a| Some(a.at)))
            }
            _ => (None, None),
        };
        let result = decision.record_answer(&before, event, route, now)?;
        let Decision {
            queue,
            parks,
            effects,
            own,
        } = decision;
        before_write(&before, &queue)?;
        let mut queue = queue;
        if queue != before {
            if let Some(AnswerSource::Migrated {
                snapshot,
                reference,
                revision,
                ..
            }) = source
            {
                queue.record_application(
                    event,
                    snapshot.into(),
                    reference.into(),
                    revision.into(),
                    None,
                    now,
                );
                if queue
                    .application(snapshot)
                    .is_none_or(|v| v["reference"] != reference)
                {
                    return Err("Cannot record the external decision".to_string().into());
                }
            }
            // Preserve the exact source before replacing the queue. A later
            // notification may repeat, or outlive both the card and the goal.
            if (taken.is_some() || saved.is_some())
                && let Event::Approve { goal, .. }
                | Event::Reject { goal, .. }
                | Event::Continue { goal, .. }
                | Event::Accept { goal, .. } = event
                && let Some(previous) = before.goal(goal)
                && let Ok((dir, _)) = self.settings.exchange()
            {
                use crate::queues::digest;
                let snapshot = digest(json!(previous.json()).to_string());
                if dir.join(format!("watch-{snapshot}")).is_file() {
                    let source = match taken {
                        Some(t) if !t.preparing => {
                            crate::cards::answer_ref(&t.card, &self.settings)
                                .zip(t.card.answers.last())
                                .map(|(r, a)| {
                                    (
                                        digest(json!([r, a.at, a.text]).to_string()),
                                        crate::cards::id(&t.card),
                                    )
                                })
                        }
                        None => saved.flatten().and_then(|at| {
                            crate::files::claimed_answer(&self.settings.verdicts, event, at)
                                .map(|(bytes, revision)| (digest(bytes), revision))
                        }),
                        _ => None,
                    };
                    if let Some((reference, card)) = source {
                        queue.record_application(
                            event,
                            snapshot,
                            reference,
                            card,
                            if taken.is_none() {
                                saved.flatten()
                            } else {
                                None
                            },
                            now,
                        );
                    }
                }
            }
            #[expect(
                clippy::disallowed_methods,
                reason = "this is where a decision gets into the queue"
            )]
            lock.replace(&queue)
                .map_err(|why| Refused::NoQueue(Fault::write(why)))?;
            // Under the same lock, so that the lines are in the order of the decisions
            let config = &self.settings.kernel;
            let mut moves = moves(&before, &queue, event, config, now, &parks);
            if let Some(result) = result
                && let Some(at) = saved
                && let Some(line) = moves.iter_mut().find(|m| m.goal == result.goal)
            {
                line.answer_v1 = Some(json!({"route":result.route,
                    "saved_at":at,"taken_at":answer.and_then(|a|a.taken_at),
                    "kind":result.kind,"since":result.since,"step":result.step}));
            }
            let mut lines: Vec<Value> = moves.iter().map(|line| json!(line)).collect();
            let turns = turns(&before, &queue, config, now);
            lines.extend(turns.iter().map(|line| json!(line)));
            self.remember(&lines);
        }
        Ok(Settled {
            before,
            queue,
            effects,
            own,
        })
    }

    /// Tell the person that the queue cannot be used, once until it can be again. False if the home has been
    /// removed, moved or replaced: then the round ends, and so does the daemon.
    ///
    /// `fault` is what the caller has come across. It can be gone by now, and then nobody hears of it. But nobody can see
    /// by looking at the queue whether it can be written, so for that, the word of the caller counts.
    pub fn tell_outage(&self, fault: &Fault) -> bool {
        if self.is_lost() {
            return false;
        }
        let about = |outage: &Outage| (outage.trouble, outage.why.clone());
        let known = self.outage().as_ref().map(about);
        // If nothing is wrong with the queue to look at, a write that has failed still counts.
        let is_write = fault.trouble == Trouble::Write;
        let look = || self.unusable().or_else(|| is_write.then(|| fault.clone()));
        let mut now = look();
        let is_unreadable = |found: &Fault| matches!(found.trouble, Trouble::Read | Trouble::Newer);
        // Nobody hears of what is gone a moment later. [`Engine::read`] has waited for that moment already, and for a
        // write that fails, there is nothing to look at.
        let needs_second_look = |now: &Fault| match now.trouble {
            Trouble::Write => false,
            Trouble::Damaged => true,
            Trouble::Read | Trouble::Newer => !is_unreadable(fault),
        };
        if known.is_none() && now.as_ref().is_some_and(needs_second_look) {
            now = self.pause(SECOND_LOOK).then(look).flatten();
        }
        // One outage can turn into another, such as when a person edits the queue while the disk is full, or repairs one
        // of two damaged goals.
        let is_other = |now: &Fault| match &known {
            Some((Trouble::Damaged, then)) if now.trouble == Trouble::Damaged => *then != now.why,
            Some((then, _)) => *then != now.trouble,
            None => false,
        };
        if now.as_ref().is_some_and(is_other) && self.pause(SECOND_LOOK) {
            now = look();
        }
        // It has been repaired since the caller looked. If there was an outage, the next look ends it.
        let Some(now) = now else {
            return true;
        };
        let is_new = known.is_none() || is_other(&now);
        let (is_due, text) = {
            let mut outage = self.outage();
            if is_new {
                let since = outage
                    .as_ref()
                    .map_or_else(crate::engine::now, |old| old.since);
                let Fault { trouble, why } = now;
                *outage = Some(Outage {
                    since,
                    why,
                    trouble,
                    told: false,
                });
            }
            let Some(outage) = outage.as_mut() else {
                return true;
            };
            let mut last = self
                .told_outage
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let is_due = !outage.told && last.is_none_or(|last| last.elapsed() >= TELL_AGAIN);
            if is_due {
                outage.told = true;
                *last = Some(Instant::now());
            }
            let until = match outage.trouble {
                // A daemon stays the program that it was started with, so this one will never read that queue.
                Trouble::Newer => {
                    "you have updated pefleet, stopped the daemon and started it again"
                }
                Trouble::Damaged => "that is repaired in queue.json",
                Trouble::Read | Trouble::Write => "that works again",
            };
            (
                is_due,
                format!("{}. The goals wait until {until}", outage.why),
            )
        };
        if is_new {
            self.log(&format!("ERROR the queue cannot be used: {text}"));
        }
        if is_due {
            self.show("pefleet cannot use its queue", &text, self.has_own_home());
        }
        true
    }

    /// The same for an answer, and give it some time before another try: nobody would come back with the answer. False
    /// if this process should not wait any longer. What was found out before may be wrong by then.
    pub fn outlast(&self, fault: &Fault) -> bool {
        const AT_LEAST: Duration = Duration::from_millis(100);
        !self.settings.stopped()
            && self.tell_outage(fault)
            && self.pause(self.settings.tick.max(AT_LEAST))
            // Somebody may have put another home there meanwhile.
            && self.tell_outage(fault)
    }

    /// The queue for an answer, which waits until it can be read.
    pub fn read_at_last(&self) -> Result<Queue, Refused> {
        loop {
            match self.read() {
                Err(Refused::NoQueue(fault)) if self.outlast(&fault) => {}
                found => return found,
            }
        }
    }

    /// The same for an answer about a goal, which also waits until that goal can be read. Where a damaged goal is says
    /// nothing about where it will be after the repair.
    pub fn read_goal_at_last(&self, id: &str) -> Result<Queue, Refused> {
        loop {
            let queue = self.read_at_last()?;
            let Err(why) = queue.check_goal(id) else {
                return Ok(queue);
            };
            let fault = Fault::new(Trouble::Damaged, why);
            if !self.outlast(&fault) {
                return Err(Refused::NoQueue(fault));
            }
        }
    }

    /// Find out whether an outage is over, also if there is nothing to write. Otherwise the next one would look like a
    /// part of it, and nobody would hear of that.
    pub fn look_at_outage(&self) {
        if self.outage().is_none() || self.is_lost() {
            return;
        }
        // If it could not be read, that it can be is enough. Whoever has repaired it may still have it open, so it is
        // not written without need.
        if self.read().is_ok() && self.outage().is_none() {
            return;
        }
        let works = || {
            let lock = self.lock().map_err(Fault::write)?;
            let found = |trouble| move |why| Fault::new(trouble, why);
            let queue = lock.read().map_err(found(Trouble::Read))?;
            // Nothing is written to a damaged one either.
            queue.check_usable().map_err(found(Trouble::Damaged))?;
            #[expect(clippy::disallowed_methods, reason = "it is written back unchanged")]
            let written = lock.replace(&queue);
            written.map_err(Fault::write)
        };
        match works() {
            Ok(()) => self.end_outage(),
            // A person may not have heard of it yet.
            Err(fault) => {
                self.tell_outage(&fault);
            }
        }
    }

    /// The log may not have got the first entry, if the disk was full. So this one says everything.
    fn end_outage(&self) {
        let outage = self.outage().take();
        if let Some(Outage { since, why, .. }) = outage {
            let lasted = fmt_secs(now().saturating_sub(since).max(0));
            self.log(&format!(
                "WARN the queue can be used again after {lasted}, and the goals go on. Until then: {why}"
            ));
        }
    }

    fn outage(&self) -> MutexGuard<'_, Option<Outage>> {
        self.outage.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Wait so long. False if this process is told to end.
    pub fn pause(&self, time: Duration) -> bool {
        self.pause_unless(time, || false)
    }

    /// Wait so long, or until `enough` says so. False if this process is told to end.
    pub fn pause_unless(&self, time: Duration, enough: impl Fn() -> bool) -> bool {
        let start = Instant::now();
        loop {
            if self.settings.stopped() {
                return false;
            }
            let left = time.saturating_sub(start.elapsed());
            if left.is_zero() || enough() {
                return true;
            }
            sleep(left.min(Duration::from_millis(100)));
        }
    }

    /// Add to the history. A failure leaves the queue unchanged and is logged once.
    pub fn remember(&self, lines: &[Value]) {
        if let Err(why) = history::append(&self.settings.home, lines)
            && !self.history_fails.swap(true, Ordering::Relaxed)
        {
            self.log(&format!("WARN {why}. The past will have a hole there"));
        }
    }

    /// Write a line to the log and to the standard error.
    pub fn log(&self, text: &str) {
        write_entry(&self.settings.home, &self.settings.log, text, None);
    }

    /// The same for what a command has decided. The log also says who gave it, if that is known.
    pub fn log_own(&self, text: &str) {
        let asker = self.asker();
        write_entry(
            &self.settings.home,
            &self.settings.log,
            text,
            asker.as_deref(),
        );
    }

    /// The session of the agent that has run this command. `None` for anybody else.
    ///
    /// Variables are inherited, also by the shell of a person in a terminal that an agent has opened. That person has
    /// a terminal in front of them, and an agent reads from a file or a pipe.
    pub fn asker(&self) -> Option<String> {
        self.askers().into_iter().next()
    }

    /// The same for each agent whose variable is set. An agent inherits the variables of another one that has started
    /// its terminal, so more than one can be.
    pub fn askers(&self) -> Vec<String> {
        if std::io::stderr().is_terminal() {
            return Vec::new();
        }
        self.sessions_around()
    }

    /// Does the environment say that an agent has opened this? Also if a person sits there by now, because nobody can tell
    /// the two apart then.
    pub fn is_of_agent(&self) -> bool {
        !self.sessions_around().is_empty()
    }

    fn sessions_around(&self) -> Vec<String> {
        let Some(given) = &self.settings.given else {
            return Vec::new();
        };
        let variable = |name: &str| {
            given
                .environment
                .get(OsStr::new(name))?
                .to_str()
                .map(String::from)
        };
        let harnesses = self.settings.harnesses();
        harnesses
            .iter()
            .filter_map(|harness| harness.asker(&variable))
            .collect()
    }

    pub fn notify(&self, title: &str, body: &str) {
        let own = self.settings.notifier();
        let in_home = |own: Program| self.is_in_home(own.path.as_ref());
        // The notification is shown in any case, also if this process has to end.
        let trusted =
            !own.is_some_and(in_home) || self.need_own_home().is_ok() || self.has_own_home();
        self.show(title, body, trusted);
    }

    /// The same without a question to git. Unless `trusted`, a program in the directory of the queue does not run,
    /// and the terminal shows the notification. Nothing depends on whether that works, but the log says once for each
    /// reason why it did not.
    pub fn show(&self, title: &str, body: &str, trusted: bool) {
        let own = self.settings.notifier();
        let own = own.filter(|own| trusted || !self.is_in_home(own.path.as_ref()));
        if let Some(sandbox) = self.settings.sandbox()
            && !own
                .as_ref()
                .is_some_and(|own| sandbox.names(own.path.as_ref()))
        {
            // Nobody who only tries something wants to disturb the person.
            let line = entry(&format!("{title}: {body}").replace(['\n', '\r'], " "));
            let path = sandbox.notifications();
            let file = OpenOptions::new().create(true).append(true).open(&path);
            let written = file.and_then(|mut file| file.write_all(format!("{line}\n").as_bytes()));
            if let Err(error) = written {
                let why = format!("cannot write {}: {error}", path.display());
                self.warn_unheard(why, "Notifications of a sandbox go there");
            }
            return;
        }
        if let Some(terminal) = self.settings.terminal(&self.settings.backend) {
            let limits = self.settings.limits();
            if let Err(why) = drivers::notify(own.as_ref(), &*terminal, &limits, title, body) {
                let way_out = match (own, self.settings.notifier()) {
                    (Some(_), _) => "Repair the program in PEFLEET_NOTIFY, or name another one",
                    (None, Some(_)) => {
                        "The program in PEFLEET_NOTIFY was not used, because it is in the directory of the queue"
                    }
                    (None, None) => "PEFLEET_NOTIFY can name a program that reaches you",
                };
                self.warn_unheard(why, way_out);
            }
        }
    }

    fn warn_unheard(&self, why: String, way_out: &str) {
        let mut said = self.unheard.lock().unwrap_or_else(PoisonError::into_inner);
        if said.insert(why.clone()) {
            self.log(&format!(
                "WARN a notification may not have reached you, and later ones may not either: {why}. {way_out}"
            ));
        }
    }
}

/// How the file system knows a file or directory
fn number_of(path: &Path) -> io::Result<(u64, u64)> {
    fs::metadata(path).map(|about| (about.dev(), about.ino()))
}

/// A text as it stands in the log
pub fn entry(text: &str) -> String {
    format!("{} {text}", local_time(now()))
}

/// Begins the entry that says who gave the command that led to the entry before it. It is one of its own, so that this
/// one looks the same for everybody who reads the log.
pub const ASKED_BY: &str = "COMMAND from ";

/// Write an entry to the log and to the standard error. For a daemon in the background, both are the same file, which
/// then gets it once. Only the log gets the `asker`.
pub fn write_entry(home: &Path, log: &Path, text: &str, asker: Option<&str>) {
    let line = entry(text);
    if let Some(dir) = log.parent() {
        create_log_dir(home, dir);
    }
    let file = OpenOptions::new().create(true).append(true).open(log);
    if !file.as_ref().is_ok_and(is_standard_error) {
        complain(&line);
    }
    let mark = asker.map_or(String::new(), |asker| {
        entry(&format!("{ASKED_BY}{asker}")) + "\n"
    });
    // One write, so that the lines of two processes do not mix
    let written = file.and_then(|mut file| file.write_all(format!("{line}\n{mark}").as_bytes()));
    if let Err(error) = written {
        complain(&format!("cannot write {}: {error}", log.display()));
    }
}

/// Create the directory of the log, but never the home: somebody may have moved or removed that while a daemon runs.
/// If this fails, so does opening the log, which says why.
fn create_log_dir(home: &Path, dir: &Path) {
    let Ok(below) = dir.strip_prefix(home) else {
        let _ = fs::create_dir_all(dir);
        return;
    };
    let mut path = home.to_path_buf();
    for part in below {
        path.push(part);
        let _ = fs::create_dir(&path);
    }
}

fn is_standard_error(file: &File) -> bool {
    // SAFETY: nothing in pefleet closes the standard error, and the standard library opens it at the start if it was
    // closed. `ManuallyDrop` keeps it open here.
    let standard = ManuallyDrop::new(unsafe { File::from_raw_fd(libc::STDERR_FILENO) });
    let id = |file: &File| file.metadata().map(|about| (about.dev(), about.ino())).ok();
    let file = id(file);
    file.is_some() && file == id(&standard)
}

/// Print to the standard output. Whoever reads it may have gone, as in `list | head`.
pub fn say(text: &str) {
    let _ = std::io::stdout().write_all(format!("{text}\n").as_bytes());
}

pub fn complain(text: &str) {
    let _ = std::io::stderr().write_all(format!("{text}\n").as_bytes());
}

pub fn now() -> Time {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_secs() as Time)
}

/// The other way round: what [`local_time`] has made, in seconds. In the hour that comes twice when the clock is set
/// back, this can be the wrong one of the two.
pub fn seconds(local: &str) -> Option<Time> {
    let mut numbers = Vec::new();
    let mut rest = local;
    for (digits, end) in [(4, "-"), (2, "-"), (2, " "), (2, ":"), (2, ":"), (2, "")] {
        let (number, after) = rest.split_at_checked(digits)?;
        if !number.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        numbers.push(number.parse::<libc::c_int>().ok()?);
        rest = after.strip_prefix(end)?;
    }
    if !rest.is_empty() {
        return None;
    }
    // SAFETY: tm is a plain C structure, for which all zeros is a valid value.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = numbers[0] - 1900;
    tm.tm_mon = numbers[1] - 1;
    tm.tm_mday = numbers[2];
    tm.tm_hour = numbers[3];
    tm.tm_min = numbers[4];
    tm.tm_sec = numbers[5];
    // Whether it is summer time is for the system to find out.
    tm.tm_isdst = -1;
    // SAFETY: the pointer is valid for the time of the call. As in `local_time`, nothing changes TZ meanwhile.
    Some(unsafe { libc::mktime(&mut tm) } as Time)
}

pub fn local_time(time: Time) -> String {
    // SAFETY: tm is a plain C structure, for which all zeros is a valid value.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are valid for the time of the call. It reads TZ, and nothing in pefleet changes
    // the environment after the start of `main`.
    unsafe { libc::localtime_r(&(time as libc::time_t), &mut tm) };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}
