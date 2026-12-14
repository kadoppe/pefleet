//! A goal on its way through its steps: done, parked, at a gate, sent back by a check

use std::fs;

use serde_json::json;

use crate::scene::{Scene, play, play_on_one_terminal};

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
