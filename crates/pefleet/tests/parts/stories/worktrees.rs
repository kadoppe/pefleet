//! Worktrees: what gets there from the queue, and from there into the queue

use std::fs;
use std::path::PathBuf;

use serde_json::json;

use super::story;
use crate::common::{commit, put, repository, run_git, write};

/// What git does with this is in `workspace.rs`. Here it has to get there from the queue, and the answer into the queue.
#[test]
fn a_worktree_is_made_from_what_the_queue_says() {
    story(|s| {
        let repo = s.repository();
        run_git(&repo, &["switch", "-q", "-c", "pefleet/x"]);
        let design = commit(&repo, "design.txt");
        commit(&repo, "impl.txt");
        run_git(&repo, &["switch", "-q", "-c", "pefleet/y", "main"]);
        commit(&repo, "y.txt");
        run_git(&repo, &["switch", "-q", "main"]);
        // git does not ignore it.
        write(&repo.join("scratch.txt"), "");

        let steps = json!([{"name": "design", "prompt": "D"}, {"name": "impl", "prompt": "I"}]);
        put(
            &s.stage,
            &json!([
                {"id": "x", "prompt": "X", "status": "done", "cwd": repo, "steps": steps,
                    "reached": {"impl": {"at": 5, "commit": design}}},
                {"id": "y", "prompt": "Y", "status": "done", "cwd": repo},
            ]),
        );
        s.behave("a", "working");
        s.run("add a A --cwd repo --after x@impl,y --copy scratch.txt");
        s.run("tick");

        let a = s.goal("a");
        assert_eq!(a["status"], "running", "{}", s.log());
        assert_eq!(a["base_ref"], "pefleet/x@impl + pefleet/y");
        let worktree = PathBuf::from(a["worktree"].as_str().unwrap());
        assert_eq!(a["base_commit"], run_git(&worktree, &["rev-parse", "HEAD"]));
        let there = ["design.txt", "y.txt", "impl.txt", "scratch.txt"];
        let there = there.map(|file| worktree.join(file).exists());
        assert_eq!(there, [true, true, false, false]);
        assert_eq!(a["copied"], json!([]));
        let skipped = &a["copy_skipped"][0];
        assert_eq!(skipped["path"], "scratch.txt");
        let why = skipped["reason"].as_str().unwrap();
        assert!(why.contains("not ignored by git"), "{why}");
    });
}

#[test]
fn a_goal_that_is_sent_back_goes_on_with_its_commits() {
    story(|s| {
        let repo = s.repo();
        repository(&repo);
        let steps = json!([{"name": "design", "prompt": "D"}, {"name": "look", "type": "gate"}]);
        s.add("a", &steps, "--cwd repo");
        s.run("tick");
        let worktree = PathBuf::from(s.goal("a")["worktree"].as_str().unwrap());
        let design = commit(&worktree, "design.txt");
        s.run("tick");
        assert_eq!(s.status("a"), "gate", "{}", s.log());

        s.behave("a", "working");
        s.run("reject a again");
        s.run("tick");
        assert_eq!(s.status("a"), "running", "{}", s.log());
        assert_eq!(run_git(&worktree, &["rev-parse", "HEAD"]), design);
        assert!(worktree.join("design.txt").exists());
    });
}

/// When such a step is complete is in `facts.rs`. This is about a new worker in the middle of it.
#[test]
fn a_new_worker_goes_on_on_another_branch_if_the_step_allows_any() {
    story(|s| {
        repository(&s.repo());
        let steps = json!([{"name": "split", "prompt": "S", "any_branch": true}]);
        s.behave("a", "working");
        s.add("a", &steps, "--cwd repo");
        s.run("tick");
        let worktree = PathBuf::from(s.goal("a")["worktree"].as_str().unwrap());
        run_git(&worktree, &["switch", "-q", "-c", "part-1"]);
        fs::remove_file(s.stage.stub.join("agents/pf-a")).unwrap();
        s.run("tick");
        assert_eq!(s.status("a"), "park", "{}", s.log());

        s.run("continue a");
        s.run("tick");
        assert_eq!(s.status("a"), "running", "{}", s.log());
        assert_eq!(s.prompts("a"), 2);
        let branch = run_git(&worktree, &["branch", "--show-current"]);
        assert_eq!(branch, "part-1");
    });
}

/// Without worktrees, it would change the directory in which the person works.
#[test]
fn a_setup_runs_only_in_a_worktree() {
    story(|s| {
        s.set("PEFLEET_WORKTREE_SETUP", "echo run >> setup-runs");
        s.behave("a", "working");
        s.run("add a A");
        s.run("tick");
        assert_eq!(s.status("a"), "running", "{}", s.log());
        assert!(!s.log().contains("SETUP"), "{}", s.log());
        assert!(!s.stage.dir.join("setup-runs").exists());

        s.repository();
        s.behave("b", "working");
        s.run("add b B --cwd repo");
        s.run("tick");
        assert_eq!(s.status("b"), "running", "{}", s.log());
        let worktree = PathBuf::from(s.goal("b")["worktree"].as_str().unwrap());
        assert!(worktree.join("setup-runs").exists(), "{}", s.log());
    });
}

/// The name is for later. The worker would look for a branch that is not there.
#[test]
fn a_worker_without_a_worktree_hears_nothing_of_the_branch() {
    story(|s| {
        s.run("add a A --branch me/feature");
        s.run("tick");
        let request = s.last_request("a");
        assert!(!request.contains("me/feature"), "{request}");
        assert!(!request.contains("git worktree"), "{request}");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
    });
}
