//! What happens to goals in Orca when a person quits it, and what pefleet passes on to it.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use serde_json::json;

use crate::common::{root, script, write};
use crate::scene::{Scene, play_only_on};
use crate::worktrees::{has_gone, is_whole, merged};

/// The agents go on without Orca, so nothing may happen to their goals until it is back.
#[test]
fn quitting_orca_stops_no_goal_and_starts_no_second_agent() {
    play_only_on("orca", |s| {
        s.repository();
        s.run("add a 'Do it'");
        s.behave("a", "working");
        s.run("tick");
        assert_eq!(s.status("a"), "running");

        s.terminal_answers(false);
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "running");

        // A goal that is parked for any reason cannot go on yet.
        s.edit("a", "status", json!("park"));
        s.refused("continue a");
        assert_eq!(s.status("a"), "park");

        s.terminal_answers(true);
        s.run("continue a");
        s.finish("a");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
        assert_eq!(s.opened(), 1);
    });
}

/// Its worker could not be ended, and would be left in a directory that is gone.
#[test]
fn a_worktree_is_not_removed_while_orca_is_not_running() {
    play_only_on("orca", |s| {
        s.repository();
        s.run("add a 'Do it'");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
        let worktree = s.goal("a")["worktree"].as_str().unwrap().to_owned();

        s.terminal_answers(false);
        let said = s.refused("clean a");
        assert!(
            said.contains("worktree kept (the terminal does not answer)"),
            "{said}"
        );
        assert!(Path::new(&worktree).exists());
        assert_eq!(s.asked_to_close(), 0);

        s.terminal_answers(true);
        s.run("clean a");
        assert!(!Path::new(&worktree).exists());
        assert_eq!(s.closed(), 1);
    });
}

/// The terminal of one worker is missing, and Orca answers for all others.
#[test]
fn a_worker_without_a_terminal_keeps_only_its_own_worktree() {
    play_only_on("orca", |s| {
        merged(s, &["a", "b"]);
        let pane = s.goal("a")["pane"].as_str().unwrap().to_owned();
        let stub = s.stage.stub.to_path_buf();
        fs::create_dir_all(stub.join("lost")).unwrap();
        fs::rename(stub.join("orca").join(&pane), stub.join("lost").join(&pane)).unwrap();
        s.run("tick");
        s.run("tick");
        is_whole(s, "a");
        has_gone(s, "b");
        let said = s.run("list");
        assert!(
            said.contains("its terminal is not known, PID 900"),
            "{said}"
        );
        s.refused("clean a");
        is_whole(s, "a");
        s.worker_exits("a");
        s.run("tick");
        s.run("tick");
        has_gone(s, "a");
    });
}

/// Orca starts the agents, and its answers about that are lost.
fn lose_the_place_of_workers(s: &mut Scene) {
    let fake = root().join("tests/fake-orca");
    let lossy = s.stage.stub.join("orca-lossy");
    let text = "#!/bin/bash\n[ \"$1 $2\" != 'terminal create' ] || { 'FAKE' \"$@\" >/dev/null; exit 1; }\nexec 'FAKE' \"$@\"\n";
    script(&lossy, &text.replace("FAKE", fake.to_str().unwrap()));
    s.set("PEFLEET_ORCA", lossy.to_str().unwrap());
}

/// Orca has started the agent, and its answer was lost. So the queue names no place, and the agent is in the worktree.
#[test]
fn a_worktree_stays_while_an_agent_without_a_known_place_runs() {
    play_only_on("orca", |s| {
        s.repository();
        s.set("PEFLEET_WATCH_SECS", "0");
        lose_the_place_of_workers(s);
        s.run("add a 'Do it'");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        let worktree = s.worktree("a");
        write(&worktree.join("a.txt"), "by hand");
        s.git(&format!("-C '{}' add a.txt", worktree.display()));
        s.git(&format!("-C '{}' commit -q -m a", worktree.display()));
        s.run("done a");
        s.git("merge -q --no-edit pefleet/a");
        s.run("tick");
        is_whole(s, "a");
        let said = s.refused("clean a");
        assert!(said.contains("its worker still runs"), "{said}");
        is_whole(s, "a");
        s.worker_exits("a");
        s.run("tick");
        s.run("tick");
        has_gone(s, "a");
    });
}

