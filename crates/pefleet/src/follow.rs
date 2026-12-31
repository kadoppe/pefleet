//! Asking the follower who has the next move at the gates. The program in `PEFLEET_FOLLOW` knows one service and is
//! asked about all goals at once. What its answer means for the queue is up to the kernel, in `decide/follow.rs`.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use pefleet_kernel::follow::{Asked, Move, Next};
use pefleet_kernel::json::alt;
use pefleet_kernel::{Event, Goal, Queue};
use serde_json::{Value, json};

use crate::chain::{Chain, Halt};
use crate::drivers::Presence;
use crate::drivers::program::End;
use crate::engine::Engine;
use crate::request::Requests;
use crate::settings::Settings;
use crate::{extension, facts, files};

/// The round waits for the answer.
const LIMIT: Duration = Duration::from_secs(20);

/// The program, or why it cannot run
pub fn program(settings: &Settings) -> Result<PathBuf, String> {
    extension::named(settings, "PEFLEET_FOLLOW", &settings.follow)
}

impl Engine {
    /// Ask the follower if that is due, and take its answer.
    pub fn follow_gates(&self) {
        if self.settings.follow.is_empty() {
            return;
        }
        let asked = crate::chain::contain(|| {
            let asked = self.ask(None, &|_| Event::Follow {})?;
            asked.map_or(Ok(()), |settled| self.follow(settled).map(drop))
        });
        self.end("asking the follower", asked);
    }

    /// Ask the follower about these goals, and come back with what it says. Nothing comes back if it cannot tell now.
    pub fn ask_follower(&self, queue: Queue, asked: &[Asked]) -> Chain<Queue> {
        self.need_own_home()?;
        let question = question(&self.settings, &queue, asked);
        let mut timed_out = false;
        let (goals, broken) = match self.run_follower(&question, asked, &mut timed_out)? {
            Some(Ok(goals)) => (goals, None),
            Some(Err(why)) => (Vec::new(), Some(why)),
            None => (Vec::new(), None),
        };
        // Only whether the worker is gone makes a difference, and only for `worker`.
        let gone = goals
            .iter()
            .filter(|answer| answer.next == Some(Next::Worker));
        let gone = gone.filter_map(|answer| queue.goal(&answer.goal));
        let gone = gone.filter(|goal| facts::presence(&self.settings, goal) == Presence::Gone);
        let gone: Vec<String> = gone.map(|goal| goal.id().to_string()).collect();
        let tips = self.tips_of_merged(&queue, &goals);
        let settled = self.ask(None, &|_| Event::Followed {
            sample: crate::asleep::sample(),
            timed_out,
            asked: asked.to_vec(),
            name: self.settings.follow.clone(),
            goals: goals.clone(),
            gone: gone.clone(),
            tips: tips.clone(),
            broken: broken.clone(),
        })?;
        match settled {
            Some(settled) => self.follow(settled),
            None => Ok(queue),
        }
    }

    /// Where the branches are now of the goals of which everything is merged, if that can open a gate. Asked after the
    /// follower has answered, so that a commit from before its answer does not go unnoticed. Without an answer of git,
    /// the goal is left out.
    fn tips_of_merged(&self, queue: &Queue, goals: &[Move]) -> BTreeMap<String, String> {
        if !self.settings.kernel.follow_approves {
            return BTreeMap::new();
        }
        let merged = goals.iter().filter(|it| it.next == Some(Next::Over));
        let merged = merged.filter_map(|answer| queue.goal(&answer.goal));
        let tips = merged.filter_map(|goal| {
            let tip = facts::hear_branch_tip(&self.settings, goal).ok()?;
            Some((goal.id().to_string(), tip))
        });
        tips.collect()
    }

    /// The answer, or why the follower is broken. `None` if it cannot tell now.
    fn run_follower(
        &self,
        question: &Value,
        asked: &[Asked],
        timed_out: &mut bool,
    ) -> Chain<Option<Result<Vec<Move>, String>>> {
        let settings = &self.settings;
        let path = match program(settings) {
            Ok(path) => path,
            Err(why) => return Ok(Some(Err(why))),
        };
        let said = match extension::ask_once(settings, &path, "look", &question.to_string(), LIMIT)
        {
            Ok(said) => said,
            Err(why) => return Ok(Some(Err(why))),
        };
        *timed_out = matches!(said.end, End::TimedOut);
        let name = &said.name;
        Ok(Some(match said.end {
            End::Exited(0) => match moves(&said.out) {
                Ok(goals) => sound(name, goals, asked),
                Err(why) => Err(format!(
                    "{name} is broken: its answer is not what it has to be: {why}"
                )),
            },
            End::Exited(30) => return Ok(None),
            End::Stopped => return Err(Halt::Stopped),
            End::TimedOut => Err(format!(
                "{name} has not answered within {} seconds",
                LIMIT.as_secs()
            )),
            other => Err(format!(
                "{name} has no answer (exit code {}): {}",
                other.code(),
                said.err
            )),
        }))
    }
}

