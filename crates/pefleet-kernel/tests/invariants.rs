//! What always holds, whatever happens in whatever order

mod common;

use common::play::{Player, Turn, value};
use pefleet_kernel::cards::Asks;
use pefleet_kernel::review::{Change, Finished, Reviews};
use pefleet_kernel::*;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::num::NonZeroUsize;
use std::panic::resume_unwind;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;

/// What keeps the conditions from opening a gate: the beginning of each reason. The sequences seldom lead to warnings,
/// so `spec/` has to do for those.
const SHUT: &[&str] = &[
    "the settings turn conditions off",
    "a person wants to decide",
    "it has been rejected before",
    "its branch has moved since it arrived",
    "it does not say why",
    "there is no answer",
    "its work has changed",
    "uncommitted changes",
];

#[derive(Default)]
struct Witness {
    tokens: HashSet<Value>,
    /// What the worker has said about the gate after its step, by goal and token
    asks: HashMap<(String, Value), Asks>,
    /// The checks that let a request pass, by goal and token. There is an entry once the declaration was accepted.
    passed: HashMap<(String, Value), HashSet<usize>>,
    /// How often each event was accepted, and goals became done
    seen: HashMap<String, usize>,
    /// Seconds that goals were seen to spend, by goal and state. The states have the names that the record uses.
    spent: HashMap<(String, &'static str), i64>,
    /// The last line of the history about each goal, if it was under way then
    lines: HashMap<String, times::Move>,
    /// The same seconds by the lines of the history, up to the last one
    told: HashMap<(String, String), i64>,
    last: i64,
    /// The goals whose worker can have got the current step, since they came to it
    asked: HashSet<String>,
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

/// Play the sequences of these seeds on all cores, and return how often each thing was seen in all of them together.
/// [`Witness::begin`] forgets everything else between two seeds, so it does not matter which thread plays which.
fn play_side_by_side(
    seeds: u64,
    play: impl Fn(u64, &mut Witness) + Sync,
) -> HashMap<String, usize> {
    let next = AtomicU64::new(0);
    let play_some = || {
        let mut witness = Witness::default();
        loop {
            let seed = next.fetch_add(1, Ordering::Relaxed);
            if seed >= seeds {
                return witness.seen;
            }
            play(seed, &mut witness);
        }
    };
    let cores = thread::available_parallelism().map_or(1, NonZeroUsize::get);
    let mut seen = HashMap::new();
    thread::scope(|scope| {
        // A panic says the name of its thread.
        let test = thread::current().name().unwrap_or("a test").to_string();
        let start = |_| {
            let thread = thread::Builder::new().name(test.clone());
            thread.spawn_scoped(scope, play_some).unwrap()
        };
        let threads: Vec<_> = (0..cores).map(start).collect();
        for thread in threads {
            let part = thread.join().unwrap_or_else(|panic| resume_unwind(panic));
            for (what, count) in part {
                *seen.entry(what).or_default() += count;
            }
        }
    });
    seen
}

#[test]
fn invariants_hold_in_random_sequences() {
    let seen = play_side_by_side(600, |seed, witness| {
        let mut player = Player::new(seed);
        witness.begin(&player);
        for i in 0..80 {
            if let Some(turn) = player.turn_about_themes() {
                witness.look(&player, turn, &format!("seed {seed}, before event {i}"));
            }
            let asked = player
                .rng
                .chance(3)
                .then(|| player.turn_about_asked_steps());
            let turn = asked.flatten().unwrap_or_else(|| player.turn());
            witness.look(&player, turn, &format!("seed {seed}, event {i}"));
        }
        player.end_well();
        everything_gets_done(&mut player, witness, &format!("seed {seed}"));
    });
    // The sequences are worth nothing if they do not get around.
    for event in [
        "start",
        "learned",
        "launched",
        "launch_failed",
        "launch_put_off",
        "delivered",
        "not_delivered",
        "recovered",
        "observed",
        "start_check",
        "check_answered",
        "check_over",
        "look",
        "watch_answered",
        "ask_conditions",
        "conditions_answered",
        "ask_person",
        "ask_card",
        "write_card",
        "ask_worker",
        "put_question",
        "A CARD",
        "A REPLY",
        "OPEN",
        "MERGED",
        "a late answer",
        "A NEW WORKER",
        "A USAGE LIMIT",
        "NOTHING IS OPEN",
        "approve",
        "reject",
        "continue",
        "accept",
        "finish",
        "reset",
        "urgent",
        "another after",
        "another prompt",
        "another place",
        "focus",
        "another theme",
        "THE FOCUS FIRST",
        "other steps for a goal that has not started",
        "other steps for a goal that stays where it is",
        "a place for a new goal",
        "another goal from an issue",
        "a goal is passed twice",
        "other steps while conditions are asked",
        "add",
        "adopt",
        "remove",
        "clean",
        "cleaned",
        "keep",
        "retire",
        "counted",
        "DONE",
        "line launch",
        "line start",
        "line wait",
        "line arrive",
        "line park",
        "line done",
        "line approve",
        "line reject",
        "line continue",
        "line accept",
        "line errand",
        "line return",
        "line reset",
        "line remove",
    ] {
        let count = seen.get(event).copied().unwrap_or(0);
        assert!(count >= 10, "{event} happened only {count} times");
    }
    for &reason in SHUT {
        let count = seen.get(reason).copied().unwrap_or(0);
        assert!(count >= 3, "{reason}: only {count} times");
    }
}

/// The goals above rarely get as far as a landing that others have to wait for.
#[test]
fn invariants_hold_while_goals_land() {
    let seen = play_side_by_side(110, |seed, witness| {
        let mut player = Player::landing(seed);
        witness.begin(&player);
        for i in 0..100 {
            if let Some(turn) = player.turn_about_themes() {
                witness.look(&player, turn, &format!("landing {seed}, before event {i}"));
            }
            let turn = match player.rng.below(10) {
                0 => Some(player.turn()),
                1..3 => player.turn_of_a_person(),
                3 if player.rng.chance(40) => player.turn_about_urgency(),
                3 if player.rng.chance(40) => player.turn_about_a_change(),
                4 => player.turn_about_waiting_steps(),
                _ => player.turn_alone(),
            };
            if let Some(turn) = turn {
                witness.look(&player, turn, &format!("landing {seed}, event {i}"));
            }
        }
        player.end_well();
        everything_gets_done(&mut player, witness, &format!("landing {seed}"));
    });
    for event in [
        "THE FOCUS FIRST",
        "BEYOND THE LIMIT",
        "URGENT BEYOND THE LIMIT",
        "URGENT WITHOUT A SLOT",
        "LETS ANOTHER PASS",
        "STUCK",
        "another gate",
        "another work step",
        "other resources for the same step",
        "a goal without its worker keeps its first step",
        "other steps for an urgent goal",
        "SIDE BY SIDE",
        "TOO MANY",
        "BACK AT THE GATE",
        "line fix",
    ] {
        let count = seen.get(event).copied().unwrap_or(0);
        assert!(count >= 10, "{event} happened only {count} times");
    }
    // Workers seldom get lost here.
    let count = seen.get("the current step is kept").copied();
    assert!(count >= Some(3), "kept only {count:?} times");
}

/// Rule 10: if nothing goes wrong any more and people approve, accept and continue, every goal gets done. Whenever
/// nothing is left to do without a person, nobody is in line any more. So goals that block each other cannot hide.
fn everything_gets_done(player: &mut Player, witness: &mut Witness, who: &str) {
    let is_done = |g: &Goal| matches!(g.status(), Status::Done { .. });
    for i in 0..2000 {
        // Mostly nobody is there, so that what can go on without a person comes to its end.
        let person = player.rng.chance(10).then(|| player.turn_of_a_person());
        let turn = person.flatten().or_else(|| player.turn_alone());
        let turn = turn.or_else(|| {
            let queue = &player.queue;
            let left = || format!("{who}, event {i} of the end: {}", queue.to_json());
            let left_in_line = line(queue, "", &player.config);
            assert!(left_in_line.is_empty(), "nobody goes on. {}", left());
            let stuck = queue.goals().iter().filter(|g| is_stuck(g)).count();
            assert_eq!(queue.outlook(&player.config).busy, stuck, "{}", left());
            player.turn_of_a_person()
        });
        let Some(turn) = turn else {
            let queue = &player.queue;
            let all = queue.goals().iter().all(is_done);
            assert!(all, "{who}: not done: {}", queue.to_json());
            return;
        };
        witness.look(player, turn, &format!("{who}, event {i} of the end"));
    }
    panic!("{who}: no end: {}", player.queue.to_json());
}

/// Where a goal stands among those that wait, as docs/PATTERN.md says it: urgent goals first, then landings, then goals
/// that are under way, then new ones. Within each of these, the themes go in the order of the focus, with all that are not in
/// it at the end, and then the order of the queue counts. For urgent goals, only that does. Written once more, and not taken from the kernel. `at` is
/// the goal with its step, `queue` has its status.
fn place(queue: &Queue, at: &Goal) -> (u8, usize, usize) {
    let goals = queue.goals().iter();
    let index = goals.clone().position(|g| g.id() == at.id()).unwrap();
    let new = queue.goals()[index].get("status") == "pending";
    let class = match (urgent(at), lands(at), new) {
        (true, _, _) => 0,
        (_, true, _) => 1,
        (_, false, false) => 2,
        (_, false, true) => 3,
    };
    let focus = focus(queue);
    let theme = queue.goals()[index].get("theme");
    let in_focus = focus.iter().position(|name| name == theme);
    let theme = match urgent(at) {
        true => 0,
        false => in_focus.unwrap_or(focus.len()),
    };
    (class, theme, index)
}

/// The key as it is in the queue
fn focus(queue: &Queue) -> Vec<Value> {
    let focus = queue.to_json()["focus"].take();
    focus.as_array().cloned().unwrap_or_default()
}

fn lands(at: &Goal) -> bool {
    let step = at.get("step").as_u64().unwrap_or(0) as usize;
    at.get("steps")[step]["past_limit"] == true
}

fn urgent(goal: &Goal) -> bool {
    !goal.get("urgent_at").is_null()
}

/// Does the program of its check run on until a person ends it?
fn is_stuck(goal: &Goal) -> bool {
    goal.running_check().is_some_and(|check| check.stuck)
}

/// How many goals may hold this resource at the same time? The default is one.
fn places(config: &Config, name: &str) -> usize {
    config.places.get(name).map_or(1, |places| places.get())
}

/// The goals that hold this resource
fn holders<'a>(queue: &'a Queue, name: &str, config: &Config) -> Vec<&'a str> {
    let goals = queue.goals().iter();
    let holds = |g: &&Goal| g.holds(config.park_holds).iter().any(|held| held == name);
    goals.filter(holds).map(|g| g.id()).collect()
}

