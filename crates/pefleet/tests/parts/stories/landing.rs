//! Landing on the trunk: goals with the shipped pipeline `quick-trunk`, whose last step merges them into the branch that
//! they started from, checked by the shipped `trunk/merged`, `suite/ran` and `trunk/land`. What these checks decide in
//! each case is tested with them, in `crates/pefleet-extensions`. Here it has to get from the
//! queue to them and back: who lands when, what the worker is told, and what waits for a person.
//!
//! `outside/landing.rs` has one goal that lands as a program, and what `list` and `gates` say on the way.

use std::fs;

use pefleet_kernel::Queue;
use pefleet_kernel::waits::in_words;
use serde_json::{Value, json};

use super::{Scene, story};
use crate::common::{read, root, run_git, write};

/// Goals with the pipeline `quick-trunk` at its gate, each with one commit that is tested
#[track_caller]
fn at_trunk_gate(s: &Scene, ids: &[&str]) {
    if !s.repo().exists() {
        s.repository();
    }
    // It looks for the review in the transcript, and there is none.
    s.extension("review/ran", "exit 0");
    for id in ids {
        s.run(&format!(
            "add {id} 'goal {id}' --cwd repo --pipeline quick-trunk"
        ));
        s.behave(id, &format!("commit:{id}.txt"));
        s.run("tick");
        through_suite(s, id);
    }
}

/// The worker of a goal has finished `impl`. From there to the gate, with a record that all tests passed
#[track_caller]
fn through_suite(s: &Scene, id: &str) {
    s.behave(id, "working");
    s.run("tick");
    assert_eq!(s.step(id), 1, "{}", s.log());
    assert!(s.last_request(id).contains("Run all tests"));
    record(s, id);
    s.finish(id);
    s.run("tick");
    assert_eq!(at(s, id), ("gate".into(), 2), "{}", s.log());
}

/// Write down that all tests passed on the last commit of a goal.
#[track_caller]
fn record(s: &Scene, id: &str) {
    let dir = s.home().join("goals").join(id);
    write(&dir.join("suite.md"), "make test");
    write(&dir.join("tested"), &s.tip(&format!("pefleet/{id}")));
}

/// The status of a goal, and the position of its step
#[track_caller]
fn at(s: &Scene, id: &str) -> (String, i64) {
    (s.status(id), s.step(id))
}

/// What a goal waits for, as the column WAITING-ON of `list` says it, which also asks `waits_for`. Empty for "(ready)".
/// `texts::` has the words around it.
#[track_caller]
fn waits(s: &Scene, id: &str) -> String {
    let queue: Value = serde_json::from_str(&read(&s.stage.queue())).unwrap();
    let queue = Queue::from_json(queue).unwrap();
    let config = &s.settings().kernel;
    let goal = queue.goals().iter().find(|goal| goal.id() == id).unwrap();
    in_words(&queue.waits_for(goal, &queue.next_round(config), config))
}

/// The worker merges the trunk into its branch.
#[track_caller]
fn merge_main(s: &Scene, id: &str) {
    run_git(&s.worktree(id), &["merge", "-q", "--no-edit", "main"]);
}

/// The checkout of the trunk has the files that these goals have added.
#[track_caller]
fn has_landed(s: &Scene, ids: &[&str]) {
    for id in ids {
        assert!(s.repo().join(format!("{id}.txt")).exists(), "{id}.txt");
    }
}

#[test]
fn approved_goals_land_one_after_the_other_and_one_that_is_done_at_the_gate_lands_nothing() {
    story(|s| {
        at_trunk_gate(s, &["a", "b", "c"]);
        let before = s.tip("main");
        s.run("done c");
        s.run("tick");
        assert_eq!(s.status("c"), "done");
        assert_eq!(s.tip("main"), before, "c lands nothing");
        // From here on the branches stay, to compare them with main.
        s.set("PEFLEET_TIDY", "0");

        s.run("approve a");
        s.run("approve b");
        s.run("tick");
        assert_eq!(at(s, "a"), ("running".into(), 3));
        assert_eq!(s.status("b"), "waiting");
        assert_eq!(waits(s, "b"), "res:land,res:suite");
        s.finish("a");
        s.run("tick");
        assert_eq!(s.status("a"), "done", "{}", s.log());
        assert_eq!(s.tip("main"), s.tip("pefleet/a"));
        s.run("tick");
        assert_eq!(at(s, "b"), ("running".into(), 3));

        // The worker has not seen that main has moved. That does not use up its fix for the tests.
        s.finish("b");
        s.run("tick");
        assert_eq!(s.status("b"), "running", "{}", s.log());
        let request = s.last_request("b");
        assert!(
            request.contains("does not contain the latest commits of main"),
            "{request}"
        );
        merge_main(s, "b");
        s.finish("b");
        s.run("tick");
        let request = s.last_request("b");
        assert!(
            request.contains("no record that all tests passed"),
            "{request}"
        );
        record(s, "b");
        s.finish("b");
        s.run("tick");
        assert_eq!(s.status("b"), "done", "{}", s.log());
        assert_eq!(s.tip("main"), s.tip("pefleet/b"));
        has_landed(s, &["a", "b"]);
        assert!(!s.repo().join("c.txt").exists());
    });
}

