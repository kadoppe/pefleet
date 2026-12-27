//! The command `issues`, and what `add --from` needs to know of an issue.

use std::collections::{BTreeMap, BTreeSet};

use pefleet_kernel::event::Answer;
use pefleet_kernel::issues::{Grounds, Issue, Taken, admit};
use serde_json::{Value, json};

use crate::engine::{Engine, Failure, say};
use crate::list::align;
use crate::options::{Done, need_queue, told};
use crate::settings::Settings;
use crate::shown::visible;
use crate::{issue_check, tracker};

const USAGE: &str = "usage: issues [--candidates | --planned] [--json]";

/// An issue from which a goal can be made
pub struct Admitted {
    /// For the key `from` of the goal
    pub from: Value,
    /// What the person should hear about the issue once the goal is in the queue
    pub remark: Option<String>,
}

/// The issue at this address for the goal `id`, if its text may be used. Whether it was taken before is decided when the
/// goal is added.
pub fn admitted(settings: &Settings, url: &str, id: &str) -> Result<Admitted, Failure> {
    need_tracker(settings)?;
    let issue = tracker::find(settings, url)?;
    if let Err(why) = admit(&issue, &settings.tracker_people) {
        let why = visible(why.as_bytes());
        // This is how a person gets to know their own ID.
        let hint = match issue.open && settings.tracker_people.is_empty() {
            true => {
                let author = format!("{} has the ID {}", issue.author.name, issue.author.id);
                let author = visible(author.as_bytes());
                format!(" (PEFLEET_TRACKER_PEOPLE). Its author {author}")
            }
            false => String::new(),
        };
        return told(format!("no goal can be made from {url}: {why}{hint}"));
    }
    let remark = remark(settings, &issue, id)?;
    let from = json!({"item": issue.item, "url": issue.url});
    Ok(Admitted { from, remark })
}

/// What the check says about an issue whose text may be used. A missing answer stops nobody, because the check is there to
/// help whoever writes the goal, and not to keep anybody out.
pub(crate) fn remark(
    settings: &Settings,
    issue: &Issue,
    id: &str,
) -> Result<Option<String>, Failure> {
    let (answer, message) = issue_check::look(settings, issue)?;
    let name = settings.issue_check.as_deref().unwrap_or_default();
    // Somebody else can have written the check, and it can repeat what strangers wrote.
    let lines: Vec<String> = message.lines().map(|l| visible(l.as_bytes())).collect();
    match answer {
        Answer::Fine => Ok(None),
        Answer::Fix => {
            let change = settings.command(&format!("change {id} --prompt-file FILE"));
            let lacks = lines.join("\n  ");
            Ok(Some(format!(
                "The issue lacks something that a worker needs ({name}):\n  {lacks}\nIf the prompt does not say it either, give the goal a better one before it starts: {change}"
            )))
        }
        Answer::Person => told(format!(
            "no goal can be made from {}: {} (said by {name})",
            issue.url,
            lines.join("\n  ")
        )),
        Answer::Later | Answer::Broken => Ok(Some(format!(
            "Nobody has checked whether the issue says what a worker needs: {}",
            lines.join(" ")
        ))),
    }
}

fn need_tracker(settings: &Settings) -> Done {
    if settings.tracker.is_empty() {
        return told(
            "pefleet knows no tracker here. Set PEFLEET_TRACKER, as \"Goals from issues\" in the documentation says",
        );
    }
    Ok(())
}

/// Print open issues for triage. This changes nothing, here or at the tracker.
pub fn run(engine: &Engine, words: &[&str]) -> Done {
    let (candidates, json) = match words {
        [] => (false, false),
        ["--json"] => (false, true),
        ["--candidates"] => (true, false),
        ["--json", "--candidates"] | ["--candidates", "--json"] => (true, true),
        _ => return told(USAGE),
    };
    need_queue(engine)?;
    let settings = &engine.settings;
    need_tracker(settings)?;
    let queue = engine.store.read()?;
    let taken = queue.taken()?;
    let items: Vec<&str> = taken.iter().map(|taken| taken.item).collect();
    let authors = if candidates {
        settings.tracker_people.as_slice()
    } else {
        &[]
    };
    let (looked, authored) = tracker::look(settings, &items, authors).map_err(|failure| match failure {
        Failure::Told(why) if !authors.is_empty() => Failure::Told(format!(
            "candidate search incomplete. Try pefleet issues for accepted and taken issues. {why}"
        )),
        other => other,
    })?;
    let taken: BTreeMap<&str, &Taken> = taken.iter().map(|taken| (taken.item, taken)).collect();
    // Keep the first record, even if it is closed. Never combine two versions of the same issue.
    let mut seen = BTreeSet::new();
    let mut found = Vec::new();
    for (index, issue) in looked.issues.iter().chain(&authored).enumerate() {
        if candidates && !seen.insert(&issue.item) {
            continue;
        }
        if !issue.open {
            continue;
        }
        let admitted = admit(issue, &settings.tracker_people);
        if index >= looked.issues.len() && admitted.is_err() {
            continue;
        }
        found.push(Standing {
            issue,
            taken: taken.get(issue.item.as_str()).copied(),
            admitted,
        });
    }
    if json {
        for one in &found {
            say(&one.json().to_string());
        }
    } else if found.is_empty() && candidates {
        say("No open issue is accepted, taken or eligible by authorship");
    } else if found.is_empty() {
        say("No open issue is accepted, and none was taken");
    } else {
        let rows: Vec<Vec<String>> = found.iter().map(Standing::row).collect();
        say(align(&rows).trim_end_matches('\n'));
    }
    Ok(())
}

struct Standing<'a> {
    issue: &'a Issue,
    taken: Option<&'a Taken<'a>>,
    admitted: Result<Grounds<'a>, String>,
}

impl Standing<'_> {
    /// With the address, because that is what `add --from` wants. Strangers can have chosen the names and the title.
    fn row(&self) -> Vec<String> {
        let (state, about) = match (self.taken, &self.admitted) {
            (Some(taken), _) => (format!("taken by {}", taken.in_words()), &self.issue.title),
            (None, Ok(Grounds::Accepted(by))) => {
                (format!("accepted by {}", by.name), &self.issue.title)
            }
            (None, Ok(Grounds::Written(by))) => {
                (format!("written by {}", by.name), &self.issue.title)
            }
            (None, Err(why)) => ("not accepted".into(), why),
        };
        let rest = [&state, about];
        let rest = rest.iter().map(|cell| visible(cell.as_bytes()));
        std::iter::once(self.issue.url.clone())
            .chain(rest)
            .collect()
    }

    fn json(&self) -> Value {
        let (state, by, why) = match &self.admitted {
            Ok(Grounds::Accepted(by)) => ("accepted", Some(&by.name), None),
            Ok(Grounds::Written(by)) => ("written", Some(&by.name), None),
            Err(why) => ("refused", None, Some(why)),
        };
        let goals = self.taken.map_or(&[][..], |taken| &taken.goals);
        let goals = goals
            .iter()
            .map(|by| json!({"goal": by.goal, "status": by.status}));
        json!({
            "item": self.issue.item,
            "url": self.issue.url,
            "title": self.issue.title,
            "state": if self.taken.is_some() { "taken" } else { state },
            "by": by,
            "why": why,
            "goals": goals.collect::<Vec<_>>(),
        })
    }
}
