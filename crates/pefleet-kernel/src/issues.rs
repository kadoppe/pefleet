//! Issues of a tracker, from which a person can make goals: whose text may be used, and which issues were taken.
//!
//! A tracker only reports facts. What follows from them is decided here, so that it is the same for every tracker, and
//! none can forget a rule.

use crate::json::{get, items, text};
use crate::queue::{Goal, Queue};
use crate::status::Time;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

/// How much older than the acceptance a change by somebody else has to be. Whoever accepts an issue may have had the
/// page open for a while, and has not seen what was changed meanwhile.
const READING_SECS: i64 = 600;

/// An issue as a tracker reports it. Every key has to be there. Keys that are not named here are ignored.
#[derive(Clone, Debug, Deserialize)]
pub struct Issue {
    /// A name that never changes, also if the issue gets another number or title
    pub item: String,
    /// Where a person finds it
    pub url: String,
    pub open: bool,
    pub title: String,
    pub text: String,
    pub author: Person,
    /// Every change of the title or the text
    pub edits: Vec<Edit>,
    /// Who has accepted it last, if it counts as accepted now
    #[serde(deserialize_with = "present")]
    pub accepted: Option<Edit>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Person {
    /// A name that never changes and that nobody else can get
    pub id: String,
    /// What people call them. This decides nothing.
    pub name: String,
}

/// Who did something, and when, by the clock of the tracker
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Edit {
    pub by: Person,
    pub at: Time,
}

/// The answer to `look`
#[derive(Clone, Debug, Deserialize)]
pub struct Looked {
    /// The account with which the tracker was asked
    pub me: Person,
    /// What cannot be found any more is left out.
    pub issues: Vec<Issue>,
}

/// It may be null, but it has to be there: a tracker that forgets it must not seem to say "nobody".
fn present<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Edit>, D::Error> {
    Option::deserialize(from)
}

/// Why the text of an issue may be used
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grounds<'a> {
    /// This person on the list has accepted it.
    Accepted(&'a Person),
    /// Nobody but people on the list has written it. This is the author.
    Written(&'a Person),
}

/// May goals be made from this issue? `people` are the IDs of those whose texts and whose acceptance count. If not, this
/// says why. The reason can contain names that strangers have chosen.
pub fn admit<'a>(issue: &'a Issue, people: &[String]) -> Result<Grounds<'a>, String> {
    let listed = |person: &Person| people.contains(&person.id);
    let named = |person: &Person| format!("{} ({})", person.name, person.id);
    if !issue.open {
        return Err("it is closed".into());
    }
    if people.is_empty() {
        return Err("the list of people whose issues count is empty".into());
    }
    let mut others = issue.edits.iter().filter(|edit| !listed(&edit.by));
    if let Some(accepted) = issue.accepted.as_ref().filter(|by| listed(&by.by)) {
        let late = |edit: &&Edit| edit.at > accepted.at.saturating_sub(READING_SECS);
        return match others.find(late) {
            Some(edit) => Err(format!(
                "{} has changed the text after it was accepted, or less than {} minutes before. Read it and accept it again",
                named(&edit.by),
                READING_SECS / 60
            )),
            None => Ok(Grounds::Accepted(&accepted.by)),
        };
    }
    let author = Some(&issue.author).filter(|author| !listed(author));
    match author.or_else(|| others.next().map(|edit| &edit.by)) {
        Some(stranger) => Err(format!(
            "nobody on the list of people has accepted it, and {}, who is not on it, has written or changed it",
            named(stranger)
        )),
        None => Ok(Grounds::Written(&issue.author)),
    }
}

/// An issue that goals were made from
#[derive(Clone, Debug, PartialEq)]
pub struct Taken<'a> {
    pub item: &'a str,
    pub goals: Vec<TakenBy<'a>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TakenBy<'a> {
    pub goal: &'a str,
    /// `None` if the goal has left the queue
    pub status: Option<String>,
    /// Did it only plan the work? See [`Goal::only_planned`](crate::queue::Goal::only_planned). A goal that has left the
    /// queue counts if that was noted when it left.
    pub planned: bool,
}

impl Taken<'_> {
    /// Who has taken it, for a person
    pub fn in_words(&self) -> String {
        let goals = self.goals.iter().map(|by| {
            let status = by.status.as_deref().unwrap_or("no longer in the queue");
            format!("{} ({status})", by.goal)
        });
        goals.collect::<Vec<_>>().join(", ")
    }
}

impl Queue {
    /// All issues that goals were ever made from. Fails if the record of them cannot be read.
    pub fn taken(&self) -> Result<Vec<Taken<'_>>, String> {
        let record = self.taken_record()?.into_iter().flatten();
        let all = record.map(|(item, about)| {
            let plans = items(get(about, "plans"));
            let goals = items(get(about, "goals")).iter().filter_map(Value::as_str);
            let goals = goals.map(|goal| {
                let here = self.taker(goal, item);
                TakenBy {
                    goal,
                    status: here.map(|g| text(g.get("status"))),
                    planned: match here {
                        Some(here) => here.only_planned(),
                        None => plans.iter().any(|known| known == goal),
                    },
                }
            });
            Taken {
                item,
                goals: goals.collect(),
            }
        });
        Ok(all.collect())
    }

    /// The goal in the queue that has taken the issue. Another goal can have got the ID since.
    fn taker(&self, id: &str, item: &str) -> Option<&Goal> {
        self.goal(id)
            .filter(|goal| get(goal.get("from"), "item") == item)
    }
}
