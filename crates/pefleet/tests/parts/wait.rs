//! What `wait` says besides the events. `tests/run.sh` has which events it tells, and when.

use crate::common;

use common::{Outcome, Stage, put, run};
use serde_json::{Value, json};

const FIRST: &str = "This was the first call, so it shows what waits already. From now on, wait ends only when something new happens.\n";

fn wait(stage: &Stage, more: &[&str]) -> Outcome {
    let words = [&["wait", "--timeout-min", "0"], more].concat();
    let outcome = run(stage, "herdr", &words, "");
    assert_eq!(outcome.code, Some(0), "{}", outcome.err);
    outcome
}

#[test]
fn the_first_call_says_that_the_next_one_waits_for_news() {
    for more in [&[][..], &["--json"]] {
        let stage = Stage::new();
        put(
            &stage,
            &json!([{"id": "a", "prompt": "x", "status": "park", "park_reason": "why", "parked_at": 5}]),
        );
        let first = wait(&stage, more);
        assert_eq!(first.err, FIRST, "{more:?}");
        assert_eq!(first.out.lines().count(), 1, "{}", first.out);
        assert!(first.out.contains("park"), "{}", first.out);
        let second = wait(&stage, more);
        assert_eq!(second.err, "", "{more:?}");
        assert!(second.out.contains("timeout"), "{}", second.out);
    }
}

#[test]
fn a_first_call_that_shows_no_goals_says_nothing_about_it() {
    let stage = Stage::new();
    put(
        &stage,
        &json!([{"id": "a", "prompt": "x", "status": "pending"}]),
    );
    let first = wait(&stage, &[]);
    assert!(first.out.contains("timeout"), "{}", first.out);
    assert_eq!(first.err, "");
}

#[test]
fn a_gate_cannot_be_approved_before_its_errand_is_over() {
    let stage = Stage::new();
    let goal = |id: &str, more: Value| {
        let mut goal = json!({"id": id, "prompt": "x", "status": "gate", "step": 1, "gate_since": 3,
            "steps": [{"name": "impl", "prompt": "x"}, {"name": "look", "type": "gate", "watch": ["ci"]}],
            "errand": {"key": "k", "watcher": "ci", "text": "fix", "at": 3, "sent_at": 4}});
        let more = more.as_object().unwrap().clone();
        goal.as_object_mut().unwrap().extend(more);
        goal
    };
    put(
        &stage,
        &json!([
            goal("asks", json!({"dialog_since": 5})),
            goal("works", json!({}))
        ]),
    );
    let first = wait(&stage, &["--json"]);
    let asks = "the agent is waiting for an approval or an answer. After its errand, the goal still waits for a person at 2/2 look";
    let works = "waiting for a person at 2/2 look";
    let event = |event: &str, id: &str, at: i64, text: &str| json!({"event": event, "goal": id, "at": at, "text": text, "quick_decision": false});
    let expected = [
        event("dialog", "asks", 5, asks),
        event("gate", "works", 3, works),
    ];
    assert_eq!(first.out, format!("{}\n{}\n", expected[0], expected[1]));
}

#[test]
fn quick_decisions_come_before_reviews() {
    let stage = Stage::new();
    let goal = |id: &str, quick: bool| {
        json!({"id": id, "prompt": "x", "status": "gate", "step": 1, "gate_since": 3, "steps": [
            {"name": "work", "prompt": "x"}, {"name": "look", "type": "gate", "quick_decision": quick}]})
    };
    put(&stage, &json!([goal("long", false), goal("short", true)]));
    let first = wait(&stage, &["--json"]);
    let event = |id: &str, what: &str, quick: bool| {
        let text = format!("waiting for {what} at 2/2 look");
        json!({"event": "gate", "goal": id, "at": 3, "text": text, "quick_decision": quick})
    };
    let expected = [
        event("short", "a quick decision", true),
        event("long", "a person", false),
    ];
    assert_eq!(first.out, format!("{}\n{}\n", expected[0], expected[1]));
    let second = wait(&stage, &[]);
    let (_, goals) = second
        .out
        .split_once("for a person: short (gate for ")
        .unwrap();
    let (_, long) = goals
        .split_once(", quick decision), long (gate for ")
        .unwrap();
    assert!(!long.contains("quick"), "{long}");
}

#[test]
fn a_goal_at_a_dialog_waits_for_a_person() {
    let stage = Stage::new();
    put(
        &stage,
        &json!([
            {"id": "a", "prompt": "x", "status": "running", "started_at": 4, "dialog_since": 5},
            {"id": "b", "prompt": "x", "status": "done", "started_at": 4, "dialog_since": 5,
                "errand": {"key": "k", "watcher": "ci", "text": "fix", "at": 3, "sent_at": 4}}
        ]),
    );
    let first = wait(&stage, &["--json"]);
    let why = "the agent is waiting for an approval or an answer";
    let event = |id: &str| json!({"event": "dialog", "goal": id, "at": 5, "text": why, "quick_decision": false});
    assert_eq!(first.out, format!("{}\n{}\n", event("a"), event("b")));
    let second = wait(&stage, &[]);
    assert!(second.out.contains("a (dialog for "), "{}", second.out);
}
