//! Rounds: look at every goal once, one after the other. And the daemon, which does that again and again.

use std::fs;
use std::path::{Path, PathBuf};
use std::process;
use std::thread::sleep;
use std::time::{Duration, Instant};

use pefleet_kernel::json::{get, int};
use pefleet_kernel::rules::Outlook;
use pefleet_kernel::{Effect, Event, Goal, Over, Queue, Status, What};

use crate::chain::{Chain, contain};
use crate::checks::Locks;
use crate::engine::{Engine, Failure, complain, now};
use crate::settings::Settings;
use crate::tidy::{self, Pass, Staying};
use crate::{facts, files, store, verdicts};

const INTERRUPTED: i32 = 130;
/// For how many seconds after its limit the program of a check may go on before a person hears of it
const OVERTIME_SECS: u64 = 60;

fn is_sending(goal: &Goal) -> bool {
    goal.has_errand() && !goal.errand_sent()
}

fn is_running(goal: &Goal) -> bool {
    matches!(goal.status(), Status::Running { .. })
}

fn is_parked(goal: &Goal) -> bool {
    matches!(goal.status(), Status::Park { .. })
}

fn has_running_check(goal: &Goal) -> bool {
    goal.running_check().is_some()
}

fn is_launching(goal: &Goal) -> bool {
    goal.status() == Status::Launching
}

impl Engine {
    /// One round. What happens to one goal, even a crash, does not keep the others from their turn.
    ///
    /// True if cleaning up took so long that the rest has to wait for the next round.
    pub fn tick(&self) -> bool {
        verdicts::apply(self);
        self.each(is_sending, "recovering the errand", |id| {
            self.recover(id, is_sending)
        });
        let errands = self.each(
            Goal::errand_sent,
            "collecting the result of the errand",
            |id| self.observe(id, Goal::errand_sent),
        );
        self.each(is_running, "collecting the result", |id| {
            self.observe(id, is_running)
        });
        self.each(is_parked, "watching the parked goal", |id| {
            self.observe(id, is_parked)
        });
        // In goals of every status: `done` and `reset` do not end a program.
        self.each(has_running_check, "recovering the check", |id| {
            self.recover_check(id)
        });
        self.run_checks();
        // Approvals that waited for an errand come before anything that could start another one.
        if errands {
            verdicts::apply(self);
        }
        self.start_goals();
        // Before the watchers, so that they do not ask about a goal that goes.
        let cut = self.settings.tidy && self.tidy(false, Some(self.settings.tick)) == Pass::Cut;
        self.watch_goals();
        cut
    }

    /// The queue, or nothing to do if it cannot be read. The next step of the round tries again.
    pub fn look(&self) -> Option<Queue> {
        let queue = self.store.read();
        queue
            .map_err(|why| complain(&format!("pefleet: {why}")))
            .ok()
    }

    /// Handle every goal that is like this now. Tells whether there was one.
    fn each(&self, like: fn(&Goal) -> bool, what: &str, work: impl Fn(&str) -> Chain<()>) -> bool {
        let Some(queue) = self.look() else {
            return false;
        };
        let ids = queue.goals().iter().filter(|goal| like(goal));
        let ids: Vec<&str> = ids.map(Goal::id).collect();
        for id in &ids {
            if self.settings.stopped() {
                break;
            }
            self.end(&format!("{id}: {what}"), contain(|| work(id)));
        }
        !ids.is_empty()
    }

    /// Look at the worker of a goal, unless a person has decided since the round picked it.
    fn observe(&self, id: &str, like: fn(&Goal) -> bool) -> Chain<()> {
        let queue = self.store.read()?;
        let Some(goal) = queue.goal(id).filter(|goal| like(goal)) else {
            return Ok(());
        };
        let seen = goal.stamp();
        self.answer(queue, id, &|known| Event::Observed {
            goal: id.into(),
            seen: seen.clone(),
            facts: known.facts.clone(),
            token: known.token.clone(),
        })?;
        Ok(())
    }

    /// Deal with what another process has left unfinished.
    fn recover(&self, id: &str, like: fn(&Goal) -> bool) -> Chain<()> {
        let queue = self.store.read()?;
        let Some(goal) = queue.goal(id).filter(|goal| like(goal)) else {
            return Ok(());
        };
        let seen = goal.stamp();
        // This process sends one thing at a time, so what it was sending before this is not being sent any more.
        let sender_alive = is_sent_by(goal, |pid| {
            pid != i64::from(process::id()) && i32::try_from(pid).is_ok_and(store::is_alive)
        });
        self.answer(queue, id, &|known| Event::Recovered {
            goal: id.into(),
            seen: seen.clone(),
            sender_alive,
            arrived: known.arrived,
        })?;
        Ok(())
    }

