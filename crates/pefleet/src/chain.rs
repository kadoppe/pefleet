//! From one decision of the kernel to the next: collect the facts it asks for, write what it decides, do what
//! follows, and come back with the answer.
//!
//! Everything that takes time happens without the lock, so a person or another process can change a goal
//! meanwhile. An answer therefore carries the [`Stamp`] of the goal as our own last write left it. If the goal
//! has moved on, the answer does not count, and the chain ends.

use std::any::Any;
use std::fs::File;
use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::process;
use std::sync::atomic::AtomicBool;

use pefleet_kernel::event::CheckResult;
use pefleet_kernel::json::text;
use pefleet_kernel::text::one_line;
use pefleet_kernel::{
    Answer, Effect, Event, Facts, Goal, Kind, Need, Queue, Refusal, Stamp, What, decide,
};

use crate::checks::{Held, Locks};
use crate::drivers::delivery::{Delivery, Pace, deliver};
use crate::drivers::{self, Level, Workspace};
use crate::engine::{Engine, Failure, Refused, Settled, now, say};
use crate::extension::{self, Job};
use crate::facts::{self, Handle};
use crate::files;
use crate::request::Requests;

/// Why a chain ends before its last effect
#[derive(Debug)]
pub enum Halt {
    /// Somebody else was faster, usually a person. This is the line for the log.
    Overtaken(String),
    /// pefleet has been told to end. Nothing was decided from the last answer.
    Stopped,
    /// The rules do not allow it. Only commands and verdicts expect this.
    Refused(Refusal),
    /// Everything else
    Crash(String),
}

pub type Chain<T> = Result<T, Halt>;

impl From<String> for Halt {
    fn from(why: String) -> Self {
        Halt::Crash(why)
    }
}

impl From<Refused> for Halt {
    fn from(refused: Refused) -> Self {
        match refused {
            Refused::Kernel(refusal) if refusal.kind == Kind::Stale => {
                Halt::Overtaken(refusal.text)
            }
            Refused::Kernel(refusal) => Halt::Refused(refusal),
            Refused::Failure(Failure::Told(why) | Failure::Lines(why)) => Halt::Crash(why),
            Refused::Failure(other) => Halt::Crash(format!("{other:?}")),
        }
    }
}

/// What has been found out for one event
#[derive(Default)]
pub struct Known {
    pub facts: Facts,
    pub checks: Vec<CheckResult>,
    pub arrived: Option<bool>,
    /// A token that no goal has, in case the event leads to a request
    pub token: String,
}

fn overtaken(id: &str) -> Halt {
    Halt::Overtaken(format!(
        "INFO {id}: changed by a person in the meantime, leaving it as it is"
    ))
}

/// Let a panic end only this piece of work. Nothing that it could leave half done is used afterwards: the queue
/// is read again for everything, and a lock or a process goes away with its owner.
pub fn contain<T>(work: impl FnOnce() -> Chain<T>) -> Chain<T> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|panic| Err(Halt::Crash(said(&*panic))))
}

fn said(panic: &(dyn Any + Send)) -> String {
    let text = panic.downcast_ref::<String>().map(String::as_str);
    let text = text.or(panic.downcast_ref::<&str>().copied());
    text.unwrap_or("panic").into()
}

fn in_use(queue: &Queue, token: &str) -> bool {
    queue.goals().iter().any(|goal| goal.get("token") == token)
}

/// 8 random hexadecimal digits
fn random_digits() -> Result<String, String> {
    let failed = |error| format!("cannot get a random number: {error}");
    let mut source = File::open("/dev/urandom").map_err(failed)?;
    let mut bytes = [0; 4];
    source.read_exact(&mut bytes).map_err(failed)?;
    Ok(format!("{:08x}", u32::from_ne_bytes(bytes)))
}

/// Every attempt gets a new one, so that a declaration from an earlier one does not count.
fn new_token(queue: &Queue) -> Result<String, String> {
    loop {
        let token = random_digits()?;
        if !in_use(queue, &token) {
            return Ok(token);
        }
    }
}

