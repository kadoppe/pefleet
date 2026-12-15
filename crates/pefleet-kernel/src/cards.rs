//! What a person has to decide, as a card that says it for somebody who has forgotten everything: what has to be in one,
//! whether it is still about its goal, and what goes first.
//!
//! No decision about the queue depends on a card. A goal that needs a person does so with or without one.

use crate::json::Map;
use crate::problems::is_id;
use crate::queue::Goal;
use crate::status::{Status, Time};
use crate::text::visible;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The most characters of a title, and of all texts of a card together
const TITLE: usize = 100;
const ALL: usize = 4000;

/// What has to be in a card, and what it says
const REQUIRED: [(&str, &str); 5] = [
    (
        "title",
        "the question in short, on one line, such as \"Let search include tags?\"",
    ),
    (
        "about",
        "what this is about, for somebody who has forgotten it: why it exists, who wanted it, and what changes",
    ),
    (
        "decide",
        "what the person has to decide, and what happens after a yes",
    ),
    (
        "recommend",
        "what you would do, and why. \"No opinion, because ...\" is an answer too",
    ),
    (
        "unsure",
        "what was not checked, and what can go wrong. If there is nothing, say so",
    ),
];

/// What the author of a card has written
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Text {
    pub title: String,
    pub about: String,
    pub decide: String,
    pub recommend: String,
    pub unsure: String,
    /// What waits for the answer. Of a goal, the queue knows that.
    #[serde(default)]
    pub blocks: Option<String>,
    /// Links and files
    #[serde(default)]
    pub more: Vec<String>,
}

impl Text {
    /// Read what an author has written. If something is missing, this says what belongs there, with a line for each.
    pub fn read(written: &Value, about_goal: bool) -> Result<Text, String> {
        let Some(written) = written.as_object() else {
            return Err(format!(
                "a card is one JSON object with the keys {}",
                REQUIRED.map(|(key, _)| key).join(", ")
            ));
        };
        let mut wrong = Vec::new();
        for (key, says) in REQUIRED {
            match written.get(key) {
                Some(Value::String(text)) if !text.trim().is_empty() => {}
                None | Some(Value::Null | Value::String(_)) => {
                    wrong.push(format!("{key} is missing: {says}"));
                }
                Some(_) => wrong.push(format!("{key} has to be a text: {says}")),
            }
        }
        wrong.extend(optional(written, about_goal));
        let known = |key: &&String| {
            let mut required = REQUIRED.iter();
            required.any(|(name, _)| name == key) || ["blocks", "more"].contains(&key.as_str())
        };
        let unknown = written.keys().filter(|key| !known(key));
        wrong.extend(unknown.map(|key| format!("a card has no key {}", visible(key))));
        if !wrong.is_empty() {
            return Err(wrong.join("\n"));
        }
        let text = serde_json::from_value(Value::Object(written.clone()));
        let text: Text = text.map_err(|error| error.to_string())?;
        text.fits()?;
        Ok(text)
    }

    fn fits(&self) -> Result<(), String> {
        let length = |text: &str| text.chars().count();
        let title = length(&self.title);
        if title > TITLE || self.title.trim().contains(char::is_control) {
            return Err(format!(
                "title has to be one line of at most {TITLE} characters, without control characters. It has {title}"
            ));
        }
        let texts = [&self.about, &self.decide, &self.recommend, &self.unsure];
        let more = self.blocks.iter().chain(&self.more);
        let all: usize = texts.into_iter().chain(more).map(|text| length(text)).sum();
        if title + all > ALL {
            return Err(format!(
                "all texts together have {} characters, at most {ALL}. What needs more is a document: name it in more",
                title + all
            ));
        }
        Ok(())
    }
}

/// What is wrong with the keys that can be missing
fn optional(written: &Map, about_goal: bool) -> Vec<String> {
    let mut wrong = Vec::new();
    match written.get("blocks") {
        None | Some(Value::Null) => {}
        Some(_) if about_goal => {
            wrong.push("leave out blocks: pefleet knows what waits for a goal".into());
        }
        Some(Value::String(_)) => {}
        Some(_) => wrong.push("blocks has to be a text: what waits for the answer".into()),
    }
    if let Some(more) = written.get("more") {
        let texts = more.as_array();
        if !texts.is_some_and(|texts| texts.iter().all(Value::is_string)) {
            wrong.push("more has to be a list of texts, such as links and files".into());
        }
    }
    wrong
}

