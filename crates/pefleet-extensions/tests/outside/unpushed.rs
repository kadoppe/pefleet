//! `github/unpushed`: commits of the goal that none of its pull requests has

use std::fs;

use serde_json::json;

use crate::scene::{Goal, Said, command};

const UNPUSHED: &str = "github/unpushed";

/// The goal with one pull request at the tip of its branch, and a remote that has that branch
fn goal_with_pull() -> Goal {
    let goal = Goal::new();
    let remote = goal.path("remote.git");
    goal.git(&["init", "-q", "--bare", remote.to_str().unwrap()]);
    goal.git(&["remote", "add", "origin", remote.to_str().unwrap()]);
    goal.git(&["push", "-q", "origin", "main", "pefleet/a"]);
    goal.pull("pefleet/a", 1, "OPEN");
    goal.write_prs();
    goal
}

#[track_caller]
fn quiet(goal: &Goal) {
    assert_eq!(goal.run(UNPUSHED).answers(0, "").out, "");
}

#[track_caller]
fn tells(goal: &Goal, first: &str) -> Said {
    let said = goal.run(UNPUSHED).answers(20, first);
    assert_eq!(said.out, format!("{first}. pefleet has pushed nothing.\n"));
    said
}

#[test]
fn a_branch_at_the_head_of_its_pull_request_is_fine() {
    quiet(&goal_with_pull());
}

#[test]
fn a_commit_on_the_branch_alone_is_counted_until_it_is_pushed() {
    let goal = goal_with_pull();
    goal.commit("a", "fix.txt");
    let said = tells(
        &goal,
        "1 commit on pefleet/a is on none of the goal's pull requests",
    );
    said.has("pefleet has pushed nothing");
    goal.commit("a", "more.txt");
    tells(
        &goal,
        "2 commits on pefleet/a are on none of the goal's pull requests",
    );

    // Pushed, but github/pr has not looked since: the remote branch counts.
    goal.git(&["push", "-q", "origin", "pefleet/a"]);
    quiet(&goal);
}

#[test]
fn nothing_is_said_without_pull_requests_that_count() {
    let goal = Goal::new();
    goal.commit("a", "fix.txt");
    quiet(&goal);
    fs::write(goal.state("prs.json"), "[]").unwrap();
    quiet(&goal);
    goal.pull("pefleet/a", 1, "CLOSED");
    goal.change_pull(1, "headRefOid", json!(goal.tip("main")));
    goal.write_prs();
    quiet(&goal);
}

#[test]
fn a_merged_pull_request_counts_with_its_head() {
    let goal = Goal::new();
    goal.pull("pefleet/a", 1, "MERGED");
    goal.write_prs();
    quiet(&goal);
    goal.commit("a", "late.txt");
    tells(
        &goal,
        "1 commit on pefleet/a is on none of the goal's pull requests",
    );
}

#[test]
fn what_came_from_the_target_is_not_counted() {
    let goal = goal_with_pull();
    goal.commit("repo", "trunk.txt");
    goal.git_in("a", &["merge", "-q", "--no-edit", "main"]);
    // The merge itself is new, and the commit of main is not.
    tells(
        &goal,
        "1 commit on pefleet/a is on none of the goal's pull requests",
    );
}

#[test]
fn a_head_that_git_does_not_know_is_asked_again_later() {
    let goal = Goal::new();
    goal.pull("pefleet/a", 1, "OPEN");
    goal.change_pull(1, "branch", json!("pefleet/gone"));
    goal.change_pull(1, "headRefOid", json!("1".repeat(40)));
    goal.write_prs();
    goal.run(UNPUSHED).answers(30, "git knows none");
}

/// Segments with commits of their own, as the step `split` makes them. They share no commit with the branch of the goal.
fn split_goal() -> Goal {
    let goal = Goal::new();
    for (branch, base, files) in [
        ("pefleet/a-1", "main", "one.txt"),
        ("pefleet/a-2", "pefleet/a-1", "ui"),
    ] {
        goal.git(&["branch", branch, base]);
        goal.git(&["worktree", "add", "-q", "../part", branch]);
        let mut sh = command("sh");
        sh.args([
            "-e",
            "-c",
            &format!("git checkout -q pefleet/a -- {files} && git commit -q -m {files}"),
        ])
        .current_dir(goal.path("part"));
        assert_eq!(Said::of(&mut sh).code, Some(0));
        goal.git(&["worktree", "remove", "--force", "../part"]);
    }
    goal.pull("pefleet/a-1", 1, "OPEN");
    goal.pull("pefleet/a-2", 2, "OPEN");
    goal.change_pull(2, "baseRefName", json!("pefleet/a-1"));
    goal.write_prs();
    goal
}

#[test]
fn a_split_goal_is_compared_by_its_files() {
    let goal = split_goal();
    quiet(&goal);

    // The fixes went onto the branch of the goal and not onto the segments.
    goal.commit("a", "fix.txt");
    goal.commit("a", "fix2.txt");
    tells(
        &goal,
        "2 commits on pefleet/a are on none of the goal's pull requests",
    );
}

#[test]
fn a_local_segment_branch_ahead_of_its_pull_request_is_counted() {
    let goal = split_goal();
    goal.git(&["worktree", "add", "-q", "../part", "pefleet/a-2"]);
    goal.commit("part", "review.txt");
    tells(
        &goal,
        "1 commit on pefleet/a-2 is on none of the goal's pull requests",
    );
    goal.commit("a", "fix.txt");
    tells(
        &goal,
        "2 commits are on none of the goal's pull requests, on pefleet/a, pefleet/a-2",
    );
}

#[test]
fn a_split_goal_whose_pull_requests_are_merged_into_the_target_is_fine() {
    let goal = split_goal();
    // A review fix on the last segment, so that its tip no longer has the files of the goal
    goal.git(&["worktree", "add", "-q", "../part", "pefleet/a-2"]);
    goal.commit("part", "review.txt");
    goal.git(&["worktree", "remove", "--force", "../part"]);
    for number in [1, 2] {
        goal.change_pull(number, "state", json!("MERGED"));
    }
    goal.change_pull(2, "headRefOid", json!(goal.tip("pefleet/a-2")));
    goal.write_prs();
    // GitHub merged them with merge commits, and main here has them now.
    goal.git(&["merge", "-q", "--no-ff", "--no-edit", "pefleet/a-2"]);
    quiet(&goal);
}
