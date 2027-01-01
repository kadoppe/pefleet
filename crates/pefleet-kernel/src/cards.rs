//! What a person has to decide, as a card that says it for somebody who has forgotten everything: what has to be in one,
//! whether it is still about its goal, and what goes first.
//!
//! No decision about the queue depends on what a card says. A goal that needs a person does so with or without one. Only at
//! a gate with `only_if_asked`, it matters whether the worker has written one, or has said that nothing is open.

pub mod login;
pub mod reconcile;
pub mod until;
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
/// The most characters of a text that a person writes as their answer
pub const ANSWER: usize = 4000;
/// How many options a card can have, and the most characters of one
const OPTIONS: std::ops::RangeInclusive<usize> = 2..=6;
const OPTION: usize = 100;
/// The most characters of the name of a program that reads an answer
const PROGRAM: usize = 60;

/// What has to be in a card, and what it says
const REQUIRED: [(&str, &str); 5] = [
    (
        "title",
        "the question in short, naming the action and scope on one line",
    ),
    (
        "about",
        "what this is about, why now and where to verify the evidence, or what check is missing",
    ),
    (
        "decide",
        "what the person has to decide, what each choice changes and the cost of waiting",
    ),
    (
        "recommend",
        "what you would do and which fact supports that choice",
    ),
    (
        "unsure",
        "what was not checked, and what can go wrong. If there is nothing, say so",
    ),
];

const CONTEXT: [(&str, &str); 5] = [
    (
        "purpose",
        "the intended result, safe to display without the prompt",
    ),
    ("progress", "what is done and what remains"),
    ("obstacle", "what you tried and what you ran into"),
    ("waits", "what is blocked and what would unblock it"),
    ("reason", "the fact supporting the recommendation"),
];

pub fn check_purpose(value: &str) -> Result<(), String> {
    if value.chars().count() > 200
        || value.split('\n').count() > 2
        || value
            .split('\n')
            .any(|line| line.trim().is_empty() || line.contains(char::is_control))
    {
        return Err(
            "purpose needs one or two nonempty lines of at most 200 characters in total".into(),
        );
    }
    Ok(())
}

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
    /// The ways to choose from, if the answer is not yes or no
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    /// The number of the option that a yes stands for, from 1 on. The answer that is kept is that option.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yes: Option<usize>,
    // Older cards must round-trip without extra keys, including in the card identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub obstacle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pick: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_only: Option<bool>,
}

/// The other form of what an author writes: each text begins on a line of its own with its key and a colon, and goes on
/// until the next key. Claude Code refuses to run a command with JSON in it, whatever it has been allowed, and this has no
/// braces and needs no escapes. `None` if it does not begin with a key. The second line of a key says that it was there before.
pub fn from_lines(written: &str) -> Option<Result<Value, String>> {
    let keys = REQUIRED.map(|(key, _)| key);
    let key_of = |line: &str| {
        let (key, rest) = line.split_once(':')?;
        let mut known = keys.into_iter().chain(CONTEXT.map(|(key, _)| key)).chain([
            "blocks",
            "more",
            "options",
            "yes",
            "until",
            "pick",
            "wait_only",
        ]);
        Some((known.find(|known| *known == key)?, rest.trim().to_string()))
    };
    let mut texts: Vec<(&str, String)> = Vec::new();
    for line in written.trim().lines() {
        match key_of(line) {
            Some((key, _)) if texts.iter().any(|(other, _)| *other == key) => {
                return Some(Err(format!("{key} is there twice")));
            }
            Some(text) => texts.push(text),
            None => {
                let (_, text) = texts.last_mut()?;
                text.push('\n');
                text.push_str(line);
            }
        }
    }
    let values = texts.into_iter().map(|(key, text)| {
        let value = match key {
            "more" | "options" => {
                let lines = text.lines().map(str::trim);
                let lines = lines.map(|line| line.strip_prefix("- ").unwrap_or(line));
                lines.filter(|line| !line.is_empty()).collect()
            }
            // A number. What is none is refused where the keys are checked.
            "wait_only" if text.trim() == "true" => Value::Bool(true),
            "yes" | "pick" => text
                .trim()
                .parse()
                .map_or_else(|_| text.trim().into(), |yes: u64| yes.into()),
            _ => Value::from(text.trim()),
        };
        (key.to_string(), value)
    });
    Some(Ok(Value::Object(values.collect())))
}