    /// Does the program of a check still run? If it has lost its pefleet, wait for its end, because it may still
    /// change the worktree. Then the check begins again, or its record goes away if nobody wants the answer.
    ///
    /// This process waits for each check that it starts, so none of its own runs now.
    pub fn recover_check(&self, id: &str) -> Chain<()> {
        let queue = self.store.read()?;
        let Some(check) = queue.goal(id).and_then(Goal::running_check) else {
            return Ok(());
        };
        let (locks, run) = (Locks::new(&self.settings.home), &check.run);
        let held = locks.is_held(run);
        let held = held.map_err(|error| {
            let name = &check.name;
            format!("cannot tell whether the check {name} still runs: {error}")
        })?;
        if !held {
            // Its answer is written before the lock is free. So if somebody was faster, this one is refused.
            self.check_over(id, run, Over::Crashed)?;
            locks.forget(run);
            return Ok(());
        }
        let limit = self.settings.extension_limit;
        let runs_for = now().saturating_sub(check.started_at);
        let overdue =
            u64::try_from(runs_for).is_ok_and(|secs| secs > limit.as_secs() + OVERTIME_SECS);
        match locks.abandoned(run) {
            Some(group) if overdue && !limit.is_zero() && !check.stuck => {
                self.check_over(id, run, Over::Stuck(group))
            }
            _ => Ok(()),
        }
    }

    /// Run the checks that are due, one after the other.
    fn run_checks(&self) {
        while !self.settings.stopped() {
            let queue = self.look();
            let Some(id) = queue.as_ref().and_then(Queue::next_check).map(Goal::id) else {
                return;
            };
            let what = format!("{id}: running the check");
            let crashed = self.end(&what, contain(|| self.run_check(id)));
            // If it did not even begin, trying again at once would fail again.
            if crashed && self.is_still_due(id) {
                return;
            }
        }
    }

    fn is_still_due(&self, id: &str) -> bool {
        let queue = self.look();
        let next = queue.as_ref().and_then(Queue::next_check);
        next.is_none_or(|goal| goal.id() == id)
    }

    /// Start and resume goals as long as there is room.
    fn start_goals(&self) {
        while !self.settings.stopped() {
            match contain(|| self.ask(None, &|_| Event::Start {})) {
                Ok(Some(settled)) => {
                    let id = settled.effects.iter().find_map(|effect| match effect {
                        Effect::Launch { goal } => Some(goal.clone()),
                        _ => None,
                    });
                    let what = format!("{}: the launch", id.unwrap_or_default());
                    self.end(&what, contain(|| self.follow(settled)));
                }
                Ok(None) => return,
                // Trying again at once would fail again.
                Err(halt) => {
                    self.end::<()>("starting goals", Err(halt));
                    return;
                }
            }
        }
    }

    /// Run the watchers that are due. This comes last, because watchers take time, and so that goals get their
    /// resources before errands do. When they take long, the rest waits for the next round, so that slow
    /// watchers cannot hold up everything else.
    fn watch_goals(&self) {
        let Some(queue) = self.look() else {
            return;
        };
        let start = now();
        let limit = self.settings.tick.as_secs_f64();
        for id in queue.watch_order(&self.settings.kernel, start) {
            if (now() - start) as f64 > limit || self.settings.stopped() {
                return;
            }
            let crashed = self.end(
                &format!("{id}: watching the goal"),
                contain(|| self.watch(id)),
            );
            if crashed {
                // Nobody else would ever pick up an errand that was being sent.
                let what = format!("{id}: giving up its errand");
                self.end(&what, contain(|| self.give_up_errand(id)));
            }
        }
    }

    fn watch(&self, id: &str) -> Chain<()> {
        let queue = self.store.read()?;
        let Some(goal) = queue.goal(id) else {
            return Ok(());
        };
        let seen = goal.stamp();
        self.answer(queue, id, &|known| Event::Look {
            goal: id.into(),
            seen: seen.clone(),
            facts: known.facts.clone(),
        })?;
        Ok(())
    }

