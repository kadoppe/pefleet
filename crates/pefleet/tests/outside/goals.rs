//! A goal on its way through its steps: done, parked, at a gate, sent back by a check

use serde_json::json;

use crate::scene::{play, play_on_one_terminal};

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
