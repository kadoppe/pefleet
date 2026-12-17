//! Taking over work that was begun without pefleet: what `adopt` refuses, and how such a goal goes on. With an agent of
//! its own, the terminal is the subject, so those tests are in `outside/adopt.rs`.

use std::fs;
use std::path::PathBuf;

use serde_json::json;

use super::{Scene, story};
use crate::common::{commit, commit_text, git, run_git, write};

/// The branch feature/x with one commit, in a worktree outside of the usual place, and steps for it. Gives back the
/// worktree and the commit.
#[track_caller]
fn existing_work(s: &Scene) -> (PathBuf, String) {
    let repo = s.repository();
    s.extension("ci", "exit 0");
    let old = s.stage.dir.join("elsewhere");
    run_git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feature/x",
            old.to_str().unwrap(),
        ],
    );
    let tip = commit(&old, "old.txt");
    usual_steps(s);
    (old, tip)
}

/// The words that make the existing work the goal x at this step. It starts in the repository, unless `more` says
/// otherwise.
fn adopt(at: &str, more: &str) -> String {
    let cwd = if more.contains("--cwd") {
        ""
    } else {
        " --cwd repo"
    };
    format!("adopt x 'GOAL X' --steps-file steps.json --branch feature/x --at {at}{cwd} {more}")
}

/// What a refusal must leave as it was: the queue, the branches and the worktrees
fn world(s: &Scene) -> String {
    let queue = fs::read_to_string(s.stage.queue()).unwrap();
    let refs = s.git(&["for-each-ref"]);
    let worktrees = s.git(&["worktree", "list"]);
    format!("{queue}\n{refs}\n{worktrees}")
}

/// pefleet has to refuse the command, say why, and leave everything as it was.
#[track_caller]
fn refused(s: &Scene, why: &str, line: &str) {
    let before = world(s);
    let said = s.refused(line);
    assert!(said.contains(why), "pefleet {line}: no {why:?} in: {said}");
    assert_eq!(world(s), before, "pefleet {line} has changed something");
    assert!(!s.home().join("queue.json.lock").exists(), "{line}");
}

#[test]
fn adopt_refuses_what_it_cannot_understand() {
    story(|s| {
        let (old, _) = existing_work(s);
        let old = old.display();
        let usage = "usage: adopt <id>";
        refused(s, usage, "adopt x");
        refused(
            s,
            usage,
            "adopt x X --steps-file steps.json --branch feature/x",
        );
        refused(s, usage, "adopt x X --branch feature/x --at review");
        for (why, at, more) in [
            ("there is no step zzz", "zzz", String::new()),
            ("--park needs a reason", "impl", "--park ''".into()),
            ("unknown option: --after", "impl", "--after a".into()),
            ("without a value: --base", "impl", "--base".into()),
            (
                "option given twice: --base",
                "impl",
                format!("--worktree {old} --base main --base feature/x"),
            ),
            (
                "--agent needs --worktree",
                "impl",
                "--agent searcher".into(),
            ),
            ("no gate has the watcher cj", "final", "--asked cj=k".into()),
            ("needs WATCHER=KEY", "final", "--asked ci".into()),
            ("needs WATCHER=KEY", "final", "--asked 'ci= '".into()),
            (
                "cannot parse",
                "impl",
                format!("--worktree {old} --timeout-min soon"),
            ),
        ] {
            refused(s, why, &adopt(at, &more));
        }
        let line = format!(
            "adopt X X --steps-file steps.json --branch feature/x --at impl --cwd repo --worktree {old}"
        );
        refused(s, "malformed ID", &line);
        s.set("PEFLEET_WORKTREE", "0");
        refused(s, "needs worktrees", &adopt("impl", ""));
        s.set("PEFLEET_WORKTREE", "1");
        let steps = json!([{"name": "impl", "prompt_file": "absent.md"}]);
        write(&s.stage.dir.join("steps.json"), &steps.to_string());
        let why = "no such file in prompts: absent.md";
        refused(s, why, &adopt("impl", &format!("--worktree {old}")));
    });
}

