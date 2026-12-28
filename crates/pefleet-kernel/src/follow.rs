//! Who has the next move at a gate. A program, the follower, knows the service where the work is reviewed, and says it
//! for all goals that are followed at once. This file has the words of its answer, which goals it is asked about, and
//! what the queue keeps of it. The rules are in `decide/follow.rs`.

use crate::config::Config;
use crate::json::{self, get, int, items};
use crate::queue::{Goal, Queue, Reading};
use crate::rules::strings;
use crate::status::{Status, Time};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Milliseconds since boot, including sleep, and the part spent asleep.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    pub total: u64,
    pub sleep: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct Moment {
    pub wall: Time,
    pub sample: Option<Sample>,
}

impl Moment {
    /// A reboot or a change to the wall clock makes the samples incomparable.
    fn slept(self, at: Time, before: Option<Sample>) -> Time {
        let (Some(old), Some(new)) = (before, self.sample) else {
            return 0;
        };
        let Some(elapsed) = new.total.checked_sub(old.total) else {
            return 0;
        };
        let delta = new.sleep.saturating_sub(old.sleep);
        let wall = self.wall.saturating_sub(at);
        if wall < 0
            || old.sleep > old.total
            || new.sleep > new.total
            || wall.abs_diff((elapsed / 1000) as i64) > 2
            || delta > elapsed.saturating_add(1)
        {
            return 0;
        }
        ((delta / 1000) as i64).min(wall)
    }
}

/// Why a gate is hidden or has come back to the person.
pub enum Gate {
    Deferred(Turn),
    Visible,
    Expired,
    Failed { retried: bool },
}

/// Zero means poll every round. Allow for the time taken by a single call.
pub fn fresh(at: Time, now: Time, interval: Time) -> bool {
    fresh_age(at, now.saturating_sub(at), interval)
}

fn fresh_age(at: Time, age: Time, interval: Time) -> bool {
    at > 0 && (0..interval.saturating_mul(2).max(30)).contains(&age)
}

/// Who has the next move
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Next {
    /// Whoever runs the queue, for something other than the last step
    You,
    /// Only the merge is missing.
    Merge,
    /// Nothing more will happen there.
    Over,
    /// Somebody else, or a machine
    Others,
    /// Something is broken that the worker can repair.
    Worker,
}

impl Next {
    pub fn word(self) -> &'static str {
        match self {
            Next::You => "you",
            Next::Merge => "merge",
            Next::Over => "over",
            Next::Others => "others",
            Next::Worker => "worker",
        }
    }

    pub(crate) fn of(word: &str) -> Option<Next> {
        [
            Next::You,
            Next::Merge,
            Next::Over,
            Next::Others,
            Next::Worker,
        ]
        .into_iter()
        .find(|next| next.word() == word)
    }

    /// Does a person hear of news with this move?
    pub(crate) fn tells(self) -> bool {
        matches!(self, Next::You | Next::Merge | Next::Over)
    }
}

/// Who has the next move at a gate, as far as anybody can tell
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Turn {
    Person,
    /// Only the merge is missing.
    Merge,
    Others,
    Worker,
    /// The follower has not answered yet about this stop.
    Unknown,
}

/// What the follower says about one goal
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Move {
    pub goal: String,
    /// `None`: there is nothing to follow for this goal.
    pub next: Option<Next>,
    pub text: String,
    pub url: Option<String>,
    /// Names for what is new in it. A person hears of each one once for each stop.
    pub news: Vec<String>,
    /// With `over`: the commit of the branch of the goal that was found to be merged
    pub commit: Option<String>,
}

/// A goal that the follower was asked about, with the `gate_since` of its stop
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Asked {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan: Option<u64>,
    pub goal: String,
    pub since: Value,
}

/// The longest text that is kept of an answer
pub const TEXT_MAX: usize = 200;

/// A text of the follower as the queue keeps it: on one line, without control characters, and not longer than
/// [`TEXT_MAX`] characters
pub fn clean(text: &str) -> String {
    let text = text.chars().map(|c| if c.is_control() { ' ' } else { c });
    let text: String = text.take(TEXT_MAX).collect();
    text.trim().into()
}

