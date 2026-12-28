//! What pefleet would do with the answer of a check or a watcher. The kernel says so, about a queue in memory with
//! one goal in a fixed form. With the real goal, it would refuse the answer of a trial: that one can be parked or
//! done, and waits for no answer. Nothing here is written or carried out.

use pefleet_kernel::config::CHECK_WAITS_MAX;
use pefleet_kernel::event::{Facts, Record, Worker};
use pefleet_kernel::json::{Map, get, items, text};
use pefleet_kernel::{Answer, Config, Decision, Effect, Event, Goal, Phase, Queue, Status, decide};
use serde_json::{Value, json};

use crate::engine::now;

/// An answer, and who gave it about which goal
pub struct Answered<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub answer: Answer,
    pub message: &'a str,
    pub config: &'a Config,
}

/// What a check has said before
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Before {
    Nothing,
    /// The worker has been sent back once.
    Fix,
    /// It could not tell so often that this is the last time.
    Later,
}

#[derive(Debug, PartialEq, Eq)]
pub enum AfterCheck {
    GoOn {
        warned: bool,
    },
    /// The worker gets this.
    Send(String),
    AskAgain,
    /// All checks begin again.
    BeginAgain,
    Park {
        reason: String,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum AfterWatcher {
    Nothing,
    Errand {
        key: String,
        request: String,
    },
    /// There is an errand, but no room for it.
    Wait,
    /// A person is told.
    Tell {
        title: String,
        body: String,
        /// Is it because the watcher cannot be used?
        broken: bool,
    },
}

const TOKEN: &str = "asked";
const NEXT_TOKEN: &str = "asked again";
const RUN: &str = "try";

impl Answered<'_> {
    /// `commits` are those that were checked out before and after the check, or nothing.
    pub fn by_check(
        &self,
        warns: bool,
        before: Before,
        commits: [&str; 2],
    ) -> Result<AfterCheck, String> {
        let state = match before {
            Before::Nothing => json!({}),
            Before::Fix => json!({"sent": true}),
            Before::Later => json!({"waits": CHECK_WAITS_MAX - 1}),
        };
        let on_fail = if warns { "warn" } else { "park" };
        let goal = json!({
            "id": self.id, "status": "running", "token": TOKEN, "step": 0,
            "steps": [{"name": "try", "prompt": "", "checks": [{"run": self.name, "on_fail": on_fail}]}],
            "check_state": table(self.name, state),
            "check_run": {
                "phase": "running", "index": 0, "name": self.name, "run": RUN, "token": TOKEN,
                "since": now(), "commit": commits[0], "head": commits[0],
            },
        });
        let (goal, effects) = self.decide(goal, &|_| Event::CheckAnswered {
            observation: None,
            goal: self.id.into(),
            run: RUN.into(),
            answer: self.answer,
            message: self.message.into(),
            token: NEXT_TOKEN.into(),
            commit: commits[1].into(),
            head: commits[1].into(),
            uncommitted: 0,
            // So the kernel does not ask for a screen.
            facts: Facts {
                worker: Some(Worker::Gone),
                ..Facts::default()
            },
        })?;
        let sent = effects.into_iter().find_map(|effect| match effect {
            Effect::Send { text, .. } => Some(text),
            _ => None,
        });
        if let Some(text) = sent {
            return Ok(AfterCheck::Send(text));
        }
        Ok(match goal.status() {
            Status::Park { reason, .. } => AfterCheck::Park {
                reason: reason.unwrap_or_default().trim_end().into(),
            },
            Status::Done { .. } => AfterCheck::GoOn {
                warned: !items(goal.get("warnings")).is_empty(),
            },
            _ if goal.check_run().is_some_and(|it| it.phase == Phase::Later) => {
                AfterCheck::AskAgain
            }
            _ => AfterCheck::BeginAgain,
        })
    }

    /// `errands` are those that the goal has had.
    pub fn by_watcher(&self, errands: &Value) -> Result<AfterWatcher, String> {
        let goal = json!({
            "id": self.id, "status": "gate", "token": TOKEN, "step": 0,
            "steps": [{"name": "try", "type": "gate", "watch": [self.name]}],
            "errands": errands,
        });
        let (goal, effects) = self.decide(goal, &|goal| Event::WatchAnswered {
            goal: self.id.into(),
            seen: goal.stamp(),
            index: 0,
            name: self.name.into(),
            waited: false,
            answer: self.answer,
            message: self.message.into(),
            body_error: None,
            facts: Facts {
                dir: Some(true),
                worker: Some(Worker::Idle),
                record: Some(Record::None),
                ..Facts::default()
            },
            token: NEXT_TOKEN.into(),
            sender: std::process::id(),
        })?;
        for effect in effects {
            match effect {
                Effect::Send { text: request, .. } => {
                    let key = text(get(goal.get("errand"), "key"));
                    return Ok(AfterWatcher::Errand { key, request });
                }
                Effect::Notify { title, body } => {
                    let told = get(get(goal.get("watching"), self.name), "told");
                    let broken = items(told).iter().any(|kind| kind == "broken");
                    let body = body.trim_end().into();
                    return Ok(AfterWatcher::Tell {
                        title,
                        body,
                        broken,
                    });
                }
                _ => {}
            }
        }
        Ok(match *goal.get("errand_wait") == true {
            true => AfterWatcher::Wait,
            false => AfterWatcher::Nothing,
        })
    }

    /// The goal after the decision, and what would follow
    fn decide(
        &self,
        goal: Value,
        event: &dyn Fn(&Goal) -> Event,
    ) -> Result<(Goal, Vec<Effect>), String> {
        let cannot = |why: String| format!("cannot tell what pefleet would do: {why}");
        let queue = Queue::from_json(json!({"version": 1, "goals": [goal]})).map_err(cannot)?;
        let only = |queue: &Queue| queue.goals()[0].clone();
        let decided = decide(&queue, &event(&only(&queue)), self.config, now());
        let Decision { queue, effects, .. } = decided.map_err(|refusal| cannot(refusal.text))?;
        Ok((only(&queue), effects))
    }
}

/// An object with one key
fn table(key: &str, value: Value) -> Value {
    Map::from_iter([(key.to_string(), value)]).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answered<'a>(answer: Answer, message: &'a str, config: &'a Config) -> Answered<'a> {
        Answered {
            id: "search",
            name: "team/mine",
            answer,
            message,
            config,
        }
    }

    fn park(reason: &str) -> AfterCheck {
        let reason = reason.into();
        AfterCheck::Park { reason }
    }

    fn check(answer: Answer, warns: bool, before: Before) -> AfterCheck {
        let config = Config::default();
        let answered = answered(answer, "one\ntwo", &config);
        answered.by_check(warns, before, ["c1", "c1"]).unwrap()
    }

    #[test]
    fn every_answer_of_a_check() {
        use AfterCheck::{AskAgain, GoOn, Send};
        let first = |answer| check(answer, false, Before::Nothing);
        assert_eq!(first(Answer::Fine), GoOn { warned: false });
        let text = "You declared completion, but a check found something to fix. Fix it, then declare completion again.\n\none\ntwo";
        assert_eq!(first(Answer::Fix), Send(text.into()));
        assert_eq!(
            first(Answer::Person),
            park("the check team/mine needs a person: one two")
        );
        assert_eq!(first(Answer::Later), AskAgain);
        assert_eq!(
            first(Answer::Broken),
            park("cannot use the check team/mine: one two")
        );
    }

    #[test]
    fn the_same_answer_of_a_check_again() {
        assert_eq!(
            check(Answer::Fix, false, Before::Fix),
            park("the check team/mine still fails: one two")
        );
        assert_eq!(
            check(Answer::Fix, true, Before::Fix),
            AfterCheck::GoOn { warned: true }
        );
        assert_eq!(
            check(Answer::Later, false, Before::Later),
            park("the check team/mine could not answer 10 times: one two")
        );
    }

    #[test]
    fn a_check_that_commits() {
        let config = Config::default();
        let fine = answered(Answer::Fine, "", &config);
        let after = fine.by_check(false, Before::Nothing, ["c1", "c2"]);
        assert_eq!(after, Ok(AfterCheck::BeginAgain));
    }

    #[test]
    fn every_answer_of_a_watcher() {
        let config = Config::default();
        let none = json!([]);
        let watch = |answer, message, errands: &Value| {
            let answered = answered(answer, message, &config);
            answered.by_watcher(errands).unwrap()
        };
        let tell = |body: &str, broken| AfterWatcher::Tell {
            title: "pefleet: search needs a person".into(),
            body: format!("team/mine: {body}"),
            broken,
        };
        assert_eq!(watch(Answer::Fine, "", &none), AfterWatcher::Nothing);
        assert_eq!(watch(Answer::Later, "", &none), AfterWatcher::Nothing);
        assert_eq!(watch(Answer::Person, "look", &none), tell("look", false));
        assert_eq!(watch(Answer::Broken, "why", &none), tell("why", true));
        let no_request = "it is broken: it asked for a fix without a key and a request";
        assert_eq!(
            watch(Answer::Fix, "only a key", &none),
            tell(no_request, true)
        );
        let errand = AfterWatcher::Errand {
            key: "behind:1".into(),
            request: "Merge main.".into(),
        };
        assert_eq!(watch(Answer::Fix, "behind:1\nMerge main.", &none), errand);

        // An errand for this key has been there.
        let had = json!([{"key": "behind:1", "result": "done"}]);
        let again = tell("an errand did not fix this: Merge main.", false);
        assert_eq!(watch(Answer::Fix, "behind:1\nMerge main.", &had), again);
        let told = json!([{"key": "behind:1", "told": true}]);
        assert_eq!(
            watch(Answer::Fix, "behind:1\nMerge main.", &told),
            AfterWatcher::Nothing
        );
    }

    #[test]
    fn an_errand_without_room() {
        let config = Config {
            max_errands: 0,
            ..Config::default()
        };
        let fix = answered(Answer::Fix, "behind:1\nMerge main.", &config);
        assert_eq!(fix.by_watcher(&json!([])), Ok(AfterWatcher::Wait));
    }
}
