//! Worktrees: what gets there from the queue, and from there into the queue

use std::fs;
use std::path::PathBuf;

use serde_json::json;

use super::{Scene, story};
use crate::common::{commit, commit_text, put, read, repository, run_git, write};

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

// --- Bases and branches ------------------------------------------------------------

#[test]
fn a_goal_after_another_starts_from_its_branch_whatever_its_name() {
    story(|s| {
        s.repository();
        s.behave("a", "commit:from-a.txt");
        s.behave("b", "working");
        s.behave("c", "commit:from-c.txt");
        s.behave("d", "working");
        s.run("add a A --cwd repo --branch me/feature-a");
        s.run("add b B --cwd repo --after a");
        s.run("add c C --cwd repo");
        s.run("add d D --cwd repo --after c");
        s.run("tick");
        s.run("tick");
        assert_eq!([s.status("a"), s.status("c")], ["done", "done"]);
        assert_eq!([s.status("b"), s.status("d")], ["running", "running"]);
        assert_eq!(s.goal("b")["base_ref"], "me/feature-a");
        assert_eq!(s.tip("me/feature-a"), s.tip("pefleet/b"), "{}", s.log());
        assert!(s.worktree("b").join("from-a.txt").exists());
        assert_eq!(s.goal("d")["base_ref"], "pefleet/c");
        assert!(s.worktree("d").join("from-c.txt").exists());
    });
}

#[test]
fn the_base_of_the_setting_yields_to_after_and_to_the_goal() {
    story(|s| {
        s.repository();
        s.git(&["branch", "other"]);
        s.set("PEFLEET_BASE", "other");
        s.behave("a", "commit:from-a.txt");
        s.behave("b", "working");
        s.behave("c", "working");
        s.run("add a A --cwd repo");
        s.run("add b B --cwd repo --after a");
        s.run("add c C --cwd repo --base main");
        s.run("tick");
        s.run("tick");
        let base = |id| s.goal(id)["base_ref"].clone();
        assert_eq!(
            [base("a"), base("b"), base("c")],
            ["other", "pefleet/a", "main"]
        );
    });
}

/// What git does with them is in `workspace.rs`.
#[test]
fn files_to_copy_reach_their_worktree_and_go_with_it() {
    story(|s| {
        let repo = s.repository();
        commit_text(
            &repo,
            ".gitignore",
            ".env.local\nconfig/local.json\ncache/\n",
        );
        write(&repo.join(".env.local"), "EXAMPLE_FLAG=1\n");
        write(&repo.join("config/local.json"), "{}\n");
        write(&repo.join("cache/pkg/data.txt"), "fetched\n");
        write(&repo.join("scratch.txt"), "note\n");
        s.set("PEFLEET_WORKTREE_COPY", ".env.local");
        s.behave("a", "commit:out.txt");
        s.behave("b", "working");
        s.run("add a A --cwd repo --copy cache/ --copy .env.local");
        s.run("add b B --cwd repo");
        s.run("tick");
        let a = s.worktree("a");
        assert_eq!(read(&a.join("cache/pkg/data.txt")), "fetched\n");
        // Once, from the setting and from the goal
        assert_eq!(s.goal("a")["copied"], json!([".env.local", "cache"]));
        let b = s.worktree("b");
        assert!(b.join(".env.local").exists());
        assert!(!b.join("cache").exists(), "only for the goal that names it");

        s.run("tick");
        assert_eq!(s.status("a"), "done", "{}", s.log());
        let committed = s.git(&["ls-tree", "-r", "--name-only", "pefleet/a"]);
        assert!(
            !committed.contains("env") && !committed.contains("cache"),
            "{committed}"
        );
        s.run("clean");
        assert!(!a.exists(), "{}", s.log());
        assert!(repo.join(".env.local").exists());
    });
}

/// When such a step is complete is in `facts.rs`. Here the worker hears what it may do, step by step.
#[test]
fn a_step_may_end_on_another_branch_and_the_next_one_may_not() {
    story(|s| {
        s.repository();
        let steps = json!([
            {"name": "split", "prompt": "S", "any_branch": true},
            {"name": "fix", "prompt": "F"},
        ]);
        s.behave("a", "branch:part-1");
        s.add("a", &steps, "--cwd repo");
        s.run("tick");
        let request = s.last_request("a");
        assert!(
            request.contains("may create and switch to other branches"),
            "{request}"
        );
        s.behave("a", "done");
        s.run("tick");
        assert_eq!(s.step("a"), 1, "{}", s.log());
        let request = s.last_request("a");
        assert!(request.contains("Do not switch branches."), "{request}");
        let back = "on part-1 now, so switch back to pefleet/a first";
        assert!(request.contains(back), "{request}");
        s.run("tick");
        let request = s.last_request("a");
        assert!(
            request.contains("not on the branch of the goal"),
            "{request}"
        );
    });
}

