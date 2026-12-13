//! Who is next. All goals that could go on stand in one line, and nobody takes what a goal ahead in it needs.
//! `rules.rs` says what a goal holds and needs by itself.

use crate::config::Config;
use crate::event::Spot;
use crate::json::unique;
use crate::queue::{Goal, Queue};
use crate::status::Status;

/// The place of a goal in the line. The lowest comes first, and within a class, the place in the queue decides.
type Rank = (Class, usize);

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

    /// What is taken until a person acts: what a goal holds at a gate or parked. If its check does not end without
    /// its pefleet, the goal cannot go on either, so that is everything it holds.
    pub(crate) fn holds_for_a_person(&self, park_holds: bool) -> Vec<String> {
        if self.running_check().is_some_and(|check| check.stuck) {
            return self.holds(park_holds);
        }
        match self.status() {
            // Its conditions answer without a person.
            Status::Gate { .. } if self.asks_conditions() => Vec::new(),
            Status::Gate { errand: None, .. } | Status::Park { .. } => {
                self.holds_by_status(park_holds)
            }
            _ => Vec::new(),
        }
    }
}

impl Queue {
    /// The goals that wait for their turn, in this order. If a goal needs something that only a person can free, it
    /// is not in line: nobody knows when that will be, so the others do not keep clear for it. What `moving` holds
    /// does not count there, because it is about to go on.
    fn in_line(&self, moving: Option<&Goal>, park_holds: bool) -> Vec<(Rank, &Goal)> {
        let goals = self.goals().iter();
        let stay = |g: &&Goal| moving.is_none_or(|moving| moving.id() != g.id());
        let stay = goals.clone().filter(stay);
        let blocked: Vec<String> = stay
            .flat_map(|g| g.holds_for_a_person(park_holds))
            .collect();
        let mut line: Vec<(Rank, &Goal)> = goals
            .enumerate()
            .filter(|(_, g)| match g.status() {
                Status::Waiting { .. } => true,
                Status::Pending => self.unmet_after(g).is_empty(),
                _ => false,
            })
            .filter(|(_, g)| g.running_check().is_none() && g.can_have(&blocked))
            .map(|(place, g)| ((g.class(), place), g))
            .collect();
        line.sort_by_key(|(rank, _)| *rank);
        line
    }

    /// `goal` can be a copy that is at another step already. Its place in line depends on that.
    fn ahead_of(&self, goal: &Goal, park_holds: bool) -> Vec<&Goal> {
        let place = self.goals().iter().position(|g| g.id() == goal.id());
        let rank = (goal.class(), place.unwrap_or(usize::MAX));
        let line = self.in_line(Some(goal), park_holds).into_iter();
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

    /// Which of these are in line at the moment and go before a goal wherever it is in the queue: the urgent ones, and
    /// those that are further on
    pub(crate) fn first_all_the_same<'a>(
        &self,
        goal: &Goal,
        among: &'a [String],
        park_holds: bool,
    ) -> (Vec<&'a str>, Vec<&'a str>) {
        let line = self.in_line(None, park_holds);
        let before = among.iter().filter(|id| {
            let mut line = line.iter();
            line.any(|((class, _), g)| g.id() == **id && *class < goal.class())
        });
        let is_urgent = |id: &&str| self.goal(id).is_some_and(Goal::is_urgent);
        before.map(String::as_str).partition(is_urgent)
    }

    /// The first goal ahead in line that needs this resource
    pub(crate) fn turn_before(&self, goal: &Goal, name: &str, park_holds: bool) -> Option<&Goal> {
        let mut ahead = self.ahead_of(goal, park_holds).into_iter();
        ahead.find(|g| g.needs().iter().any(|n| n == name))
    }

    /// The urgent goals that get a resource before this urgent one, which waits for it. Some are not in line yet,
    /// because a person has to free that same resource first. What it has reserved already, nobody gets before it.
    pub(crate) fn urgent_before(&self, goal: &Goal, park_holds: bool) -> Vec<&Goal> {
        let (needs, kept) = (goal.needs(), goal.holds(park_holds));
        let goals = self.goals().iter();
        let blocked = goals.clone().flat_map(|g| g.holds_for_a_person(park_holds));
        let elsewhere: Vec<String> = blocked.filter(|n| !needs.contains(n)).collect();
        let before = goals.take_while(|g| g.id() != goal.id());
        let waits = before.filter(|g| match g.status() {
            Status::Waiting { .. } => true,
            Status::Pending => self.unmet_after(g).is_empty(),
            _ => false,
        });
        waits
            .filter(|g| g.is_urgent() && g.running_check().is_none() && g.can_have(&elsewhere))
            .filter(|g| {
                let mut shared = g.needs().into_iter().filter(|n| needs.contains(n));
                shared.any(|n| !kept.contains(&n))
            })
            .collect()
    }

    /// What the goal cannot have: what others hold, and what goals ahead of it in line need. `kept` is what it
    /// holds already. Keeping is not taking, so nobody ahead has a claim to that.
    pub(crate) fn taken_for(&self, goal: &Goal, kept: &[String], park_holds: bool) -> Vec<String> {
        let ahead = self.ahead_of(goal, park_holds).into_iter();
        let claimed = ahead.flat_map(Goal::needs).filter(|n| !kept.contains(n));
        let held = self.held_except(goal.id(), park_holds);
        unique(held.into_iter().chain(claimed).collect())
    }

    /// Goals that can start or resume as far as resources go, in the order of the line. This ignores the limit.
    pub fn claimable(&self, park_holds: bool) -> Vec<&Goal> {
        let mut claimed: Vec<String> = Vec::new();
        let mut ready = Vec::new();
        for (_, goal) in self.in_line(None, park_holds) {
            let kept = goal.holds(park_holds);
            let needs = goal.needs();
            let passes = needs
                .iter()
                .all(|n| kept.contains(n) || !claimed.contains(n));
            if passes && goal.can_have(&self.held_except(goal.id(), park_holds)) {
                ready.push(goal);
            }
            claimed.extend(needs);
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

    pub(crate) fn next_start(&self, config: &Config) -> Option<&Goal> {
        let ready = self.claimable(config.park_holds);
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
    /// a slot. It is empty for the goals in `next_round`, which the caller asks for once.
    pub fn waits_for(&self, goal: &Goal, next_round: &[String], config: &Config) -> Vec<String> {
        let mut on = self.waiting_on(goal, config.park_holds);
        if on.is_empty() && !next_round.iter().any(|id| id == goal.id()) {
            on.push("slot".into());
        }
        on
    }
}
