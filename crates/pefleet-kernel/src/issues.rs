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

use crate::{Config, Status};
use serde::Serialize;
use serde_json::json;
use std::collections::BTreeMap;

/// The admission counter also advances when somebody reuses a goal name.
/// A witness covers exactly the group that was reviewed.
#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Progress {
    pub generation: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub whole: Option<Coverage>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub removed: BTreeMap<String, String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Coverage {
    goal: String,
    commit: String,
    gate: String,
    generation: u64,
    finished: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct WorkOnIssue {
    pub url: String,
    pub generation: u64,
    pub entry: Option<String>,
    pub active: bool,
    // Local triage also needs these facts when the mirror is disabled.
    #[serde(skip)]
    pub parked: Vec<String>,
    #[serde(skip)]
    pub needs_owner: bool,
    /// Current takers take precedence over outcomes saved before ID reuse.
    #[serde(skip)]
    pub parts: BTreeMap<String, String>,
    #[serde(skip)]
    pub finished: Option<String>,
    pub target: &'static str,
    pub reason: &'static str,
    pub goals: String,
    pub evidence: Value,
    #[serde(skip)]
    stamps: Value,
}

impl Queue {
    fn linked<'a>(&'a self, item: &'a str) -> impl Iterator<Item = &'a Goal> {
        self.goals()
            .iter()
            .filter(move |g| g.get("from")["item"] == item)
    }

    pub fn issue_generation(&self, item: &str) -> Option<u64> {
        self.progress(item).ok().map(|p| p.generation)
    }

    fn progress(&self, item: &str) -> Result<Progress, String> {
        let record = &self.top("taken")[item];
        match record.get("progress") {
            None => Ok(Progress::default()),
            Some(p) => serde_json::from_value::<Progress>(p.clone())
                .ok()
                .filter(|p| {
                    p.generation > 0
                        && p.whole.as_ref().is_none_or(|w| {
                            w.generation == p.generation
                                && !w.commit.is_empty()
                                && !w.gate.is_empty()
                                && items(&record["goals"]).iter().any(|id| id == &w.goal)
                        })
                })
                .ok_or_else(|| "check issue progress".into()),
        }
    }

    fn group(&self, item: &str) -> Value {
        let stamps: Vec<_> = self
            .linked(item)
            .map(|g| json!([g.id(), g.stamp(), g.get("gate_since"), g.get("approvals")]))
            .collect();
        json!([item, self.top("taken")[item], stamps])
    }

    pub fn issue_group(&self, id: &str) -> Option<Value> {
        let item = self.goal(id)?.get("from")["item"].as_str()?;
        let scope: Vec<_> = self
            .linked(item)
            .map(|g| json!([g.get("steps"), g.get("prompt")]))
            .collect();
        Some(json!([self.group(item), scope]))
    }

    /// Scope only. The inbox checks ordinary approval separately, and approval
    /// checks the observed issue group again under the queue lock.
    pub fn can_review_whole_issue(&self, id: &str, commit: &str) -> bool {
        self.review_scope(id, commit, None).is_ok()
    }

    fn review_scope(
        &self,
        id: &str,
        commit: &str,
        seen: Option<&Value>,
    ) -> Result<(String, Progress, String), String> {
        let g = self.goal(id).ok_or("missing goal")?;
        let item = g.get("from")["item"]
            .as_str()
            .ok_or("--whole-issue needs --from")?
            .to_owned();
        let p = self.progress(&item)?;
        if seen.is_some_and(|group| self.issue_group(id).as_ref() != Some(group))
            || commit.is_empty()
            || g.get("base_commit") == commit
            || g.only_planned()
            || (g.step_idx() + 1..g.step_count()).any(|i| g.step(i).is_some_and(|s| s.is_gate()))
            || !self
                .taken()?
                .iter()
                .any(|t| t.item == item && t.goals.iter().any(|t| t.goal == id))
            || self.linked(&item).any(|other| {
                other.id() != id
                    && (!matches!(other.status(), Status::Done { .. })
                        || other.for_person().is_some()
                        || other.has_errand())
            })
        {
            return Err("--whole-issue needs the final review of committed work and no other unfinished goal on this issue".into());
        }
        Ok((item, p, g.step_name()))
    }

    pub(crate) fn confirm_issue(
        &mut self,
        id: &str,
        commit: &str,
        seen: &Value,
    ) -> Result<(), String> {
        let (item, mut p, gate) = self.review_scope(id, commit, Some(seen))?;
        // A personal review can establish new evidence for an older admission.
        p.generation = p.generation.max(1);
        p.whole = Some(Coverage {
            goal: id.into(),
            commit: commit.into(),
            gate,
            generation: p.generation,
            finished: false,
        });
        self.save_progress(&item, &p);
        Ok(())
    }

    pub(crate) fn admitted(&mut self, item: &str, id: &str, entry: Option<String>) {
        if let Ok(mut p) = self.progress(item)
            && let Some(next) = p.generation.checked_add(1)
        {
            p.generation = next;
            p.entry = p.entry.or(entry);
            p.whole = None;
            p.removed.remove(id);
            self.save_progress(item, &p);
        }
    }

    /// Keep the result even when a fast cleanup happens between two observations.
    pub(crate) fn left_issue(&mut self, item: &str, id: &str) {
        if let Ok(mut p) = self.progress(item)
            && p.generation > 0
            && let Some(g) = self.taker(id, item)
        {
            let outcome = if !matches!(g.status(), Status::Done { .. }) {
                "removed"
            } else if g.only_planned() {
                "plan"
            } else if p.whole.as_ref().is_some_and(|w| w.goal == id && w.finished)
                && g.for_person().is_none()
                && !g.has_errand()
            {
                "whole"
            } else {
                "unconfirmed"
            };
            if outcome != "whole" && p.whole.as_ref().is_some_and(|w| w.goal == id) {
                p.whole = None;
            }
            p.removed.insert(id.into(), outcome.into());
            self.save_progress(item, &p);
        }
    }

    pub(crate) fn refresh_coverage(&mut self, before: &Queue, event: &crate::Event) {
        use crate::Event;
        for old in before.goals() {
            let Some(item) = old.get("from")["item"].as_str() else {
                continue;
            };
            if self.top("taken")[item]["progress"]["whole"].is_null() {
                continue;
            }
            let Some(g) = self.taker(old.id(), item) else {
                continue;
            };
            let Ok(mut p) = self.progress(item) else {
                continue;
            };
            let Some(w) = p.whole.as_mut() else { continue };
            if matches!(event,Event::Finish{goal}|Event::Reset{goal,..}|Event::Reject{goal,..}|Event::Accept{goal,..} if goal==g.id())
                || g.get("steps") != old.get("steps")
                || g.get("prompt") != old.get("prompt")
                || g.has_repair()
                || g.step_idx() < old.step_idx()
                || matches!(g.status(), Status::Gate { .. })
                || (matches!(old.status(), Status::Done { .. })
                    && !matches!(g.status(), Status::Done { .. }))
            {
                p.whole = None;
            } else if w.goal == g.id()
                && !w.finished
                && matches!(g.status(), Status::Done { at: Some(_), .. })
                && !g.only_planned()
            {
                w.finished = true;
            } else {
                continue;
            }
            self.save_progress(item, &p);
        }
    }

    pub fn issue_work(
        &self,
        config: &Config,
        now: crate::follow::Moment,
    ) -> Result<BTreeMap<String, WorkOnIssue>, String> {
        let mut result = BTreeMap::new();
        for t in self.taken()? {
            let item = t.item;
            let record = &self.top("taken")[item];
            let url = record["url"].as_str().ok_or("missing issue address")?;
            let p = self.progress(item)?;
            let mut owner = false;
            let mut active = false;
            let mut parked = Vec::new();
            let mut needs_owner = false;
            if t.goals.is_empty() || url.is_empty() {
                return Err("empty issue record".into());
            }
            for g in self.linked(item) {
                if !t.goals.iter().any(|by| by.goal == g.id())
                    || g.get("from")["url"] != url
                    || matches!(g.status(), Status::Other(_))
                {
                    return Err("check linked goals".into());
                }
                if matches!(g.status(), Status::Park { .. }) {
                    parked.push(g.id().to_owned());
                }
                needs_owner |= g.for_person().is_some();
                active |= !matches!(g.status(), Status::Done { .. }) || g.has_errand();
                owner |= g.for_person().is_some_and(|f| {
                    f.is_now()
                        && (f.why != crate::for_person::ForWhat::Gate
                            || g.waits_elsewhere(config, now).is_none())
                });
            }
            let complete = p.whole.as_ref().is_some_and(|w| {
                w.finished
                    && match self.taker(&w.goal, item) {
                        Some(g) => {
                            matches!(g.status(), Status::Done { at: Some(_), .. })
                                && !g.only_planned()
                        }
                        None => p.removed.get(&w.goal).is_some_and(|s| s == "whole"),
                    }
            });
            let (target, reason) = if owner {
                ("Review", "owner action required")
            } else if active {
                ("Building", "work in progress")
            } else if complete {
                ("Done", "whole issue reviewed and finished")
            } else {
                ("Building", "whole issue completion unconfirmed")
            };
            result.insert(
                item.into(),
                WorkOnIssue {
                    url: url.into(),
                    generation: p.generation,
                    entry: p.entry.clone(),
                    active,
                    parked,
                    needs_owner,
                    finished: p
                        .whole
                        .as_ref()
                        .filter(|_| complete)
                        .map(|w| w.commit.clone()),
                    target,
                    reason,
                    goals: t.in_words(),
                    parts: t
                        .goals
                        .iter()
                        .map(|by| {
                            let outcome = match &by.status {
                                Some(_) if by.planned => "plan",
                                Some(status) => status,
                                None => p.removed.get(by.goal).map_or(
                                    if by.planned { "plan" } else { "unknown" },
                                    String::as_str,
                                ),
                            };
                            (by.goal.to_owned(), outcome.to_owned())
                        })
                        .collect(),
                    evidence: json!(p),
                    stamps: self.group(item),
                },
            );
        }
        Ok(result)
    }
}

/// Facts from a tracker. No part of this text is a worker request.
#[derive(Deserialize, PartialEq)]
pub struct Comment {
    pub item: String,
    pub url: String,
    pub comment_url: String,
    pub id: String,
    pub author: Person,
    pub human: bool,
    pub edited: bool,
    pub created_at: Time,
    pub body: String,
}

impl Comment {
    /// Advice only. Neither an issue label nor a display name grants this permission.
    pub fn proposal(
        &self,
        item: &str,
        url: &str,
        link: &str,
        author: &str,
        target: &str,
    ) -> Option<&'static str> {
        if !self.human
            || self.edited
            || self.created_at <= 0
            || self.item != item
            || self.url != url
            || self.comment_url != link
            || self.author.id != author
            || [item, url, link, author, target, &self.id, &self.author.name]
                .iter()
                .any(|s| s.is_empty() || !s.bytes().all(|b| b.is_ascii_graphic()))
        {
            return None;
        }
        let line = self
            .body
            .strip_suffix("\r\n")
            .or_else(|| self.body.strip_suffix('\n'))
            .unwrap_or(&self.body);
        ["approve", "reject"]
            .into_iter()
            .find(|action| line == format!("pefleet propose {target} {action}"))
    }
}
