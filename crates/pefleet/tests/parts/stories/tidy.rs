//! Cleaning up after goals that are over: which goals leave the queue, whether their worktrees and branches go with them,
//! and what keeps them. How git proves that work is merged is in `workspace.rs`. What `list` and `tidy` say, and what
//! happens while somebody acts between two looks of one pass, is in `outside/worktrees.rs`, because a story sees neither
//! what a command prints nor a second process.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

use pefleet::engine::Failure;
use pefleet_kernel::Queue;
use pefleet_kernel::tidying::Next;
use serde_json::{Value, json};

use super::{Scene, story};
use crate::common::{read, run_git, write};

/// Goals that are done, each with a commit of its own and a note
#[track_caller]
fn finished(s: &Scene, ids: &[&str]) {
    if !s.repo().exists() {
        s.repository();
    }
    s.set("PEFLEET_WATCH_SECS", "0");
    s.set("PEFLEET_MAX_PARALLEL", "9");
    // A round stops cleaning up after this time. Here it has to get to the end also on a busy computer.
    s.set("PEFLEET_TICK_SECS", "60");
    for id in ids {
        s.run(&format!("add {id} 'goal {id}' --cwd repo"));
        s.behave(id, &format!("commit:{id}.txt"));
    }
    s.run("tick");
    s.run("tick");
    for id in ids {
        assert_eq!(s.status(id), "done", "{}", s.log());
        note(s, id);
    }
}

fn note(s: &Scene, id: &str) {
    write(&s.home().join(format!("goals/{id}/design.md")), "a note");
}

#[track_caller]
fn merged(s: &Scene, id: &str) {
    let message = format!("merge {id}");
    s.git(&[
        "merge",
        "-q",
        "--no-ff",
        "-m",
        &message,
        &format!("pefleet/{id}"),
    ]);
}

#[track_caller]
fn has_branch(s: &Scene, name: &str) -> bool {
    !s.git(&["for-each-ref", &format!("refs/heads/{name}")])
        .is_empty()
}

/// Where the worktree of a goal is, or was
fn place(s: &Scene, id: &str) -> PathBuf {
    s.stage.dir.join("repo.worktrees").join(id)
}

#[track_caller]
fn is_in_queue(s: &Scene, id: &str) -> bool {
    let queue: Value = serde_json::from_str(&read(&s.stage.queue())).unwrap();
    let mut goals = queue["goals"].as_array().unwrap().iter();
    goals.any(|goal| goal["id"] == id)
}

/// Nothing is left of the goal but its notes, and its entry beside them.
#[track_caller]
fn gone(s: &Scene, id: &str) {
    assert!(
        !is_in_queue(s, id),
        "{id} is still in the queue\n{}",
        s.log()
    );
    assert!(!place(s, id).exists());
    assert!(!has_branch(s, &format!("pefleet/{id}")));
    let dir = s.home().join("goals").join(id);
    assert_eq!(read(&dir.join("design.md")), "a note");
    let entry: Value = serde_json::from_str(&read(&dir.join("goal.json"))).unwrap();
    assert_eq!(
        (&entry["id"], &entry["status"]),
        (&json!(id), &json!("done"))
    );
    s.run("check");
}

/// Nothing of the goal has changed.
#[track_caller]
fn whole(s: &Scene, id: &str) {
    assert_eq!(s.status(id), "done", "{}", s.log());
    assert_eq!(s.worktree(id), place(s, id));
    assert!(place(s, id).exists());
    assert!(has_branch(s, &format!("pefleet/{id}")));
    let dir = s.home().join("goals").join(id);
    assert_eq!(read(&dir.join("design.md")), "a note");
    assert!(!dir.join("goal.json").exists());
}

/// What the kernel says that cleaning up does next for a goal
#[track_caller]
fn next(s: &Scene, id: &str) -> Next {
    let queue: Value = serde_json::from_str(&read(&s.stage.queue())).unwrap();
    let queue = Queue::from_json(queue).unwrap();
    queue.tidy_next(queue.goal(id).unwrap())
}

