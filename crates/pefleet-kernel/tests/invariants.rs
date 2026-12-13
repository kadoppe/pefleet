//! What always holds, whatever happens in whatever order

mod common;

use common::play::{Player, Turn, value};
use pefleet_kernel::*;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
struct Witness {
    tokens: HashSet<Value>,
    /// The checks that let a request pass, by goal and token. There is an entry once the declaration was accepted.
    passed: HashMap<(String, Value), HashSet<usize>>,
    /// How often each event was accepted, and goals became done
    seen: HashMap<String, usize>,
    /// Seconds that goals were seen to spend, by goal and state. The states have the names that the record uses.
    spent: HashMap<(String, &'static str), i64>,
    last: i64,
}

/// The state whose time a goal spends
fn counts_as(goal: &Goal) -> Option<&'static str> {
    Some(match goal.status() {
        _ if goal.has_errand() => "errand",
        Status::Launching => "starting",
        Status::Running { .. } => "working",
        Status::Waiting { .. } => "waiting",
        Status::Park { .. } => "parked",
        Status::Gate { .. } => "gate",
        _ => return None,
    })
}

#[test]
fn invariants_hold_in_random_sequences() {
    let mut witness = Witness::default();
    for seed in 0..200 {
        let mut player = Player::new(seed);
        witness.tokens.clear();
        witness.passed.clear();
        witness.spent.clear();
        witness.last = player.now;
        for i in 0..80 {
            let turn = player.turn();
            let checked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                witness.check(&player, &turn)
            }));
            if checked.is_err() {
                let (event, result) = (&turn.event, turn.result.map(|d| d.effects));
                let before = turn.before.to_json();
                let after = player.queue.to_json();
                panic!(
                    "seed {seed}, event {i}: {event:?}\nbefore: {before}\nafter: {after}\nresult: {result:?}"
                );
            }
        }
    }
    // The sequences are worth nothing if they do not get around.
    for event in [
        "start",
        "learned",
        "launched",
        "launch_failed",
        "delivered",
        "not_delivered",
        "recovered",
        "observed",
        "start_check",
        "check_answered",
        "check_over",
        "look",
        "watch_answered",
        "approve",
        "reject",
        "continue",
        "accept",
        "finish",
        "reset",
        "add",
        "adopt",
        "remove",
        "clean",
        "cleaned",
        "keep",
        "retire",
        "DONE",
    ] {
        let count = witness.seen.get(event).copied().unwrap_or(0);
        assert!(count >= 10, "{event} happened only {count} times");
    }
}

