//! A goal on its way through its steps: done, parked, at a gate, sent back by a check

use std::fs;

use serde_json::json;

use crate::scene::{Scene, play, play_on_one_terminal, play_only_on};

#[test]
fn a_goal_is_done_once_it_is_declared_and_its_file_is_there() {
    play(|s| {
        s.run("add a A --artifact out/result.txt");
        s.behave("a", "make:out/result.txt");
        s.run("tick");
        assert_eq!(s.status("a"), "running");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
    });
}

#[test]
fn a_worker_that_stays_at_a_dialog_parks_its_goal_and_gets_nothing_more() {
    play(|s| {
        s.run("add a A");
        s.behave("a", "blocked");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "running");
        assert!(s.run("list").contains("at a dialog for "));
        assert_eq!(s.notices(), 1, "{}", s.log());

        // The wait is over.
        s.set("PEFLEET_DIALOG_SECS", "0");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        assert_eq!(s.notices(), 2, "{}", s.log());
        assert_eq!(s.prompts("a"), 1);
    });
}

/// Each terminal has to be able to read the screen of such a worker.
#[test]
fn a_declaration_counts_although_its_worker_is_at_a_dialog_now() {
    play(|s| {
        s.run("add a A");
        s.behave("a", "done-blocked");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "done", "{}", s.log());
    });
}

/// What the agent has left unread goes to the shell of its pane, which takes each line for a command.
#[test]
fn a_request_is_never_typed_for_an_agent_that_ends_before_it_reads() {
    play_on_one_terminal(|s| {
        s.run("add a A");
        s.behave("a", "start-late");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        let reason = s.goal("a")["park_reason"].to_string();
        assert!(reason.contains("argument 'auto' is invalid"), "{reason}");
        assert_eq!(s.prompts("a"), 0);
    });
}

/// How the log says that a start failed for a reason that may pass
const ANOTHER: &str = "that may pass, so there is another attempt";

/// The first round meets a program that is being replaced. No round waits for it.
#[test]
fn an_agent_whose_program_is_being_replaced_is_started_again_after_a_minute() {
    play(|s| {
        s.run("add a A");
        s.agent_is_whole(false);
        s.run("tick");
        assert_eq!(s.log().matches(ANOTHER).count(), 1, "{}", s.log());
        s.agent_is_whole(true);
        let list = s.run("list");
        assert!(list.contains("another attempt in "), "{list}");
        // Too early for this one
        s.run("tick");
        assert_eq!((&*s.status("a"), s.prompts("a")), ("launching", 0));
        s.minute_passes("a");
        s.run("tick");
        assert_eq!(s.status("a"), "running", "{}", s.log());
        assert!(s.goal("a")["failed_start"].is_null());
        assert_eq!(s.prompts("a"), 1);
    });
}

#[test]
fn a_second_failure_of_the_start_parks_the_goal() {
    play(|s| {
        s.run("add a A");
        s.agent_is_whole(false);
        s.run("tick");
        s.minute_passes("a");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        assert_eq!(s.log().matches(ANOTHER).count(), 1, "{}", s.log());
        assert_eq!(s.prompts("a"), 0);
        // It has ended, or never began.
        let reason = s.goal("a")["park_reason"].to_string();
        assert!(!reason.contains("may be running"), "{reason}");
    });
}

#[test]
fn other_goals_go_on_while_one_waits_to_start_again() {
    play_on_one_terminal(|s| {
        s.run("add a A");
        s.agent_is_whole(false);
        let daemon = s.daemon();
        s.wait_until("the start fails", || s.log().contains(ANOTHER));
        s.agent_is_whole(true);
        s.behave("b", "done");
        s.run("add b B");
        s.wait_until("the other goal is done", || s.status("b") == "done");
        assert_eq!(s.status("a"), "launching", "{}", s.log());
        drop(daemon);
    });
}

#[test]
fn an_agent_that_refuses_its_arguments_is_not_started_again() {
    play(|s| {
        s.run("add a A");
        s.behave("a", "start-ends");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        assert!(!s.log().contains(ANOTHER), "{}", s.log());
    });
}

