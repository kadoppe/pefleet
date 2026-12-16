//! An update from an older release, with its real program. `PEFLEET_BEFORE` is the path of that one, and without it, these
//! tests pass without testing anything. CI names the newest release, and 0.10.0 for people
//! who skip versions. So before `update()`, a test can use only what 0.10.0 has.
//!
//! The older program meets the stand-ins of today. `tests/upgrade.rs` has a queue of
//! `pefleet.sh`, from before 0.4.0.

use serde_json::json;

use crate::scene::{Scene, play_with_update};

/// Work, a gate with the watcher `ci`, and more work. The watcher has an errand for the goal `errand`, always the same.
fn steps(s: &Scene) {
    s.extension(
        "ci",
        "[ \"$PEFLEET_GOAL_ID\" = errand ] || exit 0\nprintf 'ci:1\\nThe build fails\\n'; exit 10",
    );
    s.steps(&json!([
        {"name": "impl", "prompt": "I"},
        {"name": "look", "type": "gate", "watch": ["ci"]},
        {"name": "land", "prompt": "L"},
    ]));
}

/// Older versions may need another number of rounds for the same.
#[track_caller]
fn tick_until(s: &Scene, what: &str, holds: impl Fn() -> bool) {
    s.wait_until(what, || {
        s.run("tick");
        holds()
    });
}

#[test]
fn goals_in_every_state_go_on_after_an_update() {
    play_with_update(|s| {
        s.repository();
        s.set("PEFLEET_MAX_PARALLEL", "9");
        s.set("PEFLEET_WATCH_SECS", "0");
        steps(s);
        let all = ["finished", "gate", "errand", "parked", "running", "pending"];
        for id in all {
            let after = if id == "pending" {
                "--after running"
            } else {
                ""
            };
            s.run(&format!("add {id} A --steps-file steps.json {after}"));
            s.behave(id, &format!("commit:{id}.txt"));
        }
        s.behave("parked", "human");
        s.behave("running", "working");
        s.run("tick");
        // For the next request, which is the errand
        s.behave("errand", "working");
        tick_until(s, "the goals have stopped", || {
            let at_gate = ["finished", "gate"].iter().all(|id| s.status(id) == "gate");
            at_gate && s.status("parked") == "park" && !s.goal("errand")["errand"].is_null()
        });
        s.run("approve finished");
        tick_until(s, "one is done", || s.status("finished") == "done");

        s.update();
        let states = || all.map(|id| s.status(id));
        let before = ["done", "gate", "gate", "park", "running", "pending"];
        assert_eq!(states(), before);
        let requests = || all.map(|id| s.prompts(id));
        let sent = requests();
        s.run("check");
        s.run("tick");
        assert_eq!(states(), before, "{}", s.log());
        assert_eq!(requests(), sent, "{}", s.log());
        assert_eq!(s.goal("errand")["errand"]["key"], "ci:1");

        s.run("approve gate");
        s.finish("errand");
        tick_until(s, "the errand is over", || {
            s.goal("errand")["errand"].is_null()
        });
        assert_eq!(s.goal("errand")["errands"][0]["result"], "done");
        s.behave("errand", "done");
        s.behave("parked", "commit:parked.txt");
        s.run("continue parked 'use plan B'");
        s.finish("running");
        s.behave("running", "done");
        for id in ["errand", "parked", "running", "pending"] {
            tick_until(s, "it is at the gate", || s.status(id) == "gate");
            // The watcher still finds the same, and the errand for it was before the update.
            assert!(s.goal(id)["errand"].is_null(), "{}", s.log());
            s.run(&format!("approve {id}"));
            tick_until(s, "it is done", || s.status(id) == "done");
        }
        assert_eq!(states(), ["done"; 6]);
        assert_eq!(s.opened(), all.len(), "the workers have stayed");
        s.run("check");
    });
}

#[test]
fn an_older_daemon_goes_on_with_what_newer_commands_have_written() {
    play_with_update(|s| {
        s.repository();
        steps(s);
        // Otherwise the daemon would end at the gate.
        s.run("add busy A");
        s.behave("busy", "working");
        s.run("add gate A --steps-file steps.json");
        s.behave("gate", "commit:gate.txt");
        let mut older = s.daemon();
        s.wait_until("it is at the gate", || s.status("gate") == "gate");

        s.update();
        s.run("approve gate");
        s.behave("new", "commit:new.txt");
        s.run("add new A --steps-file steps.json");
        s.wait_until("the older daemon has done both", || {
            s.status("gate") == "done" && s.status("new") == "gate"
        });
        assert!(older.is_running());
        s.run("stop");
        assert!(older.ends().is_some(), "it ends by itself");

        s.run("approve new");
        s.finish("busy");
        assert_eq!(s.daemon().ends(), Some(0));
        for id in ["busy", "gate", "new"] {
            assert_eq!(s.status(id), "done", "{id}");
        }
        assert_eq!(s.opened(), 3, "the workers have stayed");
    });
}