/// How many places of workers were closed
fn closed(s: &Scene) -> usize {
    s.stage.count("calls.log", "workspace close")
}

/// How many notifications have this in their title
fn notices(s: &Scene, text: &str) -> usize {
    let all = read(&s.stage.stub.join("notify.log"));
    all.lines().filter(|title| title.contains(text)).count()
}

/// `tidy` cleans up, and fails because something has to stay.
#[track_caller]
fn tidy_keeps(s: &Scene) {
    let done = s.try_run("tidy");
    assert!(
        matches!(done, Err(Failure::Exit(1))),
        "{done:?}\n{}",
        s.log()
    );
}

#[test]
fn a_merged_goal_leaves_with_its_branch_and_one_that_a_person_cleans_keeps_its_branch() {
    story(|s| {
        finished(s, &["a", "b", "c"]);
        let was = s.git(&["rev-parse", "--short=12", "pefleet/a"]);
        s.run("tick");
        for id in ["a", "b", "c"] {
            whole(s, id);
        }
        assert_eq!(closed(s), 0);

        merged(s, "a");
        // git cannot see that b is in main.
        s.git(&["merge", "-q", "--squash", "pefleet/b"]);
        s.git(&["commit", "-q", "-m", "b in one commit"]);
        s.run("tick");
        gone(s, "a");
        whole(s, "b");
        whole(s, "c");
        assert_eq!((closed(s), s.notices()), (1, 0));
        let log = s.log();
        let deleted = format!("TIDY a: deleted the branch pefleet/a (was {was}, in main)");
        assert!(log.contains(&deleted), "{log}");
        let notes = s.home().join("goals/a");
        let left = format!(
            "TIDY a: removed from the queue. Its notes are in {}",
            notes.display()
        );
        assert!(log.contains(&left), "{log}");
        assert!(!log.contains("KEEP"), "{log}");

        // A person says that this one is over. Nothing proves that, so its branch stays.
        s.run("clean b");
        s.run("tick");
        assert!(!is_in_queue(s, "b"));
        assert!(has_branch(s, "pefleet/b"));
        assert!(!place(s, "b").exists());
        let kept = "TIDY b: the branch pefleet/b is kept: it is not in main. To delete it: git branch -D pefleet/b";
        assert!(s.log().contains(kept), "{}", s.log());
    });
}

/// A file that only `git status` with the usual settings shows keeps the worktree, and the person hears it once. After
/// that, cleaning up tries again only after `PEFLEET_WATCH_SECS`.
#[test]
fn what_is_not_committed_keeps_a_worktree_which_goes_at_the_next_try() {
    story(|s| {
        finished(s, &["a"]);
        merged(s, "a");
        s.git(&["config", "status.showUntrackedFiles", "no"]);
        let draft = place(s, "a").join("draft");
        write(&draft, "x");
        for _ in 0..3 {
            s.run("tick");
        }
        whole(s, "a");
        let why = format!(
            "uncommitted or untracked files in {}",
            place(s, "a").display()
        );
        assert_eq!(s.goal("a")["kept"]["why"], why);
        assert!(draft.exists());
        assert_eq!(closed(s), 0);
        assert!(s.goal("a")["workdir"].is_string());
        assert_eq!(s.log().matches("KEEP a: ").count(), 1, "{}", s.log());
        assert_eq!(notices(s, "pefleet: a cannot be cleaned up"), 1);

        s.set("PEFLEET_WATCH_SECS", "300");
        fs::remove_file(&draft).unwrap();
        s.run("tick");
        whole(s, "a");
        assert_eq!(s.goal("a")["kept"]["why"], why, "too early to try again");
        s.edit_goal("a", |goal| {
            let at = &mut goal["kept"]["at"];
            *at = (at.as_i64().unwrap() - 301).into();
        });
        s.run("tick");
        gone(s, "a");
    });
}