impl Engine {
    /// Ask the kernel about an event, with the facts that it needs, and write the decision. `goal` is the one
    /// that the facts are about. `None` if nothing changes and nothing follows: then nobody had to wait for
    /// the lock.
    ///
    /// What is decided on the queue as read only tells which facts are missing. What counts is the decision
    /// under the lock.
    pub fn ask(
        &self,
        goal: Option<&str>,
        event: &dyn Fn(&Known) -> Event,
    ) -> Chain<Option<Settled>> {
        let mut known = Known::default();
        let mut asked: Vec<Need> = Vec::new();
        loop {
            let queue = self.store.read()?;
            // The second case is a token that another process has drawn too, and written first.
            if known.token.is_empty() || in_use(&queue, &known.token) {
                known.token = new_token(&queue)?;
            }
            let event = event(&known);
            let refused = match decide(&queue, &event, &self.settings.kernel, now()) {
                Ok(decision) if decision.queue == queue && decision.effects.is_empty() => {
                    return Ok(None);
                }
                Ok(_) => match self.settle(&event, &mut |_| Ok(())) {
                    Ok(settled) => return Ok(Some(settled)),
                    Err(Refused::Kernel(_)) if in_use(&self.store.read()?, &known.token) => {
                        continue;
                    }
                    Err(refused) => refused,
                },
                Err(refusal) => Refused::Kernel(refusal),
            };
            let need = match refused {
                Refused::Kernel(Refusal {
                    kind: Kind::Need(need),
                    ..
                }) => need,
                refused => return Err(refused.into()),
            };
            if asked.contains(&need) {
                return Err(Halt::Crash(format!("asked twice for {need:?}")));
            }
            asked.push(need);
            let goal = goal.and_then(|id| queue.goal(id));
            let goal = goal.ok_or_else(|| format!("{need:?} is needed, but there is no goal"))?;
            self.look_up(goal, need, &mut known)?;
        }
    }

    fn look_up(&self, goal: &Goal, need: Need, known: &mut Known) -> Chain<()> {
        let settings = &self.settings;
        match need {
            Need::Check(index) => {
                let duty = goal.duty();
                let name = duty.check(index).map(|(name, _)| name.to_string());
                let name = name.ok_or_else(|| format!("there is no check {index}"))?;
                let ((answer, message), _) = self.check(goal, &name)?;
                known.checks.push(CheckResult {
                    name,
                    answer,
                    message,
                });
            }
            Need::Arrival => known.arrived = Some(facts::arrived(settings, goal)),
            _ => facts::supply(settings, goal, need, &mut known.facts)?,
        }
        Ok(())
    }

    /// Run a check under its lock. `run_check` keeps the lock until the answer is written. `accept` does not: it
    /// writes the answers of all its checks at once, after the last one.
    fn check(&self, goal: &Goal, name: &str) -> Chain<((Answer, String), Option<Held>)> {
        let held = match Locks::new(&self.settings.home).hold(&random_digits()?) {
            Ok(held) => held,
            Err(error) => {
                let why = format!("cannot create its lock file: {error}");
                return Ok(((Answer::Broken, why), None));
            }
        };
        let job = extension::prepare(&self.settings, goal, name, Some(held.share()));
        Ok((self.wait_for(&job)?, Some(held)))
    }

    /// Run a check or a watcher here and now. One that was cut off has no answer.
    fn wait_for(&self, job: &Job) -> Chain<(Answer, String)> {
        static NEVER: AtomicBool = AtomicBool::new(false);
        let answer = job.run(self.settings.stop.unwrap_or(&NEVER));
        if self.settings.stopped() {
            return Err(Halt::Stopped);
        }
        Ok(answer)
    }

    /// Do what follows from a decision, in its order. An effect that has an answer leads to the next decision,
    /// which is followed before the next effect. Returns the queue as the last decision left it.
    pub fn follow(&self, settled: Settled) -> Chain<Queue> {
        let mut queue = settled.queue;
        for effect in settled.effects {
            queue = match effect {
                Effect::Log(text) => {
                    self.log(&text);
                    queue
                }
                Effect::Reply(text) => {
                    say(&text);
                    queue
                }
                Effect::Notify { title, body } => {
                    self.notify(&title, &body);
                    queue
                }
                Effect::RemoveState { goal } => {
                    files::remove_goal_state(&self.settings, &goal);
                    queue
                }
                Effect::Launch { goal } => self.launch(queue, &goal)?,
                Effect::Send { goal, what, text } => self.send(queue, &goal, what, &text)?,
                Effect::RunCheck { goal, index, name } => {
                    self.run_check(queue, &goal, index, &name)?
                }
                Effect::RunWatcher {
                    goal,
                    index,
                    name,
                    waited,
                } => self.run_watcher(queue, &goal, index, &name, waited)?,
                Effect::RemoveWorktree {
                    goal,
                    worktree,
                    repo,
                    workspace,
                } => self.remove_worktree(queue, &goal, &worktree, &text(&repo), &workspace)?,
            };
        }
        Ok(queue)
    }

