//! Who waits for what, and what is at the end of that: which goal holds up which others, and what most of them wait
//! for. This is only for people who look at the queue. No decision depends on it.
//!
//! People also look at a queue that `check` refuses, for example with a cycle in it. So nothing here relies on a sound
//! one.

use std::collections::{HashMap, HashSet};
use std::fmt;

use crate::config::Config;
use crate::json::{items, text};
use crate::queue::{Goal, Queue};
use crate::rules::dependency;
use crate::status::{Status, Time};
use serde::{Serialize, Serializer};
use serde_json::{Value, json};

/// Something that a goal waits for. As a text, this is what `list` and the log say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wait {
    /// A dependency: `ID` or `ID@STEP`
    After(String),
    /// Others hold it.
    Resource { name: String, held_by: Vec<String> },
    /// The resource is free, but this goal needs it too and is ahead in line.
    Turn { name: String, ahead: String },
    /// Only a slot is missing.
    Slot,
    /// A check of the goal itself has not ended yet.
    Check,
    /// There is too little room on a disk to start it.
    Disk,
    /// Its agent has reached a usage limit.
    UsageLimit,
}

impl fmt::Display for Wait {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Wait::After(dep) => write!(f, "after:{dep}"),
            Wait::Resource { name, .. } => write!(f, "res:{name}"),
            Wait::Turn { ahead, .. } => write!(f, "turn:{ahead}"),
            Wait::Slot => f.write_str("slot"),
            Wait::Check => f.write_str("check"),
            Wait::Disk => f.write_str("disk"),
            Wait::UsageLimit => f.write_str("usage-limit"),
        }
    }
}

impl Wait {
    /// The goals that have to do something first
    pub fn goals(&self) -> Vec<&str> {
        match self {
            Wait::After(dep) => vec![dependency(dep).0],
            Wait::Resource { held_by, .. } => held_by.iter().map(String::as_str).collect(),
            Wait::Turn { ahead, .. } => vec![ahead],
            Wait::Slot | Wait::Check | Wait::Disk | Wait::UsageLimit => Vec::new(),
        }
    }
}

/// This is in what `pefleet state` prints, so docs/STABILITY.md promises the keys.
impl Serialize for Wait {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        let (kind, resource, step) = match self {
            Wait::After(dep) => ("after", None, dependency(dep).1),
            Wait::Resource { name, .. } => ("resource", Some(name), None),
            Wait::Turn { name, .. } => ("turn", Some(name), None),
            Wait::Slot => ("slot", None, None),
            Wait::Check => ("check", None, None),
            Wait::Disk => ("disk", None, None),
            Wait::UsageLimit => ("usage_limit", None, None),
        };
        json!({"kind": kind, "resource": resource, "goals": self.goals(), "step": step})
            .serialize(to)
    }
}

/// In the order of their texts, as people get them
pub(crate) fn sorted(mut waits: Vec<Wait>) -> Vec<Wait> {
    waits.sort_by_key(Wait::to_string);
    waits
}

/// Each text once: a goal can wait for its turn behind the same one for two resources.
pub fn in_words(waits: &[Wait]) -> String {
    let mut words: Vec<String> = waits.iter().map(Wait::to_string).collect();
    words.dedup();
    words.join(",")
}

/// What has to happen in the end before a goal can go on
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Root<'a> {
    Slot,
    /// Goals at work have these resources.
    Resources(Vec<&'a str>),
    /// Only a person can let this goal go on, or its worker is at a dialog.
    Person(&'a str),
}

/// What all goals of a queue wait for, from one look at it
pub struct Waits<'a> {
    queue: &'a Queue,
    /// For each goal, in the order of the queue. Nothing for those that do not wait for their turn
    on: Vec<Vec<Wait>>,
    /// For each goal that others wait for, where those are in the queue
    behind: HashMap<String, Vec<usize>>,
}

