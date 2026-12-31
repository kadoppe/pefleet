//! The same goals in each view: what `state`, `wait`, `list` and `inbox` make of the kernel's one answer to what only a
//! person can do. `spec/views.json` has the answer itself.

use crate::common;

use common::{Stage, put, run};
use serde_json::{Value, json};

/// A goal and what the views say of it
struct Row {
    id: &'static str,
    goal: Value,
    /// `why` of `needs_person`
    state: Option<&'static str>,
    /// The event and the text of the first call of `wait`
    wait: Option<(&'static str, &'static str)>,
    /// Some words of its line in `list`
    note: &'static str,
    /// Is it among the quick decisions in `list`?
    quick: bool,
    /// Does `inbox` show it?
    inbox: bool,
}

const ASKS: &str = "the agent is waiting for an approval or an answer";
const GATE: &str = "waiting for a quick decision at 2/2 look";
const GATE_AFTER: &str = "the agent is waiting for an approval or an answer. After its errand, the goal still waits for a person at 2/2 look";

fn rows(workdir: &str) -> Vec<Row> {
    let gate = |more: Value| {
        let mut goal = json!({"status": "gate", "gate_since": 3});
        goal.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        goal
    };
    let repair = json!({"key": "k", "watcher": "ci", "text": "fix", "at": 4, "sent_at": 5});
    let card = json!({"kind": "card", "key": "k", "watcher": "pefleet", "text": "write", "at": 4, "sent_at": 5});
    let question = json!({"kind": "question", "key": "k", "watcher": "pefleet", "text": "why?", "at": 4, "sent_at": 5});
    let check = json!({"phase": "running", "index": 0, "name": "c/a", "since": 1, "token": "t1", "run": "r1",
        "started_at": 1, "stuck": true, "cancelled": true});
    let running = json!({"phase": "running", "index": 0, "name": "c/a", "since": 1, "token": "t1", "run": "r2",
        "started_at": 1});
    let note = json!({"ci": {"note": "look"}});
    let row = |id, goal, state, wait, note, quick, inbox| Row {
        id,
        goal,
        state,
        wait,
        note,
        quick,
        inbox,
    };
    let (yes, no) = (true, false);
    vec![
        row(
            "at-gate",
            gate(json!({})),
            Some("gate"),
            Some(("gate", GATE)),
            "waiting for a quick decision for ",
            yes,
            yes,
        ),
        row(
            "conditions",
            gate(json!({"conditions": {"gate": "look", "since": 3, "state": "due"}})),
            None,
            None,
            "asking its conditions",
            no,
            no,
        ),
        row(
            "repairs",
            gate(json!({"errand": repair})),
            None,
            Some(("gate", GATE)),
            "; working on an errand from ci: fix",
            no,
            no,
        ),
        row(
            "writes-card",
            gate(json!({"errand": card})),
            None,
            Some(("gate", GATE)),
            "; its worker writes the card",
            no,
            yes,
        ),
        row(
            "answers",
            gate(json!({"errand": question})),
            None,
            Some(("gate", GATE)),
            "; its worker answers a question",
            no,
            yes,
        ),
        row(
            "repair-asks",
            gate(json!({"errand": repair, "dialog_since": 6})),
            Some("dialog"),
            Some(("dialog", GATE_AFTER)),
            "; at a dialog for ",
            no,
            yes,
        ),
        row(
            "card-asks",
            gate(json!({"errand": card, "dialog_since": 6})),
            Some("dialog"),
            Some(("dialog", GATE_AFTER)),
            "; at a dialog for ",
            no,
            yes,
        ),
        row(
            "parked",
            json!({"status": "park", "step": 0, "park_reason": "why", "parked_at": 3}),
            Some("park"),
            Some(("park", "why")),
            "why",
            no,
            yes,
        ),
        row(
            "ready",
            json!({"status": "park", "step": 0, "park_reason": "why", "parked_at": 3, "done_ready_at": 4}),
            Some("ready"),
            Some(("park", "why")),
            "meets its completion conditions (check, then accept or done). Parked because: why",
            no,
            yes,
        ),
        row(
            "asks",
            json!({"status": "running", "step": 0, "started_at": 3, "dialog_since": 6}),
            Some("dialog"),
            Some(("dialog", ASKS)),
            "at a dialog for ",
            no,
            yes,
        ),
        row(
            "done-asks",
            json!({"status": "done", "step": 1, "workdir": workdir, "done_at": 3, "errand": repair, "dialog_since": 6}),
            Some("dialog"),
            Some(("dialog", ASKS)),
            "; at a dialog for ",
            no,
            yes,
        ),
        row(
            "watched",
            json!({"status": "done", "step": 1, "workdir": workdir, "done_at": 3, "watching": note}),
            Some("watch"),
            None,
            "ci: look",
            no,
            yes,
        ),
        row(
            "watched-repairs",
            json!({"status": "done", "step": 1, "workdir": workdir, "done_at": 3, "watching": note, "errand": repair}),
            None,
            None,
            "ci: look",
            no,
            no,
        ),
        row(
            "accepting",
            json!({"status": "park", "step": 0, "park_reason": "why", "parked_at": 3, "done_ready_at": 4, "token": "t1",
                "check_run": running}),
            Some("ready"),
            Some(("park", "why")),
            "meets its completion conditions",
            no,
            yes,
        ),
        row(
            "conditions-stuck",
            gate(
                json!({"conditions": {"gate": "look", "since": 3, "state": "due"}, "check_run": check}),
            ),
            Some("check"),
            None,
            "asking its conditions",
            no,
            yes,
        ),
        row(
            "stuck",
            json!({"status": "done", "step": 1, "done_at": 3, "check_run": check}),
            Some("check"),
            None,
            "-           -",
            no,
            yes,
        ),
    ]
}

