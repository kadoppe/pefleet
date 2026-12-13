//! Random sequences of events. This plays the part of the caller: it keeps the things to do, answers them in any
//! order, with facts that are good or bad, and lets people act in between.

use super::{NOW, Rng, gated_queue, pending_queue};
use pefleet_kernel::event::{Asked, CheckResult, Stop};
use pefleet_kernel::*;
use serde_json::{Value, json};

pub struct Player {
    pub rng: Rng,
    pub queue: Queue,
    pub config: Config,
    pub now: i64,
    todo: Vec<(Effect, Stamp)>,
    /// The answers of conditions that run, still without what they say
    asking: Vec<Event>,
    /// Answers that were given, to give them once more later
    old: Vec<Event>,
    tokens: u32,
    /// People and bad luck leave the goals alone for the most part, so that they get to their gates.
    calm: bool,
}

/// One event, and what came of it
pub struct Turn {
    pub before: Queue,
    pub event: Event,
    pub result: Result<Decision, Refusal>,
}

impl Player {
    pub fn new(seed: u64) -> Player {
        let mut rng = Rng(seed);
        // Some are about gates, because the others seldom get that far.
        let queue = match seed % 3 {
            0 => gated_queue(&mut rng),
            _ => pending_queue(&mut rng),
        };
        let queue = Queue::from_json(queue).unwrap();
        let config = Config {
            max_parallel: 1 + rng.below(3),
            park_holds: rng.chance(60),
            watch_secs: 50,
            max_errands: 1 + rng.below(2),
            approve_if: rng.chance(90),
            ..Config::default()
        };
        let todo = Vec::new();
        Player {
            rng,
            queue,
            config,
            now: NOW,
            todo,
            asking: Vec::new(),
            old: Vec::new(),
            tokens: 0,
            calm: seed.is_multiple_of(3),
        }
    }

    fn token(&mut self) -> String {
        self.tokens += 1;
        format!("{:08x}", self.tokens)
    }

    /// Let something happen, and look facts up for as long as the kernel asks for them.
    pub fn turn(&mut self) -> Turn {
        self.now += self.rng.below(90) as i64;
        let mut event = self.event();
        let mut result = decide(&self.queue, &event, &self.config, self.now);
        for _ in 0..20 {
            let Err(Refusal {
                kind: Kind::Need(need),
                ..
            }) = result
            else {
                break;
            };
            self.look_up(&mut event, need);
            result = decide(&self.queue, &event, &self.config, self.now);
        }
        let before = self.queue.clone();
        if let Ok(decision) = &result {
            self.queue = decision.queue.clone();
            for effect in &decision.effects {
                if let Effect::RunConditions { goal, names } = effect {
                    self.asking.push(self.unanswered(goal, names));
                    continue;
                }
                if let Some(stamp) = goal_of(effect).and_then(|id| self.queue.stamp(id)) {
                    self.todo.push((effect.clone(), stamp));
                }
            }
        }
        let has_stamp = serde_json::to_value(&event).unwrap().get("seen").is_some();
        let has_run = matches!(
            event,
            Event::CheckAnswered { .. }
                | Event::CheckOver { .. }
                | Event::ConditionsAnswered { .. }
        );
        if has_stamp || has_run {
            self.old.push(event.clone());
        }
        Turn {
            before,
            event,
            result,
        }
    }

    fn event(&mut self) -> Event {
        loop {
            let event = match self.rng.below(100) {
                0..45 => self.answer(),
                45..80 => self.round(),
                80..93 if self.calm && self.rng.chance(60) => self.conditions(),
                80..93 => self.person(),
                _ if self.old.is_empty() => None,
                _ => Some(self.rng.pick(&self.old).clone()),
            };
            if let Some(event) = event {
                return event;
            }
        }
    }