/// The commit at which the gate was reached is that of the goal's branch, and a new worker after it hears where to go.
#[test]
fn after_a_step_on_another_branch_the_branch_of_the_goal_counts() {
    story(|s| {
        s.repository();
        let steps = json!([
            {"name": "split", "prompt": "S", "any_branch": true},
            {"name": "g", "type": "gate"},
            {"name": "fix", "prompt": "F"},
        ]);
        s.behave("a", "working");
        s.add("a", &steps, "--cwd repo");
        s.run("tick");
        let worktree = s.worktree("a");
        commit(&worktree, "1.txt");
        run_git(&worktree, &["switch", "-q", "-c", "part-1", "HEAD~1"]);
        s.finish("a");
        s.run("tick");
        assert_eq!(s.status("a"), "gate", "{}", s.log());
        let reached = &s.goal("a")["reached"]["g"]["commit"];
        assert_eq!(reached, &s.tip("pefleet/a"));
        assert_ne!(reached, &s.tip("part-1"));

        s.stage.end_agent("pf-a");
        s.run("approve a");
        s.run("tick");
        assert_eq!(s.status("a"), "running", "{}", s.log());
        assert_eq!(s.prompts("a"), 2);
        let request = s.last_request("a");
        assert!(
            request.contains("on part-1 now, so switch back to pefleet/a first"),
            "{request}"
        );
    });
}

/// `workspace.rs` holds what git makes of it.
#[test]
fn a_goal_after_a_step_starts_from_the_commit_at_which_the_step_was_reached() {
    story(|s| {
        s.repository();
        s.set("PEFLEET_MAX_PARALLEL", "3");
        let steps = json!([
            {"name": "design", "prompt": "write a design note"},
            {"name": "review", "type": "gate"},
            {"name": "impl", "prompt": "implement it"},
        ]);
        s.behave("a", "commit:design.txt");
        s.behave("b", "working");
        s.add("a", &steps, "--cwd repo");
        s.run("add b B --cwd repo --after a@review");
        for _ in 0..3 {
            s.run("tick");
        }
        assert_eq!([s.status("a"), s.status("b")], ["gate", "running"]);
        let review = run_git(&s.worktree("a"), &["rev-parse", "HEAD"]);
        assert_eq!(s.goal("a")["reached"]["review"]["commit"], review);
        assert_eq!(s.goal("b")["base_commit"], review);
        assert_eq!(s.goal("b")["base_ref"], "pefleet/a@review");
        assert!(s.worktree("b").join("design.txt").exists());

        // Also after the goal has gone on
        s.behave("a", "commit:impl.txt");
        s.run("approve a");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "done", "{}", s.log());
        s.behave("c", "working");
        s.behave("d", "working");
        s.run("add c C --cwd repo --after a@review");
        s.run("add d D --cwd repo --after a");
        s.run("tick");
        assert_eq!(s.goal("c")["base_commit"], review);
        assert!(!s.worktree("c").join("impl.txt").exists());
        // The whole goal: the tip of its branch
        assert!(s.worktree("d").join("impl.txt").exists());
        assert_eq!(s.goal("d")["base_ref"], "pefleet/a");
    });
}