/// `{"goals": [...]}`
fn moves(out: &[u8]) -> Result<Vec<Move>, String> {
    let mut answer: Value = serde_json::from_slice(out).map_err(|why| why.to_string())?;
    let goals = answer.get_mut("goals").map(Value::take);
    let goals = goals.ok_or("it has no key goals")?;
    serde_json::from_value(goals).map_err(|why| why.to_string())
}

/// What the follower gets about each goal. Paths are absolute, or start at the top of the main checkout, where it runs.
fn question(settings: &Settings, queue: &Queue, asked: &[Asked]) -> Value {
    let git = settings.git();
    let requests = Requests {
        settings,
        git: &git,
    };
    let here = Value::from(".");
    let goals = asked.iter().filter_map(|asked| queue.goal(&asked.goal));
    let goals: Vec<Value> = goals
        .map(|goal: &Goal| {
            let state = files::goal_state_path(settings, goal.id());
            let state = state.map(|path| path.to_string_lossy().into_owned());
            json!({
                "goal": goal.id(),
                "gate": goal.step_name(),
                "since": goal.get("gate_since"),
                "branch": goal.get("branch"),
                // The only pull request to follow, if a person has named one
                "pull_request": goal.get("pull_request"),
                // The branch that the pull requests go into, without the name of a remote, as the requests have it
                "target": requests.target(goal),
                "repo": alt(alt(goal.get("repo"), goal.get("cwd")), &here),
                "worktree": goal.get("worktree"),
                "state": state.ok(),
            })
        })
        .collect();
    json!({"goals": goals})
}

/// An answer that is not complete counts as none. The kernel cleans the texts, and keeps only what is about goals that are
/// still at the stop.
fn sound(name: &str, goals: Vec<Move>, asked: &[Asked]) -> Result<Vec<Move>, String> {
    let broken = |why: String| Err(format!("{name} is broken: {why}"));
    let is_address = |url: &str| {
        ["https://", "http://"].iter().any(|s| url.starts_with(s))
            && url.chars().all(|c| c.is_ascii_graphic())
    };
    let is_name = |name: &String| !name.is_empty() && !name.chars().any(char::is_control);
    for (i, answer) in goals.iter().enumerate() {
        let id = &answer.goal;
        if !asked.iter().any(|asked| &asked.goal == id) {
            return broken(format!(
                "it answers about {id:?}, which it was not asked about"
            ));
        }
        if goals[..i].iter().any(|before| &before.goal == id) {
            return broken(format!("it answers twice about {id}"));
        }
        if let Some(url) = answer.url.as_deref().filter(|url| !is_address(url)) {
            return broken(format!("the url of {id} is no address: {url:?}"));
        }
        if !answer.news.iter().all(is_name) {
            return broken(format!(
                "the news of {id} has an empty name or a control character"
            ));
        }
    }
    Ok(goals)
}

