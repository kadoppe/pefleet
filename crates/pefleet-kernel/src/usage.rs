//! How many tokens a goal uses: the requests that its worker was given, each with its step, and what was used for it.
//!
//! The record is the key `usage` of a goal. Like that of the times, it is brought up to date at one place, after every
//! decision, by comparing the goals before and after: a new token is a new request. The caller finds out what a
//! request has used, because only the agent knows. It is asked whenever somebody wants to see the numbers of a goal
//! that is under way. Once a goal is done, the numbers are stored ([`crate::Event::Counted`]), because the records of
//! the agent do not stay for ever.
//!
//! The record is only for people who look at it. No rule depends on it, and one that is damaged is read as far as
//! possible. It is never a reason to refuse anything.

use crate::json::{alt, get, items};
use crate::queue::{Goal, Queue, object_at};
use crate::status::{Status, Token};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// The kinds are never added up, because their prices differ a lot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tokens {
    pub input: u64,
    pub cache_write: u64,
    pub cache_read: u64,
    pub output: u64,
}

/// By the name of the model
pub type Usage = BTreeMap<String, Tokens>;

/// What the caller knows about a request
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Found {
    Used(Usage),
    /// The agent has records, and this request is not in them.
    NotThere,
    Unknown,
}

pub type Answers = BTreeMap<Token, Found>;

/// A request, as far as the caller needs it to find out what was used for it
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    pub token: Token,
    /// Where the worker was started
    pub dir: String,
    /// Are its numbers stored?
    pub counted: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GoalUsage {
    /// False if requests are missing
    pub complete: bool,
    /// The steps that had a request, in the order of the goal. `None`: unknown
    pub steps: Vec<(String, Option<Usage>)>,
}

impl GoalUsage {
    /// All steps together. `None`: unknown, because one of them is
    pub fn total(&self) -> Option<Usage> {
        let mut total = Usage::new();
        for (_, used) in &self.steps {
            added(&mut total, used.as_ref()?);
        }
        Some(total)
    }
}

/// An entry of the record
struct Entry {
    /// Its position in the array
    at: usize,
    token: Token,
    step: String,
    dir: String,
    /// Does anybody know that it arrived?
    arrived: bool,
    /// Is a request missing after this one? The agent does not know of it either, so what that one used looks like
    /// the work of this one.
    blurred: bool,
    /// Absent if it has not been counted
    used: Option<Option<Usage>>,
}

impl Entry {
    fn read(at: usize, entry: &Value) -> Option<Entry> {
        let text = |key| get(entry, key).as_str().map(String::from);
        let used = entry.get("used");
        Some(Entry {
            at,
            token: text("token")?,
            step: text("step")?,
            dir: text("dir").unwrap_or_default(),
            arrived: *get(entry, "arrived") == true,
            blurred: *get(entry, "blurred") == true,
            used: used.map(|used| Usage::deserialize(used).ok()),
        })
    }
}

fn added(sum: &mut Usage, more: &Usage) {
    for (model, more) in more {
        let tokens = sum.entry(model.clone()).or_default();
        tokens.input = tokens.input.saturating_add(more.input);
        tokens.cache_write = tokens.cache_write.saturating_add(more.cache_write);
        tokens.cache_read = tokens.cache_read.saturating_add(more.cache_read);
        tokens.output = tokens.output.saturating_add(more.output);
    }
}

/// Record the requests that a decision leads to. Goals keep their order, and new ones are at the end.
pub(crate) fn record(before: &Queue, after: &mut Queue) {
    let mut old = before.goals().iter();
    for goal in &mut after.goals {
        let was = old.find(|was| was.id() == goal.id());
        let had = was.and_then(|was| was.text("token"));
        let Some(token) = goal.text("token").filter(|token| Some(*token) != had) else {
            continue;
        };
        // An older pefleet gives out tokens without a record of it, for example a daemon from before an update.
        // And nobody knows what an agent did for a goal before it was taken over.
        let skipped = goal.last_request() != had;
        let missed = skipped || !goal.get("adopted").is_null();
        let request = json!({
            "token": token,
            // During an errand, this is the gate.
            "step": crate::json::text(&goal.duty().name),
            "dir": alt(goal.get("workdir"), goal.get("cwd")),
        });
        if skipped {
            goal.mark_last_request("blurred");
        }
        let record = goal.object("usage");
        if missed {
            record.insert("partial".into(), true.into());
        }
        match record.get_mut("requests") {
            Some(Value::Array(requests)) => requests.push(request),
            _ => {
                record.insert("requests".into(), json!([request]));
            }
        }
    }
}

impl Goal {
    /// The token of the newest request in the record
    fn last_request(&self) -> Option<&str> {
        let requests = items(get(self.get("usage"), "requests"));
        get(requests.last()?, "token").as_str()
    }