/// Is it doing something that ends without a person?
fn is_at_work(goal: &Goal) -> bool {
    let status = goal.get("status");
    let check = goal.running_check().is_some() && !is_stuck(goal);
    *status == "launching" || *status == "running" || !goal.get("errand").is_null() || check
}

/// Do goals at work have all places of something that this one needs?
fn is_in_use(queue: &Queue, goal: &Goal, config: &Config) -> bool {
    goal.needs().iter().any(|name| {
        let mut users = holders(queue, name, config);
        users.retain(|id| *id != goal.id() && is_at_work(queue.goal(id).unwrap()));
        users.len() >= places(config, name)
    })
}

/// Has its worker met a usage limit that is not over, as far as anybody has seen?
fn is_limited(goal: &Goal) -> bool {
    let limit = goal.get("usage_limit");
    !limit.is_null() && limit["over"] != true
}

/// The goals that wait and need no person to go on. A person has just acted on `moving`, or it goes on by itself.
fn line<'a>(queue: &'a Queue, moving: &str, config: &Config) -> Vec<&'a Goal> {
    let park_holds = config.park_holds;
    let goals = queue.goals().iter();
    let person = goals.clone().filter(|g| {
        let stopped = *g.get("status") == "gate" || *g.get("status") == "park";
        // Conditions answer without a person.
        let asks = ["due", "asking"].contains(&state(&g.json().clone().into()).as_str());
        g.id() != moving && (is_stuck(g) || stopped && g.get("errand").is_null() && !asks)
    });
    // Each of them takes one place of what it holds.
    let taken: Vec<String> = person
        .flat_map(|g| match is_stuck(g) {
            true => g.holds(park_holds),
            false => g.holds_by_status(park_holds),
        })
        .collect();
    let waits = |g: &&Goal| {
        let new = *g.get("status") == "pending" && queue.unmet_after(g).is_empty();
        new || *g.get("status") == "waiting"
    };
    // Another goal has met a usage limit.
    let limited = |g: &Goal| {
        queue
            .goals()
            .iter()
            .any(|o| o.id() != g.id() && is_limited(o))
    };
    let goals = goals.filter(waits).filter(|g| g.running_check().is_none());
    let goals = goals.filter(|g| !limited(g));
    goals
        .filter(|g| {
            let holds = g.holds(park_holds);
            let free = |name: &String| {
                let count = taken.iter().filter(|other| *other == name).count();
                holds.contains(name) || count < places(config, name)
            };
            g.needs().iter().all(free)
        })
        .collect()
}

