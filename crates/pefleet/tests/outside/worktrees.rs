//! Goals with a worktree of their own

use std::fs;
use std::path::PathBuf;
use std::thread::sleep;
use std::time::Duration;

use pefleet::engine::local_time;
use serde_json::json;

use crate::common::{read, write};
use crate::scene::{Scene, play, play_on_one_terminal, play_only_on};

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

/// Goals that are done, each with a commit of its own
pub fn finished(s: &mut Scene, ids: &[&str]) {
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
    }
}

/// Goals that are done, each with a commit of its own that is merged
pub fn merged(s: &mut Scene, ids: &[&str]) {
    finished(s, ids);
    for id in ids {
        s.git(&format!("merge -q --no-edit pefleet/{id}"));
    }
}

/// What `list` says about a goal
#[track_caller]
fn row(s: &Scene, id: &str) -> String {
    let list = s.run("list");
    let row = list.lines().find(|row| row.starts_with(&format!("{id} ")));
    row.unwrap_or_else(|| panic!("no {id}: {list}")).into()
}

/// The lines of `tidy` about goals, without the log
fn about_goals(said: &str) -> Vec<&str> {
    let lines = said.lines();
    lines
        .filter(|line| ["a: ", "b: "].iter().any(|id| line.starts_with(id)))
        .collect()
}

#[track_caller]
pub fn is_whole(s: &Scene, id: &str) {
    assert!(s.worktree(id).join(format!("{id}.txt")).exists());
    assert_eq!(s.status(id), "done");
    assert!(!s.tip(&format!("pefleet/{id}")).is_empty());
    assert!(!s.goal_dir(id).join("goal.json").exists());
}

