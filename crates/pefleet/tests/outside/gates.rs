//! Gates: what opens one without a person, and what is known about it afterwards

use std::fs;

use serde_json::{Value, json};

use crate::scene::{Scene, play_on_one_terminal};

#[test]
fn what_opened_without_a_person_can_be_looked_at_later_also_when_the_goal_is_gone() {
    play_on_one_terminal(|s| {
        s.repository();
        s.extension("gate/small", "echo '1 line in 1 file'");
        s.steps(&json!([
            {"name": "impl", "prompt": "I"},
            {"name": "look", "type": "gate", "approve_if": ["gate/small"]},
        ]));
        assert_eq!(s.run("opened"), "No gate has opened without a person\n");
        s.run("add a A --steps-file steps.json");
        s.behave("a", "commit:work.txt");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "done");

        let shown = s.run("opened --since 1h");
        assert!(shown.contains("  a (done)\n"), "{shown}");
        assert!(shown.contains("  look (gate/small: 1 line in 1 file)\n"));
        // The last line is a command that shows the work.
        let diff = shown.lines().last().unwrap().trim();
        let diff = s.git(diff.strip_prefix("git ").unwrap());
        assert!(diff.contains("+++ b/work.txt"), "{diff}");

        let mut before: Value = serde_json::from_str(&s.run("opened --json")).unwrap();
        assert_eq!(before["commit"], *s.tip("pefleet/a").trim());
        assert!(before["repo"].is_string());
        s.run("rm a");
        let after: Value = serde_json::from_str(&s.run("opened --json --since 1h")).unwrap();
        before["status"] = json!("removed");
        assert_eq!(after, before);

        // Another goal with the same name has nothing to do with it.
        s.run("add a again");
        assert!(s.run("opened").contains("  a (removed)\n"));
        s.run("check");
    });
}

#[test]
fn wait_leaves_out_what_the_same_agent_has_just_decided_and_nothing_else() {
    const SESSION: &str = "CLAUDE_CODE_SESSION_ID";
    play_on_one_terminal(|s| {
        s.steps(&json!([
            {"name": "design", "prompt": "D"},
            {"name": "one", "type": "gate"},
            {"name": "two", "type": "gate"},
            {"name": "impl", "prompt": "I"},
            {"name": "three", "type": "gate"},
        ]));
        s.set("PEFLEET_TICK_SECS", "60"); // Nobody misses a daemon here.
        s.set(SESSION, "");
        s.run("add a A --steps-file steps.json");
        s.run("wait --timeout-min 0");
        s.run("tick");
        s.run("tick");
        s.set(SESSION, "me");
        let said = s.run("wait --timeout-min 0");
        assert!(said.contains(" gate a: "), "a round is no command: {said}");

        let memory = s.home().join("wait.json");
        let before = fs::read(&memory).unwrap();
        let said = s.run("approve a");
        assert_eq!(s.step("a"), "3/5 two");
        assert!(!said.contains("COMMAND"), "{said}");
        let told = |s: &mut Scene, session: &str, more: &str| {
            fs::write(&memory, &before).unwrap();
            s.set(SESSION, session);
            s.run(&format!("wait --timeout-min 0{more}"))
        };
        for (session, more) in [("another", ""), ("", ""), ("me", " --json")] {
            let said = told(s, session, more);
            assert!(said.contains("3/5 two"), "{session}{more}: {said}");
            assert!(!said.contains("timeout"), "{session}{more}: {said}");
        }
        let said = told(s, "me", "");
        assert!(said.contains(" timeout: nothing new"), "{said}");
        assert_eq!(said.lines().count(), 1, "{said}");

        // What comes of it later is news.
        s.run("approve a");
        s.run("tick");
        s.run("tick");
        let said = s.run("wait --timeout-min 0");
        assert!(said.contains(" gate a: waiting for a person at 5/5 three"));
        assert_eq!(said.lines().count(), 1, "{said}");
    });
}

#[test]
fn a_change_of_documents_opens_a_gate_and_anything_else_waits() {
    play_on_one_terminal(|s| {
        s.repository();
        s.steps(&json!([
            {"name": "impl", "prompt": "I"},
            {"name": "look", "type": "gate", "approve_if": ["gate/docs"]},
        ]));
        let conf = "PEFLEET_GATE_PROTECTED='^rules/'\n";
        fs::write(s.home().join("pefleet.conf"), conf).unwrap();
        for (id, file) in [("a", "docs/a.md"), ("b", "src/b.rs"), ("c", "rules/c.md")] {
            s.run(&format!("add {id} {id} --steps-file steps.json"));
            s.behave(id, &format!("commit:{file}"));
        }
        let _daemon = s.daemon();
        let waits = |id: &str| s.goal(id)["conditions"]["state"] == "person";
        s.wait_until("all have arrived", || {
            s.status("a") == "done" && waits("b") && waits("c")
        });
        let log = s.log();
        assert!(log.contains(" (gate/docs: 1 line in 1 document)"), "{log}");
        let no = "GATE b: waiting for a person at 2/2 look (gate/docs: src/b.rs is no document)";
        assert!(log.contains(no), "{log}");
        assert!(
            log.contains("(gate/docs: rules/c.md is protected)"),
            "{log}"
        );
    });
}
