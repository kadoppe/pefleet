//! Whether an agent has reached its usage limit. A goal whose worker has met it stays `running` and waits, and no goal
//! starts whose agent would meet the same one.
//!
//! That a limit holds is written down nowhere by itself. It follows from the goals that have met it and have had no
//! answer since, so it ends with them, and no two records can disagree.

use crate::config::Config;
use crate::json::{get, int, items};
use crate::queue::{Goal, Queue};
use crate::status::{Status, Time, Token};
use crate::text::fmt_secs;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The key of a goal, and of the queue
const KEY: &str = "usage_limit";

/// Clocks differ, and an agent that goes on by itself does so first.
const MARGIN_SECS: i64 = 120;
/// Minutes until the next try, by how many have failed. The last one counts for all that follow.
const TRIES_MIN: [i64; 5] = [2, 4, 8, 16, 30];
/// No agent has a limit for longer than a month. A later end is a mistake.
const LONGEST_SECS: i64 = 35 * 24 * 3600;
/// An end that is later by no more than this is no news for a person.
const SAME_END_SECS: i64 = 3600;
/// An agent that tries again by itself counts no tries here.
const TELL_AFTER_SECS: i64 = 30 * 60;
const TELL_AGAIN_SECS: i64 = 24 * 3600;

/// What a goal knows about the limit that its worker has met
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageLimit {
    /// The request that it is about. An older version can leave the record behind.
    pub token: Token,
    /// `Config::agent` at that time
    pub agent: String,
    /// When the goal began to wait
    pub since: Time,
    /// The time of the agent's record. One that is not newer is the one that is known.
    pub at: Time,
    /// When the limit ends, if the agent has said so
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<Time>,
    /// When the worker is told to carry on. None once it was: then the goal is trying.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub again_at: Option<Time>,
    /// How often carrying on has met the limit again
    #[serde(default)]
    pub tries: usize,
    /// Another goal has shown that the limit is over, so this one holds up nobody.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub over: bool,
}

/// Is this time of a record later than now by more than clocks differ? Then it is from before the clock was set back.
pub(crate) fn is_to_come(at: Time, now: Time) -> bool {
    at > now + MARGIN_SECS
}

impl UsageLimit {
    /// The limit as the agent has just recorded it. An end that cannot be right is none.
    pub(crate) fn meet(&mut self, at: Time, until: Option<Time>, now: Time) {
        let possible = |until: &Time| *until > at && *until - at <= LONGEST_SECS;
        let wait = TRIES_MIN[self.tries.min(TRIES_MIN.len() - 1)] * 60;
        self.at = at;
        self.until = until.filter(possible);
        let reset = self.until.map_or(0, |until| until + MARGIN_SECS);
        self.again_at = Some(reset.max(now + wait));
        self.over = false;
    }

    /// Is it time to carry on? Also if the clock was set back, so that `again_at` is later than any limit explains.
    pub(crate) fn is_due(&self, now: Time) -> bool {
        let longest = now + TRIES_MIN[TRIES_MIN.len() - 1] * 60;
        let latest = self
            .until
            .map_or(longest, |until| longest.max(until + MARGIN_SECS));
        self.again_at.is_some_and(|at| at <= now || at > latest)
    }

    /// When it ends, if that is still to come
    fn end(&self, now: Time) -> Option<Time> {
        self.until.filter(|until| *until > now)
    }

    pub fn in_words(&self, now: Time) -> String {
        let reached = "the agent has reached its usage limit";
        let Some(again_at) = self.again_at else {
            return format!("{reached}, and is trying again");
        };
        match self.end(now) {
            _ if self.over => format!("{reached}, which is over now"),
            Some(end) => format!("{reached}, which ends in {}", fmt_secs(end - now)),
            None => {
                let what = match self.until {
                    Some(_) => "which should be over",
                    None => "and does not say until when",
                };
                let next = fmt_secs((again_at - now).max(0));
                format!("{reached}, {what}. The next try is in {next}")
            }
        }
    }
}

/// Was a person told this about the kind of agent that the goal has met the limit with? `kind` is that of a goal
/// without its own.
fn is_about(told: &Value, goal: &Goal, limit: &UsageLimit, kind: &str) -> bool {
    let text = |key| get(told, key).as_str().unwrap_or_default();
    let told_kind = get(told, "agent_kind").as_str().unwrap_or(kind);
    get(told, "agent") == &limit.agent && (told_kind, text("agent_args")) == goal.agent_with(kind)
}

impl Goal {
    /// The limit that the worker has met with its current request, if it has had no answer since
    pub fn usage_limit(&self) -> Option<UsageLimit> {
        let record = self.get(KEY);
        if !record.is_object() || self.check_run().is_some() {
            return None;
        }
        let matters = self.is_busy() || self.status() == Status::Launching;
        let limit = UsageLimit::deserialize(record).ok()?;
        (matters && self.text("token") == Some(&limit.token)).then_some(limit)
    }

    /// The limit if the goal does nothing until it is over
    pub fn waits_for_reset(&self) -> Option<UsageLimit> {
        self.usage_limit()
            .filter(|limit| limit.again_at.is_some() && self.is_busy())
    }

    pub(crate) fn set_usage_limit(&mut self, limit: &UsageLimit) {
        self.set(KEY, json!(limit));
    }

