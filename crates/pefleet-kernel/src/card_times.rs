//! How long decisions waited for the person in a period, from the cards and from where goals were. [`crate::insights`]
//! has the rest of what follows from the past.
//!
//! A yes or no at a gate is never in its card, because that is a verdict and not for the agent. So a card about a goal is
//! also answered by what the person does to the goal. The history knows that, and when it was. The time at which a card was
//! closed says little about it: an old card is only closed when somebody runs `pefleet card` the next time.

pub mod action;
pub mod clarification;
use std::cmp::Reverse;
use std::collections::HashMap;

use serde::Serialize;

use crate::cards::{Card, Fit, Stop};
use crate::follow::Next;
use crate::insights::Period;
use crate::past::{Past, Stay};
use crate::queue::Queue;
use crate::status::Time;
use crate::times::State;

/// The cards of one queue, as far as they are still there
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Record {
    /// Cards that were closed before this may be missing. None if no card was ever deleted
    pub since: Option<Time>,
    pub cards: Vec<Kept>,
    pub pending: Vec<action::Pending>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    pub card: Card,
    /// None if it is open
    pub closed_at: Option<Time>,
}

/// What happened counts in the period in which it did, with all of the time that it took, also from before.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct CardInsights {
    pub action: action::Report,
    #[serde(skip_serializing_if = "zero")]
    pub condition_secs: i64,
    #[serde(skip_serializing_if = "zero")]
    pub person_secs: i64,
    #[serde(skip_serializing_if = "zero")]
    pub unknown_secs: i64,
    #[serde(skip_serializing_if = "zero")]
    pub proposal_secs: i64,
    pub written: usize,
    /// How many cards got their first answer
    pub answered: usize,
    /// The part of that without an answer in the card: the goal left the stop because of a decision.
    pub decided: usize,
    /// From the card to its first answer, but not from before the goal was at its gate. None if there was no answer
    pub to_answer: Option<Spread>,
    /// How many cards ended in another way: they were closed, or their goal was removed, for example
    pub unanswered: usize,
    /// The cards without an answer at the end of the period, the oldest first
    pub waiting: Vec<CardWait>,
    /// How many of these were about a goal at a gate where the follower said then that others or the worker had the next
    /// move
    pub unanswered_elsewhere: usize,
    pub without_card: WithoutCard,
    /// How many answers an agent has taken from a card
    pub taken: usize,
    /// From an answer to that. If an answer was taken again by another session, only the last time is known.
    pub to_take: Option<Spread>,
    /// How many answers nobody had taken at the end of the period
    pub not_taken: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Spread {
    /// Of an even number, the middle between the two in the middle
    pub median_secs: i64,
    pub longest_secs: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CardWait {
    pub name: String,
    /// None for a question that is about no goal
    pub goal: Option<String>,
    pub secs: i64,
}

/// Goals at gates about which there was no card. Only the time in the period counts, and no errand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct WithoutCard {
    /// How often a goal was at a gate and had no card until it left, or until the end of the period
    pub gates: usize,
    pub secs: i64,
    pub longest_secs: i64,
    /// How long the others waited until their card was written
    pub before_card_secs: i64,
}

/// A goal was at a gate or parked, from when it came until it left. An errand does not end that.
pub(crate) struct Halt {
    goal: String,
    step: String,
    gate: bool,
    from: Time,
    to: Option<Time>,
    /// What it did last there
    state: State,
    /// When it was at the gate and on no errand
    at_gate: Vec<(Time, Option<Time>)>,
    /// What the follower said there, as in [`Stay::turns`]
    turns: Vec<(Time, Option<Next>)>,
}

