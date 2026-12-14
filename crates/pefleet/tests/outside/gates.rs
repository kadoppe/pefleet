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
fn whoever_takes_work_over_can_say_what_the_person_has_to_decide() {
    play_on_one_terminal(|s| {
        s.repository();
        s.steps(&json!([
            {"name": "impl", "prompt": "I"},
            {"name": "look", "type": "gate", "note": "read the diff"},
        ]));
        let place = s.existing_work("old");
        let adopt = format!("adopt a A --steps-file steps.json --branch old --worktree {place}");
        assert!(
            s.refused(&format!("{adopt} --at look --note ''"))
                .contains("--note is empty")
        );
        let said = s.refused(&format!("{adopt} --at look --park why"));
        assert!(said.contains("Use --note"), "{said}");
        s.run(&format!("{adopt} --at look --note 'keep the index?'"));
        assert_eq!(s.notices(), 1);

        let shown = |s: &Scene| {
            let gate: Value = serde_json::from_str(&s.run("gates")).unwrap();
            let state: Value = serde_json::from_str(&s.run("state")).unwrap();
            let need = state["goals"][0]["needs_person"]["text"].clone();
            (s.run("list"), gate["note"].clone(), need)
        };
        let both = "keep the index?; read the diff";
        let (list, gate, state) = shown(s);
        assert!(list.contains(&format!("s: {both}\n")), "{list}");
        assert_eq!((gate, state), (json!(both), json!(both)));

        s.run("reject a 'no, drop it'");
        s.behave("a", "commit:work.txt");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "gate");
        let (list, gate, state) = shown(s);
        assert!(list.contains("s: read the diff\n"), "{list}");
        assert_eq!(
            (gate, state),
            (json!("read the diff"), json!("read the diff"))
        );
    });
}

#[test]
fn a_note_of_a_gate_names_the_same_things_as_the_request_of_a_step() {
    play_on_one_terminal(|s| {
        s.repository();
        const NAMES: &str = "{{id}} {{branch}} {{base}} {{target}} {{state}}/design.md";
        let note = format!("{NAMES} {{{{other}}}}");
        let prompts = s.home().join("prompts");
        fs::create_dir_all(&prompts).unwrap();
        fs::write(prompts.join("work.md"), NAMES).unwrap();
        s.steps(&json!([
            {"name": "impl", "prompt_file": "work.md"},
            {"name": "look", "type": "gate", "note": note},
        ]));
        let notify = s.home().join("extensions/notify");
        s.extension("notify", "printf '%s' \"$2\" > \"$0.said\"");
        s.set("PEFLEET_NOTIFY", notify.to_str().unwrap());

        s.run("add a A --steps-file steps.json");
        let base = s.tip("main").trim().to_string();
        let file = s.goal_dir("a").join("design.md");
        let names = format!("a pefleet/a {base} main {}", file.display());
        s.behave("a", "commit:work.txt");
        s.run("tick");
        let request = s.last_request("a");
        assert!(request.contains(&format!("\n{names}\n")), "{request}");
        s.run("tick");
        assert_eq!(s.status("a"), "gate");

        let shown = format!("{names} {{{{other}}}}");
        let list = s.run("list");
        assert!(list.contains(&format!("s: {shown}\n")), "{list}");
        let gate: Value = serde_json::from_str(&s.run("gates")).unwrap();
        assert_eq!(gate["note"], json!(shown));
        // `top` draws this object.
        let state: Value = serde_json::from_str(&s.run("state")).unwrap();
        let need = &state["goals"][0]["needs_person"];
        assert_eq!(need["text"], json!(shown));
        let said = fs::read_to_string(notify.with_extension("said")).unwrap();
        assert_eq!(said, format!("2/2 look  {shown}"));
        assert_eq!(s.goal("a")["steps"][1]["note"], json!(note));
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
        // pefleet writes the queue first, and then the log.
        s.wait_until("the log has all three answers", || {
            let log = s.log();
            [
                " (gate/docs: 1 line in 1 document)",
                "GATE b: waiting for a person at 2/2 look (gate/docs: src/b.rs is no document)",
                "(gate/docs: rules/c.md is protected)",
            ]
            .iter()
            .all(|answer| log.contains(answer))
        });
        assert_eq!(s.status("a"), "done");
        for id in ["b", "c"] {
            assert_eq!(s.goal(id)["conditions"]["state"], "person", "{id}");
        }
    });
}

#[test]
fn a_verdict_that_names_a_commit_does_not_count_for_work_that_came_later() {
    play_on_one_terminal(|s| {
        s.repository();
        s.steps(&json!([
            {"name": "impl", "prompt": "I"},
            {"name": "look", "type": "gate"},
            {"name": "more", "type": "gate"},
        ]));
        s.run("add a A --steps-file steps.json");
        s.behave("a", "commit:work.txt");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "gate");

        let dir = s.home().join("verdicts");
        fs::create_dir_all(&dir).unwrap();
        let give = |verdict: &str, change: &dyn Fn(&mut Value)| {
            // As an adapter does it: everything about the stop comes from `gates`.
            let gate: Value = serde_json::from_str(&s.run("gates")).unwrap();
            let mut answer = json!({"verdict": verdict, "feedback": "again"});
            for key in ["goal", "gate", "since", "commit"] {
                answer[key] = gate[key].clone();
            }
            change(&mut answer);
            fs::write(dir.join("v.json"), answer.to_string()).unwrap();
            s.run("tick");
            assert!(!dir.join("v.json").exists());
        };

        // No full name of a commit
        give("approve", &|answer| answer["commit"] = json!("3f2a9c1b7e"));
        give("approve", &|answer| answer["commit"] = json!(5));
        // Somebody works on the branch after the goal has arrived.
        let tree = s.worktree("a").display().to_string();
        let (old, later) = (s.tip("pefleet/a"), "commit -q --allow-empty -m later");
        s.git(&format!("-C {tree} {later}"));
        let new = s.tip("pefleet/a");
        for verdict in ["approve", "reject"] {
            give(verdict, &|answer| {
                assert_eq!(answer["commit"], *old.trim());
            });
        }
        assert_eq!(s.step("a"), "2/3 look");
        let log = s.log();
        assert_eq!(log.matches("VERDICT ignored: v.json (").count(), 4, "{log}");
        assert!(log.contains("(commit is not a string)"), "{log}");
        assert!(log.contains("(commit is not the full name of a commit"));
        let why = format!(
            "(the work of a has changed since: the verdict is for commit {}, and the branch is at {})",
            old.trim(),
            new.trim()
        );
        assert_eq!(log.matches(&why).count(), 2, "{log}");

        // One that has seen the new work, and one that names no commit, like those of older adapters
        give("approve", &|answer| answer["commit"] = json!(new.trim()));
        assert_eq!(s.step("a"), "3/3 more");
        s.git(&format!("-C {tree} {later}"));
        give("approve", &|answer| answer["commit"] = Value::Null);
        assert_eq!(s.status("a"), "done");
    });
}