/// What most goals in line wait for
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Bottleneck {
    /// `resource`, `person` or `slot`
    pub kind: &'static str,
    /// The resource, or the goal that needs a person. None for a slot
    pub name: Option<String>,
    /// The goals that wait for it, in the order of the queue
    pub goals: Vec<String>,
    /// When the third of them began to wait
    pub since: Time,
}

/// A kind of bottleneck and its name
type End<'a> = (&'static str, Option<&'a str>);

/// So many goals have to wait for the same before it counts as a bottleneck, and for so many seconds
const JAM: usize = 3;
const JAM_SECS: i64 = 300;

impl Queue {
    pub fn waits(&self, config: &Config) -> Waits<'_> {
        let next_round = self.next_round(config);
        let on = |goal: &Goal| match goal.status() {
            Status::Pending | Status::Waiting { .. } => self.waits_for(goal, &next_round, config),
            _ => Vec::new(),
        };
        let on: Vec<Vec<Wait>> = self.goals().iter().map(on).collect();
        let mut behind: HashMap<String, Vec<usize>> = HashMap::new();
        for (place, waits) in on.iter().enumerate() {
            for id in waits.iter().flat_map(Wait::goals) {
                behind.entry(id.into()).or_default().push(place);
            }
        }
        Waits {
            queue: self,
            on,
            behind,
        }
    }
}

impl<'a> Waits<'a> {
    /// All goals with what they wait for. That is empty if a goal has nothing to wait for, or goes on in the next round.
    pub fn all(&self) -> impl Iterator<Item = (&'a Goal, &[Wait])> {
        self.queue
            .goals()
            .iter()
            .zip(self.on.iter().map(Vec::as_slice))
    }

    fn of(&self, id: &str) -> Option<(&'a Goal, &[Wait])> {
        self.all().find(|(goal, _)| goal.id() == id)
    }

    /// Count a goal once even when it needs two resources of this holder.
    pub fn directly_blocked(&self, id: &str) -> usize {
        let mut places = self.behind.get(id).cloned().unwrap_or_default();
        places.dedup();
        places
            .into_iter()
            .filter(|&i| {
                self.on[i].iter().any(|w|
            matches!(w, Wait::Resource { held_by, .. } if held_by.iter().any(|h| h == id))
        )
            })
            .count()
    }

    /// The goals that cannot go on before this one does, also because of others in between. Slots do not count.
    pub fn holds_up<'b>(&'b self, id: &'b str) -> Vec<&'b str> {
        let mut seen = HashSet::from([id]);
        let mut found = Vec::new();
        let mut next = vec![id];
        while let Some(id) = next.pop() {
            for &place in self.behind.get(id).into_iter().flatten() {
                let goal = self.queue.goals()[place].id();
                if seen.insert(goal) {
                    found.push((place, goal));
                    next.push(goal);
                }
            }
        }
        found.sort_unstable();
        found.into_iter().map(|(_, goal)| goal).collect()
    }