#[track_caller]
pub fn has_gone(s: &Scene, id: &str) {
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
        assert_eq!((s.asked_to_close(), s.notices()), (0, 0));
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
        assert!(s.asked_to_close() > 0);
        assert_eq!(s.closed(), 0, "it has refused");

        s.on_close("exit 0");
        s.run("tidy");
        has_gone(s, "a");
        has_gone(s, "b");
        assert_eq!(s.closed(), 2);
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

/// A worker that has its goal done and commits nothing but its own file, although there are others
#[track_caller]
fn gets_done_with_only_its_own_file(s: &Scene, id: &str) {
    let worktree = s.worktree(id);
    fs::write(worktree.join(format!("{id}.txt")), "").unwrap();
    let worktree = worktree.display();
    s.git(&format!("-C '{worktree}' add {id}.txt"));
    s.git(&format!("-C '{worktree}' commit -q -m {id}"));
    s.run("tick");
    assert_eq!(s.status(id), "done");
}

/// The setup copies skills for the agent, and git does not ignore them.
#[test]
fn files_that_the_setup_has_left_do_not_keep_a_worktree() {
    play_on_one_terminal(|s| {
        // Otherwise nobody gets done beside these files.
        s.set("PEFLEET_REQUIRE_COMMIT", "0");
        let skills = "mkdir -p .agent/skills && echo one > .agent/skills/one.md";
        s.set("PEFLEET_WORKTREE_SETUP", skills);
        s.set("PEFLEET_WATCH_SECS", "0");
        // As in `merged`
        s.set("PEFLEET_TICK_SECS", "60");
        s.repository();
        for id in ["a", "b", "c", "d"] {
            s.run(&format!("add {id} 'goal {id}'"));
            s.behave(id, "done");
            s.run("tick");
            gets_done_with_only_its_own_file(s, id);
        }
        let skills = |id: &str| s.worktree(id).join(".agent/skills");
        assert!(skills("a").join("one.md").exists());
        fs::write(skills("c").join("one.md"), "changed").unwrap();
        fs::write(skills("d").join("two.md"), "added").unwrap();

        s.run("clean a");
        assert!(!s.worktree("a").exists());
        for id in ["b", "c", "d"] {
            s.git(&format!("merge -q --no-edit pefleet/{id}"));
        }
        s.run("tick");
        has_gone(s, "b");
        for id in ["c", "d"] {
            is_whole(s, id);
            let said = s.refused(&format!("clean {id}"));
            assert!(said.contains("uncommitted or untracked files"), "{said}");
            assert!(skills(id).join("one.md").exists());
        }
    });
}

/// The second run finds what the first one has left.
#[test]
fn files_of_a_setup_that_had_to_run_twice_do_not_keep_a_worktree() {
    play_on_one_terminal(|s| {
        s.repository();
        s.set("PEFLEET_REQUIRE_COMMIT", "0");
        let fixed = s.home().join("fixed");
        let setup = format!("echo one > skill.md; test -e '{}'", fixed.display());
        s.set("PEFLEET_WORKTREE_SETUP", &setup);
        s.run("add a A");
        s.behave("a", "done");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        fs::write(fixed, "").unwrap();
        s.run("continue a");
        s.run("tick");
        // A setup that has failed runs again, and the worker starts only after that.
        assert_eq!(s.goal("a")["setup_run"]["ok"], true);
        gets_done_with_only_its_own_file(s, "a");
        assert!(s.worktree("a").join("skill.md").exists());
        s.run("clean a");
        assert!(!s.worktree("a").exists());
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

/// The name of an agent goes away when a person renames it, or ends it and starts another one in its place.
#[test]
fn a_place_that_somebody_uses_is_not_closed() {
    play_on_one_terminal(|s| {
        merged(s, &["a", "b"]);
        let pane = s.goal("a")["pane"].as_str().unwrap().to_string();
        s.agent_is_now("a", "mine", &pane);
        s.agent_is_now("b", "pf-b", "w77:p1");
        s.run("tick");
        is_whole(s, "a");
        is_whole(s, "b");
        let said = s.run("list");
        assert!(said.contains("in main, another agent is in its place"));
        assert!(said.contains("in main, its worker is in another workspace"));
        s.refused("clean a");
        s.refused("clean b");
        is_whole(s, "a");
        is_whole(s, "b");
        assert_eq!(s.asked_to_close(), 0);
    });
}

#[test]
fn a_goal_that_a_person_resets_while_its_place_closes_keeps_its_worktree() {
    play(|s| {
        merged(s, &["a"]);
        s.behave("a", "working");
        s.on_close("\"$PEFLEET\" reset a");
        s.run("tick");
        assert_eq!(s.closed(), 1);
        assert!(s.worktree("a").join("a.txt").exists());
        assert_eq!(s.status("a"), "pending");
        assert!(!s.log().contains("KEEP"));
    });
}

/// The rounds leave goals alone with `PEFLEET_TIDY=0`, and a person cleans up with `tidy`.
#[test]
fn tidy_says_why_goals_stay_and_fails_if_it_has_to_keep_something() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_TIDY", "0");
        finished(s, &["a", "b"]);
        s.git("merge -q --ff-only pefleet/a");
        s.run("tick");
        assert!(!s.run("list").contains("not in main"));
        is_whole(s, "a");
        let said = s.refused("tidy a");
        assert!(
            said.contains("usage: tidy (for a single goal, use clean)"),
            "{said}"
        );
        let said = s.run("tidy");
        assert_eq!(about_goals(&said), ["b: not in main yet"], "{said}");
        has_gone(s, "a");
        is_whole(s, "b");

        s.git("merge -q --no-edit pefleet/b");
        write(&s.worktree("b").join("draft"), "x");
        let said = s.refused("tidy");
        let kept = format!(
            "b: kept: uncommitted or untracked files in {}",
            s.worktree("b").display()
        );
        assert_eq!(about_goals(&said), [kept.as_str()], "{said}");
        fs::remove_file(s.worktree("b").join("draft")).unwrap();
        let said = s.run("tidy");
        assert!(about_goals(&said).is_empty(), "{said}");
        has_gone(s, "b");
        let said = s.run("rm b");
        assert!(
            said.contains("Deleted the notes of b, which had left the queue"),
            "{said}"
        );
        assert!(!s.goal_dir("b").exists());
    });
}

/// After git has removed the worktree, and before the queue says so
#[test]
fn a_goal_that_a_person_resets_while_its_worktree_goes_starts_again() {
    play_on_one_terminal(|s| {
        merged(s, &["a"]);
        s.before_git("worktree remove", 1, "\"$PEFLEET\" reset a");
        s.behave("a", "working");
        s.run("tick");
        let reset =
            "INFO a: its worktree was removed, but a person has changed the goal in the meantime";
        assert!(s.log().contains(reset), "{}", s.log());
        assert_eq!(s.status("a"), "pending");
        assert!(s.has_branch("pefleet/a"));
        assert_eq!(s.closed(), 1);

        // Unlike the stand-in, a real terminal ends the worker with its place.
        s.worker_exits("a");
        s.run("tick");
        assert_eq!(s.status("a"), "running");
        assert!(s.worktree("a").join("a.txt").exists());
        assert!(!s.log().contains("TIDY"), "{}", s.log());
    });
}

/// While git says what is merged, and the worktrees have gone already
#[test]
fn a_goal_that_comes_while_git_is_asked_keeps_the_branch_that_it_needs() {
    play_on_one_terminal(|s| {
        merged(s, &["a", "c"]);
        s.set("PEFLEET_TIDY", "0");
        s.run("clean a c");
        s.behave("b", "working");
        s.behave("d", "working");
        let add = "\"$PEFLEET\" add b B --after a >/dev/null 2>&1; \"$PEFLEET\" add d D --base pefleet/c >/dev/null 2>&1";
        s.before_git("--merged", 1, add);
        s.run("tidy");
        assert!(s.status("b") == "pending" && s.status("d") == "pending");
        for id in ["a", "c"] {
            assert_eq!(s.status(id), "done", "{}", s.log());
            assert!(s.has_branch(&format!("pefleet/{id}")));
            assert!(!s.goal_dir(id).join("goal.json").exists());
        }
        s.run("check");
        s.set("PEFLEET_TIDY", "1");
        let a = row(s, "a");
        assert!(a.contains("in main, needed by b"), "{a}");
        let c = row(s, "c");
        assert!(c.contains("its branch is used by d"), "{c}");

        s.set("PEFLEET_TIDY", "0");
        s.run("rm b");
        s.run("rm d");
        s.run("tidy");
        has_gone(s, "a");
        has_gone(s, "c");
    });
}

/// The worker of b was free when the pass began.
#[test]
fn a_worker_that_gets_busy_while_another_worktree_goes_keeps_its_own() {
    play_on_one_terminal(|s| {
        merged(s, &["a", "b"]);
        let agent = s.stage.stub.join("agents/pf-b");
        s.before_git(
            "worktree remove",
            1,
            &format!("echo 'working 50' > '{}'", agent.display()),
        );
        s.run("tick");
        has_gone(s, "a");
        is_whole(s, "b");
        let b = row(s, "b");
        assert!(b.contains("in main, its worker is working"), "{b}");
        s.stage.agent("pf-b", "blocked 51");
        let b = row(s, "b");
        assert!(b.contains("in main, its worker is at a dialog"), "{b}");
    });
}

/// A round stops cleaning up after `PEFLEET_TICK_SECS`, once it has done something.
#[test]
fn cleaning_up_that_takes_long_goes_on_in_the_next_round() {
    play_on_one_terminal(|s| {
        merged(s, &["a", "b"]);
        s.set("PEFLEET_TICK_SECS", "0.001");
        s.run("tick");
        assert!(!s.worktree("a").exists());
        is_whole(s, "b");
        let b = row(s, "b");
        assert!(b.contains("in main, cleaned up in the next round"), "{b}");
        s.set("PEFLEET_TICK_SECS", "1");
        s.run("run");
        has_gone(s, "a");
        has_gone(s, "b");
    });
}

/// The commit is on the branch, so nothing is lost. But no person has said that this goal is over.
#[test]
fn a_goal_that_gets_a_commit_while_its_worktree_goes_does_not_leave() {
    play_on_one_terminal(|s| {
        merged(s, &["a"]);
        let commit = "git -C '{}' commit -q --allow-empty -m late";
        s.on_close(&commit.replace("{}", s.worktree("a").to_str().unwrap()));
        s.run("tick");
        s.run("tick");
        assert!(!s.worktree("a").exists());
        assert_eq!(s.status("a"), "done");
        assert!(s.has_branch("pefleet/a"));
        assert!(s.run("list").contains("not in main any more"));

        s.run("clean a");
        s.run("tick");
        assert!(s.has_left("a") && s.has_branch("pefleet/a"));
    });
}

/// Between the proof that it is merged and its deletion
#[test]
fn a_branch_that_gets_a_commit_at_the_last_moment_stays_with_its_goal() {
    play_on_one_terminal(|s| {
        merged(s, &["a"]);
        s.set("PEFLEET_TIDY", "0");
        s.run("clean a");
        let before = s.tip("pefleet/a");
        let late = "git update-ref refs/heads/pefleet/a $(git commit-tree -p pefleet/a -m late 'pefleet/a^{tree}')";
        s.before_git("update-ref", 1, late);
        let said = s.refused("tidy");
        assert!(said.contains("a: has changed meanwhile"), "{said}");
        let after = s.tip("pefleet/a");
        assert_ne!(after, before, "nothing has happened in between");
        assert_eq!(s.status("a"), "done");
        assert!(!s.log().contains("deleted the branch"), "{}", s.log());

        // A person has cleaned the goal, so it leaves. Nothing proves that the new commit is merged.
        s.run("tidy");
        assert!(s.has_left("a"));
        assert_eq!(s.tip("pefleet/a"), after);
    });
}

#[test]
fn cleaning_up_does_not_begin_if_git_does_not_answer() {
    play_on_one_terminal(|s| {
        merged(s, &["a"]);
        let repo = PathBuf::from(s.goal("a")["repo"].as_str().unwrap());
        let (git, away) = (repo.join(".git"), repo.join("away"));
        fs::rename(&git, &away).unwrap();
        s.run("tick");
        fs::rename(&away, &git).unwrap();
        is_whole(s, "a");
        for word in ["KEEP", "TIDY"] {
            assert!(!s.log().contains(word), "{}", s.log());
        }
        s.run("tick");
        has_gone(s, "a");
    });
}

#[test]
fn a_goal_without_a_target_says_why_a_person_has_to_clean_it() {
    play_on_one_terminal(|s| {
        merged(s, &["a", "b"]);
        s.edit("a", "target", json!(""));
        s.edit("b", "target", json!("gone"));
        s.run("tick");
        let list = s.run("list");
        for (id, why) in [
            ("a", "it has no target branch"),
            ("b", "its target branch gone does not exist"),
        ] {
            is_whole(s, id);
            let row = list.lines().find(|row| row.starts_with(id)).unwrap();
            assert!(row.contains(&format!("{why}: clean it yourself")), "{row}");
        }
    });
}

/// Another pefleet, such as the daemon, cleans up after two goals when `list` has read the queue and the branches.
#[test]
fn nobody_says_that_work_is_not_merged_while_another_pefleet_cleans_up() {
    play_on_one_terminal(|s| {
        merged(s, &["a", "b"]);
        // The time for cleaning up is over after the first step, so a has its branch and its entry left, and b has all.
        s.set("PEFLEET_TICK_SECS", "0.001");
        s.run("tick");
        s.set("PEFLEET_TICK_SECS", "60");
        assert!(!s.worktree("a").exists() && s.has_branch("pefleet/a"));
        assert_eq!(s.goal("a")["tidied"], true);
        is_whole(s, "b");

        // First it has only deleted the branch, and the entry is still to go.
        s.before_git("--merged", 1, "git update-ref -d refs/heads/pefleet/a");
        let said = s.run("list");
        assert!(!s.has_branch("pefleet/a"));
        assert!(!said.contains("not in main"), "{said}");
        assert_eq!(said.matches("cleaned up in the next round").count(), 2);

        s.before_git("--merged", 1, "\"$PEFLEET\" tidy >/dev/null 2>&1");
        let said = s.run("list");
        has_gone(s, "a");
        has_gone(s, "b");
        for wrong in ["not in main", "its branch is gone"] {
            assert!(!said.contains(wrong), "{said}");
        }
    });
}

/// The daemon has read a queue in which nothing is left but a goal that is not merged, and asks git about that. Meanwhile
/// a person takes this one out and adds another.
#[test]
fn the_daemon_stays_if_the_queue_changes_while_it_asks_git() {
    play_on_one_terminal(|s| {
        s.repository();
        s.set("PEFLEET_WAIT_HUMAN", "1");
        s.run("add a A");
        s.behave("a", "commit:a.txt");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
        s.behave("b", "working");
        // The first question is that of cleaning up, and the second one that of the decision whether to stay.
        let person = "\"$PEFLEET\" rm a >/dev/null 2>&1; \"$PEFLEET\" add b B >/dev/null 2>&1";
        s.before_git("--no-merged", 2, person);
        let mut daemon = s.daemon();
        s.wait_until("b runs or the daemon ends", || {
            s.log().contains("START b") || !daemon.is_running()
        });
        assert!(s.log().contains("START b"), "{}", s.log());
    });
}

/// A person has cleaned b before it was merged. When it leaves the queue, nobody looks at its branch again.
#[test]
fn a_branch_that_is_merged_while_another_worktree_goes_does_not_stay() {
    play_on_one_terminal(|s| {
        merged(s, &["a"]);
        s.set("PEFLEET_TIDY", "0");
        s.run("add b B");
        s.behave("b", "commit:b.txt");
        s.run("tick");
        s.run("tick");
        s.run("clean b");
        s.before_git("worktree remove", 1, "git merge -q --no-edit pefleet/b");
        s.run("tidy");
        has_gone(s, "a");
        has_gone(s, "b");
        assert!(!s.log().contains("is kept"), "{}", s.log());
    });
}

/// The worker is idle, and closing its place would also end the agent next to it.
#[test]
fn a_place_with_another_agent_next_to_the_worker_is_not_closed() {
    play_on_one_terminal(|s| {
        merged(s, &["a"]);
        let pane = s.goal("a")["pane"].as_str().unwrap().to_string();
        let next_to_it = pane.replace(":p1", ":p2");
        assert_ne!(pane, next_to_it);
        s.agent_comes("mine", &next_to_it);
        s.run("tick");
        is_whole(s, "a");
        assert_eq!(s.closed(), 0);
        assert!(s.run("list").contains("another agent is in its place"));
    });
}

#[test]
fn a_goal_on_the_branch_of_a_person_does_not_leave_either_after_a_late_commit() {
    play_on_one_terminal(|s| {
        s.repository();
        s.set("PEFLEET_WATCH_SECS", "0");
        s.set("PEFLEET_TICK_SECS", "60");
        s.git("branch mine");
        s.run("add a A --branch mine");
        s.behave("a", "commit:a.txt");
        s.run("tick");
        s.run("tick");
        s.git("merge -q --no-edit mine");
        let commit = "git -C '{}' commit -q --allow-empty -m late";
        s.on_close(&commit.replace("{}", s.worktree("a").to_str().unwrap()));
        s.run("tick");
        s.run("tick");
        assert!(!s.worktree("a").exists());
        assert_eq!(s.status("a"), "done");
        assert!(s.run("list").contains("not in main any more"));
    });
}

#[test]
fn a_goal_with_a_late_commit_does_not_leave_when_its_target_goes() {
    play_on_one_terminal(|s| {
        s.repository();
        s.set("PEFLEET_WATCH_SECS", "0");
        s.set("PEFLEET_TICK_SECS", "60");
        s.git("branch feature");
        s.run("add a A --base feature");
        s.behave("a", "commit:a.txt");
        s.run("tick");
        s.run("tick");
        s.git("branch -f feature pefleet/a");
        let commit = "git -C '{}' commit -q --allow-empty -m late";
        s.on_close(&commit.replace("{}", s.worktree("a").to_str().unwrap()));
        s.run("tick");
        assert!(!s.worktree("a").exists());
        assert!(s.run("list").contains("not in feature any more"));
        s.git("branch -D feature");
        s.run("tick");
        assert_eq!(s.status("a"), "done");

        s.run("clean a");
        s.run("tick");
        assert!(s.has_left("a") && s.has_branch("pefleet/a"));
    });
}

#[test]
fn if_the_removal_cannot_be_locked_the_worktree_stays() {
    play_on_one_terminal(|s| {
        merged(s, &["a"]);
        let locks = s.home().join("check-runs");
        let _ = std::fs::remove_dir_all(&locks);
        std::fs::write(&locks, "").unwrap();
        s.run("tick");
        is_whole(s, "a");
        assert!(!s.goal("a")["workdir"].is_null());
        assert!(s.log().contains("KEEP a: cannot lock its removal"));

        std::fs::remove_file(&locks).unwrap();
        s.run("tick");
        has_gone(s, "a");
    });
}

#[test]
fn a_commit_during_the_removal_of_another_worktree_is_seen() {
    play_on_one_terminal(|s| {
        merged(s, &["a", "b"]);
        let commit = "git -C '{}' commit -q --allow-empty -m late";
        s.on_close(&commit.replace("{}", s.worktree("b").to_str().unwrap()));
        s.run("tick");
        has_gone(s, "a");
        is_whole(s, "b");
        assert_eq!(s.closed(), 1);
    });
}

#[test]
fn two_do_not_remove_the_same_worktree() {
    play_on_one_terminal(|s| {
        merged(s, &["a"]);
        // A round comes while `clean` is at it.
        let round = "mkdir \"$STUB/once\" || exit 1; \"$PEFLEET\" tick; \"$PEFLEET\" clean a && exit 1; exit 0";
        s.on_close(round);
        s.run("clean a");
        assert!(!s.worktree("a").exists());
        assert_eq!((s.closed(), s.asked_to_close(), s.notices()), (1, 1, 0));
        assert!(!s.log().contains("KEEP"));
        s.run("tick");
        has_gone(s, "a");
    });
}

#[test]
fn no_answer_about_another_worker_in_the_worktree_keeps_it() {
    play_on_one_terminal(|s| {
        merged(s, &["a"]);
        s.set("PEFLEET_WORKTREE", "0");
        s.set("PEFLEET_TIDY", "0");
        let place = s.worktree("a");
        s.run(&format!("add d D --cwd '{}'", place.display()));
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("d"), "done");
        s.set("PEFLEET_TIDY", "1");
        s.edit("d", "backend", "gone".into());
        s.run("tick");
        is_whole(s, "a");
        let said = s.run("list");
        assert!(said.contains("d has its worktree too, and there is no terminal called gone"));
    });
}

