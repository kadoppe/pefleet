//! Having the worker of a goal at a gate write the card from which a person decides there

use super::watch::Reach;
use super::{Done, Work, stale};
use crate::effect::{Effect, Need, Refusal, What};
use crate::event::Facts;
use crate::json::{Map, get, int};
use crate::queue::{CARD, minutes};
use crate::status::Status;
use crate::text::fmt_secs;
use serde_json::{Value, json};

/// What a round knows about a goal whose card is asked for
pub(super) struct Turn<'a> {
    pub id: &'a str,
    pub has_card: bool,
    pub unknown: Option<&'a str>,
    pub facts: &'a Facts,
    pub token: &'a str,
    pub sender: u32,
}

impl Work<'_> {
    /// A person wants a card. The next round that has room sends the worker an errand for it.
    pub fn ask_card(&mut self, id: &str, again: bool) -> Done {
        let Some(goal) = self.queue.goal(id) else {
            return Err(Refusal::no(format!("no such goal: {id}")));
        };
        if !matches!(goal.status(), Status::Gate { .. }) {
            return Err(Refusal::no(format!(
                "{id} is not waiting at a gate, so it needs no card now"
            )));
        }
        if self.config.max_errands == 0 {
            return Err(Refusal::no(NO_ERRANDS));
        }
        if goal.writes_card() || goal.card_wished().is_some() {
            if again && !goal.writes_card() {
                self.update(id, |g| {
                    g.object("card_wish").insert("again".into(), true.into());
                });
            }
            self.reply(format!("{id}: its card has been asked for already"));
            return Ok(());
        }
        let mut wish = json!({"at": self.now});
        if again {
            wish["again"] = true.into();
        }
        self.update(id, |g| {
            g.set("card_wish", wish.clone());
            g.del(&["card_failed"]);
        });
        self.log(format!("INFO {id}: a card was asked for"));
        Ok(())
    }

    /// Send the worker the errand for the card, or start a new worker for it. What does not go away by itself ends the wish,
    /// and a person hears why.
    pub fn write_card(&mut self, turn: &Turn) -> Done {
        let id = turn.id;
        let goal = self.goal(id);
        if goal.card_wished().is_none() || goal.has_errand() || goal.asks_conditions() {
            return Err(stale(id));
        }
        if turn.has_card {
            self.update(id, |g| g.forget_card());
            self.log(format!(
                "INFO {id}: there is a card by now, so its worker writes none"
            ));
            return Ok(());
        }
        if self.config.max_errands == 0 {
            self.card_failed(id, NO_ERRANDS);
            return Ok(());
        }
        if !self.queue.card_blockers(goal, self.config).is_empty() {
            // From now on, it waits for something else than its worker.
            if !get(goal.get("card_wish"), "tried_at").is_null() {
                self.update(id, |g| g.del_in("card_wish", "tried_at"));
            }
            return Ok(());
        }
        if let Some(why) = turn.unknown {
            self.put_card_off(id, why);
            return Ok(());
        }
        let mut new_worker = false;
        match self.reach(id, turn.facts)? {
            Reach::Free => {}
            Reach::Gone if goal.may_get_new_worker(self.config) => new_worker = true,
            Reach::Gone => {
                let why = match self.config.errand_new_worker {
                    true => "its worker is gone, and a new one has failed at this gate",
                    false => {
                        "its worker is gone, and PEFLEET_ERRAND_NEW_WORKER does not allow a new one"
                    }
                };
                self.card_failed(id, why);
                return Ok(());
            }
            Reach::Dialog => {
                self.card_failed(id, crate::text::AT_DIALOG);
                return Ok(());
            }
            Reach::Busy => {
                self.put_card_off(id, "its worker is busy");
                return Ok(());
            }
            Reach::Silent => {
                self.put_card_off(id, "the terminal does not answer");
                return Ok(());
            }
        }
        if new_worker {
            let missing = Refusal::need(Need::Uncommitted);
            let uncommitted = turn.facts.uncommitted.ok_or(missing)?;
            // A person may be at work there, and a new worker would describe what is not finished.
            if uncommitted > 0 && !turn.facts.git_silent {
                let why = format!(
                    "its worker is gone, and its worktree has uncommitted changes ({uncommitted}). Commit or remove them, and then ask again"
                );
                self.card_failed(id, &why);
                return Ok(());
            }
        }
        let missing = Refusal::need(Need::Commit);
        let commit = turn.facts.commit.as_ref().ok_or(missing)?;
        if turn.facts.git_silent {
            self.put_card_off(id, "git does not answer");
            return Ok(());
        }
        self.use_token(id, turn.token)?;
        let gate = self.goal(id).step_name();
        let text = format!("Write the card for the gate {gate}");
        let errand: Map = [
            ("kind", CARD.into()),
            ("watcher", "pefleet".into()),
            // Another one each time, so that a second try is never taken for the first
            ("key", format!("{CARD}:{}", turn.token).into()),
            ("text", text.clone().into()),
            ("commit", commit.as_str().into()),
            ("at", self.now.into()),
            ("sender", turn.sender.into()),
        ]
        .into_iter()
        .map(|(k, v): (&str, Value)| (k.to_string(), v))
        .collect();
        self.update(id, |g| {
            g.open_errand(errand.clone(), turn.token, new_worker)
        });
        self.log(format!("ERRAND {id}: from pefleet (card): {text}"));
        match new_worker {
            true => {
                self.log(format!(
                    "INFO {id}: its worker is gone, so a new one starts for this errand"
                ));
                self.effects.push(Effect::Launch { goal: id.into() });
            }
            false => self.send(id, What::Errand, &text),
        }
        Ok(())
    }

    /// Try again in the next round, but not for ever: somebody waits for the card.
    fn put_card_off(&mut self, id: &str, why: &str) {
        let goal = self.goal(id);
        let now = self.now;
        let tried = get(goal.get("card_wish"), "tried_at");
        if !tried.is_number() {
            return self.update(id, |g| {
                g.object("card_wish").insert("tried_at".into(), now.into());
            });
        }
        let limit = minutes(goal.get("timeout_min")).map(|min| (min * 60.0) as i64);
        let limit = limit.unwrap_or(self.config.timeout_min * 60);
        let waited = self.awake_since(int(tried));
        if waited > limit {
            self.card_failed(id, &format!("{why}, for {} now", fmt_secs(waited)));
        }
    }

    /// There will be no card from the worker, unless somebody asks again.
    pub(super) fn card_failed(&mut self, id: &str, why: &str) {
        let failed = json!({"at": self.now, "why": why});
        self.update(id, |g| {
            g.del(&["card_wish"]);
            g.set("card_failed", failed.clone());
        });
        self.log(format!("ERRAND {id}: {}{why}", crate::text::NO_CARD));
        self.notify(format!("pefleet: no card for {id}"), why.into());
    }

    /// The errand is over, and there is a card. The goal is where it was, so nothing has arrived anywhere.
    pub(super) fn card_written(&mut self, id: &str, commit: &str) {
        let now = self.now;
        let began = get(self.goal(id).get("errand"), "commit");
        let began = began.as_str().unwrap_or_default().to_string();
        self.update(id, |g| g.end_errand("done", None, now));
        self.log(format!("ERRAND {id}: done"));
        self.compare(id, &began, commit);
    }

    /// The same after an errand that has failed. This is asked once.
    pub fn card_left(&mut self, id: &str, commit: &str) -> Done {
        let began = get(self.goal(id).get("card_failed"), "commit");
        let Some(began) = began.as_str().map(String::from) else {
            return Err(stale(id));
        };
        self.update(id, |g| g.del_in("card_failed", "commit"));
        self.compare(id, &began, commit);
        Ok(())
    }

    fn compare(&mut self, id: &str, began: &str, commit: &str) {
        // Empty without a branch, and if git did not say
        if began == commit || began.is_empty() || commit.is_empty() {
            return;
        }
        // Nobody can tell who it was. It can be a commit of the person.
        let why = format!(
            "its branch has moved from {began} to {commit} while its worker was to write the card, which should change nothing. Look at what is new before you approve"
        );
        self.log(format!("WARN {id}: {why}"));
        self.notify(format!("pefleet: the work of {id} has changed"), why);
    }
}

const NO_ERRANDS: &str = "PEFLEET_MAX_ERRANDS is 0, so no worker gets an errand";
