//! Watching goals that are stopped at a gate, or done, and sending their workers errands

use super::round::Look;
use super::{Done, Work, stale};
use crate::effect::{Effect, Need, Refusal, What};
use crate::event::{Answer, Facts, Worker};
use crate::for_person::is_broken;
use crate::json::{Map, get, items};
use crate::queue::{Goal, Stamp, object_at};
use crate::status::Status;
use crate::text::{brief, quoted};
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
    /// It has something to fix, but no new worker can start beside uncommitted changes.
    Uncommitted,
}

/// How the worker of a goal is, for whoever wants to send it an errand
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Reach {
    Free,
    Gone,
    Dialog,
    /// It works, or an agent of it does.
    Busy,
    /// The terminal does not say.
    Silent,
}

/// Who would take an errand now
#[derive(Clone, Copy, PartialEq, Eq)]
enum Taker {
    Worker,
    /// The worker is gone, and another one may start.
    NewWorker,
    Nobody,
}

impl Work<'_> {
    /// Can the worker take a request now? One that only looks busy can.
    pub(super) fn reach(&self, id: &str, facts: &Facts) -> Result<Reach, Refusal> {
        let look = Look {
            goal: self.goal(id),
            facts,
            config: self.config,
            sleeps: self.queue.sleeps(),
            now: self.now,
        };
        match look.worker()? {
            Worker::Gone => return Ok(Reach::Gone),
            Worker::NoAnswer => return Ok(Reach::Silent),
            Worker::Blocked => return Ok(Reach::Dialog),
            Worker::Working if !look.settled()? => return Ok(Reach::Busy),
            _ => {}
        }
        Ok(match look.agent_running()? {
            true => Reach::Busy,
            false => Reach::Free,
        })
    }

    fn taker(&self, id: &str, facts: &Facts) -> Result<Taker, Refusal> {
        Ok(match self.reach(id, facts)? {
            Reach::Free => Taker::Worker,
            Reach::Gone if self.goal(id).may_get_new_worker(self.config) => Taker::NewWorker,
            Reach::Gone | Reach::Dialog | Reach::Busy | Reach::Silent => Taker::Nobody,
        })
    }

    pub fn look(&mut self, id: &str, seen: &Stamp, facts: &Facts) -> Done {
        self.unmoved(id, seen)?;
        let goal = self.goal(id);
        let due = self.queue.look_due(goal, self.config, self.now);
        if !due || !self.has_dir(id, facts)? || self.goal(id).watchers().is_empty() {
            return Ok(());
        }
        if self.taker(id, facts)? == Taker::Nobody {
            return Ok(());
        }
        let goal = self.goal(id);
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

    /// Is the directory there in which the watchers run? Without it, they could only say that they are broken. At a gate, a
    /// person hears once what is missing. At a done goal, nothing is left to do, also about what was found before.
    fn has_dir(&mut self, id: &str, facts: &Facts) -> Result<bool, Refusal> {
        let is_there = facts.dir.ok_or(Refusal::need(Need::Dir))?;
        let goal = self.goal(id);
        let told = !get(goal.get("watching"), DIR).is_null();
        if is_there {
            if told {
                self.update(id, |g| g.del_in("watching", DIR));
                self.log(format!("INFO {id}: its directory is back"));
            }
        } else if matches!(goal.status(), Status::Done { .. }) {
            if goal.is_done_with_words() {
                self.update(id, Goal::forget_words);
                self.log(format!(
                    "INFO {id}: not watched any more, because its directory is gone"
                ));
            }
        } else if !told {
            let text = without_dir(goal);
            self.update(id, |g| {
                g.object("watching")
                    .insert(DIR.into(), json!({"note": text}));
            });
            self.log(format!("WATCH {id}: {DIR}: {text}"));
            self.notify(
                format!("pefleet: {id} needs a person"),
                format!("{DIR}: {text}"),
            );
        }
        Ok(is_there)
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
        // A person may have paused it while the watcher ran. The answer then sends nothing and uses up no key.
        let is_paused = goal.paused_since().is_some();
        if is_paused || goal.has_errand() || goal.watchers().get(index).is_none_or(|w| w != name) {
            return Err(stale(id));
        }
        // The directory may have gone while the watcher ran.
        if !self.has_dir(id, turn.facts)? {
            return Ok(());
        }
        match answer {
            Answer::Fine => {
                if !get(self.goal(id).get("watching"), name).is_null() {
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

    /// Send the worker an errand, or start a new worker for it. False if that does not happen, so that the next watcher can have its turn.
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
        let taker = self.taker(id, turn.facts)?;
        let blocked = taker == Taker::Nobody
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
        let new_worker = taker == Taker::NewWorker;
        if new_worker {
            let missing = Refusal::need(Need::Uncommitted);
            let uncommitted = turn.facts.uncommitted.ok_or(missing)?;
            if turn.facts.git_silent {
                return Ok(false);
            }
            // A person may be at work there, and a new worker does not know whose changes these are.
            if uncommitted > 0 {
                let why = format!(
                    "found something to fix, but the worker is gone and its worktree has uncommitted changes ({uncommitted}). Commit or remove them, then a new worker starts"
                );
                self.tell_once(id, name, Trouble::Uncommitted, &why);
                return Ok(false);
            }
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
        self.update(id, |g| {
            g.open_errand(errand.clone(), turn.token, new_worker)
        });
        self.log(format!("ERRAND {id}: from {name} ({key}): {first}"));
        if new_worker {
            self.log(format!(
                "INFO {id}: its worker is gone, so a new one starts for this errand"
            ));
            let first: String = first.trim().chars().take(300).collect();
            self.notify(
                format!("pefleet: {id} gets a new worker"),
                format!("Its worker was gone, and {name} found something to fix: {first}"),
            );
            self.effects.push(Effect::Launch { goal: id.into() });
        } else {
            self.send(id, What::Errand, text);
        }
        Ok(true)
    }

    /// Tell a person about the answer of a watcher, but only once for each kind of trouble until the watcher
    /// finds nothing wrong.
    fn tell_once(&mut self, id: &str, name: &str, trouble: Trouble, message: &str) {
        let kind = match trouble {
            Trouble::Person => "person",
            Trouble::Broken => "broken",
            Trouble::Uncommitted => "uncommitted",
        };
        let text = brief(message);
        let told = get(get(self.goal(id).get("watching"), name), "told").clone();
        let is_known = items(&told).iter().any(|k| k == kind);
        // The last one is what the note is about. See `Goal::watchers_only_failed`.
        let others = items(&told).iter().filter(|k| *k != kind).cloned();
        let told: Vec<Value> = others.chain([kind.into()]).collect();
        self.update(id, |g| {
            let found = object_at(g.object("watching"), name);
            found.insert("note".into(), text.clone().into());
            found.insert("told".into(), told.clone().into());
            if !is_known || kind == "broken" {
                found.remove("request");
            }
        });
        if is_known {
            return;
        }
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
        // That the watcher was broken is over: it has found this.
        let was_broken = is_broken(found);
        let noted = !get(found, "note").is_null() && !was_broken;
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

/// Where the note about a missing directory is among those of the watchers. No extension can have this name.
const DIR: &str = "its directory";

/// What is missing at a gate, and what the person can do. Not shortened, because a command in it has to be whole.
fn without_dir(goal: &Goal) -> String {
    let known = |key| goal.text(key).filter(|text| !text.is_empty());
    let dir = known("worktree").or(known("workdir")).unwrap_or(".");
    let back = match (known("repo"), known("worktree"), known("branch")) {
        (Some(repo), Some(worktree), Some(branch)) => {
            let [repo, worktree, branch] = [repo, worktree, branch].map(quoted);
            // git may list it still, and refuses without -f then.
            format!("put it back: git -C {repo} worktree add -f {worktree} {branch}")
        }
        _ => "put it back".into(),
    };
    format!("{dir} is gone. If the work is over, mark the goal as done. Otherwise {back}")
}

const NO_REQUEST: &str = "it is broken: it asked for a fix without a key and a request";
