//! `queue.json` and its goals. The JSON itself is kept, so that nothing gets lost that this version does not
//! know, or that only an earlier state needed. The types here are views of it.

use crate::config::Config;
use crate::json::{self, Map, get, int, items, truthy};
use crate::status::{
    CheckRun, Conditions, Delivery, Errand, FailedStart, ParkedBy, Phase, Request, Status, Time,
};
use crate::text::QUICK_DECISION;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::borrow::Cow;

#[derive(Clone, Debug, PartialEq)]
pub struct Queue {
    /// Everything but the goals. The key `goals` stays in its place, with the value null.
    top: Map,
    pub(crate) goals: Vec<Goal>,
}

/// The only form of the queue that there has been so far
const VERSION: f64 = 1.0;

impl Queue {
    /// Preserve the association in the same replacement as the transition.
    /// A stop can settle only once. Never replace an earlier receipt.
    pub fn record_application(
        &mut self,
        event: &crate::Event,
        stop: String,
        reference: String,
        card: String,
        saved: Option<Time>,
        at: Time,
    ) {
        use crate::Event;
        let (goal, action) = match event {
            Event::Approve { goal, .. } => (goal, "approved"),
            Event::Reject { goal, .. } => (goal, "rejected"),
            Event::Accept { goal, .. } => (goal, "accepted"),
            Event::Continue { goal, .. } => (goal, "continued"),
            _ => return,
        };
        let Some(current) = self.goal(goal) else {
            return;
        };
        let receipt = serde_json::json!({"reference":reference,"card":card,"saved":saved,"at":at,"action":action,"state":current.status_text()});
        if let Some(entries) = self
            .top
            .entry("card_applications_v1")
            .or_insert_with(|| Value::Object(Map::new()))
            .as_object_mut()
        {
            entries.entry(stop).or_insert(receipt);
        }
    }
}

/// Fails if this pefleet does not know the form of the queue, because it could misread anything in there. A queue
/// without a version has the first one: people and tests leave it out.
pub(crate) fn check_version(queue: &Value) -> Result<(), String> {
    let version = get(queue, "version");
    if version.is_null() || version.as_f64() == Some(VERSION) {
        return Ok(());
    }
    Err(match is_of_newer(queue) {
        true => {
            format!("version {version} is of a newer pefleet, and this one knows only {VERSION}")
        }
        false => format!("the version has to be {VERSION}, and not {version}"),
    })
}

/// Does the queue say that a newer pefleet has written it? Then nobody should repair it by hand.
pub fn is_of_newer(queue: &Value) -> bool {
    let version = get(queue, "version").as_f64();
    version.is_some_and(|version| version > VERSION)
}

/// An applied inbox decision, in queue write order. The one-based position
/// identifies the result even after removal or another visit to the same gate.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Applied {
    pub goal: String,
    pub at: Time,
    pub step: String,
    pub kind: String,
    pub since: Option<Time>,
    pub route: String,
    pub action: String,
    pub state: String,
    pub next_step: Option<String>,
}

const RESULTS: &str = "decision_results_v1";

/// Provenance checked by the caller for this one settlement.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AnswerRoute {
    Inbox,
    WorkerAnswer,
    Operator,
}

impl crate::Decision {
    /// Include the result in the decision before its queue is checked and written.
    pub fn record_answer(
        &mut self,
        before: &Queue,
        event: &crate::Event,
        route: Option<AnswerRoute>,
        now: Time,
    ) -> Result<Option<Applied>, String> {
        use crate::Event;
        let (goal, action) = match event {
            Event::AnswerNoPr { goal, .. } => {
                let last = self
                    .queue
                    .goal(goal)
                    .and_then(|g| items(g.get("no_pr_decisions")).last());
                match last.and_then(|v| v["decision"].as_str()) {
                    Some("approved") => (goal, "approved"),
                    Some("rejected") => (goal, "rejected"),
                    _ => return Ok(None), // changed evidence expired the proposal
                }
            }
            Event::Reject { goal, by, .. } if by.via == crate::event::INBOX && by.is_inbox() => {
                (goal, "rejected")
            }
            _ if route.is_none() => return Ok(None),
            Event::Approve { goal, .. } => (goal, "approved"),
            Event::Reject { goal, .. } if route == Some(AnswerRoute::WorkerAnswer) => {
                (goal, "answered")
            }
            Event::Reject { goal, .. } => (goal, "rejected"),
            Event::Continue { goal, .. } => (goal, "continued"),
            Event::Accept { goal, .. } => (goal, "accepted"),
            _ => return Ok(None),
        };
        let previous = before.goal(goal).ok_or("missing original goal")?;
        let stop = crate::cards::Stop::of(previous).ok_or("missing original stop")?;
        let current = self.queue.goal(goal).ok_or("missing resulting goal")?;
        let result = Applied {
            goal: goal.clone(),
            action: action.into(),
            at: now,
            route: if route == Some(AnswerRoute::Operator) {
                "operator"
            } else {
                "inbox"
            }
            .into(),
            kind: stop.why,
            since: stop.since,
            step: previous.step_name(),
            state: current.status_text(),
            next_step: (current.text("status") != Some("done")).then(|| current.step_name()),
        };
        self.queue.record_result(&result)?;
        Ok(Some(result))
    }
}

impl Queue {
    fn record_result(&mut self, result: &Applied) -> Result<(), String> {
        let entries = self
            .top
            .entry(RESULTS)
            .or_insert_with(|| Value::Array(vec![]));
        entries
            .as_array_mut()
            .ok_or("invalid decision_results_v1 in queue.json")?
            .push(serde_json::json!(result));
        Ok(())
    }

    pub fn results_after(&self, seen: usize, limit: usize) -> Result<Vec<Applied>, String> {
        let entries = match self.top.get(RESULTS) {
            None => &[][..],
            Some(Value::Array(entries)) => entries.as_slice(),
            _ => return Err("invalid decision_results_v1 in queue.json".into()),
        };
        entries
            .get(seen..)
            .ok_or("decision cursor exceeds queue results")?
            .iter()
            .take(limit)
            .map(|entry| {
                serde_json::from_value(entry.clone())
                    .map_err(|e| format!("invalid decision result: {e}"))
            })
            .collect()
    }