impl Witness {
    fn begin(&mut self, player: &Player) {
        self.tokens.clear();
        self.asks.clear();
        self.passed.clear();
        self.spent.clear();
        self.asked.clear();
        self.lines.clear();
        self.told.clear();
        self.last = player.now;
    }

    /// Check a turn, and say what it was if something is wrong.
    fn look(&mut self, player: &Player, turn: Turn, when: &str) {
        let checked =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.check(player, &turn)));
        if checked.is_err() {
            let (event, result) = (&turn.event, turn.result.map(|d| d.effects));
            let before = turn.before.to_json();
            let after = player.queue.to_json();
            panic!("{when}: {event:?}\nbefore: {before}\nafter: {after}\nresult: {result:?}");
        }
    }

    /// 8. Nobody takes what a goal ahead in line needs, apart from what a person continues, gates and errands.
    /// 9. Only landings and one urgent goal at a time start beyond the limit.
    fn check_line(&mut self, event: &Event, before: &Queue, after: &Queue, config: &Config) {
        let ph = config.park_holds;
        let bound = matches!(
            event,
            Event::Start {}
                | Event::Observed { .. }
                | Event::CheckAnswered { .. }
                | Event::Approve { .. }
                | Event::Reject { .. }
                | Event::Accept { .. }
                | Event::ConditionsAnswered { .. }
                | Event::Change { .. }
        );
        for goal in after.goals() {
            let Some(old) = before.goal(goal.id()).filter(|_| bound) else {
                continue;
            };
            let had = old.holds(ph);
            let ahead = line(before, goal.id(), config).into_iter().filter(|other| {
                other.id() != goal.id() && place(before, other) < place(before, goal)
            });
            let ahead: Vec<&Goal> = ahead.collect();
            let begins = goal.status() == Status::Launching && old.status() != goal.status();
            let reserves = goal.status() == Status::Waiting { reserved: true };
            if begins || reserves {
                let mut took = goal.holds(ph).into_iter().filter(|r| !had.contains(r));
                let passed = took.find(|r| {
                    let others = holders(before, r, config);
                    let claims = ahead
                        .iter()
                        .filter(|other| other.needs().contains(r) && !others.contains(&other.id()));
                    let claims = claims.count();
                    claims > 0 && others.len() + claims >= places(config, r)
                });
                assert!(passed.is_none(), "{} takes {passed:?}", goal.id());
            }
            let running = matches!(old.status(), Status::Running { .. });
            if running && matches!(goal.status(), Status::Waiting { .. }) {
                let free = |name: &String| {
                    let mut others = holders(before, name, config);
                    others.retain(|id| *id != goal.id());
                    others.len() < places(config, name)
                };
                if goal.needs().iter().all(free) {
                    *self.seen.entry("LETS ANOTHER PASS".into()).or_default() += 1;
                }
            }
            if begins {
                // A goal that has met a usage limit stands in the way until somebody has had an answer.
                let mut limits = after.goals().iter().filter(|g| g.id() != goal.id());
                let limits = limits.find(|g| is_limited(g));
                assert!(limits.is_none(), "{} starts at a limit", goal.id());
            }
            if begins && matches!(event, Event::Start {}) {
                let (class, theme, index) = place(before, goal);
                let passes = line(before, "", config).into_iter().any(|other| {
                    let (other_class, other_theme, other_index) = place(before, other);
                    other_class == class && other_theme > theme && other_index < index
                });
                *self.seen.entry("THE FOCUS FIRST".into()).or_default() += usize::from(passes);
                let active =
                    |g: &&Goal| *g.get("status") == "launching" || *g.get("status") == "running";
                let full = before.goals().iter().filter(active).count() >= config.max_parallel;
                let other = before.goals().iter().filter(active).any(urgent);
                let may = lands(goal) || urgent(goal) && !other;
                assert!(!full || may, "{} goes beyond the limit", goal.id());
                if full {
                    let kind = if lands(goal) { "" } else { "URGENT " };
                    let kind = format!("{kind}BEYOND THE LIMIT");
                    *self.seen.entry(kind).or_default() += 1;
                }
            }
        }
        let limits = |queue: &Queue| queue.goals().iter().filter(|g| is_limited(g)).count();
        if limits(after) > limits(before) {
            *self.seen.entry("A USAGE LIMIT".into()).or_default() += 1;
        }
        if matches!(
            event,
            Event::CheckOver {
                why: Over::Stuck(_),
                ..
            }
        ) {
            *self.seen.entry("STUCK".into()).or_default() += 1;
        }
        let active = |g: &&Goal| *g.get("status") == "launching" || *g.get("status") == "running";
        let full = after.goals().iter().filter(active).count() >= config.max_parallel;
        if full && after.goals().iter().filter(active).any(urgent) {
            let ready = after.claimable(config).into_iter().any(urgent);
            *self.seen.entry("URGENT WITHOUT A SLOT".into()).or_default() += usize::from(ready);
        }
        // The first in line starts, or waits for something that ends without a person.
        assert!(line(after, "", config).is_empty() || after.outlook(config).busy > 0);
    }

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
            if matches!(event, Event::ConditionsAnswered { .. }) {
                *self.seen.entry("a late answer".into()).or_default() += 1;
            }
            return;
        };
        self.check_gates(event, config, &turn.before, decision);
        self.check_answers(event, &turn.before, &decision.queue);
        check_tidying(event, &turn.before, &decision.queue, config);
        *self.seen.entry(kind).or_default() += 1;
        let queue = &decision.queue;

        let lines = times::moves(
            &turn.before,
            queue,
            event,
            config,
            player.now,
            &decision.parks,
        );
        let has_place = matches!(event, Event::Change { steps: None, .. } | Event::Add { .. });
        assert!(!has_place || lines.is_empty(), "another place is no move");
        self.note_lines(lines);
        self.note_evidence(event, &id, &turn.before);

        // 15. Only a person changes the focus, or the theme of a goal.
        match event {
            Event::Focus { themes } => assert_eq!(focus(queue), *themes),
            _ => assert_eq!(focus(queue), focus(&turn.before)),
        }
        for goal in queue.goals() {
            let before = turn.before.goal(goal.id());
            self.check_done(event, before, goal);
            if let Some(before) = before {
                let was = before.get("theme").as_str().unwrap_or_default();
                let wanted = match event {
                    Event::Change {
                        goal: changed,
                        theme: Some(theme),
                        ..
                    } if changed == goal.id() => theme,
                    _ => was,
                };
                let theme = goal.get("theme").as_str().unwrap_or_default();
                assert_eq!(theme, wanted, "the theme of {}", goal.id());
                if theme != was {
                    self.saw("another theme");
                }
            }

            self.check_times(goal, player.now);
            check_usage(before, goal);

            // 11. Only a person puts a goal first, and that ends when it is done.
            let was = before.is_some_and(urgent);
            match event {
                Event::Urgent { goal: marked, on } if goal.id() == marked => {
                    assert_eq!(urgent(goal), *on);
                }
                _ if goal.get("status") == "done" => assert!(!urgent(goal), "urgent and done"),
                _ => assert_eq!(urgent(goal), was, "the mark of {}", goal.id()),
            }

            // 3. One request at a time, and a token is never used again
            let stopped = matches!(goal.status(), Status::Gate { .. } | Status::Done { .. });
            assert!(!goal.has_errand() || stopped, "an errand next to a step");
            let token = goal.get("token");
            if !token.is_null() && before.is_none_or(|b| b.get("token") != token) {
                assert!(self.tokens.insert(token.clone()), "a token is used twice");
            }

            // The wait at a dialog belongs to one request, and the next one must not inherit it.
            let worked_on = goal.is_busy() && goal.check_run().is_none();
            assert!(
                worked_on || goal.get("dialog_since").is_null(),
                "a stale dialog"
            );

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
            assert!(possible(Event::Reset {
                goal: goal_id(),
                commit: String::new()
            }));
            if let Status::Gate { errand, .. } = goal.status() {
                let text = "again".into();
                assert!(possible(Event::Reject {
                    goal: goal_id(),
                    text,
                    to: None,
                    by: by(),
                    stop: None,
                    commit: String::new(),
                }));
                let approve = Event::Approve {
                    goal: goal_id(),
                    seen: Some(goal.stamp()),
                    by: by(),
                    text: String::new(),
                    stop: None,
                    commit: String::new(),
                    reviews: Some(Reviews {
                        change: Change::Some,
                        has_tool: false,
                        whole: None,
                        parts: Vec::new(),
                        parts_show_all: false,
                    }),
                    whole_issue: None,
                    without_review: true,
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
                let token = "unused".into();
                let carried_on = possible(Event::Continue {
                    goal: goal_id(),
                    text: String::new(),
                    alive: true,
                    token,
                });
                let excused = checked.is_some() || is_in_use(queue, goal, config);
                assert!(carried_on || excused || !config.park_holds);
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
            if let Some(before) = before {
                self.check_passed(event, before, goal);
            }

            // 13. A goal that nobody has looked at goes back to its gate with empty hands, and only a person gets it
            //     on from there. Wherever else it goes, nobody has to look any more.
            let look = !goal.get("look").is_null();
            let parked = matches!(goal.status(), Status::Park { .. });
            assert!(!look || parked || at_gate, "a stale look");
            if look && at_gate {
                assert!(goal.holds_by_status(config.park_holds).is_empty() || goal.has_errand());
                assert!(
                    !goal.asks_conditions(),
                    "a program looks in the place of a person"
                );
                if before.is_some_and(|before| before.get("status") == "park") {
                    assert!(goal.get("prompted_step").is_null());
                    *self.seen.entry("BACK AT THE GATE".into()).or_default() += 1;
                }
            }

            // 14. An errand starts a worker only at a gate, and if the settings say so. Once that has failed, no other
            //     one starts at this stop before a worker has done an errand.
            let starts = goal.errand_launching() && before.is_some_and(|b| !b.has_errand());
            if starts {
                assert!(at_gate && config.errand_new_worker, "an unasked worker");
                self.saw("A NEW WORKER");
            }
            if at_gate {
                let since = goal.get("gate_since").as_i64();
                let errands = goal.get("errands").as_array().into_iter().flatten();
                let mut failed = 0;
                for errand in errands.filter(|errand| errand["at"].as_i64() >= since) {
                    match errand["result"].as_str() {
                        Some("done") => failed = 0,
                        Some("failed") if errand["new_worker"] == true => failed += 1,
                        _ => {}
                    }
                }
                assert!(failed <= 1, "one new worker after the other");
            }

            // 15. While its worker writes a card or answers a question, a goal is at its gate and has what it would have there anyway. What was
            //     asked for at one stop is not there at the next.
            if goal.only_reads() {
                assert!(
                    at_gate && goal.check_run().is_none(),
                    "a reading errand works"
                );
                let kept = match goal.keeps_at_gate() {
                    true => goal.needs_after_work(),
                    false => Vec::new(),
                };
                assert_eq!(goal.holds_by_status(config.park_holds), kept);
            }
            let read = before.and_then(|b| b.reading());
            let read = read.filter(|_| at_gate && !goal.has_errand());
            if let Some((before, read)) = before.zip(read) {
                for key in [
                    "gate_since",
                    "reached",
                    "warnings",
                    "watching",
                    "errand_wait",
                ] {
                    assert_eq!(before.get(key), goal.get(key), "{key} after {read:?}");
                }
                self.saw(match read {
                    Reading::Card => "A CARD",
                    Reading::Question => "A REPLY",
                });
            }
            for key in [
                "card_wish",
                "card_failed",
                "question_wish",
                "question_failed",
            ] {
                assert!(at_gate || goal.get(key).is_null(), "a stale {key}");
            }

            // Nothing that the kernel does not know gets lost.
            if let Some(before) = before {
                assert_eq!(before.get("later"), goal.get("later"));
                let other_steps = matches!(event, Event::Change { goal: id, steps: Some(_), .. } if id == goal.id());
                assert!(other_steps || before.get("steps") == goal.get("steps"));
            }
        }
        self.check_change(event, &turn.before, decision);
        self.note_asked(event, &turn.before, decision);
        self.check_resources(&turn.before, queue, config);
        self.check_line(event, &turn.before, queue, config);
        check_openings(&turn.before, queue);
        self.check_taken(event, &turn.before, queue);
        assert_eq!(queue.to_json()["later"], json!([1, null]));
        assert_eq!(Queue::from_json(queue.to_json()).unwrap(), *queue);
    }

    /// 14. An issue that was taken stays taken, whatever happens to its goal, and only `again` makes another goal of it.
    fn check_taken(&mut self, event: &Event, before: &Queue, after: &Queue) {
        let mut expected = taken(before);
        if let Event::Add { goal, again, .. } = event
            && let Some(item) = goal.get("from").map(|from| from["item"].as_str().unwrap())
        {
            let first = expected.iter().all(|(known, _)| known != item);
            assert!(first || *again, "a second goal from {item}");
            if !first {
                self.saw("another goal from an issue");
            }
            expected.push((item.into(), goal["id"].as_str().unwrap().into()));
        }
        let mut found = taken(after);
        expected.sort();
        found.sort();
        assert_eq!(found, expected, "the issues that were taken");
    }

    /// 12. A person changes one goal and nothing else, a goal starts only if what it waits for is there, and only a
    ///     person gives a goal another place.
    fn check_change(&mut self, event: &Event, before: &Queue, decision: &Decision) {
        let after = &decision.queue;
        let moved = match event {
            Event::Change { goal, .. } => goal.clone(),
            Event::Add { goal, .. } => goal["id"].as_str().unwrap().into(),
            _ => String::new(),
        };
        let ids = |queue: &Queue, other: &Queue| -> Vec<String> {
            let goals = queue.goals().iter().map(|g| g.id().to_string());
            goals
                .filter(|id| *id != moved && other.goal(id).is_some())
                .collect()
        };
        assert_eq!(ids(before, after), ids(after, before), "another order");
        let index = |queue: &Queue, id: &str| queue.goals().iter().position(|g| g.id() == id);

        // Nobody waits for themselves.
        let circle = |queue: &Queue| queue.goals().iter().any(|g| waits_for_itself(queue, g));
        assert!(circle(before) || !circle(after), "a circle");

        for goal in after.goals() {
            let Some(was) = before.goal(goal.id()) else {
                continue;
            };
            if *was.get("status") == "pending" && *goal.get("status") == "launching" {
                let deps = strings(was.get("after"));
                assert!(deps.iter().all(|dep| is_there(before, dep)), "too early");
            }
            // How often a goal has been passed
            let count = |g: &Goal| g.get("passed").as_i64().unwrap_or(0);
            let place = |queue, id: &str| index(queue, id);
            let new = before.goal(&moved).is_none();
            let passed = !moved.is_empty()
                && goal.id() != moved
                && place(after, &moved) < place(after, goal.id())
                && (new || place(before, &moved) > place(before, goal.id()));
            let wanted = matches!(
                event,
                Event::Change { place: Some(_), .. } | Event::Add { place: Some(_), .. }
            );
            let started = *goal.get("status") != "pending" && !goal.not_started();
            if passed && wanted && !started {
                assert_eq!(count(goal), count(was) + 1, "{}", goal.id());
                if count(goal) == 2 {
                    self.saw("a goal is passed twice");
                }
            } else if started {
                assert!(goal.get("passed").is_null(), "a count after the start");
            } else {
                assert_eq!(count(goal), count(was), "{}", goal.id());
            }
        }

        if let Event::Add { place: Some(_), .. } = event {
            self.saw("a place for a new goal");
        }
        let Event::Change {
            goal: id,
            after: more,
            prompt,
            place,
            steps,
            ..
        } = event
        else {
            return;
        };
        assert_eq!(before.goals().len(), after.goals().len());
        for (what, given) in [
            ("another prompt", prompt.is_some()),
            (
                "another place",
                place.is_some() && index(before, id) != index(after, id),
            ),
        ] {
            if given {
                self.saw(what);
            }
        }
        for goal in after.goals() {
            let was = before.goal(goal.id()).unwrap();
            let mine = goal.id() == id;
            let moves = mine && steps.is_some() && *was.get("status") == "waiting";
            assert!(
                moves || was.stamp() == goal.stamp(),
                "an answer would not count any more"
            );
            let with_steps = ["steps", "reached"];
            let moving = [
                "status",
                "reserved",
                "gate_since",
                "released",
                "conditions",
                "warnings",
                "times",
            ];
            let same = |key: &str| {
                key == "passed"
                    || mine && ["after", "prompt", "theme"].contains(&key)
                    || mine && steps.is_some() && with_steps.contains(&key)
                    || moves && moving.contains(&key)
                    // A parked goal spends its time at another first step then.
                    || mine && steps.is_some() && was.not_started() && key == "times"
            };
            let rest = |g: &Goal| {
                let keys = g.json().iter().filter(|(key, _)| !same(key));
                keys.map(|(key, value)| (key.clone(), value.clone()))
                    .collect::<HashMap<_, _>>()
            };
            assert_eq!(rest(was), rest(goal), "{} has changed", goal.id());
        }
        let (was, goal) = (before.goal(id).unwrap(), after.goal(id).unwrap());
        let (old, new) = (strings(was.get("after")), strings(goal.get("after")));
        if old != new {
            self.saw("another after");
        }
        let started = !was.not_started();
        assert!(!started || was.get("prompt") == goal.get("prompt"));
        for dep in new.iter().filter(|dep| !old.contains(dep)) {
            assert!(!started && more.contains(dep), "{dep} comes from nowhere");
            let (other, step) = dep.split_once('@').unwrap_or((dep, ""));
            let other = after.goal(other).expect("an unknown goal");
            assert!(step.is_empty() || other.step_pos(step).is_some_and(|i| i > 0));
        }
        let arrives = was.status() != goal.status();
        for effect in &decision.effects {
            let fits = match effect {
                Effect::Log(_) | Effect::Reply(_) => true,
                Effect::Notify { .. } => arrives,
                _ => false,
            };
            assert!(fits, "{effect:?}");
        }
        if steps.is_some() && was.get("steps") != goal.get("steps") {
            self.check_steps(was, goal);
        }
        // Nobody waits for a step that is gone.
        for other in after.goals() {
            for dep in strings(other.get("after")) {
                let there = |queue: &Queue| {
                    let (id, step) = dep.split_once('@').unwrap_or((&dep, ""));
                    queue
                        .goal(id)
                        .is_some_and(|g| step.is_empty() || g.step_pos(step).is_some())
                };
                assert!(!there(before) || there(after), "{dep} is gone");
            }
        }
    }

    /// 13. A goal with other steps keeps what it has begun, and stays where it is. Only if it waits for a step that no
    ///     worker has been given does it come to another one, with the same position.
    fn check_steps(&mut self, was: &Goal, goal: &Goal) {
        let list = |g: &Goal| g.get("steps").as_array().cloned().unwrap_or_default();
        let (old, new) = (list(was), list(goal));
        assert!(*was.get("status") != "done");
        assert!(was.get("step") == goal.get("step") && was.step_idx() < goal.step_count());
        if was.not_started() {
            if self.asked.contains(was.id()) {
                assert!(
                    !old.is_empty() && old[0] == new[0],
                    "the work for the first step is lost"
                );
                self.saw("a goal without its worker keeps its first step");
            }
            return self.saw("other steps for a goal that has not started");
        }
        let at = was.step_idx();
        assert_eq!(old[..at], new[..at], "a step that was done has changed");
        if urgent(was) {
            self.saw("other steps for an urgent goal");
        }
        if was.asks_conditions() {
            self.saw("other steps while conditions are asked");
        }
        let status = |g: &Goal| g.get("status").as_str().unwrap().to_string();
        if old[at] == new[at] {
            assert_eq!(status(was), status(goal));
            if status(was) == "waiting" && self.asked.contains(was.id()) {
                self.saw("the current step is kept");
            }
            return self.saw("other steps for a goal that stays where it is");
        }
        assert!(
            !self.asked.contains(was.id()),
            "the work for a step is lost"
        );
        assert_eq!(status(was), "waiting");
        let is_gate = new[at]["type"] == "gate";
        assert_eq!(status(goal), if is_gate { "gate" } else { "waiting" });
        let commit = |g: &Goal, step: &Value| {
            let name = step["name"].as_str().unwrap();
            g.get("reached")[name]["commit"].clone()
        };
        assert_eq!(commit(was, &old[at]), commit(goal, &new[at]));
        self.saw(match is_gate {
            true => "another gate",
            false if old[at]["name"] == new[at]["name"] => "other resources for the same step",
            false => "another work step",
        });
    }

    /// Remember whose worker can have done something for the current step. A person sends a goal back to a step that was
    /// done before, and nobody knows what was done before a goal was taken over.
    fn note_asked(&mut self, event: &Event, before: &Queue, decision: &Decision) {
        for goal in decision.queue.goals() {
            let was = before.goal(goal.id());
            let came = was.is_none_or(|was| {
                was.step_idx() != goal.step_idx()
                    || matches!(event, Event::Reset { goal: id, .. } if id == goal.id())
            });
            if came {
                self.asked.remove(goal.id());
            }
        }
        if let Event::Reject { goal, .. } = event {
            // Nothing was done by a goal that never got a worker. A launch can fail again and again.
            let was = before.goal(goal).unwrap();
            let traces = ["token", "adopted"];
            if traces.iter().any(|key| !was.get(key).is_null()) {
                self.asked.insert(goal.clone());
            }
        }
        if let Event::Adopt { goal, .. } = event {
            self.asked.insert(goal["id"].as_str().unwrap().into());
        }
        for effect in &decision.effects {
            if let Effect::Send { goal, .. } = effect {
                self.asked.insert(goal.clone());
            }
        }
    }

    fn saw(&mut self, what: &str) {
        *self.seen.entry(what.into()).or_default() += 1;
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
        // Steps that a goal has lost keep their time.
        let only_there = |row: &&times::StepTimes| goal.step_pos(&row.step).is_some();
        assert!(times.steps.iter().filter(only_there).count() <= goal.step_count());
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
            // The history accounts for the same seconds.
            let told = self.told.get(&(goal.id().to_string(), state.to_string()));
            let line = self.lines.get(goal.id());
            let open = line.filter(|line| json!(line.state) == state);
            let told = told.copied().unwrap_or(0) + open.map_or(0, |line| now - line.at);
            assert_eq!(sum, told, "the history of {}: {state}", goal.id());
        }
        assert_eq!(times.now.is_some(), counts_as(goal).is_some());
    }

    /// Follow the history. Each line goes on where the one before has ended.
    fn note_lines(&mut self, lines: Vec<times::Move>) {
        for line in lines {
            *self.seen.entry(format!("line {}", line.event)).or_default() += 1;
            let before = match &*line.event {
                "fix" => self.lines.get(&line.goal).cloned(),
                _ => self.lines.remove(&line.goal),
            };
            let place = |line: &times::Move| line.state.map(|state| state.at(&line.step));
            assert_eq!(line.was, before.as_ref().and_then(place), "{line:?}");
            assert_eq!(line.since, before.as_ref().map(|before| before.at));
            if line.event == "fix" {
                assert_eq!(before.unwrap().state, line.state);
                continue;
            }
            if let Some(before) = before {
                let state = json!(before.state).as_str().unwrap().to_string();
                let told = self.told.entry((line.goal.clone(), state)).or_default();
                *told += line.at - before.at;
            }
            if line.state.is_some() {
                self.lines.insert(line.goal.clone(), line);
            }
        }
    }

    /// 11. A goal leaves a gate only through a person, a verdict, the agreement of every condition for exactly the
    ///     commit with which it arrived, or a follower that says that the commit of its branch is merged. A verdict that names a commit counts only for that one. This reads the keys
    ///     itself and does not ask the kernel what they mean.
    fn check_gates(&mut self, event: &Event, config: &Config, before: &Queue, decision: &Decision) {
        let all = |goal: &Goal| Value::from(goal.json().clone());
        // The step and the time of the stop
        let stop = |goal: &Value| {
            let here = (goal["step"].clone(), goal["gate_since"].clone());
            (goal["status"] == "gate").then_some(here)
        };
        let open = |goal: &Value| ["due", "asking"].contains(&state(goal).as_str());
        for goal in before.goals() {
            let was = all(goal);
            let is = decision.queue.goal(goal.id()).map_or(json!({}), all);
            if stop(&was).is_none() || stop(&was) == stop(&is) && approvals(&was) == approvals(&is)
            {
                continue;
            }
            let about = match event {
                Event::Followed { asked, .. } => asked
                    .iter()
                    .any(|asked| was["id"] == asked.goal && was["gate_since"] == asked.since),
                _ => value(event, "goal") == was["id"],
            };
            assert!(about, "an event moves another goal from its gate");
            match event {
                Event::Approve {
                    by,
                    stop,
                    commit,
                    reviews,
                    ..
                } => {
                    if goal.needs_review(config) {
                        let whole = reviews.as_ref().and_then(|all| all.whole.as_ref());
                        let is_now = |it: &Finished| it.commit == *commit && !it.comments;
                        let is_foreign = by.via != "cli" && by.source != "inbox";
                        let is_merged = was["next_move"]["next"] == "over";
                        let is_seen = is_foreign || is_merged || whole.is_some_and(is_now);
                        assert!(is_seen, "nobody has reviewed it");
                    }
                    assert!(by.via == "cli" || by.via.starts_with("verdict:"));
                    let seen = stop.as_ref().and_then(|stop| stop.commit.as_ref());
                    assert!(seen.is_none_or(|seen| seen == commit));
                }
                Event::Reject { stop, commit, .. } => {
                    let seen = stop.as_ref().and_then(|stop| stop.commit.as_ref());
                    assert!(seen.is_none_or(|seen| seen == commit));
                }
                Event::Finish { .. } | Event::Reset { .. } | Event::Remove { .. } => {}
                Event::ConditionsAnswered {
                    since,
                    sender,
                    answers,
                    commit,
                    head,
                    uncommitted,
                    ..
                } => {
                    let gate = &was["steps"][was["step"].as_u64().unwrap() as usize];
                    let names = gate["approve_if"]
                        .as_array()
                        .expect("a gate without conditions");
                    let fine = |name: &Value| {
                        let of_it = answers.iter().find(|a| *name == a.name);
                        of_it.is_some_and(|a| a.answer == Answer::Fine)
                    };
                    assert!(!names.is_empty() && names.iter().all(fine));
                    assert!(answers.iter().all(|a| a.answer == Answer::Fine));
                    let name = gate["name"].as_str().unwrap();
                    assert!(!commit.is_empty() && was["reached"][name]["commit"] == **commit);
                    assert_eq!(*uncommitted, Some(0));
                    let record = &was["conditions"];
                    assert!(record["state"] == "asking" && record["sender"] == *sender);
                    assert!(record["commit"] == **commit && record["head"] == **head);
                    assert!(record["since"] == *since && was["gate_since"] == *since);
                    assert!(config.approve_if, "the setting is off");
                    for key in ["ask_person", "feedback", "warnings", "look"] {
                        let none = was[key].is_null() || was[key] == json!([]);
                        assert!(none, "opened in spite of {key}");
                    }
                    let last = approvals(&is).last().unwrap().clone();
                    assert!(last["via"] == "conditions" && last["commit"] == **commit);
                    if is["status"] != "done" {
                        let next =
                            is["steps"][is["step"].as_u64().unwrap() as usize]["name"].clone();
                        assert!(is["reached"][next.as_str().unwrap()]["commit"] == **commit);
                    }
                    *self.seen.entry("OPEN".into()).or_default() += 1;
                }
                Event::Followed { goals, tips, .. } => {
                    assert!(config.follows && config.follow_approves && config.approve_if);
                    let answer = goals.iter().find(|it| was["id"] == it.goal).unwrap();
                    assert_eq!(answer.next, Some(follow::Next::Over));
                    let commit = answer.commit.as_ref().expect("nobody knows what is merged");
                    assert_eq!(tips.get(&answer.goal), Some(commit));
                    for key in ["ask_person", "look", "errand"] {
                        assert!(was[key].is_null(), "opened in spite of {key}");
                    }
                    let asking = ["due", "asking"].contains(&state(&was).as_str());
                    assert!(!asking, "its conditions have not answered yet");
                    let later = was["steps"].as_array().unwrap().iter();
                    let mut later = later.skip(was["step"].as_u64().unwrap() as usize + 1);
                    assert!(later.all(|step| step["push"] != true), "a step may push");
                    let last = approvals(&is).last().unwrap().clone();
                    assert!(last["via"] == "follower" && last["commit"] == **commit);
                    let before = approvals(&was);
                    let mut before = before.iter().filter(|it| it["via"] == "follower");
                    assert!(
                        before.all(|it| it["commit"] != **commit),
                        "one merge, two gates"
                    );
                    *self.seen.entry("MERGED".into()).or_default() += 1;
                }
                _ => panic!("the gate has opened without a reason"),
            }
        }
        // A person hears of each stop, but not before the conditions have answered.
        for goal in decision.queue.goals() {
            let is = all(goal);
            let was = before.goal(goal.id()).map_or(json!({}), all);
            let told = decision.effects.iter().any(|effect| {
                let start = format!("GATE {}: ", goal.id());
                matches!(effect, Effect::Log(line) if line.starts_with(&start))
            });
            let is_new =
                stop(&is).is_some() && (stop(&is) != stop(&was) || open(&was)) && !open(&is);
            // Whoever takes a goal over at a gate knows that it is there.
            let expected = is_new && !matches!(event, Event::Adopt { .. });
            assert_eq!(told, expected, "{}", goal.id());
            if open(&is) {
                assert!(!goal.has_errand(), "an errand while conditions are asked");
                assert!(decision.queue.outlook(config).busy > 0, "nobody asks them");
            }
            if is["status"] != "gate" {
                assert!(is["conditions"].is_null(), "a stale record");
            }
            if told && let Some(why) = is["conditions"]["why"].as_str() {
                for &start in SHUT {
                    if why.starts_with(start) {
                        *self.seen.entry(start.into()).or_default() += 1;
                    }
                }
            }
        }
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

    /// 16. A goal passes a gate without a stop only if that is one for questions, its worker has said that there are none,
    ///     and no person wants to decide at every gate. It leaves no approval behind.
    fn check_passed(&mut self, event: &Event, before: &Goal, goal: &Goal) {
        let request = (goal.id().to_string(), before.get("token").clone());
        match event {
            Event::Observed {
                goal: id, facts, ..
            }
            | Event::Accept {
                goal: id, facts, ..
            } if id == goal.id() => {
                if let Some(asks) = facts.asks {
                    self.asks.insert(request.clone(), asks);
                }
            }
            Event::CheckAnswered { goal: id, .. } if id == goal.id() => {}
            _ => return,
        }
        let is_done = matches!(goal.status(), Status::Done { .. });
        // A goal can also go back to its gate.
        let passed = (goal.step_idx() + usize::from(is_done)).saturating_sub(before.step_idx());
        if passed < 2 {
            return;
        }
        assert_eq!(passed, 2, "more than one gate at once");
        let gate = before.next_question().expect("a gate for questions");
        assert!(!before.asks_person(), "a person wants to decide");
        assert_eq!(self.asks.get(&request), Some(&Asks::Nothing));
        assert_eq!(before.get("approvals"), goal.get("approvals"));
        let arrival = &goal.get("reached")[gate.name()];
        assert_eq!(arrival["commit"], "c0ffee", "the gate counts as reached");
        self.saw("NOTHING IS OPEN");
    }

    /// 2. A goal is done only after its conditions and checks, an approval of its last gate, or `finish`.
    fn check_done(&mut self, event: &Event, before: Option<&Goal>, goal: &Goal) {
        let done = |g: &Goal| matches!(g.status(), Status::Done { .. });
        if !done(goal) || before.is_some_and(done) {
            return;
        }
        *self.seen.entry("DONE".into()).or_default() += 1;
        let before = before.expect("a goal does not begin as done");
        // The worker can have said that nothing is open at the last gate.
        let passes = before.next_question().is_some() && goal.step_idx() == before.step_idx() + 1;
        let last = before.step_idx() + usize::from(passes) + 1 == before.step_count();
        let checks = before.duty().checks.as_array().unwrap().len();
        match event {
            Event::Finish { .. } => {}
            Event::Approve { .. } | Event::ConditionsAnswered { .. } | Event::Followed { .. } => {
                assert!(last && before.is_gate());
            }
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

    /// 1. No goal gets a resource that has no place left. If a person lowers the number, or lets parked goals hold
    ///    something again, those who hold it stay. But none of them begins to work while others use all places.
    /// 6. A goal that waits holds all that it needs, or nothing. So goals that wait do not wait for each other.
    fn check_resources(&mut self, before: &Queue, after: &Queue, config: &Config) {
        for goal in after.goals() {
            let holds = goal.holds(config.park_holds);
            for name in &holds {
                let (had, have) = (holders(before, name, config), holders(after, name, config));
                let (new, fit) = (
                    !had.contains(&goal.id()),
                    have.len() <= places(config, name),
                );
                assert!(fit || !new, "{name} has no place for {}", goal.id());
                if have.len() > 1 {
                    let what = if fit { "SIDE BY SIDE" } else { "TOO MANY" };
                    *self.seen.entry(what.into()).or_default() += 1;
                }
            }
            let launches = before.goal(goal.id()).map(Goal::status) != Some(Status::Launching);
            if launches && goal.status() == Status::Launching {
                let in_use = is_in_use(after, goal, config);
                assert!(!in_use, "{} works with what is in use", goal.id());
            }
            let waits = matches!(goal.status(), Status::Waiting { .. });
            if waits && goal.running_check().is_none() && !holds.is_empty() {
                assert!(goal.needs().iter().all(|name| holds.contains(name)));
            }
        }
    }
}

fn strings(list: &Value) -> Vec<String> {
    let list = list.as_array().into_iter().flatten();
    list.map(|text| text.as_str().unwrap().to_string())
        .collect()
}

/// Is a dependency met? Written once more, and not taken from the kernel
fn is_there(queue: &Queue, dep: &str) -> bool {
    let (id, step) = dep.split_once('@').unwrap_or((dep, ""));
    let goal = queue.goal(id).expect("an unknown goal");
    let steps = goal.get("steps").as_array().into_iter().flatten();
    let at = steps.clone().position(|s| s["name"] == step);
    let has_come = at.is_some_and(|at| at as u64 <= goal.get("step").as_u64().unwrap_or(0));
    *goal.get("status") == "done" || *goal.get("status") != "pending" && has_come
}

fn waits_for_itself(queue: &Queue, goal: &Goal) -> bool {
    let next = |id: &str| {
        let after = queue
            .goal(id)
            .map_or(Vec::new(), |g| strings(g.get("after")));
        let ids = after.iter().map(|dep| dep.split('@').next().unwrap());
        ids.map(String::from).collect::<Vec<_>>()
    };
    let (mut left, mut seen) = (next(goal.id()), HashSet::new());
    while let Some(id) = left.pop() {
        if seen.insert(id.clone()) {
            left.extend(next(&id));
        }
    }
    seen.contains(goal.id())
}

fn state(goal: &Value) -> String {
    let state = goal["conditions"]["state"].as_str();
    state.unwrap_or_default().into()
}

fn approvals(goal: &Value) -> &[Value] {
    goal["approvals"].as_array().map_or(&[], Vec::as_slice)
}

/// 12. What has opened without a person stays on record, whatever happens to the goal.
fn check_openings(before: &Queue, after: &Queue) {
    let all = |queue: &Queue| -> Vec<Value> {
        let openings = queue.openings().unwrap();
        let about = |o: &Opening| json!([o.goal, o.record["gate"], o.at(), o.record["commit"]]);
        openings.iter().map(about).collect()
    };
    let mut now = all(after);
    for opening in all(before) {
        let kept = now.iter().position(|o| *o == opening);
        now.swap_remove(kept.unwrap_or_else(|| panic!("forgotten: {opening}")));
    }
}

/// The issues that were taken, each with one of its goals
fn taken(queue: &Queue) -> Vec<(String, String)> {
    let all = queue.taken().unwrap();
    let pairs = all.iter().flat_map(|taken| {
        let goals = taken.goals.iter();
        goals.map(|by| (taken.item.to_string(), by.goal.to_string()))
    });
    pairs.collect()
}

/// 8. Each request is in the record of usage once, and what has been stored stays.
fn check_usage(before: Option<&Goal>, goal: &Goal) {
    let usage = goal.usage(&Default::default());
    assert_eq!(usage.complete, goal.get("adopted").is_null());
    let mut expected = before.map(Goal::asked).unwrap_or_default();
    let token = goal.text("token");
    if token != before.and_then(|b| b.text("token")) {
        expected.push(usage::Asked {
            token: token.expect("a token goes away").into(),
            dir: goal.asked().last().map_or(String::new(), |a| a.dir.clone()),
            counted: false,
        });
    }
    let tokens = |asked: &[usage::Asked]| -> Vec<String> {
        asked.iter().map(|asked| asked.token.clone()).collect()
    };
    let asked = goal.asked();
    assert_eq!(tokens(&asked), tokens(&expected));
    let lost = |(old, new): (&usage::Asked, &usage::Asked)| old.counted && !new.counted;
    assert!(!expected.iter().zip(&asked).any(lost));
}

/// 13. Cleaning up without a person takes nothing from a goal that is not over, and leaves the others as they are.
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
