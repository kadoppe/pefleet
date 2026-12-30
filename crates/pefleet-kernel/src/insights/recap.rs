//! Current stops and the last significant changes in a period. Only the queue can ask for a decision.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use super::{Period, places};
use crate::follow::Turn;
use crate::past::Past;
use crate::times::{Move, State};
use crate::{Config, ForPerson, ForWhat, Queue, Status, Time};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Decision,
    Paused,
    Waiting,
    #[default]
    Changes,
}

#[derive(Default)]
pub struct Row<'a> {
    pub id: &'a str,
    pub group: Group,
    pub need: Option<ForPerson>,
    pub turn: Option<Turn>,
    pub answered: bool,
    pub last: Option<&'a Move>,
    pub gate: Option<&'a str>,
    pub done: Option<Time>,
    pub from_queue: bool,
    pub removed: bool,
    pub previous_done: Option<Time>,
    pub conflict: bool,
}

impl<'a> Row<'a> {
    fn record(&mut self, line: &'a Move) {
        if self.last.is_some_and(|last| last.event == "remove") && line.event != "remove" {
            // A new goal under the same name.
            self.gate = None;
            self.previous_done = self.done.take();
        }
        if line.state == Some(State::Gate) {
            self.gate = Some(&line.step);
        } else if let Some(gate) = line.was.as_deref().and_then(|s| s.strip_suffix("/gate")) {
            self.gate = Some(gate);
        }
        match line.event.as_str() {
            "done" => self.done = Some(line.at),
            "remove" => self.removed = true,
            _ => {}
        }
        self.last = Some(line);
    }

    pub fn changed(&self) -> bool {
        self.last.is_some() || self.done.is_some()
    }

    fn order(&self) -> (Group, Option<Time>, bool, Reverse<Option<Time>>, &'a str) {
        let since = self
            .need
            .as_ref()
            .map(|need| need.since.unwrap_or(Time::MAX));
        let latest = self.last.map(|m| m.at).max(self.done);
        (
            self.group,
            since,
            self.done.is_none(),
            Reverse(latest),
            self.id,
        )
    }
}

pub struct Recap<'a> {
    pub rows: Vec<Row<'a>>,
    pub gap: bool,
}

/// `answered` contains only verdicts for the exact stop in this snapshot.
pub fn find<'a>(
    past: &'a Past,
    queue: &'a Queue,
    config: &Config,
    period: Period,
    now: crate::follow::Moment,
    answered: &BTreeSet<&str>,
) -> Recap<'a> {
    let mut rows = BTreeMap::new();
    let mut gap = !places(past, queue, config, period, now.wall)
        .holes
        .is_empty();
    let within = |at| (period.from..=period.to).contains(&at);
    let mut latest = BTreeMap::new();
    for line in &past.moves {
        let id = line.goal.as_str();
        if line.event != "fix" {
            latest.insert(id, line);
        }
        if !within(line.at) {
            continue;
        }
        match line.event.as_str() {
            "launch" | "start" | "arrive" | "park" | "approve" | "reject" | "continue"
            | "accept" | "fix" | "reset" | "done" | "remove" => {}
            "wait"
                if line.was.as_deref().is_some_and(|was| {
                    was.rsplit_once('/')
                        .is_some_and(|(step, _)| step != line.step)
                }) => {}
            _ => continue,
        }
        rows.entry(id)
            .or_insert_with(|| Row {
                id,
                ..Row::default()
            })
            .record(line);
    }
    for goal in queue.goals() {
        let id = goal.id();
        let need = goal.for_person();
        let done = match goal.status() {
            // A manual mark leaves done_at missing or from a previous run.
            Status::Done { at, .. } => at
                .max(goal.time("marked_by_human_at"))
                .filter(|at| within(*at)),
            _ => None,
        };
        if need.is_none() && done.is_none() {
            continue;
        }
        let row = rows.entry(id).or_insert_with(|| Row {
            id,
            ..Row::default()
        });
        if done.is_some() && done != row.done {
            row.done = done;
            row.from_queue = true;
            gap = true;
        }
        let Some(need) = need else { continue };
        if need.why == ForWhat::Gate {
            row.turn = goal.waits_elsewhere(config, now);
            row.answered = answered.contains(id);
            // A later departure with no matching arrival can mean that the snapshot is stale.
            row.conflict = latest.get(id).is_some_and(|line| {
                need.since.is_some_and(|at| line.at >= at)
                    && matches!(
                        line.event.as_str(),
                        "approve" | "reject" | "done" | "remove" | "reset" | "start" | "park"
                    )
                    && line.state != Some(State::Gate)
            });
            gap |= row.conflict;
        }
        row.group = if need.why == ForWhat::Gate && goal.paused_since().is_some() {
            Group::Paused
        } else if row.turn.is_some() || !need.is_now() || row.answered || row.conflict {
            Group::Waiting
        } else {
            Group::Decision
        };
        row.need = Some(need);
    }
    let mut rows: Vec<_> = rows.into_values().collect();
    rows.sort_by_key(Row::order);
    Recap { rows, gap }
}