impl Text {
    /// Read what an author has written. If something is missing, this says what belongs there, with a line for each.
    pub fn read(written: &Value, about_goal: bool) -> Result<Text, String> {
        let extended =
            CONTEXT.iter().any(|(k, _)| written.get(k).is_some()) || written.get("pick").is_some();
        Self::parse(written, about_goal, extended)
    }

    /// Strictly check new operator and worker submissions. Programs and old requests
    /// keep their own contract. A goal's explicit summary is authoritative.
    pub fn author(
        mut written: Value,
        about_goal: bool,
        purpose: Option<&str>,
    ) -> Result<Text, String> {
        if let (Some(goal), Some(map)) = (purpose, written.as_object_mut()) {
            if map.get("purpose").is_some_and(|v| v != goal) {
                return Err(
                    "purpose differs from the goal. Omit purpose to use the goal summary".into(),
                );
            }
            map.insert("purpose".into(), goal.into());
        }
        Self::parse(&written, about_goal, true)
    }

    fn parse(written: &Value, about_goal: bool, author: bool) -> Result<Text, String> {
        let Some(written) = written.as_object() else {
            return Err(format!(
                "a card is one JSON object with the keys {}",
                REQUIRED.map(|(key, _)| key).join(", ")
            ));
        };
        let mut wrong = Vec::new();
        let waiting = author && written.get("wait_only") == Some(&Value::Bool(true));
        if author && written.contains_key("wait_only") && !waiting {
            wrong.push("wait_only must be true or omitted".into());
        }
        if waiting {
            for key in [
                "decide",
                "recommend",
                "reason",
                "options",
                "yes",
                "pick",
                "blocks",
            ] {
                if written.contains_key(key) {
                    wrong.push(format!("leave out {key} for wait_only"));
                }
            }
        } else if author {
            if let Some(options) = written.get("options").and_then(Value::as_array) {
                let pick = written.get("pick").and_then(Value::as_u64);
                if !pick.is_some_and(|i| (1..=options.len() as u64).contains(&i)) {
                    wrong.push("pick is missing or invalid: name the recommended option by number, starting at 1".into());
                }
            } else if written.contains_key("pick") {
                wrong.push("leave out pick without options".into());
            }
        }
        for (key, says) in REQUIRED
            .into_iter()
            .chain(CONTEXT.into_iter().filter(|_| author))
        {
            if waiting && matches!(key, "decide" | "recommend" | "reason") {
                continue;
            }
            match written.get(key) {
                Some(Value::String(text)) if !text.trim().is_empty() => {
                    if author && text.chars().any(|c| c.is_control() && c != '\n') {
                        wrong.push(format!("{key} contains a control character"));
                    }
                    if key == "purpose"
                        && let Err(why) = check_purpose(text)
                    {
                        wrong.push(why);
                    }
                }
                None | Some(Value::Null | Value::String(_)) => {
                    wrong.push(format!("{key} is missing: {says}"));
                }
                Some(_) => wrong.push(format!("{key} has to be a text: {says}")),
            }
        }
        if author {
            if written
                .get("more")
                .and_then(Value::as_array)
                .is_some_and(|links| {
                    links
                        .iter()
                        .filter_map(Value::as_str)
                        .any(|line| line.trim().is_empty() || line.contains(char::is_control))
                })
            {
                wrong.push("more needs one nonempty target per line".into());
            }
            if written
                .get("title")
                .and_then(Value::as_str)
                .is_some_and(|s| s.contains('\n'))
            {
                wrong.push("title needs a single line".into());
            }
        }
        wrong.extend(optional(written, about_goal));
        let known = |key: &&String| {
            let mut required = REQUIRED.iter();
            required.any(|(name, _)| name == key)
                || ["blocks", "more", "options", "yes"].contains(&key.as_str())
                || author
                    && (CONTEXT.iter().any(|(name, _)| name == key)
                        || matches!(key.as_str(), "pick" | "wait_only"))
        };
        let unknown = written.keys().filter(|key| !known(key));
        wrong.extend(unknown.map(|key| format!("a card has no key {}", visible(key))));
        if !wrong.is_empty() {
            return Err(wrong.join("\n"));
        }
        let mut fields = written.clone();
        if waiting {
            for key in ["decide", "recommend"] {
                fields.insert(key.into(), "".into());
            }
        }
        let text = serde_json::from_value(Value::Object(fields));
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
        let more = self
            .blocks
            .iter()
            .chain(&self.more)
            .chain(&self.options)
            .chain(&self.purpose)
            .chain(&self.progress)
            .chain(&self.obstacle)
            .chain(&self.reason)
            .chain(&self.waits);
        let all: usize = texts.into_iter().chain(more).map(|text| length(text)).sum();
        if title + all > ALL {
            return Err(format!(
                "all texts together have {} characters, at most {ALL}. What needs more is a document: name it in more",
                title + all
            ));
        }
        Ok(())
    }

