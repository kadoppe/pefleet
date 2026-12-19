//! Repeated trouble in the last observed lifetime of each goal.
use std::collections::BTreeMap;

use crate::times::{Move, State};
use crate::{Queue, Status, Time};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Signal {
    Fix(String),
    Reject,
    Park,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key {
    pub signal: Signal,
    pub index: usize,
    step: String,
}

pub struct Finding {
    pub key: Key,
    pub count: usize,
    pub goals: usize,
    pub removed: bool,
    pub at: Time,
    order: usize,
}

fn evidence(lines: &[&Move]) -> Option<BTreeMap<Key, usize>> {
    let mut counts = BTreeMap::new();
    let mut stay = *lines.first()?;
    if stay.was.is_some()
        || stay.since.is_some()
        || !matches!(stay.event.as_str(), "launch" | "start" | "wait" | "arrive")
    {
        return None;
    }
    let mut last = stay.at;
    let mut resumed = true;
    for &line in &lines[1..] {
        let state = stay.state?;
        if line.at < last
            || line.since != Some(stay.at)
            || line.was.as_deref() != Some(&state.at(&stay.step))
        {
            return None;
        }
        last = line.at;
        let signal = match line.event.as_str() {
            "fix" => {
                if line.state != stay.state || line.index != stay.index || line.step != stay.step {
                    return None;
                }
                line.check
                    .as_ref()
                    .filter(|name| !name.is_empty() && name.len() <= 256)
                    .cloned()
                    .map(Signal::Fix)
            }
            "reject" if state == State::Gate => Some(Signal::Reject),
            "park" if line.state == Some(State::Parked) => {
                let count = resumed;
                resumed = false;
                count.then_some(Signal::Park)
            }
            "launch" | "start" | "wait" | "arrive" | "approve" | "continue" | "accept"
            | "return" | "errand" | "done" | "remove" => None,
            _ => return None,
        };
        if let Some(signal) = signal {
            let source = if signal == Signal::Park { line } else { stay };
            if source.step.len() <= 256 && source.index < source.of {
                let key = Key {
                    signal,
                    index: source.index,
                    step: source.step.clone(),
                };
                *counts.entry(key).or_default() += 1;
            }
        }
        if line.event != "fix" {
            stay = line;
            if matches!(line.state, Some(State::Working | State::Starting)) {
                resumed = true;
            }
        }
    }
    Some(counts)
}

/// Only endings at or after first count. Earlier moves can still explain them.
pub fn findings(moves: &[Move], queue: &Queue, first: usize) -> Vec<Finding> {
    let mut by_goal = BTreeMap::new();
    for (order, line) in moves.iter().enumerate() {
        let (end, lines) = by_goal
            .entry(&line.goal)
            .or_insert((0, Vec::<&Move>::new()));
        if line.was.is_none() || lines.last().is_some_and(|old| old.state.is_none()) {
            lines.clear();
        }
        lines.push(line);
        *end = order;
    }
    let current: BTreeMap<_, _> = queue
        .goals()
        .iter()
        .map(|goal| (goal.id(), goal.status()))
        .collect();
    let mut grouped = BTreeMap::new();
    for (id, (order, lines)) in by_goal {
        let Some(end) = lines.last() else { continue };
        if order < first || end.state.is_some() {
            continue;
        }
        let removed = match (end.event.as_str(), current.get(id.as_str())) {
            ("done", Some(Status::Done { .. })) => false,
            ("remove", None) => true,
            _ => continue,
        };
        let Some(counts) = evidence(&lines) else {
            continue;
        };
        for (key, count) in counts {
            if count < 2 {
                continue;
            }
            let finding = grouped.entry(key.clone()).or_insert(Finding {
                key,
                count: 0,
                goals: 0,
                removed,
                at: end.at,
                order,
            });
            finding.count += count;
            finding.goals += 1;
            if order > finding.order {
                finding.order = order;
                finding.at = end.at;
                finding.removed = removed;
            }
        }
    }
    let mut result: Vec<_> = grouped.into_values().collect();
    // Preserve key order within a step, but never let a check name outrank the step.
    result.sort_by_key(|item| {
        let rank = match item.key.signal {
            Signal::Fix(_) => 0,
            Signal::Reject => 1,
            Signal::Park => 2,
        };
        (
            std::cmp::Reverse((item.order, item.count)),
            rank,
            item.key.index,
        )
    });
    result
}