/// Nothing runs in that place, and `continue` would open a second one beside it.
#[test]
fn the_place_of_an_agent_that_did_not_start_is_closed_when_the_goal_is_parked() {
    play(|s| {
        s.run("add a A");
        s.behave("a", "start-ends");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        assert_eq!((s.opened(), s.places_open()), (1, 0), "{}", s.log());
        assert!(s.goal("a")["workspace"].is_null(), "{}", s.goal("a"));
        s.behave("a", "working");
        s.run("continue a");
        s.run("tick");
        assert_eq!(s.status("a"), "running", "{}", s.log());
        assert_eq!((s.opened(), s.places_open()), (2, 1), "{}", s.log());
    });
}

/// The other attempt may use it.
#[test]
fn the_place_of_an_agent_that_may_start_later_stays_until_the_goal_is_parked() {
    play(|s| {
        s.run("add a A");
        s.agent_is_whole(false);
        s.run("tick");
        // Not on every terminal: some ask the program for its version before they open anything.
        assert_eq!(s.places_open(), s.opened(), "{}", s.log());
        s.minute_passes("a");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        assert_eq!(s.places_open(), 0, "{}", s.log());
    });
}

/// The agent is there, and a person may have to answer it. `continue` takes it then.
#[test]
fn the_place_of_an_agent_at_a_dialog_stays_when_the_goal_is_parked() {
    play(|s| {
        s.run("add a A");
        s.behave("a", "start-blocked");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        assert_eq!((s.places_open(), s.asked_to_close()), (1, 0), "{}", s.log());
        assert!(!s.goal("a")["workspace"].is_null());
    });
}

/// Herdr has given up, but the agent is on its way. Another one would be the second in the same worktree.
#[test]
fn no_second_agent_starts_beside_one_that_is_slow() {
    play_only_on("herdr", |s| {
        s.run("add a A");
        s.behave("a", "start-slow");
        s.run("tick");
        assert!(s.run("list").contains("may still be coming"));
        s.minute_passes("a");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        assert_eq!(s.starts("a"), 1, "{}", s.log());
        let reason = s.goal("a")["park_reason"].to_string();
        assert!(reason.contains("may be running all the same"), "{reason}");
    });
    play_only_on("herdr", |s| {
        s.run("add a A");
        s.behave("a", "start-slow");
        s.run("tick");
        s.agent_arrives("a", "w1:p1");
        s.behave("a", "working");
        s.minute_passes("a");
        s.run("tick");
        assert_eq!(s.status("a"), "running", "{}", s.log());
        assert_eq!((s.starts("a"), s.prompts("a")), (1, 1), "{}", s.log());
    });
}

#[test]
fn a_goal_that_a_person_takes_back_before_the_other_attempt_is_left_alone() {
    play_on_one_terminal(|s| {
        s.run("add a A");
        s.agent_is_whole(false);
        s.run("tick");
        assert!(s.goal("a")["failed_start"]["again_at"].is_number());
        let starts = s.starts("a");
        s.run("done a");
        assert!(s.goal("a")["failed_start"].is_null());
        s.run("tick");
        assert_eq!((&*s.status("a"), s.starts("a")), ("done", starts));
    });
}

/// A goal that is being launched when a daemon begins is parked otherwise, because nobody knows how far that got.
#[test]
fn the_next_daemon_makes_the_other_attempt() {
    play_on_one_terminal(|s| {
        s.run("add a A");
        s.agent_is_whole(false);
        let mut daemon = s.daemon();
        s.wait_until("the start fails", || s.log().contains(ANOTHER));
        s.run("stop");
        s.wait_until("the daemon ends", || !daemon.is_running());
        s.agent_is_whole(true);
        s.minute_passes("a");
        let _next = s.daemon();
        s.wait_until("the agent works", || s.status("a") == "running");
        assert_eq!(s.prompts("a"), 1);
    });
}

