//! `history.jsonl`: what gets into it, and what can be read from one with holes

use crate::common;

use std::collections::BTreeMap;
use std::fs;
use std::num::NonZeroUsize;

use common::{Stage, Temp, read, run, write};
use pefleet::history;
use pefleet_kernel::past::{Hole, Past, Run, Stay};
use pefleet_kernel::times::State;
use serde_json::{Value, json};

/// A line about goal `a`, whose steps are `one` and the gate `look`. `was` is where it was, and since when
fn line(at: i64, event: &str, was: Option<(&str, i64)>, step: &str, state: Option<&str>) -> Value {
    let gate = step == "look";
    json!({"at": at, "event": event, "goal": "a", "was": was.map(|was| was.0), "since": was.map(|was| was.1), "step": step, "index": usize::from(gate), "of": 2, "gate": gate, "resources": ["db"], "state": state})
}

fn stay(step: &str, state: State, from: i64, to: Option<i64>) -> Stay {
    let gate = step == "look";
    Stay {
        goal: "a".into(),
        theme: None,
        step: step.into(),
        index: usize::from(gate),
        of: 2,
        gate,
        quick_decision: false,
        resources: vec!["db".into()],
        state,
        from,
        to,
        turns: match state {
            State::Gate => vec![(from, None)],
            _ => Vec::new(),
        },
    }
}

fn past(lines: &[Value], start: i64) -> Past {
    let home = Temp::new();
    history::append(&home, lines).unwrap();
    history::since(&home, start).unwrap()
}

#[test]
fn a_home_that_is_gone_is_not_created_again() {
    let dir = Temp::new();
    let home = dir.join("home");
    assert!(history::append(&home, &[json!({"at": 1})]).is_err());
    assert!(!home.exists());
}

#[test]
fn a_line_ends_what_the_one_before_began() {
    let lines = [
        line(100, "launch", None, "one", Some("starting")),
        line(
            105,
            "start",
            Some(("one/starting", 100)),
            "one",
            Some("working"),
        ),
        line(
            300,
            "arrive",
            Some(("one/working", 105)),
            "look",
            Some("gate"),
        ),
        line(400, "done", Some(("look/gate", 300)), "look", None),
        line(500, "remove", None, "look", None),
    ];
    let all = past(&lines, 0);
    let expected = [
        stay("one", State::Starting, 100, Some(105)),
        stay("one", State::Working, 105, Some(300)),
        stay("look", State::Gate, 300, Some(400)),
    ];
    assert_eq!((all.since, &all.stays[..]), (Some(100), &expected[..]));
    // What began before the time that is asked for is there as a whole, also if it has not ended.
    assert_eq!(past(&lines, 299).stays, expected[1..]);
    assert_eq!(past(&lines, 300).stays, expected[2..]);
    let open = [stay("one", State::Working, 105, None)];
    assert_eq!(past(&lines[..2], 9000).stays, open);
}

#[test]
fn a_hole_stays_a_hole() {
    // An older pefleet took the goal to the gate, so nobody knows when the work ended.
    let found = past(
        &[
            line(100, "start", None, "one", Some("working")),
            line(
                400,
                "reject",
                Some(("look/gate", 300)),
                "one",
                Some("waiting"),
            ),
            line(
                500,
                "launch",
                Some(("one/waiting", 400)),
                "one",
                Some("starting"),
            ),
        ],
        0,
    );
    let expected = [
        stay("one", State::Waiting, 400, Some(500)),
        stay("one", State::Starting, 500, None),
    ];
    assert_eq!(found.stays, expected);
}

#[test]
fn a_hole_shows_also_if_the_goal_came_back() {
    // An older pefleet took the goal away from the gate and back.
    let lines = [
        line(100, "arrive", None, "look", Some("gate")),
        line(900, "done", Some(("look/gate", 800)), "look", None),
    ];
    assert_eq!(past(&lines, 0).stays, []);
}

#[test]
fn a_move_in_the_same_second_that_does_not_fit_leaves_a_hole() {
    let lines = [
        line(100, "start", None, "one", Some("working")),
        line(900, "done", Some(("look/gate", 100)), "look", None),
    ];
    let found = past(&lines, 0);
    assert_eq!(found.stays, []);
    let hole = Hole {
        goal: "a".into(),
        from: 100,
        to: 900,
    };
    assert_eq!(found.holes, [hole]);
}

#[test]
fn nothing_ends_before_it_began_if_the_clock_was_set_back() {
    let lines = [
        line(100, "start", None, "one", Some("working")),
        line(50, "done", Some(("one/working", 100)), "one", None),
    ];
    let found = past(&lines, 0);
    assert_eq!(found.since, Some(50));
    assert_eq!(found.stays, [stay("one", State::Working, 100, Some(100))]);
}

#[test]
fn a_fix_ends_nothing() {
    let lines = [
        line(100, "start", None, "one", Some("working")),
        line(
            200,
            "fix",
            Some(("one/working", 100)),
            "one",
            Some("working"),
        ),
        line(300, "done", Some(("one/working", 100)), "one", None),
    ];
    let whole = [stay("one", State::Working, 100, Some(300))];
    assert_eq!(past(&lines, 0).stays, whole);
}