/// Goals at a gate, parked or at work, a worker that is busy, and one on an errand, also if their work is merged
#[test]
fn only_done_goals_whose_workers_are_free_leave() {
    story(|s| {
        s.repository();
        s.set("PEFLEET_MAX_PARALLEL", "9");
        s.set("PEFLEET_WATCH_SECS", "0");
        let steps = json!([{"name": "impl", "prompt": "I"}, {"name": "final", "type": "gate"}]);
        for id in ["gate", "parked", "running"] {
            s.add(id, &steps, "--cwd repo");
        }
        s.behave("gate", "commit:gate.txt");
        s.behave("parked", "human");
        s.behave("running", "working");
        s.run("tick");
        s.run("tick");
        merged(s, "gate");
        s.run("tick");
        s.run("tidy");
        for id in ["gate", "parked", "running"] {
            assert!(place(s, id).exists() && has_branch(s, &format!("pefleet/{id}")));
        }
        let statuses = ["gate", "parked", "running"].map(|id| s.status(id));
        assert_eq!(statuses, ["gate", "park", "running"]);

        finished(s, &["a"]);
        merged(s, "a");
        for status in ["working 50", "blocked 51"] {
            s.stage.agent("pf-a", status);
            s.run("tick");
            whole(s, "a");
        }
        assert_eq!(closed(s), 0);
        s.stage.agent("pf-a", "idle 52");
        s.run("tick");
        gone(s, "a");

        // The errand can still change the work.
        s.extension("ci", "exit 0");
        let watched = json!([{"name": "impl", "prompt": "I"}, {"name": "final", "type": "gate", "watch": ["ci"]}]);
        s.add("e", &watched, "--cwd repo");
        s.behave("e", "commit:e.txt");
        s.to_gate("e");
        note(s, "e");
        s.run("approve e");
        assert_eq!(s.status("e"), "done");
        s.extension("ci", "printf 'ci:1\\nThe build fails\\n'; exit 10");
        s.behave("e", "working");
        s.run("tick");
        assert!(s.goal("e")["errand"].is_object(), "{}", s.goal("e"));
        merged(s, "e");
        s.stage.agent("pf-e", "idle 50");
        s.run("tidy");
        whole(s, "e");
        assert_eq!(
            next(s, "e"),
            Next::Later("its worker is on an errand".into())
        );
    });
}

/// Branches that pefleet did not create, that other goals start from, and worktrees in which other goals work, also
/// under another name
#[test]
fn what_others_use_stays() {
    story(|s| {
        s.repository();
        s.git(&["branch", "mine"]);
        finished(s, &["a", "b"]);
        s.run("add c C --cwd repo --branch mine");
        s.behave("c", "commit:c.txt");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("c"), "done");
        merged(s, "a");
        merged(s, "b");
        s.git(&["merge", "-q", "--no-edit", "mine"]);
        let inside = place(s, "a");
        s.behave("d", "working");
        s.run(&format!("add d D --cwd '{}'", inside.display()));
        s.set("PEFLEET_WORKTREE", "0");
        s.run("tick");
        s.set("PEFLEET_WORKTREE", "1");
        assert_eq!(s.status("d"), "running");
        whole(s, "a");
        assert_eq!(next(s, "a"), Next::Later("d works in its worktree".into()));
        assert!(!is_in_queue(s, "b") && !is_in_queue(s, "c"));
        assert!(!has_branch(s, "pefleet/b"));
        assert!(has_branch(s, "mine"));
        assert!(!place(s, "c").exists());
        let kept = "the branch mine is kept: pefleet did not create it";
        assert!(s.log().contains(kept), "{}", s.log());
        s.finish("d");
        s.run("tick");
        s.run("tick");
        assert!(!is_in_queue(s, "a"), "{}", s.log());

        // The kernel compares names, and does not see this one.
        finished(s, &["f"]);
        merged(s, "f");
        let link = s.stage.dir.join("link");
        symlink(s.stage.dir.join("repo.worktrees"), &link).unwrap();
        s.set("PEFLEET_WORKTREE", "0");
        s.behave("g", "working");
        s.run(&format!("add g G --cwd '{}'", link.join("f").display()));
        s.run("tick");
        s.set("PEFLEET_WORKTREE", "1");
        assert_eq!(s.status("g"), "running");
        assert_eq!(next(s, "f"), Next::Worktree);
        whole(s, "f");
        // A goal that a person has set to done can still have a busy worker.
        s.run("done g");
        s.run("tick");
        whole(s, "f");
        s.stage.agent("pf-g", "idle 50");
        s.run("tick");
        gone(s, "f");

        finished(s, &["h"]);
        merged(s, "h");
        s.set("PEFLEET_BASE", "pefleet/h");
        s.run("tick");
        assert!(!is_in_queue(s, "h"));
        assert!(has_branch(s, "pefleet/h"));
        let kept = "the branch pefleet/h is kept: other goals start from it (PEFLEET_BASE)";
        assert!(s.log().contains(kept), "{}", s.log());
    });
}