#[test]
fn after_a_rejection_only_the_latest_arrival_at_the_step_counts() {
    story(|s| {
        s.repository();
        s.set("PEFLEET_MAX_PARALLEL", "4");
        s.behave("a", "commit:design.txt");
        s.add_gated("a", "--cwd repo");
        s.to_gate("a");
        let first = s.goal("a")["reached"]["review"]["commit"].clone();
        s.behave("a", "commit:design2.txt");
        s.run("reject a 'fix it'");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "gate", "{}", s.log());
        assert_ne!(s.goal("a")["reached"]["review"]["commit"], first);
        s.behave("b", "working");
        s.run("add b B --cwd repo --after a@review");
        s.run("tick");
        assert!(s.worktree("b").join("design2.txt").exists(), "{}", s.log());

        // A goal that never gets back to the step: the tip of its branch
        s.behave("c", "commit:design-c.txt");
        s.add_gated("c", "--cwd repo");
        s.to_gate("c");
        s.behave("c", "human");
        s.run("reject c 'fix it'");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("c"), "park", "{}", s.log());
        commit(&s.worktree("c"), "rework.txt");
        s.run("done c");
        assert!(s.goal("c")["reached"].get("review").is_none());
        s.behave("d", "working");
        s.run("add d D --cwd repo --after c@review");
        s.run("tick");
        assert!(s.worktree("d").join("rework.txt").exists(), "{}", s.log());
        assert_eq!(s.goal("d")["base_ref"], "pefleet/c");
    });
}

/// `add` refuses such a name. One that the setting makes must not stop the rounds or `check`.
#[test]
fn a_branch_that_add_would_refuse_does_not_block_the_queue() {
    story(|s| {
        s.repository();
        s.set("PEFLEET_BRANCH_PREFIX", "_wip/+");
        s.behave("a", "working");
        s.run("add a A --cwd repo");
        s.run("tick");
        assert_eq!(s.status("a"), "running", "{}", s.log());
        s.run("check");
        s.run("tick");
        let why = s.refused("add b B --cwd repo --branch _wip/+a");
        assert!(why.contains("malformed branch"), "{why}");
    });
}

// --- The target, and placeholders ----------------------------------------------------

#[test]
fn the_target_and_the_state_fill_prompts_and_files() {
    story(|s| {
        s.repository();
        let remote = s.stage.dir.join("remote.git");
        run_git(
            &s.stage.dir,
            &["init", "-q", "--bare", remote.to_str().unwrap()],
        );
        s.git(&["remote", "add", "origin", remote.to_str().unwrap()]);
        s.git(&["push", "-q", "origin", "main:trunk"]);
        s.git(&["fetch", "-q"]);
        write(&s.home().join("prompts/t.md"), "To {{target}}.");
        let x = json!({"name": "x", "prompt_file": "t.md"});
        let mut with_file = x.clone();
        with_file["done_when"] = json!({"artifacts": ["{{state}}/{{id}}.md"]});
        s.add("a", &json!([with_file]), "--cwd repo --base origin/trunk");
        s.add("b", &json!([x]), "--cwd repo");
        s.run("tick");
        assert!(
            s.last_request("a").contains("To trunk."),
            "{}",
            s.last_request("a")
        );
        assert!(
            s.last_request("b").contains("To main."),
            "{}",
            s.last_request("b")
        );

        s.run("tick");
        assert_eq!(s.status("a"), "running", "{}", s.log());
        let request = s.last_request("a");
        assert!(request.contains("goals/a/a.md"), "{request}");
        let screen = read(&s.stage.stub.join("out/pf-a"));
        assert!(!screen.contains("{{"), "{screen}");
        // The worker can write it there.
        assert!(s.home().join("goals/a").is_dir());
        write(&s.home().join("goals/a/a.md"), "");
        s.run("tick");
        assert_eq!(s.status("a"), "done", "{}", s.log());
    });
}

#[test]
fn the_target_is_a_branch_that_is_settled_with_the_worktree() {
    story(|s| {
        s.repository();
        s.set("PEFLEET_MAX_PARALLEL", "4");
        write(&s.home().join("prompts/t.md"), "To {{target}}.");
        let x = json!({"name": "x", "prompt_file": "t.md"});
        let y = json!({"name": "y", "prompt_file": "t.md"});
        let linked = s.stage.dir.join("linked");
        s.git(&["branch", "feat"]);
        s.git(&["worktree", "add", "-q", linked.to_str().unwrap(), "feat"]);
        s.add("a", &json!([x, y]), "--cwd repo");
        s.add("b", &json!([x, y]), "--cwd linked");
        s.run("tick");
        assert!(
            s.last_request("b").contains("To feat."),
            "{}",
            s.last_request("b")
        );
        s.git(&["switch", "-q", "-c", "other"]);
        s.run("tick");
        assert_eq!(s.step("a"), 1, "{}", s.log());
        assert!(
            s.last_request("a").contains("To main."),
            "{}",
            s.last_request("a")
        );

        // A tag, and a branch with a slash on a remote, when there is a remote of the same name
        s.git(&["tag", "v1"]);
        let none = s.stage.dir.join("none");
        for remote in ["origin", "release"] {
            s.git(&["remote", "add", remote, none.to_str().unwrap()]);
        }
        s.git(&["update-ref", "refs/remotes/origin/release/1.0", "main"]);
        s.add("c", &json!([x]), "--cwd repo --base v1");
        s.add("d", &json!([x]), "--cwd repo --base origin/release/1.0");
        s.run("tick");
        assert!(s.reason("c").contains("the goal has none"), "{}", s.log());
        assert_eq!(s.goal("d")["target"], "release/1.0", "{}", s.log());
    });
}