    /// Fails only if the queue has another version, or if there are no goals to be found. `problems` reports everything
    /// else.
    pub fn from_json(value: Value) -> Result<Queue, String> {
        check_version(&value)?;
        let Value::Object(mut top) = value else {
            return Err("the queue is not an object".into());
        };
        let goals = match top.get_mut("goals").map(Value::take) {
            Some(Value::Array(goals)) => goals,
            _ => return Err("the queue has no array of goals".into()),
        };
        let goals = goals
            .into_iter()
            .map(|goal| match goal {
                Value::Object(map) if map.get("id").is_some_and(Value::is_string) => Ok(Goal(map)),
                _ => Err("a goal is not an object with an id".to_string()),
            })
            .collect::<Result<_, _>>()?;
        Ok(Queue { top, goals })
    }

    pub fn to_json(&self) -> Value {
        let mut top = self.top.clone();
        let goals = self.goals.iter().map(|g| g.0.clone().into()).collect();
        top.insert("goals".into(), Value::Array(goals));
        Value::Object(top)
    }

    pub fn goals(&self) -> &[Goal] {
        &self.goals
    }

    pub fn application(&self, stop: &str) -> Option<&Value> {
        self.top.get("card_applications_v1")?.get(stop)
    }

    pub fn goal(&self, id: &str) -> Option<&Goal> {
        self.goals.iter().find(|g| g.id() == id)
    }

    pub fn stamp(&self, id: &str) -> Option<Stamp> {
        self.goal(id).map(Goal::stamp)
    }

    /// Can the rules read every goal? Otherwise nothing but `Finish`, `Reset` and `Remove` gets a decision.
    pub fn check_types(&self) -> Result<(), String> {
        self.goals.iter().try_for_each(Goal::check_types)
    }

    /// The same, and whether each ID stands for one goal. This is what most events need.
    pub fn check_usable(&self) -> Result<(), String> {
        let mut ids: Vec<&str> = self.goals.iter().map(Goal::id).collect();
        ids.sort_unstable();
        match ids.windows(2).find(|w| w[0] == w[1]) {
            Some(twice) => Err(format!("duplicate ID: {}", twice[0])),
            None => self.check_types(),
        }
    }

    /// Can the rules read this goal, and does its ID stand for no other? Enough for what has already happened to it. One
    /// that is gone is fine too.
    pub fn check_goal(&self, id: &str) -> Result<(), String> {
        let mut same = self.goals.iter().filter(|goal| goal.id() == id);
        match (same.next(), same.next()) {
            (Some(_), Some(_)) => Err(format!("duplicate ID: {id}")),
            (Some(goal), None) => goal.check_types(),
            (None, _) => Ok(()),
        }
    }

    /// For each goal here, the same one in an earlier queue. A change can give goals another place. If several have an
    /// id, the first belongs to the first.
    pub(crate) fn pairs<'a>(&self, before: &'a Queue) -> Vec<Option<&'a Goal>> {
        let mut left: Vec<&Goal> = before.goals.iter().collect();
        let mut take = |id: &str| {
            let at = left.iter().position(|was| was.id() == id)?;
            Some(left.remove(at))
        };
        self.goals.iter().map(|goal| take(goal.id())).collect()
    }

    /// The gates that had opened without a person in goals that have been removed since: entries of `approvals`, each
    /// with the ID and the repository of its goal in `goal` and `repo`, the oldest removal first
    pub(crate) fn opened_before(&self) -> &[Value] {
        self.top.get("opened").map_or(&[], items)
    }

    /// Can every record of a gate that opened without a person be read?
    pub(crate) fn check_openings(&self) -> Result<(), String> {
        let goals = self.goals.iter();
        let mut wrong = goals.filter_map(|goal| {
            let wrong = wrong_type(&goal.0, APPROVALS)?;
            Some(format!("{}: {wrong}", goal.id()))
        });
        let wrong = wrong.next().or_else(|| wrong_type(&self.top, OPENED));
        wrong.map_or(Ok(()), |wrong| {
            Err(format!("cannot read queue.json: {wrong}"))
        })
    }

    /// The key `slept`, which [`crate::sleeps`] is about
    pub(crate) fn slept(&self) -> &[Value] {
        self.top.get("slept").map_or(&[], items)
    }
    pub(crate) fn set_slept(&mut self, entries: Vec<Value>) {
        self.top.insert("slept".into(), entries.into());
    }

    /// What is beside the goals. Null if there is nothing
    pub(crate) fn top(&self, key: &str) -> &Value {
        self.top.get(key).unwrap_or(&Value::Null)
    }
    /// The order of the other keys stays.
    pub(crate) fn set_top(&mut self, key: &str, value: Option<Value>) {
        match value {
            Some(value) => drop(self.top.insert(key.into(), value)),
            None => self.top.retain(|known, _| known != key),
        }
    }

    /// Keep such entries beyond their goal. Without any, the queue gets no key for them.
    pub(crate) fn keep_opened(&mut self, entries: Vec<Value>) {
        if entries.is_empty() {
            return;
        }
        match self.top.get_mut("opened") {
            Some(Value::Array(kept)) => kept.extend(entries),
            _ => {
                self.top.insert("opened".into(), entries.into());
            }
        }
    }

    /// The issues that goals were made from: for each `item` its `url`, the IDs of its `goals`, also of those that have
    /// left the queue, and since when it is here. `None` if there has been none. Fails if it cannot be read.
    pub(crate) fn taken_record(&self) -> Result<Option<&Map>, String> {
        match wrong_type(&self.top, TAKEN) {
            Some(wrong) => Err(format!("cannot read queue.json: {wrong}")),
            None => Ok(self.top.get("taken").and_then(Value::as_object)),
        }
    }

    /// Can the record of the issues that were taken be read? If not, no goal can be made from an issue. Everything else
    /// goes on.
    pub fn check_taken(&self) -> Result<(), String> {
        self.taken_record().map(drop)
    }

    /// Note that a goal was made from an issue. Nothing ever takes that back. The caller has seen that the record can
    /// be read.
    pub(crate) fn take(
        &mut self,
        item: &str,
        url: &str,
        goal: &str,
        now: Time,
    ) -> Result<(), String> {
        let about = object_at(object_at(&mut self.top, "taken"), item);
        about.insert("url".into(), url.into());
        match about.get_mut("goals") {
            // One that was removed can have had the same ID.
            Some(Value::Array(goals)) if goals.iter().any(|known| known == goal) => {
                let count = about.get("reuse").and_then(Value::as_u64).unwrap_or(0);
                let next = count.checked_add(1).ok_or("issue reuse count overflow")?;
                about.insert("reuse".into(), next.into());
            }
            Some(Value::Array(goals)) => goals.push(goal.into()),
            _ => {
                about.insert("goals".into(), vec![goal].into());
            }
        }
        about.entry("at").or_insert(now.into());
        Ok(())
    }

    pub(crate) fn save_progress(&mut self, item: &str, p: &crate::issues::Progress) {
        if let Some(record) = self
            .top
            .get_mut("taken")
            .and_then(|t| t.get_mut(item))
            .and_then(Value::as_object_mut)
        {
            record.insert("progress".into(), serde_json::json!(p));
        }
    }

    /// Note whether a goal from this issue only planned the work, as it leaves the queue. A goal with the same ID may
    /// have left before. Nothing is noted if the record cannot be read, because then no goal can be made from an issue
    /// anyway, or if it does not have the issue.
    pub(crate) fn note_plan(&mut self, item: &str, goal: &str, planned: bool) {
        if self.taken_record().is_err() {
            return;
        }
        let taken = self.top.get_mut("taken").and_then(Value::as_object_mut);
        let Some(about) = taken.and_then(|taken| taken.get_mut(item)?.as_object_mut()) else {
            return;
        };
        let mut plans: Vec<Value> = items(about.get("plans").unwrap_or(&Value::Null)).to_vec();
        plans.retain(|known| known != goal);
        if planned {
            plans.push(goal.into());
        }
        match plans.is_empty() {
            true => about.shift_remove("plans"),
            false => about.insert("plans".into(), plans.into()),
        };
    }

    /// Change a goal. If several have the id, this changes all of them.
    pub(crate) fn update(&mut self, id: &str, change: impl Fn(&mut Goal)) {
        self.goals
            .iter_mut()
            .filter(|g| g.id() == id)
            .for_each(change);
    }
}

