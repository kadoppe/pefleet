//! Who is next. All goals that could go on stand in one line, and nobody takes what a goal ahead in it needs.
//! `rules.rs` says what a goal holds and needs by itself.

use std::cmp::Ordering;

use crate::config::Config;
use crate::event::Spot;
use crate::queue::{Goal, Queue};
use crate::rules::full;
use crate::status::{Status, Time};
use crate::waits::{Wait, sorted};

/// How long a goal waits before the other attempt, if its worker could not start for a reason that may pass
pub(crate) const START_AGAIN_SECS: i64 = 60;

/// The place of a goal in the line: its class, the place of its theme in the focus, and its place in the queue. The lowest
/// comes first.
type Rank = (Class, usize, usize);

/// Which goals go before another one wherever that is in the queue, by the reason for it
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct FirstAllTheSame<'a> {
    pub urgent: Vec<&'a str>,
    pub further_on: Vec<&'a str>,
    /// Their theme is in the focus, and that of the goal is later there or not at all.
    pub in_focus: Vec<&'a str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Class {
    /// A person has put it first.
    Urgent,
    /// Its step may begin beyond the limit, so it is the last one.
    Landing,
    UnderWay,
    New,
}

impl Goal {
    /// May the current step begin although all slots are taken?
    fn passes_limit(&self) -> bool {
        self.cur_step().is_some_and(|s| s.flag("past_limit"))
    }

    fn class(&self) -> Class {
        match self.status() {
            _ if self.is_urgent() => Class::Urgent,
            _ if self.passes_limit() => Class::Landing,
            Status::Pending => Class::New,
            _ => Class::UnderWay,
        }
    }

    /// What the goal needs and does not hold. This is what it has to get before it can go on.
    fn lacks(&self, config: &Config) -> Vec<String> {
        let kept = self.holds(config.park_holds);
        let mut names = self.needs();
        names.retain(|name| !kept.contains(name));
        names
    }

    /// What is taken until a person acts: what a goal holds at a gate or parked. If its check does not end without
    /// its pefleet, the goal cannot go on either, so that is everything it holds.
    pub(crate) fn holds_for_a_person(&self, park_holds: bool) -> Vec<String> {
        match self.needs_a_person() {
            true if self.has_stuck_check() => self.holds(park_holds),
            true => self.holds_by_status(park_holds),
            false => Vec::new(),
        }
    }

    pub(crate) fn has_stuck_check(&self) -> bool {
        self.running_check().is_some_and(|check| check.stuck)
    }

    /// Does nothing happen to the goal until a person acts? The order of goals depends on this. What people see is
    /// `for_person`, which also has a worker at a dialog, who can go on by itself, a gate while its worker repairs something, and
    /// the note of a watcher at a goal that is done.
    pub(crate) fn needs_a_person(&self) -> bool {
        let stopped = match self.status() {
            // Its conditions answer without a person.
            Status::Gate { .. } if self.asks_conditions() => false,
            Status::Gate { .. } => !self.has_repair(),
            Status::Park { .. } => true,
            _ => false,
        };
        stopped || self.has_stuck_check()
    }
}

impl Queue {
    /// The goals that wait for their turn, in this order. If a goal needs something that only a person can free, it
    /// is not in line: nobody knows when that will be, so the others do not keep clear for it. Neither is one that cannot
    /// start for lack of disk space or because of a usage limit. As long as one place
    /// is not held like that, it gets free without a person. What `moving` holds does not count there, because it
    /// is about to go on.
    fn in_line(&self, moving: Option<&Goal>, config: &Config) -> Vec<(Rank, &Goal)> {
        let goals = self.goals().iter();
        let stay = |g: &&Goal| moving.is_none_or(|moving| moving.id() != g.id());
        let stay = goals.clone().filter(stay);
        let held = stay.flat_map(|g| g.holds_for_a_person(config.park_holds));
        let blocked = full(held, config);
        let has_room = self.shortage().is_none();
        let mut line: Vec<(Rank, &Goal)> = goals
            .enumerate()
            .filter(|(_, g)| match g.status() {
                Status::Waiting { .. } => true,
                Status::Pending => has_room && self.unmet_after(g).is_empty(),
                _ => false,
            })
            .filter(|(_, g)| self.limit_for(g, config).is_none())
            .filter(|(_, g)| g.running_check().is_none())
            .filter(|(_, g)| g.lacks(config).iter().all(|r| !blocked.contains(r)))
            .map(|(place, g)| ((g.class(), self.focus_place(g), place), g))
            .collect();
        line.sort_by_key(|(rank, _)| *rank);
        line
    }

    /// The goals that wait for their turn, the next one first. Not those that need something that only a person can free
    pub fn order(&self, config: &Config) -> Vec<&Goal> {
        let line = self.in_line(None, config).into_iter();
        line.map(|(_, goal)| goal).collect()
    }