/// The next daemon does not start the second one in another pane either.
#[test]
fn the_next_daemon_starts_no_agent_beside_one_that_may_be_coming() {
    play_only_on("herdr", |s| {
        s.run("add a A");
        s.behave("a", "start-slow");
        let mut daemon = s.daemon();
        s.wait_until("the start fails", || s.log().contains(ANOTHER));
        s.run("stop");
        s.wait_until("the daemon ends", || !daemon.is_running());
        s.minute_passes("a");
        s.run("tick");
        assert_eq!((&*s.status("a"), s.starts("a")), ("park", 1));
    });
}

#[test]
fn a_goal_goes_on_when_the_dialog_of_its_worker_is_gone() {
    play(|s| {
        s.run("add a A");
        s.behave("a", "blocked");
        s.run("tick");
        s.run("tick");
        assert!(s.log().contains("DIALOG a: "), "{}", s.log());
        s.finish("a");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
        assert!(s.log().contains("the dialog is gone"), "{}", s.log());
        assert_eq!(s.prompts("a"), 1);
    });
}

#[test]
fn an_errand_fails_only_if_its_worker_stays_at_a_dialog() {
    play(|s| {
        s.set("PEFLEET_WATCH_SECS", "0");
        s.extension("ci", "printf 'ci:1\nThe build fails\n'; exit 10");
        s.steps(&json!([
            {"name": "impl", "prompt": "I"},
            {"name": "review", "type": "gate", "watch": ["ci"]},
        ]));
        s.run("add a A --steps-file steps.json");
        s.run("tick");
        s.behave("a", "blocked");
        s.run("tick");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.goal("a")["errand"]["key"], "ci:1", "{}", s.log());
        assert!(s.run("list").contains("at a dialog for "));

        s.set("PEFLEET_DIALOG_SECS", "0");
        s.run("tick");
        let goal = s.goal("a");
        assert_eq!(goal["errands"][0]["result"], "failed", "{}", s.log());
        assert_eq!(goal["status"], "gate");
        assert!(goal["park_reason"].is_null());
        assert!(s.run("list").contains("its errand failed"));
        assert_eq!(s.prompts("a"), 2);

        s.finish("a");
        s.run("approve a");
        assert_eq!(s.status("a"), "done");
    });
}

#[test]
fn a_notifier_of_the_persons_own_gets_the_title_and_the_body() {
    play_on_one_terminal(|s| {
        let notify = s.home().join("extensions/notify");
        s.extension("notify", "printf '%s|%s' \"$1\" \"$2\" > \"$0.said\"");
        s.set("PEFLEET_NOTIFY", notify.to_str().unwrap());
        s.run("add a A");
        s.behave("a", "human");
        s.run("tick");
        s.run("tick");
        let reason = s.goal("a")["park_reason"].clone();
        let said = std::fs::read_to_string(notify.with_extension("said")).unwrap();
        assert_eq!(
            said,
            format!("pefleet: a is parked|{}", reason.as_str().unwrap())
        );
    });
}

#[test]
fn continue_goes_on_with_the_step_that_was_parked() {
    play_on_one_terminal(|s| {
        s.steps(&json!([{"name": "design", "prompt": "D"}, {"name": "impl", "prompt": "I"}]));
        s.run("add a A --steps-file steps.json");
        s.run("tick");
        s.behave("a", "human");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        assert_eq!(s.step("a"), "2/2 impl");

        s.behave("a", "done");
        s.run("continue a 'use approach A'");
        let request = s.last_request("a");
        let said = "\n--- Additional instructions ---\nuse approach A\n";
        assert!(request.contains(said), "{request}");
        assert!(
            request.contains("Do not push, unless the additional instructions directly above"),
            "{request}"
        );
        assert_eq!(s.status("a"), "running");
        assert_eq!(s.step("a"), "2/2 impl");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
    });
}

#[test]
fn a_new_worker_gets_what_a_person_has_said_after_the_old_one_was_gone() {
    play(|s| {
        s.run("add a A");
        s.behave("a", "human");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        s.worker_exits("a");
        s.behave("a", "done");
        let said = s.run("continue a 'use approach A'");
        assert!(said.contains("the new worker gets your text"), "{said}");
        assert_eq!(s.status("a"), "pending");

        s.run("tick");
        let request = s.last_request("a");
        assert!(request.contains("use approach A"), "{request}");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
    });
}