/// The work of a goal counts from its start, or from the last reset. A branch on which nobody has committed since is in
/// every target, but no person has seen a result.
#[test]
fn commits_of_others_and_from_before_a_reset_are_not_the_work() {
    story(|s| {
        s.repository();
        s.set("PEFLEET_WATCH_SECS", "0");
        s.behave("a", "working");
        s.run("add a A --cwd repo");
        s.run("tick");
        s.git(&["commit", "-q", "--allow-empty", "-m", "by somebody else"]);
        run_git(&s.worktree("a"), &["merge", "-q", "--ff-only", "main"]);
        s.finish("a");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
        note(s, "a");
        s.run("tick");
        whole(s, "a");

        s.run("reset a");
        // git writes down whole seconds, and only a commit after the reset counts.
        s.age("a", "reset_at", 1);
        s.behave("a", "commit:a.txt");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
        merged(s, "a");

        // Nothing has been committed since this reset.
        s.run("reset a");
        s.behave("a", "done");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
        s.run("tick");
        whole(s, "a");

        // A commit after the reset is work.
        s.run("reset a");
        s.age("a", "reset_at", 1);
        s.behave("a", "commit:again.txt");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
        merged(s, "a");
        s.run("tick");
        gone(s, "a");
    });
}

/// A goal that another one starts from leaves after that one, and the target of a goal is that of its own.
#[test]
fn a_chain_leaves_from_its_end_and_each_goal_needs_its_own_target() {
    story(|s| {
        finished(s, &["a"]);
        s.behave("b", "working");
        s.run("add b B --cwd repo --after a");
        merged(s, "a");
        s.run("tick");
        assert_eq!(s.status("b"), "running");
        // The worktree is of no use to b, but the queue names a, and b may start from its branch.
        assert_eq!(s.status("a"), "done");
        assert!(!place(s, "a").exists());
        assert!(has_branch(s, "pefleet/a"));
        assert_eq!(next(s, "a"), Next::Needed(vec!["b".into()]));
        s.finish("b");
        run_git(
            &s.worktree("b"),
            &["commit", "-q", "--allow-empty", "-m", "more"],
        );
        s.run("tick");
        assert_eq!(
            (s.status("a"), s.status("b")),
            ("done".into(), "done".into())
        );
        assert!(has_branch(s, "pefleet/a"));
        note(s, "b");
        merged(s, "b");
        s.run("tick");
        gone(s, "b");
        gone(s, "a");

        finished(s, &["c"]);
        s.behave("d", "commit:d.txt");
        s.run("add d D --cwd repo --base pefleet/c");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("d"), "done");
        note(s, "d");
        merged(s, "c");
        merged(s, "d");
        s.run("tick");
        // d is in main, but its target is pefleet/c.
        assert!(!is_in_queue(s, "c"));
        assert_eq!(s.goal("d")["target"], "pefleet/c");
        whole(s, "d");
        s.run("clean d");
        s.run("tick");
        assert!(!is_in_queue(s, "d"));
        assert!(has_branch(s, "pefleet/d"));
    });
}