/// May a question that is about no goal have this name? The same characters as in the ID of a goal
pub fn is_name(name: &str) -> bool {
    is_id(name, 29) && !name.contains('\n')
}

/// Where a goal has stopped for a person
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Stop {
    /// `gate` or `park`
    pub why: String,
    pub gate: Option<String>,
    pub since: Option<Time>,
}

impl Stop {
    /// By its status alone. While its conditions are asked or its worker is on an errand, a goal is at its gate too,
    /// although nobody has to do anything for that moment.
    pub fn of(goal: &Goal) -> Option<Stop> {
        match goal.status() {
            Status::Gate { since, .. } => Some(Stop {
                why: "gate".into(),
                gate: goal.cur_step().map(|gate| gate.name()),
                since,
            }),
            Status::Park { .. } => Some(Stop {
                why: "park".into(),
                gate: None,
                since: goal.time("parked_at"),
            }),
            _ => None,
        }
    }
}

/// A card as it is kept. Keys that are not named here are ignored, because a later version can have more.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Card {
    /// The goal, or the name of a question that is about none
    pub name: String,
    #[serde(flatten)]
    pub text: Text,
    pub goal: Option<String>,
    /// Both only for a goal. The commit is the one that the author has read.
    pub stop: Option<Stop>,
    pub commit: Option<String>,
    /// A fingerprint of the files that the last step had to write
    pub files: Option<String>,
    /// The directory with the state of its queue. Without a queue, `dir` says where it was written.
    pub home: Option<String>,
    pub dir: Option<String>,
    /// What people call the place that it comes from
    pub from: String,
    /// The session of the agent that has written it
    pub by: Option<String>,
    pub asked_at: Time,
}

/// Is a card still about what it says?
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    Now,
    /// The goal has not moved on, but there is something that the author has not read.
    Changed,
    Over,
}

impl Card {
    /// `goal` is the one of that name in its queue now. `tip` is the commit of its branch and `files` the fingerprint,
    /// both empty if there is none. What nobody knows at the moment is `None`, and says nothing against the card.
    pub fn fit(&self, goal: Option<&Goal>, tip: Option<&str>, files: Option<&str>) -> Fit {
        if self.goal.is_none() {
            return Fit::Now;
        }
        if self.stop.is_none() || goal.and_then(Stop::of) != self.stop {
            return Fit::Over;
        }
        let differs = |then: &Option<String>, now: Option<&str>| {
            now.is_some_and(|now| now != then.as_deref().unwrap_or_default())
        };
        if differs(&self.commit, tip) || differs(&self.files, files) {
            return Fit::Changed;
        }
        Fit::Now
    }

    /// Does anything wait for the answer, as far as the author says?
    pub fn blocks(&self) -> bool {
        let blocks = self.text.blocks.as_deref().unwrap_or_default();
        !blocks.trim().is_empty()
    }
}

/// Where a goal that needs a person comes: 0, 1 and then 2, and within each the oldest first. A quick decision is 0,
/// because it takes a minute, and whatever comes after it loses no more than that. Of the others, the number of those that wait does
/// not count, because it changes all the time, and the list would move while somebody reads it. A worker at a dialog keeps
/// its slot, and is parked soon.
pub fn rank(goal: &Goal, holds_up: bool) -> u8 {
    let at_dialog = goal.at_dialog().is_some();
    if goal.needs_quick_decision() && !at_dialog {
        return 0;
    }
    rank_if(holds_up || goal.is_urgent() || at_dialog)
}

/// The same for a question that is about no goal
pub fn rank_of_question(card: &Card) -> u8 {
    rank_if(card.blocks())
}

fn rank_if(is_first: bool) -> u8 {
    if is_first { 1 } else { 2 }
}