/// Poll remote conditions once per batch. A missing fact invalidates an older success.
/// Compare the complete snapshot under the cards lock before saving any observation.
impl Engine {
    pub fn follow_cards(&self) {
        use crate::cards::{Cards, Place};
        use crate::engine::now;
        let settings = &self.settings;
        let (Ok(cards), Ok(place)) = (Cards::of(settings.given.as_ref()), Place::of(settings))
        else {
            return;
        };
        let all = cards.all();
        let mut pending: Vec<_> = all
            .iter()
            .filter(|c| {
                place.has(c)
                    && c.until().is_some()
                    && (c.answers.is_empty() || c.park_report().is_some())
            })
            .collect();
        if pending.is_empty() || self.need_own_home().is_err() {
            return;
        }
        let at = now();
        let interval = settings.kernel.watch_secs;
        if pending.iter().any(|c| !c.answers.is_empty()) {
            let Ok(queue) = self.read() else { return };
            pending.retain(|c| {
                c.answers.is_empty()
                    || (crate::cards::answer_ref(c, settings).is_some()
                        && c.view(Some(&queue), &all, at, &settings.follow, interval)
                            .is_some())
            });
        }
        let due = |card: &pefleet_kernel::cards::Card| {
            card.rest.get("observation").is_none_or(|o| {
                o["source"] != settings.follow
                    || o["at"]
                        .as_i64()
                        .is_none_or(|t| !(0..interval).contains(&at.saturating_sub(t)))
            })
        };
        // Reserve before asking. A later attempt supersedes this one even if
        // its answer is a failure. Leave the last observation to age normally.
        let mut reserved = Vec::new();
        {
            let Ok(lock) = cards.lock(|| true) else {
                return;
            };
            for old in pending {
                let Some(mut card) = lock.same(old).filter(|c| {
                    crate::cards::id(c) == crate::cards::id(old) && c.answers == old.answers
                }) else {
                    continue;
                };
                if card.remote_url().is_some() && due(&card) {
                    let Ok(scan) = crate::chain::random_digits() else {
                        continue;
                    };
                    card.rest.insert("wait_scan".into(), scan.into());
                    if let Err(why) = lock.write(&card) {
                        self.log_own(&format!("WARN {why}"));
                        continue;
                    }
                }
                reserved.push(card);
            }
        }
        let urls: std::collections::BTreeSet<_> = reserved
            .iter()
            .filter(|c| due(c))
            .filter_map(|c| c.remote_url())
            .collect();
        let mut facts = Vec::new();
        if !urls.is_empty()
            && !settings.follow.is_empty()
            && let Ok(path) = program(settings)
        {
            let request = json!({"version":1,"repo":settings.cwd,"urls":urls});
            if let Ok(reply) =
                extension::ask_once(settings, &path, "waits", &request.to_string(), LIMIT)
                && matches!(reply.end, End::Exited(0))
                && let Ok(batch) = serde_json::from_slice::<Value>(&reply.out)
                && batch["version"] == 1
                && let Some(rows) = batch["facts"].as_array()
            {
                facts = rows.clone();
            }
        }
        let Ok(queue) = self.read() else { return };
        let Ok(lock) = cards.lock(|| true) else {
            return;
        };
        let current = cards.all();
        for old in &reserved {
            let Some(same) = lock.same(old).filter(|c| c == old) else {
                continue;
            };
            let mut card = same;
            if let Some(url) = old.remote_url()
                && due(old)
            {
                let mut matches = facts.iter().filter(|row| row["url"] == url);
                let fact = matches.next().filter(|_| matches.next().is_none()).map(|row|json!({
                    "url":url,"state":row["state"].as_str(),"draft":row["draft"].as_bool(),"answered":row["answered"].as_bool()
                }));
                card.rest.shift_remove("wait_scan");
                card.rest.insert(
                    "observation".into(),
                    json!({"source":settings.follow,"at":at,"fact":fact}),
                );
            }
            let sampled = now();
            if let Some(view) =
                card.view(Some(&queue), &current, sampled, &settings.follow, interval)
            {
                card.sample(sampled, &view, Some(&queue));
                if card != *old
                    && let Err(why) = lock.write(&card)
                {
                    self.log_own(&format!("WARN {why}"));
                }
            }
        }
    }
}

pub fn review_history(settings: &Settings, dir: &std::path::Path) -> Option<(String, String)> {
    if settings.follow.is_empty() {
        return None;
    }
    let path = program(settings).ok()?;
    let reply = extension::ask_once(
        settings,
        &path,
        "review-history",
        &json!({"state":dir}).to_string(),
        LIMIT,
    )
    .ok()?;
    if !matches!(reply.end, End::Exited(0)) {
        return None;
    }
    let fact: Value = serde_json::from_slice(&reply.out).ok()?;
    let commit = fact["commit"].as_str()?;
    if commit.len() != 40 || !commit.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some((fact["url"].as_str()?.into(), commit.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(goal: &str, url: Option<&str>, news: &[&str]) -> Move {
        Move {
            goal: goal.into(),
            next: Some(Next::You),
            text: "t".into(),
            url: url.map(String::from),
            news: news.iter().map(|name| name.to_string()).collect(),
            commit: None,
        }
    }

    #[test]
    fn an_answer_that_is_not_complete_counts_as_none() {
        let asked = [Asked {
            scan: None,
            goal: "a".into(),
            since: 1.into(),
        }];
        let fine = answer("a", Some("https://h/o/r/pull/1"), &["x:1"]);
        assert!(sound("f", vec![fine.clone()], &asked).is_ok());
        for wrong in [
            vec![answer("b", None, &[])],
            vec![fine.clone(), fine],
            vec![answer("a", Some("javascript:x"), &[])],
            vec![answer("a", Some("https://h/a b"), &[])],
            vec![answer("a", None, &[""])],
            vec![answer("a", None, &["x\u{1b}"])],
        ] {
            assert!(sound("f", wrong.clone(), &asked).is_err(), "{wrong:?}");
        }
        assert!(moves(br#"{"goals": [{"goal": "a", "next": "later", "text": "", "url": null, "news": [], "commit": null}]}"#).is_err());
        assert!(moves(br#"{"goals": [{"goal": "a", "next": null, "text": "", "url": null, "commit": null}]}"#).is_err());
        assert!(moves(br#"{}"#).is_err());
        assert!(moves(br#"{"goals": [{"goal": "a", "next": "over", "text": "", "url": null, "news": [], "commit": "c"}]}"#).is_ok());
    }
}