enum Type {
    Text,
    Number,
    /// A number, or its digits as a string, because a person may have put it in quotes
    Minutes,
    Position,
    Texts,
    /// An object with any content
    Object,
    /// An object with these keys
    Keys(&'static [(&'static str, Type)]),
    /// An array of objects with these keys
    List(&'static [(&'static str, Type)]),
    /// An object whose values are objects with these keys
    Table(&'static [(&'static str, Type)]),
    /// A check: a name, or an object with `run`
    Checks,
}

const ERRAND_KEYS: &[(&str, Type)] = &[
    ("step_token", Type::Text),
    ("key", Type::Text),
    ("watcher", Type::Text),
    ("text", Type::Text),
    ("at", Type::Number),
    ("launched_at", Type::Number),
    ("sent_at", Type::Number),
    ("sender", Type::Number),
    ("kind", Type::Text),
    ("commit", Type::Text),
];
const PAUSED_KEYS: &[(&str, Type)] = &[
    ("at", Type::Number),
    ("gate_since", Type::Number),
    ("ended_at", Type::Number),
];
const CARD_WISH_KEYS: &[(&str, Type)] = &[("at", Type::Number), ("tried_at", Type::Number)];
const CARD_FAILED_KEYS: &[(&str, Type)] = &[
    ("at", Type::Number),
    ("why", Type::Text),
    ("commit", Type::Text),
];
const QUESTION_WISH_KEYS: &[(&str, Type)] = &[
    ("text", Type::Text),
    ("at", Type::Number),
    ("tried_at", Type::Number),
];
const QUESTION_FAILED_KEYS: &[(&str, Type)] = &[
    ("at", Type::Number),
    ("why", Type::Text),
    ("text", Type::Text),
    ("commit", Type::Text),
];
const FAILED_START_KEYS: &[(&str, Type)] = &[
    ("token", Type::Text),
    ("again_at", Type::Number),
    ("why", Type::Text),
];
const CHECK_RUN_KEYS: &[(&str, Type)] = &[
    ("phase", Type::Text),
    ("index", Type::Position),
    ("name", Type::Text),
    ("since", Type::Number),
    ("commit", Type::Text),
    ("head", Type::Text),
    ("token", Type::Text),
    ("run", Type::Text),
    ("started_at", Type::Number),
    ("holds", Type::Texts),
    ("lost", Type::Number),
    ("nothing_open", Type::Text),
];
const CONDITIONS_KEYS: &[(&str, Type)] = &[
    ("state", Type::Text),
    ("gate", Type::Text),
    ("since", Type::Number),
    ("commit", Type::Text),
    ("head", Type::Text),
    ("sender", Type::Number),
    ("at", Type::Number),
    ("name", Type::Text),
    ("why", Type::Text),
];
const LOOK_KEYS: &[(&str, Type)] = &[
    ("check", Type::Text),
    ("text", Type::Text),
    ("commit", Type::Text),
    ("at", Type::Number),
];
const REJECTED_BASES_KEYS: &[(&str, Type)] = &[
    ("goal", Type::Text),
    ("commit", Type::Text),
    ("at", Type::Number),
];
const USAGE_LIMIT_KEYS: &[(&str, Type)] = &[
    ("token", Type::Text),
    ("agent", Type::Text),
    ("since", Type::Number),
    ("at", Type::Number),
    ("until", Type::Number),
    ("again_at", Type::Number),
    ("tries", Type::Number),
];
const APPROVALS: &[(&str, Type)] = &[("approvals", Type::List(&[("at", Type::Number)]))];
const OPENED: &[(&str, Type)] = &[(
    "opened",
    Type::List(&[("goal", Type::Text), ("at", Type::Number)]),
)];
const TAKEN: &[(&str, Type)] = &[(
    "taken",
    Type::Table(&[
        ("url", Type::Text),
        ("goals", Type::Texts),
        ("plans", Type::Texts),
        ("reuse", Type::Position),
        ("at", Type::Number),
    ]),
)];
const STEP_KEYS: &[(&str, Type)] = &[
    ("name", Type::Text),
    ("type", Type::Text),
    ("resources", Type::Texts),
    ("timeout_min", Type::Minutes),
    ("gate_again_min", Type::Minutes),
    ("repair_to", Type::Object),
    ("done_when", Type::Keys(&[("artifacts", Type::Texts)])),
    ("checks", Type::Checks),
    ("watch", Type::Texts),
    ("watch_checks", Type::Checks),
    ("approve_if", Type::Texts),
];
const GOAL_KEYS: &[(&str, Type)] = &[
    ("status", Type::Text),
    ("step", Type::Position),
    ("steps", Type::List(STEP_KEYS)),
    ("after", Type::Texts),
    ("resources", Type::Texts),
    ("timeout_min", Type::Minutes),
    ("done_when", Type::Keys(&[("artifacts", Type::Texts)])),
    ("token", Type::Text),
    ("started_at", Type::Number),
    ("nudged_at", Type::Number),
    ("nudges", Type::Number),
    ("idle_since", Type::Number),
    ("dialog_since", Type::Number),
    ("watched_at", Type::Number),
    ("done_ready_at", Type::Number),
    ("reset_at", Type::Number),
    ("prompted_step", Type::Number),
    ("command_wait", Type::Text),
    ("errand", Type::Keys(ERRAND_KEYS)),
    ("failed_start", Type::Keys(FAILED_START_KEYS)),
    ("errands", Type::List(&[("key", Type::Text)])),
    ("card_wish", Type::Keys(CARD_WISH_KEYS)),
    ("card_failed", Type::Keys(CARD_FAILED_KEYS)),
    ("question_wish", Type::Keys(QUESTION_WISH_KEYS)),
    ("question_failed", Type::Keys(QUESTION_FAILED_KEYS)),
    ("feedback", Type::List(&[("step", Type::Text)])),
    (
        "instructions",
        Type::List(&[("step", Type::Text), ("text", Type::Text)]),
    ),
    ("approvals", Type::List(&[])),
    (
        "no_pr_request",
        Type::Keys(&[
            ("revision", Type::Text),
            ("card", Type::Object),
            ("plan", Type::Object),
            ("context", Type::Object),
            ("evidence", Type::Object),
        ]),
    ),
    (
        "no_pr_decisions",
        Type::List(&[
            ("revision", Type::Text),
            ("reason", Type::Text),
            ("links", Type::Texts),
        ]),
    ),
    (
        "warnings",
        Type::List(&[("step", Type::Text), ("check", Type::Text)]),
    ),
    ("attempts", Type::Object),
    ("repair_offer", Type::Text),
    (
        "step_repair",
        Type::Keys(&[
            ("from", Type::Text),
            ("to", Type::Text),
            ("approved", Type::Text),
            ("head", Type::Text),
            ("tree", Type::Text),
            ("approvals", Type::Position),
        ]),
    ),
    ("reached", Type::Object),
    ("turned_down", Type::Text),
    ("watching", Type::Table(&[("told", Type::Texts)])),
    ("check_state", Type::Table(&[("waits", Type::Number)])),
    ("check_run", Type::Keys(CHECK_RUN_KEYS)),
    ("check_moves", Type::Number),
    ("conditions", Type::Keys(CONDITIONS_KEYS)),
    ("look", Type::Keys(LOOK_KEYS)),
    ("adopted", Type::Object),
    (
        "kept",
        Type::Keys(&[("why", Type::Text), ("at", Type::Number)]),
    ),
    ("urgent_at", Type::Number),
    ("paused", Type::Keys(PAUSED_KEYS)),
    ("theme", Type::Text),
    ("rejected_bases", Type::List(REJECTED_BASES_KEYS)),
    ("other_branches", Type::Texts),
    ("usage_limit", Type::Keys(USAGE_LIMIT_KEYS)),
    (
        "from",
        Type::Keys(&[("item", Type::Text), ("url", Type::Text)]),
    ),
    ("fits", Type::Text),
];

