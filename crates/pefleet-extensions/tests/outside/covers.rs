//! `github/covers`: does what somebody has said about a commit still hold for a later one, whose base has gone on? It says
//! yes only if nothing but the base came on top, and the rest differs only in files with conflicts.

use std::fs;

use crate::scene::{Goal, Said, command};

const COVERS: &str = "github/covers";

/// Ask it in the worktree of the goal. It says nothing, also not to the standard error, and answers with 0 or 1.
#[track_caller]
fn says_yes(goal: &Goal, approved: &str, head: &str, base: &str) -> bool {
    let said = goal.run_with_args(COVERS, &[approved, head, base], b"");
    assert_eq!((said.out.as_str(), said.err.as_str()), ("", ""), "{COVERS}");
    match said.code {
        Some(0) => true,
        Some(1) => false,
        other => panic!("{COVERS} has ended with {other:?}"),
    }
}

/// Write a file in a worktree, and commit everything there.
#[track_caller]
fn change(goal: &Goal, worktree: &str, file: &str, text: &str) {
    fs::write(goal.path(worktree).join(file), text).unwrap();
    goal.git_in(worktree, &["add", "-A"]);
    goal.git_in(worktree, &["commit", "-q", "-m", file]);
}

/// The base goes on, with the file `name`.
fn on_main(goal: &Goal, name: &str) {
    change(goal, "repo", name, &format!("{name} on main\n"));
}

/// Merge main into the branch of the goal, and when there is a conflict, take both sides as `both`.
fn merge_main(goal: &Goal) {
    let mut git = command("git");
    git.args(["merge", "-q", "--no-edit", "main"])
        .current_dir(goal.worktree());
    if Said::of(&mut git).code != Some(0) {
        change(goal, "a", "one.txt", "both\n");
    }
}

#[test]
fn github_covers_only_what_has_the_base_on_top() {
    let goal = Goal::new();
    let a = goal.tip("pefleet/a");
    let main = goal.tip("main");
    assert!(says_yes(&goal, &a, &a, &main));
    assert!(!says_yes(&goal, &a, &"d".repeat(40), &main));
    assert!(!says_yes(&goal, "", &a, &a));
    on_main(&goal, "base");
    let t = goal.tip("main");
    goal.git_in("a", &["merge", "-q", "-m", "base", "main"]);
    let h = goal.tip("pefleet/a");
    assert!(says_yes(&goal, &a, &h, &t));
    // A base that has gone on since does not matter, and one from before the merge does.
    on_main(&goal, "later");
    assert!(says_yes(&goal, &a, &h, &goal.tip("main")));
    assert!(!says_yes(&goal, &a, &h, goal.base()));
    let one = goal.worktree().join("one.txt");
    fs::write(&one, fs::read_to_string(&one).unwrap() + "x\n").unwrap();
    goal.git_in("a", &["commit", "-qam", "more"]);
    assert!(!says_yes(&goal, &a, &goal.tip("pefleet/a"), &t));
    goal.git_in("a", &["checkout", "-q", "-b", "same", &a]);
    goal.git_in("a", &["commit", "-q", "--amend", "-m", "the same files"]);
    assert!(!says_yes(&goal, &a, &goal.tip("same"), &t));
    goal.git_in("a", &["checkout", "-q", "-b", "rewritten", "main"]);
    goal.git_in("a", &["commit", "-q", "--allow-empty", "-m", "x"]);
    assert!(!says_yes(&goal, &a, &goal.tip("rewritten"), &t));
}

#[test]
fn github_covers_a_conflict_but_nothing_beside_it() {
    let goal = Goal::new();
    let a = goal.tip("pefleet/a");
    on_main(&goal, "one.txt");
    let t = goal.tip("main");
    merge_main(&goal);
    assert!(says_yes(&goal, &a, &goal.tip("pefleet/a"), &t));
    let two = goal.worktree().join("ui/two.txt");
    fs::write(&two, "x\n").unwrap();
    goal.git_in("a", &["commit", "-q", "--amend", "-a", "-m", "merged"]);
    assert!(!says_yes(&goal, &a, &goal.tip("pefleet/a"), &t));
}

#[test]
fn covers() {
    let goal = Goal::new();
    let mut approved = goal.tip("pefleet/a");
    let base = goal.tip("main");
    assert!(says_yes(&goal, &approved, &approved, &base));
    assert!(!says_yes(&goal, &approved, &base, &base));
    change(&goal, "a", "more.txt", "more\n");
    assert!(!says_yes(&goal, &approved, &goal.tip("pefleet/a"), &base));
    goal.git_in("a", &["reset", "-q", "--hard", &approved]);
    // The base comes in, without a conflict
    change(&goal, "repo", "other.txt", "other\n");
    merge_main(&goal);
    assert!(says_yes(
        &goal,
        &approved,
        &goal.tip("pefleet/a"),
        &goal.tip("main")
    ));
    // With a conflict, only the file with that one may differ
    approved = goal.tip("pefleet/a");
    change(&goal, "repo", "one.txt", "theirs\n");
    merge_main(&goal);
    assert!(says_yes(
        &goal,
        &approved,
        &goal.tip("pefleet/a"),
        &goal.tip("main")
    ));
    change(&goal, "a", "other.txt", "sneaky\n");
    assert!(!says_yes(
        &goal,
        &approved,
        &goal.tip("pefleet/a"),
        &goal.tip("main")
    ));
    let zeros = format!("{:040}", 1);
    assert!(!says_yes(
        &goal,
        &zeros,
        &goal.tip("pefleet/a"),
        &goal.tip("main")
    ));
    assert!(!says_yes(
        &goal,
        "main",
        &goal.tip("pefleet/a"),
        &goal.tip("main")
    ));
}