/// `past_limit` of `quick-trunk`, which no test of the kernel notices if the pipeline loses it
#[test]
fn only_a_landing_goes_beyond_the_limit() {
    story(|s| {
        s.set("PEFLEET_TIDY", "0");
        at_trunk_gate(s, &["a"]);
        s.set("PEFLEET_MAX_PARALLEL", "1");
        let one = json!([{"name": "work", "prompt": "W"}]);
        s.add("busy", &one, "--cwd repo");
        s.behave("busy", "working");
        s.run("tick");
        s.add("more", &one, "--cwd repo");
        s.behave("more", "working");
        s.run("approve a");
        assert_eq!(s.status("a"), "waiting");
        assert_eq!(waits(s, "a"), "", "ready");
        assert_eq!(s.status("more"), "pending");
        assert_eq!(waits(s, "more"), "slot");

        s.run("tick");
        assert_eq!(at(s, "a"), ("running".into(), 3));
        assert_eq!(s.status("busy"), "running");
        assert_eq!(
            s.status("more"),
            "pending",
            "only a landing goes beyond the limit"
        );
        s.finish("busy");
        s.run("tick");
        assert_eq!(s.status("busy"), "done");
        assert_eq!(
            s.status("more"),
            "pending",
            "the landing has the only slot now"
        );
        s.finish("a");
        s.run("tick");
        assert_eq!(s.status("a"), "done", "{}", s.log());
        assert_eq!(s.status("more"), "running");
    });
}

/// The resource `suite` of the step `land` in `quick-trunk`, which no test of the kernel notices if the pipeline loses it
#[test]
fn a_goal_under_way_lets_a_landing_pass() {
    story(|s| {
        s.set("PEFLEET_TIDY", "0");
        at_trunk_gate(s, &["a"]);
        s.run("add b B --cwd repo --pipeline quick-trunk");
        s.behave("b", "commit:b.txt");
        s.run("tick");
        s.behave("b", "working");
        s.run("approve a");
        // In one round, b would be the first to take suite, because the landing starts only at the end.
        s.run("tick");
        assert_eq!(at(s, "b"), ("waiting".into(), 1));
        let wait = "WAIT b: step 2/4 suite waits for its resources (turn:a)";
        assert!(s.log().contains(wait), "{}", s.log());
        assert_eq!(at(s, "a"), ("running".into(), 3));
        assert_eq!(waits(s, "b"), "res:suite");
        s.finish("a");
        s.run("tick");
        assert_eq!(s.status("a"), "done", "{}", s.log());
        assert_eq!(at(s, "b"), ("running".into(), 1));
    });
}

#[test]
fn a_resource_with_two_places_lets_a_landing_and_a_first_run_go_side_by_side() {
    story(|s| {
        s.set("PEFLEET_TIDY", "0");
        at_trunk_gate(s, &["a", "b"]);
        s.set("PEFLEET_MAX_PARALLEL", "3");
        s.set("PEFLEET_PLACES", "suite=2");
        s.run("add c C --cwd repo --pipeline quick-trunk");
        s.behave("c", "commit:c.txt");
        s.run("approve a");
        s.run("approve b");
        s.run("tick");
        s.behave("c", "working");
        s.run("tick");
        assert_eq!(at(s, "a"), ("running".into(), 3));
        assert_eq!(waits(s, "b"), "res:land", "only one goal lands");
        assert_eq!(at(s, "c"), ("waiting".into(), 1));
        assert_eq!(
            waits(s, "c"),
            "turn:b",
            "b needs the second place, and is ahead"
        );

        s.finish("a");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "done", "{}", s.log());
        assert_eq!(at(s, "b"), ("running".into(), 3));
        assert_eq!(
            at(s, "c"),
            ("running".into(), 1),
            "a landing and a first run are side by side"
        );

        // With fewer places than goals that have one, those two go on, and nobody else begins.
        s.set("PEFLEET_PLACES", "");
        let one = json!([{"name": "work", "prompt": "W"}]);
        s.add("d", &one, "--cwd repo --resources suite");
        s.behave("d", "working");
        s.run("tick");
        let all = ["b", "c", "d"].map(|id| s.status(id));
        assert_eq!(all, ["running", "running", "pending"]);
        record(s, "c");
        s.finish("c");
        s.run("tick");
        assert_eq!(at(s, "c"), ("gate".into(), 2));
        assert_eq!(s.status("d"), "pending", "b still has the only place");
    });
}