/// A time limit, or another number of minutes
pub(crate) fn minutes(value: &Value) -> Option<f64> {
    let digits = |s: &&str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    match value {
        Value::String(s) => Some(s.as_str()).filter(digits)?.parse().ok(),
        _ => value.as_f64(),
    }
}

/// The first key with a value of another type. Absent keys and null are fine.
fn wrong_type(map: &Map, keys: &[(&str, Type)]) -> Option<String> {
    keys.iter().find_map(|(key, kind)| {
        let value = map.get(*key).filter(|v| !v.is_null())?;
        let inner = |map: &Value, keys| match map {
            Value::Object(map) => wrong_type(map, keys),
            _ => Some("not an object".into()),
        };
        let wrong = match kind {
            Type::Text => (!value.is_string()).then(|| "not a string".to_string()),
            Type::Number => (!value.is_number()).then(|| "not a number".into()),
            Type::Minutes => minutes(value).is_none().then(|| "not a number".into()),
            Type::Position => value.as_u64().is_none().then(|| "not a position".into()),
            Type::Texts => (!value.is_array() || !items(value).iter().all(Value::is_string))
                .then(|| "not an array of strings".into()),
            Type::Object => (!value.is_object()).then(|| "not an object".into()),
            Type::Keys(keys) => inner(value, keys),
            Type::List(keys) => match value {
                Value::Array(list) => list.iter().find_map(|v| inner(v, keys)),
                _ => Some("not an array".into()),
            },
            Type::Table(keys) => match value {
                Value::Object(table) => table
                    .values()
                    .filter(|v| !v.is_null())
                    .find_map(|v| inner(v, keys)),
                _ => Some("not an object".into()),
            },
            Type::Checks => {
                let good = |c: &Value| c.is_string() || get(c, "run").is_string();
                (!value.is_array() || !items(value).iter().all(good))
                    .then(|| "not an array of checks".into())
            }
        };
        wrong.map(|why| format!("{key}: {why}"))
    })
}

