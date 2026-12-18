//! A policy for new goals in `policy.md`: with it, `add` and `adopt` need a reason why a goal fits.

use serde_json::{Value, json};
use std::fs;

use crate::common::{read, write};
use crate::scene::{Scene, play_on_one_terminal};

const POLICY: &str = "# Where we go\n\n- Only the new importer.\n";

fn policy(s: &Scene) {
    write(&s.home().join("policy.md"), POLICY);
}

/// The lines of `fits.jsonl`, without the time
fn kept(s: &Scene) -> Vec<Value> {
    let path = s.home().join("fits.jsonl");
    let text = fs::read_to_string(path).unwrap_or_default();
    let lines = text.lines().map(|line| {
        let mut line: Value = serde_json::from_str(line).unwrap();
        assert!(line["at"].is_i64(), "{line}");
        line.as_object_mut().unwrap().remove("at");
        line
    });
    lines.collect()
}

#[test]
fn without_a_policy_a_goal_needs_no_reason_but_keeps_one() {
    play_on_one_terminal(|s| {
        s.run("add a A");
        assert_eq!(s.goal("a")["fits"], Value::Null);
        assert!(!s.home().join("fits.jsonl").exists());
        s.run("add b B --fits 'it helps'");
        assert_eq!(s.goal("b")["fits"], "it helps");
        let line = json!({"goal": "b", "command": "add", "policy": false, "fits": "it helps"});
        assert_eq!(kept(s), [line]);
        let said = s.run("check");
        assert!(!said.contains("Policy"), "{said}");
    });
}

#[test]
fn with_a_policy_a_goal_without_a_reason_is_refused_and_one_with_it_keeps_it() {
    play_on_one_terminal(|s| {
        policy(s);
        let before = read(&s.home().join("queue.json"));
        let said = s.refused("add a A");
        assert!(said.contains("The policy for new goals, from "), "{said}");
        assert!(said.contains(POLICY.trim_end()), "{said}");
        assert!(
            said.contains("Not added. Say why this goal fits it: ")
                && said.contains("add a ... --fits \"REASON\""),
            "{said}"
        );
        assert_eq!(read(&s.home().join("queue.json")), before);
        let said = s.refused("add a A --fits '  '");
        assert!(said.contains("--fits is empty"), "{said}");

        let steps = json!([{"name": "one", "prompt": "x"}, {"name": "look", "type": "gate"}]);
        s.steps(&steps);
        s.run("add a A --steps-file steps.json --fits ' it is the importer '");
        assert_eq!(s.goal("a")["fits"], "it is the importer");
        let line =
            json!({"goal": "a", "command": "add", "policy": true, "fits": "it is the importer"});
        assert_eq!(kept(s), [line]);
        assert!(s.run("state").contains(r#""fits":"it is the importer""#));
        assert!(s.run("check").contains("Policy for new goals: "));
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "gate");
        assert!(s.run("gates").contains(r#""fits":"it is the importer""#));
        // The worker does not get the policy, so it does not get the reason either.
        assert!(!s.last_request("a").contains("importer"));
    });
}

#[test]
fn an_empty_policy_is_one_too() {
    play_on_one_terminal(|s| {
        write(&s.home().join("policy.md"), "");
        let said = s.refused("add a A");
        assert!(said.contains("(the file is empty)"), "{said}");
    });
}

#[test]
fn a_goal_from_an_issue_needs_a_reason_before_the_tracker_is_asked() {
    play_on_one_terminal(|s| {
        s.extension(
            "tracker/x",
            r#"echo asked >> "$PEFLEET_HOME/asked"; exit 1"#,
        );
        s.set("PEFLEET_TRACKER", "tracker/x");
        policy(s);
        let said = s.refused("add a A --from https://x.invalid/1 --again");
        assert!(said.contains("Not added."), "{said}");
        assert!(!s.home().join("asked").exists());
    });
}

#[test]
fn work_that_is_taken_over_needs_a_reason_too() {
    play_on_one_terminal(|s| {
        s.repository();
        let place = s.existing_work("mine");
        s.steps(&json!([{"name": "impl", "prompt": "I"}, {"name": "look", "type": "gate"}]));
        policy(s);
        let adopt =
            format!("adopt x X --steps-file steps.json --at look --branch mine --worktree {place}");
        let said = s.refused(&adopt);
        assert!(
            said.contains("Not taken over.") && said.contains("adopt x ... --fits \"REASON\""),
            "{said}"
        );
        assert!(!read(&s.home().join("queue.json")).contains("\"x\""));
        s.run(&format!("{adopt} --fits 'the importer'"));
        assert_eq!(s.goal("x")["fits"], "the importer");
        let line = json!({"goal": "x", "command": "adopt", "policy": true, "fits": "the importer"});
        assert_eq!(kept(s), [line]);
    });
}

#[test]
fn a_policy_that_cannot_be_read_stops_every_goal() {
    play_on_one_terminal(|s| {
        // As if it led to a disk that is not there now
        std::os::unix::fs::symlink(s.dir().join("gone/policy.md"), s.home().join("policy.md"))
            .unwrap();
        let said = s.refused("add a A --fits 'it fits'");
        assert!(
            said.contains("cannot read the policy for new goals at "),
            "{said}"
        );
        let said = s.run("check");
        assert!(
            said.contains("add and adopt refuse every goal until it can be read"),
            "{said}"
        );
    });
}
