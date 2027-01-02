//! Random sequences of events. This plays the part of the caller: it keeps the things to do, answers them in any
//! order, with facts that are good or bad, and lets people act in between.

use super::{NOW, Rng, gated_queue, landing_queue, pending_queue};
use pefleet_kernel::cards::Asks;
use pefleet_kernel::event::{Asked, CheckResult, Spot, Stop};
use pefleet_kernel::review::{Change, Finished, Reviews};
use pefleet_kernel::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::num::NonZeroUsize;

pub struct Player {
    pub rng: Rng,
    /// Numbers of their own for the themes, so that everything else comes as it would without them
    themes: Rng,
    pub queue: Queue,
    pub config: Config,
    pub now: i64,
    todo: Vec<(Effect, Stamp)>,
    /// The answers of conditions that run, still without what they say
    asking: Vec<Event>,
    /// What the follower was asked
    following: Vec<Vec<follow::Asked>>,
    /// Answers that were given, to give them once more later
    old: Vec<Event>,
    tokens: u32,
    /// Does a person set numbers of places, and change them now and then?
    places: bool,
    /// People and bad luck leave the goals alone for the most part, so that they get to their gates.
    calm: bool,
    /// Does everything work out from now on?
    good: bool,
    /// Have the agents reached their usage limit?
    limited: bool,
}

/// One event, and what came of it
pub struct Turn {
    pub before: Queue,
    pub event: Event,
    pub result: Result<Decision, Refusal>,
}

impl Player {
    pub fn new(seed: u64) -> Player {
        // Some are about gates, because the others seldom get that far.
        let mut player = match seed % 3 {
            0 => Player::with(gated_queue, seed, true),
            _ => Player::with(pending_queue, seed, false),
        };
        player.config.follows = player.rng.chance(60);
        player.config.follow_approves = player.rng.chance(80);
        player.config.needs_review = player.themes.chance(20);
        player
    }

    /// With goals that compete for the resources of their last steps
    pub fn landing(seed: u64) -> Player {
        Player::with(landing_queue, seed, false)
    }

    fn with(queue: fn(&mut Rng) -> Value, seed: u64, calm: bool) -> Player {
        let mut rng = Rng(seed);
        let queue = Queue::from_json(queue(&mut rng)).unwrap();
        let config = Config {
            max_parallel: 1 + rng.below(3),
            park_holds: rng.chance(60),
            watch_secs: 50,
            dialog_secs: [0, 60, 180][rng.below(3)],
            max_errands: 1 + rng.below(2),
            errand_new_worker: rng.chance(60),
            approve_if: rng.chance(90),
            // As the settings give it, and as a launch writes it to the goal
            agent_kind: "claude".into(),
            ..Config::default()
        };
        let todo = Vec::new();
        let places = rng.chance(50);
        let mut player = Player {
            rng,
            themes: Rng(!seed),
            queue,
            config,
            now: NOW,
            todo,
            asking: Vec::new(),
            following: Vec::new(),
            old: Vec::new(),
            tokens: 0,
            places,
            calm,
            good: false,
            limited: false,
        };
        player.set_places();
        player
    }

    /// With a new number, more goals than that can hold a resource.
    fn set_places(&mut self) {
        if !self.places {
            return;
        }
        self.config.places.clear();
        for name in ["db", "port", "api", "suite", "land"] {
            let places = *self.rng.pick(&[1, 1, 2, 2, 3]);
            if places > 1 || self.rng.chance(50) {
                let places = NonZeroUsize::new(places).unwrap();
                self.config.places.insert(name.into(), places);
            }
        }
    }

    /// Does something go wrong?
    fn mishap(&mut self, percent: usize) -> bool {
        !self.good && self.rng.chance(percent)
    }

    /// What the model has said last. A usage limit is for all workers, and lasts for a while.
    fn said(&mut self) -> Option<Said> {
        let turns = if self.limited { 10 } else { 20 };
        self.limited ^= self.rng.chance(turns);
        let at = self.now - self.rng.below(30) as i64;
        if self.limited {
            let until = at - 100 + self.rng.below(1000) as i64;
            let until = self.rng.chance(30).then_some(until);
            return Some(Said::Limit { at, until });
        }
        self.rng.chance(70).then_some(Said::Answer { at })
    }

    fn token(&mut self) -> String {
        self.tokens += 1;
        format!("{:08x}", self.tokens)
    }