/// What the queue keeps of the last answer about a goal at its current stop
#[derive(Clone, Debug, PartialEq)]
pub struct NextMove {
    /// `None` if there is nothing to follow
    pub next: Option<Next>,
    pub text: String,
    pub url: Option<String>,
    /// Since when `next` is this
    pub since: Time,
    /// When the follower last said it
    pub at: Time,
    sample: Option<Sample>,
    /// Awake age by start time. Keep the underlying wait when a resource wait temporarily takes precedence.
    worker_wait: Vec<(Time, Time)>,
    /// True until reserved, false while the single retry is outstanding.
    pub(crate) retry: Option<bool>,
    /// Only for a synthetic null. The flag records whether a retry was made.
    failed: Option<bool>,
    /// With `over`: why the gate has not opened by itself, if it could have
    pub held: Option<String>,
}

impl NextMove {
    pub fn age(&self, now: Moment) -> Time {
        now.wall
            .saturating_sub(self.at)
            .saturating_sub(now.slept(self.at, self.sample))
    }

    pub(crate) fn woke(&self, now: Moment) -> bool {
        now.slept(self.at, self.sample) > 0
    }
}

impl Goal {
    /// Is the follower asked about this goal? It is at a gate whose conditions are not being asked, and no step after
    /// the gate may push. Before such a step, the pull requests are not what the person is asked about. Nor are they at a
    /// gate that is only for questions.
    pub fn is_followed(&self) -> bool {
        if self.at_no_pr() {
            return false;
        }
        if !matches!(self.status(), Status::Gate { .. }) || self.asks_conditions() {
            return false;
        }
        // A person has paused it: nothing tells news about it, and its gate does not open after a merge.
        if self.paused_since().is_some() {
            return false;
        }
        if self.cur_step().is_some_and(|gate| gate.is_only_if_asked()) {
            return false;
        }
        let later = (self.step_idx() + 1..self.step_count()).filter_map(|i| self.step(i));
        !later.into_iter().any(|step| step.flag("push"))
    }

    /// The record of the last answer, if it is about the current stop. An older pefleet can have left one of another.
    pub(crate) fn next_move_record(&self) -> Option<&Value> {
        let record = self.get("next_move");
        let current = record.is_object()
            && matches!(self.status(), Status::Gate { .. })
            && json::same(get(record, "gate_since"), self.get("gate_since"));
        current.then_some(record)
    }

    /// The last answer of the follower at this stop, if it is followed. `None` if there is none yet, also without the
    /// setting.
    pub fn next_move(&self, config: &Config) -> Option<NextMove> {
        if !config.follows || !self.is_followed() {
            return None;
        }
        let record = self.next_move_record()?;
        if !config.follow_source.is_empty() && get(record, "source") != &config.follow_source {
            return None;
        }
        let text = |key| get(record, key).as_str().map(String::from);
        Some(NextMove {
            next: text("next").as_deref().and_then(Next::of),
            text: text("text").unwrap_or_default(),
            url: text("url"),
            since: int(get(record, "since")),
            at: int(get(record, "at")),
            sample: serde_json::from_value(get(record, "sample").clone()).ok(),
            worker_wait: serde_json::from_value(get(record, "worker_wait").clone())
                .unwrap_or_default(),
            retry: get(record, "retry").as_bool(),
            failed: get(record, "failed").as_bool(),
            held: text("held").filter(|_| config.follow_approves),
        })
    }

    /// Who has the next move. `None` without a follower, and for a goal that is not at a gate whose conditions have
    /// answered. An errand that only reads does not change it.
    pub fn turn(&self, config: &Config) -> Option<Turn> {
        let at_gate = matches!(self.status(), Status::Gate { .. }) && !self.asks_conditions();
        if !config.follows || !at_gate {
            return None;
        }
        if self.has_repair() {
            return Some(Turn::Worker);
        }
        if !self.is_followed() {
            return Some(Turn::Person);
        }
        let Some(known) = self.next_move(config) else {
            return Some(Turn::Unknown);
        };
        Some(match known.next {
            None | Some(Next::You | Next::Over) => Turn::Person,
            Some(Next::Merge) => Turn::Merge,
            Some(Next::Others) => Turn::Others,
            Some(Next::Worker) => Turn::Worker,
        })
    }