// --- A next step that cannot begin in its worktree -----------------------------------

/// The worker of a goal in a worktree is gone after its first step: its check ends it, and also does `then` there. The
/// next step needs a new worker, which cannot begin, and that is no crash.
#[track_caller]
fn a_new_worker_cannot_begin(then: &str, more: &str, act: impl Fn(&Scene), why: &str) {
    story(|s| {
        s.repository();
        let agent = s.stage.stub.join("agents/pf-a");
        s.extension("leave", &format!("rm '{}'\n{then}", agent.display()));
        let steps = json!([
            {"name": "plan", "prompt": "P", "checks": ["leave"]},
            {"name": "impl", "prompt": "I"},
        ]);
        s.add("a", &steps, &format!("--cwd repo {more}"));
        s.run("tick");
        assert_eq!(s.status("a"), "running", "{}", s.log());
        act(s);
        s.run("tick");
        assert!(s.reason("a").contains(why), "{}", s.log());
        assert!(s.log().contains(&format!("PARK a: {why}")), "{}", s.log());
        assert!(!s.log().contains("ERROR"), "{}", s.log());
        assert_eq!(s.step("a"), 1);
        assert_eq!(s.prompts("a"), 1);
    });
}

#[test]
fn a_next_step_whose_worktree_is_on_another_branch_parks_the_goal() {
    a_new_worker_cannot_begin(
        "git switch -q -c elsewhere",
        "",
        |_| {},
        "the existing worktree is on another branch",
    );
}

/// It runs again because the record of the first one is gone.
#[test]
fn a_next_step_whose_setup_fails_parks_the_goal() {
    a_new_worker_cannot_begin(
        "",
        "--setup 'test ! -e ../fail'",
        |s| {
            write(&s.worktree("a").with_file_name("fail"), "");
            s.edit_goal("a", |goal| {
                goal.as_object_mut().unwrap().remove("setup_run");
            });
        },
        "setup failed (exit code 1",
    );
}

/// A goal that names a pull request works on its branch, which is somebody's work: it starts at its tip, and it stays.
#[test]
fn a_goal_on_a_pull_request_starts_at_its_tip_and_keeps_its_branch() {
    story(|s| {
        let repo = s.repository();
        s.set("PEFLEET_WATCH_SECS", "0");
        s.set("PEFLEET_TICK_SECS", "60");
        s.git(&["switch", "-q", "-c", "feature/x"]);
        let tip = commit(&repo, "theirs.txt");
        s.git(&["switch", "-q", "main"]);
        s.git(&["branch", "gone"]);
        let pr = "--pr https://github.invalid/pull/12";
        s.run(&format!("add a A --cwd repo --branch feature/x {pr}"));
        s.run(&format!("add b B --cwd repo --branch gone {pr}3"));
        s.git(&["branch", "-q", "-D", "gone"]);
        s.behave("a", "commit:a.txt");
        s.run("tick");
        assert_eq!(s.goal("a")["base_commit"], *tip, "{}", s.log());
        assert!(s.goal("a")["base_ref"].is_null());
        assert_eq!(s.goal("a")["target"], "main");
        let why = s.reason("b");
        assert!(
            why.contains("the branch gone of this goal does not exist here"),
            "{why}"
        );
        assert!(!s.git(&["branch", "--list", "gone"]).contains("gone"));
        s.run("tick");
        assert_eq!(s.status("a"), "done", "{}", s.log());
        s.git(&["merge", "-q", "--no-edit", "feature/x"]);
        s.run("tick");
        let kept = "the branch feature/x is kept: pefleet did not create it";
        assert!(s.log().contains(kept), "{}", s.log());
        assert!(!s.git(&["branch", "--list", "feature/x"]).is_empty());
    });
}