    /// From here on, the worker has the whole time of its request again.
    pub(crate) fn begin_again(&mut self, now: Time) {
        self.set("started_at", now);
        self.set("nudges", 0);
        self.del(&["nudged_at", "idle_since", "dialog_since", "command_wait"]);
    }

    /// The kind of agent and its arguments, with `kind` for a goal without one of its own. A launch writes the kind down,
    /// so only goals that have never been started, or were started by an older version, lack it.
    fn agent_with<'a>(&'a self, kind: &'a str) -> (&'a str, &'a str) {
        let kind = self.text("agent_kind").unwrap_or(kind);
        (kind, self.text("agent_args").unwrap_or_default())
    }

    /// Would a worker that starts now for `other` meet the limit of this goal? Only if it is the same program with the
    /// same arguments: some limits are for one model. `kind` is what a goal without a kind of its own gets.
    fn shares_limit(&self, limit: &UsageLimit, config: &Config, other: &Goal) -> bool {
        let kind = &config.agent_kind;
        limit.agent == config.agent && self.agent_with(kind) == other.agent_with(kind)
    }
}

impl Queue {
    /// The limit that a worker for this goal would meet, as far as other goals show. The one that lasts longest.
    pub fn limit_for(&self, goal: &Goal, config: &Config) -> Option<UsageLimit> {
        let others = self.goals().iter().filter(|g| g.id() != goal.id());
        let limits = others.filter_map(|g| {
            let limit = g.usage_limit().filter(|limit| !limit.over)?;
            g.shares_limit(&limit, config, goal).then_some(limit)
        });
        limits.max_by_key(|limit| limit.again_at)
    }

    /// The longest limit of all that goals wait for
    pub fn longest_limit(&self) -> Option<UsageLimit> {
        let limits = self.goals().iter().filter_map(Goal::waits_for_reset);
        limits.max_by_key(|limit| limit.again_at)
    }

    /// The other goals that wait for the same limit as this one
    pub(crate) fn behind_limit(
        &self,
        goal: &Goal,
        limit: &UsageLimit,
        config: &Config,
    ) -> Vec<String> {
        let others = self.goals().iter().filter(|g| g.id() != goal.id());
        let config = Config {
            agent: limit.agent.clone(),
            ..config.clone()
        };
        let same = others.filter(|g| {
            let own = g.usage_limit();
            own.is_some_and(|own| g.shares_limit(&own, &config, goal))
        });
        same.map(|g| g.id().to_string()).collect()
    }

    /// Does a person have to hear of this limit? If so, that is written down. They hear of each kind of agent once, and
    /// again if it lasts longer than they know. Without an end, only once two tries have failed, because it can be over
    /// in a moment, and then once a day.
    pub(crate) fn tell_of_limit(
        &mut self,
        goal: &Goal,
        limit: &UsageLimit,
        now: Time,
        kind: &str,
    ) -> bool {
        let known = items(get(self.top(KEY), "told"));
        let same = |told: &&Value| is_about(told, goal, limit, kind);
        let last = known.iter().find(same);
        let news = match (last, limit.end(now)) {
            (None, Some(_)) => true,
            (Some(last), Some(end)) => end > int(get(last, "until")) + SAME_END_SECS,
            (last, None) => {
                // The clock can have been set back.
                let lately =
                    |last: &Value| (0..TELL_AGAIN_SECS).contains(&(now - int(get(last, "at"))));
                (limit.tries >= 2 || now - limit.since >= TELL_AFTER_SECS)
                    && !last.is_some_and(lately)
            }
        };
        if !news {
            return false;
        }
        let recent = |told: &&Value| now - int(get(told, "at")) <= LONGEST_SECS;
        let others = known.iter().filter(|told| !same(told)).filter(recent);
        let mut told: Vec<Value> = others.cloned().collect();
        let (kind, args) = goal.agent_with(kind);
        let mut record =
            json!({"agent": limit.agent, "agent_args": args, "at": now, "until": limit.end(now)});
        if !kind.is_empty() {
            record["agent_kind"] = json!(kind);
        }
        told.push(record);
        self.set_top(KEY, Some(json!({"told": told})));
        true
    }

    /// This limit is over, so a person has to hear of the next one.
    pub(crate) fn forget_told(&mut self, goal: &Goal, limit: &UsageLimit, kind: &str) {
        let known = items(get(self.top(KEY), "told"));
        let others = known
            .iter()
            .filter(|told| !is_about(told, goal, limit, kind));
        let others: Vec<Value> = others.cloned().collect();
        if others.len() < known.len() {
            let left = (!others.is_empty()).then(|| json!({"told": others}));
            self.set_top(KEY, left);
        }
    }

    /// Does another goal with the same arguments wait for the end of a limit?
    pub(crate) fn waits_behind_limit(&self, goal: &Goal, kind: &str) -> bool {
        let mut others = self.goals().iter().filter(|g| g.id() != goal.id());
        others.any(|g| g.waits_for_reset().is_some() && g.agent_with(kind) == goal.agent_with(kind))
    }

    /// Forget the limits of requests that are over.
    pub(crate) fn end_limits(&mut self) {
        let ended = self.goals.iter_mut();
        let ended = ended.filter(|g| !g.get(KEY).is_null() && g.usage_limit().is_none());
        ended.for_each(|g| g.del(&[KEY]));
    }
}