    /// Come back with an answer, and follow what the kernel makes of it.
    pub fn answer(&self, queue: Queue, id: &str, event: &dyn Fn(&Known) -> Event) -> Chain<Queue> {
        let settled = self.ask(Some(id), event)?;
        self.follow_if_any(queue, settled)
    }

    fn follow_if_any(&self, queue: Queue, settled: Option<Settled>) -> Chain<Queue> {
        match settled {
            Some(settled) => self.follow(settled),
            None => Ok(queue),
        }
    }

    /// What a driver has to say about a goal
    pub fn note(&self, id: &str, level: Level, text: &str) {
        let level = match level {
            Level::Info => "INFO",
            Level::Warn => "WARN",
        };
        self.log(&format!("{level} {id}: {text}"));
    }

    /// Build a prompt and send it. `queue` has the token that belongs to it.
    fn send(&self, queue: Queue, id: &str, what: What, text: &str) -> Chain<Queue> {
        let goal = goal_in(&queue, id)?;
        let seen = goal.stamp();
        let failed = |reason: &str| Event::NotDelivered {
            goal: id.into(),
            seen: seen.clone(),
            what,
            reason: reason.into(),
        };
        let git = self.settings.git();
        let requests = Requests {
            settings: &self.settings,
            git: &git,
        };
        let prompt = match requests.prompt(goal, what, text) {
            Ok(prompt) => prompt,
            Err(why) => {
                let why = format!("cannot build the request: {}", last_line(&why));
                return self.answer(queue, id, &|_| failed(&why));
            }
        };
        let backend = facts::backend(&self.settings, goal);
        let Some(terminal) = self.settings.terminal(backend) else {
            let why = format!("there is no terminal called {backend}");
            return self.answer(queue, id, &|_| failed(&why));
        };
        let handle = Handle::of(goal);
        let mut go_on = || self.is_still(id, &seen);
        let delivery = deliver(
            &*terminal,
            &handle.worker(),
            &prompt,
            &self.pace(),
            &mut go_on,
            &mut |fact| {
                if let drivers::Fact::Log(level, text) = fact {
                    self.note(id, level, &text);
                }
            },
        );
        match delivery {
            Delivery::Arrived { sends } => self.answer(queue, id, &|_| Event::Delivered {
                goal: id.into(),
                seen: seen.clone(),
                what,
                sends,
            }),
            Delivery::Overtaken => Err(overtaken(id)),
            Delivery::Blocked
            | Delivery::Unconfirmed
            | Delivery::NotRepeated
            | Delivery::NotSent => {
                let why = delivery.failure().unwrap_or_default();
                self.answer(queue, id, &|_| failed(why))
            }
        }
    }

    pub fn pace(&self) -> Pace {
        Pace::new(u32::try_from(self.settings.kernel.verify_secs).unwrap_or(0))
    }

    /// Is the goal where our last write left it? A queue that cannot be read does not say that somebody has
    /// changed the goal, so go on. If that lasts, the next write fails.
    fn is_still(&self, id: &str, seen: &Stamp) -> bool {
        let Ok(queue) = self.store.read() else {
            return true;
        };
        queue.stamp(id).is_some_and(|now| seen.matches(&now))
    }

    /// Write down something that a launch has found out or made. It is true whatever has happened to the goal,
    /// so the kernel takes it in any case. But the launch goes on only if nobody else has changed the goal,
    /// and the result of this write alone would not tell.
    pub fn learn(&self, id: &str, seen: &mut Stamp, fact: pefleet_kernel::Fact) -> Chain<Queue> {
        let goal = id.into();
        let settled = self.settle(&Event::Learned { goal, fact }, &mut |_| Ok(()))?;
        let before = settled.before.stamp(id);
        if !before.is_some_and(|before| seen.matches(&before)) {
            return Err(overtaken(id));
        }
        *seen = settled.queue.stamp(id).ok_or_else(|| overtaken(id))?;
        Ok(settled.queue)
    }