    fn give_up_errand(&self, id: &str) -> Chain<()> {
        let queue = self.store.read()?;
        let ours = |goal: &&Goal| {
            is_sending(goal) && is_sent_by(goal, |pid| pid == i64::from(process::id()))
        };
        let Some(seen) = queue.goal(id).filter(ours).map(Goal::stamp) else {
            return Ok(());
        };
        self.answer(queue, id, &|_| Event::NotDelivered {
            goal: id.into(),
            seen: seen.clone(),
            what: What::Errand,
            reason: "sending the errand crashed".into(),
        })?;
        Ok(())
    }

    /// Do rounds until nothing is left to do without a person, or longer if the settings say so. The caller
    /// has made sure that the queue has no problems.
    pub fn run(&mut self) -> Result<(), Failure> {
        let _daemon = Daemon::register(&self.settings.home)?;
        self.settings.use_shipped(files::keep(&self.settings)?);
        // Nobody knows whether the last process has sent the prompt.
        self.each(is_launching, "recovering the launch", |id| {
            self.recover(id, is_launching)
        });
        let seconds = self.settings.values().get("PEFLEET_TICK_SECS");
        let seconds = seconds.map(|text| text.to_string_lossy());
        self.log(&format!(
            "RUN started (up to {} goals, every {}s)",
            self.settings.kernel.max_parallel,
            seconds.unwrap_or_default()
        ));
        let mut waiting = false;
        let (mut named, mut stuck) = (Vec::new(), Vec::new());
        loop {
            let cut = self.tick();
            if self.settings.stopped() {
                return Err(Failure::Exit(INTERRUPTED));
            }
            // Decide from this one look at the queue. A person may hand a goal back at any moment, and between
            // two looks it would be missing from both. And a queue that cannot be read does not mean that
            // nothing is left to do.
            if let Some(queue) = self.look() {
                let mut outlook = queue.outlook(&self.settings.kernel);
                outlook.busy += usize::from(cut);
                let summary = &outlook.summary;
                let staying = match self.settings.tidy && outlook.busy == 0 {
                    true => tidy::staying(&self.settings, &queue),
                    false => Staying::default(),
                };
                match next(&outlook, self.settings.wait_human, &staying, || {
                    self.watches_done(&queue)
                }) {
                    Next::Finish => {
                        if let Some(left) = left_over(&self.settings, &staying) {
                            self.log(&left);
                        }
                        self.log(&format!(
                            "RUN finished: nothing left to do without a person ({summary})"
                        ));
                        return Ok(());
                    }
                    Next::Wait => {
                        // Say so once, when it begins.
                        if !waiting {
                            let stop = self.settings.command("stop");
                            self.log(&format!(
                                "RUN waiting: only goals that need a person, are being watched or wait to be merged are left ({summary}). Stop with: {stop}"
                            ));
                            waiting = true;
                        }
                        // pefleet cannot see some kinds of merges, and would wait for ever. So name each goal.
                        if staying.unmerged != named && !staying.unmerged.is_empty() {
                            let clean = format!("clean {}", staying.unmerged.join(" "));
                            self.log(&format!(
                                "RUN waiting: not in their target branch yet: {}. If they were squashed or rebased: {}",
                                staying.unmerged.join(", "),
                                self.settings.command(&clean)
                            ));
                        }
                        if staying.stuck != stuck && !staying.stuck.is_empty() {
                            let goals = staying.stuck.iter();
                            let goals = goals.map(|(id, why)| format!("{id} ({why})"));
                            let goals: Vec<String> = goals.collect();
                            self.log(&format!(
                                "RUN waiting: cannot be cleaned up yet: {}. To take a goal out of the queue as it is: {}",
                                goals.join(", "),
                                self.settings.command("rm ID")
                            ));
                        }
                        named = staying.unmerged;
                        stuck = staying.stuck;
                    }
                    Next::GoOn => {
                        waiting = false;
                        named.clear();
                        stuck.clear();
                    }
                }
            }
            self.rest()?;
        }
    }

    /// Is there a done goal whose worker can still get an errand?
    fn watches_done(&self, queue: &Queue) -> bool {
        let done = |goal: &&Goal| matches!(goal.status(), Status::Done { .. });
        let mut watched = queue.goals().iter().filter(done);
        watched.any(|goal| !goal.watchers().is_empty() && facts::is_there(&self.settings, goal))
    }

    /// Wait for the next round, but not after a signal.
    fn rest(&self) -> Result<(), Failure> {
        let start = Instant::now();
        loop {
            if self.settings.stopped() {
                return Err(Failure::Exit(INTERRUPTED));
            }
            let left = self.settings.tick.saturating_sub(start.elapsed());
            if left.is_zero() {
                return Ok(());
            }
            sleep(left.min(Duration::from_millis(100)));
        }
    }
}