/// A pass or a `clean` that was cut off somewhere, and files that git would lose
#[test]
fn cleaning_up_goes_on_where_it_was_cut_off() {
    story(|s| {
        finished(s, &["a", "b", "c", "d", "e"]);
        for id in ["a", "b", "c", "d"] {
            merged(s, id);
        }
        // git is done, and the queue does not know it yet.
        for id in ["a", "e"] {
            s.edit_goal(id, |goal| {
                goal["cleaning"] = goal["workdir"].take();
                goal.as_object_mut().unwrap().remove("workdir");
            });
            let place = place(s, id);
            s.git(&["worktree", "remove", place.to_str().unwrap()]);
        }
        s.set("PEFLEET_TIDY", "0");
        s.run("clean e");
        let e = s.goal("e");
        assert!(e["worktree"].is_null() && e["cleaning"].is_null(), "{e}");
        assert!(e["cleaned_at"].is_i64(), "{e}");
        assert_eq!(closed(s), 1);
        assert!(has_branch(s, "pefleet/e"));
        let removed = format!("CLEAN e: removed the worktree {}", place(s, "e").display());
        assert!(s.log().contains(&removed), "{}", s.log());

        // The branch is still there, with and without the entry on the disk.
        s.run("clean b c");
        let b = s.goal("b");
        write(&s.home().join("goals/b/goal.json"), &b.to_string());
        s.git(&["branch", "-q", "-D", "pefleet/c"]);
        // Half of the files are gone.
        fs::remove_file(place(s, "d").join("README.txt")).unwrap();
        tidy_keeps(s);
        for id in ["a", "b", "c"] {
            gone(s, id);
        }
        whole(s, "d");
        let why = s.goal("d")["kept"]["why"].as_str().unwrap().to_owned();
        assert!(why.contains(place(s, "d").to_str().unwrap()), "{why}");
        assert!(!is_in_queue(s, "e") && has_branch(s, "pefleet/e"));
    });
}

#[test]
fn an_entry_that_is_not_from_pefleet_keeps_its_goal() {
    story(|s| {
        finished(s, &["a"]);
        merged(s, "a");
        let entry = s.home().join("goals/a/goal.json");
        write(&entry, r#"{"id": "a"}"#);
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
        assert!(has_branch(s, "pefleet/a"));
        assert_eq!(read(&entry), r#"{"id": "a"}"#);
        let why = s.goal("a")["kept"]["why"].as_str().unwrap().to_owned();
        assert!(why.contains("goal.json is not from pefleet"), "{why}");
        assert_eq!(notices(s, "cannot be cleaned up"), 1);
        fs::remove_file(&entry).unwrap();
        s.run("tick");
        gone(s, "a");
    });
}

/// Its notes stay, so another goal must not take its ID until a person deletes them.
#[test]
fn the_id_of_a_goal_that_has_left_is_free_once_its_notes_are_deleted() {
    story(|s| {
        s.repository();
        let old = s.stage.dir.join("elsewhere");
        let old = old.to_str().unwrap();
        s.git(&["worktree", "add", "-q", "-b", "feature/x", old]);
        finished(s, &["a"]);
        merged(s, "a");
        s.run("tick");
        gone(s, "a");
        let notes = s.home().join("goals/a");

        let why = s.refused("add a again --cwd repo");
        let rm = s.settings().command("rm a");
        let finished = format!(
            "a was finished before, and its notes are in {}. Use another ID, or delete them with: {rm}",
            notes.display()
        );
        assert!(why.contains(&finished), "{why}");
        write(
            &s.stage.dir.join("steps.json"),
            r#"[{"name": "impl", "prompt": "I"}]"#,
        );
        let adopt = format!(
            "adopt a A --steps-file steps.json --branch feature/x --at impl --worktree {old} --cwd repo"
        );
        let why = s.refused(&adopt);
        assert!(why.contains("a was finished before"), "{why}");
        let why = s.refused("add b B --cwd repo --after a");
        assert!(why.contains("b: unknown goal in after: a"), "{why}");
        let left = format!(
            "a is finished and has left the queue (see {})",
            notes.join("goal.json").display()
        );
        assert!(why.contains(&left), "{why}");
        for id in ["a", "b"] {
            assert!(!is_in_queue(s, id));
        }

        s.run("rm a");
        assert!(!notes.exists());
        s.refused("rm a");
        s.run("add a again --cwd repo");
    });
}