    /// The present request has arrived.
    pub(crate) fn request_arrived(&mut self) {
        if self.last_request().is_some() && self.last_request() == self.text("token") {
            self.mark_last_request("arrived");
        }
    }

    fn mark_last_request(&mut self, key: &str) {
        if self.last_request().is_none() {
            return;
        }
        let requests = object_at(&mut self.0, "usage").get_mut("requests");
        let last = requests
            .and_then(Value::as_array_mut)
            .and_then(|r| r.last_mut());
        if let Some(Value::Object(last)) = last {
            last.insert(key.into(), true.into());
        }
    }

    fn requests(&self) -> Vec<Entry> {
        let entries = items(get(self.get("usage"), "requests"));
        let mut requests: Vec<Entry> = Vec::new();
        for (i, entry) in entries.iter().enumerate() {
            match Entry::read(i, entry) {
                Some(request) => requests.push(request),
                None => {
                    if let Some(last) = requests.last_mut() {
                        last.blurred = true;
                    }
                }
            }
        }
        if let Some(last) = requests.last_mut() {
            last.blurred |= self.text("token") != Some(&last.token);
        }
        requests
    }

    /// All requests, in their order. To tell what one has used, the agent has to know the others.
    pub fn asked(&self) -> Vec<Asked> {
        let requests = self.requests().into_iter();
        let asked = requests.map(|request| Asked {
            token: request.token,
            dir: request.dir,
            counted: request.used.is_some(),
        });
        asked.collect()
    }

    /// Is it time to store what the goal has used? Nothing more comes, unless a watcher or a person asks for it.
    pub fn wants_count(&self) -> bool {
        matches!(self.status(), Status::Done { .. })
            && !self.has_errand()
            && self.requests().iter().any(|r| r.used.is_none())
    }

    /// What each request has used, as far as it is stored or among the answers
    fn settled(requests: &[Entry], answers: &Answers) -> Vec<Option<Usage>> {
        let mut settled: Vec<Option<Usage>> = Vec::new();
        for (i, request) in requests.iter().enumerate() {
            if let Some(used) = &request.used {
                settled.push(used.clone());
                continue;
            }
            match answers.get(&request.token) {
                Some(Found::Used(used)) if !request.blurred => settled.push(Some(used.clone())),
                // Nobody has typed it, for example because its file was missing.
                Some(Found::NotThere) if !request.arrived && !request.blurred => {
                    settled.push(Some(Usage::new()))
                }
                Some(Found::Used(_)) => settled.push(None),
                _ => {
                    // Nobody knows where this one began, so its work may be in what the one before it seems to
                    // have used.
                    for (j, earlier) in requests[..i].iter().enumerate().rev() {
                        if earlier.used.is_some() {
                            break;
                        }
                        settled[j] = None;
                        if answers.get(&earlier.token) != Some(&Found::NotThere) {
                            break;
                        }
                    }
                    settled.push(None);
                }
            }
        }
        settled
    }

    /// What the steps have used. `answers` are about the requests that have no stored numbers.
    pub fn usage(&self, answers: &Answers) -> GoalUsage {
        let requests = self.requests();
        let settled = Goal::settled(&requests, answers);
        let mut steps: Vec<(String, Option<Usage>)> = Vec::new();
        for (request, used) in requests.iter().zip(settled) {
            match steps.iter_mut().find(|(step, _)| *step == request.step) {
                None => steps.push((request.step.clone(), used)),
                Some((_, sum)) => match (sum.as_mut(), used) {
                    (Some(sum), Some(used)) => added(sum, &used),
                    _ => *sum = None,
                },
            }
        }
        steps.sort_by_key(|(step, _)| self.step_pos(step).unwrap_or(usize::MAX));
        let record = self.get("usage");
        GoalUsage {
            complete: get(record, "partial").is_null()
                && self.get("adopted").is_null()
                && self.last_request() == self.text("token")
                && requests.len() == items(get(record, "requests")).len(),
            steps,
        }
    }

    /// Store what is known about the requests without numbers. False if one of them is not among the answers.
    pub(crate) fn store_usage(&mut self, answers: &Answers) -> bool {
        let requests = self.requests();
        let mut new = requests.iter().filter(|request| request.used.is_none());
        if !new.all(|request| answers.contains_key(&request.token)) {
            return false;
        }
        let settled = Goal::settled(&requests, answers);
        let entries = object_at(&mut self.0, "usage").get_mut("requests");
        let Some(Value::Array(entries)) = entries else {
            return true;
        };
        for (request, used) in requests.iter().zip(settled) {
            if request.used.is_none() {
                entries[request.at]["used"] = json!(used);
            }
        }
        true
    }
}