fn is_sent_by(goal: &Goal, who: impl Fn(i64) -> bool) -> bool {
    let sender = int(get(goal.get("errand"), "sender"));
    sender > 0 && who(sender)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Next {
    GoOn,
    /// Only a person can get things going again. They can do that at any time, so stay.
    Wait,
    Finish,
}

/// The last word about goals whose merge nobody will notice after the end of `run`
fn left_over(settings: &Settings, staying: &Staying) -> Option<String> {
    let unmerged = staying.unmerged.iter().map(String::as_str);
    let pushed = staying.pushed.iter().map(String::as_str);
    let ids: Vec<&str> = unmerged.chain(pushed).collect();
    if ids.is_empty() {
        return None;
    }
    let clean = settings.command(&format!("clean {}", ids.join(" ")));
    Some(format!(
        "TIDY not cleaned up, because pefleet does not see them in their target branch: {}. If they are merged: {clean}",
        ids.join(", ")
    ))
}

/// What the daemon does after a round. A done goal with watchers is not finished either until a person cleans it, and
/// neither is one whose merge the daemon can still notice.
fn next(
    outlook: &Outlook,
    wait_human: bool,
    staying: &Staying,
    watches_done: impl FnOnce() -> bool,
) -> Next {
    let cleaning = !staying.unmerged.is_empty() || !staying.stuck.is_empty() || staying.others > 0;
    if outlook.busy > 0 {
        Next::GoOn
    } else if wait_human && (outlook.waiting_for_a_person > 0 || cleaning || watches_done()) {
        Next::Wait
    } else {
        Next::Finish
    }
}

/// The file with the PID of the daemon, as long as it runs
struct Daemon(PathBuf);

impl Daemon {
    fn register(home: &Path) -> Result<Daemon, Failure> {
        if let Some(pid) = daemon(home) {
            return Err(Failure::Told(format!("already running (PID {pid})")));
        }
        let path = home.join(PID_FILE);
        fs::write(&path, format!("{}\n", process::id()))
            .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
        Ok(Daemon(path))
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        if read_pid(&self.0).is_some_and(|pid| pid.unsigned_abs() == process::id()) {
            let _ = fs::remove_file(&self.0);
        }
    }
}

const PID_FILE: &str = "daemon.pid";

/// The PID of the daemon, if one is running
pub fn daemon(home: &Path) -> Option<i32> {
    read_pid(&home.join(PID_FILE)).filter(|pid| store::is_alive(*pid))
}

/// The PID in a file. 0 and negative numbers stand for groups of processes, so they are none.
fn read_pid(path: &Path) -> Option<i32> {
    let pid = fs::read_to_string(path).ok()?;
    pid.trim().parse().ok().filter(|pid| *pid > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_daemon_ends_only_when_nothing_is_left() {
        let outlook = |busy, waiting_for_a_person| Outlook {
            busy,
            waiting_for_a_person,
            summary: String::new(),
        };
        let unmerged = Staying {
            unmerged: vec!["a".into()],
            ..Staying::default()
        };
        let kept = Staying {
            stuck: vec![("a".into(), "why".into())],
            ..Staying::default()
        };
        let moment = Staying {
            others: 1,
            ..Staying::default()
        };
        let pushed = Staying {
            pushed: vec!["a".into()],
            ..Staying::default()
        };
        let none = Staying::default();
        for (busy, human, wait_human, watched, staying, expected) in [
            (1, 0, false, false, &none, Next::GoOn),
            (1, 1, true, true, &unmerged, Next::GoOn),
            (0, 1, true, false, &none, Next::Wait),
            (0, 0, true, true, &none, Next::Wait),
            (0, 0, true, false, &none, Next::Finish),
            (0, 1, false, true, &none, Next::Finish),
            (0, 0, true, false, &unmerged, Next::Wait),
            (0, 0, true, false, &kept, Next::Wait),
            (0, 0, true, false, &moment, Next::Wait),
            (0, 0, true, false, &pushed, Next::Finish),
            (0, 0, false, false, &unmerged, Next::Finish),
        ] {
            let found = next(&outlook(busy, human), wait_human, staying, || watched);
            assert_eq!(
                found, expected,
                "{busy} {human} {wait_human} {watched} {staying:?}"
            );
        }
    }
}