/// `stays` are in the order in which they began.
pub(crate) fn halts(stays: &[Stay]) -> Vec<Halt> {
    let mut halts: Vec<Halt> = Vec::new();
    let mut last: HashMap<&str, usize> = HashMap::new();
    for stay in stays {
        let gate = match stay.state {
            State::Gate | State::Errand => true,
            State::Parked => false,
            State::Starting | State::Working | State::Waiting => continue,
        };
        let part = (stay.state == State::Gate).then_some((stay.from, stay.to));
        let before = last.get(stay.goal.as_str()).map(|at| &mut halts[*at]);
        let goes_on = |halt: &&mut Halt| {
            gate && halt.gate
                && halt.step == stay.step
                && halt.state != stay.state
                && halt.to == Some(stay.from)
        };
        if let Some(halt) = before.filter(goes_on) {
            (halt.to, halt.state) = (stay.to, stay.state);
            halt.at_gate.extend(part);
            halt.turns.extend(stay.turns.iter().copied());
            continue;
        }
        last.insert(&stay.goal, halts.len());
        halts.push(Halt {
            goal: stay.goal.clone(),
            step: stay.step.clone(),
            gate,
            from: stay.from,
            to: stay.to,
            state: stay.state,
            at_gate: part.into_iter().collect(),
            turns: stay.turns.clone(),
        });
    }
    halts
}

impl Halt {
    /// Was this card written about it? The goal was there at that moment, or the worker wrote it in the step before, and
    /// the goal came from there without a detour.
    fn has(&self, card: &Card, past: &Past) -> bool {
        let Some(stop) = &card.stop else {
            return false;
        };
        card.goal.as_ref() == Some(&self.goal)
            && self.gate == (stop.why == "gate")
            && (!self.gate || stop.gate.as_ref() == Some(&self.step))
            && match stop.after {
                _ if stop.request.is_some() && card.rest.contains_key("wait_park") => {
                    card.rest["wait_park"].as_i64() == Some(self.from)
                }
                Some(after) => {
                    let mut lines = past.moves.iter();
                    after <= self.from
                        && !lines.any(|line| {
                            line.goal == self.goal
                                && line.event != "fix"
                                && (after + 1..self.from).contains(&line.at)
                        })
                }
                None => {
                    // A better text for such a card keeps the time of the first one, which can be from before the gate.
                    let then = stop.since.map_or(card.asked_at, |at| at.max(card.asked_at));
                    self.from <= then && self.to.is_none_or(|to| then <= to)
                }
            }
    }

    /// Did it end with a decision about the goal? The history does not say whether that was the person, a verdict from
    /// outside, a condition or a follower.
    fn was_decided(&self, past: &Past) -> bool {
        let was = Some(self.state.at(&self.step));
        let mut lines = past
            .moves
            .iter()
            .filter(|line| Some(line.at) == self.to && line.goal == self.goal && line.was == was);
        lines.any(|line| match line.event.as_str() {
            "fix" | "remove" | "park" => false,
            // A gate only opens or sends back. If a follower opens it, the line only says what came next.
            _ if self.gate => true,
            // `continue` is a `reset` if the worker is gone before the first step is over.
            event => ["continue", "accept", "reject", "reset", "done"].contains(&event),
        })
    }

    /// Did the follower say before a time that others or the worker have the next move?
    fn waits_elsewhere(&self, time: Time) -> bool {
        let said = self.turns.iter().rev().find(|(at, _)| *at < time);
        matches!(said, Some((_, Some(Next::Others | Next::Worker))))
    }

    /// How long the goal was at the gate between two times
    fn secs(&self, from: Time, to: Time) -> i64 {
        let parts = self.at_gate.iter().map(|(begin, end)| {
            let end = end.map_or(to, |end| end.min(to));
            (end - from.max(*begin)).max(0)
        });
        parts.sum()
    }
}

/// How a card stopped waiting for the person
enum End {
    Answer(Time),
    Decision(Time),
    Other(Time),
    /// It waits.
    Not,
    /// The goal has moved on, and nobody knows when.
    Unknown,
}