#[test]
fn a_trunk_that_moves_again_and_again_ends_with_a_person() {
    story(|s| {
        s.set("PEFLEET_TIDY", "0");
        at_trunk_gate(s, &["a"]);
        s.run("approve a");
        s.run("tick");
        s.git(&["commit", "-q", "--allow-empty", "-m", "one"]);
        s.finish("a");
        s.run("tick");
        let request = s.last_request("a");
        assert!(
            request.contains("does not contain the latest commits"),
            "{request}"
        );
        merge_main(s, "a");
        s.git(&["commit", "-q", "--allow-empty", "-m", "two"]);
        s.finish("a");
        s.run("tick");
        assert!(
            s.reason("a").contains("trunk/merged still fails"),
            "{}",
            s.reason("a")
        );

        merge_main(s, "a");
        s.run("continue a");
        s.finish("a");
        s.run("tick");
        assert_eq!(s.status("a"), "done", "{}", s.log());
        assert_eq!(s.tip("main"), s.tip("pefleet/a"));
    });
}

#[test]
fn a_parked_landing_goes_on_with_accept_and_lands_what_a_person_has_looked_at() {
    // A file in the way, where the trunk is checked out
    story(|s| {
        at_trunk_gate(s, &["a"]);
        s.run("approve a");
        s.run("tick");
        let mine = s.repo().join("a.txt");
        write(&mine, "mine");
        s.finish("a");
        s.run("tick");
        assert!(s.reason("a").contains("Move or stash"), "{}", s.reason("a"));
        s.refused("accept a");
        assert_eq!(read(&mine), "mine");

        fs::rename(&mine, s.stage.dir.join("aside")).unwrap();
        s.run("accept a");
        assert_eq!(s.status("a"), "done");
        assert_eq!(s.tip("main"), s.tip("pefleet/a"));
        assert!(s.log().contains("CHECK a: trunk/land: main moved from"));
    });

    // The worker commits more than the conflicts after the approval.
    story(|s| {
        at_trunk_gate(s, &["a"]);
        s.run("approve a");
        s.run("tick");
        let worktree = s.worktree("a");
        write(&worktree.join("late.txt"), "late");
        run_git(&worktree, &["add", "late.txt"]);
        run_git(&worktree, &["commit", "-q", "-m", "late"]);
        record(s, "a");
        s.finish("a");
        s.run("tick");
        let reason = s.reason("a");
        let more = "After the approval, the worker changed more than the conflicts: late.txt.";
        assert!(reason.contains(more), "{reason}");
        assert!(!s.repo().join("late.txt").exists());

        s.run("accept a");
        assert_eq!(s.status("a"), "done", "{}", s.log());
        assert!(s.repo().join("late.txt").exists());
    });
}

#[test]
fn a_goal_without_a_branch_to_land_on_asks_a_person() {
    story(|s| {
        s.repository();
        s.git(&["checkout", "-q", "--detach"]);
        s.extension("review/ran", "exit 0");
        let quick = read(&root().join("pipelines/quick-trunk.json"));
        let quick: Value = serde_json::from_str(&quick).unwrap();
        let mut first_and_last = json!([quick[0], quick[3]]);
        // The shortened pipeline has no review gate to return through.
        first_and_last[1]
            .as_object_mut()
            .unwrap()
            .remove("repair_to");
        assert_eq!(first_and_last[1]["name"], "land");
        s.add("a", &first_and_last, "--cwd repo");
        s.behave("a", "commit:a.txt");
        s.run("tick");
        assert_eq!(s.goal("a")["target"], "");

        // A branch that is checked out later is not what the goal is meant for.
        s.git(&["switch", "-q", "-c", "unrelated"]);
        let before = s.tip("unrelated");
        s.run("tick");
        let why = "land.md uses {{target}}, but the goal has none";
        assert!(s.reason("a").contains(why), "{}", s.reason("a"));
        assert_eq!(s.tip("unrelated"), before);

        s.edit_goal("a", |goal| goal["target"] = "main".into());
        s.behave("a", "working");
        s.run("continue a");
        assert!(s.last_request("a").contains("refs/heads/main"));
    });
}
