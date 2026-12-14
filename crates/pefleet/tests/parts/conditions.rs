//! Gates that their conditions open: whole goals, with programs as conditions. What each answer means is in
//! `spec/conditions.json`.

use crate::common;

use std::path::PathBuf;
use std::process::Output;

use common::{Stage, executable, read, repository, run_git, script, write};
use serde_json::{Value, json};

/// A repository, with a queue beside it
struct Scene {
    stage: Stage,
    more: Vec<(&'static str, &'static str)>,
}

impl Scene {
    fn new(conditions: &[(&str, &str)]) -> Scene {
        let stage = Stage::new();
        repository(&stage.dir.join("repo"));
        let more = Vec::new();
        let scene = Scene { stage, more };
        scene.fine(&["init"]);
        for (name, text) in conditions {
            scene.extension(name, text);
        }
        scene
    }

    fn with(mut self, name: &'static str, value: &'static str) -> Scene {
        self.more.push((name, value));
        self
    }

    fn extension(&self, name: &str, text: &str) {
        let path = self.path_of(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        script(&path, &format!("#!/bin/bash\n{text}"));
    }

    fn path_of(&self, name: &str) -> PathBuf {
        self.stage.home().join("extensions").join(name)
    }

    fn call(&self, words: &[&str]) -> Output {
        let mut command = self.stage.command(executable(), "herdr");
        command
            .env("PEFLEET_VERIFY_SECS", "1")
            .env("PEFLEET_IDLE_GRACE_SECS", "0")
            // For conditions that call pefleet
            .env("PEFLEET_UNDER_TEST", executable())
            .envs(self.more.iter().copied())
            .current_dir(self.stage.dir.join("repo"));
        command.args(words).output().unwrap()
    }

    /// What a command prints, without its errors
    fn fine(&self, words: &[&str]) -> String {
        let output = self.call(words);
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{words:?}: {errors}");
        String::from_utf8(output.stdout).unwrap()
    }

    /// What a command that fails has to say about it
    fn refused(&self, words: &[&str]) -> String {
        let output = self.call(words);
        assert!(!output.status.success(), "{words:?}");
        String::from_utf8(output.stderr).unwrap()
    }

    fn steps(&self, steps: &Value) -> String {
        let file = self.stage.dir.join("steps.json");
        write(&file, &steps.to_string());
        file.to_str().unwrap().into()
    }

    /// Add the goal `a`, whose worker commits something, and bring it to its gate. The same round asks the conditions.
    fn arrive(&self, conditions: &Value) {
        self.stage.behave("pf-a", "commit:work.txt");
        let steps = self.steps(&steps(conditions));
        self.fine(&["add", "a", "do it", "--steps-file", &steps]);
        self.call(&["tick"]);
        self.call(&["tick"]);
    }

    fn goal(&self) -> Value {
        let queue: Value = serde_json::from_str(&read(&self.stage.queue())).unwrap();
        queue["goals"][0].clone()
    }

    /// The entries of the log of these kinds, without the time
    fn log(&self, kinds: &[&str]) -> Vec<String> {
        let log = read(&self.stage.home().join("pefleet.log"));
        let entries = log.lines().filter_map(|line| line.get(20..));
        let entries = entries.filter(|entry| kinds.iter().any(|kind| entry.starts_with(kind)));
        entries.map(String::from).collect()
    }

    fn notifications(&self) -> String {
        let calls = self.stage.calls("calls.log").into_iter();
        let calls = calls.filter(|call| call.starts_with("notification show"));
        calls.collect::<Vec<_>>().join("\n")
    }

    fn ran(&self) -> String {
        read(&self.stage.dir.join("ran"))
    }
}

fn steps(conditions: &Value) -> Value {
    json!([
        {"name": "one", "prompt": "ONE"},
        {"name": "look", "type": "gate", "approve_if": conditions},
        {"name": "two", "prompt": "TWO", "checks": ["who"]},
    ])
}

/// Says that it ran, in the directory of the test, which is above that of pefleet.
const NOTE: &str = "echo \"${0##*/}\" >> \"$PEFLEET_HOME/../ran\"\n";
const AGREES: &str = "exit 0";

#[test]
fn a_gate_opens_and_the_goal_goes_on_in_the_same_round() {
    let judged =
        "[ \"$(git rev-parse HEAD)\" = \"$PEFLEET_STEP_COMMIT\" ] || exit 1\necho '1 line'";
    let scene = Scene::new(&[("gate/small", judged), ("gate/mine/b", AGREES)]);
    scene.extension(
        "who",
        "echo \"by $PEFLEET_STEP_APPROVED_BY\" > \"$PEFLEET_HOME/../who\"",
    );
    scene.arrive(&json!(["gate/small", "gate/mine/b"]));

    let goal = scene.goal();
    let commit = goal["reached"]["look"]["commit"].as_str().unwrap();
    let opened = format!(
        "OPEN a: 2/3 look without a person at {} (gate/small: 1 line; gate/mine/b)",
        &commit[..7]
    );
    assert_eq!(scene.log(&["OPEN", "GATE"]), [opened]);
    assert_eq!(
        (&goal["status"], &goal["step"]),
        (&json!("running"), &json!(2))
    );
    assert_eq!(goal["conditions"], Value::Null);
    let approval = &goal["approvals"][0];
    assert_eq!(approval["source"], "gate/small, gate/mine/b");
    assert_eq!(approval["via"], "conditions");
    assert_eq!(approval["commit"], *commit);
    assert_eq!(approval["base"], goal["base_commit"]);
    assert_eq!(scene.notifications(), "", "nobody is needed");

    let shown = "look opened without a person (gate/small, gate/mine/b)";
    assert!(scene.fine(&["list"]).contains(shown));
    scene.call(&["tick"]);
    scene.call(&["tick"]);
    assert_eq!(scene.goal()["status"], "done");
    assert_eq!(read(&scene.stage.dir.join("who")), "by conditions\n");
    assert!(scene.fine(&["list"]).contains(shown));
}

#[test]
fn a_condition_that_does_not_agree_leaves_the_gate_to_a_person() {
    let no = format!("{NOTE}echo 'src/login.rs is protected'; echo more; exit 20");
    let last = format!("{NOTE}exit 0");
    let scene = Scene::new(&[("gate/a", &no), ("gate/b", &last), ("who", AGREES)]);
    scene.arrive(&json!(["gate/a", "gate/b"]));
    let reason = "(gate/a: src/login.rs is protected)";
    assert_eq!(
        scene.log(&["OPEN", "GATE"]),
        [format!("GATE a: waiting for a person at 2/3 look {reason}")]
    );
    let told = scene.notifications();
    assert_eq!(told.matches("waiting at a gate").count(), 1, "{told}");
    assert!(told.contains(reason), "{told}");
    assert!(scene.fine(&["list"]).contains(reason));
    let gate: Value = serde_json::from_str(&scene.fine(&["gates"])).unwrap();
    assert_eq!(gate["conditions"]["state"], "person");
    assert_eq!(gate["conditions"]["name"], "gate/a");
    assert_eq!(gate["ask_person"], false);

    // Nobody asks again.
    scene.call(&["tick"]);
    assert_eq!(scene.ran(), "a\n");
    scene.fine(&["approve", "a"]);
    let goal = scene.goal();
    assert_eq!(
        (&goal["status"], &goal["conditions"]),
        (&json!("waiting"), &Value::Null)
    );
    assert!(!scene.fine(&["list"]).contains("without a person"));
}

#[test]
fn whatever_goes_wrong_leads_to_a_person() {
    let touch = "touch new.txt";
    let commit = "git commit -q --allow-empty -m more";
    for (condition, reason) in [
        (
            "echo why >&2; exit 1",
            "gate/a: it is broken (exit code 1) [extensions/gate/a, output in extension-logs/a.gate.a.err]: why",
        ),
        ("echo fix it; exit 10", "gate/a: fix it"),
        ("exit 30", "gate/a: it does not say why"),
        (
            "sleep 30",
            "gate/a: it took longer than 1s (PEFLEET_EXTENSION_TIMEOUT_SECS)",
        ),
        (touch, "uncommitted changes: 1"),
        (
            commit,
            "its work has changed while the conditions were asked",
        ),
        (
            "git checkout -q --detach HEAD~1",
            "its work has changed while the conditions were asked",
        ),
        (
            "mv .git ../moved",
            "git does not say at which commit the work is",
        ),
    ] {
        // This setting is about what a worker has to do. It opens no gate.
        let scene = Scene::new(&[("gate/a", condition), ("who", AGREES)])
            .with("PEFLEET_EXTENSION_TIMEOUT_SECS", "1")
            .with("PEFLEET_REQUIRE_COMMIT", "0");
        scene.arrive(&json!(["gate/a"]));
        let expected = format!(
            "GATE a: waiting for a person at 2/3 look ({})",
            reason.trim_end()
        );
        assert_eq!(scene.log(&["OPEN", "GATE"]), [expected], "{condition}");
    }
}

#[test]
fn a_condition_that_is_missing_is_noticed_before_the_goal_starts_and_later() {
    let scene = Scene::new(&[("who", AGREES)]);
    let file = scene.steps(&steps(&json!(["gate/a"])));
    let why = scene.refused(&["add", "a", "do it", "--steps-file", &file]);
    assert!(why.contains("gate/a"), "{why}");

    scene.extension("gate/a", AGREES);
    scene.stage.behave("pf-a", "commit:work.txt");
    scene.fine(&["add", "a", "do it", "--steps-file", &file]);
    std::fs::remove_file(scene.path_of("gate/a")).unwrap();
    scene.call(&["tick"]);
    scene.call(&["tick"]);
    let expected = "GATE a: waiting for a person at 2/3 look (gate/a: there is no such extension)";
    assert_eq!(scene.log(&["OPEN", "GATE"]), [expected]);
}

/// A crash and a signal. The parent of a condition is the pefleet that runs it.
#[test]
fn a_pefleet_that_ends_while_it_asks_leaves_the_gate_to_a_person() {
    for signal in ["KILL", "TERM"] {
        let condition = format!("{NOTE}kill -{signal} $PPID; sleep 1; exit 0");
        let scene = Scene::new(&[("gate/a", &condition), ("who", AGREES)]);
        scene.arrive(&json!(["gate/a"]));
        if signal == "KILL" {
            assert_eq!(scene.goal()["conditions"]["state"], "asking");
            assert_eq!(scene.log(&["OPEN", "GATE"]), [""; 0]);
            assert_eq!(scene.notifications(), "");
            assert!(scene.fine(&["list"]).contains("asking its conditions"));
        } else {
            // It may take long until somebody starts pefleet again.
            assert_eq!(scene.goal()["conditions"]["state"], "person");
        }

        scene.fine(&["tick"]);
        let gates = scene.log(&["OPEN", "GATE"]);
        assert!(
            gates.len() == 1 && gates[0].contains("gate/a: there is no answer"),
            "{gates:?}"
        );
        assert_eq!(scene.ran(), "a\n", "nothing is asked twice");
    }
}

/// Another process acts on the goal while the condition runs: here, the condition itself.
#[test]
fn a_person_or_another_round_can_be_faster_than_the_answer() {
    let pefleet = "\"$PEFLEET_UNDER_TEST\"";
    let meanwhile = |command: &str| format!("{NOTE}{pefleet} {command} > /dev/null; exit 0");
    let wants = "GATE a: waiting for a person at 2/3 look (a person wants to decide)";
    for (command, status, log) in [
        ("ask-person a", "gate", vec![wants]),
        ("ask-person --all", "gate", vec![wants]),
        ("done a", "done", vec![]),
        ("approve a", "running", vec![]),
        // The other round leaves the question to this one.
        (
            "tick",
            "running",
            vec!["OPEN a: 2/3 look without a person at COMMIT (gate/a)"],
        ),
    ] {
        let scene = Scene::new(&[("gate/a", &meanwhile(command)), ("who", AGREES)]);
        scene.arrive(&json!(["gate/a"]));
        let goal = scene.goal();
        assert_eq!(goal["status"], status, "{command}");
        let commit = goal["reached"]["look"]["commit"].as_str().unwrap();
        let log: Vec<String> = log
            .iter()
            .map(|l| l.replace("COMMIT", &commit[..7]))
            .collect();
        assert_eq!(scene.log(&["OPEN", "GATE"]), log, "{command}");
        assert_eq!(scene.ran(), "a\n", "{command}");
        let late = scene.log(&["INFO a: changed by a person in the meantime"]);
        assert_eq!(late.len(), usize::from(command != "tick"), "{command}");
    }
}

#[test]
fn conditions_can_be_turned_off_for_a_goal_and_for_all() {
    let asked = format!("{NOTE}exit 0");
    let off = Scene::new(&[("gate/a", &asked), ("who", AGREES)]).with("PEFLEET_APPROVE_IF", "0");
    off.arrive(&json!(["gate/a"]));
    let expected = "GATE a: waiting for a person at 2/3 look (the settings turn conditions off)";
    assert_eq!(off.log(&["OPEN", "GATE"]), [expected]);

    let scene = Scene::new(&[("gate/a", &asked), ("who", AGREES)]);
    scene.stage.behave("pf-a", "commit:work.txt");
    let file = scene.steps(&steps(&json!(["gate/a"])));
    let add = ["add", "a", "do it", "--ask-person", "--steps-file", &file];
    let why = scene.refused(&[&add[..], &["--ask-person"]].concat());
    assert!(why.contains("option given twice: --ask-person"), "{why}");
    scene.fine(&add);
    assert_eq!(scene.goal()["ask_person"], true);
    scene.call(&["tick"]);
    scene.call(&["tick"]);
    let expected = "GATE a: waiting for a person at 2/3 look (a person wants to decide)";
    assert_eq!(scene.log(&["OPEN", "GATE"]), [expected]);
    assert_eq!(scene.ran(), "");

    run_git(&scene.stage.dir.join("repo"), &["branch", "old"]);
    let adopt = ["adopt", "b", "do it", "--branch", "old", "--at", "look"];
    scene.fine(
        &[
            &adopt[..],
            &["--ask-person", "--base", "main", "--steps-file", &file],
        ]
        .concat(),
    );
    let queue: Value = serde_json::from_str(&read(&scene.stage.queue())).unwrap();
    assert_eq!(queue["goals"][1]["ask_person"], true);
}

#[test]
fn ask_person_goes_on_after_a_goal_that_is_not_there() {
    let scene = Scene::new(&[]);
    for id in ["a", "b"] {
        scene.fine(&["add", id, "do it"]);
    }
    let output = scene.call(&["ask-person", "x", "b"]);
    assert_eq!(output.status.code(), Some(1));
    let errors = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(errors.starts_with("no such goal: x\n"), "{errors}");
    let said = String::from_utf8_lossy(&output.stdout).into_owned();
    assert_eq!(said, "b: a person decides at each gate from now on\n");
    assert_eq!(scene.goal()["ask_person"], Value::Null);
    for words in [
        &["ask-person"][..],
        &["ask-person", "--al"],
        &["ask-person", "--all", "a"],
    ] {
        assert!(scene.refused(words).contains("usage: ask-person"));
    }
    scene.fine(&["ask-person", "--all"]);
    assert_eq!(scene.goal()["ask_person"], true);
}

#[test]
fn nobody_is_told_of_a_gate_whose_conditions_have_not_answered() {
    let scene = Scene::new(&[("who", AGREES)]);
    let mut goal = json!({"id": "a", "prompt": "x", "status": "gate", "step": 1, "gate_since": 5,
        "conditions": {"gate": "look", "since": 5, "state": "due"}});
    goal["steps"] = steps(&json!(["gate/a"]));
    write(
        &scene.stage.queue(),
        &json!({"version": 1, "goals": [goal]}).to_string(),
    );
    assert!(scene.fine(&["list"]).contains("  asking its conditions"));
    let gate: Value = serde_json::from_str(&scene.fine(&["gates"])).unwrap();
    assert_eq!(gate["conditions"], goal["conditions"]);
    let news = scene.fine(&["wait", "--timeout-min", "0"]);
    assert!(news.contains("waiting for a person: no goal"), "{news}");
}

/// The number of a process that is gone can belong to another one, and a clock can be set back.
#[test]
fn a_process_with_the_same_number_does_not_keep_a_gate_waiting() {
    let scene = Scene::new(&[("gate/a", AGREES), ("who", AGREES)])
        .with("PEFLEET_EXTENSION_TIMEOUT_SECS", "0");
    let mut goal = json!({"id": "a", "prompt": "x", "status": "gate", "step": 1, "gate_since": 5,
        "conditions": {"gate": "look", "since": 5, "state": "asking", "commit": "c", "head": "c",
            "sender": std::process::id(), "at": 99_999_999_999_i64},
        "reached": {"look": {"at": 5, "commit": "c"}}});
    goal["steps"] = steps(&json!(["gate/a"]));
    write(
        &scene.stage.queue(),
        &json!({"version": 1, "goals": [goal]}).to_string(),
    );
    scene.fine(&["tick"]);
    let gates = scene.log(&["OPEN", "GATE"]);
    assert!(
        gates.len() == 1 && gates[0].contains("gate/a: there is no answer"),
        "{gates:?}"
    );
}

#[test]
fn two_gates_open_in_one_round() {
    let scene = Scene::new(&[("gate/a", AGREES), ("gate/b", AGREES)]);
    scene.stage.behave("pf-a", "commit:work.txt");
    let steps = scene.steps(&json!([
        {"name": "one", "prompt": "ONE"},
        {"name": "look", "type": "gate", "approve_if": ["gate/a"]},
        {"name": "look-2", "type": "gate", "approve_if": ["gate/b"]},
    ]));
    scene.fine(&["add", "a", "do it", "--steps-file", &steps]);
    scene.call(&["tick"]);
    scene.call(&["tick"]);
    assert_eq!(scene.log(&["OPEN", "GATE"]).len(), 2);
    assert_eq!(scene.goal()["status"], "done");
}

#[test]
fn a_gate_without_conditions_is_as_it_was() {
    let scene = Scene::new(&[("who", AGREES)]);
    scene.arrive(&Value::Null);
    assert_eq!(
        scene.log(&["OPEN", "GATE"]),
        ["GATE a: waiting for a person at 2/3 look"]
    );
    let goal = scene.goal();
    assert!(goal.get("conditions").is_none() && goal.get("ask_person").is_none());
    scene.fine(&["approve", "a"]);
    let approval = scene.goal()["approvals"][0].clone();
    let keys: Vec<&String> = approval.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["gate", "at", "source", "via"]);
}