/// An answer that is only on the screen is lost with the place.
#[test]
fn a_result_without_commits_that_no_person_has_approved_stays() {
    play_on_one_terminal(|s| {
        s.repository();
        s.set("PEFLEET_REQUIRE_COMMIT", "0");
        s.extension("gate/all", "exit 0");
        s.steps(&serde_json::json!([
            {"name": "impl", "prompt": "I"},
            {"name": "look", "type": "gate", "approve_if": ["gate/all"]},
        ]));
        s.run("add a A --steps-file steps.json");
        s.run("tick");
        sleep(Duration::from_millis(1100)); // the opening has to be later than the start, in seconds
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "done", "{}", s.log());
        assert!(s.worktree("a").exists());
        assert_eq!(s.closed(), 0);
        assert!(s.run("list").contains("it has no commits"));
    });
}

/// Nothing in the repository shows what such a goal has done. Only an approval after the work says that it is over.
#[test]
fn a_goal_without_commits_leaves_only_if_a_person_has_approved_its_end() {
    play_on_one_terminal(|s| {
        s.repository();
        s.set("PEFLEET_REQUIRE_COMMIT", "0");
        s.set("PEFLEET_MAX_PARALLEL", "9");
        // A round stops cleaning up after this time. Here it has to get to the end also on a busy computer.
        s.set("PEFLEET_TICK_SECS", "60");
        s.run("add plain A");
        let mut steps = vec![
            serde_json::json!({"name": "design", "prompt": "D"}),
            serde_json::json!({"name": "look", "type": "gate"}),
            serde_json::json!({"name": "impl", "prompt": "I"}),
        ];
        s.steps(&steps.clone().into());
        s.run("add early B --steps-file steps.json");
        steps.push(serde_json::json!({"name": "final", "type": "gate"}));
        s.steps(&steps.into());
        s.run("add approved C --steps-file steps.json");
        s.run("add again D --steps-file steps.json");
        s.run("tick");
        s.run("tick");
        for id in ["early", "approved", "again"] {
            s.run(&format!("approve {id}"));
        }
        for _ in 0..3 {
            s.run("tick");
        }
        sleep(Duration::from_millis(1100)); // the approval has to be later than the work, in seconds
        for id in ["approved", "again"] {
            assert_eq!(
                (s.status(id), s.step(id)),
                ("gate".into(), "4/4 final".into())
            );
            s.run(&format!("approve {id}"));
        }
        // What was approved before a reset says nothing about what comes after it.
        s.run("reset again");
        s.run("done again");
        for id in ["plain", "early", "approved", "again"] {
            assert_eq!(s.status(id), "done", "{id}");
        }
        s.run("tick");
        has_gone(s, "approved");
        let list = s.run("list");
        for id in ["plain", "early", "again"] {
            assert_eq!(s.status(id), "done", "{id}");
            assert!(s.worktree(id).exists() && s.has_branch(&format!("pefleet/{id}")));
            let row = list.lines().find(|row| row.starts_with(id)).unwrap();
            assert!(
                row.contains("it has no commits: clean it yourself"),
                "{row}"
            );
        }
    });
}

