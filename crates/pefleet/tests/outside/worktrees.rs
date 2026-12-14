//! Goals with a worktree of their own

use crate::scene::{Scene, play};

#[test]
fn clean_removes_the_worktree_of_a_done_goal_and_keeps_its_branch() {
    play(|s| {
        s.repository();
        s.run("add a A");
        s.run("add b B");
        s.behave("a", "commit:from-a.txt");
        s.behave("b", "working");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
        let work = s.tip("pefleet/a");

        s.run("clean");
        assert!(!s.worktree("a").exists());
        assert_eq!(s.tip("pefleet/a"), work);
        assert!(s.goal("a")["worktree"].is_null());
        assert_eq!(s.goal("a")["branch"], "pefleet/a");
        assert!(s.worktree("b").exists());
        assert_eq!(s.closed(), 1, "only the place of a is closed");

        s.refused("clean b");
        assert!(s.worktree("b").exists());
    });
}

/// Goals that are done, each with a commit of its own that is merged
fn merged(s: &mut Scene, ids: &[&str]) {
    s.repository();
    s.set("PEFLEET_WATCH_SECS", "0");
    // A round stops cleaning up after this time. Here it has to get to the end also on a busy computer.
    s.set("PEFLEET_TICK_SECS", "60");
    for id in ids {
        s.run(&format!("add {id} 'goal {id}'"));
        s.behave(id, &format!("commit:{id}.txt"));
    }
    s.run("tick");
    s.run("tick");
    for id in ids {
        assert_eq!(s.status(id), "done");
        s.git(&format!("merge -q --no-edit pefleet/{id}"));
    }
}

#[track_caller]
fn is_whole(s: &Scene, id: &str) {
    assert!(s.worktree(id).join(format!("{id}.txt")).exists());
    assert_eq!(s.status(id), "done");
    assert!(!s.tip(&format!("pefleet/{id}")).is_empty());
    assert!(!s.goal_dir(id).join("goal.json").exists());
}

#[track_caller]
fn has_gone(s: &Scene, id: &str) {
    assert!(!s.worktree(id).exists());
    assert!(!s.has_branch(&format!("pefleet/{id}")));
    assert!(s.has_left(id));
}

#[test]
fn cleaning_up_waits_for_a_terminal_that_does_not_answer() {
    play(|s| {
        merged(s, &["a"]);
        s.terminal_answers(false);
        s.run("tick");
        s.run("tick");
        is_whole(s, "a");
        let said = s.run("list");
        assert!(said.contains("the terminal does not answer"), "{said}");
        assert_eq!((s.closed(), s.notices()), (0, 0));
        s.refused("clean a");
        is_whole(s, "a");

        s.terminal_answers(true);
        s.run("tick");
        has_gone(s, "a");
    });
}

/// The worker would go on in a directory that is gone.
#[test]
fn a_worktree_stays_if_the_place_of_its_worker_cannot_be_closed() {
    play(|s| {
        merged(s, &["a", "b"]);
        // It answers when it is asked about the worker, and then no more.
        s.on_close("touch \"$STUB/unreachable\"; exit 1");
        s.run("tick");
        is_whole(s, "a");
        is_whole(s, "b");
        assert_eq!(s.notices(), 0, "a terminal comes back by itself");

        s.terminal_answers(true);
        s.on_close("exit 1");
        let said = s.refused("clean a");
        assert!(said.contains("does not close its place"), "{said}");
        is_whole(s, "a");

        s.on_close("exit 0");
        s.run("tidy");
        has_gone(s, "a");
        has_gone(s, "b");
    });
}

#[test]
fn a_worker_that_is_gone_does_not_keep_its_worktree() {
    play(|s| {
        merged(s, &["a"]);
        s.worker_exits("a");
        s.on_close("exit 1");
        s.run("tick");
        has_gone(s, "a");
    });
}

/// What git would refuse is found out before, so that the worker keeps its place.
#[test]
fn the_place_stays_open_if_the_worktree_stays() {
    play(|s| {
        merged(s, &["a"]);
        let worktree = s.worktree("a");
        s.git(&format!("worktree lock '{}'", worktree.display()));
        s.run("tick");
        is_whole(s, "a");
        assert_eq!(s.closed(), 0);
        assert!(s.run("list").contains("kept: it is locked"));
        s.refused("clean a");
        assert_eq!(s.closed(), 0);

        s.git(&format!("worktree unlock '{}'", worktree.display()));
        s.run("clean a");
        assert!(!worktree.exists());
    });
}

#[test]
fn a_goal_that_was_cleaned_up_stays_in_the_history() {
    play(|s| {
        merged(s, &["a"]);
        s.run("tick");
        has_gone(s, "a");
        let state: serde_json::Value = serde_json::from_str(&s.run("state")).unwrap();
        assert!(state["goals"].as_array().unwrap().is_empty());
        assert!(state["done"].to_string().contains("\"a\""), "{state}");
    });
}

#[test]
fn the_daemon_stays_until_the_terminal_answers() {
    play(|s| {
        merged(s, &["a"]);
        s.set("PEFLEET_WAIT_HUMAN", "1");
        s.set("PEFLEET_TICK_SECS", "0.2");
        s.terminal_answers(false);
        let mut daemon = s.daemon();
        s.wait_until("the log says why it stays", || {
            let log = s.log();
            log.contains("cannot be cleaned up yet: a (in main, the terminal does not answer)")
        });
        assert!(daemon.is_running());
        is_whole(s, "a");

        s.terminal_answers(true);
        assert_eq!(daemon.ends(), Some(0));
        has_gone(s, "a");
    });
}
