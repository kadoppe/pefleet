//! Checks, and what a person or the worker does while one runs

use std::fs;

use pefleet::engine::Failure;
use serde_json::{Value, json};

use super::{Scene, story};
use crate::common::{read, write};

/// One step with these checks
fn checked(checks: &Value) -> Value {
    json!([{"name": "impl", "prompt": "I", "checks": checks}])
}

/// The first step has the check `slow`.
fn two_steps() -> Value {
    json!([{"name": "impl", "prompt": "I", "checks": ["slow"]}, {"name": "two", "prompt": "T"}])
}

const WANTS_FILE: &str = "test -e fixed.txt || { echo 'please create fixed.txt'; exit 10; }";

/// It is still on the screen.
#[test]
fn a_declaration_from_before_the_check_does_not_count_again() {
    story(|s| {
        s.extension("file", WANTS_FILE);
        s.add("a", &checked(&json!(["file"])), "");
        s.run("tick");
        s.behave("a", "silent");
        s.run("tick");
        s.run("tick");
        s.age("a", "idle_since", 5);
        s.run("tick");
        assert_eq!(s.status("a"), "running");
        assert!(s.log().contains("NUDGE a"), "{}", s.log());
    });
}

#[test]
fn a_check_that_fails_again_parks_and_accept_runs_it() {
    story(|s| {
        s.extension("team/file", WANTS_FILE);
        s.add("a", &checked(&json!(["team/file"])), "");
        for _ in 0..3 {
            s.run("tick");
        }
        let why = "the check team/file still fails: please create fixed.txt";
        assert_eq!(s.reason("a").trim_end(), why);
        s.run("tick");
        let ready = &s.goal("a")["done_ready_at"];
        assert!(ready.is_null(), "nobody is told that it is ready");

        assert!(s.refused("accept a").contains("please create fixed.txt"));
        assert_eq!(s.status("a"), "park");
        write(&s.stage.dir.join("fixed.txt"), "");
        s.run("accept a");
        assert_eq!(s.status("a"), "done");
    });
}

#[test]
fn a_warning_lets_the_goal_pass_until_the_next_attempt() {
    story(|s| {
        s.extension("team/file", WANTS_FILE);
        let steps = json!([
            {"name": "impl", "prompt": "I", "checks": [{"run": "team/file", "on_fail": "warn"}]},
            {"name": "look", "type": "gate"},
        ]);
        s.add("a", &steps, "");
        for _ in 0..3 {
            s.run("tick");
        }
        assert_eq!(s.status("a"), "gate");
        let warnings = &s.goal("a")["warnings"];
        assert_eq!(warnings[0]["text"], "please create fixed.txt");
        s.run("reject a again");
        s.run("tick");
        let warnings = &s.goal("a")["warnings"];
        assert!(warnings.as_array().is_none_or(Vec::is_empty), "{warnings}");
    });
}

#[test]
fn a_long_message_is_shortened_for_the_person() {
    story(|s| {
        let lines = r#"for i in 1 2 3 4 5 6 7 8 9 10; do printf "%0100d\n" "$i"; done; exit 20"#;
        s.extension("long", lines);
        s.add("a", &checked(&json!(["long"])), "");
        s.run("tick");
        s.run("tick");
        let reason = s.reason("a");
        assert!(reason.len() < 400, "too long for a notification: {reason}");
        let whole = read(&s.home().join("extension-logs/a.long.out"));
        assert_eq!(whole.lines().count(), 10);
    });
}

#[test]
fn every_check_has_its_own_try_and_all_run_again_after_a_fix() {
    story(|s| {
        s.extension("team/file", WANTS_FILE);
        let second = r#"echo run >> "$PEFLEET_GOAL_STATE/second"
test -e fixed.txt && test -e more.txt || { echo "please create more.txt"; exit 10; }"#;
        s.extension("second", second);
        s.add("a", &checked(&json!(["team/file", "second"])), "");
        s.run("tick");
        s.behave("a", "make:fixed.txt");
        s.run("tick");
        assert!(!s.home().join("goals/a/second").exists());
        s.behave("a", "make:more.txt");
        s.run("tick");
        assert!(s.last_request("a").contains("please create more.txt"));
        s.run("tick");
        assert_eq!(s.status("a"), "done");
    });
}

