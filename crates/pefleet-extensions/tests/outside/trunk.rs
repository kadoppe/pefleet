//! `trunk/merged`

use std::fs;

use crate::scene::Goal;

const MERGED: &str = "trunk/merged";

#[test]
fn trunk_merged_wants_the_latest_commits_of_the_trunk() {
    let goal = Goal::new();
    assert_eq!(goal.run(MERGED).answers(0, "").out, "");
    goal.commit("repo", "more.txt");
    let said = goal.run(MERGED).answers(10, "");
    let expected = "Your branch does not contain the latest commits of main. It may have moved while you worked. Merge refs/heads/main into your branch, and follow the request for this step from there: if that changes any file, run all tests again and record the commit.\n";
    assert_eq!(said.out, expected);
    goal.git_in("a", &["merge", "-q", "--no-edit", "main"]);
    goal.run(MERGED).answers(0, "");
    // It has landed, also if somebody has gone on since.
    goal.git(&["merge", "-q", "--ff-only", "pefleet/a"]);
    goal.run(MERGED).answers(0, "");
    goal.commit("repo", "later.txt");
    goal.run(MERGED).answers(0, "");
}

#[test]
fn trunk_merged_needs_a_branch_and_a_trunk() {
    let mut goal = Goal::new();
    let no_worktree = "Only a goal with a worktree can land.\n";
    let no_target = "The goal has no branch to land on. Stop the daemon, set \"target\" of the goal in queue.json, start the daemon, and use continue.\n";
    let no_trunk = "There is no local branch none to land on. Create it, then use accept.\n";
    for (name, value, expected) in [
        ("PEFLEET_GOAL_WORKTREE", "", no_worktree),
        ("PEFLEET_GOAL_BRANCH", "", no_worktree),
        ("PEFLEET_GOAL_TARGET", "", no_target),
        ("PEFLEET_GOAL_TARGET", "none", no_trunk),
    ] {
        goal.set = vec![(name, value.into())];
        assert_eq!(goal.run(MERGED).answers(20, "").out, expected);
    }
    goal.set = vec![("PEFLEET_GOAL_BRANCH", "none".into())];
    goal.run(MERGED).answers(1, "cannot read none");
}

/// The question has three answers, and an error is neither of the other two.
#[test]
fn trunk_merged_takes_no_error_for_an_answer() {
    let goal = Goal::new();
    goal.commit("repo", "lost.txt");
    let lost = goal.tip("main");
    goal.commit("repo", "more.txt");
    goal.run(MERGED).answers(10, "");
    let (dir, file) = lost.split_at(2);
    fs::remove_file(goal.repo().join(".git/objects").join(dir).join(file)).unwrap();
    goal.run(MERGED).answers(1, &lost);
}