#[test]
fn adopt_refuses_a_branch_or_worktree_that_it_cannot_use() {
    story(|s| {
        let (old, _) = existing_work(s);
        let (dir, repo) = (s.stage.dir.to_path_buf(), s.repo());
        let at = |path: &PathBuf| format!("--worktree {}", path.display());
        let other = |branch: &str, more: &str| adopt("impl", more).replace("feature/x", branch);

        s.git(&["update-ref", "refs/remotes/origin/only-there", "main"]);
        refused(s, "no local branch only-there", &other("only-there", ""));
        // Also where the disk does not tell the case of a name
        refused(
            s,
            "no local branch FEATURE/x",
            &other("FEATURE/x", &at(&old)),
        );
        refused(
            s,
            "Use --worktree to take that over too",
            &adopt("impl", ""),
        );
        refused(s, "not a worktree of", &adopt("impl", &at(&dir)));
        run_git(&dir, &["init", "-q", "other"]);
        refused(
            s,
            "not a worktree of",
            &adopt("impl", &at(&dir.join("other"))),
        );
        refused(s, "main checkout cannot", &adopt("impl", &at(&repo)));
        refused(s, "main checkout is on the branch main", &other("main", ""));
        let outside = format!("{} --cwd {}", at(&old), dir.display());
        refused(s, "not a git repository", &adopt("impl", &outside));

        run_git(&old, &["switch", "-q", "-c", "part-1"]);
        refused(s, "on another branch", &adopt("impl", &at(&old)));
        refused(s, "on another branch", &adopt("review", &at(&old)));
        run_git(&old, &["checkout", "-q", "--detach"]);
        refused(s, "detached HEAD", &adopt("split", &at(&old)));
        run_git(&old, &["switch", "-q", "feature/x"]);

        // What git would refuse when the goal gets its worktree
        let place = dir.join("repo.worktrees/x");
        fs::create_dir_all(&place).unwrap();
        refused(
            s,
            "something is in the place of the worktree",
            &adopt("impl", ""),
        );
        fs::remove_dir(&place).unwrap();
        commit_text(&repo, "old.txt", "new");
        let (stopped, _) = git().merged(&["-C", old.to_str().unwrap(), "rebase", "main"]);
        assert!(!stopped, "the rebase has to stop at the conflict");
        refused(s, "in the middle of a rebase", &adopt("impl", ""));
        run_git(&old, &["rebase", "--abort"]);
        run_git(&old, &["switch", "-q", "-c", "part-2"]);
        s.git(&[
            "worktree",
            "add",
            "-q",
            "-b",
            "part-3",
            place.to_str().unwrap(),
        ]);
        fs::rename(&place, dir.join("gone")).unwrap();
        refused(s, "git still lists it", &adopt("impl", ""));
        s.git(&["worktree", "prune"]);

        // A worker that starts there later could not find the repository.
        let bare = dir.join("bare.git");
        s.git(&["clone", "-q", "--bare", ".", bare.to_str().unwrap()]);
        let fx = dir.join("fx");
        run_git(
            &bare,
            &["worktree", "add", "-q", fx.to_str().unwrap(), "feature/x"],
        );
        let inside = format!("{} --cwd {}", at(&fx), fx.display());
        refused(s, "Say with --cwd", &adopt("impl", &inside));

        run_git(&old, &["switch", "-q", "feature/x"]);
        fs::rename(&old, dir.join("elsewhere.gone")).unwrap();
        refused(s, "Run git worktree prune first", &adopt("impl", ""));
        s.git(&["worktree", "prune"]);
        s.run(&adopt("impl", ""));
        assert_eq!(s.goal("x")["worktree"], serde_json::Value::Null);
    });
}