/// Where a goal is, as far as an answer that took time depends on it: status, token, step,
/// marked_by_human_at, workdir, and whether there is an errand. An answer carries the stamp from when
/// its question was asked.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stamp([Value; 6]);

impl Stamp {
    pub(crate) fn is_parked(&self) -> bool {
        self.0[0] == "park"
    }

    /// Is the goal still where it was? Only `clean` takes the workdir of a goal away, and only from a done one.
    /// A launch sets it itself, so it says nothing in the other states.
    pub fn matches(&self, now: &Stamp) -> bool {
        let done = self.0[0] == "done";
        self.0
            .iter()
            .zip(&now.0)
            .enumerate()
            .all(|(i, (a, b))| json::same(a, b) || (i == 4 && !done))
    }

    /// The same for a goal that may be damaged by now: a value that cannot be read does not say that somebody has moved
    /// the goal.
    pub fn may_match(&self, now: &Stamp) -> bool {
        let mut now = now.clone();
        for (i, (then, value)) in self.0.iter().zip(&mut now.0).enumerate() {
            let readable = match i {
                0 | 1 => value.is_string(),
                2 => value.as_u64().is_some(),
                _ => true,
            };
            if !readable && !value.is_null() {
                *value = then.clone();
            }
        }
        self.matches(&now)
    }
}

/// A goal, as it is in the queue
#[derive(Clone, Debug, PartialEq)]
pub struct Goal(pub(crate) Map);

impl Goal {
    /// The value of a key, and null if it is absent
    pub fn get(&self, key: &str) -> &Value {
        self.0.get(key).unwrap_or(&Value::Null)
    }
    pub fn json(&self) -> &Map {
        &self.0
    }
    pub fn id(&self) -> &str {
        self.get("id").as_str().unwrap_or_default()
    }
    /// A string that is there and not empty
    pub fn text(&self, key: &str) -> Option<&str> {
        self.get(key).as_str().filter(|s| !s.is_empty())
    }
    /// A number, with 0 for an absent one
    pub fn int(&self, key: &str) -> i64 {
        int(self.get(key))
    }
    pub(crate) fn time(&self, key: &str) -> Option<Time> {
        Some(self.get(key)).filter(|v| v.is_number()).map(int)
    }

    pub(crate) fn set(&mut self, key: &str, value: impl Into<Value>) {
        self.0.insert(key.into(), value.into());
    }
    pub(crate) fn del(&mut self, keys: &[&str]) {
        for key in keys {
            self.0.shift_remove(*key);
        }
    }
    /// The object at a key. Anything else there is replaced by an empty one, as `.key.x = y` does with null.
    pub(crate) fn object(&mut self, key: &str) -> &mut Map {
        object_at(&mut self.0, key)
    }
    /// `.key += [value]`
    pub(crate) fn push(&mut self, key: &str, value: Value) {
        match self.0.get_mut(key) {
            Some(Value::Array(list)) => list.push(value),
            _ => self.set(key, vec![value]),
        }
    }
    /// The objects in an array, for changing them
    pub(crate) fn entries(&mut self, key: &str) -> impl Iterator<Item = &mut Map> {
        self.0
            .get_mut(key)
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
            .filter_map(Value::as_object_mut)
    }
    /// `del(.key[name])`
    pub(crate) fn del_in(&mut self, key: &str, name: &str) {
        if let Some(Value::Object(map)) = self.0.get_mut(key) {
            map.shift_remove(name);
        }
    }

    pub fn status(&self) -> Status {
        let request = |delivery| Request {
            token: self.text("token").map(Into::into),
            delivery,
            started_at: self.time("started_at"),
            nudged: self.int("nudges") >= 1,
        };
        let errand = || {
            let e = self.get("errand");
            let text = |key| get(e, key).as_str().unwrap_or_default().to_string();
            (!e.is_null()).then(|| Errand {
                key: text("key"),
                watcher: text("watcher"),
                text: text("text"),
                at: int(get(e, "at")),
                sender: get(e, "sender").as_u64().and_then(|n| n.try_into().ok()),
                request: request(match get(e, "sent_at") {
                    Value::Null => Delivery::Sending,
                    _ => Delivery::Confirmed,
                }),
            })
        };
        match self.get("status").as_str().unwrap_or_default() {
            "pending" => Status::Pending,
            "waiting" => Status::Waiting {
                reserved: *self.get("reserved") == true,
            },
            "launching" => Status::Launching,
            "running" => Status::Running {
                request: request(Delivery::Confirmed),
            },
            "gate" => Status::Gate {
                since: self.time("gate_since"),
                errand: errand(),
            },
            "park" => Status::Park {
                reason: self.text("park_reason").map(Into::into),
                by: if *self.get("parked_by") == "check" {
                    ParkedBy::Check
                } else {
                    ParkedBy::Other
                },
                ready_at: self.time("done_ready_at").filter(|t| *t != 0),
            },
            "done" => Status::Done {
                at: self.time("done_at"),
                errand: errand(),
            },
            other => Status::Other(other.into()),
        }
    }

    /// Has a person put it first?
    pub fn is_urgent(&self) -> bool {
        self.time("urgent_at").is_some()
    }

    /// The record of a pause at the current stop. One of another stop says nothing, also if somebody forgot to delete it.
    pub fn pause_record(&self) -> Option<&Value> {
        let record = self.get("paused");
        let current = record.is_object()
            && matches!(self.status(), Status::Gate { .. })
            && json::same(get(record, "gate_since"), self.get("gate_since"));
        current.then_some(record)
    }
    /// Since when a person has paused the goal at its gate: no watcher runs, no errand is sent, and the follower is not
    /// asked about it. `None` if it is not paused.
    pub fn paused_since(&self) -> Option<Time> {
        let record = self.pause_record()?;
        get(record, "ended_at")
            .is_null()
            .then(|| int(get(record, "at")))
    }
    /// Has the pause at this stop given up the resources that the gate kept?
    pub fn released_by_pause(&self) -> bool {
        self.pause_record()
            .is_some_and(|r| *get(r, "released") == true)
    }

