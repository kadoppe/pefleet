//! A goal on its way through its steps: done, parked, at a gate, sent back by a check

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::symlink;
use std::thread::sleep;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::common::{read, root, script, within, write};
use crate::scene::{Scene, play, play_on_one_terminal, play_only_on, under_test};

#[test]
fn add_waits_for_the_owner_of_the_lock_and_recovers_a_dead_owners_lock() {
    play_on_one_terminal(|s| {
        let lock = s.home().join("queue.json.lock");
        let pid = lock.join("pid");
        fs::create_dir(&lock).unwrap();
        let mut add = s.in_background("add a A");
        // The owner may still be writing its PID. Give add time to try again in both cases.
        let owner = format!("{}\n", std::process::id());
        for known in [false, true] {
            if known {
                write(&pid, &owner);
            }
            assert!(!within(Duration::from_secs(1), || !add.is_running()));
            let queue: Value = serde_json::from_str(&read(&s.stage.queue())).unwrap();
            assert_eq!(queue["goals"], json!([]));
            assert!(lock.is_dir());
        }
        assert_eq!(read(&pid), owner);
        fs::remove_dir_all(&lock).unwrap();
        assert_eq!(add.ends(), Some(0));
        assert_eq!(s.status("a"), "pending");
        assert!(!lock.exists());

        write(&pid, &format!("{}\n", add.pid()));
        s.run("add b B");
        assert_eq!(s.status("b"), "pending");
        assert!(!lock.exists());
    });
}