#[test]
fn adopt_settles_the_base_and_the_target() {
    story(|s| {
        let (old, tip) = existing_work(s);
        let alone = s.git(&["commit-tree", "-m", "alone", "main^{tree}"]);
        s.git(&["branch", "unrelated", &alone]);
        let at = format!("--worktree {}", old.display());
        for (why, more) in [
            (
                "cannot tell which branch the work is meant for",
                "--base feature/x".to_string(),
            ),
            (
                "cannot tell which branch the work is meant for",
                format!("--base {tip}"),
            ),
            ("no commit in common", "--base unrelated".into()),
            ("not an ancestor", "--base-commit unrelated".into()),
            ("no such commit: zzz", "--base-commit zzz".into()),
        ] {
            refused(s, why, &adopt("impl", &format!("{at} {more}")));
        }

        // From inside the worktree, where HEAD is the goal itself. A worker that starts again needs a directory that
        // outlives the worktree.
        s.run(&adopt("impl", &format!("{at} --cwd {}", old.display())));
        let x = s.goal("x");
        let main = s.tip("main");
        let repo = s.repo();
        let found = (&x["base_commit"], &x["base_ref"], &x["target"], &x["cwd"]);
        let expected = (&json!(main), &json!("HEAD"), &json!("main"), &json!(repo));
        assert_eq!(found, expected);
        s.run("rm x");

        s.git(&["update-ref", "refs/remotes/origin/next", "main"]);
        s.git(&["remote", "add", "origin", "nowhere"]);
        s.run(&adopt(
            "impl",
            &format!("{at} --base origin/next --base-commit {tip}"),
        ));
        let x = s.goal("x");
        assert_eq!(
            (&x["base_commit"], &x["target"]),
            (&json!(tip), &json!("next"))
        );
    });
}

#[test]
fn adopt_refuses_what_another_goal_uses_or_will_use() {
    story(|s| {
        let (old, _) = existing_work(s);
        let at = format!("--worktree {}", old.display());
        s.set("PEFLEET_MAX_PARALLEL", "1");
        s.run("add b B --branch feature/x --cwd repo/sub");
        refused(
            s,
            "the goal b uses the branch feature/x",
            &adopt("impl", &at),
        );
        s.run("rm b");

        // clean would remove the worktree of a done goal.
        s.run(&adopt("impl", &at));
        s.run("done x");
        let y = adopt("impl", &at).replace("adopt x", "adopt y");
        refused(s, "the goal x uses this worktree", &y);
        refused(s, "duplicate ID", &adopt("impl", &at));
        s.run("rm x");

        // A goal that has not started yet would find the worktree at its own place.
        let place = s.stage.dir.join("repo.worktrees/y");
        fs::create_dir_all(place.parent().unwrap()).unwrap();
        s.git(&[
            "worktree",
            "move",
            old.to_str().unwrap(),
            place.to_str().unwrap(),
        ]);
        s.run("add y Y --cwd repo");
        let there = format!("--worktree {}", place.display());
        refused(
            s,
            "the goal y will use this worktree",
            &adopt("impl", &there),
        );
        s.run("done y");
        s.run(&adopt("impl", &there));
        s.run("rm x");
        s.run("rm y");

        s.behave("b", "working");
        s.run("add b B --resources db --cwd repo");
        s.run("tick");
        let why = "another goal holds resources that x would hold from now on: db";
        refused(
            s,
            why,
            &adopt("impl", &format!("{there} --resources db --park stuck")),
        );
        let steps = json!([
            {"name": "impl", "prompt": "I", "resources": ["db"]},
            {"name": "review", "type": "gate", "hold": true},
        ]);
        write(&s.stage.dir.join("steps.json"), &steps.to_string());
        refused(s, "would hold from now on: db", &adopt("review", &there));

        usual_steps(s);
        // So that only the resource keeps it waiting
        s.set("PEFLEET_MAX_PARALLEL", "9");
        s.run(&adopt(
            "impl",
            &format!("{there} --resources db --resources api"),
        ));
        s.run("tick");
        assert_eq!(s.status("x"), "waiting", "{}", s.log());
        assert_eq!(s.goal("x")["resources"], json!(["db", "api"]));
    });
}