    pub fn has_errand(&self) -> bool {
        !self.get("errand").is_null()
    }
    /// What the worker reads the work for, if its errand leaves that as it is
    pub fn reading(&self) -> Option<Reading> {
        Reading::of(self.get("errand"))
    }
    /// Does the worker write the card for the gate at which the goal is?
    pub fn writes_card(&self) -> bool {
        self.reading() == Some(Reading::Card)
    }
    /// Does it answer a question about the work?
    pub fn answers_question(&self) -> bool {
        self.reading() == Some(Reading::Question)
    }
    /// Is the worker on an errand that only reads the work? For most rules, the goal is at its gate then as without one.
    pub fn only_reads(&self) -> bool {
        self.reading().is_some()
    }
    /// Is the worker on an errand that can change the work?
    pub fn has_repair(&self) -> bool {
        self.has_errand() && !self.only_reads()
    }
    fn can_read(&self, reading: Reading) -> bool {
        matches!(self.status(), Status::Gate { .. })
            || (reading == Reading::Card && matches!(self.status(), Status::Park { .. }))
    }
    /// Since when somebody wants this at the stop, and no worker has been asked for it so far
    pub fn wished(&self, reading: Reading) -> Option<Time> {
        let at = get(self.get(reading.wish()), "at").as_i64();
        at.filter(|_| self.can_read(reading))
    }
    pub fn card_wished(&self) -> Option<Time> {
        self.wished(Reading::Card)
    }
    pub fn question_wished(&self) -> Option<Time> {
        self.wished(Reading::Question)
    }
    /// Is a card about older work to be replaced too?
    pub fn wants_new_card(&self) -> bool {
        *get(self.get("card_wish"), "again") == true
    }
    /// Is it still open whether an errand of this kind that has failed has changed the work?
    pub fn has_left_work(&self, reading: Reading) -> bool {
        self.failure(reading).is_some() && !get(self.get(reading.failed()), "commit").is_null()
    }
    /// When and why the worker has written no card although somebody wanted one, unless it is asked for again
    pub fn card_failure(&self) -> Option<(Time, &str)> {
        self.failure(Reading::Card)
    }
    /// When and why the last question at this gate has got no answer, unless there is another one by now
    pub fn question_failure(&self) -> Option<(Time, &str)> {
        self.failure(Reading::Question)
    }
    /// The question at this gate that waits for the worker, that it is at, or that has got no answer
    pub fn question(&self) -> Option<&str> {
        let key = match self.question_wished() {
            Some(_) => Reading::Question.wish(),
            None if self.answers_question() => "errand",
            None => self
                .question_failure()
                .map(|_| Reading::Question.failed())?,
        };
        get(self.get(key), "text").as_str()
    }
    fn failure(&self, reading: Reading) -> Option<(Time, &str)> {
        let failed = self.get(reading.failed());
        let is_over = self.wished(reading).is_some() || self.reading() == Some(reading);
        let here = self.can_read(reading) && !is_over;
        let why = get(failed, "why").as_str().filter(|_| here)?;
        Some((int(get(failed, "at")), why))
    }
    /// Is the worker on an errand whose prompt has arrived?
    pub fn errand_sent(&self) -> bool {
        !get(self.get("errand"), "sent_at").is_null()
    }

    /// Is a new worker being started for the errand? Then `launched_at` is null. It is missing if the worker was there.
    pub fn errand_launching(&self) -> bool {
        let errand = self.get("errand").as_object();
        errand
            .and_then(|errand| errand.get("launched_at"))
            .is_some_and(Value::is_null)
    }
    /// Is a worker being started, for a step or for an errand?
    pub fn is_launching(&self) -> bool {
        self.status() == Status::Launching || self.errand_launching()
    }
    /// The first attempt of the launch that is under way, if that has failed. A version that knows nothing of the record
    /// can have left it behind, but every request has a new token.
    pub fn failed_start(&self) -> Option<FailedStart> {
        let record = self.get("failed_start");
        let current = self.is_launching()
            && record.is_object()
            && json::same(get(record, "token"), self.get("token"));
        current.then(|| FailedStart {
            again_at: Some(get(record, "again_at"))
                .filter(|at| at.is_number())
                .map(int),
            why: get(record, "why").as_str().unwrap_or_default().into(),
        })
    }
    /// Is the goal launching, but nobody is at it, because it waits for the other attempt?
    pub fn waits_to_start_again(&self) -> bool {
        self.failed_start()
            .is_some_and(|failed| failed.again_at.is_some())
    }
    /// Is an errand on its way to a worker that is there?
    pub fn errand_sending(&self) -> bool {
        self.has_errand() && !self.errand_sent() && !self.errand_launching()
    }

    /// The record of the check that is due, or whose program may still be alive
    pub fn check_run(&self) -> Option<CheckRun> {
        let record = self.get("check_run");
        if !record.is_object() {
            return None;
        }
        let text = |key| get(record, key).as_str().unwrap_or_default().to_string();
        let phase = match get(record, "phase").as_str() {
            Some("queued") => Phase::Queued,
            Some("later") => Phase::Later,
            _ => Phase::Running,
        };
        // An older version knows nothing of the record, and goes on without it. `accept` runs the checks of a
        // parked goal.
        let accepting = phase == Phase::Running && matches!(self.status(), Status::Park { .. });
        let current = get(record, "token") == self.get("token") && (self.is_busy() || accepting);
        let cancelled = *get(record, "cancelled") == true || !current;
        if cancelled && phase != Phase::Running {
            return None;
        }
        Some(CheckRun {
            phase,
            index: int(get(record, "index")).try_into().unwrap_or(0),
            name: text("name"),
            since: int(get(record, "since")),
            commit: text("commit"),
            head: text("head"),
            run: text("run"),
            started_at: int(get(record, "started_at")),
            holds: items(get(record, "holds")).iter().map(json::text).collect(),
            cancelled,
            lost: int(get(record, "lost")),
            stuck: *get(record, "stuck") == true,
            nothing_open: get(record, "nothing_open").as_str().map(String::from),
            exclusive: get(record, "exclusive").as_str().map(String::from),
        })
    }
    /// The record of a check whose program may be alive. As long as there is one, the goal does not start or
    /// resume, and its worker gets no request.
    pub fn running_check(&self) -> Option<CheckRun> {
        self.check_run()
            .filter(|check| check.phase == Phase::Running)
    }