#[test]
fn a_worktree_that_is_not_whole_is_not_taken_over() {
    play_on_one_terminal(|s| {
        s.repository();
        s.git("worktree add -q -b mine ../mine");
        s.git("worktree lock --reason 'pefleet is still preparing it' ../mine");
        s.steps(&serde_json::json!([{"name": "impl", "prompt": "I"}]));
        let adopt = "adopt x X --steps-file steps.json --at impl --branch mine --worktree ../mine";
        let said = s.refused(adopt);
        assert!(said.contains("is no whole worktree"), "{said}");
        s.git("worktree unlock ../mine");
        s.run(adopt);
    });
}

#[test]
fn whoever_has_the_branch_in_another_worktree_hears_what_is_there_and_what_to_do() {
    play_on_one_terminal(|s| {
        s.repository();
        // As Claude Code does for a subagent
        s.git("worktree add -q -b pefleet/a .claude/worktrees/agent-1");
        let held = s.dir().join(".claude/worktrees/agent-1");
        let held = held.canonicalize().unwrap();
        let path = held.to_str().unwrap();
        let reason = || s.goal("a")["park_reason"].as_str().unwrap().to_string();

        s.run("add a A");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        let said = reason();
        for part in [
            format!("'{path}'. That worktree has no uncommitted changes"),
            "no commits that are nowhere else".into(),
            format!("If nobody works there, use `git worktree remove {path}`"),
        ] {
            assert!(said.contains(&part), "{part}: {said}");
        }

        write(&held.join("old.txt"), "old\n");
        s.git("-C .claude/worktrees/agent-1 add old.txt");
        s.git("-C .claude/worktrees/agent-1 commit -q -m old");
        write(&held.join("new.txt"), "new\n");
        s.run("continue a");
        s.run("tick");
        let said = reason();
        for part in [
            "has 1 uncommitted or untracked file. It has 1 commit that is nowhere else",
            "commit or delete these files",
        ] {
            assert!(said.contains(part), "{part}: {said}");
        }
        assert!(held.join("new.txt").exists());

        // The other way out
        s.edit("a", "branch", "other".into());
        s.run("continue a");
        s.run("tick");
        assert_eq!(s.status("a"), "running");
        assert!(s.has_branch("other"));
        assert!(held.join("new.txt").exists(), "pefleet leaves it alone");
    });
}

#[test]
fn nothing_can_wait_for_a_goal_that_has_left() {
    play_on_one_terminal(|s| {
        merged(s, &["a", "b"]);
        s.set("PEFLEET_TIDY", "0");
        s.run("add c C");
        s.run("change c --after b");
        s.run("tidy");
        assert!(s.has_left("a"));
        assert_eq!(s.status("b"), "done", "c waits for it");

        let said = s.refused("change c --after a");
        assert!(
            said.contains("a is finished and has left the queue"),
            "{said}"
        );
        s.run("change c --not-after b");
        s.run("tidy");
        assert!(s.has_left("b"));
    });
}

/// A goal was parked and removed, and its agent is still there. Then another one gets its ID, in another repository.
fn add_again_beside_the_old_agent(s: &mut Scene) {
    s.repository();
    s.steps(&json!([
        {"name": "impl", "prompt_file": "impl.md"},
        {"name": "look", "type": "gate"},
    ]));
    s.run("add x 'The first'");
    s.behave("x", "human");
    s.run("tick");
    s.run("tick");
    assert_eq!(s.status("x"), "park");
    s.run("rm x --keep");
    s.git("clone -q . ../other");
    let old = s.worktree("x");
    s.git(&format!("worktree remove '{}'", old.display()));

    s.run("add x 'The second' --cwd ../other --base origin/main --steps-file steps.json");
    s.behave("x", "working");
    s.run("tick");
    assert_eq!(s.status("x"), "park");
}

#[test]
fn a_goal_does_not_take_over_the_agent_of_a_removed_one_with_its_id() {
    for (terminal, place) in [("herdr", "in the pane w1:p1"), ("orca", "with the PID ")] {
        play_only_on(terminal, |s| {
            add_again_beside_the_old_agent(s);
            let requests = s.prompts("x");
            let reason = s.goal("x")["park_reason"].as_str().unwrap().to_string();
            for part in ["the agent pf-x", place, "close it", "pefleet continue x"] {
                assert!(reason.contains(part), "no {part:?} in: {reason}");
            }

            // Nothing is typed into it, and nothing starts beside it, whatever the person says.
            let said = s.refused("continue x 'go on'");
            assert!(said.contains("the agent pf-x"), "{said}");
            s.run("reset x");
            s.run("tick");
            assert_eq!(s.status("x"), "park");
            assert_eq!((s.prompts("x"), s.opened()), (requests, 1));
            assert!(s.goal("x")["worktree"].is_null());

            s.worker_exits("x");
            s.run("continue x");
            s.run("tick");
            assert_eq!(s.status("x"), "running");
            assert_eq!(s.opened(), 2);
            let goal = s.goal("x");
            let worktree = goal["worktree"].as_str().unwrap();
            assert!(worktree.ends_with("other.worktrees/x"), "{worktree}");
            assert!(
                s.last_request("x")
                    .contains(goal["base_commit"].as_str().unwrap())
            );
        });
    }
}

/// `reset` does not end the worker. The goal begins again with it, whether it is busy or not.
#[test]
fn no_second_agent_starts_after_a_reset_while_the_old_worker_lives() {
    play(|s| {
        s.repository();
        for (id, behavior, before) in [("busy", "working", "running"), ("idle", "human", "park")] {
            s.run(&format!("add {id} 'Do it'"));
            s.behave(id, behavior);
            s.run("tick");
            s.run("tick");
            assert_eq!(s.status(id), before);
            let places = s.opened();

            s.run(&format!("reset {id}"));
            assert_eq!(s.status(id), "pending");
            s.behave(id, "working");
            s.run("tick");
            // Whatever terminal it is, its stand-in starts the agent with this call.
            let starts = format!("agent start pf-{id} ");
            assert_eq!(s.stage.count("calls.log", &starts), 1);
            assert_eq!(s.opened(), places);
            assert_eq!((s.status(id).as_str(), s.prompts(id)), ("running", 2));
        }
    });
}

