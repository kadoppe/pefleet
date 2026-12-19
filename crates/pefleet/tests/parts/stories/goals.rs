//! When a step is complete, what parks a goal, and what happens to a parked one

use std::fs;

use serde_json::{Value, json};

use super::{Scene, story};
use crate::common::{Session, read, write};

// --- Completion --------------------------------------------------------------------

#[test]
fn a_step_whose_file_is_missing_is_asked_for_once_more_and_then_parked() {
    story(|s| {
        let steps = json!([
            {"name": "design", "prompt": "D", "done_when": {"artifacts": ["design.md"]}},
            {"name": "impl", "prompt": "I", "done_when": {"artifacts": ["impl.txt"]}},
        ]);
        s.behave("a", "make:design.md");
        s.add("a", &steps, "");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.step("a"), 1, "{}", s.log());
        let request = s.last_request("a");
        assert!(request.contains("impl.txt"), "{request}");
        assert!(!request.contains("design.md"), "{request}");

        s.run("tick");
        assert_eq!(s.status("a"), "running", "{}", s.log());
        assert_eq!(s.prompts("a"), 3);
        let request = s.last_request("a");
        assert!(request.contains("missing artifact"), "{request}");
        s.run("tick");
        assert!(s.reason("a").contains("missing artifact"));
        assert_eq!(s.prompts("a"), 3, "nobody is asked a third time");
        assert_eq!(s.step("a"), 1, "it stays where it stopped");
    });
}

/// It is still on the screen, and the file that was missing is there now.
#[test]
fn a_declaration_from_before_continue_does_not_count() {
    story(|s| {
        s.run("add a A --artifact result.txt");
        for _ in 0..3 {
            s.run("tick");
        }
        assert_eq!(s.status("a"), "park");
        write(&s.stage.dir.join("result.txt"), "");
        s.behave("a", "silent");
        s.run("continue a 'please carry on'");
        assert_eq!(s.status("a"), "running");
        s.run("tick");
        assert_eq!(s.status("a"), "running", "{}", s.log());

        s.behave("a", "done");
        s.age("a", "idle_since", 5);
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "done", "{}", s.log());
    });
}

#[test]
fn a_declaration_from_before_a_rejection_does_not_count() {
    story(|s| {
        let steps = json!([{"name": "design", "prompt": "D"}, {"name": "look", "type": "gate"}]);
        s.add("a", &steps, "");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "gate");
        s.behave("a", "silent");
        s.run("reject a again");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "running", "{}", s.log());
        assert_eq!(s.step("a"), 0);
    });
}

// --- A step that cannot begin ------------------------------------------------------

/// Bring a goal to its second step, which cannot begin then, because of what `act` does. That is no crash, and says why.
#[track_caller]
fn cannot_go_on(act: impl Fn(&Scene), why: &str) {
    story(|s| {
        write(&s.home().join("prompts/later.md"), "do it");
        fs::create_dir(s.stage.dir.join("work")).unwrap();
        let steps = json!([
            {"name": "plan", "prompt": "P"},
            {"name": "impl", "prompt_file": "later.md"},
        ]);
        s.behave("a", "working");
        s.add("a", &steps, "--cwd work");
        s.run("tick");
        assert_eq!(s.status("a"), "running", "{}", s.log());
        s.finish("a");
        act(s);
        s.run("tick");
        let why = why.replace("DIR", s.stage.dir.to_str().unwrap());
        assert!(s.reason("a").contains(&why), "{}", s.log());
        assert!(s.log().contains(&format!("PARK a: {why}")), "{}", s.log());
        assert!(!s.log().contains("ERROR"), "{}", s.log());
        assert_eq!(s.step("a"), 1);
        assert_eq!(s.prompts("a"), 1);
    });
}

#[test]
fn a_dialog_at_the_next_step_parks_the_goal() {
    cannot_go_on(
        |s| s.stage.agent("pf-a", "blocked 99"),
        "the agent is waiting for an approval or an answer (prompt not sent)",
    );
}

#[test]
fn a_missing_directory_at_the_next_step_parks_the_goal() {
    cannot_go_on(
        |s| fs::remove_dir(s.stage.dir.join("work")).unwrap(),
        "the working directory does not exist: DIR/work",
    );
}

/// `add` looks for it, but it can go after that.
#[test]
fn a_missing_prompt_file_parks_the_goal_at_any_step() {
    cannot_go_on(
        |s| fs::remove_file(s.home().join("prompts/later.md")).unwrap(),
        "cannot build the request: the prompt file does not exist: later.md",
    );
    story(|s| {
        let steps = json!([{"name": "impl", "prompt_file": "own.md"}]);
        write(&s.stage.dir.join("steps.json"), &steps.to_string());
        let why = s.refused("add a A --steps-file steps.json");
        assert!(why.contains("own.md"), "{why}");
        let queue: Value = serde_json::from_str(&read(&s.stage.queue())).unwrap();
        assert_eq!(queue["goals"], json!([]));

        let file = s.home().join("prompts/own.md");
        write(&file, "text");
        s.add("a", &steps, "");
        fs::remove_file(file).unwrap();
        s.run("tick");
        assert!(s.reason("a").contains("own.md"), "{}", s.log());
        assert_eq!(s.prompts("a"), 0);
    });
}