    /// Who else has the next move at the gate, `Others` or `Worker`. `None` if that is not sure, and also if pefleet
    /// itself has something for a person, which the follower does not know: a watcher has asked for them, its errand has
    /// not helped, or a later step wants somebody to look again. An errand goes before these.
    pub fn waits_elsewhere(&self, config: &Config, now: Moment) -> Option<Turn> {
        match self.gate_wait(config, now) {
            Gate::Deferred(turn) => Some(turn),
            _ => None,
        }
    }

    pub fn gate_wait(&self, config: &Config, now: Moment) -> Gate {
        let Some(turn) = self.turn(config) else {
            return Gate::Visible;
        };
        if self.has_repair() {
            return Gate::Deferred(turn);
        }
        let watching = self.get("watching").as_object();
        let mut found = watching.into_iter().flat_map(|found| found.values());
        let has_note = found.any(|about| !get(about, "note").is_null());
        let needs_person = has_note
            || self.look_again().is_some()
            || self.card_failure().is_some()
            || self.question_failure().is_some()
            || self.has_stuck_check()
            || self.at_dialog().is_some();
        if needs_person {
            return Gate::Visible;
        }
        let Some(known) = self.next_move(config) else {
            return Gate::Visible;
        };
        if let Some(retried) = known.failed {
            return Gate::Failed { retried };
        }
        if !matches!(turn, Turn::Others | Turn::Worker) {
            return Gate::Visible;
        }
        if !fresh_age(known.at, known.age(now), config.watch_secs) {
            return Gate::Expired;
        }
        if turn == Turn::Worker
            && self
                .worker_wait(&known, now)
                .all(|(_, age)| age > config.watch_secs.saturating_mul(3))
        {
            return Gate::Visible;
        }
        Gate::Deferred(turn)
    }

    /// A repeated worker answer must not restart the time allowed to send an errand.
    pub(crate) fn worker_wait<'a>(
        &self,
        known: &'a NextMove,
        now: Moment,
    ) -> impl Iterator<Item = (Time, Time)> + 'a {
        let errands = items(self.get("errands")).iter();
        let errands = errands.filter(|errand| Reading::of(errand).is_none());
        let ended = errands.filter_map(|errand| get(errand, "ended_at").as_i64());
        // It is set with each look, and an errand that waits for a resource stays there only as long as somebody looks.
        let waited = *self.get("errand_wait") == true;
        let waited = waited.then(|| self.int("watched_at"));
        let base = ended.max().unwrap_or(known.since).max(known.since);
        let since_answer = known.age(now).max(0);
        std::iter::once(base)
            .chain(waited.filter(|at| *at > base))
            .map(move |start| {
                let wall = now.wall.saturating_sub(start).max(0);
                let age = known
                    .worker_wait
                    .iter()
                    .find(|(at, _)| *at == start)
                    .map_or_else(|| known.at.saturating_sub(start).max(0), |(_, age)| *age);
                (start, age.saturating_add(since_answer).min(wall))
            })
    }

    /// The news that a person has heard of at this stop
    pub(crate) fn told(&self) -> Vec<String> {
        let record = self.next_move_record();
        let told = record.map(|record| get(record, "told"));
        told.map_or(Vec::new(), |told| strings(told).collect())
    }
}

impl Queue {
    /// The goals that the follower is asked about
    pub fn followed(&self) -> impl Iterator<Item = &Goal> {
        self.goals.iter().filter(|goal| goal.is_followed())
    }

    /// When the follower was last asked, and why it was broken the last time, if it was
    pub fn follow_record(&self) -> (Option<Time>, Option<String>) {
        let record = self.top("follow");
        let at = get(record, "at").as_i64();
        let broken = get(record, "broken").as_str().map(String::from);
        (at, broken)
    }

    /// Is it time for the regular batch, independently of early retries?
    pub fn follow_due(&self, config: &Config, now: Time) -> bool {
        if !config.follows || self.followed().next().is_none() {
            return false;
        }
        match self.follow_record().0 {
            // The clock can have been set back.
            Some(at) => !(0..config.watch_secs).contains(&(now - at)),
            None => true,
        }
    }
}