    /// The answer for the record that the goal has now. All of them agree.
    fn unanswered(&self, goal: &str, names: &[String]) -> Event {
        let record = self.queue.goal(goal).unwrap().get("conditions");
        let good = |name: &String| CheckResult {
            name: name.clone(),
            answer: Answer::Fine,
            message: String::new(),
            commit: String::new(),
            head: String::new(),
        };
        Event::ConditionsAnswered {
            goal: goal.into(),
            gate: record["gate"].as_str().unwrap().into(),
            since: record["since"].clone(),
            sender: record["sender"].as_u64().unwrap() as u32,
            answers: names.iter().map(good).collect(),
            commit: "c0ffee".into(),
            head: "c0ffee".into(),
            uncommitted: Some(0),
        }
    }

    /// Answer conditions, not always well
    fn conditions(&mut self) -> Option<Event> {
        if self.asking.is_empty() {
            return None;
        }
        let at = self.rng.below(self.asking.len());
        let mut event = self.asking.swap_remove(at);
        let moved = self.commit();
        if let Event::ConditionsAnswered {
            answers,
            commit,
            head,
            uncommitted,
            ..
        } = &mut event
        {
            match self.rng.below(10) {
                0 => {
                    let at = self.rng.below(answers.len());
                    answers[at].answer = *self.rng.pick(&[
                        Answer::Fix,
                        Answer::Person,
                        Answer::Later,
                        Answer::Broken,
                    ]);
                }
                1 => drop(answers.pop()),
                2 => *uncommitted = *self.rng.pick(&[None, Some(1)]),
                3 => *head = "moved".into(),
                4 => answers.reverse(),
                _ => *commit = moved,
            }
        }
        Some(event)
    }

    /// Answer one of the things to do
    fn answer(&mut self) -> Option<Event> {
        if self.rng.chance(25) {
            return self.conditions();
        }
        if self.todo.is_empty() {
            return None;
        }
        let at = self.rng.below(self.todo.len());
        let (effect, seen) = self.todo.swap_remove(at);
        let lost = if matches!(effect, Effect::RunCheck { .. }) {
            20
        } else {
            5
        };
        if self.rng.chance(lost) {
            // The process has ended in the middle of it. Only a check leaves something that has to be noticed.
            let Effect::RunCheck { goal, run, .. } = effect else {
                return None;
            };
            let why = self.rng.pick(&[Over::Crashed, Over::Stopped]).clone();
            return Some(Event::CheckOver { goal, run, why });
        }
        let token = self.token();
        Some(match effect {
            Effect::Launch { ref goal } => {
                let goal = goal.clone();
                if self.rng.chance(40) {
                    // The launch goes on after this, with the stamp from its beginning.
                    self.todo.push((effect, seen));
                    let fact = match self.rng.below(3) {
                        0 => Fact::Worktree {
                            worktree: format!("/w/{goal}"),
                            branch: format!("pefleet/{goal}"),
                            repo: "/repo".into(),
                            fresh: true,
                        },
                        1 => Fact::Place {
                            workdir: format!("/w/{goal}"),
                            backend: "herdr".into(),
                        },
                        _ => Fact::Opened {
                            pane: "p".into(),
                            workspace: "w".into(),
                        },
                    };
                    return Some(Event::Learned { goal, fact });
                }
                match self.rng.chance(85) {
                    true => Event::Launched { goal, seen, token },
                    false => Event::LaunchFailed {
                        goal,
                        seen,
                        reason: "no room".into(),
                    },
                }
            }
            Effect::Send { goal, what, .. } => match self.rng.chance(85) {
                true => Event::Delivered {
                    goal,
                    seen,
                    what,
                    sends: 1,
                },
                false => Event::NotDelivered {
                    goal,
                    seen,
                    what,
                    reason: "not sent".into(),
                },
            },
            Effect::RunCheck { goal, run, .. } => {
                // `accept` gets its answers in one event.
                let accepting = self.queue.goal(&goal).is_some_and(|g| {
                    let parked = matches!(g.status(), Status::Park { .. });
                    parked && g.running_check().is_some_and(|c| !c.cancelled)
                });
                if accepting {
                    let (answer, message) = (self.check_answer(), "look here".into());
                    let why = Over::Answered { answer, message };
                    return Some(Event::CheckOver { goal, run, why });
                }
                Event::CheckAnswered {
                    goal,
                    run,
                    answer: self.check_answer(),
                    message: "look here".into(),
                    token,
                    commit: self.commit(),
                    head: "c0ffee".into(),
                    uncommitted: self.rng.chance(5).into(),
                    facts: Facts::default(),
                }
            }
            Effect::RunWatcher {
                goal,
                index,
                name,
                waited,
            } => Event::WatchAnswered {
                goal,
                seen,
                index,
                name,
                waited,
                answer: *self.rng.pick(&[
                    Answer::Fix,
                    Answer::Fix,
                    Answer::Fix,
                    Answer::Fine,
                    Answer::Person,
                    Answer::Later,
                    Answer::Broken,
                ]),
                message: format!("key-{}\nplease fix", self.rng.below(6)),
                body_error: self.rng.chance(5).then(|| "no such file".into()),
                facts: Facts::default(),
                token,
                sender: 1,
            },
            Effect::RemoveWorktree { goal, .. } => Event::Cleaned {
                goal,
                removed: self.rng.chance(70),
            },
            Effect::RunConditions { .. }
            | Effect::Notify { .. }
            | Effect::Log(_)
            | Effect::Reply(_)
            | Effect::RemoveState { .. } => return None,
        })
    }