    fn run_check(&self, queue: Queue, id: &str, index: usize, name: &str) -> Chain<Queue> {
        let goal = goal_in(&queue, id)?;
        let seen = goal.stamp();
        let ((answer, message), held) = self.check(goal, name)?;
        // The check may have made a commit.
        let commit = facts::branch_tip(&self.settings, goal);
        let settled = self.ask(Some(id), &|known| Event::CheckAnswered {
            goal: id.into(),
            seen: seen.clone(),
            index,
            name: name.into(),
            answer,
            message: message.clone(),
            token: known.token.clone(),
            commit: commit.clone(),
        })?;
        // The answer is written. What follows can take long, such as the next check.
        drop(held);
        self.follow_if_any(queue, settled)
    }

    fn run_watcher(
        &self,
        queue: Queue,
        id: &str,
        index: usize,
        name: &str,
        waited: bool,
    ) -> Chain<Queue> {
        let goal = goal_in(&queue, id)?;
        let seen = goal.stamp();
        let job = extension::prepare(&self.settings, goal, name, None);
        let (answer, message) = self.wait_for(&job)?;
        let body_error = (answer == Answer::Fix).then(|| {
            let git = self.settings.git();
            let requests = Requests {
                settings: &self.settings,
                git: &git,
            };
            // The first line is the key.
            let text = message.split_once('\n').map_or("", |(_, text)| text);
            let body = requests.errand_body(goal, name, text);
            body.err().map(|why| last_line(&why).to_string())
        });
        let body_error = body_error.flatten();
        self.answer(queue, id, &|known| Event::WatchAnswered {
            goal: id.into(),
            seen: seen.clone(),
            index,
            name: name.into(),
            waited,
            answer,
            message: message.clone(),
            body_error: body_error.clone(),
            facts: known.facts.clone(),
            token: known.token.clone(),
            sender: process::id(),
        })
    }

    /// git refuses to remove what would be lost. Then everything stays as it is.
    fn remove_worktree(
        &self,
        queue: Queue,
        id: &str,
        worktree: &str,
        repo: &str,
        workspace: &serde_json::Value,
    ) -> Chain<Queue> {
        let goal = goal_in(&queue, id)?;
        let removed = self
            .settings
            .worktrees()
            .remove(Path::new(repo), Path::new(worktree));
        let workspace = workspace.as_str().filter(|place| !place.is_empty());
        if let (Ok(()), Some(workspace)) = (&removed, workspace) {
            // The worker's place has lost its working directory, so close it too.
            let backend = facts::backend(&self.settings, goal);
            if let Some(terminal) = self.settings.terminal(backend) {
                terminal.close(workspace);
            }
        }
        let done = self.answer(queue, id, &|_| Event::Cleaned {
            goal: id.into(),
            removed: removed.is_ok(),
        })?;
        match removed {
            Ok(()) => Ok(done),
            Err(why) => Err(Halt::Refused(Refusal {
                kind: Kind::No,
                text: format!("{id}: worktree kept ({why})"),
            })),
        }
    }

    /// The end of a piece of work in a round. A crash is logged, and the round goes on. Tells whether there
    /// was one.
    pub fn end<T>(&self, what: &str, result: Chain<T>) -> bool {
        match result {
            Ok(_) | Err(Halt::Stopped) => return false,
            Err(Halt::Overtaken(line)) => {
                self.log(&line);
                return false;
            }
            Err(Halt::Refused(Refusal { text, .. }) | Halt::Crash(text)) => {
                let why = one_line(&text);
                self.log(&format!("ERROR {what} crashed: {}", why.trim_end()));
            }
        }
        true
    }
}

pub fn goal_in<'a>(queue: &'a Queue, id: &str) -> Chain<&'a Goal> {
    queue.goal(id).ok_or_else(|| overtaken(id))
}

pub fn last_line(text: &str) -> &str {
    text.lines().last().unwrap_or_default()
}
