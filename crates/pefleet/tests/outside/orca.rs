//! What happens to goals in Orca when a person quits it, and what pefleet passes on to it.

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

        s.switch("orca-down", true);
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "running");

        // A goal that is parked for any reason cannot go on yet.
        s.edit("a", "status", json!("park"));
        s.refused("continue a");
        assert_eq!(s.status("a"), "park");

        s.switch("orca-down", false);
        s.run("continue a");
        s.finish("a");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
        assert_eq!(s.opened(), 1);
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
        s.switch("orca-down", true);
        let said = s.refused("doctor");
        assert!(said.contains("- Orca is not running\n"), "{said}");
    });
}
