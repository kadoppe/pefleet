//! Watching goals that are stopped at a gate, or done, and sending their workers errands

use super::round::Look;
use super::{Done, Work, stale};
use crate::effect::{Effect, Refusal, What};
use crate::event::{Answer, Facts, Worker};
use crate::json::{Map, get, items};
use crate::queue::{Stamp, object_at};
use crate::text::brief;
use serde_json::{Value, json};

/// An answer of a watcher, and what is needed to send its errand
pub(super) struct Turn<'a> {
    pub id: &'a str,
    pub index: usize,
    pub name: &'a str,
    pub waited: bool,
    pub body_error: Option<&'a str>,
    pub facts: &'a Facts,
    pub token: &'a str,
    pub sender: u32,
}

/// What a person hears about a watcher only once, until it finds nothing wrong
#[derive(Clone, Copy)]
enum Trouble {
    Person,
    Broken,
}

impl Work<'_> {
    /// Can the worker take a request now? One that only looks busy can.
    fn worker_free(&self, id: &str, facts: &Facts) -> Result<bool, Refusal> {
        let look = Look {
            goal: self.goal(id),
            facts,
            config: self.config,
            sleeps: self.queue.sleeps(),
            now: self.now,
        };
        match look.worker()? {
            Worker::Gone | Worker::NoAnswer | Worker::Blocked => return Ok(false),
            Worker::Working if !look.settled()? => return Ok(false),
            _ => {}
        }
        Ok(!look.agent_running()?)
    }

    pub fn look(&mut self, id: &str, seen: &Stamp, facts: &Facts) -> Done {
        self.unmoved(id, seen)?;
        let goal = self.goal(id);
        if !self.queue.look_due(goal, self.config, self.now) || !self.worker_free(id, facts)? {
            return Ok(());
        }
        let waited = *goal.get("errand_wait") == true;
        let now = self.now;
        // Of two processes, only one gets to look.
        self.update(id, |g| {
            g.set("watched_at", now);
            g.del(&["errand_wait"]);
        });
        self.run_watcher(id, 0, waited);
        Ok(())
    }

    fn run_watcher(&mut self, id: &str, index: usize, waited: bool) {
        if let Some(name) = self.goal(id).watchers().get(index) {
            self.effects.push(Effect::RunWatcher {
                goal: id.into(),
                index,
                name: name.clone(),
                waited,
            });
        }
    }

    pub fn watch_answered(&mut self, turn: &Turn, answer: Answer, message: &str) -> Done {
        let &Turn {
            id, index, name, ..
        } = turn;
        let goal = self.goal(id);
        if goal.has_errand() || goal.watchers().get(index).is_none_or(|w| w != name) {
            return Err(stale(id));
        }
        match answer {
            Answer::Fine => {
                if !get(goal.get("watching"), name).is_null() {
                    self.update(id, |g| g.del_in("watching", name));
                }
            }
            Answer::Fix => {
                if self.fix_wanted(turn, message)? {
                    return Ok(());
                }
            }
            Answer::Person => self.tell_once(id, name, Trouble::Person, message),
            Answer::Later => {}
            Answer::Broken => self.tell_once(id, name, Trouble::Broken, message),
        }
        self.run_watcher(id, index + 1, turn.waited);
        Ok(())
    }

    /// Send the worker an errand. False if that does not happen, so that the next watcher can have its turn.
    fn fix_wanted(&mut self, turn: &Turn, message: &str) -> Result<bool, Refusal> {
        let &Turn { id, name, .. } = turn;
        // The first line is the key, the rest the request.
        let (key, text) = message.split_once('\n').unwrap_or((message, ""));
        let blank = |c: char| c.is_ascii_whitespace() || c == '\x0b';
        let (key, text) = (key.trim_matches(blank), text.trim_end_matches('\n'));
        let Some(first) = text.split('\n').find(|line| !line.chars().all(blank)) else {
            self.tell_once(id, name, Trouble::Broken, NO_REQUEST);
            return Ok(false);
        };
        if key.is_empty() {
            self.tell_once(id, name, Trouble::Broken, NO_REQUEST);
            return Ok(false);
        }
        if self.goal(id).key_seen(key) {
            self.tell_repeat(id, name, key, text);
            return Ok(false);
        }
        if let Some(why) = turn.body_error {
            let why = format!("cannot build the request: {why}");
            self.tell_once(id, name, Trouble::Broken, &why);
            return Ok(false);
        }
        // The watcher may have taken a while, so ask again whether the worker is free.
        let blocked = !self.worker_free(id, turn.facts)?
            || !self
                .queue
                .errand_blockers(self.goal(id), self.config)
                .is_empty();
        if blocked {
            self.update(id, |g| g.set("errand_wait", true));
            if !turn.waited {
                self.log(format!("WAIT {id}: an errand from {name} has to wait"));
            }
            return Ok(false);
        }
        self.use_token(id, turn.token)?;
        let errand: Map = [
            ("watcher", name.into()),
            ("key", key.into()),
            ("text", text.into()),
            ("at", self.now.into()),
            ("sender", turn.sender.into()),
        ]
        .into_iter()
        .map(|(k, v): (&str, Value)| (k.to_string(), v))
        .collect();
        self.update(id, |g| g.open_errand(errand.clone(), turn.token));
        self.log(format!("ERRAND {id}: from {name} ({key}): {first}"));
        self.send(id, What::Errand, text);
        Ok(true)
    }

    /// Tell a person about the answer of a watcher, but only once for each kind of trouble until the watcher
    /// finds nothing wrong.
    fn tell_once(&mut self, id: &str, name: &str, trouble: Trouble, message: &str) {
        let kind = match trouble {
            Trouble::Person => "person",
            Trouble::Broken => "broken",
        };
        let text = brief(message);
        let told = get(get(self.goal(id).get("watching"), name), "told").clone();
        if items(&told).iter().any(|k| k == kind) {
            return self.update(id, |g| g.note(name, &text));
        }
        let told: Vec<Value> = items(&told).iter().cloned().chain([kind.into()]).collect();
        self.update(id, |g| {
            g.object("watching")
                .insert(name.into(), json!({"note": text, "told": told}));
        });
        self.log(format!("WATCH {id}: {name}: {text}"));
        self.notify(
            format!("pefleet: {id} needs a person"),
            format!("{name}: {text}"),
        );
    }

    /// The watcher reports something for which the worker has already had an errand.
    fn tell_repeat(&mut self, id: &str, name: &str, key: &str, message: &str) {
        let told = |what: &str| format!("an errand did not fix this: {what}");
        // `list` has room for a short reason only. The whole request of the first repeat is kept beside it.
        let first = message.lines().find(|line| !line.trim().is_empty());
        let first: String = first.unwrap_or_default().trim().chars().take(100).collect();
        let note = told(&first);
        let goal = self.goal(id);
        // The reason why an errand failed says more, so it stays.
        let found = get(goal.get("watching"), name);
        let noted = !get(found, "note").is_null();
        let kept = !get(found, "request").is_null();
        let is_new = |e: &Value| get(e, "key") == key && *get(e, "told") != true;
        let news = items(goal.get("errands")).iter().any(is_new);
        self.update(id, |g| {
            let found = object_at(g.object("watching"), name);
            if !noted {
                found.insert("note".into(), note.clone().into());
            }
            if !kept {
                found.insert("request".into(), message.into());
            }
            for errand in g.entries("errands") {
                if errand.get("key").is_some_and(|k| k == key) {
                    errand.insert("told".into(), true.into());
                }
            }
        });
        if news {
            self.log(format!("WATCH {id}: {name} asks again for {key}"));
            self.notify(
                format!("pefleet: {id} needs a person"),
                format!("{name}: {}", told(&brief(message))),
            );
        }
    }
}

const NO_REQUEST: &str = "it is broken: it asked for a fix without a key and a request";
