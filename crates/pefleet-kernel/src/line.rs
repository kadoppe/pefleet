//! Who is next. All goals that could go on stand in one line, and nobody takes what a goal ahead in it needs.
//! `rules.rs` says what a goal holds and needs by itself.

use crate::config::Config;
use crate::json::unique;
use crate::queue::{Goal, Queue};
use crate::status::Status;

/// Within a class, the place in the queue decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Class {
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

    /// What is taken until a person acts: what a goal holds at a gate or parked, and the resources of a check that
    /// does not end without its pefleet
    fn holds_for_a_person(&self, park_holds: bool) -> Vec<String> {
        let mut names = match self.status() {
            Status::Gate { errand: None, .. } | Status::Park { .. } => {
                self.holds_by_status(park_holds)
            }
            _ => Vec::new(),
        };
        let stuck = self.running_check().filter(|check| check.stuck);
        names.extend(stuck.into_iter().flat_map(|check| check.holds));
        names
    }
}

impl Queue {
    /// The place of a goal in the line. The lowest comes first. `goal` can be a copy that is at another step
    /// already.
    fn rank(&self, goal: &Goal) -> (Class, usize) {
        let class = match goal.status() {
            _ if goal.passes_limit() => Class::Landing,
            Status::Pending => Class::New,
            _ => Class::UnderWay,
        };
        let mut ids = self.goals().iter().map(Goal::id);
        let place = ids.position(|id| id == goal.id());
        (class, place.unwrap_or(usize::MAX))
    }

    /// The goals that wait for their turn, in this order. If a goal needs something that only a person can free, it
    /// is not in line: nobody knows when that will be, so the others do not keep clear for it.
    fn in_line(&self, park_holds: bool) -> Vec<&Goal> {
        let goals = self.goals().iter();
        let blocked: Vec<String> = goals
            .clone()
            .flat_map(|g| g.holds_for_a_person(park_holds))
            .collect();
        let mut line: Vec<&Goal> = goals
            .filter(|g| match g.status() {
                Status::Waiting { .. } => true,
                Status::Pending => self.unmet_after(g).is_empty(),
                _ => false,
            })
            .filter(|g| g.running_check().is_none() && g.can_have(&blocked))
            .collect();
        line.sort_by_key(|g| self.rank(g));
        line
    }

    fn ahead_of(&self, goal: &Goal, park_holds: bool) -> Vec<&Goal> {
        let rank = self.rank(goal);
        let mut line = self.in_line(park_holds);
        line.retain(|g| g.id() != goal.id() && self.rank(g) < rank);
        line
    }

    /// The first goal ahead in line that needs this resource
    pub(crate) fn turn_before(&self, goal: &Goal, name: &str, park_holds: bool) -> Option<&Goal> {
        let mut ahead = self.ahead_of(goal, park_holds).into_iter();
        ahead.find(|g| g.needs().iter().any(|n| n == name))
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
        let can_go = |g: &&Goal| {
            let kept = g.holds(park_holds);
            g.can_have(&self.taken_for(g, &kept, park_holds))
        };
        let line = self.in_line(park_holds).into_iter();
        line.filter(can_go).collect()
    }

    /// Is there a slot for the goal, or does it not need a free one? It counts all the same once it runs.
    fn has_room(&self, goal: &Goal, config: &Config) -> bool {
        config.max_parallel > 0 && (self.active() < config.max_parallel || goal.passes_limit())
    }

    pub(crate) fn next_start(&self, config: &Config) -> Option<&Goal> {
        let ready = self.claimable(config.park_holds);
        ready.into_iter().find(|g| self.has_room(g, config))
    }

    /// What a goal waits for that has not started or waits for its turn. If this is empty, the next round starts it.
    /// Besides what `waiting_on` says, this can be a slot.
    pub fn waits_for(&self, goal: &Goal, config: &Config) -> Vec<String> {
        let mut on = self.waiting_on(goal, config.park_holds);
        if on.is_empty() && !self.starts_in_round(goal.id(), config) {
            on.push("slot".into());
        }
        on
    }

    /// Does a round start this goal, if nothing else happens? Found by doing on a copy what a round does.
    fn starts_in_round(&self, id: &str, config: &Config) -> bool {
        let mut queue = self.clone();
        while let Some(next) = queue.next_start(config).map(|g| g.id().to_string()) {
            if next == id {
                return true;
            }
            queue.update(&next, |g| g.set("status", "launching"));
        }
        false
    }
}
