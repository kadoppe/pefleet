//! Errands that only read: having the worker of a parked goal or one at a gate write the card from which a person decides there, or answer
//! a question about its work

use super::watch::Reach;
use super::{Done, Work, stale};
use crate::cards::ANSWER;
use crate::effect::{Effect, Need, Refusal, What};
use crate::event::{By, Facts, Origin, Stop};
use crate::json::{Map, get, int};
use crate::queue::{Reading, minutes};
use crate::status::Status;
use crate::text::{NO_ANSWER, NO_CARD, brief, fmt_secs};
use serde_json::{Value, json};

/// What a round knows about a goal whose worker is asked for something
pub(super) struct Turn<'a> {
    pub id: &'a str,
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
        if crate::cards::Stop::of(goal).is_none() {
            return Err(Refusal::no(format!(
                "{id} is not waiting at a gate or parked, so it needs no card now"
            )));
        }
        if goal.paused_since().is_some() && !again {
            return Err(Refusal::no(format!(
                "{id} is paused, so its card is asked for only by its ID"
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

    /// Somebody wants to know something about the work. The next round that has room sends the worker an errand for it.
    pub fn ask_worker(&mut self, id: &str, text: &str, by: &Origin, stop: Option<&Stop>) -> Done {
        match by.kind() {
            By::Person => {}
            By::Verdict(_) => self.at_stop(id, stop)?,
            By::Conditions | By::Follower => {
                return Err(Refusal::no("only a person asks the worker something"));
            }
        }
        let Some(goal) = self.queue.goal(id) else {
            return Err(Refusal::no(format!("no such goal: {id}")));
        };
        if !matches!(goal.status(), Status::Gate { .. }) {
            return Err(Refusal::no(format!(
                "{id} is not waiting at a gate, and only there its worker can be asked something"
            )));
        }
        // A pause stops what goes on without a person. A person who asks has decided that too, a program has not.
        if goal.paused_since().is_some() && by.kind() != By::Person && !by.is_inbox() {
            return Err(Refusal::no(format!(
                "{id} is paused, so only a person can ask its worker something"
            )));
        }
        if self.config.max_errands == 0 {
            return Err(Refusal::no(NO_ERRANDS));
        }
        let text = text.trim();
        if text.is_empty() {
            return Err(Refusal::no("there is no question"));
        }
        let length = text.chars().count();
        if length > ANSWER {
            return Err(Refusal::no(format!(
                "the question has {length} characters, at most {ANSWER}"
            )));
        }
        if goal.answers_question() || goal.question_wished().is_some() {
            // Also if a process has ended before it could say that it has passed this on
            if goal.question() == Some(text) {
                self.reply(format!("{id}: its worker has been asked this already"));
                return Ok(());
            }
            return Err(Refusal::no(format!(
                "the worker of {id} has another question to answer first, so nothing was asked"
            )));
        }
        let mut wish = json!({"text": text, "at": self.now});
        if by.is_inbox() {
            wish["inbox_question"] = true.into();
        }
        self.update(id, |g| {
            g.set("question_wish", wish.clone());
            g.del(&["question_failed"]);
        });
        self.log(format!(
            "INFO {id}: its worker was asked: {}",
            brief(text).trim_end()
        ));
        Ok(())
    }

    /// Send the worker the errand for the card, or start a new worker for it. What does not go away by itself ends the wish,
    /// and a person hears why.
    pub fn write_card(&mut self, turn: &Turn, has_card: bool, unknown: Option<&str>) -> Done {
        let id = turn.id;
        self.wanted(id, Reading::Card)?;
        if has_card {
            self.update(id, |g| g.forget(Reading::Card));
            self.log(format!(
                "INFO {id}: there is a card by now, so its worker writes none"
            ));
            return Ok(());
        }
        let text = match self.goal(id).status() {
            Status::Park { .. } => "Write the card for the parked goal".into(),
            _ => format!("Write the card for the gate {}", self.goal(id).step_name()),
        };
        self.send_to_read(turn, Reading::Card, unknown, &text)
    }

    /// The same for a question.
    pub fn put_question(&mut self, turn: &Turn) -> Done {
        self.wanted(turn.id, Reading::Question)?;
        let wish = self.goal(turn.id).get("question_wish");
        let text = crate::json::text(get(wish, "text"));
        self.send_to_read(turn, Reading::Question, None, &text)
    }

    /// Has somebody asked for this, and can the worker get an errand at all?
    fn wanted(&self, id: &str, reading: Reading) -> Done {
        let goal = self.goal(id);
        if goal.wished(reading).is_none() || goal.has_errand() || goal.asks_conditions() {
            return Err(stale(id));
        }
        Ok(())
    }

    fn send_to_read(
        &mut self,
        turn: &Turn,
        reading: Reading,
        unknown: Option<&str>,
        text: &str,
    ) -> Done {
        let id = turn.id;
        let goal = self.goal(id);
        if self.config.max_errands == 0 {
            self.reading_failed(id, reading, NO_ERRANDS);
            return Ok(());
        }
        if !self.queue.reading_blockers(goal, self.config).is_empty() {
            // From now on, it waits for something else than its worker.
            if !get(goal.get(reading.wish()), "tried_at").is_null() {
                self.update(id, |g| g.del_in(reading.wish(), "tried_at"));
            }
            return Ok(());
        }
        if let Some(why) = unknown {
            self.put_reading_off(id, reading, why);
            return Ok(());
        }
        let mut new_worker = false;
        match self.reach(id, turn.facts)? {
            Reach::Free => {}
            Reach::Gone if goal.may_get_new_worker(self.config) => new_worker = true,
            Reach::Gone => {
                let why = match self.config.errand_new_worker {
                    true if matches!(goal.status(), Status::Park { .. }) => {
                        "its worker is gone, and a new one has failed during this park"
                    }
                    true => "its worker is gone, and a new one has failed at this gate",
                    false => {
                        "its worker is gone, and PEFLEET_ERRAND_NEW_WORKER does not allow a new one"
                    }
                };
                self.reading_failed(id, reading, why);
                return Ok(());
            }
            Reach::Dialog => {
                self.reading_failed(id, reading, crate::text::AT_DIALOG);
                return Ok(());
            }
            Reach::Busy => {
                self.put_reading_off(id, reading, "its worker is busy");
                return Ok(());
            }
            Reach::Silent => {
                self.put_reading_off(id, reading, "the terminal does not answer");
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
                self.reading_failed(id, reading, &why);
                return Ok(());
            }
        }
        let missing = Refusal::need(Need::Commit);
        let commit = turn.facts.commit.as_ref().ok_or(missing)?;
        if turn.facts.git_silent {
            self.put_reading_off(id, reading, "git does not answer");
            return Ok(());
        }
        // A declaration for this errand must never satisfy accept for the parked step.
        let parked = matches!(goal.status(), Status::Park { .. });
        let step_token = goal.get("token").clone();
        self.use_token(id, turn.token)?;
        let kind = reading.kind();
        let mut errand: Map = [
            ("kind", kind.into()),
            ("watcher", "pefleet".into()),
            // Another one each time, so that a second try is never taken for the first
            ("key", format!("{kind}:{}", turn.token).into()),
            ("text", text.into()),
            ("commit", commit.as_str().into()),
            ("at", self.now.into()),
            ("sender", turn.sender.into()),
        ]
        .into_iter()
        .map(|(k, v): (&str, Value)| (k.to_string(), v))
        .collect();
        if kind == "question" && self.goal(id).get("question_wish")["inbox_question"] == true {
            errand.insert("inbox_question".into(), true.into());
        }
        if parked {
            errand.insert("step_token".into(), step_token);
        }
        self.update(id, |g| {
            g.open_errand(errand.clone(), turn.token, new_worker)
        });
        self.log(format!(
            "ERRAND {id}: from pefleet ({kind}): {}",
            brief(text).trim_end()
        ));
        match new_worker {
            true => {
                self.log(format!(
                    "INFO {id}: its worker is gone, so a new one starts for this errand"
                ));
                self.effects.push(Effect::Launch { goal: id.into() });
            }
            false => self.send(id, What::Errand, text),
        }
        Ok(())
    }

    /// Try again in the next round, but not for ever: somebody waits for it.
    fn put_reading_off(&mut self, id: &str, reading: Reading, why: &str) {
        let goal = self.goal(id);
        let now = self.now;
        let tried = get(goal.get(reading.wish()), "tried_at");
        if !tried.is_number() {
            return self.update(id, |g| {
                g.object(reading.wish())
                    .insert("tried_at".into(), now.into());
            });
        }
        let limit = minutes(goal.get("timeout_min")).map(|min| (min * 60.0) as i64);
        let limit = limit.unwrap_or(self.config.timeout_min * 60);
        let waited = self.awake_since(int(tried));
        if waited > limit {
            self.reading_failed(id, reading, &format!("{why}, for {} now", fmt_secs(waited)));
        }
    }

    /// There will be no card or no answer from the worker, unless somebody asks again.
    pub(super) fn reading_failed(&mut self, id: &str, reading: Reading, why: &str) {
        let mut failed = json!({"at": self.now, "why": why});
        let (nothing, title) = match reading {
            Reading::Card => (NO_CARD, format!("pefleet: no card for {id}")),
            Reading::Question => {
                // So that the person sees which one it was
                failed["text"] = self.goal(id).question().into();
                (NO_ANSWER, format!("pefleet: no answer about {id}"))
            }
        };
        self.update(id, |g| {
            g.del(&[reading.wish()]);
            g.set(reading.failed(), failed.clone());
        });
        self.log(format!("ERRAND {id}: {nothing}{why}"));
        self.notify(title, why.into());
    }

    /// The errand is over, and what it was for is there. The goal is where it was, so nothing has arrived anywhere.
    pub(super) fn reading_done(&mut self, id: &str, reading: Reading, commit: &str) {
        let now = self.now;
        let began = get(self.goal(id).get("errand"), "commit");
        let began = began.as_str().unwrap_or_default().to_string();
        let question = brief(self.goal(id).question().unwrap_or_default());
        self.update(id, |g| g.end_errand("done", None, now));
        self.log(format!("ERRAND {id}: done"));
        if reading == Reading::Question {
            self.log(format!("REPLY {id}: its worker has answered"));
            let title = format!("pefleet: the worker of {id} has answered");
            self.notify(title, question.trim_end().into());
        }
        self.compare(id, reading, &began, commit);
    }

    /// The same after an errand that has failed. This is asked once.
    pub fn reading_left(&mut self, id: &str, reading: Reading, commit: &str) -> Done {
        let began = get(self.goal(id).get(reading.failed()), "commit");
        let Some(began) = began.as_str().map(String::from) else {
            return Err(stale(id));
        };
        self.update(id, |g| g.del_in(reading.failed(), "commit"));
        self.compare(id, reading, &began, commit);
        Ok(())
    }

    fn compare(&mut self, id: &str, reading: Reading, began: &str, commit: &str) {
        // Empty without a branch, and if git did not say
        if began == commit || began.is_empty() || commit.is_empty() {
            return;
        }
        let what = match reading {
            Reading::Card => "write the card",
            Reading::Question => "answer a question",
        };
        // Nobody can tell who it was. It can be a commit of the person.
        let why = format!(
            "its branch has moved from {began} to {commit} while its worker was to {what}, which should change nothing. Look at what is new before you approve"
        );
        self.log(format!("WARN {id}: {why}"));
        self.notify(format!("pefleet: the work of {id} has changed"), why);
    }
}

const NO_ERRANDS: &str = "PEFLEET_MAX_ERRANDS is 0, so no worker gets an errand";