    /// May a card with this text be about a goal at this stop? At a gate, the answer is yes or no.
    pub fn may_stand_at(&self, stop: &Stop) -> Result<(), String> {
        if self.wait_only == Some(true) && stop.why != "park" {
            return Err("wait_only requires a park".into());
        }
        if stop.is_gate() && !self.options.is_empty() {
            return Err(
                "leave out options: at a gate, the answer is yes or no. For another question, write a card of its own"
                    .into(),
            );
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
    if let Some(options) = written.get("options") {
        let fine = |option: &Value| {
            option.as_str().is_some_and(|option| {
                !option.trim().is_empty()
                    && option.chars().count() <= OPTION
                    && !option.contains(char::is_control)
            })
        };
        let options = options.as_array();
        if !options.is_some_and(|all| OPTIONS.contains(&all.len()) && all.iter().all(fine)) {
            wrong.push(format!(
                "options has to be a list of {} to {} texts, each on one line of at most {OPTION} characters. Without options, the answer is yes or no",
                OPTIONS.start(),
                OPTIONS.end()
            ));
        }
    }
    if let Some(yes) = written.get("yes").filter(|yes| !yes.is_null()) {
        let options = written.get("options").and_then(Value::as_array);
        let count = options.map_or(0, Vec::len) as u64;
        if !yes.as_u64().is_some_and(|yes| (1..=count).contains(&yes)) {
            wrong.push("yes has to be the number of one of the options, from 1 on".into());
        }
    }
    wrong
}

/// May a question that is about no goal have this name? The same characters as in the ID of a goal
pub fn is_name(name: &str) -> bool {
    is_id(name, 29) && !name.contains('\n')
}

/// May a program that reads an answer itself have this name? Such as that of an extension. It can be shown, and put into a
/// command, as it is.
pub fn is_program(name: &str) -> bool {
    name.len() <= PROGRAM
        && name.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b))
}

impl Goal {
    /// A continuation can fail and park again within the same second.
    /// A reading errand borrows the token of the stopped step.
    pub fn park_identity(&self) -> Value {
        let token = self
            .get("errand")
            .get("step_token")
            .unwrap_or_else(|| self.get("token"));
        serde_json::json!([self.get("wait_id"), token])
    }

    /// Without a repository or worktree, a branch name is only a plan for later.
    pub fn card_branch(&self) -> Option<&str> {
        self.text("repo").or_else(|| self.text("worktree"))?;
        self.text("branch")
    }
}

/// Where a goal has stopped for a person, or will stop next
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Stop {
    /// `gate` or `park`
    pub why: String,
    pub gate: Option<String>,
    pub since: Option<Time>,
    /// Only if the card was written before the goal got to the gate: when the step before it began. Nobody knew `since`
    /// then. Each time the goal comes to a gate, it has another one, and a fix for a check does not change it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Time>,
    /// A worker can ask for a decision before it parks. Only this request can reach that stop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
}

impl Stop {
    fn is_gate(&self) -> bool {
        self.why == "gate"
    }

    /// By its status alone. While its conditions are asked or its worker is on an errand, a goal is at its gate too,
    /// although nobody has to do anything for that moment.
    pub fn of(goal: &Goal) -> Option<Stop> {
        match goal.status() {
            Status::Gate { since, .. } => Some(Stop {
                why: "gate".into(),
                gate: goal.cur_step().map(|gate| gate.name()),
                since,
                request: None,
                after: None,
            }),
            Status::Park { .. } => Some(Stop {
                why: "park".into(),
                gate: None,
                since: goal.time("parked_at"),
                request: None,
                after: None,
            }),
            _ => None,
        }
    }

    /// The gate after the step that the worker is at. It can write the card for that one before it declares completion, so
    /// that the card is there when the goal arrives.
    pub fn ahead(goal: &Goal) -> Option<Stop> {
        if !matches!(goal.status(), Status::Running { .. }) {
            return None;
        }
        Some(Stop {
            why: "gate".into(),
            gate: Some(goal.next_gate()?.name()),
            since: None,
            request: None,
            after: Some(goal.time("step_started_at")?),
        })
    }