    fn any_goal(&mut self) -> Option<Goal> {
        let goals = self.queue.goals();
        (!goals.is_empty()).then(|| self.rng.pick(goals).clone())
    }

    fn round(&mut self) -> Option<Event> {
        if self.rng.chance(35) {
            return Some(Event::Start {});
        }
        let due = self.queue.next_check().map(|g| g.id().to_string());
        if let Some(goal) = due.filter(|_| self.rng.chance(40)) {
            let (run, facts) = (self.token(), Facts::default());
            return Some(Event::StartCheck {
                goal,
                run,
                accept: None,
                facts,
            });
        }
        let goal = self.any_goal()?;
        let (seen, token, facts) = (goal.stamp(), self.token(), Facts::default());
        let id = goal.id().to_string();
        let sending = self.todo.iter().any(|(e, _)| goal_of(e) == Some(&id));
        Some(match goal.status() {
            Status::Launching if !sending => Event::Recovered {
                goal: id,
                seen,
                sender_alive: false,
                arrived: None,
            },
            Status::Running { .. } | Status::Park { .. } => Event::Observed {
                goal: id,
                seen,
                facts,
                token,
            },
            Status::Gate { .. } | Status::Done { .. } if goal.errand_sent() => Event::Observed {
                goal: id,
                seen,
                facts,
                token,
            },
            Status::Gate { .. } | Status::Done { .. } if goal.has_errand() => {
                let sender_alive = sending;
                Event::Recovered {
                    goal: id,
                    seen,
                    sender_alive,
                    arrived: None,
                }
            }
            Status::Gate { .. } if self.rng.chance(80) && goal.asks_conditions() => {
                match goal.conditions()? {
                    Conditions::Asking { .. } if self.rng.chance(90) => return None,
                    Conditions::Asking { .. } => {
                        // Another round finds that their process is gone.
                        let mut event = self.unanswered(&id, &[]);
                        if let Event::ConditionsAnswered { commit, head, .. } = &mut event {
                            (*commit, *head) = Default::default();
                        }
                        event
                    }
                    _ => Event::AskConditions {
                        goal: id,
                        seen,
                        sender: 1 + self.rng.below(3) as u32,
                        facts,
                    },
                }
            }
            Status::Gate { .. } | Status::Done { .. } => Event::Look {
                goal: id,
                seen,
                facts,
            },
            _ => return None,
        })
    }

