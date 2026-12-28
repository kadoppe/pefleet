//! A second, explicit review of a direct base merge. Nothing here approves a gate.
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use pefleet_kernel::Goal;
use serde_json::{Value, json};

use super::{
    Ended, How, Record, Review, Subject, listed_parts, lock_reviews, next_directory, number_of,
    of_stop, with_comments,
};
use crate::drivers::git::{Repo, is_full};
use crate::engine::now;
use crate::facts::{self, At};
use crate::files;
use crate::settings::Settings;

const CHANGED: &str = "The review or the work changed.";
const FULL: &str =
    "Cannot verify a direct merge of the local target. Press r to review the current change.";

pub fn candidate(all: &[Review], goal: &Goal, tip: &str) -> Option<Value> {
    let last = all.last()?;
    let record = &last.record;
    let shown = &record.subject;
    let target = record.default_target.as_deref()?;
    if goal.has_errand()
        || goal.text("target") != Some(target)
        || goal.text("branch") != Some(&shown.branch)
        || !last.ended(How::Nothing)
        || shown.part.is_some()
        || shown.to == tip
        || ![&shown.from, &shown.to, tip].into_iter().all(is_full)
        || all.iter().any(|it| it.is_open)
        || !with_comments(all).is_empty()
    {
        return None;
    }
    let number = number_of(last.dir.file_name()?.to_str()?)?;
    Some(json!({"number":number,"record":record}))
}

type Tree = BTreeMap<Vec<u8>, (String, String)>;

fn tree(repo: &Repo, commit: &str) -> Result<Tree, String> {
    let mut result = Tree::new();
    for entry in repo.tree_files(commit)? {
        let path = entry.path.as_os_str().as_bytes().to_vec();
        if path.is_empty()
            || !is_full(&entry.id)
            || result.insert(path, (entry.mode, entry.id)).is_some()
        {
            return Err(FULL.into());
        }
    }
    Ok(result)
}

fn changes<'a>(from: &'a Tree, to: &'a Tree) -> BTreeSet<&'a Vec<u8>> {
    from.keys()
        .chain(to.keys())
        .filter(|p| from.get(*p) != to.get(*p))
        .collect()
}

fn describe(a: &Tree, h: &Tree, b: &Tree, n: &Tree) -> (String, bool) {
    let old = changes(a, h);
    let new = changes(b, n);
    let mut same = 0;
    let mut lines = String::new();
    let mut cut = false;
    let mut show = |what: &str, path: &[u8]| {
        if lines.len().saturating_add(path.len().saturating_mul(4)) > 16_384 {
            cut = true;
            return;
        }
        lines.push_str(what);
        lines.push_str(": ");
        lines.extend(
            path.iter()
                .flat_map(|c| std::ascii::escape_default(*c))
                .map(char::from),
        );
        lines.push('\n');
    };
    for &path in old.union(&new) {
        if !old.contains(path) {
            show("Added to goal", path);
        } else if !new.contains(path) {
            show("Dropped from goal", path);
        } else if a.get(path) == b.get(path) && h.get(path) == n.get(path) {
            same += 1;
        } else {
            show("Changed", path);
        }
    }
    for path in changes(a, b) {
        show("Base", path);
    }
    if cut {
        lines.push_str("Some paths omitted.\n");
    }
    let equal = !cut && same > 0 && same == old.len() && same == new.len();
    (
        format!(
            "{same} identical goal changes by path. Base changes can still affect behavior.\n{lines}"
        ),
        equal,
    )
}

pub struct Comparison {
    pub preview: Value,
    subject: Subject,
}

pub fn compare(
    settings: &Settings,
    goal: &Goal,
    at: At,
    entry: &Value,
    current: Subject,
) -> Result<Comparison, String> {
    let all = of_stop(settings, at);
    let source = candidate(&all, goal, &current.to).ok_or(CHANGED)?;
    if entry["comparison"] != source
        || entry["commit"] != current.to
        || !facts::is_at(goal, at)
        || !goal.needs_review(&settings.kernel)
        || entry["files"] != facts::artifacts(settings, goal)
    {
        return Err(CHANGED.into());
    }
    // A whole review needs no part evidence, but a shortcut must not hide an open part.
    let helper = files::find(settings, "extensions", super::REVIEW_PARTS)
        .ok_or("Cannot check for open parts. Review the whole change with r.")?;
    if !listed_parts(settings, goal, helper)?.is_empty() {
        return Err("Review the split goal with r.".into());
    }
    let last = &all.last().ok_or(CHANGED)?.record;
    let old = &last.subject;
    let (a, h, b, n) = (&old.from, &old.to, &current.from, &current.to);
    let target = goal.text("target").ok_or(FULL)?;
    let dir = goal.text("repo").or(goal.text("worktree")).ok_or(FULL)?;
    let repo = Repo {
        git: &settings.git_for_questions(),
        dir: Path::new(dir),
    };
    let t = repo
        .hear_branch_tip(target)?
        .filter(|s| is_full(s))
        .ok_or(FULL)?;
    if !is_full(b)
        || a == h
        || b == n
        || a == b
        || repo.parents_of(n)? != [h.as_str(), b.as_str()]
        || repo.unique_base(h, b)? != *a
        || repo.unique_base(h, &t)? != *a
        || repo.unique_base(n, &t)? != *b
    {
        return Err(FULL.into());
    }
    let (details, equal) = describe(
        &tree(&repo, a)?,
        &tree(&repo, h)?,
        &tree(&repo, b)?,
        &tree(&repo, n)?,
    );
    let message = format!(
        "Reviewed in {}: {a}..{h}\nCurrent: {b}..{n}\n{details}",
        last.tool
    );
    if repo.hear_branch_tip(target)?.as_ref() != Some(&t)
        || facts::hear_branch_tip(settings, goal)? != *n
    {
        return Err(CHANGED.into());
    }
    let preview =
        json!({"target":t,"range":current,"message":message,"equal":equal,"source":source});
    Ok(Comparison {
        preview,
        subject: current,
    })
}

impl Comparison {
    pub fn finish(self, settings: &Settings, at: At, seen: &Value) -> Result<(), String> {
        if self.preview != *seen || seen["equal"] != true {
            return Err(CHANGED.into());
        }
        let _locked = lock_reviews(settings, at.goal)?;
        let queue = settings.store().read()?;
        let goal = queue.goal(at.goal).ok_or(CHANGED)?;
        if !facts::is_at(goal, at)
            || !goal.needs_review(&settings.kernel)
            || candidate(&of_stop(settings, at), goal, &self.subject.to).as_ref()
                != Some(&seen["source"])
        {
            return Err(CHANGED.into());
        }
        let time = now();
        let record = Record {
            goal: at.goal.into(),
            gate: at.gate.into(),
            since: at.since,
            default_target: None,
            compared_with: seen["source"]["number"].as_u64(),
            tool: "inbox".into(),
            terminal: false,
            subject: self.subject,
            started_at: time,
            ended: Some(Ended {
                at: time,
                how: How::Nothing,
                why: String::new(),
            }),
        };
        record.write(&next_directory(
            &files::reviews_path(settings, at.goal)?,
            at.since,
        )?)
    }
}