fn end(kept: &Kept, halt: Option<&Halt>, past: &Past, queue: &Queue) -> End {
    let card = &kept.card;
    let left = halt.and_then(|halt| Some((halt, halt.to?)));
    if let Some(first) = card.answers.first() {
        // A view that is behind can still take an answer after that.
        return match left {
            Some((halt, to)) if to < first.at && halt.was_decided(past) => End::Decision(to),
            _ => End::Answer(first.at),
        };
    }
    match (left, kept.closed_at) {
        // A card that is over is closed some time later.
        (Some((halt, to)), closed) if closed.is_none_or(|closed| to <= closed) => {
            match halt.was_decided(past) {
                true => End::Decision(to),
                false => End::Other(to),
            }
        }
        // Its goal has left at some time before that.
        (_, Some(_)) if card.goal.is_some() && halt.is_none() => End::Unknown,
        (_, Some(closed)) => End::Other(closed),
        _ if halt.is_some() => End::Not,
        _ => {
            let goal = card.about().and_then(|goal| queue.goal(goal));
            // Before the goal is at its gate, there is nothing to decide.
            let is_there = card.goal.is_none() || goal.and_then(Stop::of).is_some();
            match is_there && card.fit(goal, None, None) != Fit::Over {
                true => End::Not,
                false => End::Unknown,
            }
        }
    }
}

/// None if cards from this period may be missing
pub(crate) fn find(
    record: &Record,
    halts: &[Halt],
    past: &Past,
    queue: &Queue,
    period: Period,
) -> Option<CardInsights> {
    if record.since.is_some_and(|since| since > period.from) {
        return None;
    }
    let is_in = |at: Time| (period.from..period.to).contains(&at);
    let mut found = CardInsights::default();
    let (mut to_answer, mut to_take) = (Vec::new(), Vec::new());
    // For each halt, when its first card was written
    let mut first_card: HashMap<usize, Time> = HashMap::new();
    let cards = record.cards.iter();
    for kept in cards.filter(|kept| kept.card.asked_at < period.to) {
        let card = &kept.card;
        if card.goal.is_none() && card.rest.contains_key("wait_history") {
            let until = card
                .answers
                .first()
                .map(|a| a.at)
                .or(kept.closed_at)
                .unwrap_or(period.to)
                .min(period.to);
            for (from, to, kind) in intervals(card, period.from.max(card.asked_at), until) {
                use crate::cards::until::Move;
                let total = match kind {
                    Move::Person => &mut found.person_secs,
                    Move::Deferred => &mut found.condition_secs,
                    Move::Unknown => &mut found.unknown_secs,
                    Move::ProposeClose => &mut found.proposal_secs,
                };
                *total += to - from;
            }
        }
        found.written += usize::from(is_in(card.asked_at));
        let at = halts.iter().rposition(|halt| halt.has(card, past));
        if let Some(at) = at {
            let first = first_card.entry(at).or_insert(card.asked_at);
            *first = card.asked_at.min(*first);
        }
        // A card that was there before its goal could not be answered yet.
        let asked = at.map_or(card.asked_at, |at| halts[at].from.max(card.asked_at));
        let ended = match end(kept, at.map(|at| &halts[at]), past, queue) {
            End::Answer(at) | End::Decision(at) | End::Other(at) if at >= period.to => End::Not,
            End::Answer(at) | End::Decision(at) | End::Other(at) if at < period.from => {
                End::Unknown
            }
            ended => ended,
        };
        match ended {
            End::Answer(at) | End::Decision(at) => {
                to_answer.push((at - asked).max(0));
                found.decided += usize::from(matches!(ended, End::Decision(_)));
            }
            End::Other(_) => found.unanswered += 1,
            End::Not if asked >= period.to => {}
            End::Not => {
                let halt = at.map(|at| &halts[at]);
                let elsewhere = halt.is_some_and(|halt| halt.waits_elsewhere(period.to))
                    || intervals(card, asked, period.to)
                        .last()
                        .is_some_and(|(_, _, kind)| {
                            matches!(
                                kind,
                                crate::cards::until::Move::Deferred
                                    | crate::cards::until::Move::ProposeClose
                            )
                        });
                found.unanswered_elsewhere += usize::from(elsewhere);
                found.waiting.push(CardWait {
                    name: card.name.clone(),
                    goal: card.goal.clone(),
                    secs: period.to - asked,
                });
            }
            End::Unknown => {}
        }
        for answer in card.answers.iter().filter(|answer| answer.at < period.to) {
            match answer.taken_at.filter(|at| *at < period.to) {
                Some(at) if is_in(at) => to_take.push((at - answer.at).max(0)),
                Some(_) => {}
                None if kept.closed_at.is_none_or(|at| at >= period.to) => found.not_taken += 1,
                None => {}
            }
        }
    }
    found.waiting.sort_by_key(|wait| Reverse(wait.secs));
    (found.answered, found.taken) = (to_answer.len(), to_take.len());
    (found.to_answer, found.to_take) = (spread(to_answer), spread(to_take));
    for (i, halt) in halts.iter().enumerate() {
        let without = &mut found.without_card;
        match first_card.get(&i) {
            Some(written) => without.before_card_secs += halt.secs(period.from, *written),
            None => {
                let secs = halt.secs(period.from, period.to);
                without.gates += usize::from(secs > 0);
                without.secs += secs;
                without.longest_secs = secs.max(without.longest_secs);
            }
        }
    }
    Some(found)
}

