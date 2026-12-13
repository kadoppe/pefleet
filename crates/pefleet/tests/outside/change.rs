//! A person changes goals that are in the queue

use crate::scene::play_on_one_terminal;

#[test]
fn a_goal_that_gets_a_dependency_waits_for_it_while_the_daemon_runs() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_MAX_PARALLEL", "2");
        s.run("add a A");
        s.run("add b B");
        s.run("add c C --after a");
        s.behave("a", "working");
        s.behave("b", "working");
        s.run("change c --after b --not-after a");
        let _daemon = s.daemon();
        s.wait_until("a and b run", || {
            s.status("a") == "running" && s.status("b") == "running"
        });

        // There is room and what it waited for at first is done, but not what it waits for now.
        s.finish("a");
        s.wait_until("a is done", || s.status("a") == "done");
        s.run("add d D --first");
        s.wait_until("d has started, so a round has passed c", || {
            s.status("d") != "pending"
        });
        assert_eq!(s.status("c"), "pending");
        s.refused("change b --after d");

        s.run("change c --not-after b");
        s.wait_until("c has started", || s.status("c") != "pending");
        assert_eq!(s.status("b"), "running");
    });
}

#[test]
fn the_goal_that_is_put_first_starts_next() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_MAX_PARALLEL", "1");
        for id in ["a", "b", "c"] {
            s.run(&format!("add {id} X"));
        }
        s.behave("a", "working");
        s.run("tick");
        let said = s.run("change c --first");
        assert!(said.contains("c is now ahead of a, b"), "{said}");
        // Another one is added ahead of both, twice in a row for b.
        let said = s.run("add d X --ahead-of c");
        assert!(
            said.contains("d is now ahead of c, a, b (passed 2 times now)"),
            "{said}"
        );
        s.run("change c --ahead-of d");

        s.behave("c", "working");
        s.finish("a");
        s.run("tick");
        s.run("tick");
        let all = ["a", "b", "c", "d"].map(|id| s.status(id));
        assert_eq!(all, ["done", "pending", "running", "pending"]);
        assert!(s.goal("c")["passed"].is_null());
    });
}