/// Five steps: work, a gate, work, work on any branch, and a gate with a watcher
fn usual_steps(s: &Scene) {
    let steps = json!([
        {"name": "design", "prompt": "DESIGN"},
        {"name": "review", "type": "gate"},
        {"name": "impl", "prompt": "IMPL"},
        {"name": "split", "prompt": "SPLIT", "any_branch": true},
        {"name": "final", "type": "gate", "watch": ["ci"]},
    ]);
    write(&s.stage.dir.join("steps.json"), &steps.to_string());
}

/// How many places were opened for workers
fn opened(s: &Scene) -> usize {
    s.stage.count("calls.log", "workspace create")
}

/// A step that may end on any branch lets the worktree be on another one from there on.
#[test]
fn an_adopted_goal_may_be_on_another_branch_after_a_step_that_allows_any() {
    story(|s| {
        let (old, tip) = existing_work(s);
        run_git(&old, &["switch", "-q", "-c", "part-1"]);
        let at = format!("--worktree {}", old.display());
        s.run(&adopt("final", &at));
        assert_eq!(s.status("x"), "gate");
        s.run("rm x");

        s.run(&adopt("split", &format!("{at} --park halfway")));
        assert_eq!(s.goal("x")["reached"]["split"]["commit"], json!(tip));
        s.behave("x", "working");
        s.run("continue x");
        s.run("tick");
        assert_eq!(s.started_in("x"), old);
    });
}

/// What differs between the terminals is where a worker starts. `adopt` only says that in the queue, and the tests of
/// worktrees from outside start workers in a subdirectory on every terminal.
#[test]
fn an_adopted_goal_without_an_agent_gets_one_in_its_worktree_when_it_goes_on() {
    story(|s| {
        let (old, _) = existing_work(s);
        s.set("PEFLEET_WORKTREE_SETUP", "touch ran-setup");
        let at = format!("--worktree {} --cwd repo/sub", old.display());
        s.run(&adopt("review", &at));
        assert_eq!(s.goal("x")["workdir"], json!(old.join("sub")));
        s.run("tick");
        assert_eq!(opened(s), 0, "nobody works at a gate");

        s.run("approve x");
        s.run("tick");
        assert_eq!(opened(s), 1);
        assert_eq!(s.started_in("x"), old.join("sub"));
        s.run("tick");
        assert_eq!(s.step("x"), 3, "{}", s.log());
        assert!(
            !old.join("ran-setup").exists(),
            "the worktree was set up before"
        );
        assert!(!s.stage.dir.join("repo.worktrees").exists());
    });
}

#[test]
fn an_adopted_goal_without_an_agent_can_be_sent_back_and_parked() {
    story(|s| {
        let (old, _) = existing_work(s);
        let at = format!("--worktree {}", old.display());
        s.run(&adopt("review", &at));
        s.behave("x", "working");
        s.run("reject x 'More detail'");
        s.run("tick");
        assert_eq!(s.status("x"), "running", "{}", s.log());
        let request = s.last_request("x");
        for part in ["More detail", "GOAL X", "DESIGN"] {
            assert!(request.contains(part), "no {part:?} in: {request}");
        }
        assert_eq!(s.started_in("x"), old);
        s.finish("x");
        s.run("tick");
        assert_eq!(s.status("x"), "gate");
        s.run("done x");
        s.run("rm x");
        s.stage.end_agent("pf-x");

        s.run(&adopt(
            "impl",
            &format!("{at} --park 'waits for an answer'"),
        ));
        assert_eq!(s.reason("x"), "waits for an answer");
        s.run("tick");
        assert_eq!(s.status("x"), "park");
        let before = s.prompts("x");
        let why = s.refused("accept x");
        assert!(why.contains("has not been given this step"), "{why}");
        assert_eq!(s.status("x"), "park");
        s.behave("x", "working");
        s.run("continue x 'Use the first one'");
        s.run("tick");
        assert_eq!(s.status("x"), "running", "{}", s.log());
        assert_eq!(s.prompts("x"), before + 1);
        assert!(s.last_request("x").contains("IMPL"));
        // Now it was given the step, and can time out with it.
        s.edit_goal("x", |x| x["started_at"] = json!(0));
        s.run("tick");
        assert_eq!(s.status("x"), "park");
        s.finish("x");
        s.run("accept x");
        assert_eq!(s.step("x"), 3, "{}", s.log());
        s.run("done x");
        s.run("rm x");
        s.stage.end_agent("pf-x");

        s.run(&adopt("design", &format!("{at} --park 'first step'")));
        s.run("continue x");
        s.run("tick");
        assert_eq!(s.status("x"), "running", "{}", s.log());
        assert_eq!(s.worktree("x"), old);
    });
}

