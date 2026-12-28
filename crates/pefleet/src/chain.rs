//! From one decision of the kernel to the next: collect the facts it asks for, write what it decides, do what
//! follows, and come back with the answer.
//!
//! Everything that takes time happens without the lock, so a person or another process can change a goal
//! meanwhile. An answer therefore carries the [`Stamp`] of the goal as our own last write left it. If the goal
//! has moved on, the answer does not count, and the chain ends.

use std::any::Any;
use std::cell::OnceCell;
use std::fs::File;
use std::io::{self, ErrorKind, Read};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::process;
use std::sync::atomic::AtomicBool;

use pefleet_kernel::event::CheckResult;
use pefleet_kernel::json::{get, text};
use pefleet_kernel::text::one_line;
use pefleet_kernel::{
    Answer, Effect, Event, Facts, Goal, Kind, Need, Over, Queue, Refusal, Stamp, What, decide,
};

use crate::beside::{Begun, Landed};
use crate::checks::{Held, Locks};
use crate::drivers::delivery::{Delivery, Evidence, Pace, deliver_to};
use crate::drivers::{self, Level, NoAnswer, Presence, Workspace};
use crate::engine::{Engine, Failure, Fault, Refused, Settled, Trouble, now, say};
use crate::extension::{self, Job};
use crate::facts::{self, Handle};
use crate::files;
use crate::request::Requests;
use crate::setup;