#[test]
fn what_cannot_be_read_costs_only_its_own_line() {
    let home = Temp::new();
    assert_eq!(history::since(&home, 0), Ok(Past::default()));
    let first = line(100, "start", None, "one", Some("working"));
    let last = line(200, "done", Some(("one/working", 100)), "one", None);
    // A later version, and a write that has failed halfway
    let new = r#"{"at": 150, "event": "moon", "phase": 3}"#;
    write(
        &history::path(&home),
        &format!("{first}\n{new}\n{{\"at\":160,\"ev"),
    );
    history::append(&home, std::slice::from_ref(&last)).unwrap();
    let text = read(&history::path(&home));
    assert!(text.ends_with(&format!("\"ev\n{last}\n")), "{text}");
    let found = history::since(&home, 0).unwrap().stays;
    assert_eq!(found, [stay("one", State::Working, 100, Some(200))]);
}

#[test]
fn a_daemon_says_how_many_places_there_are() {
    let places = BTreeMap::from([("db".to_string(), NonZeroUsize::new(2).unwrap())]);
    let lines = [
        json!({"at": 1, "event": "run", "pid": 1, "limit": 2}),
        history::run(2, 2, "0.7.0", 2, &places, false),
    ];
    let found = past(&lines, 0).runs.into_iter().map(|run| run.places);
    assert_eq!(found.collect::<Vec<_>>(), [None, Some(places)]);
}

#[test]
fn a_daemon_that_was_killed_ran_until_a_goal_last_went_on_by_itself() {
    let found = past(
        &[
            history::run(100, 1, "0.7.0", 2, &BTreeMap::new(), false),
            history::stop(200, 1),
            history::run(300, 2, "0.7.0", 3, &BTreeMap::new(), false),
            line(350, "launch", None, "one", Some("starting")),
            // A person
            line(450, "done", Some(("one/starting", 350)), "one", None),
            history::run(500, 3, "0.7.0", 6, &BTreeMap::new(), false),
            history::stop(600, 2),
        ],
        150,
    );
    let run = |pid, limit, from, to| Run {
        pid,
        version: Some("0.7.0".into()),
        limit,
        places: Some(BTreeMap::new()),
        from,
        to,
    };
    let expected = [
        run(1, 2, 100, Some(200)),
        run(2, 3, 300, Some(350)),
        run(3, 6, 500, None),
    ];
    assert_eq!(found.runs, expected);
}

// --- What pefleet writes -----------------------------------------------------------

fn pefleet(stage: &Stage, words: &[&str]) -> String {
    let found = run(stage, "herdr", words, "");
    assert_eq!(found.code, Some(0), "{words:?}: {}{}", found.out, found.err);
    found.err
}

/// A queue with a goal that goes from one step to a gate
fn with_goal() -> Stage {
    let stage = Stage::new();
    let settings = "PEFLEET_WORKTREE=0\nPEFLEET_VERIFY_SECS=1\nPEFLEET_IDLE_GRACE_SECS=0\nPEFLEET_WAIT_HUMAN=0\nPEFLEET_TICK_SECS=1\nPEFLEET_PLACES=db=1\n";
    write(&stage.home().join("pefleet.conf"), settings);
    let steps = json!([{"name": "one", "prompt": "ONE", "resources": ["db"]}, {"name": "look", "type": "gate"}]);
    let file = stage.dir.join("steps.json");
    write(&file, &steps.to_string());
    pefleet(&stage, &["init"]);
    let file = file.to_str().unwrap();
    pefleet(&stage, &["add", "a", "do it", "--steps-file", file]);
    stage
}

#[test]
fn every_move_and_every_daemon_gets_a_line() {
    let stage = with_goal();
    let path = history::path(&stage.home());
    assert!(!path.exists(), "a goal that has not started has no history");
    pefleet(&stage, &["run"]);
    pefleet(&stage, &["approve", "a"]);
    pefleet(&stage, &["rm", "a"]);
    let text = read(&path);
    let lines = text
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap());
    let lines: Vec<Value> = lines.collect();
    let short = |line: &Value| format!("{} {} {}", line["event"], line["was"], line["state"]);
    let expected = [
        "\"run\" null null",
        "\"launch\" null \"starting\"",
        "\"start\" \"one/starting\" \"working\"",
        "\"arrive\" \"one/working\" \"gate\"",
        "\"stop\" null null",
        "\"done\" \"look/gate\" null",
        "\"remove\" null null",
    ];
    let found: Vec<String> = lines.iter().map(short).collect();
    assert_eq!(found, expected, "{text}");
    assert_eq!(lines[0]["limit"], 2);
    assert_eq!(lines[0]["places"], json!({"db": 1}));
    let at = &lines[2]["at"];
    let since = &lines[1]["at"];
    let start = format!(
        r#"{{"at":{at},"event":"start","goal":"a","was":"one/starting","since":{since},"step":"one","index":0,"of":2,"gate":false,"resources":["db"],"state":"working","commit":null,"ready":0}}"#
    );
    assert_eq!(text.lines().nth(2), Some(&start[..]));
}

#[test]
fn a_history_that_cannot_be_written_stops_nothing_and_is_told_once() {
    let stage = with_goal();
    fs::create_dir(history::path(&stage.home())).unwrap();
    let said = pefleet(&stage, &["run"]);
    let queue: Value = serde_json::from_str(&read(&stage.queue())).unwrap();
    assert_eq!(queue["goals"][0]["status"], "gate", "{said}");
    let warning = "WARN cannot write ";
    let log = read(&stage.home().join("pefleet.log"));
    assert_eq!(log.matches(warning).count(), 1, "{log}");
}
