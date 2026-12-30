//! Rounds: look at every goal once, one after the other. And the daemon, which does that again and again.

use std::backtrace::{Backtrace, BacktraceStatus};
use std::collections::BTreeSet;
use std::panic;
use std::path::PathBuf;
use std::process;
use std::sync::atomic::Ordering;

use pefleet_kernel::cards;
use pefleet_kernel::follow::Turn;
use pefleet_kernel::json::{get, int};
use pefleet_kernel::rules::Outlook;
use pefleet_kernel::text::one_line;
use pefleet_kernel::times;
use pefleet_kernel::{Effect, Event, Goal, Over, Queue, Reading, Stamp, Status, What};

use crate::cards::{Cards, Place as CardPlace};
use crate::chain::{Chain, contain, said};
use crate::checks::Locks;
use crate::drivers::Presence;
use crate::engine::{Engine, Failure, Fault, Refused, Trouble, now, write_entry};
use crate::facts::FoundCard;
use crate::project::{self, Standing};
use crate::settings::Settings;
use crate::tidy::{self, Pass, Staying};
use crate::{daemon, facts, files, history, queues, space, stop, store, verdicts};

/// A queue can ask for a read of its tracker even while there are no goals.
pub(crate) type Intake = Box<dyn FnMut(&Engine) -> u64 + Send>;

const INTERRUPTED: i32 = 130;

/// What a round does with the checks that are due
#[derive(Clone, Copy)]
enum Checks {
    /// Run each, and wait for it
    Wait,
    /// Let each run beside the rounds
    Beside,
}

/// For how many seconds after its limit the program of a check may go on before a person hears of it
const OVERTIME_SECS: u64 = 60;

fn is_running(goal: &Goal) -> bool {
    matches!(goal.status(), Status::Running { .. })
}

/// Has a process begun to launch it, and not ended that?
fn is_being_launched(goal: &Goal) -> bool {
    goal.is_launching() && !goal.waits_to_start_again()
}

fn is_parked(goal: &Goal) -> bool {
    matches!(goal.status(), Status::Park { .. }) && !goal.has_errand()
}

fn has_running_check(goal: &Goal) -> bool {
    goal.running_check().is_some()
}

impl Engine {
    /// One round. What happens to one goal, even a crash, does not keep the others from their turn. Its checks
    /// run one after the other, and the round waits for each.
    ///
    /// True if cleaning up took so long that the rest has to wait for the next round.
    pub fn tick(&self) -> bool {
        self.round(Checks::Wait)
    }