    /// Follow what a goal waits for from holder to holder, up to one that does not wait. None if the goal does not wait,
    /// waits for another one to get to a step, or only for its own check, for room on the disk or for a usage limit.
    pub fn root(&self, id: &str) -> Option<Root<'_>> {
        let (_, on) = self.of(id)?;
        if on.iter().any(|wait| matches!(wait, Wait::After(_))) {
            return None;
        }
        self.root_past(id, &mut Vec::new())
    }

    /// `seen` ends a circle.
    fn root_past<'b>(&'b self, id: &str, seen: &mut Vec<String>) -> Option<Root<'b>> {
        if seen.iter().any(|seen| seen == id) {
            return None;
        }
        seen.push(id.into());
        let (_, on) = self.of(id)?;
        let mut worst = None;
        for wait in on {
            let next = match wait {
                Wait::Slot => Some(Root::Slot),
                Wait::Resource { name, held_by } => {
                    let mut roots: Vec<Root> = held_by
                        .iter()
                        .filter_map(|holder| self.behind(holder, name, seen))
                        .collect();
                    // Somebody at work lets go of it sooner than a person.
                    roots.sort_by_key(|root| matches!(root, Root::Person(_)));
                    roots.into_iter().next()
                }
                Wait::Turn { name, ahead } => self.behind(ahead, name, seen),
                Wait::After(_) | Wait::Check | Wait::Disk | Wait::UsageLimit => None,
            };
            worst = match (worst, next) {
                (Some(Root::Resources(mut all)), Some(Root::Resources(more))) => {
                    all.extend(more);
                    all.sort_unstable();
                    all.dedup();
                    Some(Root::Resources(all))
                }
                // The goal needs all of it, so what takes longest counts.
                (person @ Some(Root::Person(_)), _) | (_, person @ Some(Root::Person(_))) => person,
                (resources @ Some(Root::Resources(_)), _) => resources,
                (before, next) => next.or(before),
            };
        }
        worst
    }

    /// What a resource waits for that this goal has, or gets before others
    fn behind<'b>(&'b self, id: &str, name: &'b str, seen: &mut Vec<String>) -> Option<Root<'b>> {
        match self.of(id)? {
            (goal, _) if goal.needs_a_person() || goal.at_dialog().is_some() => {
                Some(Root::Person(goal.id()))
            }
            // Its own check ends without anybody else.
            (_, on) if on.iter().all(|wait| *wait == Wait::Check) => {
                Some(Root::Resources(vec![name]))
            }
            _ => self.root_past(id, seen),
        }
    }

    /// What most goals in line wait for, if that is worth a word: at least three goals and more than half of those that
    /// wait, and three of them for some minutes. Goals that come after another one are not in line,
    /// and neither are those that cannot start for lack of disk space or because of a usage limit. Nobody knows since
    /// when a goal waits that has not started, so it counts only for the number.
    pub fn bottleneck(&self, now: Time) -> Option<Bottleneck> {
        let is_out = |on: &[Wait]| {
            let mut on = on.iter();
            on.any(|wait| matches!(wait, Wait::After(_) | Wait::Disk | Wait::UsageLimit))
        };
        let line = self.all().filter(|(_, on)| !on.is_empty() && !is_out(on));
        let line: Vec<&Goal> = line.map(|(goal, _)| goal).collect();
        let mut groups: Vec<(End, Vec<&Goal>)> = Vec::new();
        for goal in &line {
            let ends = match self.root(goal.id()) {
                Some(Root::Slot) => vec![("slot", None)],
                Some(Root::Person(id)) => vec![("person", Some(id))],
                Some(Root::Resources(names)) => {
                    let names = names.into_iter();
                    names.map(|name| ("resource", Some(name))).collect()
                }
                None => Vec::new(),
            };
            for end in ends {
                match groups.iter_mut().find(|(other, _)| *other == end) {
                    Some((_, goals)) => goals.push(goal),
                    None => groups.push((end, vec![goal])),
                }
            }
        }
        // Of two resources that the same goals wait for, the one that more steps need
        let size = |((_, name), goals): &(End, Vec<&Goal>)| {
            (goals.len(), name.map_or(0, |name| self.steps_with(name)))
        };
        let ((kind, name), goals) = groups.into_iter().max_by_key(size)?;
        let began = goals.iter().filter_map(|goal| goal.times(now).now?.since);
        let mut began: Vec<Time> = began.collect();
        began.sort_unstable();
        let since = *began.get(JAM - 1)?;
        (goals.len() * 2 > line.len() && now - since >= JAM_SECS).then(|| Bottleneck {
            kind,
            name: name.map(String::from),
            goals: goals.iter().map(|goal| goal.id().into()).collect(),
            since,
        })
    }

    /// How many steps of goals that are not done name this resource
    fn steps_with(&self, name: &str) -> usize {
        let open = self.queue.goals().iter();
        let open = open.filter(|goal| !matches!(goal.status(), Status::Done { .. }));
        let steps = open.flat_map(|goal| (0..goal.step_count()).filter_map(|i| goal.step(i)));
        let names = |resources: &Value| items(resources).iter().any(|r| text(r) == name);
        steps.filter(|step| names(step.get("resources"))).count()
    }
}
