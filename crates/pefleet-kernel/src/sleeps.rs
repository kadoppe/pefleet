//! When the machine was asleep. Workers and checks stand still meanwhile, so that time counts for none of their limits.
//!
//! The queue has it in the key `slept`, so that everybody who reads the queue counts the same.

use crate::json::{get, int};
use crate::queue::{Goal, Queue};
use crate::status::Time;
use serde_json::json;

/// The times during which the machine was asleep, as far as anybody noticed
#[derive(Clone, Debug, Default)]
pub struct Sleeps(Vec<(Time, Time)>);

impl Sleeps {
    /// How many seconds the machine was awake between two times
    pub fn awake(&self, from: Time, to: Time) -> i64 {
        let within = |(begin, end): &(Time, Time)| (to.min(*end) - from.max(*begin)).max(0);
        let asleep: i64 = self.0.iter().map(within).sum();
        (to - from - asleep).max(0)
    }

    /// The time from which the machine was awake for so many seconds until `to`
    pub(crate) fn back(&self, to: Time, awake: i64) -> Time {
        let mut sleeps = self.0.clone();
        sleeps.sort_unstable_by_key(|(_, end)| -end);
        let (mut at, mut left) = (to, awake);
        for (begin, end) in sleeps {
            let since = (at - end).max(0);
            if left <= since {
                break;
            }
            left -= since;
            at = at.min(begin);
        }
        at - left
    }
}

impl Queue {
    pub fn sleeps(&self) -> Sleeps {
        let times = self.slept().iter();
        let times = times.map(|sleep| (int(get(sleep, "from")), int(get(sleep, "to"))));
        Sleeps(times.collect())
    }

    /// Nobody knows when exactly the machine slept. It is written down as if it had just woken up: then all of it is
    /// taken from a limit that began before it, and never too little from one that began later.
    ///
    /// Older entries stay as long as there is a request from before they ended. The silence of a worker whose goal is
    /// parked or at a gate matters too, but only up to `silence` seconds.
    pub(crate) fn add_sleep(&mut self, secs: i64, now: Time, silence: i64) {
        let mut entries = self.slept().to_vec();
        let oldest = self.oldest_request();
        let sleeps = self.sleeps();
        entries.retain(|sleep| {
            let end = int(get(sleep, "to"));
            oldest.is_some_and(|oldest| end > oldest) || sleeps.awake(end, now - secs) <= silence
        });
        entries.push(json!({"from": now - secs, "to": now}));
        self.set_slept(entries);
    }

    /// The earliest time from which a limit for a worker or a check counts now
    pub(crate) fn oldest_request(&self) -> Option<Time> {
        self.goals().iter().filter_map(counts_from).min()
    }
}

fn counts_from(goal: &Goal) -> Option<Time> {
    let request = goal.is_busy().then(|| goal.int("started_at"));
    let errand = goal
        .has_errand()
        .then(|| int(get(goal.get("errand"), "at")));
    let check = goal.running_check().map(|check| check.started_at);
    [request, errand, check].into_iter().flatten().min()
}
