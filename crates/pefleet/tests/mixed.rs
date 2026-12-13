//! One version of pefleet carries on with a queue that the other one began. This goes away together with
//! `pefleet.sh`.

mod common;

use std::fs;

use common::{Stage, Version, read, script, write};
use serde_json::{Value, json};

struct Scene {
    stage: Stage,
}

impl Scene {
    /// Run a command, and return what it prints.
    fn run(&self, version: Version, words: &[&str]) -> String {
        let mut command = self.stage.command(version.path(), "herdr");
        command.args(words).envs([
            ("PEFLEET_WORKTREE", "0"),
            ("PEFLEET_WATCH_SECS", "0"),
            ("PEFLEET_VERIFY_SECS", "1"),
            ("PEFLEET_IDLE_GRACE_SECS", "0"),
            ("PEFLEET_MAX_PARALLEL", "20"),
        ]);
        let output = command.output().unwrap();
        let out = String::from_utf8_lossy(&output.stdout).into_owned();
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{version:?} {words:?}: {out}{err}");
        out
    }

    fn add(&self, version: Version, id: &str, behavior: &str, steps: &Value, more: &[&str]) {
        self.stage.behave(&format!("pf-{id}"), behavior);
        let file = self.stage.dir.join("steps.json");
        write(&file, &steps.to_string());
        let file = file.to_str().unwrap();
        let words = [&["add", id, "do it", "--steps-file", file][..], more].concat();
        self.run(version, &words);
    }

    fn goal(&self, id: &str) -> Value {
        let queue: Value = serde_json::from_str(&read(&self.stage.queue())).unwrap();
        let goals = queue["goals"].as_array().unwrap();
        goals.iter().find(|goal| goal["id"] == id).unwrap().clone()
    }

    fn status(&self, id: &str) -> String {
        self.goal(id)["status"].as_str().unwrap().into()
    }

    fn screen(&self, id: &str) -> String {
        read(&self.stage.stub.join(format!("out/pf-{id}")))
    }

    /// The worker declares completion with the token that it got last.
    fn finish(&self, id: &str) {
        let token = read(&self.stage.stub.join(format!("token.pf-{id}")));
        let line = format!("⏺ PEFLEET_DONE: {id} {token}");
        let file = self.stage.stub.join(format!("out/pf-{id}"));
        write(&file, &(self.screen(id) + &line));
        self.stage.agent(&format!("pf-{id}"), "idle 99");
    }

    fn prompts(&self, id: &str) -> usize {
        let start = format!("agent prompt pf-{id} ");
        self.stage.count("calls.log", &start)
    }
}

/// A goal in each state that the other version can find
fn begin(first: Version) -> Scene {
    let stage = Stage::new();
    let s = Scene { stage };
    let ci = s.stage.home().join("extensions/ci");
    fs::create_dir_all(ci.parent().unwrap()).unwrap();
    // It finds something for a goal as long as there is a file with its name.
    let dir = s.stage.dir.display();
    let text = format!(
        "#!/bin/bash\n[ -e '{dir}/broken.'$PEFLEET_GOAL_ID ] || exit 0\nprintf 'ci:1\\nThe build fails\\n'; exit 10"
    );
    script(&ci, &text);
    let one = json!({"name": "one", "prompt": "ONE"});
    let two = json!({"name": "two", "prompt": "TWO"});
    let look = json!({"name": "look", "type": "gate"});
    let watched = json!({"name": "look", "type": "gate", "watch": ["ci"]});

    s.run(first, &["init"]);
    s.add(first, "gate", "done", &json!([one, look, two]), &[]);
    s.add(first, "sent-back", "done", &json!([one, look]), &[]);
    s.add(first, "parked", "human", &json!([one, two]), &[]);
    s.add(first, "errand", "done", &json!([one, watched]), &[]);
    s.add(first, "watched", "done", &json!([one, watched]), &[]);
    s.run(first, &["tick"]);
    s.run(first, &["tick"]);
    s.run(first, &["approve", "watched"]);
    s.stage.behave("pf-errand", "working");
    write(&s.stage.dir.join("broken.errand"), "");
    s.add(first, "declared", "working", &json!([one, two]), &[]);
    s.add(first, "busy", "working", &json!([one, two]), &[]);
    let after = ["--after", "declared"];
    s.add(first, "behind", "working", &json!([one]), &after);
    s.run(first, &["tick"]);
    s.run(first, &["reject", "sent-back", "once more"]);
    for (id, status) in [
        ("gate", "gate"),
        ("sent-back", "waiting"),
        ("parked", "park"),
        ("errand", "gate"),
        ("watched", "done"),
        ("declared", "running"),
        ("busy", "running"),
        ("behind", "pending"),
    ] {
        assert_eq!(s.status(id), status, "{id}, begun by {first:?}");
    }
    assert!(s.goal("errand")["errand"]["sent_at"].is_number());

    // What happens while no pefleet runs
    for id in ["declared", "parked", "errand"] {
        s.finish(id);
    }
    fs::remove_file(s.stage.dir.join("broken.errand")).unwrap();
    write(&s.stage.dir.join("broken.watched"), "");
    s.stage.behave("pf-watched", "working");
    s.stage.behave("pf-declared", "done");
    let since = &s.goal("gate")["gate_since"];
    let verdict = json!({"goal": "gate", "gate": "look", "since": since, "verdict": "approve"});
    write(
        &s.stage.home().join("verdicts/v.json"),
        &verdict.to_string(),
    );
    s
}

fn carry_on(first: Version, second: Version) {
    let s = begin(first);
    let token = s.goal("declared")["token"].clone();
    s.run(second, &["tick"]);
    let declared = s.goal("declared");
    assert_eq!(declared["step"], 1);
    assert_ne!(declared["token"], token);
    assert!(s.goal("parked")["done_ready_at"].is_number());
    s.run(second, &["accept", "parked"]);
    s.stage.behave("pf-parked", "done");
    s.run(second, &["tick"]);
    s.run(second, &["tick"]);

    for (id, status, prompts) in [
        ("declared", "done", 2),
        ("busy", "running", 1),
        ("behind", "running", 1),
        ("gate", "done", 2),
        ("sent-back", "gate", 2),
        ("parked", "done", 2),
        ("errand", "gate", 2),
        ("watched", "done", 2),
    ] {
        let found = (s.status(id), s.prompts(id));
        let log = read(&s.stage.home().join("pefleet.log"));
        assert_eq!(found, (status.into(), prompts), "{id}, {second:?}: {log}");
        assert!(!log.contains("crashed"), "{log}");
    }
    assert_eq!(s.screen("sent-back").matches("once more").count(), 1);
    assert_eq!(s.goal("errand")["errands"][0]["result"], "done");
    assert!(s.goal("watched")["errand"]["sent_at"].is_number());

    s.run(first, &["check"]);
    let list = s.run(first, &["list"]);
    assert!(list.contains("working on an errand from ci"), "{list}");
}

#[test]
fn rust_carries_on_what_bash_began() {
    carry_on(Version::Bash, Version::Rust);
}

#[test]
fn bash_carries_on_what_rust_began() {
    carry_on(Version::Rust, Version::Bash);
}