#[test]
fn each_view_words_the_answer_of_the_kernel() {
    let stage = Stage::new();
    let workdir = stage.dir.join("w");
    std::fs::create_dir(&workdir).unwrap();
    let rows = rows(&workdir.display().to_string());
    let goals = rows.iter().map(|row| {
        let mut goal = json!({"id": row.id, "prompt": "x", "step": 1, "started_at": 5, "steps": [
            {"name": "impl", "prompt": "x"},
            {"name": "look", "type": "gate", "watch": ["ci"], "quick_decision": true, "note": "read it"}]});
        let more = row.goal.as_object().unwrap().clone();
        goal.as_object_mut().unwrap().extend(more);
        goal
    });
    put(&stage, &goals.collect());
    let say = |words: &[&str]| {
        let outcome = run(&stage, "herdr", words, "");
        assert_eq!(outcome.code, Some(0), "{words:?}: {}", outcome.err);
        outcome
    };
    let state: Value = serde_json::from_str(&say(&["state"]).out.replace(":NOW", ":0")).unwrap();
    let told = say(&["wait", "--json", "--timeout-min", "0"]).out;
    let told: Vec<Value> = told
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let (list, inbox) = (say(&["list"]), say(&["inbox"]).out);
    for (i, row) in rows.iter().enumerate() {
        let id = row.id;
        let needs = &state["goals"][i]["needs_person"];
        assert_eq!(needs["why"], json!(row.state), "{id}");
        // What waits behind the dialog is not in here.
        let is_gate = row.state == Some("gate");
        assert_eq!(needs["gate"] == "look", is_gate, "{id}");
        assert_eq!(needs["quick_decision"] == true, is_gate, "{id}");

        let text = needs["text"].as_str().unwrap_or_default();
        assert_eq!(text.contains("read it"), is_gate, "{id}: {text}");
        let commands = state["goals"][i]["commands"].as_array().unwrap().iter();
        let commands: Vec<&str> = commands
            .map(|command| command.as_str().unwrap().rsplit(' ').nth(1).unwrap())
            .collect();
        let expected: &[&str] = match id {
            "at-gate" => &["approve"],
            "parked" => &["continue"],
            "ready" => &["accept", "continue"],
            _ => &[],
        };
        assert_eq!(commands, expected, "{id}");

        let events = told.iter().filter(|event| event["goal"] == id);
        let events: Vec<_> = events
            .map(|event| {
                (
                    event["event"].as_str().unwrap(),
                    event["text"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(events, Vec::from_iter(row.wait), "{id}");

        let begins = format!("{id} ");
        let line = list
            .out
            .lines()
            .find(|line| line.starts_with(&begins))
            .unwrap();
        assert!(line.contains(row.note), "{id}: {line}");
        // Without a purpose the heading is just the ID. Never show the prompt.
        let shown = inbox.lines().any(|line| line == id);
        assert_eq!(shown, row.inbox, "{id} in\n{inbox}");
    }
    let quick = rows.iter().filter(|row| row.quick).map(|row| row.id);
    let quick: Vec<&str> = quick.collect();
    let line = format!("1 goal waits for a quick decision: {}", quick[0]);
    assert!(quick.len() == 1 && list.err.contains(&line), "{}", list.err);
}