/// Why a chain ends before its last effect
#[derive(Debug)]
pub enum Halt {
    /// Somebody else was faster, usually a person. This is the line for the log.
    Overtaken(String),
    /// pefleet has to end (see [`crate::settings::Settings::stopped`]). Nothing was decided from the last answer.
    Stopped,
    /// The rules do not allow it. Only commands and verdicts expect this.
    Refused(Refusal),
    /// The queue could not be read or written, or is damaged, so nothing was decided. For an answer, this process has also given up
    /// waiting (see [`Engine::ask`]).
    NoQueue(Fault),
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
            Refused::NoQueue(fault) => Halt::NoQueue(fault),
            Refused::Unreadable(why) => Halt::NoQueue(Fault::new(Trouble::Read, why)),
            Refused::Kernel(refusal) if refusal.kind == Kind::Stale => {
                Halt::Overtaken(refusal.text)
            }
            Refused::Kernel(refusal) if refusal.kind == Kind::Damaged => {
                Halt::NoQueue(Fault::new(Trouble::Damaged, refusal.text))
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
    work: OnceCell<Work>,
}

/// Where the work of a goal is
#[derive(Clone, Default)]
pub struct Work {
    pub commit: String,
    pub head: String,
    pub uncommitted: Option<usize>,
}

impl Known {
    /// Look at the work, but only once as long as nothing had to wait.
    pub fn work(&self, look: impl FnOnce() -> Work) -> Work {
        self.work.get_or_init(look).clone()
    }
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

/// The text of a panic
pub fn said(panic: &(dyn Any + Send)) -> String {
    let text = panic.downcast_ref::<String>().map(String::as_str);
    let text = text.or(panic.downcast_ref::<&str>().copied());
    text.unwrap_or("panic").into()
}

fn in_use(queue: &Queue, token: &str) -> bool {
    queue.goals().iter().any(|goal| goal.get("token") == token)
}

/// 8 random hexadecimal digits
pub(crate) fn random_digits() -> Result<String, String> {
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
    ///
    /// If the queue cannot be read or written, such as on a full disk, or if a damaged goal keeps the kernel from taking an
    /// answer, the answer waits here until that is over, without the lock. Then everything is found out anew, because the goal and its work can have changed meanwhile.
    pub fn ask(
        &self,
        goal: Option<&str>,
        event: &dyn Fn(&Known) -> Event,
    ) -> Chain<Option<Settled>> {
        self.ask_answer(goal, event, None)
    }

    pub(crate) fn ask_answer(
        &self,
        goal: Option<&str>,
        event: &dyn Fn(&Known) -> Event,
        source: Option<crate::engine::AnswerSource<'_>>,
    ) -> Chain<Option<Settled>> {
        let mut known = Known::default();
        let mut asked: Vec<Need> = Vec::new();
        let look_again = |event: &Event| match event.is_answer() {
            true => self.read_at_last(),
            false => self.read(),
        };
        loop {
            let queue = match self.read() {
                Ok(queue) => queue,
                Err(Refused::NoQueue(fault)) if event(&known).is_answer() => {
                    if !self.outlast(&fault) {
                        return Err(Halt::NoQueue(fault));
                    }
                    (known, asked) = Default::default();
                    continue;
                }
                Err(why) => return Err(why.into()),
            };
            // The second case is a token that another process has drawn too, and written first.
            if known.token.is_empty() || in_use(&queue, &known.token) {
                known.token = new_token(&queue)?;
            }
            let event = event(&known);
            let refused = match decide(&queue, &event, &self.settings.kernel, now()) {
                Ok(decision) if decision.queue == queue && decision.effects.is_empty() => {
                    return Ok(None);
                }
                Ok(_) => match self.settle_answer(&event, source) {
                    Ok(settled) => return Ok(Some(settled)),
                    Err(Refused::Kernel(_)) if in_use(&look_again(&event)?, &known.token) => {
                        continue;
                    }
                    Err(refused) => refused,
                },
                Err(refusal) => Refused::Kernel(refusal),
            };
            if event.is_answer() && refused.outage().is_some_and(|fault| self.outlast(&fault)) {
                (known, asked) = Default::default();
                continue;
            }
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
            Need::Check(index) => known.checks.push(self.check_for_accept(goal.id(), index)?),
            Need::Arrival => known.arrived = Some(facts::arrived(settings, goal)),
            _ => facts::supply(settings, goal, need, &mut known.facts)?,
        }
        let about_git = matches!(need, Need::Unmet | Need::Commit | Need::Uncommitted);
        if about_git && known.facts.git_silent {
            self.note(goal.id(), Level::Warn, "git does not answer about the work");
        }
        Ok(())
    }

    /// Have the kernel begin a check, with its lock file ready. `None` if it decided something else.
    fn begin_check(&self, id: &str, accept: Option<usize>) -> Chain<Option<Begun>> {
        self.need_own_home()?;
        let run = random_digits()?;
        let held = Locks::new(&self.settings.home).hold(&run);
        let asked = self.ask(Some(id), &|known| Event::StartCheck {
            goal: id.into(),
            run: run.clone(),
            accept,
            facts: known.facts.clone(),
        })?;
        let Some(mut settled) = asked else {
            return Ok(None);
        };
        let effects = std::mem::take(&mut settled.effects);
        let mut begun = None;
        for effect in effects {
            match effect {
                Effect::RunCheck { name, .. } => begun = Some(name),
                other => settled.effects.push(other),
            }
        }
        let queue = self.follow(settled)?;
        Ok(begun.map(|name| Begun {
            queue,
            run,
            name,
            held,
        }))
    }

    /// Run the program of a check, and wait for it. If pefleet is told to end meanwhile, there is no answer.
    fn wait_for_check(&self, id: &str, begun: &Begun) -> Chain<extension::CheckAnswer> {
        let held = match &begun.held {
            Ok(held) => held,
            Err(error) => {
                let why = format!("cannot create its lock file: {error}");
                return Ok((Answer::Broken, why, None));
            }
        };
        let goal = goal_in(&begun.queue, id)?;
        let job = extension::prepare(&self.settings, goal, &begun.name, Some(held.share()));
        static NEVER: AtomicBool = AtomicBool::new(false);
        let answer =
            self.after_job(job.run_check(&begun.run, self.settings.stop.unwrap_or(&NEVER)));
        if matches!(answer, Err(Halt::Stopped)) {
            // The program has ended. If this cannot be written, the next round finds the lock free.
            let what = format!("{id}: stopping the check");
            self.end(&what, self.check_over(id, &begun.run, Over::Stopped));
        }
        answer
    }

    /// Write down what has become of the program of a check.
    pub fn check_over(&self, id: &str, run: &str, why: Over) -> Chain<()> {
        let settled = self.ask(None, &|_| Event::CheckOver {
            goal: id.into(),
            run: run.into(),
            why: why.clone(),
        })?;
        settled.map_or(Ok(()), |settled| self.follow(settled).map(drop))
    }

    /// Run the check that a goal waits for, wait for it, and follow what comes of its answer.
    pub fn run_check(&self, id: &str) -> Chain<()> {
        let Some(begun) = self.begin_check(id, None)? else {
            return Ok(());
        };
        let answer = self.wait_for_check(id, &begun)?;
        self.answer_check(id, begun, answer)
    }

    /// Begin the check that a goal waits for, and let its program run beside the rounds. [`Engine::land_check`]
    /// writes its answer.
    pub fn begin_beside(&self, id: &str) -> Chain<()> {
        static NEVER: AtomicBool = AtomicBool::new(false);
        let Some(begun) = self.begin_check(id, None)? else {
            return Ok(());
        };
        let share = match &begun.held {
            Ok(held) => held.share(),
            Err(error) => {
                let why = format!("cannot create its lock file: {error}");
                return self.answer_check(id, begun, (Answer::Broken, why, None));
            }
        };
        let goal = goal_in(&begun.queue, id)?;
        let job = extension::prepare(&self.settings, goal, &begun.name, Some(share));
        let stop = self.settings.stop.unwrap_or(&NEVER);
        match self.beside.start(id, begun, job, stop) {
            Ok(()) => Ok(()),
            Err(failed) => {
                let (begun, error) = *failed;
                let lost = self.check_over(id, &begun.run, Over::Crashed);
                lost.and(Err(Halt::Crash(format!(
                    "cannot start a thread for the check: {error}"
                ))))
            }
        }
    }

    /// Write the answer of a check whose program has ended beside the rounds, and follow what comes of it.
    pub fn land_check(&self, landed: Landed) -> Chain<()> {
        let Landed { id, begun, ended } = landed;
        // It may have run for long, and what follows can use other files, such as the prompt of the next step. This
        // also tells whether pefleet has to end, for example because the check has made the home part of a repository.
        match self.need_own_home() {
            Ok(()) => {}
            // The program may have been cut off. If this cannot be written, the next round finds the lock free.
            Err(Halt::Stopped) => return self.check_over(&id, &begun.run, Over::Stopped),
            Err(halt) => return Err(halt),
        }
        let answer = match ended {
            Ok(answer) => answer,
            Err(panic) => {
                let lost = self.check_over(&id, &begun.run, Over::Crashed);
                let why = format!(
                    "the thread of the check {} ended: {}",
                    begun.name,
                    said(&*panic)
                );
                return lost.and(Err(Halt::Crash(why)));
            }
        };
        self.answer_check(&id, begun, answer)
    }

    /// Write the answer of a check, then let its lock file go, and follow what comes of the answer.
    fn answer_check(
        &self,
        id: &str,
        begun: Begun,
        (answer, message, observation): extension::CheckAnswer,
    ) -> Chain<()> {
        let goal = goal_in(&begun.queue, id)?;
        // The kernel asks the check again if nobody knows the commit. It has no word for changes that nobody knows of, so
        // the commit has to say that too.
        let look = || match facts::uncommitted(&self.settings, goal) {
            Ok(uncommitted) => Work {
                commit: facts::branch_tip(&self.settings, goal),
                head: facts::head(&self.settings, goal),
                uncommitted: Some(uncommitted),
            },
            Err(_) => Work::default(),
        };
        let settled = self.ask(Some(id), &|known| {
            let work = known.work(look);
            Event::CheckAnswered {
                observation,
                goal: id.into(),
                run: begun.run.clone(),
                answer,
                message: message.clone(),
                token: known.token.clone(),
                commit: work.commit,
                head: work.head,
                uncommitted: work.uncommitted.unwrap_or(0),
                facts: known.facts.clone(),
            }
        })?;
        // The answer is written. What follows can take long, such as a launch.
        drop(begun);
        settled.map_or(Ok(()), |settled| self.follow(settled).map(drop))
    }

    /// Run a check of a parked goal. `accept` writes the answers of all its checks at once, after the last one.
    fn check_for_accept(&self, id: &str, index: usize) -> Chain<CheckResult> {
        let begun = self.begin_check(id, Some(index))?;
        let begun = begun.ok_or_else(|| format!("the check {index} did not begin"))?;
        let (answer, message, _) = self.wait_for_check(id, &begun)?;
        let goal = goal_in(&begun.queue, id)?;
        let result = CheckResult {
            name: begun.name.clone(),
            answer,
            message,
            commit: facts::branch_tip(&self.settings, goal),
            head: facts::head(&self.settings, goal),
        };
        // The log gets it now, because `accept` can still be refused, and the check may have changed something.
        let answered = Over::Answered {
            answer,
            message: result.message.clone(),
            commit: result.commit.clone(),
        };
        match self.check_over(id, &begun.run, answered) {
            // Somebody has removed the record. Whether the goal is still the same comes out at the end.
            Ok(()) | Err(Halt::Overtaken(_)) => Ok(result),
            Err(halt) => Err(halt),
        }
    }

    /// Run a check, a watcher or a condition here and now. One that was cut off has no answer.
    pub(crate) fn wait_for(&self, job: &Job) -> Chain<(Answer, String)> {
        static NEVER: AtomicBool = AtomicBool::new(false);
        self.after_job(job.run(self.settings.stop.unwrap_or(&NEVER)))
    }

    fn after_job<T>(&self, answer: T) -> Chain<T> {
        if self.settings.stopped() {
            return Err(Halt::Stopped);
        }
        // It may have run for long, and what follows can use other files, such as the prompt of the next step.
        self.need_own_home()?;
        Ok(answer)
    }

    /// Do what follows from a decision, in its order. An effect that has an answer leads to the next decision,
    /// which is followed before the next effect. Returns the queue as the last decision left it.
    pub fn follow(&self, settled: Settled) -> Chain<Queue> {
        let (mut queue, own) = (settled.queue, settled.own);
        for effect in settled.effects {
            queue = match effect {
                Effect::Log(text) => {
                    match own {
                        true => self.log_own(&text),
                        false => self.log(&text),
                    }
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
                Effect::Instruct { goal, text } => {
                    self.instruct(goal_in(&queue, &goal)?, &text)?;
                    queue
                }
                Effect::Send { goal, what, text } => self.send(queue, &goal, what, &text)?,
                // `begin_check` takes it out, because it has the lock file.
                Effect::RunCheck { name, .. } => {
                    return Err(Halt::Crash(format!("the check {name} has no lock file")));
                }
                Effect::RunConditions { goal, names } => {
                    self.run_conditions(queue, &goal, &names)?
                }
                Effect::AskFollower { goals } => self.ask_follower(queue, &goals)?,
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
                    tidying,
                } => {
                    let repo = text(&repo);
                    let place = (Path::new(&repo), Path::new(&worktree));
                    self.remove_worktree(queue, &goal, place, &workspace, tidying)?
                }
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

    /// A failed addition must not park or relaunch the worker that has the original request.
    fn instruct(&self, goal: &Goal, text: &str) -> Chain<()> {
        let id = goal.id();
        let settings = &self.settings;
        let terminal =
            facts::terminal(settings, goal).ok_or_else(|| format!("{id}: unknown terminal"))?;
        let handle = Handle::of(goal);
        let seen = goal.stamp();
        let current = |queue: &Queue| {
            queue.check_usable().is_ok()
                && queue.goal(id).is_some_and(|g| {
                    seen.matches(&g.stamp())
                        && g.check_run().is_none()
                        && g.waits_for_reset().is_none()
                })
        };
        match facts::intruder(settings, goal) {
            Ok(None) => {}
            Ok(Some(why)) => return Err(why.into()),
            Err(NoAnswer) => return Err(facts::NO_ANSWER.to_string().into()),
        }
        let _notes = {
            let lock = self.lock()?;
            if !current(&lock.read()?) {
                return Err(
                    format!("{id} changed before the instructions could be recorded").into(),
                );
            }
            files::record_instruction(settings, goal, text)?
        };
        let mark = format!("addition-{}", random_digits()?);
        let step = goal.step_name();
        let token = goal.text("token").unwrap_or_default();
        let prompt = format!(
            "Additional instructions ({mark}) only for {id}, step {step}, request {token}. Ignore if that request has ended.\n{text}"
        );
        let harness = settings.harness_for(goal);
        let since = now();
        let dir = goal.text("workdir").or_else(|| goal.text("cwd"));
        let arrival = || dir.and_then(|dir| harness.arrival(Path::new(dir), Some(&mark), since));
        let mut recorded = || arrival().unwrap_or(drivers::Arrival::Nothing);
        let authoritative = arrival().is_some();
        let session = if authoritative {
            None
        } else {
            facts::session(&*harness, goal)
        };
        let mut snapshot = || {
            dir.and_then(|dir| {
                harness.confirmation(Path::new(dir), session.as_deref(), Some(&mark), &prompt)
            })
        };
        let record = if authoritative {
            Evidence::Record(&mut recorded)
        } else {
            Evidence::BeforeSend(&mut snapshot)
        };
        let mut still_running =
            || !settings.stopped() && self.store.read().is_ok_and(|q| current(&q));
        let delivery = drivers::delivery::add_instructions(
            &*terminal,
            &handle.worker(),
            &prompt,
            &self.pace(),
            &mut still_running,
            record,
            &mut |fact| {
                if let drivers::Fact::Log(level, text) = fact {
                    self.note(id, level, &text);
                }
            },
        );
        if let Some(why) = delivery.failure(&prompt) {
            return Err(format!("{id}: recorded in the notes, but {why}").into());
        }
        if delivery == Delivery::Overtaken || !still_running() {
            return Err(format!("{id}: recorded in the notes, but the goal may have moved on. Check the worker before trying again").into());
        }
        self.log_own(&format!("TELL {id}: sent additional instructions"));
        say(&format!(
            "{id}: recorded in the notes and sent to the worker"
        ));
        Ok(())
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
        let git = self.settings.git_for_questions();
        let requests = Requests {
            settings: &self.settings,
            git: &git,
        };
        // A launch and `continue` have just asked this. Everything else comes long after that, and the worker can have ended
        // and somebody else can have its name.
        if !matches!(what, What::Step | What::ResumedStep | What::CarryOn) {
            let why = match facts::intruder(&self.settings, goal) {
                Ok(why) => why.map(|why| facts::then_continue(&self.settings, goal, &why)),
                Err(NoAnswer) => Some(facts::why_silent(&self.settings, goal)),
            };
            if let Some(why) = why {
                return self.answer(queue, id, &|_| failed(&why));
            }
        }
        let prompt = requests.prompt(goal, what, text);
        // Only now, so that nothing can come between the answer and the reading of the files. The other requests use
        // none.
        match what {
            What::Step => self.need_own_home_to_launch(id)?,
            What::ResumedStep | What::Errand => {
                if let Err(halt) = self.need_own_home() {
                    // The errand would get lost without a trace, and the goal would stay in the middle of a launch.
                    let why = "pefleet had to stop before it was sent";
                    self.answer(queue, id, &|_| failed(why))?;
                    return Err(halt);
                }
            }
            What::CarryOn | What::Nudge | What::DeclareAgain | What::Fix => {}
        }
        let prompt = match prompt {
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
        // An agent that records its messages tells by its record whether the request has arrived, as long as no record of
        // the current request has been found: an agent that is still coming up changes its status by itself. Once the
        // request is there, the agent is up, and the status counts as for any agent. That matters for a nudge to an agent
        // at work, which may record it only after a long command. The time is from before the first attempt, so that a
        // message of the first one counts during the second.
        let harness = self.settings.harness_for(goal);
        let session = facts::session(&*harness, goal);
        let since = now();
        let mut ask_record =
            || facts::arrival(&*harness, goal, &prompt, since).unwrap_or(drivers::Arrival::Nothing);
        let mut snapshot = || {
            goal.text("workdir")
                .or_else(|| goal.text("cwd"))
                .and_then(|dir| {
                    harness.confirmation(
                        Path::new(dir),
                        session.as_deref(),
                        facts::request_mark(goal, &prompt).as_deref(),
                        &prompt,
                    )
                })
        };
        let record = match facts::arrival(&*harness, goal, &prompt, since) {
            Some(_) if session.is_none() => Evidence::Record(&mut ask_record),
            _ => Evidence::BeforeSend(&mut snapshot),
        };
        let delivery = deliver_to(
            &*terminal,
            &handle.worker(),
            &prompt,
            &self.pace(),
            &mut go_on,
            record,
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
            | Delivery::NotRecorded { .. }
            | Delivery::NotSent
            | Delivery::NoAnswer
            | Delivery::NotInFront { .. }
            | Delivery::Refused(_)
            | Delivery::TooLong(_) => {
                let why = delivery.failure(&prompt).unwrap_or_default();
                self.answer(queue, id, &|_| failed(&why))
            }
        }
    }

    pub fn pace(&self) -> Pace {
        Pace::new(u32::try_from(self.settings.kernel.verify_secs).unwrap_or(0))
    }

    /// Is the goal where our last write left it? A queue that cannot be read does not say that somebody has
    /// changed the goal, and neither does a damaged value or a second goal with this ID, so go on. If that lasts, the
    /// next write waits.
    fn is_still(&self, id: &str, seen: &Stamp) -> bool {
        let Ok(queue) = self.store.read() else {
            return true;
        };
        let mut same = queue.goals().iter().filter(|goal| goal.id() == id);
        same.any(|goal| seen.may_match(&goal.stamp()))
    }

    /// Write down something that a launch has found out or made. It is true whatever has happened to the goal,
    /// so the kernel takes it in any case. But the launch goes on only if nobody else has changed the goal,
    /// and the result of this write alone would not tell.
    pub fn learn(&self, id: &str, seen: &mut Stamp, fact: pefleet_kernel::Fact) -> Chain<Queue> {
        let goal = id.into();
        let event = Event::Learned { goal, fact };
        let settled = loop {
            match self.settle(&event, &mut |_| Ok(())) {
                Err(refused) if refused.outage().is_some_and(|fault| self.outlast(&fault)) => {}
                settled => break settled?,
            }
        };
        let before = settled.before.stamp(id);
        if !before.is_some_and(|before| seen.matches(&before)) {
            return Err(overtaken(id));
        }
        *seen = settled.queue.stamp(id).ok_or_else(|| overtaken(id))?;
        Ok(settled.queue)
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
        self.need_own_home()?;
        let job = extension::prepare(&self.settings, goal, name, None);
        let (answer, message) = self.wait_for(&job)?;
        let body_error = (answer == Answer::Fix).then(|| {
            let git = self.settings.git_for_questions();
            let requests = Requests {
                settings: &self.settings,
                git: &git,
            };
            // The first line is the key.
            let text = message.split_once('\n').map_or("", |(_, text)| text);
            // Nobody knows yet who gets it. The longer form fails wherever the other one does.
            let new_worker =
                *goal.get("new_worker") == true || goal.may_get_new_worker(&self.settings.kernel);
            let body = requests.errand_body(goal, name, text, new_worker);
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

    /// A worktree is not removed if something would be lost, or if its worker may still be there. Then everything stays
    /// as it is. That is a failure only if somebody has asked for it.
    fn remove_worktree(
        &self,
        queue: Queue,
        id: &str,
        (repo, worktree): (&Path, &Path),
        workspace: &serde_json::Value,
        tidying: bool,
    ) -> Chain<Queue> {
        // One that is still at it has the goal, and a directory that is half gone looks changed.
        let held = self.hold_removal(id);
        if let Ok(None) = held {
            let text = format!("{id}: another pefleet is removing its worktree");
            return match tidying {
                true => Ok(queue),
                false => Err(Halt::Refused(Refusal {
                    kind: Kind::No,
                    text,
                })),
            };
        };
        let goal = goal_in(&queue, id)?;
        let seen = goal.stamp();
        let workspace = workspace.as_str().filter(|place| !place.is_empty());
        let not_removed = |why| Event::Cleaned {
            goal: id.into(),
            seen: seen.clone(),
            removed: false,
            why,
        };
        let worktrees = self.settings.worktrees();
        let left = setup::left_behind(goal);
        let held = held.map_err(|error| format!("cannot lock its removal: {error}"));
        let removable = held.as_ref().map_err(String::clone);
        let removable = removable.and_then(|_| worktrees.removable(repo, worktree, &left));
        let removed = removable.and_then(|()| {
            // The worker first: if the terminal does not answer, it would go on in a directory that is gone.
            match workspace {
                Some(place) => self.close(goal, place).map(drop),
                None => self.need_no_worker(goal),
            }
        });
        let removed = match removed {
            Ok(()) => {
                // Closing may have taken a while. If a person has the goal back, the worktree is theirs.
                let now = self.read_at_last()?;
                if !now.stamp(id).is_some_and(|now| seen.matches(&now)) {
                    self.answer(queue, id, &|_| not_removed(None))?;
                    return Err(overtaken(id));
                }
                worktrees.remove(repo, worktree, &left)
            }
            kept => kept,
        };
        // A terminal comes back by itself, so nobody is told to do something. The next round tries again.
        let is_news = |why: &&String| tidying && **why != facts::why_silent(&self.settings, goal);
        let done = self.answer(queue.clone(), id, &|_| match &removed {
            Ok(()) => Event::Cleaned {
                goal: id.into(),
                seen: seen.clone(),
                removed: true,
                why: None,
            },
            Err(why) => not_removed(Some(why).filter(is_news).cloned()),
        })?;
        match removed {
            Ok(()) => Ok(done),
            Err(_) if tidying => Ok(done),
            Err(why) => Err(Halt::Refused(Refusal {
                kind: Kind::No,
                text: format!("{id}: worktree kept ({why})"),
            })),
        }
    }

    /// `None` if somebody else has it. If this process dies, it is free again.
    pub fn hold_removal(&self, id: &str) -> io::Result<Option<Held>> {
        let (locks, name) = (Locks::new(&self.settings.home), format!("clean.{id}"));
        if locks.is_held(&name)? {
            return Ok(None);
        }
        locks.forget(&name);
        match locks.hold(&name) {
            Ok(held) => Ok(Some(held)),
            Err(error) if is_taken(&error) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Fails if a goal whose place nobody knows has a worker all the same: the terminal may have opened it without an
    /// answer. An agent that was taken over goes on, as it did before. If the terminal does not answer, there
    /// is nothing that says that it has ever opened a place.
    pub fn need_no_worker(&self, goal: &Goal) -> Result<(), String> {
        // Work can be taken over without an agent. Then pefleet has started the worker.
        let agent = get(goal.get("adopted"), "agent");
        if !agent.is_null() || goal.text("workspace").is_some() {
            return Ok(());
        }
        match facts::presence(&self.settings, goal) {
            Presence::Alive { .. } => {}
            Presence::Gone | Presence::NoAnswer => return Ok(()),
        }
        match facts::intruder(&self.settings, goal) {
            Ok(None) => Err(
                "its worker still runs, and pefleet does not know its place. End it first".into(),
            ),
            // It has the same name, but works elsewhere, for example for another queue.
            Ok(Some(_)) => Ok(()),
            Err(NoAnswer) => Err(facts::why_silent(&self.settings, goal)),
        }
    }

    /// Close the place of a worker. False if it was not closed and the worker is gone all the same. Fails if the worker may
    /// still be there.
    pub fn close(&self, goal: &Goal, place: &str) -> Result<bool, String> {
        match facts::stranger(&self.settings, goal) {
            Ok(None) => {}
            Ok(Some(why)) => return Err(why),
            Err(NoAnswer) => return Err(facts::why_silent(&self.settings, goal)),
        }
        let terminal = self.settings.terminal(facts::backend(&self.settings, goal));
        if terminal.is_some_and(|terminal| terminal.close(place)) {
            return Ok(true);
        }
        match facts::presence(&self.settings, goal) {
            Presence::Gone => {
                let text = format!("its place {place} was not closed. Maybe it was gone already");
                self.note(goal.id(), Level::Info, &text);
                Ok(false)
            }
            Presence::NoAnswer => Err(facts::why_silent(&self.settings, goal)),
            Presence::Alive { .. } => Err(format!("the terminal does not close its place {place}")),
        }
    }

    /// The end of a piece of work in a round. A crash is logged, and the round goes on. Tells whether there
    /// was one. If the queue cannot be used, the log says so only once, and not in each round for each goal.
    pub fn end<T>(&self, what: &str, result: Chain<T>) -> bool {
        match result {
            Ok(_) | Err(Halt::Stopped) => return false,
            Err(Halt::Overtaken(line)) => {
                self.log(&line);
                return false;
            }
            Err(Halt::NoQueue(fault)) if !self.settings.stopped() && self.tell_outage(&fault) => {}
            Err(
                Halt::Refused(Refusal { text, .. })
                | Halt::NoQueue(Fault { why: text, .. })
                | Halt::Crash(text),
            ) => {
                let why = one_line(&text);
                self.log(&format!("ERROR {what} crashed: {}", why.trim_end()));
            }
        }
        true
    }
}

fn is_taken(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::AlreadyExists | ErrorKind::WouldBlock
    )
}

pub fn goal_in<'a>(queue: &'a Queue, id: &str) -> Chain<&'a Goal> {
    queue.goal(id).ok_or_else(|| overtaken(id))
}

pub fn last_line(text: &str) -> &str {
    text.lines().last().unwrap_or_default()
}
