//! Timing after a reply. Only a decision carrying its own source can start a chain.
use super::{Halt, Record, Spread, spread};
use crate::insights::Period;
use crate::past::{Past, Stay};
use crate::status::Time;
use crate::times::{Move, State};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq)]
pub struct Pending {
    pub goal: String,
    pub gate: String,
    pub since: Time,
    pub saved_at: Option<Time>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Report {
    pub saved: Counts,
    pub applied: Counts,
    pub saved_to_applied: Interval,
    pub taken_to_applied: Interval,
    pub applied_to_start: Interval,
    pub saved_to_start: Interval,
    pub outstanding: Outstanding,
    pub superseded: usize,
    pub without_start: usize,
    pub unlinked: usize,
    pub partial: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Counts {
    pub operator: usize,
    pub inbox: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Interval {
    pub count: usize,
    pub spread: Option<Spread>,
    pub unknown: usize,
    #[serde(skip)]
    samples: Vec<i64>,
}

impl Interval {
    fn add(&mut self, from: Option<Time>, to: Time) {
        if let Some(t) = from.and_then(|f| to.checked_sub(f)).filter(|t| *t >= 0) {
            self.samples.push(t);
        } else {
            self.unknown += 1
        }
    }
    fn finish(&mut self) {
        self.count = self.samples.len();
        self.spread = spread(std::mem::take(&mut self.samples));
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Outstanding {
    pub take: Wait,
    pub disposition: Wait,
    pub apply: Wait,
    pub start: Wait,
    pub unknown: usize,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Wait {
    pub count: usize,
    pub oldest_secs: Option<i64>,
}
impl Wait {
    fn add(&mut self, from: Time, to: Time) {
        self.count += 1;
        self.oldest_secs = self.oldest_secs.max(to.checked_sub(from));
    }
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Route {
    Operator,
    Inbox,
}

#[derive(Deserialize)]
struct Source {
    route: Route,
    kind: String,
    step: String,
    since: Time,
    saved_at: Option<Time>,
    taken_at: Option<Time>,
}

fn follows(previous: &Move, next: &Move) -> bool {
    previous.at <= next.at
        && next.since == Some(previous.at)
        && next.was == previous.state.map(|s| s.at(&previous.step))
}

impl Source {
    fn matches(&self, lines: &[&Move], mut i: usize) -> bool {
        let decision = lines[i];
        let state = match self.kind.as_str() {
            "gate" => State::Gate,
            "park" => State::Parked,
            _ => return false,
        };
        if !matches!(
            decision.event.as_str(),
            "approve" | "reject" | "accept" | "continue" | "done" | "reset"
        ) || self.since > decision.at
        {
            return false;
        }
        // A return from an errand changes the stay, but keeps the stop.
        loop {
            let line = lines[i];
            if line.was != Some(state.at(&self.step)) {
                return false;
            }
            if line.since == Some(self.since) {
                return true;
            }
            if state != State::Gate
                || i < 2
                || lines[i - 1].event != "return"
                || lines[i - 2].event != "errand"
                || !follows(lines[i - 1], line)
                || !follows(lines[i - 2], lines[i - 1])
            {
                return false;
            }
            i -= 2;
        }
    }
}

enum Start {
    At(Time),
    Waiting,
    None,
    Unknown,
}

fn start(lines: &[&Move], now: &[Stay], end: Time) -> Start {
    let mut current = lines[0];
    match current.state {
        Some(State::Working) => return Start::At(current.at),
        Some(State::Gate) => return Start::None,
        None if current.event == "done" => return Start::None,
        Some(State::Starting | State::Waiting) => {}
        _ => return Start::Unknown,
    }
    for next in &lines[1..] {
        if !follows(current, next) {
            return Start::Unknown;
        }
        if next.at >= end {
            return Start::Waiting;
        }
        if next.step != current.step || next.index != current.index || next.answer_v1.is_some() {
            return Start::Unknown;
        }
        match (next.event.as_str(), next.state) {
            ("start", Some(State::Working)) => return Start::At(next.at),
            ("launch", Some(State::Starting)) | ("wait", Some(State::Waiting)) => current = next,
            _ => return Start::Unknown,
        }
    }
    if now.iter().any(|s| {
        s.goal == current.goal
            && s.step == current.step
            && s.index == current.index
            && Some(s.state) == current.state
            && s.from == current.at
    }) {
        Start::Waiting
    } else {
        Start::Unknown
    }
}

impl Report {
    fn decision(&mut self, source: &Source, lines: &[&Move], now: &[Stay], period: Period) {
        let applied = lines[0].at;
        let saved = source
            .saved_at
            .filter(|t| *t >= source.since && *t <= applied);
        if applied >= period.from {
            self.saved_to_applied.add(saved, applied);
            match source.route {
                Route::Inbox => self.applied.inbox += 1,
                Route::Operator => {
                    self.applied.operator += 1;
                    let take = source.taken_at.filter(|t| saved.is_none_or(|s| *t >= s));
                    self.taken_to_applied.add(take, applied);
                }
            }
        }
        match start(lines, now, period.to) {
            Start::At(t) if t >= period.from => {
                self.applied_to_start.add(Some(applied), t);
                self.saved_to_start.add(saved, t);
            }
            Start::Waiting => self.outstanding.start.add(applied, period.to),
            Start::None if applied >= period.from => self.without_start += 1,
            Start::Unknown
                if applied >= period.from
                    || lines.get(1).is_some_and(|next| next.at >= period.from) =>
            {
                self.applied_to_start.unknown += 1;
                self.saved_to_start.unknown += 1;
            }
            _ => {}
        }
    }
}

pub(crate) fn report(
    record: &Record,
    halts: &[Halt],
    past: &Past,
    now: &[Stay],
    period: Period,
    as_of: Time,
) -> Report {
    let mut r = Report::default();
    let inside = |t| (period.from..period.to).contains(&t);
    let mut goals: HashMap<&str, Vec<&Move>> = HashMap::new();
    let mut seen = std::collections::BTreeSet::new();
    for line in &past.moves {
        if line.event == "fix" {
            continue;
        }
        let key = (
            &line.goal,
            line.at,
            &line.event,
            &line.step,
            line.index,
            &line.was,
            line.since,
            line.state,
        );
        if seen.insert(key) {
            goals.entry(&line.goal).or_default().push(line)
        }
    }
    let mut linked = HashSet::new();
    let mut direct = HashSet::new();
    for (goal, lines) in goals {
        for (i, line) in lines.iter().enumerate() {
            let Some(value) = &line.answer_v1 else {
                continue;
            };
            let Ok(source) = serde_json::from_value::<Source>(value.clone()) else {
                if inside(line.at) {
                    r.unlinked += 1
                }
                continue;
            };
            if !source.matches(&lines, i) {
                if inside(line.at) {
                    r.unlinked += 1
                }
                continue;
            }
            if source.route == Route::Inbox
                && let Some(at) = source
                    .saved_at
                    .filter(|t| *t >= source.since && *t <= line.at)
                && direct.insert((goal, source.since, at))
            {
                r.saved.inbox += usize::from(inside(at));
                if line.at >= period.to && at < period.to {
                    r.outstanding.apply.add(at, period.to)
                }
            }
            if line.at >= period.to {
                continue;
            }
            if source.route == Route::Operator
                && let Some(at) = source.saved_at
            {
                linked.insert((goal, source.since, at));
            }
            r.decision(&source, &lines[i..], now, period);
        }
    }
    for p in &record.pending {
        match p.saved_at {
            Some(at) if at >= p.since => {
                if direct.insert((&p.goal, p.since, at)) {
                    r.saved.inbox += usize::from(inside(at));
                    if at < period.to && period.to == as_of {
                        r.outstanding.apply.add(at, period.to)
                    }
                }
            }
            _ if period.to == as_of => r.outstanding.unknown += 1,
            _ => {}
        }
    }
    let mut replies = HashSet::new();
    for kept in &record.cards {
        let card = &kept.card;
        let Some(goal) = card
            .goal
            .as_deref()
            .filter(|_| card.to.is_none() && !card.answers.is_empty())
        else {
            continue;
        };
        let halt = halts.iter().rev().find(|h| h.has(card, past));
        let since = card
            .stop
            .as_ref()
            .and_then(|s| s.since)
            .or_else(|| halt.map(|h| h.from));
        for (i, a) in card
            .answers
            .iter()
            .enumerate()
            .filter(|(_, a)| a.at < period.to)
        {
            if !replies.insert((goal, since, a.at)) {
                continue;
            }
            r.saved.operator += usize::from(inside(a.at));
            if since.is_some_and(|s| linked.remove(&(goal, s, a.at))) {
                continue;
            }
            if let Some(next) = card.answers.get(i + 1).filter(|n| n.at < period.to) {
                r.superseded += usize::from(inside(next.at));
                continue;
            }
            if let Some(end) = kept.closed_at.filter(|t| *t < period.to) {
                r.unlinked += usize::from(inside(end));
                continue;
            }
            let Some(h) = halt else {
                r.outstanding.unknown += 1;
                continue;
            };
            if let Some(end) = h.to.filter(|t| *t < period.to) {
                r.unlinked += usize::from(inside(end) || inside(a.at));
                continue;
            }
            match a.taken_at.filter(|t| *t < period.to) {
                None => r.outstanding.take.add(a.at, period.to),
                Some(t) if t >= a.at => r.outstanding.disposition.add(t, period.to),
                _ => r.outstanding.unknown += 1,
            }
        }
    }
    for (_, _, t) in linked {
        r.saved.operator += usize::from(inside(t));
        r.partial |= inside(t);
    }
    for interval in [
        &mut r.saved_to_applied,
        &mut r.taken_to_applied,
        &mut r.applied_to_start,
        &mut r.saved_to_start,
    ] {
        interval.finish();
        r.partial |= interval.unknown > 0;
    }
    r.partial |= r.unlinked + r.outstanding.unknown > 0 || !past.holes.is_empty();
    r
}