/// `rm --keep` keeps the worktree, so a goal that gets the same ID in the same repository would share it with the old agent. Rex
/// and tmux find a worker only by its place, and the new goal has none.
#[test]
fn no_second_agent_starts_in_the_worktree_of_a_removed_goal() {
    for (terminal, place) in [
        ("rex", "the agent pf-x in the session session:1"),
        ("tmux", "the agent pf-x in the pane %1 of the server "),
    ] {
        play_only_on(terminal, |s| {
            s.repository();
            s.run("add x 'The first'");
            s.behave("x", "human");
            s.run("tick");
            s.run("tick");
            assert_eq!(s.status("x"), "park");
            s.run("rm x --keep");

            s.run("add x 'The second'");
            s.behave("x", "working");
            s.run("tick");
            assert_eq!((s.opened(), s.prompts("x")), (1, 1));
            assert_eq!(s.status("x"), "park");
            let reason = s.goal("x")["park_reason"].as_str().unwrap().to_string();
            for part in [place, "close it", "continue"] {
                assert!(reason.contains(part), "no {part:?} in: {reason}");
            }
            assert!(s.run("list").contains(place));

            // Whatever the person says
            s.try_run("continue x 'go on'");
            s.run("reset x");
            s.run("tick");
            assert_eq!(s.status("x"), "park");
            assert_eq!((s.opened(), s.prompts("x")), (1, 1));

            s.worker_exits("x");
            s.run("continue x");
            s.run("tick");
            assert_eq!(s.status("x"), "running");
            assert_eq!(s.prompts("x"), 2);
        });
    }
}

/// The same at a gate: the goal has no worker of its own, and an errand starts none beside the old agent.
#[test]
fn no_worker_for_an_errand_starts_beside_the_agent_of_a_removed_goal() {
    for terminal in ["rex", "tmux"] {
        play_only_on(terminal, |s| {
            s.repository();
            s.set("PEFLEET_WATCH_SECS", "0");
            s.set("PEFLEET_ERRAND_NEW_WORKER", "1");
            s.extension("ci", "printf 'k\\nFix it\\n'; exit 10");
            s.steps(&json!([
                {"name": "impl", "prompt": "I"},
                {"name": "look", "type": "gate", "watch": ["ci"]},
            ]));
            s.run("add a A --steps-file steps.json");
            s.behave("a", "human");
            s.run("tick");
            s.run("tick");
            s.run("rm a --keep");
            s.run("add a A --steps-file steps.json");
            s.edit("a", "step", json!(1));
            s.edit("a", "status", json!("gate"));
            let listed = s.run("list");
            assert!(listed.contains("its worker is gone"), "{listed}");
            s.run("tick");
            assert_eq!((s.opened(), s.prompts("a")), (1, 1));
            assert_eq!(s.goal("a")["errands"][0]["result"], "failed");
            let said = "ERRAND a: failed: the agent pf-a in the ";
            assert!(s.log().contains(said), "{}", s.log());
        });
    }
}

/// In another repository it does not disturb the old one. In Rex, it may also be that of another queue.
#[test]
fn an_agent_with_the_same_id_elsewhere_keeps_no_goal_from_starting() {
    for terminal in ["rex", "tmux"] {
        play_only_on(terminal, |s| {
            s.repository();
            s.run("add x 'The first'");
            s.behave("x", "human");
            s.run("tick");
            s.run("tick");
            s.run("rm x --keep");
            s.git("clone -q . ../other");
            s.run("add x 'The second' --cwd ../other --base origin/main");
            s.behave("x", "working");
            s.run("tick");
            assert_eq!((s.status("x").as_str(), s.prompts("x")), ("running", 2));
        });
    }
}

/// The worker of a goal at a gate is gone, and another queue has started one for a goal with the same ID.
#[test]
fn an_errand_does_not_go_to_the_agent_of_another_queue() {
    play_only_on("herdr", |s| {
        s.repository();
        s.set("PEFLEET_WATCH_SECS", "0");
        s.extension("ci", "printf 'k\\nFix it\\n'; exit 10");
        s.steps(&json!([
            {"name": "impl", "prompt": "I"},
            {"name": "look", "type": "gate", "watch": ["ci"]},
        ]));
        s.run("add a A --steps-file steps.json");
        s.run("tick");
        s.worker_exits("a");
        s.agent_comes("pf-a", "w9:p1");
        fs::write(s.stage.stub.join("cwd").join("pf-a"), "/somewhere/else").unwrap();
        s.stage.agent("pf-a", "idle 1");
        s.edit("a", "step", json!(1));
        s.edit("a", "status", json!("gate"));
        s.run("tick");
        assert_eq!(s.prompts("a"), 1);
        assert_eq!(s.goal("a")["errands"][0]["result"], "failed");
        let said = "ERRAND a: failed: the agent pf-a in the pane w9:p1 (/somewhere/else)";
        assert!(s.log().contains(said), "{}", s.log());
    });
}

/// An agent belongs to its goal also after a person has moved it, with and without a worktree.
#[test]
fn a_worker_that_was_moved_gets_the_next_step() {
    for worktrees in [true, false] {
        play_only_on("herdr", |s| {
            if worktrees {
                s.repository();
            }
            s.steps(&json!([
                {"name": "impl", "prompt": "I"},
                {"name": "look", "type": "gate"},
                {"name": "more", "prompt": "M"},
            ]));
            s.run("add a A --steps-file steps.json");
            s.run("tick");
            s.run("tick");
            assert_eq!(s.status("a"), "gate");
            s.agent_is_now("a", "pf-a", "w9:p1");
            s.behave("a", "working");
            s.run("approve a");
            s.run("tick");
            assert_eq!((s.status("a").as_str(), s.prompts("a")), ("running", 2));
            assert_eq!(s.opened(), 1);

            // The same name in another place is somebody else.
            let cwd = s.stage.stub.join("cwd").join("pf-a");
            fs::write(cwd, "/somewhere/else").unwrap();
            s.edit("a", "status", json!("park"));
            let said = s.refused("continue a");
            assert!(said.contains("the pane w9:p1 (/somewhere/else)"), "{said}");
            assert_eq!(s.prompts("a"), 2);
        });
    }
}

/// The same for a goal that is under way: its worker has ended, and nobody has noticed before the name was taken again.
#[test]
fn a_nudge_does_not_go_to_the_agent_of_another_queue() {
    play_only_on("herdr", |s| {
        s.repository();
        s.run("add a A");
        s.behave("a", "working");
        s.run("tick");
        s.worker_exits("a");
        s.agent_comes("pf-a", "w9:p1");
        fs::write(s.stage.stub.join("cwd").join("pf-a"), "/somewhere/else").unwrap();
        s.stage.agent("pf-a", "idle 9");
        // It has been idle for long enough.
        s.edit("a", "idle_since", json!(1));
        s.run("tick");
        assert_eq!((s.status("a").as_str(), s.prompts("a")), ("park", 1));
        let reason = s.goal("a")["park_reason"].as_str().unwrap().to_string();
        assert!(
            reason.contains("the agent pf-a in the pane w9:p1"),
            "{reason}"
        );
    });
}

/// The goal x goes on with work that somebody has begun, at its last gate. Gives back when `adopt` was called, as
/// pefleet shows it.
fn take_over(s: &mut Scene, more: &str) -> String {
    s.repository();
    s.steps(&json!([
        {"name": "impl", "prompt": "I"},
        {"name": "final", "type": "gate"},
    ]));
    let place = s.existing_work("old");
    s.agent_of_a_person("searcher", "w90:p1", &place);
    s.run(&format!(
        "adopt x X --steps-file steps.json --branch old --worktree {place} --at final{more}"
    ));
    local_time(s.goal("x")["adopted"]["at"].as_i64().unwrap())
}