#[test]
fn a_worker_that_disappears_leaves_its_goal_parked() {
    play(|s| {
        s.run("add a A");
        s.behave("a", "working");
        s.run("tick");
        assert_eq!(s.status("a"), "running");
        s.worker_exits("a");
        s.run("tick");
        assert_eq!(s.status("a"), "park", "{}", s.log());
    });
}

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
        let reason = s.goal("a")["park_reason"].to_string();
        assert!(reason.contains("please choose an approach"), "{reason}");
        assert_eq!(s.notices(), 1, "{}", s.log());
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
fn a_worker_is_told_where_to_keep_findings_after_tidy() {
    play_on_one_terminal(|s| {
        s.repository();
        s.run("add a A");
        s.run("tick");
        let request = s.last_request("a");
        let notes = s.goal_dir("a").join("notes.md");
        let rule = format!(
            "for the person go into `{}`. Append lasting findings",
            notes.display()
        );
        assert!(request.contains(&rule), "{request}");
        assert!(
            request.contains("Keep these notes outside the repository"),
            "{request}"
        );
    });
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

/// The request on the screen has the words of a declaration in it, and each terminal reads the screen in its own way.
#[test]
fn a_worker_that_says_nothing_is_nudged_once_and_then_parked() {
    play(|s| {
        s.run("add a A");
        s.behave("a", "silent");
        s.run("tick");
        s.run("tick");
        assert!(s.screen("a").contains("PEFLEET_DONE"), "{}", s.screen("a"));
        assert_eq!(s.status("a"), "running", "the request is no declaration");

        sleep(Duration::from_secs(1));
        s.run("tick");
        assert_eq!(s.status("a"), "running");
        assert_eq!(s.prompts("a"), 2, "one nudge");
        s.run("tick");
        sleep(Duration::from_secs(1));
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        assert_eq!(s.prompts("a"), 2, "only one nudge");
        let reason = s.goal("a")["park_reason"].to_string();
        assert!(reason.contains("stalled"), "{reason}");
    });
}

/// A goal whose next step cannot begin is parked on purpose. Only the log would show that the round took this for a crash.
#[track_caller]
fn parked_at_the_next_step(s: &Scene, id: &str, why: &str) {
    assert_eq!(s.status(id), "park");
    assert_eq!(s.step(id), "2/2 impl");
    let reason = s.goal(id)["park_reason"].to_string();
    assert!(reason.contains(why), "{reason}");
    let log = s.log();
    assert!(log.contains(&format!("PARK {id}: {why}")), "{log}");
    assert!(!log.contains("ERROR") && !log.contains("crash"), "{log}");
}

/// Under tmux and in Orca, a request that did not seem to arrive may have been typed all the same, so it is sent once.
#[test]
fn a_request_that_does_not_arrive_is_sent_again_only_where_it_cannot_have_been_typed() {
    play(|s| {
        let again = matches!(s.terminal, "herdr" | "rex");
        s.run("add a A");
        s.behave("a", "nodeliver");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        assert_eq!(s.prompts("a"), if again { 2 } else { 1 }, "{}", s.log());

        // The request for the next step
        let prompts = s.home().join("prompts");
        fs::create_dir_all(&prompts).unwrap();
        fs::write(prompts.join("later.md"), "do it\n").unwrap();
        s.steps(&json!([
            {"name": "plan", "prompt": "P"},
            {"name": "impl", "prompt_file": "later.md"},
        ]));
        s.behave("b", "working");
        s.run("add b B --steps-file steps.json");
        s.run("tick");
        assert_eq!(s.status("b"), "running");
        s.finish("b");
        s.behave("b", "nodeliver");
        s.run("tick");
        let why = match again {
            true => "cannot confirm that the prompt arrived (sent twice)",
            false => "cannot confirm that the prompt arrived (not sent again",
        };
        parked_at_the_next_step(s, "b", why);
        assert_eq!(s.prompts("b"), if again { 3 } else { 2 });
    });
}

#[test]
fn an_agent_that_stops_at_a_dialog_as_it_starts_is_not_started_again() {
    play(|s| {
        s.run("add a A");
        s.behave("a", "start-blocked");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        assert_eq!((s.starts("a"), s.prompts("a")), (1, 0), "{}", s.log());

        // The second worker of a goal: the first one ends while the round decides about its step.
        let agent = s.stage.stub.join("agents/pf-b");
        s.extension("leave", &format!("rm '{}'", agent.display()));
        s.steps(&json!([
            {"name": "plan", "prompt": "P", "checks": ["leave"]},
            {"name": "impl", "prompt": "I"},
        ]));
        s.run("add b B --steps-file steps.json");
        s.run("tick");
        assert_eq!(s.status("b"), "running");
        s.behave("b", "start-blocked");
        s.run("tick");
        let why = "the agent stopped at a dialog right after it started";
        parked_at_the_next_step(s, "b", why);
        assert_eq!((s.starts("b"), s.prompts("b")), (2, 1), "{}", s.log());
    });
}

#[test]
fn an_agent_that_asks_whether_to_trust_the_folder_says_what_to_do() {
    play(|s| {
        s.run("add a A");
        s.behave("a", "start-trust");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        let asked = "the agent asks whether to trust the folder and its repository. Claude Code asks that once for each repository";
        let what = "If you trust it, say so in the worker's terminal";
        let list = s.run("list");
        assert!(list.contains(asked) && list.contains(what), "{list}");
        assert!(list.contains("and then use continue"), "{list}");
        // What inbox and top show
        let state: Value = serde_json::from_str(&s.run("state")).unwrap();
        let need = state["goals"][0]["needs_person"]["text"].to_string();
        assert!(need.contains(asked) && need.contains(what), "{need}");
        assert_eq!((s.starts("a"), s.prompts("a")), (1, 0), "{}", s.log());
    });
}

/// Its agent may not trust that repository yet. Goals that have left the queue are not known.
#[test]
fn the_first_goal_in_another_repository_is_told_that_its_agent_may_ask() {
    play_on_one_terminal(|s| {
        s.repository();
        let warning = "is the first goal of this queue in";
        assert!(!s.run("add a A").contains(warning));
        s.git("clone -q . ../other");
        let said = s.run("add b B --cwd ../other");
        assert!(said.contains(&format!("b {warning} ")), "{said}");
        assert!(
            said.contains("other. If its agent does not trust that folder yet"),
            "{said}"
        );
        assert_eq!(s.status("b"), "pending", "it is added all the same");
        let said = s.run("add c C --cwd ../other");
        assert!(!said.contains(warning), "{said}");
    });
}

/// The tokens that the worker of a goal has got
fn tokens(s: &Scene, id: &str) -> BTreeSet<String> {
    let screen = s.screen(id);
    let before = format!("`{id}` and `");
    let after = screen.split(&before).skip(1);
    let token = |rest: &str| rest.chars().take_while(char::is_ascii_hexdigit).collect();
    after.map(token).collect()
}

#[test]
fn the_steps_of_a_goal_go_to_one_worker_one_after_the_other() {
    play(|s| {
        s.steps(&json!([
            {"name": "design", "prompt": "write a design note"},
            {"name": "impl", "prompt": "implement it"},
            {"name": "docs", "prompt": "write the usage guide"},
        ]));
        s.run("add a 'build the search feature' --steps-file steps.json");
        s.run("tick");
        assert_eq!(s.status("a"), "running");
        assert_eq!(s.step("a"), "1/3 design");
        let request = s.last_request("a");
        for part in [
            "build the search feature",
            "write a design note",
            "1/3 design",
        ] {
            assert!(request.contains(part), "no {part:?} in {request}");
        }

        s.run("tick");
        assert_eq!(
            s.status("a"),
            "running",
            "the next step begins in the same round"
        );
        assert_eq!(s.step("a"), "2/3 impl");
        assert!(s.run("list").contains("2/3 impl"));
        s.run("tick");
        assert_eq!(s.step("a"), "3/3 docs");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
        assert_eq!(
            (s.prompts("a"), s.starts("a")),
            (3, 1),
            "one worker for all"
        );
        assert_eq!(tokens(s, "a").len(), 3, "a new token for every step");
    });
}

/// How often the log warns that a worker is busy although its resources are free
fn busy_warnings(s: &Scene) -> usize {
    let log = s.log();
    let warnings = log.lines().filter(|line| line.contains(" WARN "));
    warnings
        .filter(|line| line.contains("resources are free now"))
        .count()
}

/// Each driver has a time limit of its own for the question whether the worker is busy.
#[test]
fn a_terminal_that_does_not_answer_keeps_nobody_from_marking_a_goal_done() {
    play(|s| {
        s.run("add a A --resources db");
        s.behave("a", "working");
        s.run("tick");
        let (terminal, asked) = (s.stage.dir.join("terminal"), s.stage.dir.join("asked"));
        let hangs = format!("touch '{}'; exec sleep 20", asked.display());
        let variables = [
            "PEFLEET_HERDR",
            "PEFLEET_REX",
            "PEFLEET_TMUX",
            "PEFLEET_ORCA",
        ];
        for how in ["exit 1", &hangs] {
            script(&terminal, &format!("#!/usr/bin/env bash\n{how}\n"));
            s.edit("a", "status", json!("running"));
            for variable in variables {
                s.set(variable, terminal.to_str().unwrap());
            }
            let began = Instant::now();
            let said = s.run("done a");
            assert!(
                began.elapsed() < Duration::from_secs(10),
                "it waits for the terminal"
            );
            for variable in variables {
                s.forget(variable);
            }
            assert_eq!(s.status("a"), "done");
            assert_eq!(busy_warnings(s), 0, "{}", s.log());
            let more = said.lines().filter(|line| !line.contains("MARK a"));
            assert_eq!(
                more.collect::<Vec<_>>(),
                [] as [&str; 0],
                "nothing else is said"
            );
        }
        assert!(asked.exists(), "the terminal was asked");
        s.edit("a", "status", json!("running"));
        s.run("done a");
        assert_eq!(busy_warnings(s), 1, "with an answer there is a warning");
    });
}

/// The processes of a place come from each terminal in another way.
#[test]
fn a_worker_that_waits_for_a_command_is_not_stalled_until_the_command_has_ended() {
    play(|s| {
        s.set("PEFLEET_STALL_SECS", "600");
        s.run("add a A");
        s.behave("a", "working");
        s.run("tick");
        s.began_long_ago("a");
        s.waits_for_tool("a", "Bash", 700);
        let pane = s.goal("a")["pane"].as_str().unwrap().to_string();
        s.stage.processes(&pane, Some("S"));
        s.run("tick");
        s.run("tick");
        let goal = s.goal("a");
        assert_eq!(goal["status"], "running");
        assert_eq!(s.prompts("a"), 1, "no nudge while it waits for a command");
        assert_eq!(goal["nudges"].as_u64().unwrap_or(0), 0);
        assert_eq!(goal["command_wait"], "Bash", "the queue says which tool");
        let list = s.run("list");
        let row = list.lines().find(|line| line.starts_with("a ")).unwrap();
        assert!(row.contains("waiting for a command (Bash)"), "{list}");
        let waits = s
            .log()
            .matches("the worker is waiting for a command")
            .count();
        assert_eq!(waits, 1, "logged once");

        // The only process of the command has ended.
        s.stage.processes(&pane, Some("Z"));
        s.run("tick");
        assert_eq!(s.prompts("a"), 2, "{}", s.log());
    });
}

/// Without what runs in its place, a worker does not count as waiting for a command. Herdr has to say also who would read
/// the nudge, so it sends nothing then. The others do.
#[test]
fn a_worker_whose_processes_nobody_can_see_does_not_wait_for_a_command() {
    play(|s| {
        s.set("PEFLEET_STALL_SECS", "600");
        s.set("PEFLEET_MAX_PARALLEL", "3");
        for id in ["a", "b", "c"] {
            s.run(&format!("add {id} {}", id.to_uppercase()));
            s.behave(id, "working");
        }
        s.run("tick");
        for id in ["a", "b", "c"] {
            s.began_long_ago(id);
            s.waits_for_tool(id, "Bash", 700);
        }
        let pane = |id| s.goal(id)["pane"].as_str().unwrap().to_string();
        // a: the terminal knows nothing of its place.
        s.stage.processes(&pane("b"), Some("S"));
        if s.terminal == "herdr" {
            write(&s.stage.stub.join("procinfo").join(pane("a")), "none\n");
        }
        // c waits for its command, until the list of processes is gone.
        write(&s.stage.stub.join("procinfo").join(pane("c")), "100\n");
        s.run("tick");
        if s.terminal == "herdr" {
            assert_eq!(s.prompts("a"), 1);
            let reason = s.goal("a")["park_reason"].to_string();
            assert!(reason.contains("the terminal does not answer"), "{reason}");
        } else {
            assert_eq!(s.prompts("a"), 2, "{}", s.log());
        }
        assert_eq!(s.prompts("b"), 1, "the others are still told apart");

        assert_eq!(s.prompts("c"), 1, "{}", s.log());

        // c: there is no list of processes.
        s.set("PEFLEET_PS", "/nonexistent/ps");
        if let Some(at) = s.goal("a")["nudged_at"].as_i64() {
            s.edit("a", "nudged_at", json!(at - 100_000));
        }
        s.run("tick");
        // Herdr needs the list also to see whether the agent reads what is typed, so it sends nothing and says why. Orca
        // finds its agents through the list, so it does not know what the worker does, and nothing is decided yet.
        match s.terminal {
            "herdr" => {
                let reason = s.goal("c")["park_reason"].to_string();
                assert!(
                    reason.contains("see whether `ps` and `stty` work"),
                    "{reason}"
                );
            }
            "orca" => assert_eq!(s.status("c"), "running"),
            _ => {}
        }
        let sent = if matches!(s.terminal, "herdr" | "orca") {
            1
        } else {
            2
        };
        assert_eq!(s.prompts("c"), sent, "{}", s.log());
    });
}

/// The home goes into what each terminal is told to start.
#[test]
fn a_home_with_a_blank_and_an_ampersand_in_its_path_works() {
    play(|s| {
        s.repository();
        let home = s.stage.dir.join("a & b").join("state");
        s.set("PEFLEET_HOME", home.to_str().unwrap());
        s.run("init");
        s.steps(&json!([
            {"name": "x", "prompt": "x", "done_when": {"artifacts": ["{{state}}/a.md"]}},
        ]));
        s.run("add a A --steps-file steps.json");
        s.run("tick");
        write(&home.join("goals/a/a.md"), "");
        s.run("tick");
        let queue: Value = serde_json::from_str(&read(&home.join("queue.json"))).unwrap();
        assert_eq!(queue["goals"][0]["status"], "done", "{queue}");
        let log = read(&home.join("pefleet.log"));
        assert!(!log.contains("crashed"), "{log}");
    });
}

#[test]
fn a_worker_stays_in_rex_when_the_default_changes() {
    play_only_on("rex", |s| {
        s.run("add a A");
        s.run("tick");
        assert_eq!(s.goal("a")["backend"], "rex");
        let before = s.stage.count("rex-calls.log", "capture ");
        s.set("PEFLEET_BACKEND", "herdr");
        s.run("tick");
        assert!(s.stage.count("rex-calls.log", "capture ") > before);
        assert_eq!(s.status("a"), "done", "{}", s.log());
    });
}

#[test]
fn tmux_needs_claude_code_without_settings_of_its_own() {
    play_only_on("tmux", |s| {
        s.set("PEFLEET_BACKEND", "herdr");
        s.set("PEFLEET_AGENT_KIND", "codex");
        let why = s.refused("add a A --backend tmux");
        assert!(
            why.contains("a: workers in tmux need Claude Code, which tells pefleet what it does, and not codex"),
            "{why}"
        );
        let queue: Value = serde_json::from_str(&read(&s.stage.queue())).unwrap();
        assert_eq!(queue["goals"], json!([]));
        s.run("add a A --backend herdr");
        s.set("PEFLEET_AGENT_KIND", "claude");
        let why = s.refused("add b B --backend tmux --agent-args '--settings mine.json'");
        assert!(why.contains("cannot have --settings"), "{why}");

        // Somebody changed the queue by hand after add.
        s.edit("a", "backend", json!("tmux"));
        s.edit("a", "agent_args", json!("--settings=x"));
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        let reason = s.goal("a")["park_reason"].to_string();
        assert!(reason.contains("cannot have --settings"), "{reason}");
        assert_eq!(s.opened(), 0);
    });
}

#[test]
fn goals_on_two_terminals_run_side_by_side() {
    play_only_on("herdr", |s| {
        s.run("add a A");
        s.run("add b B --backend rex");
        s.run("tick");
        assert_eq!(s.stage.count("calls.log", "workspace create"), 1);
        assert_eq!(s.stage.count("rex-calls.log", "new pefleet:b"), 1);
        let b = s.goal("b");
        assert_eq!(
            (&b["workspace"], &b["pane"]),
            (&json!("session:2"), &json!("block:2"))
        );
        s.run("tick");
        assert_eq!((&*s.status("a"), &*s.status("b")), ("done", "done"));
    });
}

/// What the worker says itself counts, and its directory goes away with the goal. The hooks call pefleet by the name that
/// it was called by, which an update replaces, and may remove what is behind it.
#[test]
fn a_worker_in_tmux_reports_by_itself() {
    play_only_on("tmux", |s| {
        let link = s.stage.dir.join("link");
        symlink(under_test(), &link).unwrap();
        s.call_by(&link);
        s.run("add a A");
        s.run("tick");
        let place = s.goal("a")["workspace"].as_str().unwrap().to_string();
        let (server, rest) = place.split_once(':').unwrap();
        let (name, launch) = rest.split_once(':').unwrap();
        let hex = server.strip_prefix("pefleet-").unwrap();
        assert!(
            hex.len() == 8 && hex.chars().all(|c| c.is_ascii_hexdigit()),
            "{place}"
        );
        assert_eq!(name, "pf-a");
        let (left, right) = launch.split_once('-').unwrap();
        let digits = |part: &str| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit());
        assert!(digits(left) && digits(right), "{place}");
        let tmux = root().join("tests/fake-tmux");
        let look = format!(
            "INFO a: to look at the worker: {} -L {server} -f /dev/null attach -t '=pf-a'",
            tmux.display()
        );
        assert!(s.log().contains(&look), "{}", s.log());

        // The screen has lost the declaration.
        write(&s.stage.stub.join("out/pf-a"), "nothing\n");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
        let worker = s.home().join("workers/a").join(launch);
        assert!(!read(&worker.join("events.jsonl")).is_empty());
        let settings: Value = serde_json::from_str(&read(&worker.join("settings.json"))).unwrap();
        let command = &settings["hooks"]["Stop"][0]["hooks"][0]["command"];
        assert_eq!(*command, json!(link.to_str().unwrap()));
        s.run("rm a");
        assert!(!s.home().join("workers/a").exists());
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

#[test]
fn tell_records_instructions_and_sends_them_to_the_current_worker() {
    play(|s| {
        s.run("add a A");
        s.refused("tell a early");
        s.behave("a", "working");
        s.run("tick");
        let before = s.goal("a");
        let notes = s.goal_dir("a").join("notes.md");
        fs::create_dir_all(notes.parent().unwrap()).unwrap();
        fs::write(&notes, "Earlier findings").unwrap();
        s.refused("tell a wrong --to main");
        s.refused("tell a '  '");
        s.run("tell a 'Check the archive too'");
        assert!(s.last_request("a").contains("Check the archive too"));
        let saved = read(&notes);
        assert!(saved.starts_with("Earlier findings"));
        assert_eq!(saved.matches("Check the archive too").count(), 1);
        assert_eq!(s.goal("a"), before);
        s.worker_exits("a");
        s.refused("tell a late");
        assert_eq!(s.status("a"), "running");
    });
}

#[test]
fn tell_reopens_done_work_only_at_a_named_work_step() {
    play_on_one_terminal(|s| {
        s.steps(&json!([
            {"name":"write","prompt":"write it"},
            {"name":"check","prompt":"check it"},
            {"name":"look","type":"gate"}
        ]));
        s.run("add a A --steps-file steps.json");
        s.run("tick");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "gate");
        s.refused("tell a more --to check");
        s.run("approve a");
        assert_eq!(s.status("a"), "done");
        s.refused("tell a more");
        s.refused("tell a more --to look");
        s.refused("tell a more --to missing");
        s.refused("reject a more --to check");
        fs::write(s.dir().join("extra"), "Check the archive too").unwrap();
        s.run("tell a --to check --prompt-file extra");
        assert_eq!(s.status("a"), "waiting");
        assert_eq!(s.goal("a")["step"], 1);
        assert_eq!(s.goal("a")["feedback"][0]["text"], "Check the archive too");
        s.run("tick");
        assert!(s.last_request("a").contains("Check the archive too"));
        s.run("tick");
        assert_eq!(s.status("a"), "gate");
    });
}

#[test]
fn tell_cannot_append_through_a_link_or_send_without_a_record() {
    play_on_one_terminal(|s| {
        s.run("add a A");
        s.behave("a", "working");
        s.run("tick");
        let dir = s.goal_dir("a");
        fs::create_dir_all(&dir).unwrap();
        let target = s.dir().join("other");
        fs::write(&target, "private").unwrap();
        symlink(&target, dir.join("notes.md")).unwrap();
        assert!(s.refused("tell a more").contains("notes.md"));
        assert_eq!(read(&target), "private");
        assert_eq!(s.prompts("a"), 1);
    });
}

#[test]
fn tell_does_not_take_an_already_busy_worker_as_proof_of_delivery() {
    play(|s| {
        s.run("add a A");
        s.behave("a", "working");
        s.run("tick");
        s.behave("a", "nodeliver");
        let why = s.refused("tell a extra");
        assert!(why.contains("recorded in the notes"), "{why}");
        assert_eq!(s.status("a"), "running");
        assert!(!s.last_request("a").contains("extra"));
        assert!(read(&s.goal_dir("a").join("notes.md")).contains("extra"));
    });
}

#[test]
fn tell_serializes_additions_and_checks_the_goal_after_waiting_for_the_terminal() {
    play_only_on("herdr", |s| {
        s.run("add a A");
        s.behave("a", "working");
        s.run("tick");
        let wrapper = s.dir().join("slow");
        let notes = s.goal_dir("a").join("notes.md");
        let waiting = s.dir().join("waiting");
        let resume = s.dir().join("resume");
        script(
            &wrapper,
            &format!(
                r#"#!/usr/bin/env bash
if [ "$1 $2" = 'agent get' ] && [ -f '{}' ]; then
  touch '{}'
  for ((i=0; i<500; i++)); do
    [ ! -f '{}' ] || break
    sleep 0.02
  done
fi
exec '{}' "$@""#,
                notes.display(),
                waiting.display(),
                resume.display(),
                root().join("tests/fake-herdr").display()
            ),
        );
        s.set("PEFLEET_HERDR", wrapper.to_str().unwrap());
        let mut first = s.in_background("tell a first");
        s.wait_until("the terminal is being asked", || waiting.exists());
        s.forget("PEFLEET_HERDR");
        let second = s.try_run("tell a second");
        s.run("done a");
        fs::write(resume, "").unwrap();
        assert_eq!(first.ends(), Some(1));
        assert_eq!(second, Some(1));
        assert_eq!(s.prompts("a"), 1);
        assert!(!read(&notes).contains("second"));
    });
}
