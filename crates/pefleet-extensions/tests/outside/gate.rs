//! `gate/docs` and `gate/small`, as far as `crates/pefleet/tests/outside/extensions.rs` does not test them

use std::fs::File;
use std::io::Write;
use std::time::{Duration, SystemTime};

use crate::scene::Goal;

const DOCS: &str = "gate/docs";
const SMALL: &str = "gate/small";

/// The goal without any change, and with a setting that `gate/small` requires
fn unchanged() -> Goal {
    let mut goal = Goal::new();
    goal.anew();
    goal.set = vec![("PEFLEET_GATE_PROTECTED", "^src/login".into())];
    goal
}

/// Whatever the helper says when it cannot tell what has changed is the answer of the condition too.
#[test]
fn the_conditions_pass_on_why_nobody_can_tell() {
    let mut goal = unchanged();
    goal.commit("a", "docs/a.md");
    for condition in [DOCS, SMALL] {
        goal.run(condition).answers(0, "1 line in 1 ");
    }
    for (name, why) in [
        (
            "PEFLEET_GOAL_TARGET",
            "the goal has no branch that it is meant for\n",
        ),
        (
            "PEFLEET_STEP_COMMIT",
            "nobody knows at which commit the goal is\n",
        ),
        ("PEFLEET_GOAL_BASE", "nobody knows where the goal started\n"),
    ] {
        goal.set.push((name, "".into()));
        for condition in [DOCS, SMALL] {
            assert_eq!(goal.run(condition).answers(20, "").out, why);
        }
        goal.set.pop();
    }
}

/// A name is compared as it is, and not after something in it was replaced.
#[test]
fn the_conditions_compare_names_that_are_no_text() {
    let goal = unchanged();
    let cases: [(&[u8], &str); 5] = [
        (b"docs/\xff.md", ""),
        (b"docs/\xff.rs", " is no document\n"),
        (b"docs/\xff.md\xfe", " is no document\n"),
        (b"\xff/CLAUDE.md", " is protected\n"),
        (b"docs/.\xff.md", " is protected\n"),
    ];
    for (name, why) in cases {
        goal.anew();
        goal.commit_bytes(name);
        let said = goal.run(DOCS);
        if why.is_empty() {
            assert_eq!(said.answers(0, "").out, "1 line in 1 document\n");
        } else {
            assert_eq!(said.answers(20, "").raw, [name, why.as_bytes()].concat());
        }
        let protected = why.contains("protected");
        let code = if protected { 20 } else { 0 };
        goal.run(SMALL).answers(code, "");
    }
}

#[test]
fn gate_small_takes_only_digits_for_a_number() {
    let mut goal = unchanged();
    goal.commit("a", "one.txt");
    for (lines, code) in [
        ("1", 0),
        ("001", 0),
        ("0", 20),
        ("999999999", 0),
        ("1000000000", 1),
        ("+5", 1),
        ("-1", 1),
        (" 5", 1),
        ("5\n", 1),
        ("5.0", 1),
        ("٥", 1),
    ] {
        goal.set.push(("PEFLEET_GATE_LINES", lines.into()));
        let said = goal.run(SMALL);
        assert_eq!(said.code, Some(code), "{lines:?}: {}{}", said.out, said.err);
        goal.set.pop();
    }
}

/// git reads a file from the worktree instead of its own copy if the index says that they are the same. With the size and
/// the time of before, the index cannot know better.
#[test]
fn the_worktree_cannot_stand_in_for_what_was_committed() {
    let goal = unchanged();
    let file = goal.worktree().join("long.txt");
    let then = SystemTime::now() - Duration::from_secs(1000);
    let write = |text: &str| {
        // In place, so that it stays the same file
        let mut options = File::options();
        options.write(true).create(true).truncate(false);
        let mut open = options.open(&file).unwrap();
        open.write_all(text.as_bytes()).unwrap();
        open.set_modified(then).unwrap();
    };
    let half = "x".repeat(250);
    write(&format!("{half}x{half}\n"));
    goal.git_in("a", &["config", "core.trustctime", "false"]);
    goal.git_in("a", &["add", "long.txt"]);
    goal.git_in("a", &["commit", "-q", "-m", "long"]);
    let why = "long.txt has a new line of more than 500 characters\n";
    assert_eq!(goal.run(SMALL).answers(20, "").out, why);
    write(&format!("{half}\n{half}\n"));
    assert_eq!(goal.git_in("a", &["status", "--porcelain"]), "");
    assert_eq!(goal.run(SMALL).answers(20, "").out, why);
}

/// Only a branch with the name of the target says what is there already, and not any other that the target tracks or where
/// goals start.
#[test]
fn the_conditions_compare_with_no_branch_of_another_name() {
    let mut goal = unchanged();
    goal.commit("a", "src/a.rs");
    goal.git(&["update-ref", "refs/remotes/origin/dev", "pefleet/a"]);
    goal.commit("a", "docs/a.md");
    let code_counts = |goal: &Goal| {
        let said = goal.run(DOCS).answers(20, "");
        assert_eq!(said.out, "src/a.rs is no document\n");
    };
    goal.set.push(("PEFLEET_BASE", "origin/dev".into()));
    code_counts(&goal);
    goal.set.pop();
    goal.git(&["remote", "add", "origin", "../none"]);
    goal.git(&["config", "branch.main.remote", "origin"]);
    goal.git(&["config", "branch.main.merge", "refs/heads/dev"]);
    let upstream = goal.git(&["rev-parse", "--symbolic-full-name", "main@{upstream}"]);
    assert_eq!(upstream, "refs/remotes/origin/dev");
    code_counts(&goal);
}