/// The checks before it have passed, and what they have said is known.
#[test]
fn only_the_check_that_could_not_answer_is_asked_again() {
    story(|s| {
        let runs = |name: &str| read(&s.home().join("goals/a").join(name)).lines().count();
        s.extension("first", r#"echo run >> "$PEFLEET_GOAL_STATE/first""#);
        s.extension("team/file", WANTS_FILE);
        let later = r#"echo run >> "$PEFLEET_GOAL_STATE/later"
test -e "$PEFLEET_HOME/ready" || exit 30"#;
        s.extension("later", later);
        let warns = json!({"run": "team/file", "on_fail": "warn"});
        s.add(
            "a",
            &checked(&json!(["first", warns, "later", "first"])),
            "",
        );
        s.run("tick");
        // The worker is asked for the file, and declares completion without it.
        s.run("tick");
        assert_eq!((runs("first"), runs("later")), (1, 0));
        for asked in 1..=3 {
            s.run("tick");
            assert_eq!(s.status("a"), "running", "{}", s.log());
            assert_eq!((runs("first"), runs("later")), (2, asked));
            let warnings = &s.goal("a")["warnings"];
            assert_eq!(warnings.as_array().map(Vec::len), Some(1), "{warnings}");
        }
        write(&s.home().join("ready"), "");
        s.run("tick");
        assert_eq!(s.status("a"), "done", "{}", s.log());
        assert_eq!((runs("first"), runs("later")), (3, 4));
    });
}

// --- Decisions made while a check runs ---------------------------------------------

#[test]
fn done_during_a_check_stands() {
    for end in [
        "exit 0",
        "echo no; exit 10",
        "echo no; exit 20",
        "exit 30",
        "exit 1",
    ] {
        story(|s| {
            s.slow_check(end);
            s.add("a", &two_steps(), "");
            s.run("tick");
            s.during_check("tick", || s.run("done a")).unwrap();
            assert_eq!(s.status("a"), "done", "after {end}");
            assert!(s.goal("a")["step"].is_null(), "after {end}");
            assert_eq!(s.prompts("a"), 1, "nothing more is sent after {end}");
        });
    }
}

/// Bring the goal `a`, which works in the directory `sub`, to a gate that `slow` watches.
fn watched_by_slow(s: &Scene) {
    fs::create_dir(s.stage.dir.join("sub")).unwrap();
    s.slow_check("exit 1");
    let gate = json!({"name": "look", "type": "gate", "watch": ["slow"]});
    s.add(
        "a",
        &json!([{"name": "impl", "prompt": "I"}, gate]),
        "--cwd sub",
    );
    s.run("tick");
}

#[test]
fn done_while_a_watcher_runs_leaves_nothing_for_the_person() {
    story(|s| {
        watched_by_slow(s);
        s.during_check("tick", || s.run("done a")).unwrap();
        assert_eq!(s.status("a"), "done");
        assert!(s.goal("a")["watching"].is_null(), "{}", s.log());
        assert!(!s.log().contains("WATCH a"), "{}", s.log());
    });
}

/// Nobody can do anything about the answer any more.
#[test]
fn the_directory_of_a_done_goal_goes_while_a_watcher_runs() {
    story(|s| {
        watched_by_slow(s);
        s.during_check("tick", || s.run("done a")).unwrap();
        s.age("a", "watched_at", 1000);
        let remove = || fs::remove_dir(s.stage.dir.join("sub")).unwrap();
        s.during_check("tick", remove).unwrap();
        assert!(s.goal("a")["watching"].is_null(), "{}", s.log());
        assert!(!s.log().contains("WATCH a"), "{}", s.log());
    });
}

#[test]
fn reset_during_a_check_starts_over() {
    story(|s| {
        s.slow_check("exit 0");
        s.add("a", &two_steps(), "");
        s.run("tick");
        s.during_check("tick", || s.run("reset a")).unwrap();
        assert!(s.goal("a")["step"].is_null(), "still at the first step");
    });
}

#[test]
fn done_during_accept_stands() {
    story(|s| {
        s.extension("slow", "exit 20");
        s.add("a", &two_steps(), "");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        s.slow_check("exit 0");
        let accepted = s.during_check("accept a", || s.run("done a"));
        let Err(Failure::Told(why)) = accepted else {
            panic!("the later decision counts: {accepted:?}")
        };
        assert!(why.contains("a changed in the meantime"), "{why}");
        assert_eq!(s.status("a"), "done");
    });
}

#[test]
fn a_done_goal_keeps_its_resources_until_its_check_has_ended() {
    story(|s| {
        s.slow_check("exit 0");
        s.add("a", &two_steps(), "--resources db");
        s.run("tick");
        s.run("add b B --resources db");
        let other = || {
            s.run("done a");
            assert_eq!(s.status("a"), "done");
            s.run("tick");
            assert_eq!(s.status("b"), "pending", "the check of a still uses it");
            assert!(s.refused("rm a").contains("still runs"));
            assert_eq!(s.status("a"), "done");
        };
        s.during_check("tick", other).unwrap();
        assert!(s.goal("a")["check_run"].is_null());
        assert_eq!(s.status("b"), "running", "it is free now");
    });
}

#[test]
fn a_worker_that_asks_for_a_person_during_a_check_stops_the_goal() {
    story(|s| {
        s.slow_check("exit 0");
        s.add("a", &two_steps(), "");
        s.run("tick");
        let ask = || {
            let token = s.goal("a")["token"].as_str().unwrap().to_string();
            let screen = s.stage.stub.join("out/pf-a");
            let asked = format!("⏺ PEFLEET_NEED_HUMAN: {token} the numbers are wrong\n");
            write(&screen, &(read(&screen) + &asked));
        };
        s.during_check("tick", ask).unwrap();
        assert!(s.reason("a").contains("the numbers are wrong"));
        assert!(s.goal("a")["step"].is_null());
    });
}

#[test]
fn a_finished_question_vetoes_a_check_even_if_the_screen_still_says_done() {
    story(|s| {
        s.slow_check("exit 0");
        s.add("a", &two_steps(), "");
        s.run("tick");
        let ask = || {
            s.stage.agent("pf-a", "working 50");
            let question = format!("PEFLEET_NEED_HUMAN: {} which file?", s.token("a"));
            s.transcript("a", 1, |session| {
                session
                    .answers(0, "t", json!({"backgroundTaskId":"b1"}))
                    .says(1, &question)
                    .has(json!({"type":"system","subtype":"turn_duration"}))
            });
        };
        s.during_check("tick", ask).unwrap();
        assert_eq!(s.status("a"), "park", "{}", s.log());
        assert!(s.reason("a").contains("which file?"));
        assert_eq!(s.prompts("a"), 1);
    });
}

#[test]
fn what_a_check_did_is_in_the_log_although_its_goal_is_done() {
    story(|s| {
        s.slow_check("echo 'moved it'");
        s.add("a", &two_steps(), "");
        s.run("tick");
        s.during_check("tick", || s.run("done a")).unwrap();
        let said = |id| {
            let line = format!("CHECK {id}: slow: moved it");
            s.log().matches(&line).count()
        };
        assert_eq!(said("a"), 1, "{}", s.log());

        s.extension("slow", "exit 20");
        s.add("b", &two_steps(), "");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("b"), "park");
        s.slow_check("echo 'moved it'");
        let _ = s.during_check("accept b", || s.run("done b"));
        assert_eq!(s.status("b"), "done");
        assert!(s.goal("b")["step"].is_null());
        assert_eq!(said("b"), 1, "{}", s.log());
    });
}