#[test]
fn whoever_took_an_agent_over_hears_when_and_how_to_end_it() {
    play_only_on("herdr", |s| {
        let at = take_over(s, " --agent searcher");
        s.run("approve x");
        let how = format!("taken over (adopt at {at}, with the agent searcher)");
        for command in ["list", "tidy"] {
            let said = s.run(command);
            for part in [
                how.as_str(),
                "pefleet clean x (if the agent pf-x still runs, this does not end it, but says how to)",
            ] {
                assert!(said.contains(part), "no {part:?} in: {said}");
            }
        }

        let said = s.run("clean x");
        for part in [
            format!("The agent pf-x was {how}, so it keeps running\n"),
            "  To end it if nobody needs it: herdr pane close w90:p1\n".into(),
            "  To give it its old name back: herdr agent rename pf-x searcher\n".into(),
        ] {
            assert!(said.contains(&part), "no {part:?} in: {said}");
        }
        assert_eq!(s.asked_to_close(), 0);
    });
}

/// A person may have moved it. But it can also be the agent of another queue, and that one must not be closed.
#[test]
fn nobody_is_told_to_close_a_pane_that_was_not_taken_over() {
    play_only_on("herdr", |s| {
        take_over(s, " --agent searcher");
        s.run("approve x");
        s.agent_is_now("x", "pf-x", "w7:p1");
        let said = s.run("clean x");
        assert!(
            said.contains("An agent called pf-x is in the pane w7:p1 now"),
            "{said}"
        );
        for part in ["keeps running", "pane close", "agent rename"] {
            assert!(!said.contains(part), "{part:?} in: {said}");
        }

        s.terminal_answers(false);
        let said = s.run("rm x");
        assert!(
            said.contains("does not say whether it still runs"),
            "{said}"
        );
        assert!(!said.contains("keeps running"), "{said}");
    });
}

#[test]
fn a_worker_that_replaced_an_agent_does_not_count_as_taken_over() {
    play_only_on("herdr", |s| {
        let at = take_over(s, " --agent searcher");
        s.worker_exits("x");
        s.run("reject x 'Again' --to impl");
        s.run("tick");
        assert_eq!(s.opened(), 1);
        assert!(s.goal("x")["adopted"]["agent"].is_null());
        s.run("done x");
        s.run("tick");
        let listed = s.run("list");
        let how = format!("taken over (adopt at {at}): clean it yourself: ");
        assert!(listed.contains(&how), "{listed}");
        assert!(listed.contains("this also closes its worker"), "{listed}");
        let said = s.run("clean x");
        assert!(!said.contains("taken over"), "{said}");
        assert_eq!(s.closed(), 1);
    });
}

#[test]
fn cleaning_up_leaves_work_that_was_taken_over_to_a_person() {
    play_on_one_terminal(|s| {
        let at = take_over(s, "");
        s.run("approve x");
        s.git("merge -q --no-edit old");
        s.run("tick");
        let said = s.run("tidy");
        let line = format!("x: taken over (adopt at {at}): clean it yourself: ");
        assert!(said.contains(&line), "{said}");
        assert!(said.ends_with(" pefleet clean x\n"), "{said}");
        assert_eq!(s.status("x"), "done");
        assert!(s.dir().join("../old").exists());

        s.run("clean x");
        s.run("tick");
        assert!(s.has_left("x") && s.has_branch("old"));
        let kept = "the branch old is kept: pefleet did not create it";
        assert!(s.log().contains(kept), "{}", s.log());
    });
}

/// Nobody has worked for this goal. Herdr finds an agent by its name, and this one works for another queue.
#[test]
fn an_agent_elsewhere_does_not_keep_a_worktree_that_was_taken_over() {
    play_only_on("herdr", |s| {
        take_over(s, "");
        s.run("approve x");
        s.agent_of_a_person("pf-x", "w50:p1", "..");
        s.run("clean x");
        assert!(!s.dir().join("../old").exists());
        assert_eq!(s.asked_to_close(), 0);
    });
}

/// A goal at the gate after its work was split, whose worker is gone and has left the worktree on the branch `on`
fn split_and_left_on(s: &mut Scene, on: &str) {
    s.repository();
    s.steps(&json!([
        {"name": "impl", "prompt_file": "impl.md"},
        {"name": "split", "prompt": "S", "any_branch": true},
        {"name": "look", "type": "gate"},
    ]));
    s.run("add a A --steps-file steps.json");
    s.behave("a", "commit:one.txt");
    s.run("tick");
    s.behave("a", "branch:pefleet/a-1");
    s.run("tick");
    s.run("tick");
    assert_eq!(s.status("a"), "gate", "{}", s.log());
    let segments = json!({"segments": [{"branch": "pefleet/a-1"}, {"branch": "pefleet/a-2"}]});
    fs::create_dir_all(s.goal_dir("a")).unwrap();
    fs::write(s.goal_dir("a").join("segments.json"), segments.to_string()).unwrap();
    s.git("branch pefleet/a-2 pefleet/a-1");
    s.git("branch mine pefleet/a-1");
    s.git(&format!("-C {} switch -q {on}", s.worktree("a").display()));
    s.worker_exits("a");
}

fn branch_of(s: &Scene) -> String {
    let place = s.worktree("a");
    let said = s.git(&format!("-C {} branch --show-current", place.display()));
    said.trim().into()
}

#[test]
fn a_split_goal_that_is_sent_back_goes_on_on_its_own_branch() {
    play_on_one_terminal(|s| {
        split_and_left_on(s, "pefleet/a-1");
        assert_eq!(s.goal("a")["other_branches"], json!(["pefleet/a-1"]));
        let segment = s.tip("pefleet/a-1");
        s.behave("a", "working");
        s.run("reject a 'Not yet' --to impl");
        s.run("tick");
        assert_eq!(s.status("a"), "running", "{}", s.goal("a")["park_reason"]);
        assert_eq!(branch_of(s), "pefleet/a");
        assert_eq!(s.tip("pefleet/a-1"), segment);
        assert!(s.log().contains("switched back from pefleet/a-1"));
        let request = s.last_request("a");
        assert!(
            request.contains("other branches: pefleet/a-1. The worktree is back"),
            "{request}"
        );
        assert!(!request.contains("switch back to"), "{request}");
    });
}

/// It was split before pefleet wrote down where a step has ended, or the worker has stopped on a branch on which none has.
#[test]
fn a_split_goal_on_a_branch_that_the_queue_does_not_know_waits_for_a_person() {
    for (on, known) in [
        ("pefleet/a-1", json!(null)),
        ("pefleet/a-2", json!(["pefleet/a-1"])),
    ] {
        play_on_one_terminal(|s| {
            split_and_left_on(s, on);
            s.edit("a", "other_branches", known.clone());
            s.run("reject a 'Not yet' --to impl");
            s.run("tick");
            assert_eq!(s.status("a"), "park");
            let reason = s.goal("a")["park_reason"].as_str().unwrap().to_string();
            for part in [
                on,
                "No step of the goal is known to have ended there",
                "switch it to pefleet/a,",
                "then use continue",
            ] {
                assert!(reason.contains(part), "no {part:?} in: {reason}");
            }
            assert_eq!(branch_of(s), on);

            // What the reason says is enough.
            let place = s.worktree("a");
            let safely = "--no-guess --no-overwrite-ignore";
            s.git(&format!(
                "-C {} switch -q {safely} pefleet/a",
                place.display()
            ));
            s.behave("a", "working");
            s.run("continue a");
            s.run("tick");
            assert_eq!(s.status("a"), "running", "{}", s.goal("a")["park_reason"]);
            assert_eq!(branch_of(s), "pefleet/a");
            assert!(s.last_request("a").contains("Not yet"));
        });
    }
}

#[test]
fn a_split_goal_is_not_switched_back_if_somebody_could_lose_something() {
    play_on_one_terminal(|s| {
        split_and_left_on(s, "pefleet/a-1");
        let draft = s.worktree("a").join("draft");
        fs::write(&draft, "").unwrap();
        s.run("reject a 'Not yet' --to impl");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        let reason = s.goal("a")["park_reason"].as_str().unwrap().to_string();
        for part in ["uncommitted changes: 1", "commit them there", "continue"] {
            assert!(reason.contains(part), "no {part:?} in: {reason}");
        }
        assert_eq!(branch_of(s), "pefleet/a-1");

        // What the reason says is enough.
        fs::remove_file(&draft).unwrap();
        s.behave("a", "working");
        s.run("continue a");
        s.run("tick");
        assert_eq!(s.status("a"), "running", "{}", s.goal("a")["park_reason"]);
        assert_eq!(branch_of(s), "pefleet/a");
    });
    play_on_one_terminal(|s| {
        split_and_left_on(s, "mine");
        s.run("reject a 'Not yet' --to impl");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        let reason = s.goal("a")["park_reason"].as_str().unwrap().to_string();
        assert!(reason.contains("switch it to pefleet/a"), "{reason}");
        assert_eq!(branch_of(s), "mine");
    });
}

