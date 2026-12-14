//! What happens to goals in Orca when a person quits it, and what pefleet passes on to it.

use std::path::Path;

use serde_json::json;

use crate::scene::play_only_on;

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
        assert_eq!(s.closed(), 0);

        s.terminal_answers(true);
        s.run("clean a");
        assert!(!Path::new(&worktree).exists());
        assert_eq!(s.closed(), 1);
    });
}

/// `rm` forgets the worker and its reports, and the agent goes on.
#[test]
fn removed_and_added_again_a_goal_gets_no_second_agent() {
    play_only_on("orca", |s| {
        s.repository();
        s.run("add a 'Do it'");
        s.behave("a", "working");
        s.run("tick");
        s.edit("a", "status", json!("park"));
        s.run("rm a");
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