#[test]
fn what_a_person_has_said_is_sent_again_if_it_did_not_arrive() {
    play(|s| {
        s.run("add a A");
        s.behave("a", "human");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        s.behave("a", "nodeliver");
        s.refused("continue a 'use approach A'");
        assert_eq!(s.status("a"), "park");

        s.behave("a", "done");
        let said = s.run("continue a");
        assert!(said.contains("also gets what you said before"), "{said}");
        let request = s.last_request("a");
        assert!(request.contains("use approach A"), "{request}");
        assert!(!s.goal("a")["instructions"][0]["delivered_at"].is_null());
        s.run("tick");
        assert_eq!(s.status("a"), "done");
    });
}

#[test]
fn a_worker_gets_what_was_in_the_files_of_the_person() {
    play_on_one_terminal(|s| {
        s.repository();
        s.steps(&json!([
            {"name": "impl", "prompt": "I"},
            {"name": "look", "type": "gate"},
        ]));
        let place = s.existing_work("old");
        for (file, text) in [
            ("p", "Don't \"guess\""),
            ("f", "no `index`"),
            ("c", "take $A"),
        ] {
            fs::write(s.dir().join(file), format!("{text}\n")).unwrap();
        }
        s.run(&format!(
            "adopt a --prompt-file p --steps-file steps.json --branch old --worktree {place} --at look"
        ));
        s.run("reject a --to impl --prompt-file f");
        fs::remove_file(s.dir().join("p")).unwrap();
        s.behave("a", "human");
        s.run("tick");
        let request = s.last_request("a");
        assert!(request.contains("Don't \"guess\""), "{request}");
        assert!(request.contains("no `index`"), "{request}");

        s.run("tick");
        assert_eq!(s.status("a"), "park");
        s.run("continue a --prompt-file c");
        let request = s.last_request("a");
        assert!(request.contains("take $A"), "{request}");
    });
}

#[test]
fn a_goal_waits_at_a_gate_for_a_person() {
    play_on_one_terminal(|s| {
        s.steps(&json!([
            {"name": "design", "prompt": "write a design note"},
            {"name": "review", "type": "gate", "note": "check the design"},
            {"name": "impl", "prompt": "implement it"},
        ]));
        s.run("add a A --steps-file steps.json");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "gate");
        assert_eq!(s.step("a"), "2/3 review");
        assert_eq!(s.prompts("a"), 1, "the worker is asked for nothing");
        assert_eq!(s.notices(), 1);
        assert!(s.run("list").contains("check the design"));

        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "gate", "more rounds change nothing");
    });
}

#[test]
fn a_failed_check_sends_the_reason_and_passes_after_the_fix() {
    play_on_one_terminal(|s| {
        let check = "test -e fixed.txt || { echo 'please create fixed.txt'; exit 10; }";
        s.extension("team/file", check);
        s.steps(&json!([{"name": "impl", "prompt": "I", "checks": ["team/file"]}]));
        s.run("add a A --steps-file steps.json");
        s.run("tick");
        let token = s.goal("a")["token"].clone();

        s.behave("a", "make:fixed.txt");
        s.run("tick");
        assert_eq!(s.status("a"), "running");
        assert!(s.last_request("a").contains("please create fixed.txt"));
        assert_ne!(s.goal("a")["token"], token);

        s.run("tick");
        assert_eq!(s.status("a"), "done");
        assert!(!s.log().contains("ERROR"));
    });
}

#[test]
fn a_terminal_that_does_not_exist_stops_only_its_own_goal() {
    play_on_one_terminal(|s| {
        let why = "a: there is no terminal called nosuch (use one of: herdr rex tmux orca)";
        assert_eq!(s.refused("add a A --backend nosuch").trim_end(), why);
        assert!(
            s.refused("adopt x")
                .contains(" [--backend herdr|rex|tmux|orca] ")
        );
        s.run("add a A");
        s.run("add b B");
        s.edit("a", "backend", json!("nosuch"));
        assert_eq!(s.refused("check").trim_end(), format!("pefleet: {why}"));

        s.run("tick");
        assert_eq!(s.status("a"), "park");
        let reason = &s.goal("a")["park_reason"];
        assert_eq!(*reason, "there is no terminal called nosuch");
        assert_eq!(s.status("b"), "running");
        s.run("tick");
        assert_eq!(s.status("b"), "done");
        s.edit("b", "backend", json!("nosuch"));
        let said = s.refused("check");
        assert!(
            said.contains("b: there is no terminal called nosuch"),
            "{said}"
        );
    });
}