    /// Where the conditions of the gate are. A record of another stop does not count: a version that knows nothing of
    /// it can have left it behind.
    pub fn conditions(&self) -> Option<Conditions> {
        let record = self.get("conditions");
        let current = matches!(self.status(), Status::Gate { .. })
            && get(record, "gate") == &self.step_name()
            && json::same(get(record, "since"), self.get("gate_since"));
        if !current {
            return None;
        }
        let text = |key| get(record, key).as_str().unwrap_or_default().to_string();
        match get(record, "state").as_str()? {
            "due" => Some(Conditions::Due),
            "asking" => Some(Conditions::Asking {
                commit: text("commit"),
                head: text("head"),
                sender: get(record, "sender")
                    .as_u64()
                    .and_then(|n| n.try_into().ok())
                    .unwrap_or_default(),
                at: int(get(record, "at")),
            }),
            "person" => Some(Conditions::Person {
                name: get(record, "name").as_str().map(Into::into),
                why: text("why"),
            }),
            _ => None,
        }
    }
    /// What somebody has noted for the person at this gate when they took the work over. It is about that one stop. A
    /// version that knows nothing of it can have left it behind.
    fn stop_note(&self) -> Option<String> {
        let adopted = self.get("adopted");
        let note = get(adopted, "note");
        let current = matches!(self.status(), Status::Gate { .. })
            && get(note, "gate") == &self.step_name()
            && json::same(get(adopted, "at"), self.get("gate_since"));
        let text = get(note, "text").as_str().filter(|_| current)?;
        Some(text.into())
    }
    /// What the person at the current gate has to know: the above, which somebody has typed for this goal and is left as
    /// it is, and what the pipeline says
    pub fn gate_note(&self, config: &Config) -> Option<String> {
        let of_step = self.cur_step().and_then(|step| self.note_of(&step, config));
        let notes: Vec<String> = self.stop_note().into_iter().chain(of_step).collect();
        (!notes.is_empty()).then(|| notes.join("; "))
    }
    /// What the pipeline says about one of the gates of this goal
    pub fn note_of(&self, gate: &Step, config: &Config) -> Option<String> {
        let note = Some(gate.get("note")).filter(|note| json::truthy(note));
        note.map(|note| self.fill_in(&json::text(note), config))
    }
    /// Is the goal at a gate that its pipeline calls a quick decision? Not if a check of a later step wants somebody to look
    /// again: that is a review, whatever the gate was before. No rule depends on this, only what people see.
    pub fn needs_quick_decision(&self) -> bool {
        matches!(self.status(), Status::Gate { .. })
            && self.look_again().is_none()
            && self.cur_step().is_some_and(|s| s.flag("quick_decision"))
    }
    /// For the log and for `wait`, which finds [`crate::text::QUICK_DECISION`] there again
    pub fn gate_waits_for(&self) -> &'static str {
        match self.needs_quick_decision() {
            true => QUICK_DECISION,
            false => "a person",
        }
    }
    /// Replace the placeholders in a text of the pipeline that a person reads. They are those of the prompt files,
    /// which `request.rs` of the program replaces, so a new one belongs there too. One for which the queue has no value
    /// stays, because a person sees what that means, and a gap would mislead.
    fn fill_in(&self, text: &str, config: &Config) -> String {
        let state = config.goal_state.replace("{{id}}", self.id());
        let own = |key| self.text(key).unwrap_or_default();
        let values = [
            ("{{id}}", self.id()),
            ("{{branch}}", own("branch")),
            ("{{base}}", own("base_commit")),
            ("{{target}}", own("target")),
            ("{{state}}", &state),
        ];
        let known = values.into_iter().filter(|(_, value)| !value.is_empty());
        known.fold(text.into(), |text, (name, value)| text.replace(name, value))
    }
    /// Are the conditions of the gate due, or being asked? Until that is over, no person has been told of the stop.
    pub fn asks_conditions(&self) -> bool {
        matches!(
            self.conditions(),
            Some(Conditions::Due | Conditions::Asking { .. })
        )
    }
    /// Does a person want to decide at every gate? Anything but false and null counts as a yes.
    pub fn asks_person(&self) -> bool {
        truthy(self.get("ask_person"))
    }

    /// Do the keys that the rules read have the right types? `problems` does not look at all of them.
    pub(crate) fn check_types(&self) -> Result<(), String> {
        match wrong_type(&self.0, GOAL_KEYS) {
            Some(key) => Err(format!("cannot read queue.json: {}: {key}", self.id())),
            None => Ok(()),
        }
    }

    pub fn stamp(&self) -> Stamp {
        Stamp([
            self.get("status").clone(),
            self.get("token").clone(),
            self.get("step").clone(),
            self.get("marked_by_human_at").clone(),
            self.get("workdir").clone(),
            self.has_errand().into(),
        ])
    }

    // --- Steps ---

    pub fn has_steps(&self) -> bool {
        !items(self.get("steps")).is_empty()
    }
    pub fn step_count(&self) -> usize {
        items(self.get("steps")).len().max(1)
    }
    pub fn step_idx(&self) -> usize {
        self.int("step").try_into().unwrap_or(0)
    }
    /// A step by its position. A goal without steps has one called main.
    pub fn step(&self, i: usize) -> Option<Step<'_>> {
        if self.has_steps() {
            return items(self.get("steps"))
                .get(i)
                .map(|s| Step(Cow::Borrowed(s)));
        }
        (i == 0).then(|| {
            Step(Cow::Owned(serde_json::json!({
                "name": "main",
                "prompt": self.get("prompt"),
                "done_when": self.get("done_when"),
                "timeout_min": self.get("timeout_min"),
            })))
        })
    }
    /// Keep the work index until the person answers. Dependencies use this index.
    pub fn at_no_pr(&self) -> bool {
        self.get("status") == "gate" && !self.get("no_pr_request").is_null()
    }

    pub fn cur_step(&self) -> Option<Step<'_>> {
        if self.at_no_pr() {
            return Some(Step(Cow::Owned(
                serde_json::json!({"name":"finish-without-pr","type":"gate","needs_review":false,"note":"Decide in inbox whether to finish without a PR."}),
            )));
        }
        self.step(self.step_idx())
    }
    /// The gate that comes right after the current step. An errand is no step, so none comes after it.
    pub fn next_gate(&self) -> Option<Step<'_>> {
        let next = self.step(self.step_idx().checked_add(1)?);
        next.filter(|step| step.is_gate() && !self.has_errand())
    }
    /// The same, if the goal stops there only if its worker asks something
    pub fn next_question(&self) -> Option<Step<'_>> {
        self.next_gate().filter(Step::is_only_if_asked)
    }
    /// Is this gate only there for questions of the worker? Not if a person wants to decide at every gate of the goal: then
    /// it is one like the others.
    pub fn stops_for_questions(&self, gate: &Step) -> bool {
        gate.is_only_if_asked() && !self.asks_person()
    }
    /// The name of the current step, for a text or as a key
    pub fn step_name(&self) -> String {
        self.cur_step().map_or("null".into(), |s| s.name())
    }
    /// The steps from the first to the current one
    pub(crate) fn steps_so_far(&self) -> impl Iterator<Item = Step<'_>> {
        (0..=self.step_idx().min(self.step_count())).filter_map(|i| self.step(i))
    }
}