    fn person(&mut self) -> Option<Event> {
        let goal = self.any_goal()?;
        let id = goal.id().to_string();
        let by = Origin {
            source: "human".into(),
            via: "cli".into(),
        };
        let token = self.token();
        if self.rng.chance(8) {
            return Some(Event::AskPerson { goal: id });
        }
        Some(match goal.status() {
            Status::Gate { .. } if self.rng.chance(80) => match self.rng.below(5) {
                0 => {
                    let via = "verdict:x.json".into();
                    let gate = goal.cur_step()?.name();
                    let since = goal.get("gate_since").clone();
                    let since = if self.rng.chance(80) { since } else { json!(5) };
                    Event::Approve {
                        goal: id,
                        seen: None,
                        by: Origin { source: "tool".into(), via },
                        stop: Some(Stop { gate, since }),
                        commit: "c0ffee".into(),
                    }
                }
                1 => Event::Reject { goal: id, text: "again".into(), to: None, by, stop: None },
                _ => Event::Approve { goal: id, seen: Some(goal.stamp()), by, stop: None, commit: String::new() },
            },
            Status::Park { .. } if self.rng.chance(80) => match self.rng.below(7) {
                6 => Event::StartCheck { goal: id, run: token, accept: Some(0), facts: Facts::default() },
                0 => {
                    let to = goal.step(0)?.name();
                    Event::Reject { goal: id, text: "no".into(), to: Some(to), by, stop: None }
                }
                1..4 => Event::Accept { goal: id, seen: Some(goal.stamp()), facts: Facts::default(), checks: Vec::new() },
                _ => Event::Continue { goal: id, text: String::new(), alive: self.rng.chance(70), token },
            },
            Status::Done { .. } => match self.rng.below(6) {
                0 => Event::Remove { goal: id, seen: Some(goal.stamp()) },
                1 => Event::Reset { goal: id },
                2 => self.adopt(),
                _ => Event::Clean { goal: id },
            },
            _ if self.calm && self.rng.chance(90) => return None,
            _ => match self.rng.below(8) {
                0 => Event::Finish { goal: id },
                1 => Event::Reset { goal: id },
                2 => Event::Remove { goal: id, seen: Some(goal.stamp()) },
                3 => Event::Add { goal: json!({"id": format!("n{}", self.tokens), "prompt": "new", "status": "pending", "resources": ["db"]}).as_object()?.clone() },
                _ => return None,
            },
        })
    }

    pub fn adopt(&mut self) -> Event {
        let id = format!("x{}", self.tokens);
        let goal = json!({
            "id": id, "prompt": "taken over", "cwd": "/repo", "resources": ["db"], "branch": id,
            "steps": [{"name": "impl", "prompt": "p"},
                      {"name": "review", "type": "gate", "hold": self.rng.chance(50), "watch": ["w/one"], "approve_if": ["gate/one"]},
                      {"name": "land", "prompt": "p", "resources": ["port"]}],
        });
        Event::Adopt {
            goal: goal.as_object().unwrap().clone(),
            at: self.rng.below(3),
            commit: "c0ffee".into(),
            park: self.rng.chance(40).then(|| "look at it first".into()),
            asked: ["k2", "k1", "k2"][..self.rng.below(4)]
                .iter()
                .map(|key| Asked {
                    watcher: "w/one".into(),
                    key: key.to_string(),
                })
                .collect(),
            agent: None,
            uses_place: None,
            uses_branch: None,
        }
    }

    fn check_answer(&mut self) -> Answer {
        match self.rng.below(100) {
            0..70 => Answer::Fine,
            70..85 => Answer::Fix,
            85..92 => Answer::Later,
            92..97 => Answer::Person,
            _ => Answer::Broken,
        }
    }

    /// The branch moves now and then while a check runs.
    fn commit(&mut self) -> String {
        match self.rng.chance(10) {
            true => "moved".into(),
            false => "c0ffee".into(),
        }
    }