    /// An errand keeps its key even if a reminder gives it a new declaration token.
    pub fn for_park(goal: &Goal, token: &str) -> Option<Stop> {
        if matches!(goal.status(), Status::Park { .. }) && goal.writes_card() {
            let key = goal.get("errand").get("key")?.as_str()?;
            return Stop::of(goal).filter(|_| key.strip_prefix("card:") == Some(token));
        }
        (matches!(goal.status(), Status::Running { .. }) && goal.text("token") == Some(token)).then(
            || Stop {
                why: "park".into(),
                gate: None,
                since: None,
                after: None,
                request: Some(token.into()),
            },
        )
    }

    /// Is this the gate for questions after the step of the goal, in this turn of it? Also while the goal is parked there
    fn is_question_of(&self, goal: &Goal) -> bool {
        // A parked goal can be on a card errand. That does not end a question for the next gate.
        let gate = goal
            .step_idx()
            .checked_add(1)
            .and_then(|index| goal.step(index))
            .filter(|step| step.is_only_if_asked())
            .map(|gate| gate.name());
        self.is_gate()
            && gate.is_some()
            && self.gate == gate
            && self.after.is_some()
            && self.after == goal.time("step_started_at")
    }

    /// Is the goal at this stop, or still on its way to it?
    fn holds_for(&self, goal: &Goal) -> bool {
        if let Some(token) = &self.request {
            let step = goal
                .get("errand")
                .get("step_token")
                .unwrap_or_else(|| goal.get("token"));
            return self.why == "park"
                && matches!(goal.status(), Status::Running { .. } | Status::Park { .. })
                && step == token;
        }
        let Some(after) = self.after else {
            return Stop::of(goal).as_ref() == Some(self);
        };
        match goal.status() {
            Status::Gate { .. } => {
                goal.time("step_started_at") == Some(after)
                    && goal.cur_step().map(|gate| gate.name()) == self.gate
            }
            _ => Stop::ahead(goal).as_ref() == Some(self),
        }
    }
}

/// The statement of a worker that nothing is open at the gate after its step. It is kept where its card would be, so there
/// is never both.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Nothing {
    /// Always true. It tells the file from a card.
    pub nothing_open: bool,
    pub goal: String,
    /// The directory with the state of its queue
    pub home: String,
    /// The session of the agent that has said it
    pub by: Option<String>,
    pub said_at: Time,
    pub stop: Stop,
}

impl Nothing {
    /// What its worker says now. `None` if the goal is not at the step before such a gate.
    pub fn of(goal: &Goal, home: String, by: Option<String>, now: Time) -> Option<Nothing> {
        let said = Nothing {
            nothing_open: true,
            goal: goal.id().into(),
            home,
            by,
            said_at: now,
            stop: Stop {
                why: "gate".into(),
                gate: Some(goal.next_question()?.name()),
                since: None,
                request: None,
                after: goal.time("step_started_at"),
            },
        };
        said.holds_for(goal).then_some(said)
    }

    /// Is it about what the goal does now? It counts for one turn of the step before the gate, also while the goal is
    /// parked there: a person can make up for what the worker has left out, and then use `accept`.
    pub fn holds_for(&self, goal: &Goal) -> bool {
        self.is_about(goal) && matches!(goal.status(), Status::Running { .. } | Status::Park { .. })
    }

    /// Can it still hold, or hold again? While a parked goal is on its way back to its worker, it says nothing, and must
    /// not get lost.
    pub fn is_about(&self, goal: &Goal) -> bool {
        self.nothing_open && self.goal == goal.id() && self.stop.is_question_of(goal)
    }
}

/// What the worker has said about the gate after its step, if the goal stops there only for a question
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Asks {
    /// There is a card with questions.
    Card,
    /// It has said that nothing is open.
    Nothing,
    /// Neither. It may have forgotten it, so this never counts as nothing.
    Unsaid,
}

impl Asks {
    /// `kept` is what is in the place of the card, whatever that is. An older one, or a damaged one, says nothing.
    pub fn of(goal: &Goal, kept: &Value) -> Asks {
        if Nothing::deserialize(kept).is_ok_and(|said| said.holds_for(goal)) {
            return Asks::Nothing;
        }
        let is_there = matches!(goal.status(), Status::Running { .. } | Status::Park { .. });
        match is_there && Card::deserialize(kept).is_ok_and(|card| card.asks_ahead(goal)) {
            true => Asks::Card,
            false => Asks::Unsaid,
        }
    }
}

/// What kind of answer a person has given
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Yes,
    No,
    Option,
    Text,
    /// From a later version. Without this, nobody could read the card any more, and a new one would replace it.
    #[serde(untagged)]
    Other(String),
}