// --- A command or a stall? ---------------------------------------------------------

/// The worker has started a command that goes on in the background.
fn starts_command(session: Session) -> Session {
    let input = json!({"command": "make slow-check", "run_in_background": true});
    let started = json!({"stdout": "", "backgroundTaskId": "b1"});
    session
        .calls(0, "t1", "Bash", input)
        .answers(0, "t1", started)
}

/// Start the worker of a goal, and let the request be so old that only the transcript says for how long it was silent. In
/// its pane, a process runs that it has started.
#[track_caller]
fn at_work(s: &Scene, id: &str, behavior: &str) {
    s.behave(id, behavior);
    s.run(&format!("add {id} A"));
    s.run("tick");
    s.age(id, "started_at", 3000);
    s.stage
        .processes(s.goal(id)["pane"].as_str().unwrap(), Some("S"));
}

#[test]
fn a_finished_reply_with_a_background_command_starts_the_next_step_once() {
    story(|s| {
        s.set("PEFLEET_IDLE_GRACE_SECS", "60");
        s.behave("a", "working");
        s.add(
            "a",
            &json!([{"name":"one","prompt":"A"}, {"name":"two","prompt":"B"}]),
            "",
        );
        s.run("tick");
        s.age("a", "started_at", 180);
        let token = s.token("a");
        s.finish("a");
        s.stage.agent("pf-a", "working 50");
        let reply = |session, mark: &str| {
            starts_command(session)
                .says(1, &format!("PEFLEET_DONE: a {mark}"))
                .has(json!({"type":"system","subtype":"turn_duration"}))
        };
        s.transcript("a", 90, |session| reply(session, "old"));
        s.run("tick");
        s.transcript("a", 10, |session| reply(session, &token));
        s.run("tick");
        s.transcript("a", 90, |session| reply(session, &token).asks(2));
        s.run("tick");
        s.transcript("a", 90, |session| {
            reply(
                session.answers(0, "agent", json!({"isAsync":true,"agentId":"g1"})),
                &token,
            )
        });
        s.run("tick");
        assert_eq!(s.prompts("a"), 1, "{}", s.log());
        s.transcript("a", 90, |session| reply(session, &token));
        s.run("tick");
        assert_eq!(s.step("a"), 1, "{}", s.log());
        assert_ne!(s.token("a"), token);
        s.run("tick");
        assert_eq!(s.status("a"), "running");
        assert_eq!(s.prompts("a"), 2, "{}", s.log());
    });
}

#[test]
fn a_command_in_the_background_is_no_stall_until_it_ends() {
    // The limit for an idle worker is another one than that for a busy one.
    for (behavior, limit) in [
        ("silent", "PEFLEET_IDLE_GRACE_SECS"),
        ("working", "PEFLEET_STALL_SECS"),
    ] {
        story(|s| {
            s.set("PEFLEET_IDLE_GRACE_SECS", "60");
            s.set(limit, "600");
            at_work(s, "a", behavior);
            s.transcript("a", 700, starts_command);
            s.run("tick");
            s.run("tick");
            assert_eq!(s.status("a"), "running");
            assert_eq!(s.prompts("a"), 1, "{behavior}: {}", s.log());
            assert_eq!(s.goal("a")["command_wait"], "in the background");
            let said = s.log().matches("waiting for a command").count();
            assert_eq!(said, 1, "{behavior}: {}", s.log());

            s.transcript("a", 700, |session| {
                starts_command(session).notifies(0, "b1")
            });
            s.run("tick");
            assert_eq!(s.prompts("a"), 2, "{behavior}: {}", s.log());
        });
    }
}

/// The transcript has to name a command that has not ended, and a process has to be there.
#[test]
fn a_command_in_the_background_needs_both_signs() {
    story(|s| {
        s.set("PEFLEET_IDLE_GRACE_SECS", "60");
        s.set("PEFLEET_MAX_PARALLEL", "3");
        for id in ["stopped", "helper", "without"] {
            at_work(s, id, "silent");
        }
        s.transcript("stopped", 700, |session| {
            let input = json!({"task_id": "b1"});
            let session = starts_command(session).calls(0, "t2", "TaskStop", input);
            session.answers(0, "t2", json!({}))
        });
        s.transcript("helper", 700, |session| {
            let session = session.calls(0, "t1", "Bash", json!({"command": "make"}));
            session.answers(0, "t1", json!({}))
        });
        s.transcript("without", 700, starts_command);
        // This pane shows no process of the worker. What counts if nobody can tell is in `facts.rs`.
        let pane = s.goal("without")["pane"].as_str().unwrap().to_string();
        fs::remove_file(s.stage.stub.join("procinfo").join(pane)).unwrap();
        s.run("tick");
        for id in ["stopped", "helper", "without"] {
            assert_eq!(s.prompts(id), 2, "{id}: {}", s.log());
        }
    });
}