impl Witness {
    fn check(&mut self, player: &Player, turn: &Turn) {
        let (event, config) = (&turn.event, &player.config);
        let kind = value(event, "type").as_str().unwrap().to_string();
        let id = value(event, "goal")
            .as_str()
            .unwrap_or_default()
            .to_string();

        // The time up to this event belongs to the states before it.
        for goal in turn.before.goals() {
            if let Some(state) = counts_as(goal) {
                let spent = self.spent.entry((goal.id().into(), state)).or_default();
                *spent += player.now - self.last;
            }
        }
        self.last = player.now;

        // 4. An answer about an earlier state changes nothing.
        let seen = value(event, "seen");
        if !seen.is_null() {
            let now = turn
                .before
                .stamp(&id)
                .map(|s| serde_json::to_value(s).unwrap());
            let fits = now.is_some_and(|now| {
                (0..6).all(|i| seen[i] == now[i] || (i == 4 && seen[0] != "done"))
            });
            // What `clean` took from the goal comes back in any case, if the worktree is still there.
            let back = matches!(event, Event::Cleaned { removed: false, .. });
            if !fits && !back {
                let kind = turn.result.as_ref().err().map(|r| r.kind);
                let not_parked = matches!(event, Event::Accept { .. }) && seen[0] != "park";
                assert!(
                    kind == Some(Kind::Stale) || not_parked,
                    "an old answer counts"
                );
            }
        }
        let Ok(decision) = &turn.result else {
            return;
        };
        self.check_answers(event, &turn.before, &decision.queue);
        check_tidying(event, &turn.before, &decision.queue, config);
        *self.seen.entry(kind).or_default() += 1;
        let queue = &decision.queue;

        self.note_evidence(event, &id, &turn.before);
        for goal in queue.goals() {
            let before = turn.before.goal(goal.id());
            self.check_done(event, before, goal);

            self.check_times(goal, player.now);

            // 3. One request at a time, and a token is never used again
            let stopped = matches!(goal.status(), Status::Gate { .. } | Status::Done { .. });
            assert!(!goal.has_errand() || stopped, "an errand next to a step");
            let token = goal.get("token");
            if !token.is_null() && before.is_none_or(|b| b.get("token") != token) {
                assert!(self.tokens.insert(token.clone()), "a token is used twice");
            }

            // While the program of a check may be alive, nothing begins in its worktree.
            let checked = goal.running_check();
            if let Some(check) = &checked {
                let launching = goal.status() == Status::Launching;
                assert!(!launching, "a launch next to a check");
                let held = goal.holds(config.park_holds);
                assert!(check.holds.iter().all(|name| held.contains(name)));
                let sent = decision.effects.iter().any(|effect| match effect {
                    Effect::Launch { goal: id } | Effect::Send { goal: id, .. } => id == goal.id(),
                    _ => false,
                });
                assert!(!sent, "a request next to a check");
            }
            if goal.check_run().is_some() {
                assert!(queue.outlook(config).busy > 0, "nobody looks after a check");
            }
            // It goes away only through an event about this run.
            let ran = before.and_then(Goal::running_check);
            if let Some(ran) = ran.filter(|ran| checked.as_ref().is_none_or(|c| c.run != ran.run)) {
                let end = matches!(event, Event::CheckAnswered { .. } | Event::CheckOver { .. });
                assert!(
                    end && value(event, "run") == *ran.run,
                    "a check is forgotten"
                );
            }

            // 5. A person can always go on with a goal. Only a check that still runs can delay that.
            let possible = |event| decide(queue, &event, config, player.now).is_ok();
            let goal_id = || goal.id().to_string();
            let by = || Origin {
                source: "human".into(),
                via: "cli".into(),
            };
            assert!(possible(Event::Finish { goal: goal_id() }));
            assert!(possible(Event::Reset { goal: goal_id() }));
            if let Status::Gate { errand, .. } = goal.status() {
                let text = "again".into();
                assert!(possible(Event::Reject {
                    goal: goal_id(),
                    text,
                    to: None,
                    by: by(),
                    stop: None
                }));
                let approve = Event::Approve {
                    goal: goal_id(),
                    seen: Some(goal.stamp()),
                    by: by(),
                    stop: None,
                    commit: String::new(),
                };
                assert!(possible(approve) == errand.is_none());
            }
            if let Status::Park { .. } = goal.status() {
                let token = "unused".into();
                let resumed = possible(Event::Continue {
                    goal: goal_id(),
                    text: String::new(),
                    alive: false,
                    token,
                });
                assert!(resumed == checked.is_none());
            }

            // 7. A done goal has no record of reaching a step that comes after the one where it ended.
            let reached = goal.get("reached").as_object();
            for step in reached.into_iter().flat_map(|steps| steps.keys()) {
                let at = goal.step_pos(step).expect("a step of the goal");
                let done = matches!(goal.status(), Status::Done { .. });
                assert!(!done || at <= goal.step_idx(), "{step} of {}", goal.id());
            }
            let at_gate = matches!(goal.status(), Status::Gate { .. });
            assert!(at_gate || goal.get("released").is_null(), "a stale key");

            // Nothing that the kernel does not know gets lost.
            if let Some(before) = before {
                assert_eq!(before.get("later"), goal.get("later"));
                assert_eq!(before.get("steps"), goal.get("steps"));
            }
        }
        check_resources(queue, config);
        assert_eq!(queue.to_json()["later"], json!([1, null]));
        assert_eq!(Queue::from_json(queue.to_json()).unwrap(), *queue);
    }

    /// Rule 4 for a check: the run takes the place of the stamp. An answer that nobody wants only ends the record, and
    /// so does one for a commit that is not the one at the beginning.
    fn check_answers(&self, event: &Event, before: &Queue, after: &Queue) {
        let Event::CheckAnswered {
            goal,
            run,
            commit,
            head,
            ..
        } = event
        else {
            return;
        };
        let mut left = before.to_json();
        let (before, whole) = (before.goal(goal).unwrap(), after);
        let after = whole.goal(goal).unwrap();
        let check = before.running_check().expect("no check runs");
        assert_eq!(check.run, *run, "an answer of another run counts");
        if check.cancelled {
            let goals = left["goals"].as_array_mut().unwrap();
            let same = goals.iter_mut().find(|g| g["id"] == *goal).unwrap();
            same.as_object_mut().unwrap().shift_remove("check_run");
            assert!(
                whole.to_json() == left,
                "a cancelled check decides something"
            );
        }
        if check.commit != *commit || check.head != *head {
            let on = |g: &Goal| (g.get("step").clone(), g.get("token").clone());
            assert!(on(before) == on(after) && after.check_run().is_none());
        }
    }

    /// 7. The record of times accounts for every second, and does not grow with what happens.
    fn check_times(&self, goal: &Goal, now: i64) {
        let times = goal.times(now);
        // What a goal did before it was taken over is not known.
        assert!(times.complete == goal.get("adopted").is_null());
        assert!(times.steps.len() <= goal.step_count());
        let sum = |key: fn(&times::StepTimes) -> i64| times.steps.iter().map(key).sum::<i64>();
        for (state, sum) in [
            ("starting", sum(|s| s.starting)),
            ("working", sum(|s| s.working - s.starting)),
            ("waiting", sum(|s| s.waiting)),
            ("parked", sum(|s| s.parked)),
            ("gate", sum(|s| s.gate)),
            ("errand", sum(|s| s.errand)),
        ] {
            let spent = self.spent.get(&(goal.id().to_string(), state));
            assert_eq!(sum, spent.copied().unwrap_or(0), "{}: {state}", goal.id());
        }
        assert_eq!(times.now.is_some(), counts_as(goal).is_some());
    }