/// What the person has answered to a card
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Answer {
    pub answer: Kind,
    /// The number of the option, from 1 on
    pub option: Option<usize>,
    /// What the person has written, or the text of the option
    pub text: String,
    pub at: Time,
    /// Where the person has answered
    pub via: String,
    /// When an agent has read it, and which session that was, if that is known. From then on, it is used.
    pub taken_at: Option<Time>,
    pub taken_by: Option<String>,
    /// What a later version has written
    #[serde(flatten)]
    pub rest: Map,
}

/// A card as it is kept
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
    /// The goal whose worker has written it. Usually, that is whoever looks after the queue, and there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<String>,
    /// The program that reads the answer itself. Then it is for no agent. This avoids accidents, and protects from nobody.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// The goal that a question belongs to. It is no card about that goal, but ends with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub with: Option<String>,
    /// The oldest first. Only the last one can still wait for somebody to take it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub answers: Vec<Answer>,
    /// What an agent has done about it
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<String>,
    /// What a later version has written. A view that is open for days writes answers into cards, and must not lose this.
    /// It has to stay the last one, because it gets what the others have left.
    #[serde(flatten)]
    pub rest: Map,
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

/// How the goal of a card has ended
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum End {
    Done,
    /// It was taken out of the queue, or cleaned up after it was done.
    Left,
}

impl Card {
    /// Has the worker asked this at the gate for questions after the step of the goal, in this turn of it? If the goal is
    /// parked then, nobody sees the card for now, but the questions are still open.
    pub fn asks_ahead(&self, goal: &Goal) -> bool {
        let stop = self.stop.as_ref();
        self.goal.as_deref() == Some(goal.id())
            && stop.is_some_and(|stop| stop.is_question_of(goal))
    }

    /// The goal that decides whether this card is over, if there is one
    pub fn about(&self) -> Option<&str> {
        self.goal.as_deref().or(self.with.as_deref())
    }

    /// `goal` is the one of [`Card::about`] in its queue now. `tip` is the commit of its branch and `files` the fingerprint,
    /// both empty if there is none. What nobody knows at the moment is `None`, and says nothing against the card.
    pub fn fit(&self, goal: Option<&Goal>, tip: Option<&str>, files: Option<&str>) -> Fit {
        if self.goal.is_none() {
            let is_done = |goal: &Goal| matches!(goal.status(), Status::Done { .. });
            return match self.with.is_some() && goal.is_none_or(is_done) {
                true => Fit::Over,
                false => Fit::Now,
            };
        }
        let stop = self.stop.as_ref();
        if !stop.is_some_and(|stop| goal.is_some_and(|goal| stop.holds_for(goal)))
            || self
                .rest
                .get("park_identity")
                .is_some_and(|id| goal.is_none_or(|g| *id != g.park_identity()))
        {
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

    /// Has the goal of this card ended? `goal` is the one of [`Card::goal`] in its queue now. A question that belongs to no
    /// goal ends with none, also if it waits for one.
    pub fn end(&self, goal: Option<&Goal>) -> Option<End> {
        self.goal.as_ref()?;
        match goal.map(Goal::status) {
            None => Some(End::Left),
            Some(Status::Done { .. }) => Some(End::Done),
            Some(_) => None,
        }
    }

    /// The answer that nobody has taken yet
    pub fn waiting_answer(&self) -> Option<&Answer> {
        self.answers.last().filter(|last| last.taken_at.is_none())
    }

    /// Can a person answer this card like that? A yes or no at a gate is a verdict, which is not for the agent.
    pub fn may_answer(&self, answer: &Answer) -> Result<(), String> {
        if self.waiting_answer().is_some() {
            return Err("It has an answer already.".into());
        }
        if self.text.wait_only == Some(true) && answer.answer != Kind::Text {
            return Err("No decision requested while waiting for a condition.".into());
        }
        let options = &self.text.options;
        match answer.answer {
            Kind::Yes | Kind::No if self.stop.as_ref().is_some_and(Stop::is_gate) => {
                Err("A yes or no at a gate is not for the agent.".into())
            }
            Kind::Yes | Kind::No if !options.is_empty() => Err("Choose one of the options.".into()),
            Kind::Option => {
                let number = answer.option.and_then(|number| number.checked_sub(1));
                match number.and_then(|at| options.get(at)) {
                    Some(_) => Ok(()),
                    None => Err("There is no such option.".into()),
                }
            }
            Kind::Text if answer.text.trim().is_empty() => Err("Nothing is written yet.".into()),
            Kind::Text if answer.text.chars().count() > ANSWER => {
                Err(format!("The text has more than {ANSWER} characters."))
            }
            _ => Ok(()),
        }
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