fn spread(mut all: Vec<i64>) -> Option<Spread> {
    all.sort_unstable();
    let (low, high) = (
        all.get((all.len().max(1) - 1) / 2)?,
        all.get(all.len() / 2)?,
    );
    Some(Spread {
        median_secs: low + (high - low) / 2,
        longest_secs: *all.last()?,
    })
}

fn zero(n: &i64) -> bool {
    *n == 0
}

/// Intersect recorded decisions with the actual lifetime. An expired date
/// means the person can decide. An expired remote sample means unknown.
fn intervals(card: &Card, begin: Time, end: Time) -> Vec<(Time, Time, crate::cards::until::Move)> {
    use crate::cards::until::Move;
    let mut out = Vec::new();
    let mut start = begin;
    let mut mode = Move::Unknown;
    let mut expiry = None;
    let mut date = false;
    let mut cut = |at: i64, mode: Move, expiry: Option<Time>, date: bool| {
        let stop = at.min(end);
        let split = expiry.unwrap_or(stop).clamp(start, stop.max(start));
        if start < split {
            out.push((start, split, mode))
        }
        if split < stop {
            out.push((split, stop, if date { Move::Person } else { Move::Unknown }))
        }
        start = start.max(stop);
    };
    if let Some(rows) = card.rest.get("wait_history").and_then(|v| v.as_array()) {
        for row in rows {
            let Some(at) = row[0].as_i64() else { continue };
            cut(at, mode, expiry, date);
            mode = serde_json::from_value(row[1].clone()).unwrap_or(Move::Unknown);
            expiry = row[2].as_i64();
            date = row[3] == true;
        }
    }
    cut(end, mode, expiry, date);
    out
}

pub(super) fn park_turns(record: &Record, stay: &mut Stay, end: Time, past: &Past) {
    use crate::cards::until::Move;
    let stop = stay.to.unwrap_or(end).min(end);
    let Some(halt) = halts(std::slice::from_ref(stay)).pop() else {
        return;
    };
    for kept in &record.cards {
        let card = &kept.card;
        if !halt.has(card, past)
            || !card
                .stop
                .as_ref()
                .is_some_and(|s| s.why == "park" && s.since.is_none_or(|at| at == stay.from))
        {
            continue;
        }
        // An answer ends the previous wait. Only an explicit follow-up
        // starts another one, up to the next reply or closure.
        let until = kept.closed_at.unwrap_or(stop).min(stop);
        let begin = stay.from.max(card.asked_at);
        let mut spans = intervals(
            card,
            begin,
            card.answers.first().map_or(until, |a| a.at.min(until)),
        );
        for (i, answer) in card.answers.iter().enumerate() {
            if let Some(at) = answer.follow_up().and_then(|v| v["at"].as_i64()) {
                let end = card
                    .answers
                    .get(i + 1)
                    .map_or(until, |next| next.at.min(until));
                spans.extend(intervals(card, begin.max(at).max(answer.at), end));
            }
        }
        for (from, to, mode) in spans {
            if mode == Move::Deferred {
                if stay.turns.is_empty() {
                    stay.turns.push((stay.from, None))
                }
                stay.turns.push((from, Some(Next::Others)));
                stay.turns.push((to, None));
            }
        }
    }
    stay.turns.sort_by_key(|(at, _)| *at);
}
