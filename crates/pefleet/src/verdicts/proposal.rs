//! Local evidence only. A confirmed verdict can be checked without asking a tracker.
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;

use pefleet_kernel::cards::{Card, Fit};
use pefleet_kernel::{Queue, Status};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{cards, facts, queues, settings::Settings};

pub(crate) const STALE: &str = "Cannot verify this proposal for the current work. Reopen it after checking the comment and gate.";

fn scope(q: &Queue, id: &str) -> Option<Value> {
    let g = q.goal(id)?;
    let from = g.get("from");
    let item = from["item"].as_str()?;
    let url = from["url"].as_str()?;
    if item.is_empty()
        || url.is_empty()
        || !matches!(g.status(), Status::Gate { .. })
        || g.has_errand()
        || g.stops_for_questions(&g.cur_step()?)
        || g.get("no_pr_request").is_object()
    {
        return None;
    }
    Some(json!([
        item,
        url,
        q.issue_generation(item)?,
        id,
        g.stamp(),
        g.step_idx(),
        g.step_name(),
        g.get("gate_since").as_i64()?,
        g.get("steps"),
        g.get("branch").as_str()?
    ]))
}

pub(crate) struct Snapshot {
    pub target: String,
    pub item: String,
    pub url: String,
    pub tip: String,
    pub files: String,
    pub card: Option<String>,
    pub gate: String,
    pub since: i64,
    pub goal: String,
    scope: Value,
}

impl Snapshot {
    pub fn current(&self, q: &Queue) -> bool {
        scope(q, &self.goal).as_ref() == Some(&self.scope)
    }

    pub fn matches(&self, entry: &Value) -> bool {
        let v = &entry["verdict"];
        let card = serde_json::from_value::<Card>(entry["card"].clone()).ok();
        entry["goal"] == self.goal
            && v["since"] == self.since
            && v["gate"] == self.gate
            && entry["commit"] == self.tip
            && entry["files"] == self.files
            && card.as_ref().map(cards::id) == self.card
            && v["asks"] == false
    }
}

pub(crate) fn snapshot(s: &Settings, q: &Queue, id: &str, tip: String) -> Option<Snapshot> {
    let scope = scope(q, id)?;
    let goal = q.goal(id)?;
    if !super::is_full(&tip) {
        return None;
    }
    let home = queues::home_of(s).ok()?;
    let home = home.to_str()?;
    let files = facts::artifacts(s, goal);
    let mut digests = Vec::new();
    for (name, path) in facts::artifact_files(s, goal) {
        let file = std::fs::File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)
            .ok()?;
        if !file.metadata().ok()?.is_file() {
            return None;
        }
        let mut bytes = Vec::new();
        file.take(facts::LONGEST + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 > facts::LONGEST {
            return None;
        }
        digests.push((name, format!("{:x}", Sha256::digest(bytes))));
    }
    let cards = cards::Cards::of(s.given.as_ref()).ok()?;
    let card = card_revision(&cards, home, goal, &tip, &files)?;
    let bytes = json!(["pefleet-gate-v1", home, scope, tip, digests, card]).to_string();
    Some(Snapshot {
        target: format!("{:x}", Sha256::digest(bytes)),
        scope,
        tip,
        files,
        card,
        item: goal.get("from")["item"].as_str()?.into(),
        url: goal.get("from")["url"].as_str()?.into(),
        gate: goal.step_name(),
        since: goal.get("gate_since").as_i64()?,
        goal: id.into(),
    })
}

pub(super) fn card_revision(
    cards: &cards::Cards,
    home: &str,
    goal: &pefleet_kernel::Goal,
    tip: &str,
    files: &str,
) -> Option<Option<String>> {
    let id = goal.id();
    let mut matching = cards.all().into_iter().filter(|c| {
        c.home.as_deref() == Some(home)
            && c.goal.as_deref() == Some(id)
            && c.fit(Some(goal), None, None) != Fit::Over
    });
    let card = matching.next();
    if matching.next().is_some()
        || card
            .as_ref()
            .is_some_and(|c| c.fit(Some(goal), Some(tip), Some(files)) != Fit::Now)
    {
        return None;
    }
    Some(card.as_ref().map(cards::id))
}
