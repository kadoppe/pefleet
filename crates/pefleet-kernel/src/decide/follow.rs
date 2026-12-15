//! Who has the next move at a gate: when the follower is asked, and what its answer does to the queue.

use super::Work;
use crate::effect::Effect;
use crate::follow::{Asked, Move, Next, clean};
use crate::json::{self, get};
use crate::queue::Goal;
use serde_json::json;

impl Work<'_> {
    /// Ask the follower if that is due. The time is written first, so that of two processes only one asks.
    pub fn follow(&mut self) {
        if !self.queue.follow_due(self.config, self.now) {
            return;
        }
        let goals = self.queue.followed().map(|goal| Asked {
            goal: goal.id().into(),
            since: goal.get("gate_since").clone(),
        });
        let goals = goals.collect();
        let mut record = self
            .queue
            .top("follow")
            .as_object()
            .cloned()
            .unwrap_or_default();
        record.insert("at".into(), self.now.into());
        self.queue.set_top("follow", Some(record.into()));
        self.effects.push(Effect::AskFollower { goals });
    }

    /// Take the whole answer of the follower. An entry counts only if its goal is still at the stop that it was asked
    /// about. The others are skipped.
    pub fn followed(
        &mut self,
        asked: &[Asked],
        goals: &[Move],
        gone: &[String],
        broken: Option<&str>,
    ) {
        let (_, was_broken) = self.queue.follow_record();
        if let Some(why) = broken {
            let why = clean(why);
            if was_broken.is_none() {
                self.log(format!("WARN the follower is broken: {why}"));
                self.notify("pefleet: the follower is broken".into(), why.clone());
            }
            self.set_broken(Some(why));
            return;
        }
        if was_broken.is_some() {
            self.log("INFO the follower answers again".into());
            self.set_broken(None);
        }
        for answer in goals {
            let Some(since) = asked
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
            let gone = gone.contains(&answer.goal);
            self.take_move(answer, gone);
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

    /// The answer about one goal that is still at its stop
    fn take_move(&mut self, answer: &Move, gone: bool) {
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
        let record = json!({
            "next": word, "text": text, "url": url, "commit": answer.commit, "since": since, "at": now,
            "told": told, "gate_since": goal.get("gate_since"),
        });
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