/// The goal at its gate, with a step after that
fn at_a_gate(s: &Scene) {
    s.steps(&json!([
        {"name": "impl", "prompt": "I"},
        {"name": "look", "type": "gate"},
        {"name": "land", "prompt": "L"},
    ]));
    s.run("add a A --steps-file steps.json");
    s.run("tick");
    s.run("tick");
    assert_eq!(s.status("a"), "gate");
}

#[test]
fn a_new_worker_gets_what_a_person_has_said_with_an_approval() {
    play(|s| {
        at_a_gate(s);
        let said = s.run("approve a --tell 'rename it first'");
        assert!(said.contains("gets your text with step 3/3 land"), "{said}");
        s.worker_exits("a");
        s.run("tick");
        assert_eq!(s.step("a"), "3/3 land");
        let request = s.last_request("a");
        assert!(request.contains("rename it first"), "{request}");
        assert!(!s.goal("a")["instructions"][0]["delivered_at"].is_null());
        s.run("tick");
        assert_eq!(s.status("a"), "done");
    });
}

#[test]
fn what_a_person_has_said_with_an_approval_is_sent_again_if_it_did_not_arrive() {
    play(|s| {
        at_a_gate(s);
        fs::write(s.dir().join("remark"), "rename it first\n").unwrap();
        s.run("approve a --prompt-file remark");
        s.behave("a", "nodeliver");
        s.run("tick");
        assert_eq!(s.status("a"), "park");

        s.behave("a", "done");
        s.run("continue a");
        let request = s.last_request("a");
        assert!(request.contains("rename it first"), "{request}");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
    });
}

/// The worker is still in the terminal that the goal had before.
#[test]
fn a_goal_that_loses_its_terminal_does_not_lose_its_worker() {
    play_on_one_terminal(|s| {
        s.run("add a A");
        s.behave("a", "working");
        s.run("tick");
        s.edit("a", "backend", json!("nosuch"));
        s.run("tick");
        assert_eq!(s.status("a"), "running");

        s.edit("a", "started_at", json!(0));
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        let said = s.refused("continue a");
        assert!(
            said.contains("there is no terminal called nosuch"),
            "{said}"
        );
        assert_eq!(s.status("a"), "park");

        s.edit("a", "backend", json!("herdr"));
        s.run("continue a");
        assert_eq!(s.status("a"), "running");
        assert_eq!(s.opened(), 1, "it goes on with the same worker");
    });
}

#[test]
fn a_goal_that_another_one_waits_for_stays_until_that_does_not() {
    play_on_one_terminal(|s| {
        s.run("add a A");
        s.run("add b B --after a");
        let said = s.refused("rm a");
        assert!(said.contains("b comes after a"), "{said}");
        let command = said.trim_end().rsplit("pefleet ").next().unwrap();
        assert_eq!([s.status("a"), s.status("b")], ["pending", "pending"]);

        // What it says helps.
        s.run(command);
        s.run("rm a");
        s.run("add c C");
        s.run("tick");
        assert_eq!(s.status("b"), "running");
    });
}

#[test]
fn a_request_that_is_too_long_parks_its_goal_with_its_size() {
    play(|s| {
        // Longer than what any system takes in an argument. The stand-ins get nothing out of it either.
        let rules = s.home().join("rules");
        fs::create_dir_all(&rules).unwrap();
        fs::write(rules.join("all.md"), "x".repeat(1_200_000)).unwrap();
        s.run("add a A");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        let why = s.goal("a")["park_reason"].as_str().unwrap().to_string();
        assert!(why.contains("he request has 12"), "{why}");
        assert!(
            why.ends_with("Keep the long part in a file, and let the text only name that file"),
            "{why}"
        );
        assert!(why.len() < 400, "{why}");
        assert_eq!(s.prompts("a"), 0);

        fs::write(rules.join("all.md"), "short").unwrap();
        s.run("continue a");
        assert_eq!(s.prompts("a"), 1);
        s.run("tick");
        assert_eq!(s.status("a"), "done");
    });
}