    /// `goal` can be a copy that is at another step already. Its place in line depends on that.
    fn ahead_of(&self, goal: &Goal, config: &Config) -> Vec<&Goal> {
        let place = self.goals().iter().position(|g| g.id() == goal.id());
        let place = place.unwrap_or(usize::MAX);
        let rank = (goal.class(), self.focus_place(goal), place);
        let line = self.in_line(Some(goal), config).into_iter();
        line.filter(|(other, g)| g.id() != goal.id() && *other < rank)
            .map(|(_, g)| g)
            .collect()
    }

    /// Move a goal ahead of others. Gives back those that it has passed and that are not done, in their order. Those that
    /// have not started count it. Nothing happens if it is there already.
    pub(crate) fn put_ahead(&mut self, id: &str, spot: &Spot) -> Vec<String> {
        let is_done = |g: &Goal| matches!(g.status(), Status::Done { .. });
        let position = |found: &dyn Fn(&Goal) -> bool| self.goals.iter().position(found);
        let to = match spot {
            Spot::First => position(&|g| g.id() != id && !is_done(g)),
            Spot::AheadOf(other) => position(&|g| g.id() == other),
        };
        let (Some(from), Some(to)) = (position(&|g| g.id() == id), to) else {
            return Vec::new();
        };
        if from <= to {
            return Vec::new();
        }
        self.goals[to..=from].rotate_right(1);
        let passed = self.goals[to + 1..=from].iter_mut();
        let passed = passed.filter(|g| !is_done(g));
        passed
            .map(|g| {
                if g.not_started() {
                    g.set("passed", g.passed() + 1);
                }
                g.id().to_string()
            })
            .collect()
    }

    /// How often a goal was passed counts until it starts, in whatever way it does.
    pub(crate) fn end_counts(&mut self) {
        let started = self.goals.iter_mut().filter(|g| !g.not_started());
        started.for_each(|g| g.del(&["passed"]));
    }

