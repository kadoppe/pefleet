//! What only a person can do for a goal. This is the one answer for everything that people and programs see. The views
//! choose the words, and whether they show what has to wait for the end of an errand.
//!
//! It is not what the order of goals depends on: `needs_a_person` in `line.rs` asks whether something is taken until a
//! person acts. Who has the next move at a gate is another question too, and `follow.rs` has the answer.

use serde::Serialize;
use serde_json::Value;

use crate::json::{get, items};
use crate::queue::{Goal, Reading};
use crate::status::{Status, Time};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ForPerson {
    pub why: ForWhat,
    /// `None` if nobody knows, and always for `Watch` and `Check`
    pub since: Option<Time>,
    /// The gate at which the goal waits. It is also there if the worker is at a dialog during an errand: the gate still
    /// needs the person after that.
    pub gate: Option<AtGate>,
    /// The errand that the worker is on
    pub errand: Option<OnErrand>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ForWhat {
    /// To answer the worker in its terminal
    Dialog,
    Gate,
    Park,
    /// Parked, but it meets its completion conditions by now
    Ready,
    /// A watcher has found something at a goal that is done, or [could not do its work](Goal::watchers_only_failed). Its
    /// note stays until it finds nothing wrong any more, or until the directory of the goal is gone.
    Watch,
    /// A check does not end, although nobody waits for its answer any more. It keeps its resources. A goal that still needs
    /// the answer is parked for that.
    Check,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AtGate {
    pub name: Option<String>,
    pub since: Option<Time>,
    /// See [`Goal::needs_quick_decision`]
    pub quick: bool,
    /// Since when a person has paused it there. The person can still decide, so it needs them all the same. The views
    /// choose where to show it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paused: Option<Time>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OnErrand {
    /// It writes the card for the gate.
    Card,
    /// It answers a question about the work.
    Question,
    /// It can change the work.
    Repair,
}

impl ForPerson {
    /// Can the person do it now? During an errand, they can only answer its worker.
    pub fn is_now(&self) -> bool {
        self.errand.is_none() || self.why == ForWhat::Dialog
    }
}

impl Goal {
    /// What only a person can do for the goal, as far as the queue says. Nobody can approve a gate before its errand has
    /// ended, so a dialog comes first.
    pub fn for_person(&self) -> Option<ForPerson> {
        let gate = match self.status() {
            // Its conditions answer without a person.
            Status::Gate { since, .. } if !self.asks_conditions() => Some(AtGate {
                name: self.cur_step().map(|gate| gate.name()),
                since,
                quick: self.needs_quick_decision(),
                paused: self.paused_since(),
            }),
            _ => None,
        };
        let (why, since) = match (self.status(), &gate) {
            _ if self.at_dialog().is_some() => (ForWhat::Dialog, self.at_dialog()),
            (_, Some(gate)) => (ForWhat::Gate, gate.since),
            (Status::Park { ready_at, .. }, _) => {
                let why = match ready_at {
                    Some(_) => ForWhat::Ready,
                    None => ForWhat::Park,
                };
                (why, self.time("parked_at"))
            }
            (Status::Done { .. }, _) if self.has_word_of_watchers() => (ForWhat::Watch, None),
            _ if self.has_stuck_check() => (ForWhat::Check, None),
            _ => return None,
        };
        let errand = match self.reading() {
            Some(Reading::Card) => Some(OnErrand::Card),
            Some(Reading::Question) => Some(OnErrand::Question),
            None => self.has_repair().then_some(OnErrand::Repair),
        };
        Some(ForPerson {
            why,
            since,
            gate,
            errand,
        })
    }

    /// Does a watcher that still looks after the goal have something to say?
    fn has_word_of_watchers(&self) -> bool {
        self.watchers_with_word().next().is_some()
    }

    /// The names of the watchers with something to say, as long as any looks after the goal. At a gate, also what stands
    /// for the directory that is gone, with or without watchers.
    pub fn watchers_with_word(&self) -> impl Iterator<Item = &str> {
        let found = self.get("watching").as_object();
        let at_gate = matches!(self.status(), Status::Gate { .. });
        let found = found.filter(|_| at_gate || !self.watchers().is_empty());
        found
            .into_iter()
            .flat_map(|found| found.keys())
            .map(String::as_str)
    }

    /// Do all notes of watchers say that the watcher itself is broken or could not run? Then none has found anything.
    pub fn watchers_only_failed(&self) -> bool {
        let found = self.get("watching").as_object();
        found.is_some_and(|found| !found.is_empty() && found.values().all(is_broken))
    }
}

/// Is the note of a watcher about the watcher itself?
pub(crate) fn is_broken(about: &Value) -> bool {
    // The last one is what the note is about. With a request, something was found that an errand did not fix.
    let told = items(get(about, "told")).last();
    told.is_some_and(|kind| kind == "broken") && get(about, "request").is_null()
}