    /// Put a made-up fact into an event.
    fn look_up(&mut self, event: &mut Event, need: Need) {
        if let (Event::Accept { .. }, Need::Check(i)) = (&*event, need) {
            let id = value(event, "goal");
            let duty = self.queue.goal(id.as_str().unwrap()).unwrap().duty();
            let name = duty.check(i).unwrap().name.to_string();
            let answer = self.check_answer();
            if let Event::Accept { checks, .. } = event {
                checks.push(CheckResult {
                    name,
                    answer,
                    message: "look here".into(),
                    commit: "c0ffee".into(),
                    head: "c0ffee".into(),
                });
            }
            return;
        }
        if let (Event::Recovered { arrived, .. }, Need::Arrival) = (&mut *event, need) {
            *arrived = Some(self.rng.chance(50));
            return;
        }
        let event_kind = value(event, "type");
        let event_kind = event_kind.as_str().unwrap();
        let moved = self.commit();
        let (Event::Observed { facts, .. }
        | Event::Look { facts, .. }
        | Event::WatchAnswered { facts, .. }
        | Event::StartCheck { facts, .. }
        | Event::AskConditions { facts, .. }
        | Event::CheckAnswered { facts, .. }
        | Event::Accept { facts, .. }) = event
        else {
            panic!("{need:?} has no place in {event:?}");
        };
        match need {
            Need::Worker => {
                let from = if self.calm { 8 } else { 0 };
                facts.worker = Some(match from + self.rng.below(20 - from) {
                    0 => Worker::Gone,
                    1 => Worker::Blocked,
                    2 => Worker::Other("unknown".into()),
                    3..8 => Worker::Working,
                    8..12 => Worker::Done,
                    _ => Worker::Idle,
                })
            }
            Need::Record => {
                facts.record = Some(match self.rng.chance(40) {
                    true => Record::None,
                    false => Record::Found(Transcript {
                        path: "/t.jsonl".into(),
                        last: self.now - self.rng.below(3000) as i64,
                        tools: ["", "", "Bash"][self.rng.below(3)].into(),
                        background: self.rng.chance(15),
                        agents: self.rng.chance(15),
                    }),
                })
            }
            Need::Screen => {
                let from = if self.calm { 3 } else { 0 };
                facts.screen = Some(match from + self.rng.below(10 - from) {
                    0 => Screen::Human {
                        human: "which one?".into(),
                        after_done: self.rng.chance(50),
                    },
                    1..4 => Screen::Nothing,
                    _ => Screen::Done,
                })
            }
            Need::Unmet => {
                let unmet = self
                    .rng
                    .chance(20)
                    .then(|| "uncommitted changes: 1".to_string());
                facts.unmet = Some(unmet.into_iter().collect());
            }
            Need::Commands => facts.commands = Some(self.rng.chance(50)),
            Need::Commit => {
                let asks = matches!(event_kind, "ask_conditions");
                facts.commit = Some(if asks { moved } else { "c0ffee".into() });
            }
            Need::Head => facts.head = Some("c0ffee".into()),
            Need::Check(_) | Need::Arrival => panic!("{need:?} has no place in {event:?}"),
        }
    }
}

/// A field of an event
pub fn value(event: &Event, key: &str) -> Value {
    serde_json::to_value(event).unwrap()[key].clone()
}

fn goal_of(effect: &Effect) -> Option<&str> {
    match effect {
        Effect::Launch { goal }
        | Effect::Send { goal, .. }
        | Effect::RunCheck { goal, .. }
        | Effect::RunWatcher { goal, .. }
        | Effect::RemoveWorktree { goal, .. } => Some(goal),
        Effect::RunConditions { .. }
        | Effect::Notify { .. }
        | Effect::Log(_)
        | Effect::Reply(_)
        | Effect::RemoveState { .. } => None,
    }
}
