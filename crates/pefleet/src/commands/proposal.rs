//! A single local review. Only opening and confirming ask the tracker.
use crate::{facts, settings::Settings, tracker, verdicts};
use pefleet_kernel::issues::Comment;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use verdicts::proposal::{STALE, Snapshot};

pub(super) fn current(s: &Settings, id: &str) -> Option<Snapshot> {
    s.check_home().ok()?;
    let q = s.store().read().ok()?;
    let goal = q.goal(id)?;
    let tip = facts::hear_branch_tip(s, goal).ok()?;
    let seen = verdicts::proposal::snapshot(s, &q, id, tip)?;
    let at = facts::At {
        goal: id,
        gate: &seen.gate,
        since: seen.since,
    };
    if verdicts::Files::of(&s.verdicts).waiting(at).is_some() || crate::actions::pending(s, at) {
        return None;
    }
    Some(seen)
}

pub(super) struct Offer {
    seen: Snapshot,
    comment: Comment,
    action: &'static str,
    used: AtomicBool,
}

impl Offer {
    pub fn open(s: &Settings, id: &str, link: &str, author: &str) -> Option<Self> {
        let seen = current(s, id)?;
        let comment = tracker::comment(s, &seen.item, &seen.url, link)?;
        let action = comment.proposal(&seen.item, &seen.url, link, author, &seen.target)?;
        if current(s, id)?.target != seen.target {
            return None;
        }
        Some(Self {
            seen,
            comment,
            action,
            used: AtomicBool::new(false),
        })
    }

    pub fn show(&self, s: &Settings, view: &mut Value) {
        let Some(entries) = view["entries"].as_array_mut() else {
            return;
        };
        entries.retain(|entry| {
            entry["goal"] == self.seen.goal
                && entry["verdict"]["gate"] == self.seen.gate
                && entry["verdict"]["since"] == self.seen.since
        });
        for e in entries {
            let keys = &mut e["keys"];
            // Withdraw in ordinary inbox, where the person can inspect who answered.
            keys["back"] = false.into();
            keys["ask"] = false.into();
            keys["text"] = false.into();
            keys["options"] = serde_json::json!([]);
            keys[if self.action == "approve" {
                "no"
            } else {
                "yes"
            }] = false.into();
            e["actions"] = Value::Null;
            if self.used.load(Ordering::Relaxed)
                || !self.seen.matches(e)
                || !s.store().read().is_ok_and(|q| self.seen.current(&q))
            {
                e["keys"]["yes"] = false.into();
                e["keys"]["no"] = false.into();
                if !e["answered"].is_object() {
                    e["proposal_note"] = STALE.into()
                }
                continue;
            }
            let c = &self.comment;
            e["proposal_note"] = format!(
                "Proposal: {} by {} ({}) in comment {}. Confirm locally. Gate {} since {} at {}.",
                self.action,
                c.author.name,
                c.author.id,
                c.id,
                self.seen.gate,
                self.seen.since,
                self.seen.tip
            )
            .into();
            e["proposal_target"] = self.seen.target.clone().into();
        }
    }

    pub fn confirm(&self, s: &Settings, e: &Value, say: &crate::answer::Say) -> Result<(), String> {
        use crate::answer::Say;
        let allowed = match say {
            Say::Yes => self.action == "approve" && e["keys"]["yes"] == true,
            Say::Reject(text) => {
                self.action == "reject" && !text.trim().is_empty() && e["keys"]["no"] == true
            }
            _ => false,
        };
        if !allowed {
            return Err("Only the proposed decision is available here. Use ordinary inbox for other actions.".into());
        }
        let c = &self.comment;
        if e["proposal_target"] != self.seen.target
            || !self.seen.matches(e)
            || self.used.swap(true, Ordering::Relaxed)
            || tracker::comment(s, &c.item, &c.url, &c.comment_url).as_ref() != Some(c)
            || current(s, &self.seen.goal).is_none_or(|now| now.target != self.seen.target)
        {
            return Err(STALE.into());
        }
        Ok(())
    }
}
