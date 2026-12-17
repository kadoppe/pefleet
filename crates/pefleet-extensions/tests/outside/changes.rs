//! `changes/list` and `changes/protected`, which conditions of other people call too

use std::fs;
use std::os::unix::fs::PermissionsExt;

use crate::scene::Goal;

const LIST: &str = "changes/list";
const PROTECTED: &str = "changes/protected";

#[test]
fn changes_list_prints_five_columns() {
    let goal = Goal::new();
    goal.anew();
    assert_eq!(goal.run(LIST).answers(0, "").out, "");

    fs::write(goal.repo().join("old.rs"), "one\ntwo\n").unwrap();
    fs::write(goal.repo().join("gone.rs"), "++ x\n-- y\n").unwrap();
    goal.git(&["add", "."]);
    goal.git(&["commit", "-q", "-m", "files"]);
    goal.anew();
    let a = goal.worktree();
    // A line that looks like a part of a diff, characters of several bytes, and bytes that are no text
    let text = "diff --git a/x b/x\n@@ -1 +1 @@\n++ größe\n";
    fs::write(a.join("a b.md"), text).unwrap();
    fs::write(a.join("bytes"), b"\xff\xc3\xa9x\n").unwrap();
    fs::write(a.join("empty"), "").unwrap();
    fs::write(a.join("old.rs"), "two\nthree and no end").unwrap();
    fs::write(a.join("run"), "#!/bin/sh\n").unwrap();
    fs::set_permissions(a.join("run"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(a.join("größe.md"), "x\n").unwrap();
    fs::remove_file(a.join("gone.rs")).unwrap();
    goal.git_in("a", &["add", "-A"]);
    goal.git_in("a", &["commit", "-q", "-m", "work"]);
    let expected = "\
100644\t3\t0\t18\ta b.md
100644\t1\t0\t3\tbytes
100644\t0\t0\t0\tempty
100644\t0\t2\t0\tgone.rs
100644\t1\t1\t16\told.rs
100755\t1\t0\t9\trun
100644\t1\t0\t1\tgröße.md
";
    let mut expected: Vec<_> = expected.lines().collect();
    expected.sort_by_key(|line| line.rsplit('\t').next());
    let said = goal.run(LIST).answers(0, "");
    assert_eq!(said.out.lines().collect::<Vec<_>>(), expected);
    assert!(said.out.ends_with('\n'));
}

#[test]
fn changes_list_says_why_nobody_can_tell() {
    let mut goal = Goal::new();
    for (name, value, expected) in [
        (
            "PEFLEET_GOAL_TARGET",
            "",
            "the goal has no branch that it is meant for\n",
        ),
        (
            "PEFLEET_GOAL_TARGET",
            "none",
            "there is no branch none to compare with\n",
        ),
        (
            "PEFLEET_STEP_COMMIT",
            "",
            "nobody knows at which commit the goal is\n",
        ),
        (
            "PEFLEET_STEP_COMMIT",
            "none",
            "nobody knows at which commit the goal is\n",
        ),
        (
            "PEFLEET_GOAL_BASE",
            "",
            "nobody knows where the goal started\n",
        ),
        (
            "PEFLEET_GOAL_BASE",
            "none",
            "nobody knows where the goal started\n",
        ),
    ] {
        goal.set = vec![(name, value.into())];
        assert_eq!(goal.run(LIST).answers(20, "").out, expected);
    }
    let tree = goal.git(&["rev-parse", "pefleet/a^{tree}"]);
    let alone = goal.git(&["commit-tree", "-m", "alone", &tree]);
    goal.set = vec![("PEFLEET_STEP_COMMIT", alone)];
    let said = goal.run(LIST).answers(20, "");
    assert_eq!(said.out, "the goal has no history in common with main\n");
}

/// The reasons that come out of the differences themselves are tested with the conditions, in `crates/pefleet`.
#[test]
fn changes_list_keeps_every_byte_of_a_name() {
    let goal = Goal::new();
    goal.anew();
    goal.commit_bytes(b"docs/\xff\xc3.md");
    let said = goal.run(LIST).answers(0, "");
    assert_eq!(said.raw, b"100644\t1\t0\t3\tdocs/\xff\xc3.md\n");
}

#[test]
fn changes_protected_prints_the_protected_ones_of_the_paths() {
    let mut goal = Goal::new();
    let ask = |goal: &Goal, paths: &[u8]| goal.run_with(PROTECTED, paths).answers(0, "").raw;
    assert_eq!(ask(&goal, b""), b"");
    assert_eq!(ask(&goal, b"a.md\nsrc/claude.rs\nmy-claude.md\n"), b"");
    let all = b".x\na/.b/c\nclaude.md\nx/Agents.local.md\nGEMINI.MD\nskills/SKILL.md\n";
    assert_eq!(ask(&goal, all), all);
    // Names that are no UTF-8, and a last line without its end
    let mixed = b"\xff.md\n\xff/CLAUDE.md\n.\xff\nclaude.\xff.md\nsrc/Login";
    let always = b"\xff/CLAUDE.md\n.\xff\nclaude.\xff.md\n";
    assert_eq!(ask(&goal, mixed), always);

    goal.set = vec![("PEFLEET_GATE_PROTECTED", "^src/login".into())];
    let more = b"\xff/CLAUDE.md\n.\xff\nclaude.\xff.md\nsrc/Login\n";
    assert_eq!(ask(&goal, mixed), more);
    // Extended expressions of grep, also with a hyphen in front and with several lines
    goal.set = vec![("PEFLEET_GATE_PROTECTED", "-x|[[:digit:]]{2}\n^lib$".into())];
    let paths = b"a-x\n-x\na1\na12\nlib\nlibs\n";
    assert_eq!(ask(&goal, paths), b"a-x\n-x\na12\nlib\n");
    // This is not "nothing is protected".
    for wrong in ["(", "[", "a{2,1}"] {
        goal.set = vec![("PEFLEET_GATE_PROTECTED", wrong.into())];
        goal.run_with(PROTECTED, all).answers(1, "grep");
    }
}
