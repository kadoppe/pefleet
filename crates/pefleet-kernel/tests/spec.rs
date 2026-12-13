//! Runs the rule data in `spec/`. `spec/README.md` describes the format.

use pefleet_kernel::json::same;
use pefleet_kernel::*;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

const SPEC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    name: String,
    #[serde(default)]
    config: Config,
    now: i64,
    queue: Value,
    event: Value,
    #[serde(flatten)]
    expected: Expected,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Expected {
    change: BTreeMap<String, Change>,
    added: Vec<Value>,
    removed: Vec<String>,
    #[serde(rename = "do")]
    effects: Vec<Value>,
    refuse: Option<Value>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Change {
    set: Map<String, Value>,
    unset: Vec<String>,
}

/// `states.json`: one goal per state, and what an event does to it
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct States {
    now: i64,
    goals: BTreeMap<String, Value>,
    cases: Vec<StateCase>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StateCase {
    event: Value,
    states: Vec<String>,
    #[serde(flatten)]
    expected: Expected,
}

#[test]
fn rule_data() {
    let mut wrong = Vec::new();
    let mut covered = BTreeSet::new();
    let mut count = 0;
    let mut files: Vec<_> = std::fs::read_dir(SPEC)
        .expect("there is a directory spec")
        .map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    for file in files {
        let name = file.file_name().unwrap().to_str().unwrap().to_string();
        let text = std::fs::read_to_string(&file).unwrap();
        let cases = if name == "states.json" {
            let states: States = serde_json::from_str(&text).expect(&name);
            expand(states)
        } else {
            serde_json::from_str(&text).expect(&name)
        };
        assert!(!cases.is_empty(), "{name} is empty");
        for case in cases {
            count += 1;
            covered.extend(state_of(&case));
            if let Err(why) = run(&case) {
                wrong.push(format!("{name}: {}\n{why}", case.name));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {count} cases:\n\n{}",
        wrong.len(),
        wrong.join("\n\n")
    );
    check_coverage(&covered);
}

fn expand(states: States) -> Vec<Case> {
    let mut cases = Vec::new();
    for case in states.cases {
        for state in &case.states {
            let goal = states
                .goals
                .get(state)
                .unwrap_or_else(|| panic!("no goal is {state}"));
            let mut event = case.event.clone();
            event["goal"] = "a".into();
            cases.push(Case {
                name: format!("{} of a goal that is {state}", event["type"]),
                config: Config::default(),
                now: states.now,
                queue: json!({"goals": [goal]}),
                event,
                expected: case.expected.clone(),
            });
        }
    }
    cases
}

fn run(case: &Case) -> Result<(), String> {
    let queue = Queue::from_json(case.queue.clone())?;
    let mut event = case.event.clone();
    // An event without a stamp is about the present. null stands for a missing one.
    let kind = event["type"].as_str().unwrap_or_default();
    let unstamped = [
        "start", "learned", "reject", "continue", "finish", "reset", "add", "adopt", "clean",
        "cleaned",
    ];
    if event.get("seen").is_none() && !unstamped.contains(&kind) {
        // There is none for an unknown goal, which some events can still be about.
        if let Some(stamp) = queue.stamp(event["goal"].as_str().unwrap()) {
            event["seen"] = serde_json::to_value(stamp).unwrap();
        }
    }
    let event: Event =
        serde_json::from_value(event).map_err(|e| format!("cannot read the event: {e}"))?;
    let expected = &case.expected;
    let decision = match (
        decide(&queue, &event, &case.config, case.now),
        &expected.refuse,
    ) {
        (Ok(decision), None) => decision,
        (Err(refusal), Some(refuse)) => {
            let actual = refusal_json(&refusal, refuse);
            return match same(&actual, refuse) {
                true => Ok(()),
                false => Err(format!("expected: {refuse}\nactual:   {actual}")),
            };
        }
        (Ok(decision), Some(refuse)) => {
            return Err(format!(
                "expected: {refuse}\nactual:   {:?}",
                decision.effects
            ));
        }
        (Err(refusal), None) => return Err(format!("refused: {refusal:?}")),
    };

    let mut after = case.queue.clone();
    let goals = after["goals"].as_array_mut().unwrap();
    goals.retain(|g| !expected.removed.iter().any(|id| g["id"] == **id));
    for (id, change) in &expected.change {
        let goal = goals
            .iter_mut()
            .find(|g| g["id"] == **id)
            .ok_or(format!("there is no goal {id}"))?;
        let goal = goal.as_object_mut().unwrap();
        for key in &change.unset {
            goal.shift_remove(key)
                .ok_or(format!("{key} is not there anyway"))?;
        }
        goal.extend(change.set.clone());
    }
    goals.extend(expected.added.iter().cloned());
    let actual = decision.queue.to_json();
    if !same(&actual, &after) {
        return Err(format!("expected: {after}\nactual:   {actual}"));
    }
    let effects = serde_json::to_value(&decision.effects).unwrap();
    let wanted = Value::from(expected.effects.clone());
    if !same(&effects, &wanted) {
        return Err(format!("expected: {wanted}\nactual:   {effects}"));
    }
    Ok(())
}

/// The text is compared where the case gives one. It has to, unless the kind says everything.
fn refusal_json(refusal: &Refusal, expected: &Value) -> Value {
    let mut actual = match refusal.kind {
        Kind::No | Kind::Problems => json!({"kind": "no", "text": refusal.text}),
        Kind::Wait => json!({"kind": "wait", "text": refusal.text}),
        Kind::Stale => json!({"kind": "stale"}),
        Kind::Need(Need::Check(i)) => json!({"kind": "need", "fact": {"check": i}}),
        Kind::Need(need) => json!({"kind": "need", "fact": format!("{need:?}").to_lowercase()}),
    };
    if refusal.kind == Kind::Stale && expected.get("text").is_some() {
        actual["text"] = refusal.text.clone().into();
    }
    actual
}

const STATES: [&str; 9] = [
    "pending",
    "waiting",
    "launching",
    "running",
    "gate",
    "gate+errand",
    "park",
    "done",
    "done+errand",
];
/// The events that are about one goal in the queue
const EVENTS: [&str; 19] = [
    "learned",
    "launched",
    "launch_failed",
    "delivered",
    "not_delivered",
    "recovered",
    "observed",
    "check_answered",
    "look",
    "watch_answered",
    "approve",
    "reject",
    "continue",
    "accept",
    "finish",
    "reset",
    "remove",
    "clean",
    "cleaned",
];

/// The event of a case, and the state of its goal
fn state_of(case: &Case) -> Option<(String, String)> {
    let queue = Queue::from_json(case.queue.clone()).ok()?;
    let goal = queue.goal(case.event["goal"].as_str()?)?;
    let status = goal.get("status").as_str()?;
    let errand = if goal.has_errand() { "+errand" } else { "" };
    Some((
        case.event["type"].as_str()?.into(),
        format!("{status}{errand}"),
    ))
}

fn check_coverage(covered: &BTreeSet<(String, String)>) {
    let mut missing = Vec::new();
    for event in EVENTS {
        for state in STATES {
            if !covered.contains(&(event.into(), state.into())) {
                missing.push(format!("{event} of {state}"));
            }
        }
    }
    assert!(missing.is_empty(), "no case for: {}", missing.join(", "));
}
