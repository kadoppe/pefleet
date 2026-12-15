//! A worker has met a usage limit, or carries on after it.

use super::{Work, round::Look};
use crate::effect::{Refusal, What};
use crate::event::{Said, Worker};
use crate::limit::UsageLimit;
use crate::text;

impl Work<'_> {
    /// Has the worker had an answer since it met the limit? Then that is over, for all who wait for the same one.
    pub(super) fn has_answered(&mut self, id: &str, look: &Look) -> Result<bool, Refusal> {
        let Some(limit) = look.goal.usage_limit() else {
            return Ok(false);
        };
        if *look.worker()? == Worker::NoAnswer {
            return Ok(false);
        }
        let answered = look.said()?;
        if !answered.is_some_and(|said| said.is_answer_after(limit.at)) {
            return Ok(false);
        }
        self.limit_is_over(id);
        Ok(true)
    }

    /// The worker of this goal shows it. The others carry on when the round gets to them, and hold up nobody until then.
    pub(super) fn limit_is_over(&mut self, id: &str) {
        let goal = self.goal(id).clone();
        let Some(limit) = goal.usage_limit() else {
            return;
        };
        let now = self.now;
        self.update(id, |g| {
            g.del(&["usage_limit"]);
            // It has gone on without being told.
            if limit.again_at.is_some() {
                g.begin_again(now);
            }
        });
        if limit.over {
            return;
        }
        for other in self.queue.behind_limit(&goal, &limit) {
            self.update(&other, |g| {
                if let Some(mut limit) = g.usage_limit() {
                    limit.over = true;
                    limit.again_at = limit.again_at.map(|_| now);
                    g.set_usage_limit(&limit);
                }
            });
        }
        self.log(format!("INFO {id}: the usage limit is over"));
    }

    /// Does the goal wait for the end of a usage limit? Then nothing else about its worker matters: it cannot carry on,
    /// so it has not stalled, and its time does not run out.
    pub(super) fn at_limit(&mut self, id: &str, look: &Look) -> Result<bool, Refusal> {
        let known = look.goal.usage_limit();
        let worker = look.worker()?;
        if *worker == Worker::NoAnswer {
            return Ok(known.is_some_and(|limit| limit.again_at.is_some()));
        }
        let now = self.now;
        let met = look.said()?;
        if let Some(Said::Limit { at, until }) = met
            && known.as_ref().is_none_or(|known| at > known.at)
        {
            self.meet_limit(id, known, at, until);
            return Ok(true);
        }
        let Some(mut limit) = known else {
            return Ok(false);
        };
        let Some(again_at) = limit.again_at else {
            return Ok(false);
        };
        if again_at > now {
            return Ok(true);
        }
        // If this process ends before the message is sent, the goal runs without one, and the rules about a stall help.
        limit.again_at = None;
        self.update(id, |g| {
            g.begin_again(now);
            g.set_usage_limit(&limit);
        });
        let can_hear = match worker {
            Worker::Idle | Worker::Done => true,
            Worker::Working => look.settled()?,
            _ => false,
        };
        if can_hear {
            self.log(format!(
                "INFO {id}: carrying on, because the usage limit should be over"
            ));
            self.send(id, What::Nudge, text::AFTER_LIMIT);
        }
        // Otherwise it is at work already or at a dialog. The next round judges it like any other.
        Ok(true)
    }

    fn meet_limit(&mut self, id: &str, known: Option<UsageLimit>, at: i64, until: Option<i64>) {
        let now = self.now;
        let goal = self.goal(id);
        let new = || UsageLimit {
            token: goal.text("token").unwrap_or_default().into(),
            agent: self.config.agent.clone(),
            since: now,
            at,
            until: None,
            again_at: None,
            tries: 0,
            over: false,
        };
        let mut limit = match known {
            Some(mut limit) => {
                limit.tries += usize::from(limit.again_at.is_none());
                limit
            }
            None => new(),
        };
        limit.meet(at, until, now);
        self.update(id, |g| {
            g.del(&["nudged_at", "idle_since", "dialog_since", "command_wait"]);
            g.set_usage_limit(&limit);
        });
        let words = limit.in_words(now);
        let goal = self.goal(id).clone();
        if !self.queue.tell_of_limit(&goal, &limit, now) {
            return self.log(format!("INFO {id}: {words}"));
        }
        let text = format!(
            "{words}. No new goal starts with this agent until then, and those that wait go on by themselves. If it ends earlier, use continue on one of them"
        );
        self.log(format!("LIMIT {id}: {text}"));
        self.notify(
            "pefleet: the agents have reached their usage limit".into(),
            format!("{id}: {text}"),
        );
    }

    /// A person lets this goal try before the limit should be over. If its worker gets an answer, all others go on too.
    /// `known` is the limit of the goal itself, from before it got its new token.
    pub(super) fn try_limit(&mut self, id: &str, known: Option<UsageLimit>) {
        let goal = self.goal(id);
        let Some(mut limit) = known.or_else(|| self.queue.limit_for(goal, self.config)) else {
            return;
        };
        limit.token = goal.text("token").unwrap_or_default().into();
        limit.again_at = None;
        self.update(id, |g| g.set_usage_limit(&limit));
    }

    /// Why no worker can start for this goal now, if that is a usage limit
    pub(super) fn held_by_limit(&self, id: &str) -> Option<String> {
        let limit = self.queue.limit_for(self.goal(id), self.config)?;
        Some(limit.in_words(self.now))
    }

    /// Say that the next round does not start a goal yet, if it does not.
    pub(super) fn reply_limit(&mut self, id: &str) {
        if let Some(limit) = self.held_by_limit(id) {
            self.reply(format!("{id}: not before the usage limit is over: {limit}"));
        }
    }

    /// The goal that a person wants to let go on, if it waits for a usage limit
    pub(super) fn waiting_for_reset(&self, id: &str) -> Result<Option<UsageLimit>, Refusal> {
        let Some(goal) = self.queue.goal(id) else {
            return Ok(None);
        };
        let Some(limit) = goal.usage_limit() else {
            return Ok(None);
        };
        if goal.has_errand() {
            return Err(Refusal::no(format!(
                "{id} is on an errand, which goes on by itself after the usage limit. To try now, use continue on a goal that waits for it without an errand"
            )));
        }
        if limit.again_at.is_none() {
            return Err(Refusal::no(format!(
                "{id} is not parked. It is trying already whether the usage limit is over"
            )));
        }
        Ok(Some(limit))
    }
}
