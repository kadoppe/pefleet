//! Who has the next move at a gate: when the follower is asked, and what its answer does to the queue.

use super::Work;
use crate::effect::Effect;
use crate::event::Origin;
use crate::follow::{Asked, Moment, Move, Next, clean};
use crate::json::{self, get};
use crate::queue::Goal;
use serde_json::json;
use std::collections::BTreeMap;

/// The whole answer of the follower, with what the caller has found out after it
pub(super) struct Followed<'a> {
    pub sample: Option<crate::follow::Sample>,
    pub timed_out: bool,
    pub asked: &'a [Asked],
    pub name: &'a str,
    pub goals: &'a [Move],
    pub gone: &'a [String],
    pub tips: &'a BTreeMap<String, String>,
    pub broken: Option<&'a str>,
}

impl Work<'_> {
    /// Ask the follower if that is due. The time is written first, so that of two processes only one asks.
    pub fn follow(&mut self) {
        if !self.config.follows {
            return;
        }
        let regular = self.queue.follow_due(self.config, self.now);
        let pending = |goal: &Goal| {
            goal.next_move(self.config)
                .is_some_and(|m| m.retry == Some(true))
        };
        let scan = (!self.config.follow_source.is_empty()).then(|| {
            self.queue.top("follow")["scan"]
                .as_u64()
                .unwrap_or_default()
                .wrapping_add(1)
        });
        let goals = self
            .queue
            .followed()
            .filter(|g| regular || pending(g))
            .map(|goal| Asked {
                scan,
                goal: goal.id().into(),
                since: goal.get("gate_since").clone(),
            });
        let goals: Vec<_> = goals.collect();
        if goals.is_empty() {
            return;
        }
        for asked in &goals {
            if pending(self.goal(&asked.goal)) {
                self.update(&asked.goal, |g| {
                    g.object("next_move").insert("retry".into(), false.into());
                });
            }
        }
        let mut record = self
            .queue
            .top("follow")
            .as_object()
            .cloned()
            .unwrap_or_default();
        if regular {
            record.insert("at".into(), self.now.into());
            record.shift_remove("retry_only");
        } else {
            record.insert("retry_only".into(), true.into());
        }
        if let Some(scan) = scan {
            record.insert("scan".into(), scan.into());
        }
        self.queue.set_top("follow", Some(record.into()));
        self.effects.push(Effect::AskFollower { goals });
    }

    /// Take the whole answer of the follower. An entry counts only if its goal is still at the stop that it was asked
    /// about. The others are skipped.
    pub fn followed(&mut self, said: &Followed) {
        if said
            .asked
            .iter()
            .any(|a| a.scan.is_some() && self.queue.top("follow")["scan"].as_u64() != a.scan)
        {
            return;
        }
        let now = Moment {
            wall: self.now,
            sample: said.sample,
        };
        let mut pending = false;
        let mut exhausted = false;
        // A missing row is different from an explicit answer with next null.
        for asked in said.asked {
            if !said.goals.iter().any(|answer| answer.goal == asked.goal)
                && let Some(goal) = self.queue.goal(&asked.goal)
                && goal.is_followed()
                && json::same(goal.get("gate_since"), &asked.since)
                && let Some(known) = goal.next_move(self.config)
                && matches!(known.next, Some(Next::Others | Next::Worker))
            {
                if (said.broken.is_none() || said.timed_out)
                    && known.retry.is_none()
                    && known.woke(now)
                    && goal.waits_elsewhere(self.config, now).is_some()
                {
                    self.update(&asked.goal, |g| {
                        g.object("next_move").insert("retry".into(), true.into());
                    });
                    pending = true;
                    continue;
                }
                let retried = known.retry.is_some();
                exhausted |= retried;
                self.take_move(
                    &Move {
                        goal: asked.goal.clone(),
                        next: None,
                        text: "could not check the next move".into(),
                        url: None,
                        news: vec![],
                        commit: None,
                    },
                    false,
                    None,
                    now,
                );
                self.update(&asked.goal, |g| {
                    g.object("next_move")
                        .insert("failed".into(), retried.into());
                });
            }
        }
        if said.timed_out && (pending || exhausted) {
            // The gate transition reports this outage. Remember it so the next regular timeout
            // does not announce the same failure again as a broken follower.
            if exhausted {
                self.set_broken(said.broken.map(clean));
            }
            return;
        }
        let (_, was_broken) = self.queue.follow_record();
        if let Some(why) = said.broken {
            let why = clean(why);
            if was_broken.is_none() {
                self.log(format!("WARN {}{why}", crate::text::FOLLOWER_BROKEN));
                self.notify("pefleet: the follower is broken".into(), why.clone());
            }
            self.set_broken(Some(why));
            return;
        }
        if was_broken.is_some() && self.queue.top("follow")["retry_only"] != true {
            self.log("INFO the follower answers again".into());
            self.set_broken(None);
        }
        for answer in said.goals {
            let Some(since) = said
                .asked
                .iter()
                .find(|a| a.goal == answer.goal)
                .map(|a| &a.since)
            else {
                continue;
            };
            let at_stop =
                |goal: &Goal| goal.is_followed() && json::same(goal.get("gate_since"), since);
            if !self.queue.goal(&answer.goal).is_some_and(at_stop) {
                continue;
            }
            let mut held = None;
            // Its worker may still change the result during an errand. The next answer after that counts.
            let settled = !self.goal(&answer.goal).has_errand();
            if self.config.follow_approves && answer.next == Some(Next::Over) && settled {
                // git has not answered, so nobody can tell now. The next look decides.
                let Some(tip) = said.tips.get(&answer.goal) else {
                    continue;
                };
                held = self.why_held(self.goal(&answer.goal), answer.commit.as_deref(), tip);
                if held.is_none() {
                    self.open_merged(answer, said.name, tip);
                    continue;
                }
            }
            let gone = said.gone.contains(&answer.goal);
            self.take_move(answer, gone, held.as_deref(), now);
        }
    }

    fn set_broken(&mut self, why: Option<String>) {
        let mut record = self
            .queue
            .top("follow")
            .as_object()
            .cloned()
            .unwrap_or_default();
        match why {
            Some(why) => drop(record.insert("broken".into(), why.into())),
            None => drop(record.shift_remove("broken")),
        }
        self.queue.set_top("follow", Some(record.into()));
    }

    /// Why a gate stays closed although everything is merged. `commit` is what was found to be merged, and `tip` where
    /// the branch is. A warning of a check does not count here, unlike for conditions: whoever has merged the work has
    /// decided about it. Nor does a rejection, if the work has changed after it.
    fn why_held(&self, goal: &Goal, commit: Option<&str>, tip: &str) -> Option<String> {
        if goal.asks_person() || goal.reviewing_repair() {
            return Some("a person wants to decide".into());
        }
        if !self.config.approve_if {
            return Some("the settings leave every gate to a person".into());
        }
        // A later step has failed. It would fail again after each answer.
        if goal.look_again().is_some() {
            return Some("it has come back to this gate".into());
        }
        let Some(commit) = commit.filter(|commit| !commit.is_empty()) else {
            return Some("the follower does not name the commit that was merged".into());
        };
        if commit != tip {
            return Some("its branch is not at the commit that was merged".into());
        }
        // The person wanted something else. If that did not need a commit, the answer may be only on the screen.
        if goal.turned_down() == Some(commit) {
            return Some("the work has not changed since it was rejected or reset".into());
        }
        // One merge answers one gate, whoever has opened that. The next one is about something else, such as what came
        // of the merge.
        let gate = goal.gate_since_push()?;
        Some(format!(
            "a merge opens only one gate, and the goal has passed {gate} since its last step that may push"
        ))
    }

    /// Everything is merged, and nothing speaks against going on.
    fn open_merged(&mut self, answer: &Move, name: &str, commit: &str) {
        let goal = self.goal(&answer.goal).clone();
        let by = Origin::follower(name);
        let said = format!("{}: {}", by.source, clean(&answer.text));
        self.open(&goal, commit, &by, &said);
    }

    /// The answer about one goal that is still at its stop. `held` is why its gate has not opened, if it could have.
    fn take_move(&mut self, answer: &Move, gone: bool, held: Option<&str>, moment: Moment) {
        let (id, now) = (answer.goal.as_str(), self.now);
        let goal = self.goal(id);
        let (next, text) = self.whose_move(goal, answer.next, &clean(&answer.text), gone);
        let before = goal.next_move_record().cloned();
        let word = next.map(Next::word);
        let same = before
            .as_ref()
            .is_some_and(|before| get(before, "next") == &json!(word));
        let since = match &before {
            Some(before) if same => get(before, "since").clone(),
            _ => now.into(),
        };
        let mut told = goal.told();
        let new: Vec<&String> = answer
            .news
            .iter()
            .filter(|name| !told.contains(name))
            .collect();
        let tell = before.is_some()
            && !goal.has_errand()
            && next.is_some_and(Next::tells)
            && !new.is_empty();
        // The first look at a stop is silent: the gate itself has just been announced, or the setting is new. That counts
        // during an errand too. Otherwise news counts as told only once it is told.
        if before.is_none() || tell {
            told.extend(new.into_iter().cloned());
        }
        let url = answer.url.as_deref().map(clean);
        let mut record = json!({
            "next": word, "text": text, "url": url, "commit": answer.commit, "since": since, "at": now,
            "told": told, "gate_since": goal.get("gate_since"),
        });
        if !self.config.follow_source.is_empty() {
            record["source"] = json!(self.config.follow_source);
        }
        if let Some(sample) = moment.sample {
            record["sample"] = json!(sample);
            if next == Some(Next::Worker)
                && same
                && let Some(known) = goal.next_move(self.config)
            {
                record["worker_wait"] = json!(goal.worker_wait(&known, moment).collect::<Vec<_>>());
            }
        }
        if let Some(held) = held {
            record["held"] = held.into();
        }
        self.update(id, |g| g.set("next_move", record.clone()));
        let with_url = match &url {
            Some(url) => format!("{text} {url}"),
            None => text.clone(),
        };
        match next {
            Some(next) if tell => {
                self.log(format!("NEXT {id}: {}: {with_url}", next.word()));
                let body = match &url {
                    Some(url) => format!("{text}\n{url}"),
                    None => text,
                };
                self.notify(format!("pefleet: {id}: your move"), body);
            }
            _ if before.is_some() && !same => {
                let word = word.unwrap_or("nothing to follow");
                self.log(format!("INFO {id}: next move: {word}: {with_url}"));
            }
            _ => {}
        }
    }

    /// `worker` is the move of the person if nobody would send a worker: the gate has no watchers, or its worker is gone
    /// and no new one may start.
    fn whose_move(
        &self,
        goal: &Goal,
        next: Option<Next>,
        text: &str,
        gone: bool,
    ) -> (Option<Next>, String) {
        if next != Some(Next::Worker) {
            return (next, text.into());
        }
        let new_worker = self.config.errand_new_worker && !goal.new_worker_failed();
        let why = if goal.watchers().is_empty() {
            "and no watcher looks after it"
        } else if gone && !new_worker {
            "and there is no worker to repair it"
        } else {
            return (next, text.into());
        };
        (Some(Next::You), format!("{text}, {why}"))
    }
}
