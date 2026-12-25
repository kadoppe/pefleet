//! Little room on a disk. No disk has as much as these tests ask for.

use crate::scene::play_on_one_terminal;

const LIMIT: &str = "PEFLEET_MIN_FREE_GB";
const PLENTY: &str = "1000000000";

#[test]
fn with_little_disk_space_only_goals_under_way_go_on() {
    play_on_one_terminal(|s| {
        s.steps(&serde_json::json!([{"name": "one", "prompt": "ONE"}, {"name": "two", "prompt": "TWO"}]));
        s.run("add old A --steps-file steps.json");
        s.run("tick");
        s.run("add new B");
        s.run("add later C --after new");
        s.run("wait --timeout-min 0");

        s.set(LIMIT, PLENTY);
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("new"), "pending");
        assert_eq!(s.step("old"), "2/2 two");
        assert_eq!(s.notices(), 1);
        let list = s.run("list");
        assert!(list.contains("  disk "), "{list}");
        assert!(list.contains("no new goal starts until"), "{list}");
        let said = s.run("wait --timeout-min 0");
        let news = said.matches("warning: little disk space is left").count();
        assert_eq!(news, 1, "{said}");
        let said = s.run("wait --timeout-min 0");
        assert!(said.contains("timeout: nothing new"), "{said}");
        assert!(said.contains("no new goal starts until"), "{said}");
        let state: serde_json::Value = serde_json::from_str(&s.run("state")).unwrap();
        assert_eq!(state["goals"][1]["waits_for"][0]["kind"], "disk");
        assert_eq!(state["disk"]["limit"], 1_000_000_000_000_000_000_u64);
        let said = s.refused("doctor");
        assert!(said.contains("No new goal starts until"), "{said}");

        s.set(LIMIT, "0");
        s.run("tick");
        assert_eq!(s.status("new"), "running");
        assert_eq!(s.notices(), 1);
    });
}

#[test]
fn the_daemon_stays_until_there_is_room() {
    play_on_one_terminal(|s| {
        s.set(LIMIT, PLENTY);
        s.run("add a A");
        let mut daemon = s.daemon();
        let file = s.home().join("pefleet.log");
        s.wait_until("it has noticed", || {
            std::fs::read_to_string(&file).is_ok_and(|log| log.contains("little disk space"))
        });
        // Long enough for several rounds
        std::thread::sleep(std::time::Duration::from_secs(1));
        assert!(daemon.is_running());
        // The first call tells what waits already.
        let said = s.run("wait --timeout-min 0");
        assert!(said.contains("little disk space is left"), "{said}");
        s.run("stop");
        daemon.ends();
    });
}

fn investigations(s: &mut crate::scene::Scene, ids: &[&str]) {
    s.repository();
    s.set("PEFLEET_REQUIRE_COMMIT", "0");
    s.set("PEFLEET_MAX_PARALLEL", "10");
    for id in ids {
        s.run(&format!("add {id} Investigate"));
    }
    s.run("tick");
    s.run("tick");
    for id in ids {
        assert_eq!(s.status(id), "done", "{}", s.log());
    }
    s.set(LIMIT, PLENTY);
}

#[test]
fn disk_review_distinguishes_files_and_commits_without_cleaning() {
    use crate::common::{read, write};

    play_on_one_terminal(|s| {
        s.set("PEFLEET_TIDY", "0");
        investigations(
            s,
            &[
                "report", "edit", "new", "ignored", "local", "unknown", "locked",
            ],
        );
        write(&s.worktree("edit").join("README.txt"), "changed");
        write(&s.worktree("new").join("result"), "new");
        write(&s.dir().join(".git/info/exclude"), "private.txt\n");
        let private = s.worktree("ignored").join("private.txt");
        write(&private, "personal");
        s.git("-C ../repo.worktrees/local commit --allow-empty -m unpublished");
        let tip = s.tip("pefleet/local");
        s.edit("unknown", "target", serde_json::json!("absent"));
        s.git("worktree lock ../repo.worktrees/locked");
        let doctor = s.refused("doctor");
        s.run("add later Later");
        s.run("tick");
        let queue = s.home().join("queue.json");
        let before = read(&queue);
        let list = s.run("list");
        for output in [&doctor, &list] {
            for (id, reason) in [
                ("report", "candidate for review"),
                ("edit", "uncommitted or untracked"),
                ("new", "uncommitted or untracked"),
                ("ignored", "ignored files"),
                ("local", "may be unpublished"),
                ("unknown", "target branch absent"),
                ("locked", "locked (git worktree lock)"),
            ] {
                let row = output
                    .lines()
                    .find(|line| line.trim_start().starts_with(&format!("{id} ")))
                    .unwrap_or_else(|| panic!("{id} missing: {output}"));
                assert!(row.contains(reason), "{row}");
                assert_eq!(row.contains("pefleet clean "), id == "report", "{row}");
            }
            assert_eq!(
                output.matches("candidate for review").count(),
                1,
                "{output}"
            );
            assert!(!output.contains("private.txt"));
        }
        assert_eq!(before, read(&queue));
        assert_eq!(s.closed(), 0);
        assert!(s.worktree("report").exists());
        assert_eq!(read(&private), "personal");
        assert_eq!(s.tip("pefleet/local"), tip);
        assert_eq!(s.status("later"), "pending");
    });
}

#[test]
fn disk_review_needs_answers_even_when_the_goal_has_no_commits() {
    crate::scene::play(|s| {
        investigations(s, &["report"]);
        s.set("PEFLEET_TIDY", "1");
        s.run("tick");
        let first = s.run("wait --timeout-min 0");
        assert!(first.contains("pefleet list"), "{first}");
        assert!(
            s.log().contains("1 done goal has a worktree recorded"),
            "{}",
            s.log()
        );
        s.terminal_answers(false);
        let silent = s.run("list");
        assert!(silent.contains("the terminal does not answer"), "{silent}");
        assert!(!silent.contains("candidate for review"));
        s.terminal_answers(true);
        s.before_git("--ignored", 1, "exit 1");
        let failed = s.run("list");
        assert!(failed.contains("cannot check ignored files"), "{failed}");
        assert!(!failed.contains("candidate for review"));
        let list = s.run("list");
        assert!(list.contains("pefleet clean report"), "{list}");
        s.set(LIMIT, "0");
        s.run("tick");
        assert!(
            s.run("list")
                .contains("it has no commits: clean it yourself")
        );
        assert!(s.worktree("report").exists());
    });
}

#[test]
fn disk_review_keeps_a_tree_when_git_cannot_locate_submodules() {
    play_on_one_terminal(|s| {
        investigations(s, &["report"]);
        s.run("tick");
        s.before_git("--git-path modules", 1, "exit 1");
        let list = s.run("list");
        assert!(list.contains("cannot check submodules"), "{list}");
        assert!(!list.contains("candidate for review"));
    });
}

#[test]
fn disk_review_keeps_a_tree_while_git_changes_the_index() {
    play_on_one_terminal(|s| {
        investigations(s, &["report"]);
        s.run("tick");
        let lock = s.git("-C ../repo.worktrees/report rev-parse --git-path index.lock");
        let lock = s.worktree("report").join(lock.trim());
        crate::common::write(&lock, "in use");
        let list = s.run("list");
        assert!(list.contains("index is locked"), "{list}");
        assert!(!list.contains("candidate for review"));
        assert_eq!(crate::common::read(&lock), "in use");
    });
}