    /// Let something happen, and look facts up for as long as the kernel asks for them.
    pub fn turn(&mut self) -> Turn {
        self.now += self.rng.below(90) as i64;
        let event = self.event();
        self.play(event)
    }

    fn play(&mut self, mut event: Event) -> Turn {
        if self.places && self.rng.chance(4) {
            self.set_places();
            // This can also leave more goals with a resource than it has places.
            self.config.park_holds = self.rng.chance(60);
        }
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
                if let Effect::AskFollower { goals } = effect {
                    self.following.push(goals.clone());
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
                0..5 if self.config.follows => self.follower(),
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

    /// Ask the follower, or let it answer. Often everything is merged, but git does not always say so too.
    fn follower(&mut self) -> Option<Event> {
        if self.following.is_empty() {
            return Some(Event::Follow {});
        }
        let at = self.rng.below(self.following.len());
        let asked = self.following.swap_remove(at);
        let (mut goals, mut tips) = (Vec::new(), BTreeMap::new());
        for follow::Asked { goal, .. } in &asked {
            let commit = self.commit();
            let next = match self.rng.below(5) {
                0 => None,
                1 => Some(follow::Next::Merge),
                _ => Some(follow::Next::Over),
            };
            match self.rng.below(10) {
                0 => {}
                1 => drop(tips.insert(goal.clone(), "more".into())),
                _ => drop(tips.insert(goal.clone(), commit.clone())),
            }
            goals.push(follow::Move {
                goal: goal.clone(),
                next,
                text: "t".into(),
                url: None,
                news: vec!["n".into()],
                commit: self.rng.chance(95).then_some(commit),
            });
        }
        Some(Event::Followed {
            sample: None,
            timed_out: false,
            asked,
            name: "follow/x".into(),
            goals,
            gone: Vec::new(),
            tips,
            broken: None,
        })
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
        if !self.good && self.rng.chance(25) {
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
        if self.mishap(lost) {
            // The process has ended in the middle of it. Only a check leaves something that has to be noticed.
            let Effect::RunCheck { goal, run, .. } = effect else {
                return None;
            };
            let why = self
                .rng
                .pick(&[Over::Crashed, Over::Stopped, Over::Stuck(Some(7))])
                .clone();
            return Some(Event::CheckOver { goal, run, why });
        }
        let token = self.token();
        Some(match effect {
            Effect::Launch { ref goal } => {
                let goal = goal.clone();
                // A launch that works out makes a worktree first.
                let place = self.queue.goal(&goal).map(|g| g.get("worktree").is_null());
                if self.good && place == Some(true) {
                    self.todo.push((effect, seen));
                    let fact = Fact::Worktree {
                        worktree: format!("/w/{goal}"),
                        branch: format!("pefleet/{goal}"),
                        repo: "/repo".into(),
                        fresh: true,
                    };
                    return Some(Event::Learned { goal, fact });
                }
                if self.mishap(40) {
                    // The launch goes on after this, with the stamp from its beginning.
                    self.todo.push((effect, seen));
                    let fact = match self.rng.below(4) {
                        0 => Fact::Worktree {
                            worktree: format!("/w/{goal}"),
                            branch: format!("pefleet/{goal}"),
                            repo: "/repo".into(),
                            fresh: true,
                        },
                        1 => Fact::Place {
                            workdir: format!("/w/{goal}"),
                            backend: "herdr".into(),
                            agent_kind: "claude".into(),
                        },
                        2 => Fact::Opened {
                            pane: "p".into(),
                            workspace: "w".into(),
                        },
                        _ => Fact::Closed {
                            workspace: "w".into(),
                        },
                    };
                    return Some(Event::Learned { goal, fact });
                }
                if self.mishap(5) {
                    return Some(Event::LaunchPutOff { goal, seen });
                }
                match !self.mishap(15) {
                    true => Event::Launched { goal, seen, token },
                    false => Event::LaunchFailed {
                        goal,
                        seen,
                        reason: "no room".into(),
                        may_pass: self.rng.chance(50),
                    },
                }
            }
            Effect::Send { goal, what, .. } => match !self.mishap(15) {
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
                    let why = Over::Answered {
                        answer,
                        message,
                        commit: self.commit(),
                    };
                    return Some(Event::CheckOver { goal, run, why });
                }
                // Such a step is seldom reached before the end, so people also have to look when nothing goes wrong.
                let step = self.queue.goal(&goal).and_then(Goal::cur_step);
                let returns = step.is_some_and(|s| !s.get("gate_again_min").is_null());
                let answer = match returns && self.rng.chance(25) {
                    true => Answer::Person,
                    false => self.check_answer(),
                };
                Event::CheckAnswered {
                    observation: None,
                    goal,
                    run,
                    answer,
                    message: "look here".into(),
                    token,
                    commit: self.commit(),
                    head: "c0ffee".into(),
                    uncommitted: self.mishap(5).into(),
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
            Effect::RemoveWorktree { goal, tidying, .. } => Event::Cleaned {
                goal,
                seen,
                removed: self.rng.chance(70),
                why: tidying.then(|| "a file".into()),
            },
            Effect::RunConditions { .. }
            | Effect::AskFollower { .. }
            | Effect::Notify { .. }
            | Effect::Instruct { .. }
            | Effect::Log(_)
            | Effect::Reply(_)
            | Effect::RemoveState { .. } => return None,
        })
    }

    /// From now on, nothing goes wrong and nothing is added.
    pub fn end_well(&mut self) {
        self.good = true;
        // Watchers would only give more work to goals that a person is about to approve.
        self.todo
            .retain(|(effect, _)| !matches!(effect, Effect::RunWatcher { .. }));
        // `remove` can leave a dependency on a goal that is gone. Rounds stop then, until a person repairs that.
        let mut queue = self.queue.to_json();
        let ids: Vec<String> = self.queue.goals().iter().map(|g| g.id().into()).collect();
        for goal in queue["goals"].as_array_mut().unwrap() {
            if let Some(after) = goal.get_mut("after").and_then(Value::as_array_mut) {
                after.retain(|dep| {
                    let target = dep.as_str().unwrap().split('@').next();
                    ids.iter().any(|id| Some(&**id) == target)
                });
            }
        }
        self.queue = Queue::from_json(queue).unwrap();
    }

    /// One of the things that can happen without a person. `None` if there is nothing left.
    pub fn turn_alone(&mut self) -> Option<Turn> {
        self.now += 10;
        if !self.todo.is_empty() && self.rng.chance(50) {
            return self.answer().map(|event| self.play(event));
        }
        let mut can = Vec::new();
        let start = Event::Start {};
        let started = decide(&self.queue, &start, &self.config, self.now).unwrap();
        if !started.effects.is_empty() {
            can.push(start);
        }
        for goal in self.queue.goals() {
            let id = goal.id().to_string();
            if self
                .todo
                .iter()
                .any(|(effect, _)| goal_of(effect) == Some(&id))
            {
                continue; // its answer comes first
            }
            let (seen, facts) = (goal.stamp(), Facts::default());
            let token = format!("{:08x}", self.tokens + 1);
            let (check, next) = (goal.check_run(), self.queue.next_check());
            let due = next.is_some_and(|next| next.id() == id);
            let unsent = goal.has_errand() && !goal.errand_sent();
            match goal.conditions() {
                Some(Conditions::Due) => can.push(Event::AskConditions {
                    goal: id.clone(),
                    seen: seen.clone(),
                    sender: 1,
                    facts: facts.clone(),
                }),
                Some(Conditions::Asking { .. }) => {
                    can.push(self.unanswered(&id, &goal.approve_if()));
                }
                _ => {}
            }
            let blocked = !self.queue.reading_blockers(goal, &self.config).is_empty();
            let asking = goal.asks_conditions() || goal.has_errand();
            if goal.question_wished().is_some() && !asking && !blocked {
                can.push(Event::PutQuestion {
                    goal: id.clone(),
                    seen: seen.clone(),
                    facts: facts.clone(),
                    token: token.clone(),
                    sender: 1,
                });
            }
            if goal.card_wished().is_some() && !asking && !blocked {
                can.push(Event::WriteCard {
                    goal: id.clone(),
                    seen: seen.clone(),
                    has_card: false,
                    unknown: None,
                    facts: facts.clone(),
                    token: token.clone(),
                    sender: 1,
                });
            }
            if let Some(check) = check.filter(|check| check.phase == Phase::Running) {
                if check.stuck {
                    continue; // until a person ends it
                }
                let (run, why) = (check.run, Over::Crashed);
                can.push(Event::CheckOver { goal: id, run, why });
            } else if due {
                let (run, accept) = (token, None);
                can.push(Event::StartCheck {
                    goal: id,
                    run,
                    accept,
                    facts,
                });
            } else if goal.status() == Status::Launching || unsent {
                let (sender_alive, arrived) = (false, Some(true));
                can.push(Event::Recovered {
                    goal: id,
                    seen,
                    sender_alive,
                    arrived,
                });
            } else if goal.is_busy() || goal.goes_back_at().is_some() {
                can.push(Event::Observed {
                    goal: id,
                    seen,
                    facts,
                    token,
                });
            }
        }
        if can.is_empty() {
            // Only an answer can be left.
            let event = self.answer()?;
            return Some(self.play(event));
        }
        self.tokens += 1;
        let event = self.rng.pick(&can).clone();
        Some(self.play(event))
    }

    /// A person approves a gate, accepts or continues what is parked, or ends the program of a stuck check. `None` if
    /// there is no such goal.
    pub fn turn_of_a_person(&mut self) -> Option<Turn> {
        let stopped = |g: &&Goal| {
            let stopped = matches!(g.status(), Status::Gate { .. } | Status::Park { .. });
            stopped || stuck_run(g).is_some()
        };
        let stopped: Vec<Goal> = self.queue.goals().iter().filter(stopped).cloned().collect();
        if stopped.is_empty() {
            return None;
        }
        let goal = self.rng.pick(&stopped).clone();
        let (id, seen, token) = (goal.id().to_string(), Some(goal.stamp()), self.token());
        let ended = stuck_run(&goal).filter(|_| self.rng.chance(50));
        let event = match goal.status() {
            _ if ended.is_some() => {
                let (run, why) = (ended.unwrap(), Over::Crashed);
                Event::CheckOver { goal: id, run, why }
            }
            Status::Gate { .. } => {
                let (source, via) = ("human".into(), "cli".into());
                let (by, commit) = (Origin { source, via }, "c0ffee".into());
                Event::Approve {
                    goal: id,
                    seen,
                    by,
                    text: String::new(),
                    stop: None,
                    commit,
                    reviews: None,
                    whole_issue: None,
                    without_review: false,
                }
            }
            Status::Park { .. } if self.rng.chance(50) => {
                let (facts, checks) = (Facts::default(), Vec::new());
                Event::Accept {
                    goal: id,
                    seen,
                    facts,
                    checks,
                }
            }
            _ => {
                let (text, alive) = (String::new(), self.rng.chance(50));
                Event::Continue {
                    goal: id,
                    text,
                    alive,
                    token,
                }
            }
        };
        Some(self.play(event))
    }

    /// A person puts a goal first, or takes that back.
    pub fn turn_about_urgency(&mut self) -> Option<Turn> {
        let goal = self.any_goal()?.id().to_string();
        let on = self.rng.chance(75);
        Some(self.play(Event::Urgent { goal, on }))
    }

    /// Now and then, a person sets the focus, or gives a goal another theme.
    pub fn turn_about_themes(&mut self) -> Option<Turn> {
        if !self.themes.chance(12) {
            return None;
        }
        if self.themes.chance(30) {
            let mut themes = self.themes.some(&["inbox", "fixes", "docs"], 50);
            if self.themes.chance(50) {
                themes.reverse();
            }
            return Some(self.play(Event::Focus { themes }));
        }
        let goals = self.queue.goals();
        let goal = (!goals.is_empty()).then(|| self.themes.pick(goals))?;
        let goal = goal.id().to_string();
        let theme = *self.themes.pick(&["inbox", "inbox", "fixes", "docs", ""]);
        Some(self.play(Event::Change {
            goal,
            after: Vec::new(),
            not_after: Vec::new(),
            prompt: None,
            theme: Some(theme.into()),
            place: None,
            steps: None,
            pipeline: String::new(),
        }))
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
        let kinds = |goal: &Goal| Reading::ALL.into_iter().find(|it| goal.has_left_work(*it));
        let mut left = self.queue.goals().iter();
        let left = left.find_map(|goal| Some((goal.id().to_string(), goal.stamp(), kinds(goal)?)));
        if let Some((goal, seen, kind)) = left
            && self.rng.chance(90)
        {
            let commit = self.commit();
            return Some(Event::CardLeft {
                goal,
                seen,
                kind,
                commit,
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
            // Only a daemon that starts looks at these, and that seldom meets one that somebody is at.
            _ if goal.errand_launching() && sending && self.rng.chance(90) => return None,
            Status::Gate { .. } | Status::Done { .. } if goal.has_errand() => {
                let sender_alive = sending;
                Event::Recovered {
                    goal: id,
                    seen,
                    sender_alive,
                    arrived: None,
                }
            }
            _ if goal.question_wished().is_some() && self.rng.chance(60) => Event::PutQuestion {
                goal: id,
                seen,
                facts,
                token,
                sender: 1,
            },
            _ if goal.card_wished().is_some() && self.rng.chance(60) => Event::WriteCard {
                goal: id,
                seen,
                has_card: self.rng.chance(10),
                unknown: self.rng.chance(10).then(|| "git does not answer".into()),
                facts,
                token,
                sender: 1,
            },
            Status::Done { .. } if !goal.get("cleaned_at").is_null() && self.rng.chance(80) => {
                Event::Retire { goal: id, seen }
            }
            Status::Done { .. } if self.rng.chance(60) => match self.rng.below(5) {
                0 => Event::Keep {
                    goal: id,
                    seen,
                    why: "a file".into(),
                },
                1..3 => Event::Retire { goal: id, seen },
                _ => Event::Clean {
                    goal: id,
                    seen: Some(seen),
                },
            },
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
            _ if goal.wants_count() && self.rng.chance(50) => Event::Counted {
                goal: id,
                answers: self.count(&goal),
            },
            Status::Gate { .. } | Status::Done { .. } => Event::Look {
                goal: id,
                seen,
                facts,
            },
            _ => return None,
        })
    }

    fn count(&mut self, goal: &Goal) -> usage::Answers {
        let asked = goal.asked().into_iter();
        let mut answers: usage::Answers = asked
            .map(|request| {
                let tokens = usage::Tokens {
                    output: 1,
                    ..Default::default()
                };
                let found = match self.rng.below(4) {
                    0 => usage::Found::NotThere,
                    1 => usage::Found::Unknown,
                    _ => usage::Found::Used([("model-a".into(), tokens)].into()),
                };
                (request.token, found)
            })
            .collect();
        // As if the goal got a request after somebody has looked
        if self.rng.chance(10) {
            answers.pop_last();
        }
        answers
    }

    fn person(&mut self) -> Option<Event> {
        let goal = self.any_goal()?;
        let id = goal.id().to_string();
        if self.rng.chance(10) {
            let on = self.rng.chance(75);
            return Some(Event::Urgent { goal: id, on });
        }
        let often = if self.calm { 5 } else { 20 };
        if self.rng.chance(often) {
            return self.change();
        }
        let by = Origin {
            source: "human".into(),
            via: "cli".into(),
        };
        let token = self.token();
        if self.rng.chance(8) {
            return Some(Event::AskPerson { goal: id });
        }
        if matches!(goal.status(), Status::Gate { .. }) && self.rng.chance(15) {
            return Some(Event::AskCard {
                goal: id,
                seen: Some(goal.stamp()),
                again: self.rng.chance(50),
            });
        }
        if matches!(goal.status(), Status::Gate { .. }) && self.rng.chance(15) {
            let is_verdict = self.rng.chance(30);
            let stop = Stop {
                gate: goal.cur_step()?.name(),
                since: goal.get("gate_since").clone(),
                commit: None,
            };
            let by = match is_verdict {
                true => Origin {
                    source: "inbox".into(),
                    via: "verdict:x.json".into(),
                },
                false => by,
            };
            return Some(Event::AskWorker {
                goal: id,
                seen: (!is_verdict).then(|| goal.stamp()),
                text: "why is it like that?".into(),
                by,
                stop: is_verdict.then_some(stop),
            });
        }
        Some(match goal.status() {
            Status::Gate { .. } if self.rng.chance(80) => match self.rng.below(5) {
                0 => {
                    let by = Origin {
                        source: "tool".into(),
                        via: "verdict:x.json".into(),
                    };
                    let since = goal.get("gate_since").clone();
                    let seen = ["c0ffee", "0ld"][self.rng.below(2)].to_string();
                    let stop = Some(Stop {
                        gate: goal.cur_step()?.name(),
                        since: if self.rng.chance(80) { since } else { json!(5) },
                        commit: self.rng.chance(50).then_some(seen),
                    });
                    let commit = "c0ffee".into();
                    if self.rng.chance(30) {
                        return Some(Event::Reject {
                            goal: id,
                            text: "again".into(),
                            to: None,
                            by,
                            stop,
                            commit,
                        });
                    }
                    Event::Approve {
                        goal: id,
                        seen: None,
                        by,
                        text: String::new(),
                        stop,
                        commit,
                        reviews: None,
                        whole_issue: None,
                        without_review: false,
                    }
                }
                1 => Event::Reject {
                    goal: id,
                    text: "again".into(),
                    to: None,
                    by,
                    stop: None,
                    commit: String::new(),
                },
                _ => Event::Approve {
                    goal: id,
                    seen: Some(goal.stamp()),
                    by,
                    text: String::new(),
                    stop: None,
                    commit: "c0ffee".into(),
                    reviews: None,
                    whole_issue: None,
                    without_review: false,
                },
            },
            Status::Park { .. } if self.rng.chance(80) => match self.rng.below(7) {
                6 => Event::StartCheck {
                    goal: id,
                    run: token,
                    accept: Some(0),
                    facts: Facts::default(),
                },
                0 => {
                    let to = goal.step(0)?.name();
                    Event::Reject {
                        goal: id,
                        text: "no".into(),
                        to: Some(to),
                        by,
                        stop: None,
                        commit: String::new(),
                    }
                }
                1..4 => Event::Accept {
                    goal: id,
                    seen: Some(goal.stamp()),
                    facts: Facts::default(),
                    checks: Vec::new(),
                },
                _ => Event::Continue {
                    goal: id,
                    text: String::new(),
                    alive: self.rng.chance(70),
                    token,
                },
            },
            Status::Done { .. } => match self.rng.below(6) {
                0 => Event::Remove {
                    goal: id,
                    seen: Some(goal.stamp()),
                },
                1 => Event::Reset {
                    goal: id,
                    commit: String::new(),
                },
                2 => self.adopt(),
                _ => Event::Clean {
                    goal: id,
                    seen: None,
                },
            },
            _ if self.calm && self.rng.chance(90) => return None,
            _ => match self.rng.below(8) {
                0 => Event::Finish { goal: id },
                1 => Event::Reset {
                    goal: id,
                    commit: String::new(),
                },
                2 => Event::Remove {
                    goal: id,
                    seen: Some(goal.stamp()),
                },
                3 => self.add(),
                _ => return None,
            },
        })
    }

    fn add(&mut self) -> Event {
        let id = format!("n{}", self.tokens);
        let mut goal = json!({"id": id, "prompt": "new", "status": "pending", "resources": ["db"]});
        if self.rng.chance(50) {
            goal["steps"] =
                json!([{"name": "land", "prompt": "p", "resources": ["port"], "past_limit": true}]);
        }
        if self.rng.chance(80) {
            let item = format!("x:{}", self.rng.below(2));
            goal["from"] = json!({"url": format!("https://x.invalid/{item}"), "item": item});
        }
        let goal = goal.as_object().unwrap().clone();
        let place = self.rng.chance(50).then(|| self.spot()).flatten();
        let (again, after_plan) = (self.rng.chance(50), self.rng.chance(25));
        Event::Add {
            goal,
            place,
            again,
            after_plan,
        }
    }

    /// A place in the queue, possibly a senseless one
    fn spot(&mut self) -> Option<Spot> {
        match self.rng.chance(40) {
            true => Some(Spot::First),
            false => Some(Spot::AheadOf(self.any_goal()?.id().into())),
        }
    }

    /// A person changes a goal in any way, also one that makes no sense.
    pub fn change(&mut self) -> Option<Event> {
        let goal = self.any_goal()?.id().to_string();
        let (mut after, mut not_after, mut prompt, mut place) = Default::default();
        let mut steps = None;
        let kinds = match self.rng.chance(80) {
            true => vec![self.rng.below(6)],
            false => vec![0, 1, 2, 3, 4],
        };
        for kind in kinds {
            match kind {
                0 => {
                    after = (0..1 + self.rng.below(2))
                        .filter_map(|_| self.dependency())
                        .collect()
                }
                1 => {
                    let all = self.queue.goal(&goal)?.get("after").clone();
                    let all = all.as_array().cloned().unwrap_or_default();
                    let known = all.iter().filter(|_| self.rng.chance(60));
                    let known = known.map(|dep| dep.as_str().unwrap().split('@').next().unwrap());
                    not_after = known.map(String::from).collect();
                }
                2 => prompt = Some(format!("prompt {}", self.rng.below(3))),
                3 => place = self.spot(),
                _ => steps = Some(self.pipeline(&goal)),
            }
        }
        Some(Event::Change {
            goal,
            after,
            not_after,
            prompt,
            theme: None,
            place,
            steps,
            pipeline: "other".into(),
        })
    }

    /// The steps of a goal with a few differences, as if somebody had changed its pipeline
    fn pipeline(&mut self, goal: &str) -> Value {
        let goal = self.queue.goal(goal).unwrap();
        let steps = goal.get("steps").clone();
        // Few goals wait, and the step that one waits for is the interesting one.
        let waits_for = waits(goal).then(|| goal.step_idx());
        let mut steps = match steps.as_array() {
            Some(steps) if !steps.is_empty() => steps.clone(),
            _ => vec![json!({"name": "only", "prompt": "p"})],
        };
        for _ in 0..1 + self.rng.below(2) {
            let here = waits_for.filter(|i| *i < steps.len() && self.rng.chance(80));
            let i = here.unwrap_or_else(|| self.rng.below(steps.len()));
            let name = ["docs", "tidy", "look"][self.rng.below(3)];
            let resource = ["db", "port", "api"][self.rng.below(3)];
            let hold = self.rng.chance(50);
            let new = match name {
                "look" => json!({"name": name, "type": "gate", "hold": hold}),
                _ => json!({"name": name, "prompt": "p", "resources": [resource]}),
            };
            match self.rng.below(5) {
                0 if steps.len() > 1 => {
                    steps.remove(i);
                }
                0 | 1 => steps.insert(i, new),
                2 => steps.push(new),
                3 => steps[i]["resources"] = json!([resource]),
                _ => {
                    let other = self.rng.below(steps.len());
                    steps.swap(i, other);
                }
            }
        }
        json!(steps)
    }

    fn dependency(&mut self) -> Option<String> {
        if self.rng.chance(5) {
            return Some("nobody".into());
        }
        let goal = self.any_goal()?;
        if self.rng.chance(50) {
            return Some(goal.id().into());
        }
        let step = goal.step(self.rng.below(goal.step_count()))?.name();
        Some(format!("{}@{step}", goal.id()))
    }

    /// A person changes the pipeline of a goal that waits for its next step, or for a new worker.
    pub fn turn_about_waiting_steps(&mut self) -> Option<Turn> {
        self.other_steps(waits)
    }

    /// A person changes the pipeline of a goal while the conditions of its gate are asked.
    pub fn turn_about_asked_steps(&mut self) -> Option<Turn> {
        self.other_steps(Goal::asks_conditions)
    }

    fn other_steps(&mut self, of: fn(&Goal) -> bool) -> Option<Turn> {
        let mut goals = self.queue.goals().iter();
        let goal = goals.find(|g| of(g))?.id().to_string();
        let steps = Some(self.pipeline(&goal));
        Some(self.play(Event::Change {
            goal,
            after: Vec::new(),
            not_after: Vec::new(),
            prompt: None,
            theme: None,
            place: None,
            steps,
            pipeline: "other".into(),
        }))
    }

    pub fn turn_about_a_change(&mut self) -> Option<Turn> {
        let event = self.change()?;
        Some(self.play(event))
    }

    pub fn adopt(&mut self) -> Event {
        let id = format!("x{}", self.tokens);
        let goal = json!({
            "id": id, "prompt": "taken over", "cwd": "/repo", "resources": ["db"], "branch": id,
            "steps": [{"name": "impl", "prompt": "p"},
                      {"name": "review", "type": "gate", "hold": self.rng.chance(50), "watch": ["w/one"], "approve_if": ["gate/one"]},
                      {"name": "land", "prompt": "p", "resources": ["port"], "past_limit": true}],
        });
        let at = self.rng.below(3);
        let why = self.rng.chance(40).then(|| "look at it first".to_string());
        let (note, park) = if at == 1 { (why, None) } else { (None, why) };
        Event::Adopt {
            goal: goal.as_object().unwrap().clone(),
            at,
            commit: "c0ffee".into(),
            park,
            note,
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
        if self.good {
            return Answer::Fine;
        }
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
        match self.mishap(10) {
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
        if let (Event::Approve { reviews, .. }, Need::Reviews) = (&mut *event, need) {
            let commit = if self.good || self.rng.chance(70) {
                "c0ffee"
            } else {
                "0ld"
            };
            *reviews = Some(Reviews {
                change: Change::Some,
                has_tool: true,
                whole: (self.good || self.rng.chance(70)).then(|| Finished {
                    tool: "crit".into(),
                    commit: commit.into(),
                    comments: !self.good && self.rng.chance(10),
                    base: None,
                }),
                parts: Vec::new(),
                parts_show_all: false,
            });
            return;
        }
        let event_kind = value(event, "type");
        let event_kind = event_kind.as_str().unwrap();
        let moved = self.commit();
        let (Event::Observed { facts, .. }
        | Event::Look { facts, .. }
        | Event::WatchAnswered { facts, .. }
        | Event::WriteCard { facts, .. }
        | Event::PutQuestion { facts, .. }
        | Event::StartCheck { facts, .. }
        | Event::AskConditions { facts, .. }
        | Event::CheckAnswered { facts, .. }
        | Event::BackToGate { facts, .. }
        | Event::Accept { facts, .. }) = event
        else {
            panic!("{need:?} has no place in {event:?}");
        };
        match need {
            Need::Worker if self.good => facts.worker = Some(Worker::Idle),
            // At a gate, the worker waits for long, and gets lost more often than while it works.
            Need::Worker
                if matches!(
                    event_kind,
                    "look" | "watch_answered" | "write_card" | "put_question"
                ) && self.rng.chance(40) =>
            {
                facts.worker = Some(Worker::Gone);
            }
            Need::Record if self.good => facts.record = Some(Record::None),
            Need::Screen if self.good => facts.screen = Some(Screen::Done),
            Need::Unmet if self.good => facts.unmet = Some(Vec::new()),
            Need::Worker => {
                let from = if self.calm { 8 } else { 0 };
                facts.worker = Some(match from + self.rng.below(20 - from) {
                    0 => Worker::Gone,
                    1 => Worker::Blocked,
                    2 => Worker::Other("unknown".into()),
                    3 => Worker::NoAnswer,
                    4..8 => Worker::Working,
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
                        finished: None,
                        agents: self.rng.chance(15),
                        model: self.rng.chance(15),
                        said: self.said(),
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
            Need::Repair => facts.repair = Some(Default::default()),
            Need::Quiescence => {
                facts.commands = Some(self.rng.chance(50));
                facts.uncommitted = Some(0);
            }
            Need::Commands => facts.commands = Some(self.rng.chance(50)),
            Need::Commit => {
                let asks = matches!(event_kind, "ask_conditions");
                facts.commit = Some(if asks { moved } else { "c0ffee".into() });
            }
            Need::Head => facts.head = Some("c0ffee".into()),
            Need::Dir => facts.dir = Some(self.good || self.rng.chance(90)),
            Need::Asks => {
                // After checks, it is asked twice, and the goal goes on only if it is nothing both times.
                let asks = [Asks::Nothing, Asks::Nothing, Asks::Card, Asks::Unsaid];
                facts.asks = Some(*self.rng.pick(&asks));
            }
            Need::Uncommitted => {
                facts.uncommitted = Some(self.rng.chance(10).into());
                facts.git_silent |= self.rng.chance(5);
            }
            Need::Check(_) | Need::Arrival | Need::Reviews => {
                panic!("{need:?} has no place in {event:?}")
            }
        }
    }
}

/// The run of a check that only a person can end
fn stuck_run(goal: &Goal) -> Option<String> {
    let check = goal.running_check().filter(|check| check.stuck);
    check.map(|check| check.run)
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
        | Effect::AskFollower { .. }
        | Effect::Notify { .. }
        | Effect::Instruct { .. }
        | Effect::Log(_)
        | Effect::Reply(_)
        | Effect::RemoveState { .. } => None,
    }
}

/// Does a goal wait for its turn at a step, or for a worker in the place of the one that it has lost?
fn waits(goal: &Goal) -> bool {
    let lost = *goal.get("status") == "pending" && !goal.get("token").is_null();
    lost || *goal.get("status") == "waiting"
}