/// What an errand is for that leaves the work as it is. It needs no resources and no checks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reading {
    /// The card for the gate
    #[default]
    Card,
    /// The answer to a question of whoever decides there
    Question,
}

impl Reading {
    /// A question comes first, because somebody waits for the answer.
    pub const ALL: [Reading; 2] = [Reading::Question, Reading::Card];

    /// Of this errand, or of this entry of `errands`. The name of its watcher does not say so, because a program can have
    /// the same one.
    pub(crate) fn of(errand: &Value) -> Option<Reading> {
        let kind = get(errand, "kind").as_str()?;
        Reading::ALL.into_iter().find(|it| it.kind() == kind)
    }
    pub(crate) fn kind(self) -> &'static str {
        match self {
            Reading::Card => "card",
            Reading::Question => "question",
        }
    }
    /// The key of a goal with what somebody has asked for
    pub fn wish(self) -> &'static str {
        match self {
            Reading::Card => "card_wish",
            Reading::Question => "question_wish",
        }
    }
    /// The key of a goal that says why nothing has come of it
    pub(crate) fn failed(self) -> &'static str {
        match self {
            Reading::Card => "card_failed",
            Reading::Question => "question_failed",
        }
    }
}

pub(crate) fn object_at<'a>(map: &'a mut Map, key: &str) -> &'a mut Map {
    let value = map.entry(key).or_insert(Value::Null);
    if !value.is_object() {
        *value = Value::Object(Map::new());
    }
    value.as_object_mut().expect("an object was just put there")
}

#[derive(Clone, Debug)]
pub struct Step<'a>(Cow<'a, Value>);

impl Step<'_> {
    pub fn get(&self, key: &str) -> &Value {
        get(&self.0, key)
    }
    pub fn name(&self) -> String {
        json::text(self.get("name"))
    }
    pub fn is_gate(&self) -> bool {
        self.get("type") == "gate"
    }
    /// A gate for the questions of the worker before it. A goal passes it without a stop if there are none, so it is no
    /// sign that a person has agreed to the work.
    pub fn is_only_if_asked(&self) -> bool {
        self.is_gate() && self.flag("only_if_asked")
    }
    /// A step that a worker does
    pub fn is_work(&self) -> bool {
        let kind = self.get("type");
        !truthy(kind) || kind == "agent"
    }
    pub fn flag(&self, key: &str) -> bool {
        *self.get(key) == true
    }
}

/// What the current request demands of the worker
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Duty {
    pub name: Value,
    pub artifacts: Value,
    pub checks: Value,
    pub timeout_min: Value,
    pub push: bool,
    pub any_branch: bool,
}

impl Duty {
    pub fn check(&self, i: usize) -> Option<Check<'_>> {
        let check = items(&self.checks).get(i)?;
        Some(match check {
            Value::String(name) => Check {
                name,
                warns: false,
                exclusive: None,
            },
            _ => Check {
                name: get(check, "run").as_str()?,
                warns: get(check, "on_fail") == "warn",
                exclusive: get(check, "exclusive").as_str(),
            },
        })
    }
}

/// A check that a step or a gate names
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Check<'a> {
    pub name: &'a str,
    /// Does the goal go on if it fails?
    pub warns: bool,
    /// No other check with this name runs at the same time, of any goal.
    pub exclusive: Option<&'a str>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_of_a_step_with_a_type_is_known() {
        for (key, _) in STEP_KEYS {
            assert!(crate::problems::KNOWN_KEYS.contains(key), "{key}");
        }
    }

    #[test]
    fn a_reason_why_a_goal_fits_is_a_text() {
        let goal = |fits: Value| match serde_json::json!({"id": "a", "fits": fits}) {
            Value::Object(map) => Goal(map),
            _ => unreachable!("an object"),
        };
        assert_eq!(goal("it fits".into()).check_types(), Ok(()));
        assert_eq!(
            goal(1.into()).check_types(),
            Err("cannot read queue.json: a: fits: not a string".into())
        );
    }
}