#[test]
fn done_during_a_check_warns_about_a_busy_worker() {
    story(|s| {
        s.slow_check("exit 0");
        s.add("a", &two_steps(), "--resources db");
        s.run("tick");
        let finish = || {
            s.stage.agent("pf-a", "working 50");
            s.run("done a");
        };
        s.during_check("tick", finish).unwrap();
        let warning = "WARN a: its worker pf-a is still working, but these resources will be free when the check slow has ended: db. Stop";
        assert!(s.log().contains(warning), "{}", s.log());
    });
}

// --- What the answer of a check stands for -----------------------------------------

/// The answer is about the commit that was checked.
#[test]
fn a_check_runs_again_if_the_work_changes_and_parks_the_third_time() {
    story(|s| {
        s.repository();
        let commits =
            r#"echo run >> "$PEFLEET_GOAL_STATE/runs"; git commit -q --allow-empty -m more"#;
        s.extension("commits", commits);
        s.add("a", &checked(&json!(["commits"])), "--cwd repo");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "running", "{}", s.log());
        assert_eq!(s.goal("a")["check_moves"], 1);
        assert!(
            s.log().contains("has changed while it was checked"),
            "{}",
            s.log()
        );
        s.run("tick");
        assert_eq!(s.status("a"), "running", "{}", s.log());
        s.run("tick");
        assert!(s.reason("a").contains("changed 3 times"), "{}", s.log());
        let runs = read(&s.home().join("goals/a/runs"));
        assert_eq!(runs.lines().count(), 3);
        let why = s.refused("accept a");
        assert!(why.contains("has changed while it was checked"), "{why}");
        assert_eq!(s.status("a"), "park");
    });
}

#[test]
fn what_a_check_leaves_uncommitted_is_logged() {
    story(|s| {
        s.repository();
        s.extension("reports", "echo report > report.txt");
        s.add("a", &checked(&json!(["reports"])), "--cwd repo");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "done", "{}", s.log());
        assert!(
            s.log().contains("WARN a: after the check reports"),
            "{}",
            s.log()
        );
    });
}