#[test]
fn an_adopted_branch_without_a_worktree_gets_one_at_the_usual_place() {
    story(|s| {
        let (old, tip) = existing_work(s);
        s.git(&["worktree", "remove", old.to_str().unwrap()]);
        s.set("PEFLEET_WORKTREE_SETUP", "touch ran-setup");
        s.run(&adopt("review", ""));
        assert!(s.goal("x")["worktree"].is_null());
        s.run("approve x");
        let known = &s.goal("x")["reached"]["impl"]["commit"];
        assert_eq!(known, &json!(tip), "the commit is known without a worktree");
        s.run("tick");
        let place = s.stage.dir.join("repo.worktrees/x");
        assert!(place.join("old.txt").exists() && place.join("ran-setup").exists());
        assert_eq!(s.goal("x")["base_commit"], json!(s.tip("main")));
        let branch = run_git(&place, &["symbolic-ref", "--short", "HEAD"]);
        assert_eq!(branch, "feature/x");

        // A name that `add` refuses for a branch of its own
        s.git(&["branch", "x+y", "feature/x"]);
        let y = adopt("review", "").replace("adopt x", "adopt y");
        s.run(&y.replace("feature/x", "x+y"));
        assert_eq!(s.status("y"), "gate");
        s.run("check");
        s.run("tick");
    });
}

#[test]
fn an_adopted_goal_starts_over_at_the_usual_place_after_clean() {
    story(|s| {
        let (old, _) = existing_work(s);
        s.set("PEFLEET_WORKTREE_SETUP", "touch ran-setup");
        let place = s.stage.dir.join("repo.worktrees/x");
        fs::create_dir_all(place.parent().unwrap()).unwrap();
        let (from, to) = (old.to_str().unwrap(), place.to_str().unwrap());
        s.git(&["worktree", "move", from, to]);
        // As from inside the worktree
        s.run(&adopt("final", &format!("--worktree {to} --cwd {to}/sub")));
        s.run("approve x");
        s.run("clean x");
        assert!(!place.exists());

        s.run("reset x");
        s.run("tick");
        assert_eq!(s.status("x"), "running", "{}", s.log());
        assert_eq!(s.started_in("x"), place.join("sub"));
        assert!(place.join("ran-setup").exists());
    });
}

#[test]
fn goals_after_an_adopted_one_start_from_the_commit_of_its_step() {
    story(|s| {
        let (old, tip) = existing_work(s);
        s.run(&adopt("final", &format!("--worktree {}", old.display())));
        commit(&old, "more.txt");
        for id in ["b", "c", "d"] {
            s.behave(id, "working");
        }
        s.run("add b B --cwd repo --after x@final");
        s.run("add c C --cwd repo --after x@impl");
        s.run("tick");
        for id in ["b", "c"] {
            assert_eq!(s.goal(id)["base_commit"], json!(tip), "{id}\n{}", s.log());
        }

        s.run("done b");
        s.run("done c");
        s.run("approve x");
        s.run("add d D --cwd repo --after x");
        s.run("tick");
        let d = &s.goal("d")["base_commit"];
        assert_eq!(d, &json!(s.tip("feature/x")), "{}", s.log());
    });
}