    /// Which of these are in line at the moment and go before a goal wherever it is in the queue
    pub(crate) fn first_all_the_same<'a>(
        &self,
        goal: &Goal,
        among: &'a [String],
        config: &Config,
    ) -> FirstAllTheSame<'a> {
        let line = self.in_line(None, config);
        let (own_class, own_place) = (goal.class(), self.focus_place(goal));
        let mut first = FirstAllTheSame::default();
        for id in among {
            let Some(((class, place, _), _)) = line.iter().find(|(_, g)| g.id() == id) else {
                continue;
            };
            let group = match class.cmp(&own_class) {
                Ordering::Less if *class == Class::Urgent => &mut first.urgent,
                Ordering::Less => &mut first.further_on,
                Ordering::Equal if *place < own_place => &mut first.in_focus,
                _ => continue,
            };
            group.push(id);
        }
        first
    }

    /// What the goal cannot have: the resources of which others hold all places, or would if each goal in `ahead`
    /// had what it needs. `kept` is what it holds already. Keeping is not taking, so nobody ahead has a claim to that.
    fn taken_by(
        &self,
        ahead: &[&Goal],
        goal: &Goal,
        kept: &[String],
        config: &Config,
    ) -> Vec<String> {
        // A goal that has reserved something is in line too, and takes one place, not two.
        let claimed = ahead.iter().flat_map(|g| g.lacks(config));
        let held = self.places_taken(goal.id(), config);
        let taken = full(held.chain(claimed), config);
        self.without_kept(taken, goal.id(), kept, config)
    }

    /// The first goal ahead in line that needs a place of this resource, if none is left for `goal`
    pub(crate) fn turn_before(&self, goal: &Goal, name: &String, config: &Config) -> Option<&Goal> {
        let ahead = self.ahead_of(goal, config);
        if !self.taken_by(&ahead, goal, &[], config).contains(name) {
            return None;
        }
        ahead.into_iter().find(|g| g.lacks(config).contains(name))
    }

    /// The urgent goals that get a resource before this urgent one, if no place of it is left then. Some are not in
    /// line yet, because a person has to free that same resource first. What it has reserved already, nobody gets
    /// before it.
    pub(crate) fn urgent_before(&self, goal: &Goal, config: &Config) -> Vec<&Goal> {
        let (needs, kept) = (goal.needs(), goal.holds(config.park_holds));
        let goals = self.goals().iter();
        let blocked = goals
            .clone()
            .flat_map(|g| g.holds_for_a_person(config.park_holds));
        let mut elsewhere = full(blocked, config);
        elsewhere.retain(|n| !needs.contains(n));
        let before = goals.take_while(|g| g.id() != goal.id());
        let has_room = self.shortage().is_none();
        let waits = before.filter(|g| match g.status() {
            Status::Waiting { .. } => true,
            Status::Pending => has_room && self.unmet_after(g).is_empty(),
            _ => false,
        });
        let waits = waits.filter(|g| g.is_urgent() && g.running_check().is_none());
        let waits = waits.filter(|g| self.limit_for(g, config).is_none());
        let waits: Vec<&Goal> = waits
            .filter(|g| g.lacks(config).iter().all(|n| !elsewhere.contains(n)))
            .collect();
        let claimed = waits.iter().flat_map(|g| g.lacks(config));
        let mut taken = full(self.places_taken(goal.id(), config).chain(claimed), config);
        taken.retain(|n| needs.contains(n) && !kept.contains(n));
        let shares = |g: &&Goal| g.needs().iter().any(|n| taken.contains(n));
        waits.into_iter().filter(shares).collect()
    }

    /// What the goal cannot have: what others hold, and what goals ahead of it in line need
    pub(crate) fn taken_for(&self, goal: &Goal, kept: &[String], config: &Config) -> Vec<String> {
        self.taken_by(&self.ahead_of(goal, config), goal, kept, config)
    }

    /// Goals that can start or resume as far as resources go, in the order of the line. This ignores the limit.
    pub fn claimable(&self, config: &Config) -> Vec<&Goal> {
        let line = self.in_line(None, config).into_iter();
        let line: Vec<&Goal> = line.map(|(_, goal)| goal).collect();
        let mut ready = Vec::new();
        for (i, goal) in line.iter().enumerate() {
            let kept = goal.holds(config.park_holds);
            if goal.can_have(&self.taken_by(&line[..i], goal, &kept, config)) {
                ready.push(*goal);
            }
        }
        ready
    }

    /// Is there a slot for the goal, or does it not need a free one? It counts all the same once it runs. Of the
    /// urgent goals, only one at a time goes beyond the limit, or that would mean nothing after a few marks.
    pub(crate) fn has_room(&self, goal: &Goal, config: &Config) -> bool {
        let first_urgent = || {
            let mut active = self.goals().iter().filter(|g| g.is_active());
            goal.is_urgent() && !active.any(Goal::is_urgent)
        };
        config.max_parallel > 0
            && (self.active() < config.max_parallel || goal.passes_limit() || first_urgent())
    }

    /// The goal whose worker did not start and has waited long enough for the other attempt. It has kept its slot and its
    /// resources. If the clock was set back, it does not wait for the old time. It does wait for the end of a usage limit.
    pub(crate) fn next_start_again(&self, config: &Config, now: Time) -> Option<&Goal> {
        let is_due = |at: Time| at <= now || at > now + START_AGAIN_SECS;
        self.goals().iter().find(|g| {
            let at = g.failed_start().and_then(|failed| failed.again_at);
            let may = config.max_parallel > 0 || g.has_errand();
            at.is_some_and(is_due) && may && self.limit_for(g, config).is_none()
        })
    }

    /// Forget why the worker of a goal did not start, once it is there or nobody starts it any more.
    pub(crate) fn forget_failed_starts(&mut self) {
        let over = self.goals.iter_mut().filter(|g| g.failed_start().is_none());
        over.for_each(|g| g.del(&["failed_start"]));
    }

    pub(crate) fn next_start(&self, config: &Config) -> Option<&Goal> {
        let ready = self.claimable(config);
        ready.into_iter().find(|g| self.has_room(g, config))
    }

    /// The goals that a round starts if nothing else happens. Found by doing on a copy what a round does.
    pub fn next_round(&self, config: &Config) -> Vec<String> {
        let mut queue = self.clone();
        let mut ids = Vec::new();
        while let Some(id) = queue.next_start(config).map(|g| g.id().to_string()) {
            queue.update(&id, |g| g.set("status", "launching"));
            ids.push(id);
        }
        ids
    }

    /// What a goal waits for that has not started or waits for its turn. Besides what `waiting_on` says, this can be
    /// a slot, room on the disk or the end of a usage limit. It is empty for the goals in `next_round`, which the caller asks for once.
    pub fn waits_for(&self, goal: &Goal, next_round: &[String], config: &Config) -> Vec<Wait> {
        let mut on = self.waiting_on(goal, config);
        let is_new = goal.status() == Status::Pending && self.unmet_after(goal).is_empty();
        if is_new && self.shortage().is_some() {
            on.push(Wait::Disk);
            on = sorted(on);
        }
        let in_turn = is_new || matches!(goal.status(), Status::Waiting { .. });
        if in_turn && self.limit_for(goal, config).is_some() {
            on.push(Wait::UsageLimit);
            on = sorted(on);
        }
        if on.is_empty() && !next_round.iter().any(|id| id == goal.id()) {
            on.push(Wait::Slot);
        }
        on
    }
}