/// A goal whose worker has committed something and then asked for a person. It is parked, and nothing is merged.
fn parked(s: &mut Scene) {
    s.repository();
    s.run("add a A");
    s.behave("a", "human");
    s.run("tick");
    s.run("tick");
    assert_eq!(s.status("a"), "park");
    let place = s.worktree("a");
    write(&place.join("work.txt"), "work\n");
    s.git(&format!("-C '{}' add work.txt", place.display()));
    s.git(&format!("-C '{}' commit -q -m work", place.display()));
}

#[track_caller]
fn is_not_in_the_queue(s: &Scene, id: &str) {
    let queue = fs::read_to_string(s.home().join("queue.json")).unwrap();
    assert!(!queue.contains(&format!("\"id\": \"{id}\"")), "{queue}");
}

#[test]
fn rm_closes_the_worker_and_removes_the_worktree_but_not_the_branch() {
    play(|s| {
        parked(s);
        let work = s.tip("pefleet/a");
        // The stand-in for Herdr leaves the agent there without its place.
        s.on_close("rm -f \"$STUB/agents/pf-a\"");
        let said = s.run("rm a");
        is_not_in_the_queue(s, "a");
        assert_eq!(s.closed(), 1);
        assert!(!s.worktree("a").exists());
        assert_eq!(s.tip("pefleet/a"), work);
        for part in [
            "Removed a\n",
            "Closed the place of its worker: ",
            "Removed the worktree ",
            "The branch pefleet/a stays",
        ] {
            assert!(said.contains(part), "no {part:?} in: {said}");
        }

        // Nothing of the old one is in the way of a new goal.
        s.run("add a Again --branch another");
        s.behave("a", "working");
        s.run("tick");
        assert_eq!((s.status("a").as_str(), s.opened()), ("running", 2));
    });
}

/// Without worktrees, only the place is for pefleet to end.
#[test]
fn rm_closes_the_worker_of_a_goal_without_a_worktree() {
    play(|s| {
        s.run("add a A");
        s.behave("a", "human");
        s.run("tick");
        s.run("tick");
        let said = s.run("rm a");
        assert_eq!(s.closed(), 1);
        assert!(!said.contains("worktree"), "{said}");
    });
}

#[test]
fn rm_closes_the_worker_but_keeps_a_worktree_with_something_that_is_nowhere_else() {
    play_on_one_terminal(|s| {
        for (id, change, why) in [
            ("a", "", "uncommitted or untracked files in "),
            ("b", "checkout -q --detach", "its HEAD is detached at "),
        ] {
            if id == "a" {
                s.repository();
            }
            s.run(&format!("add {id} 'Do it'"));
            s.behave(id, "human");
            s.run("tick");
            s.run("tick");
            let place = s.worktree(id);
            write(&place.join("new.txt"), "new\n");
            if !change.is_empty() {
                let git = |line: &str| s.git(&format!("-C '{}' {line}", place.display()));
                git(change);
                git("add new.txt");
                git("commit -q -m new");
            }
            let closed = s.closed();
            let said = s.run(&format!("rm {id}"));
            is_not_in_the_queue(s, id);
            assert_eq!(s.closed(), closed + 1);
            assert!(place.join("new.txt").exists());
            assert!(s.has_branch(&format!("pefleet/{id}")));
            for part in ["are kept: ", why, " worktree remove "] {
                assert!(said.contains(part), "no {part:?} in: {said}");
            }
        }
    });
}

#[test]
fn rm_with_keep_leaves_the_worker_and_the_worktree() {
    play(|s| {
        parked(s);
        let said = s.run("rm --keep a");
        is_not_in_the_queue(s, "a");
        assert_eq!(s.asked_to_close(), 0);
        assert!(s.worktree("a").join("work.txt").exists());
        for part in ["stays open", "The worktree and its branch are kept: "] {
            assert!(said.contains(part), "no {part:?} in: {said}");
        }
    });
}

#[test]
fn rm_leaves_work_that_was_taken_over_and_says_how_to_end_it() {
    play_only_on("herdr", |s| {
        take_over(s, " --agent searcher");
        let place = s.dir().join("../old");
        let said = s.run("rm x");
        is_not_in_the_queue(s, "x");
        assert_eq!(s.asked_to_close(), 0);
        assert!(place.join("old.txt").exists());
        for part in [
            "are kept: ",
            "  Why: it was taken over (adopt at ",
            "  To end it if nobody needs it: herdr pane close w90:p1\n",
        ] {
            assert!(said.contains(part), "no {part:?} in: {said}");
        }
    });
}

/// pefleet has started this worker, but not made the worktree.
#[test]
fn rm_closes_the_worker_that_replaced_an_agent_and_keeps_the_worktree_that_was_there_before() {
    play_only_on("herdr", |s| {
        take_over(s, " --agent searcher");
        s.worker_exits("x");
        s.run("reject x 'Again' --to impl");
        s.run("tick");
        s.run("done x");
        let said = s.run("rm x");
        assert_eq!(s.closed(), 1);
        assert!(s.dir().join("../old/old.txt").exists());
        assert!(said.contains("  Why: it was taken over "), "{said}");
    });
}

/// `rm` is also the way out if a terminal never comes back.
#[test]
fn rm_takes_a_goal_out_whose_terminal_does_not_answer_and_says_what_stays() {
    play(|s| {
        parked(s);
        s.terminal_answers(false);
        let said = s.run("rm a");
        is_not_in_the_queue(s, "a");
        assert_eq!(s.closed(), 0);
        assert!(s.worktree("a").join("work.txt").exists());
        for part in [
            "was not closed: ",
            "Close it yourself",
            "  Why: its worker may still be at work there\n",
        ] {
            assert!(said.contains(part), "no {part:?} in: {said}");
        }
    });
}

#[test]
fn rm_does_not_close_a_place_with_another_agent() {
    play_only_on("herdr", |s| {
        parked(s);
        let pane = s.goal("a")["pane"].as_str().unwrap().to_string();
        s.agent_comes("mine", &pane.replace(":p1", ":p2"));
        let said = s.run("rm a");
        assert_eq!(s.asked_to_close(), 0);
        assert!(s.worktree("a").exists());
        assert!(said.contains("another agent is in its place"), "{said}");
    });
}

/// While the place is being closed, somebody adds a goal with the same ID. It will go on in this worktree.
#[test]
fn rm_keeps_the_worktree_for_a_goal_that_was_added_meanwhile() {
    play(|s| {
        parked(s);
        s.on_close(
            "\"$PEFLEET\" add a Again >/dev/null 2>&1
            mkdir -p \"$PEFLEET_HOME/goals/a\" \"$PEFLEET_HOME/workers/a/new\"
            echo new > \"$PEFLEET_HOME/goals/a/design.md\"",
        );
        let said = s.run("rm a");
        assert!(s.goal_dir("a").join("design.md").exists());
        assert!(s.home().join("workers/a/new").exists());
        assert!(!said.contains("worktree remove"), "{said}");
        assert_eq!(s.status("a"), "pending");
        assert!(s.worktree("a").join("work.txt").exists());
        assert!(said.contains("  Why: the goal a uses it\n"), "{said}");
    });
}

#[test]
fn rm_keeps_a_worktree_in_which_another_goal_works() {
    play_on_one_terminal(|s| {
        parked(s);
        s.run("add b B");
        s.edit("b", "cwd", json!(s.worktree("a")));
        let said = s.run("rm a");
        assert!(s.worktree("a").exists());
        assert!(said.contains("  Why: the goal b uses it\n"), "{said}");
    });
}