/// It is there from an older version, or a newer one has written it.
#[test]
fn a_goal_with_a_key_that_nobody_knows_goes_on() {
    play_on_one_terminal(|s| {
        s.steps(&json!([{"name": "one", "prompt": "x"}, {"name": "two", "prompt": "x"}]));
        s.run("add a A --steps-file steps.json");
        let mut steps = s.goal("a")["steps"].clone();
        steps[1]["chekcs"] = json!(["tests"]);
        s.edit("a", "steps", steps);
        s.run("add b B --after a");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.step("a"), "2/2 two");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
    });
}

#[test]
fn a_goal_of_a_theme_in_focus_starts_before_one_that_was_added_earlier() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_MAX_PARALLEL", "1");
        s.run("focus inbox");
        s.run("add a A");
        s.run("add b B --theme inbox");
        s.run("tick");
        assert_eq!((&*s.status("a"), &*s.status("b")), ("pending", "running"));
        assert_eq!((s.prompts("a"), s.prompts("b")), (0, 1));
    });
}

/// The file that the first request names for notes
fn file_for_notes(s: &Scene) -> String {
    let request = s.last_request("a");
    let (_, rest) = request.split_once("for the person go into `").unwrap();
    rest.split_once('`').unwrap().0.into()
}

#[test]
fn a_worker_may_write_the_file_for_notes_that_its_request_names() {
    play(|s| {
        s.run("add a A");
        s.behave("a", "working");
        s.run("tick");
        let file = file_for_notes(s);
        assert!(file.ends_with("/goals/a/notes.md"), "{file}");
        let rule = format!("--allowedTools=Edit(/{file})");
        let log = match s.terminal {
            "herdr" => "calls.log".into(),
            other => format!("{other}-calls.log"),
        };
        let calls = fs::read_to_string(s.stage.stub.join(log)).unwrap();
        assert!(calls.contains(&rule), "no {rule} in\n{calls}");
    });
}

#[test]
fn a_goal_can_name_the_pull_request_that_it_works_on() {
    play_on_one_terminal(|s| {
        s.repository();
        let pr = "https://github.invalid/pull/12";
        let refused = s.refused(&format!("add a A --pr {pr}"));
        assert!(refused.contains("--pr needs --branch"), "{refused}");
        let refused = s.refused("add a A --branch feature/x --pr ''");
        assert!(refused.contains("--pr takes one address"), "{refused}");
        let refused = s.refused(&format!("add a A --branch feature/x --pr {pr}"));
        assert!(
            refused.contains("the branch feature/x is not here. Fetch it first, for example: git fetch origin feature/x:feature/x"),
            "{refused}"
        );

        s.git("branch feature/x");
        s.git("remote add origin https://github.invalid/o/r.git");
        s.git("commit -q --allow-empty -m newer");
        s.git("update-ref refs/remotes/origin/feature/x HEAD");
        s.git("branch -q -u origin/feature/x feature/x");
        let refused = s.refused(&format!("add a A --branch feature/x --pr {pr}"));
        assert!(
            refused.contains("the branch feature/x is not where origin/feature/x is"),
            "{refused}"
        );
        s.git("update-ref refs/remotes/origin/feature/x feature/x");
        let refused = s.refused(&format!(
            "add a A --branch feature/x --pr {pr} --pipeline full-pr"
        ));
        assert!(
            refused.contains("a goal with pull_request works on that branch only, so step split cannot have any_branch"),
            "{refused}"
        );
        let queue = fs::read_to_string(s.stage.queue()).unwrap();
        assert!(!queue.contains("pull_request"), "{queue}");

        s.run(&format!(
            "add a A --branch feature/x --pr {pr} --pipeline quick-pr"
        ));
        assert_eq!(s.goal("a")["pull_request"], pr);
    });
}