/// Only an agent that was taken over too goes on without its worktree. This worker is one that pefleet has started.
#[test]
fn the_worktree_of_work_that_was_taken_over_stays_while_a_worker_runs_in_it() {
    play_only_on("orca", |s| {
        s.repository();
        s.steps(&json!([{"name": "impl", "prompt": "I"}]));
        let place = s.existing_work("old");
        lose_the_place_of_workers(s);
        s.run(&format!(
            "adopt a A --steps-file steps.json --branch old --worktree {place} --at impl"
        ));
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        assert!(s.goal("a")["workspace"].is_null());
        s.run("done a");
        let said = s.refused("clean a");
        assert!(said.contains("its worker still runs"), "{said}");
        assert!(s.dir().join(&place).exists());
        s.worker_exits("a");
        s.run("clean a");
        assert!(!s.dir().join(&place).exists());
    });
}

/// Nothing has been created in that time, so there is nothing to wait for.
#[test]
fn pefleet_ends_while_orca_looks_for_a_worktree() {
    play_only_on("orca", |s| {
        s.repository();
        s.set("PEFLEET_ORCA_READY_SECS", "120");
        let late = s.stage.stub.join("orca-late");
        write(&late, "9999");
        s.run("add a 'Do it'");
        let mut daemon = s.daemon();
        let creates = || s.stage.count("orca-calls.log", "terminal create");
        s.wait_until("it waits", || creates() > 1);
        s.run("stop");
        daemon.ends();
        assert_eq!(s.status("a"), "park");
        let log = s.log();
        assert!(
            log.contains("pefleet was told to end while it waited"),
            "{log}"
        );
        write(&late, "0");
        s.run("continue a");
        s.run("tick");
        let started = s
            .stage
            .count("orca-calls.log", "the shell starts the agent");
        assert_eq!(started, 1);
    });
}

/// `rm --keep` forgets the worker and its reports, and the agent goes on.
#[test]
fn removed_and_added_again_a_goal_gets_no_second_agent() {
    play_only_on("orca", |s| {
        s.repository();
        s.run("add a 'Do it'");
        s.behave("a", "working");
        s.run("tick");
        s.edit("a", "status", json!("park"));
        s.run("rm a --keep");
        s.run("add a 'Do it again'");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        assert_eq!(s.opened(), 1);
    });
}

/// Orca closes what one of its own workers has opened together with that worker. `tests/fake-orca` refuses to answer
/// a call with these variables.
#[test]
fn orca_does_not_learn_in_which_of_its_terminals_pefleet_runs() {
    play_only_on("orca", |s| {
        s.set("ORCA_TERMINAL_HANDLE", "term_mine");
        s.set("ORCA_ENVIRONMENT", "elsewhere");
        s.run("add a 'Do it'");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
    });
}

#[test]
fn doctor_says_what_orca_lacks() {
    play_only_on("orca", |s| {
        s.repository();
        assert!(s.run("doctor").contains("Orca 1.4.0"));
        s.terminal_answers(false);
        let said = s.refused("doctor");
        assert!(said.contains("- Orca is not running\n"), "{said}");
    });
}

/// The permission for `pefleet card` has the path in it, and no goal needs that permission to start.
#[test]
fn a_home_that_orca_cannot_pass_on_stops_no_goal() {
    play_only_on("orca", |s| {
        s.repository();
        let home = s.stage.dir.join("my$queue");
        s.set("PEFLEET_HOME", home.to_str().unwrap());
        s.run("init");
        s.run("add a 'Do it'");
        s.behave("a", "working");
        s.run("tick");
        let list = s.run("list");
        assert!(list.contains("running"), "{list}");
    });
}

/// Orca takes no argument with a single quote, and this link to the home has one in its name. The goal starts all the same.
#[test]
fn a_permission_that_orca_cannot_pass_on_is_left_out() {
    play_only_on("orca", |s| {
        s.repository();
        let (real, home) = (s.stage.dir.join("real"), s.stage.dir.join("it's"));
        fs::create_dir(&real).unwrap();
        symlink(&real, &home).unwrap();
        s.set("PEFLEET_HOME", home.to_str().unwrap());
        s.run("init");
        s.run("add a A");
        s.behave("a", "working");
        s.run("tick");
        let list = s.run("list");
        assert!(list.contains("running"), "{list}");
        let calls = fs::read_to_string(s.stage.stub.join("orca-calls.log")).unwrap();
        assert!(calls.contains("/real/goals/a/notes.md)"), "{calls}");
        assert!(!calls.contains("it's"), "{calls}");
    });
}