/// Each of the two would leave the rest to the other one.
#[test]
fn rm_does_nothing_while_another_pefleet_cleans_up() {
    play_on_one_terminal(|s| {
        parked(s);
        s.run("done a");
        s.on_close("\"$PEFLEET\" rm a > \"$STUB/said\" 2>&1; echo $? >> \"$STUB/said\"");
        s.run("clean a");
        let said = fs::read_to_string(s.stage.stub.join("said")).unwrap();
        assert!(
            said.contains("another pefleet is cleaning up after a"),
            "{said}"
        );
        assert!(said.ends_with("\n1\n"), "{said}");
        assert_eq!(s.status("a"), "done");
        assert!(!s.worktree("a").exists());
    });
}

/// Somebody kills `rm` while the terminal closes the place.
#[test]
fn rm_that_is_cut_off_has_said_what_it_was_about_to_end() {
    play_on_one_terminal(|s| {
        parked(s);
        let place = s.goal("a")["workspace"].as_str().unwrap().to_string();
        s.on_close("cp \"$PEFLEET_HOME/pefleet.log\" \"$STUB/log-then\"");
        s.run("rm a");
        let log = fs::read_to_string(s.stage.stub.join("log-then")).unwrap();
        let line = format!("RM a: ending its place {place} and its worktree ");
        assert!(log.contains(&line), "{log}");
    });
}

/// The terminal has opened a place and given no answer, and there is no worktree by which to know the agent.
#[test]
fn rm_names_an_agent_whose_place_is_unknown() {
    play_only_on("herdr", |s| {
        s.run("add a A");
        s.behave("a", "human");
        s.run("tick");
        s.run("tick");
        s.edit("a", "workspace", json!(null));
        s.edit("a", "pane", json!(null));
        let said = s.run("rm a");
        assert!(said.contains("the agent pf-a in the pane "), "{said}");
        assert_eq!(s.asked_to_close(), 0);
    });
}

/// Bring the goal `a`, with a worktree of its own, to a gate that `ci` watches.
fn watched_at_its_gate(s: &mut Scene) {
    s.repository();
    s.set("PEFLEET_WATCH_SECS", "0");
    s.extension("ci", "echo 'the build needs you'; exit 20\n");
    s.steps(&json!([
        {"name": "impl", "prompt": "IMPL"},
        {"name": "review", "type": "gate", "watch": ["ci"]}
    ]));
    s.run("add a A --steps-file steps.json");
    s.run("tick");
    s.run("tick");
    assert_eq!(s.status("a"), "gate", "{}", s.log());
}

#[test]
fn a_done_goal_without_its_worktree_is_not_watched_and_needs_nobody() {
    play_on_one_terminal(|s| {
        watched_at_its_gate(s);
        s.run("done a");
        s.run("tick");
        assert!(s.run("list").contains("ci: the build needs you"));
        assert!(s.run("inbox").contains("a watcher has found something"));
        s.extension("ci", "exit 1\n");
        s.run("tick");
        let shown = s.run("inbox");
        assert!(shown.contains("a watcher could not do its work"), "{shown}");
        assert!(!shown.contains("has found something"), "{shown}");
        let notices = s.notices();

        s.git(&format!(
            "worktree remove --force '{}'",
            s.worktree("a").display()
        ));
        // Also without a round
        assert!(s.run("inbox").contains("nothing needs you"));
        let table = s.run("list");
        assert!(!table.contains("it is broken"), "{table}");
        assert!(
            table.contains("not watched, because its directory is gone"),
            "{table}"
        );

        s.run("tick");
        s.run("tick");
        assert!(s.goal("a")["watching"].is_null(), "{}", s.goal("a"));
        assert_eq!(s.notices(), notices, "{}", s.log());
        // Its worker is still there, and nothing is left to do for it.
        s.set("PEFLEET_WAIT_HUMAN", "1");
        assert_eq!(s.daemon().ends(), Some(0), "{}", s.log());
    });
}

#[test]
fn a_person_hears_once_that_the_worktree_of_a_goal_at_a_gate_is_gone() {
    play_on_one_terminal(|s| {
        watched_at_its_gate(s);
        s.extension("ci", "exit 0\n");
        s.run("tick");
        let notices = s.notices();
        // Not with git, which lists it still
        fs::remove_dir_all(s.worktree("a")).unwrap();
        s.run("tick");
        s.run("tick");
        assert_eq!(s.notices(), notices + 1, "{}", s.log());
        let table = s.run("list");
        assert!(
            table.contains(
                "is gone. If the work is over, mark the goal as done. Otherwise put it back: "
            ),
            "{table}"
        );
        assert!(!s.log().contains("it is broken"), "{}", s.log());

        // What the person is told to do works.
        let note = s.goal("a")["watching"]["its directory"]["note"].clone();
        let command = note
            .as_str()
            .unwrap()
            .split("put it back: git ")
            .nth(1)
            .unwrap();
        s.git(command);
        s.run("tick");
        assert!(s.worktree("a").is_dir());
        assert!(s.goal("a")["watching"]["its directory"].is_null());
        assert_eq!(s.notices(), notices + 1, "{}", s.log());
    });
}

#[test]
fn a_gate_without_watchers_also_shows_that_the_worktree_is_gone() {
    play_on_one_terminal(|s| {
        s.repository();
        s.steps(&json!([{"name": "impl", "prompt": "IMPL"}, {"name": "review", "type": "gate"}]));
        s.run("add a A --steps-file steps.json");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "gate", "{}", s.log());
        fs::remove_dir_all(s.worktree("a")).unwrap();
        s.run("tick");
        for view in ["list", "inbox", "state"] {
            let shown = s.run(view);
            assert!(shown.contains("its directory: "), "{view}: {shown}");
        }
    });
}

/// Each terminal is told the directory in which a worker starts in its own way.
#[test]
fn each_worker_starts_in_the_worktree_of_its_goal_at_the_same_place_as_in_the_repository() {
    play(|s| {
        s.repository();
        s.set("PEFLEET_MAX_PARALLEL", "3");
        s.run("add a A");
        s.run("add b B");
        s.behave("a", "working");
        s.behave("b", "working");
        let started_at = |id: &str| {
            read(&s.stage.stub.join("cwd").join(id))
                .trim_end()
                .to_string()
        };
        let head = s.git("rev-parse HEAD");
        s.run("tick");
        let (a, b) = (s.worktree("a"), s.worktree("b"));
        assert!(a.is_dir() && b.is_dir());
        let branch = s.git(&format!("-C {} symbolic-ref --short HEAD", a.display()));
        assert_eq!(branch.trim(), "pefleet/a", "each goal has its own branch");
        assert_eq!(
            started_at("pf-a"),
            a.to_str().unwrap(),
            "the worker starts in the worktree"
        );
        let goal = s.goal("a");
        assert_eq!(goal["worktree"], a.to_str().unwrap());
        assert_eq!(goal["branch"], "pefleet/a");
        assert_eq!(goal["repo"], s.dir().to_str().unwrap());
        assert_eq!(
            goal["base_commit"],
            head.trim(),
            "the goal starts from HEAD"
        );
        assert_eq!(
            s.git("status --porcelain"),
            "",
            "nothing is added to the main checkout"
        );
        assert!(
            s.screen("a").contains("pefleet/a"),
            "the request names the branch"
        );

        // Below the top of the repository
        let sub = s.dir().join("sub");
        s.run(&format!(
            "add c C --cwd {} --artifact made.txt",
            sub.display()
        ));
        s.behave("c", "commit:made.txt");
        s.run("tick");
        let c = s.worktree("c").join("sub");
        assert_eq!(started_at("pf-c"), c.to_str().unwrap());
        s.run("tick");
        assert_eq!(
            s.status("c"),
            "done",
            "the file is looked for where the worker started"
        );
        assert!(c.join("made.txt").exists());
        assert!(!sub.join("made.txt").exists());
    });
}