// --- After parking -----------------------------------------------------------------

#[test]
fn a_parked_goal_that_is_complete_after_all_waits_for_a_person() {
    story(|s| {
        let is_marked = || {
            s.goal("a")["done_ready_at"]
                .as_i64()
                .is_some_and(|at| at > 0)
        };
        let file = s.stage.dir.join("out.txt");
        s.behave("a", "working");
        s.run("add a A --timeout-min 0 --artifact out.txt");
        s.run("add b B --after a");
        s.run("tick");
        s.age("a", "started_at", 5);
        s.run("tick");
        assert!(s.reason("a").contains("timed out"));
        s.run("tick");
        assert!(!is_marked(), "there is no declaration");
        s.finish("a");
        s.run("tick");
        assert!(!is_marked(), "its file is missing");

        let before = s.notices();
        write(&file, "");
        for _ in 0..3 {
            s.run("tick");
            assert!(is_marked(), "{}", s.log());
            assert!(s.reason("a").contains("timed out"), "it stays parked");
            assert_eq!(s.status("b"), "pending");
            assert_eq!(s.notices(), before + 1, "once is enough");
        }
        let told = read(&s.stage.stub.join("notify.log"));
        assert!(told.contains("a is parked, but now meets its completion conditions"));

        fs::remove_file(&file).unwrap();
        s.run("tick");
        assert!(!is_marked(), "its file is gone again");
        assert_eq!(s.status("a"), "park");
        write(&file, "");
        s.run("tick");
        assert!(is_marked());
        assert_eq!(s.prompts("a"), 1, "its worker gets nothing");

        s.run("done a");
        assert_eq!(s.status("a"), "done");
        assert!(s.goal("a")["done_ready_at"].is_null());
    });
}

#[test]
fn the_files_of_a_goal_go_with_it() {
    story(|s| {
        write(&s.home().join("rules/all.md"), "{{state}}");
        s.run("add a A");
        s.run("tick");
        s.run("tick");
        assert!(s.home().join("goals/a").is_dir());
        s.run("rm a");
        assert!(!s.home().join("goals/a").exists());
    });
}

/// What a later version of pefleet writes into the queue, into a goal or into a step
#[test]
fn keys_that_nobody_knows_survive_a_rejection_and_an_approval() {
    story(|s| {
        s.add_gated("a", "");
        s.edit_queue(|queue| {
            queue["later"] = json!({"x": [1, null]});
            queue["goals"][0]["later"] = json!({"y": null});
            queue["goals"][0]["steps"][0]["later"] = json!(false);
        });
        s.to_gate("a");
        s.run("reject a again");
        s.to_gate("a");
        s.run("approve a");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
        let queue: Value = serde_json::from_str(&read(&s.stage.queue())).unwrap();
        let later = [
            &queue["later"],
            &queue["goals"][0]["later"],
            &queue["goals"][0]["steps"][0]["later"],
        ];
        assert_eq!(
            later,
            [&json!({"x": [1, null]}), &json!({"y": null}), &json!(false)]
        );
    });
}

/// Not when the goal is added. Its placeholders are filled in, and one that pefleet does not know stays.
#[test]
fn a_prompt_file_is_read_when_the_step_starts() {
    story(|s| {
        s.repository();
        let file = s.home().join("prompts/impl.md");
        write(&file, "old text");
        let steps = json!([{"name": "impl", "prompt_file": "impl.md"}]);
        write(&s.stage.dir.join("steps.json"), &steps.to_string());
        s.run("add a 'The goal' --cwd repo --steps-file steps.json");
        let text =
            "Work on {{id}} in {{branch}} from {{base}}. Notes go to {{state}}. Keep {{other}}.";
        write(&file, text);
        s.behave("a", "working");
        s.run("tick");
        let request = s.last_request("a");
        assert!(request.contains("The goal"), "{request}");
        let (main, state) = (s.tip("main"), s.home().join("goals/a"));
        let filled = format!(
            "Work on a in pefleet/a from {main}. Notes go to {}. Keep {{{{other}}}}.",
            state.display()
        );
        assert!(request.contains(&filled), "{request}");
        assert!(state.is_dir());
    });
}