    fn round(&self, checks: Checks) -> bool {
        self.look_at_outage();
        // Also while the queue cannot be used: an answer waits for that by itself, and `done` can make it count.
        if let Checks::Beside = checks {
            self.land_checks();
        }
        if self.look().is_none() {
            return false;
        }
        self.write_sleep();
        if let Checks::Wait = checks {
            crate::actions::apply(self);
        }
        verdicts::apply(self);
        self.each(Goal::errand_sending, "recovering the errand", |id| {
            self.recover(id, Goal::errand_sending)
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
        match checks {
            Checks::Wait => self.run_checks(),
            Checks::Beside => self.checks_beside(),
        }
        // Approvals that waited for an errand come before anything that could start another one.
        if errands {
            verdicts::apply(self);
        }
        // After the verdicts, which need no program, and before the goals start, so that one whose gate opens goes on
        // in the same round.
        self.ask_conditions();
        self.start_goals();
        self.count_done();
        // While a goal that has landed is still done, and not yet gone, so that its cards say so
        self.close_cards_of_ended_goals();
        // Before the watchers, so that they do not ask about a goal that goes.
        let cut = self.settings.tidy && self.tidy(false, Some(self.settings.tick)) == Pass::Cut;
        // Before the watchers, which can use up the time of a round
        self.follow_gates();
        self.follow_cards();
        self.watch_goals();
        // After the watchers, so that a repair gets the room before an errand that only reads
        self.send_to_read();
        cut
    }

    /// The cards with an answer whose goal has ended. Each command that writes a card closes them too, but after the last
    /// goal nobody may write one. Whoever has the lock at the moment tidies themselves, so this does not wait for it.
    fn close_cards_of_ended_goals(&self) {
        let cards = Cards::of(self.settings.given.as_ref());
        let (Ok(cards), Ok(place)) = (cards, CardPlace::of(&self.settings)) else {
            return;
        };
        // Locking would make the directories, and most rounds have nothing to do.
        if !cards.all().iter().any(|card| place.may_end(card)) {
            return;
        }
        let Ok(locked) = cards.lock(|| true) else {
            return;
        };
        if let Some(queue) = self.look() {
            locked.close_ended(&place, Some(&queue), now());
        }
    }

    /// This is due once for each goal, when that is done. Cleaning up waits for it.
    pub fn count_done(&self) {
        self.each(Goal::wants_count, "counting its tokens", |id| {
            self.count(id)
        });
    }

    /// The queue, or nothing to do if it cannot be read or is damaged. A person hears of that once, and the next step of
    /// the round tries again.
    pub(crate) fn look(&self) -> Option<Queue> {
        let found = self.read().and_then(|queue| {
            let damaged = |why| Refused::NoQueue(Fault::new(Trouble::Damaged, why));
            queue.check_usable().map_err(damaged)?;
            Ok(queue)
        });
        if let Some(fault) = found.as_ref().err().and_then(Refused::outage)
            && !self.settings.stopped()
        {
            self.tell_outage(&fault);
        }
        found.ok()
    }

    /// Handle every goal that is like this now. Tells whether there was one.
    pub(crate) fn each(
        &self,
        like: fn(&Goal) -> bool,
        what: &str,
        work: impl Fn(&str) -> Chain<()>,
    ) -> bool {
        let Some(queue) = self.look() else {
            return false;
        };
        let ids = queue.goals().iter().filter(|goal| like(goal));
        let ids: Vec<&str> = ids.map(Goal::id).collect();
        for id in &ids {
            if self.is_over() {
                break;
            }
            self.end(&format!("{id}: {what}"), contain(|| work(id)));
        }
        !ids.is_empty()
    }

    /// Look at the worker of a goal, unless a person has decided since the round picked it.
    fn observe(&self, id: &str, like: fn(&Goal) -> bool) -> Chain<()> {
        let queue = self.read()?;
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
        let queue = self.read_goal_at_last(id)?;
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
    /// A check that runs beside the rounds of this process is left to [`Engine::land_check`].
    pub fn recover_check(&self, id: &str) -> Chain<()> {
        let now = now();
        self.write_sleep();
        let queue = self.read()?;
        let Some(check) = queue.goal(id).and_then(Goal::running_check) else {
            return Ok(());
        };
        if self.beside.owns(&check.run) {
            return Ok(());
        }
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
        let runs_for = queue.sleeps().awake(check.started_at, now);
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
        while !self.is_over() {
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

    /// Write the answers of the checks whose programs have ended beside the rounds, then let those that are due
    /// begin.
    fn checks_beside(&self) {
        self.land_checks();
        while !self.is_over() {
            let queue = self.look();
            let Some(id) = queue.as_ref().and_then(Queue::next_check).map(Goal::id) else {
                return;
            };
            let what = format!("{id}: beginning the check");
            let crashed = self.end(&what, contain(|| self.begin_beside(id)));
            if crashed && self.is_still_due(id) {
                return;
            }
        }
    }

    fn land_checks(&self) {
        for landed in self.beside.take_finished() {
            let what = format!("{}: answering the check", landed.id);
            self.end(&what, contain(|| self.land_check(landed)));
        }
    }

    /// Before the daemon ends: cut off the programs of the checks that run beside, and wait for them. Each check is
    /// due again for the next daemon, without counting as lost.
    fn end_checks(&self) {
        if self.beside.is_empty() {
            return;
        }
        // Also if the daemon ends for another reason than being told to, such as a home that has gone
        if let Some(stop) = self.settings.stop {
            stop.store(true, Ordering::Relaxed);
        }
        let landed = self.beside.take_all();
        // Its queue and its log belong to nobody or to another home now. The lock files go with the old one.
        if self.has_lost_its_home() {
            return;
        }
        for landed in landed {
            let what = format!("{}: stopping the check", landed.id);
            self.end(&what, contain(|| self.land_check(landed)));
        }
    }

    fn is_still_due(&self, id: &str) -> bool {
        let queue = self.look();
        let next = queue.as_ref().and_then(Queue::next_check);
        next.is_none_or(|goal| goal.id() == id)
    }

    /// Let the kernel know how much room there is on the disks. If it is too little, only goals under way go on.
    fn look_at_disk(&self) {
        let Some(queue) = self.look() else {
            return;
        };
        let rooms = space::rooms(&self.settings, &queue);
        let looked = contain(|| {
            let asked = self.ask(None, &|_| Event::Disk {
                rooms: rooms.clone(),
            })?;
            asked.map_or(Ok(()), |settled| self.follow(settled).map(drop))
        });
        self.end("looking at the free space", looked);
    }

    /// Start and resume goals as long as there is room.
    fn start_goals(&self) {
        while !self.is_over() {
            // Before each one, because the worktree of the last one has taken some.
            self.look_at_disk();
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
            if (now() - start) as f64 > limit || self.is_over() {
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
        let queue = self.read()?;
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

    /// Have the questions answered and the cards written that a person has asked for, as far as there is room. Somebody
    /// waits for an answer, so those come first. The rest of the order is the one in which the person sees their goals.
    fn send_to_read(&self) {
        let Some(queue) = self.look() else {
            return;
        };
        let waits = queue.waits(&self.settings.kernel);
        let goals = queue.goals().iter();
        let wanted = goals.flat_map(|goal| {
            let kinds = [(0, Reading::Question), (1, Reading::Card)].into_iter();
            let kinds = kinds.filter(|(_, reading)| goal.wished(*reading).is_some());
            kinds.map(move |(order, reading)| (order, reading, goal))
        });
        let mut wanted: Vec<(u8, Reading, &Goal)> = wanted.collect();
        let moment = crate::asleep::moment(now());
        wanted.sort_by_key(|(order, _, goal)| {
            let holds_up = !waits.holds_up(goal.id()).is_empty();
            let elsewhere = match goal.waits_elsewhere(&self.settings.kernel, moment) {
                None => 0,
                Some(Turn::Worker) => 2,
                Some(_) => 1,
            };
            let rank = cards::rank(goal, holds_up);
            (*order, elsewhere, rank, goal.int("gate_since"))
        });
        let start = now();
        let limit = self.settings.tick.as_secs_f64();
        for (_, reading, goal) in wanted {
            if (now() - start) as f64 > limit || self.is_over() {
                return;
            }
            let id = goal.id();
            let (what, done) = match reading {
                Reading::Question => (
                    "asking its worker the question",
                    contain(|| self.put_question(id)),
                ),
                Reading::Card => ("asking for its card", contain(|| self.write_card(id))),
            };
            if self.end(&format!("{id}: {what}"), done) {
                // Nobody else would ever pick up an errand that was being sent.
                let what = format!("{id}: giving up its errand");
                self.end(&what, contain(|| self.give_up_errand(id)));
            }
        }
        let has_left = |goal: &Goal| Reading::ALL.into_iter().any(|it| goal.has_left_work(it));
        self.each(has_left, "comparing its work", |id| self.compare_work(id));
    }

    /// Has an errand that only reads, and has failed, changed the work? If git does not answer, the next round asks again.
    fn compare_work(&self, id: &str) -> Chain<()> {
        let queue = self.read()?;
        let left = queue.goal(id).and_then(|goal| {
            let mut kinds = Reading::ALL.into_iter();
            Some((goal, kinds.find(|kind| goal.has_left_work(*kind))?))
        });
        let Some((goal, kind)) = left else {
            return Ok(());
        };
        let Ok(commit) = facts::commit_of_work(&self.settings, goal) else {
            return Ok(());
        };
        let seen = goal.stamp();
        self.answer(queue, id, &|_| Event::CardLeft {
            goal: id.into(),
            seen: seen.clone(),
            kind,
            commit: commit.clone(),
        })?;
        Ok(())
    }

    /// The goal, if its worker can get this errand now
    fn due<'a>(&self, queue: &'a Queue, id: &str, reading: Reading) -> Option<&'a Goal> {
        let due = |goal: &&Goal| {
            let is_free = !goal.has_errand() && !goal.asks_conditions();
            goal.wished(reading).is_some() && is_free
        };
        let goal = queue.goal(id).filter(due)?;
        let config = &self.settings.kernel;
        let is_new = goal.get(reading.wish()).get("tried_at").is_none();
        let is_blocked =
            || config.max_errands > 0 && !queue.reading_blockers(goal, config).is_empty();
        // Nothing can come of it then, so nobody has to ask git in every round.
        (!is_new || !is_blocked()).then_some(goal)
    }

    /// The queue as it is after the verdicts that have come since the round began, also in this moment. `None` if the goal
    /// has changed. With an errand, a yes would have to wait for something that nobody needs any more.
    fn after_verdicts(&self, id: &str, seen: &Stamp) -> Chain<Option<Queue>> {
        verdicts::apply(self);
        let queue = self.read()?;
        let is_same = queue.goal(id).map(Goal::stamp).as_ref() == Some(seen);
        Ok(is_same.then_some(queue))
    }

    fn put_question(&self, id: &str) -> Chain<()> {
        let queue = self.read()?;
        let Some(seen) = self.due(&queue, id, Reading::Question).map(Goal::stamp) else {
            return Ok(());
        };
        let Some(queue) = self.after_verdicts(id, &seen)? else {
            return Ok(());
        };
        self.answer(queue, id, &|known| Event::PutQuestion {
            goal: id.into(),
            seen: seen.clone(),
            facts: known.facts.clone(),
            token: known.token.clone(),
            sender: process::id(),
        })?;
        Ok(())
    }

    fn write_card(&self, id: &str) -> Chain<()> {
        let queue = self.read()?;
        let Some(goal) = self.due(&queue, id, Reading::Card) else {
            return Ok(());
        };
        let (has_card, unknown) = match facts::card_of(&self.settings, goal) {
            Ok(FoundCard::Missing) => (false, None),
            Ok(FoundCard::Changed) => (!goal.wants_new_card(), None),
            Ok(FoundCard::Fits | FoundCard::Answered | FoundCard::Questions) => (true, None),
            Err(why) => (false, Some(why)),
        };
        let seen = goal.stamp();
        let Some(queue) = self.after_verdicts(id, &seen)? else {
            return Ok(());
        };
        self.answer(queue, id, &|known| Event::WriteCard {
            goal: id.into(),
            seen: seen.clone(),
            has_card,
            unknown: unknown.clone(),
            facts: known.facts.clone(),
            token: known.token.clone(),
            sender: process::id(),
        })?;
        Ok(())
    }

    fn give_up_errand(&self, id: &str) -> Chain<()> {
        let queue = self.read()?;
        let ours = |goal: &&Goal| {
            goal.errand_sending() && is_sent_by(goal, |pid| pid == i64::from(process::id()))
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
        self.run_with_intake(None)
    }

    pub(crate) fn run_with_intake(&mut self, intake: Option<Intake>) -> Result<(), Failure> {
        let post = daemon::take(&self.settings.home)?;
        let reader = crate::monitor::delivery::reader();
        self.settings
            .use_shipped(files::keep(&self.settings, &reader)?);
        post.announce()?;
        self.notice_sleep();
        self.hold_on_to(files::lock_file(&self.settings.home), post.number());
        let pid = process::id();
        let config = &self.settings.kernel;
        let (limit, places) = (config.max_parallel, &config.places);
        let version = env!("CARGO_PKG_VERSION");
        let at = now();
        let mut lines = vec![history::run(
            at,
            pid,
            version,
            limit,
            places,
            config.follows,
        )];
        // What the follower says counts again from here, also after a daemon without one.
        if config.follows
            && let Ok(queue) = self.store.read()
        {
            let words = times::words(&queue, config, at);
            lines.extend(words.iter().map(|line| serde_json::json!(line)));
        }
        self.remember(&lines);
        if let Err(why) = queues::note(&self.settings) {
            self.log(&format!(
                "WARN {why}. `state --all` will not show this queue elsewhere"
            ));
        }
        let ended = self.rounds(&post, intake);
        // Another home in its place has a history of its own.
        if !post.is_lost() {
            // The next daemon cannot know of it.
            self.write_sleep();
            self.remember(&[history::stop(now(), pid)]);
        }
        ended
    }

    /// Nobody knows whether the last process has sent the prompt. False if the queue cannot be used yet: no other part
    /// of a round looks at such a goal.
    fn recover_launches(&self) -> bool {
        if self.look().is_none() {
            return false;
        }
        self.each(is_being_launched, "recovering the launch", |id| {
            self.recover(id, is_being_launched)
        });
        true
    }

    /// Nobody can approve the gate of a goal as long as it has an errand. So if the daemon is told to end, none stays that
    /// waits for another attempt to start its worker. A goal that waits for that keeps it for the next daemon.
    fn give_up_waiting_errands(&self) {
        let Some(queue) = self.look() else {
            return;
        };
        let waits = |goal: &&Goal| goal.errand_launching() && goal.waits_to_start_again();
        for goal in queue.goals().iter().filter(waits) {
            let id = goal.id();
            let what = format!("{id}: giving up its errand");
            self.end(&what, contain(|| self.put_off(id)));
        }
    }

    fn rounds(&self, post: &daemon::Post, mut intake: Option<Intake>) -> Result<(), Failure> {
        // Hold the daemon post until the last possible admission. Slow tracker calls must never
        // delay observation of a worker. Share the daemon anchor, sleep accounting and stop flag.
        std::thread::scope(|scope| {
            let listening = intake.is_some();
            let mut actions: Option<std::thread::ScopedJoinHandle<'_, ()>> = None;
            let ended = self.rounds_beside(post, listening, || {
                // At most one scan per queue. A slow test cannot hold up worker observation.
                if actions.as_ref().is_none_or(|task| task.is_finished())
                    && crate::actions::waiting(&self.settings)
                {
                    actions = Some(scope.spawn(|| {
                        if panic::catch_unwind(panic::AssertUnwindSafe(|| {
                            crate::actions::apply(self)
                        }))
                        .is_err()
                        {
                            self.log("WARN could not process inbox actions");
                        }
                    }));
                }
                if let Some(mut scan) = intake.take() {
                    scope.spawn(move || {
                        while !self.is_over() {
                            let started = now();
                            let result =
                                panic::catch_unwind(panic::AssertUnwindSafe(|| scan(self)));
                            if result.is_err() && !self.is_over() {
                                self.log("WARN Planned scan failed. Will retry");
                                self.notify("pefleet: Planned scan failed", "Check the daemon log");
                            }
                            let delay = result.unwrap_or(300);
                            self.pause_unless(std::time::Duration::from_secs(delay), || {
                                self.has_lost_its_home() || now() >= started + delay.cast_signed()
                            });
                        }
                    });
                }
            });
            if listening && let Some(stop) = self.settings.stop {
                stop.store(true, Ordering::Relaxed);
            }
            self.end_checks();
            ended
        })
    }

    fn rounds_beside(
        &self,
        post: &daemon::Post,
        listening: bool,
        mut begin: impl FnMut(),
    ) -> Result<(), Failure> {
        let mut monitor = crate::monitor::Monitor::default();
        let mut recovered = self.recover_launches();
        let seconds = self.settings.values().get("PEFLEET_TICK_SECS");
        let seconds = seconds.map(|text| text.to_string_lossy());
        self.log(&format!(
            "RUN started (up to {} goals, every {}s)",
            self.settings.kernel.max_parallel,
            seconds.unwrap_or_default()
        ));
        let mut waiting = false;
        let mut told = BTreeSet::new();
        let (mut named, mut stuck) = (Vec::new(), Vec::new());
        loop {
            // Not an entry in the log, which has usually gone with the home, or belongs to another one now.
            if post.is_lost() {
                let home = self.settings.home.display();
                return Err(Failure::Told(format!(
                    "the daemon ends, because {home} has been removed, moved or replaced"
                )));
            }
            let mut cut = false;
            // Also if nothing is to be used: commands already refuse the directory, so the person has to hear of it.
            if self.need_own_home().is_ok() {
                self.look_at_project(&mut told);
                // That has asked git, so there was time for the home to go.
                if post.is_lost() {
                    continue;
                }
                recovered = recovered || self.recover_launches();
                if recovered {
                    begin();
                }
                cut = self.round(Checks::Beside);
                if post.is_lost() {
                    continue;
                }
            }
            if self.settings.stopped() {
                self.tell_refusal();
                self.give_up_waiting_errands();
                self.end_checks();
                return self.interrupted();
            }
            // Decide from this one look at the queue. A person may hand a goal back at any moment, and between
            // two looks it would be missing from both. And a queue that cannot be used does not mean that
            // nothing is left to do.
            if let Some(queue) = self.look() {
                monitor.check(self, &queue);
                // The home check or the notifier may have waited for git. Go through the
                // usual shutdown path before using this snapshot if anything stopped us.
                if post.is_lost() || self.settings.stopped() {
                    continue;
                }
                let mut outlook = queue.outlook(&self.settings.kernel);
                outlook.busy += usize::from(cut);
                let summary = &outlook.summary;
                let staying = self.staying(&queue, &outlook);
                match self.next(&queue, &outlook, &staying) {
                    Next::Finish if listening => {
                        if !waiting {
                            self.log("RUN waiting for Project changes");
                            waiting = true;
                        }
                    }
                    Next::Finish => {
                        if let Some(left) = left_over(&self.settings, &staying) {
                            self.log(&left);
                        }
                        if !staying.stuck.is_empty() {
                            let goals = with_reasons(&staying);
                            self.log(&format!("TIDY not cleaned up yet: {goals}"));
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
                            self.log(&format!(
                                "RUN waiting: cannot be cleaned up yet: {}. To take a goal out of the queue as it is: {}",
                                with_reasons(&staying),
                                self.settings.command("rm ID --keep")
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
            } else {
                monitor.interrupted();
            }
            // The next round, but not after a signal. A check that has ended has its answer written at once.
            if !self.pause_unless(self.settings.tick, || self.beside.any_finished()) {
                self.give_up_waiting_errands();
                self.end_checks();
                return self.interrupted();
            }
        }
    }

    /// Say once for each version that the project has new files. The daemon goes on with what it has: only a person can
    /// allow another version, and only the next daemon uses it.
    fn look_at_project(&self, told: &mut BTreeSet<Option<String>>) {
        let (found, what) = match self.settings.standing() {
            // It may be there for other tools, so nobody is called for it.
            Standing::New(found) if found.dir.is_none() => {
                if told.insert(found.version) {
                    self.log(&format!(
                        "PROJECT new worktrees do not get the files that {} names, until you have allowed it with: {}",
                        project::INCLUDE,
                        self.settings.command("allow")
                    ));
                }
                return;
            }
            Standing::New(found) => {
                let names = found.names();
                (found, format!("there are files for pefleet in {names}"))
            }
            Standing::Changed(found, names) => {
                (found, format!("there is another version of {names}"))
            }
            Standing::Gone(found, names) => (found, format!("there is no longer a {names}")),
            Standing::Unknown(why) => {
                // No version has this name. It is no news about the project, so nobody is called.
                if told.insert(Some("unknown".into())) {
                    let why = why.lines().next().unwrap_or_default().escape_debug();
                    self.log(&format!(
                        "PROJECT cannot tell whether there are new files for pefleet: {why}"
                    ));
                }
                return;
            }
            _ => return,
        };
        if !told.insert(found.version) {
            return;
        }
        let news = format!(
            "{what} on {}. Nothing changes until you have looked at it with: {}",
            found.reference,
            self.settings.command("allow")
        );
        self.log(&format!("PROJECT {news}"));
        self.notify("pefleet: the project has changed", &news);
    }

    fn next(&self, queue: &Queue, outlook: &Outlook, staying: &Staying) -> Next {
        next(outlook, self.settings.wait_human, staying, || {
            self.watches_done(queue)
                || crate::cards::waiting(&self.settings, queue, now())
                    .iter()
                    .any(|(card, _)| {
                        card.remote_url().is_some() && !self.settings.follow.is_empty()
                    })
        })
    }

    /// Who else the daemon would stay for. That is asked only if it matters, because git and the terminals have to
    /// answer.
    fn staying(&self, queue: &Queue, outlook: &Outlook) -> Staying {
        match self.settings.tidy && outlook.busy == 0 {
            true => tidy::staying(&self.settings, queue),
            false => Staying::default(),
        }
    }

    /// Would a daemon stay with this queue?
    pub fn needs_daemon(&self, queue: &Queue) -> bool {
        let outlook = queue.outlook(&self.settings.kernel);
        let stays = |staying: &Staying| self.next(queue, &outlook, staying) != Next::Finish;
        // The second question needs git and the terminals, so it comes only if the queue alone does not say it.
        stays(&Staying::default()) || stays(&self.staying(queue, &outlook))
    }

    /// Without a window to look at, only the log tells this from a daemon that was killed.
    fn interrupted(&self) -> Result<(), Failure> {
        let by_stop = stop::is_by_stop();
        // With a refusal, the log has that as the reason.
        if self.settings.refusal.get().is_none() {
            let who = if by_stop {
                "`pefleet stop`"
            } else {
                "a signal"
            };
            self.log(&format!("RUN stopped: told to end by {who}"));
        }
        // A person wanted this end, so a service manager must not take it for a failure.
        match by_stop {
            true => Ok(()),
            false => Err(Failure::Exit(INTERRUPTED)),
        }
    }

    /// Is there a done goal whose worker can still get an errand? Without its directory, no watcher asks for one.
    fn watches_done(&self, queue: &Queue) -> bool {
        let done = |goal: &&Goal| matches!(goal.status(), Status::Done { .. });
        let mut watched = queue.goals().iter().filter(done);
        // Without an answer the worker may be there.
        watched.any(|goal| {
            !goal.watchers().is_empty()
                && facts::has_dir(&self.settings, goal)
                && facts::presence(&self.settings, goal) != Presence::Gone
        })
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

fn with_reasons(staying: &Staying) -> String {
    let goals = staying.stuck.iter();
    let goals: Vec<String> = goals.map(|(id, why)| format!("{id} ({why})")).collect();
    goals.join(", ")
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

/// Let the log have each panic of this process, with the place in the program. Nobody may be looking at the standard
/// error, and the entry that follows from a panic in a round has only its text.
pub fn note_panics(home: PathBuf, log: PathBuf) {
    panic::set_hook(Box::new(move |info| {
        let place = info.location();
        let place = place.map_or_else(|| "an unknown place".into(), ToString::to_string);
        let text = one_line(&said(info.payload()));
        let mut text = format!("CRASH at {place}: {}", text.trim_end());
        // Only if the user wants one, with RUST_BACKTRACE
        let trace = Backtrace::capture();
        if trace.status() == BacktraceStatus::Captured {
            text += &format!("\n{trace}");
        }
        write_entry(&home, &log, &text, None);
    }));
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