    /// Remember declarations that met the conditions, and the checks that passed after them.
    fn note_evidence(&mut self, event: &Event, id: &str, before: &Queue) {
        let Some(goal) = before.goal(id) else {
            return;
        };
        let request = (id.to_string(), goal.get("token").clone());
        match event {
            Event::Observed { facts, .. } => {
                let met = facts.unmet.as_ref().is_some_and(Vec::is_empty);
                if facts.screen == Some(Screen::Done) && met {
                    self.passed.entry(request).or_default();
                }
            }
            Event::CheckAnswered { run, answer, .. } => {
                let check = goal.running_check().filter(|c| !c.cancelled);
                let Some(check) = check.filter(|c| c.run == *run) else {
                    return;
                };
                let warns = goal.duty().check(check.index).unwrap().warns;
                if *answer == Answer::Fine || (*answer == Answer::Fix && warns) {
                    let passed = self.passed.get_mut(&request);
                    passed
                        .expect("a check without a declaration")
                        .insert(check.index);
                }
            }
            _ => {}
        }
    }

    /// 2. A goal is done only after its conditions and checks, an approval of its last gate, or `finish`.
    fn check_done(&mut self, event: &Event, before: Option<&Goal>, goal: &Goal) {
        let done = |g: &Goal| matches!(g.status(), Status::Done { .. });
        if !done(goal) || before.is_some_and(done) {
            return;
        }
        *self.seen.entry("DONE".into()).or_default() += 1;
        let before = before.expect("a goal does not begin as done");
        let last = before.step_idx() + 1 == before.step_count();
        let checks = before.duty().checks.as_array().unwrap().len();
        match event {
            Event::Finish { .. } => {}
            Event::Approve { .. } => assert!(last && before.is_gate()),
            Event::Accept {
                facts,
                checks: answers,
                ..
            } => {
                assert!(last && facts.screen == Some(Screen::Done));
                assert!(facts.unmet.as_ref().is_some_and(Vec::is_empty));
                let duty = before.duty();
                let good = |(i, c): (usize, &event::CheckResult)| {
                    c.answer == Answer::Fine
                        || (c.answer == Answer::Fix && duty.check(i).unwrap().warns)
                };
                assert!(answers.len() == checks && answers.iter().enumerate().all(good));
            }
            Event::Observed { .. } | Event::CheckAnswered { .. } => {
                let request = (goal.id().to_string(), before.get("token").clone());
                let passed = self
                    .passed
                    .get(&request)
                    .expect("done without a declaration");
                assert!(last && passed.len() == checks);
            }
            _ => panic!("done without a reason"),
        }
    }
}

/// 8. Cleaning up without a person takes nothing from a goal that is not over, and leaves the others as they are.
fn check_tidying(event: &Event, before: &Queue, after: &Queue, config: &Config) {
    use tidying::Next;
    if let Event::Cleaned {
        goal,
        seen,
        removed: true,
        ..
    } = event
    {
        let goal = before.goal(goal).unwrap();
        assert!(matches!(goal.status(), Status::Done { .. }));
        assert!(goal.stamp() == *seen, "another worktree is written off");
    }
    if let Event::Clean {
        goal,
        seen: Some(_),
    } = event
    {
        assert_eq!(before.tidy_next(before.goal(goal).unwrap()), Next::Worktree);
    }
    let Event::Retire { goal: id, .. } = event else {
        return;
    };
    let goal = before.goal(id).unwrap();
    assert!(matches!(goal.status(), Status::Done { .. }));
    assert!(goal.get("worktree").is_null() && !goal.get("cleaned_at").is_null());
    assert_eq!(before.outlook(config).busy, after.outlook(config).busy);
    let left: Vec<&Goal> = before.goals().iter().filter(|g| g.id() != id).collect();
    assert_eq!(left, after.goals().iter().collect::<Vec<_>>());
    let found = |queue: &Queue| problems::problems(&queue.to_json()).unwrap();
    assert_eq!(found(before), found(after), "the queue has a new problem");
}

fn check_resources(queue: &Queue, config: &Config) {
    let ph = config.park_holds;
    let is_waiting = |g: &Goal| matches!(g.status(), Status::Waiting { .. });
    for (i, a) in queue.goals().iter().enumerate() {
        let holds = a.holds(ph);
        for b in &queue.goals()[i + 1..] {
            // 1. A resource belongs to one goal.
            let both = b.holds(ph).iter().any(|r| holds.contains(r));
            assert!(!both, "{} and {}", a.id(), b.id());
        }
        // 6. Goals that wait do not wait for each other.
        if let Status::Waiting { reserved } = a.status() {
            let checked = a.running_check().is_some();
            assert!(reserved || checked || holds.is_empty());
            let others = queue
                .goals()
                .iter()
                .filter(|g| g.id() != a.id() && is_waiting(g));
            let taken: Vec<String> = others.flat_map(|g| g.holds(ph)).collect();
            assert!(!reserved || a.needs().iter().all(|r| !taken.contains(r)));
        }
    }
}
