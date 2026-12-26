use crate::scene::{Goal, Said};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
};

const CHECK: &str = "changes/private-history";
const KEY: &str = "PEFLEET_PRIVATE_HISTORY_FILE";
const WORD: &str = "ORBIT";

fn rules(g: &Goal, allow: Value) {
    let file = g.path("rules");
    fs::write(
        &file,
        json!({"version":1,"patterns":[WORD,"RBI"],"allow":allow}).to_string(),
    )
    .unwrap();
    fs::set_permissions(file, fs::Permissions::from_mode(0o600)).unwrap();
}

fn goal() -> Goal {
    let mut g = Goal::new();
    g.set.push((KEY, g.path("rules").display().to_string()));
    rules(&g, json!([]));
    g
}

#[track_caller]
fn check(g: &Goal, code: i32, what: &str) -> Said {
    let said = g.run(CHECK);
    for private in [WORD, "RBI", "hidden.txt", "rules", "SENSITIVE"] {
        assert!(!said.out.contains(private) && !said.err.contains(private));
    }
    said.answers(code, what)
}

fn add(g: &Goal, text: &[u8]) {
    fs::write(g.worktree().join("hidden.txt"), text).unwrap();
    g.git_in("a", &["add", "hidden.txt"]);
    g.git_in("a", &["commit", "-qm", "example"]);
}

#[test]
fn deleted_before_the_final_diff() {
    let g = goal();
    let before = g.tip("pefleet/a");
    add(&g, b"++ \0ORBIT");
    let hit = g.tip("pefleet/a");
    g.git_in("a", &["rm", "hidden.txt"]);
    g.git_in("a", &["commit", "-qm", "remove"]);
    assert_eq!(g.git_in("a", &["diff", &before, "HEAD"]), "");
    check(&g, 20, "added").has(&hit).has("byte 5");
    let mut g = g;
    g.set.push(("PEFLEET_GOAL_BASE", hit));
    check(&g, 0, "");
}

#[test]
fn body_after_blank_lines_and_rename_in_both_directions() {
    let mut g = goal();
    g.git_in(
        "a",
        &["commit", "--allow-empty", "-m", "title\n\nbody\n\nORBIT"],
    );
    check(&g, 20, "message").has("line 5");
    for (from, to) in [("one.txt", "tab\tORBIT\n"), ("tab\tORBIT\n", "safe")] {
        g.set.push(("PEFLEET_GOAL_BASE", g.tip("pefleet/a")));
        g.git_in("a", &["mv", from, to]);
        g.git_in("a", &["commit", "-qm", "rename"]);
        check(&g, 20, "path").has("byte 5");
    }
}

#[test]
fn a_merge_can_hide_a_side_commit_or_add_a_resolution() {
    for side in [true, false] {
        let g = goal();
        g.git(&[
            "commit",
            "--allow-empty",
            "-m",
            if side { WORD } else { "side" },
        ]);
        let id = g.tip("main");
        g.git_in("a", &["merge", "--no-commit", "--no-ff", "main"]);
        if !side {
            add(&g, b"ORBIT\n");
        } else {
            g.git_in("a", &["commit", "-qm", "merge"]);
        }
        if side {
            check(&g, 20, "message").has(&id);
        } else {
            check(&g, 20, "added").has(&g.tip("pefleet/a"));
        }
    }
}

#[test]
fn a_clean_merge_with_an_unrelated_root_and_an_empty_range() {
    let mut g = goal();
    g.git(&["checkout", "--orphan", "other"]);
    g.commit("repo", "file");
    g.git_in(
        "a",
        &[
            "merge",
            "--allow-unrelated-histories",
            "-m",
            "merge",
            "other",
        ],
    );
    assert_eq!(check(&g, 0, "").out, "");
    g.set.push(("PEFLEET_GOAL_BASE", g.tip("pefleet/a")));
    check(&g, 0, "");
}

#[test]
fn an_exception_covers_only_one_occurrence() {
    let g = goal();
    add(&g, b"line\nORBIT ORBIT\n");
    let entry = |pattern: &str, byte: usize| json!({"pattern":pattern,"commit":g.tip("pefleet/a"),"kind":"added","path":"hidden.txt","line":2,"byte":byte});
    let mut allow = json!([entry(WORD, 1)]);
    let mut wrong = entry(WORD, 1);
    wrong["extra"] = json!("SENSITIVE");
    rules(&g, json!([wrong]));
    check(&g, 1, "configuration");
    let mut elsewhere = entry(WORD, 1);
    elsewhere["path"] = json!("elsewhere");
    rules(&g, json!([elsewhere]));
    check(&g, 20, "added").has("byte 1");
    rules(&g, allow.clone());
    check(&g, 20, "added").has("byte 7");
    allow.as_array_mut().unwrap().push(entry(WORD, 7));
    rules(&g, allow.clone());
    check(&g, 20, "added").has("byte 2");
    allow
        .as_array_mut()
        .unwrap()
        .extend([entry("RBI", 2), entry("RBI", 8)]);
    rules(&g, allow);
    check(&g, 0, "");
    add(&g, b"line\nORBIT ORBIT changed\n");
    check(&g, 20, "added").has(&g.tip("pefleet/a"));
}

#[test]
fn missing_or_invalid_policy_never_passes() {
    let mut g = Goal::new();
    check(&g, 1, "configuration");
    let f = g.path("rules");
    g.set.push((KEY, f.display().to_string()));
    check(&g, 1, "configuration");
    rules(&g, json!([]));
    fs::set_permissions(&f, fs::Permissions::from_mode(0o644)).unwrap();
    check(&g, 1, "configuration");
    fs::set_permissions(&f, fs::Permissions::from_mode(0o600)).unwrap();
    for bad in [
        "",
        "SENSITIVE",
        r#"{"version":1,"patterns":[]}"#,
        r#"{"version":1,"version":1,"patterns":["ORBIT"]}"#,
        r#"[1,["ORBIT"],[]]"#,
        r#"{"version":1,"patterns":[" "]}"#,
        r#"{"version":1,"patterns":["ORBIT"],"allow":[{}]}"#,
    ] {
        fs::write(&f, bad).unwrap();
        check(&g, 1, "configuration");
    }
    rules(&g, json!([]));
    fs::write(&f, vec![b' '; 1024 * 1024 + 1]).unwrap();
    check(&g, 1, "configuration");
    rules(&g, json!([]));
    symlink(&f, g.path("link")).unwrap();
    g.set.push((KEY, g.path("link").display().to_string()));
    check(&g, 1, "configuration");
}

#[test]
fn missing_divergent_shallow_and_unreadable_history() {
    let mut g = goal();
    g.commit("repo", "diverged");
    for base in [
        String::new(),
        "SENSITIVE".into(),
        "1".repeat(40),
        g.tip("main"),
    ] {
        g.set.push(("PEFLEET_GOAL_BASE", base));
        check(&g, 1, "history");
    }
    g.set.push(("PEFLEET_GOAL_BASE", g.base().into()));
    g.set.push(("PEFLEET_GOAL_BRANCH", "main".into()));
    check(&g, 1, "history");
    g.set.push(("PEFLEET_GOAL_BRANCH", "pefleet/a".into()));
    let shallow = g.repo().join(".git/shallow");
    fs::write(&shallow, format!("{}\n", g.base())).unwrap();
    check(&g, 1, "history");
    fs::remove_file(shallow).unwrap();
    // A failed Git command may already have printed a plausible answer.
    let stub = g.path("bin/git");
    let path = std::env::var("PATH").unwrap();
    g.set
        .push(("PATH", format!("{}:{path}", g.path("bin").display())));
    g.set.push(("ORIGINAL_PATH", path));
    for command in [r#"echo SENSITIVE >&2; exit 1"#, "exit 0"] {
        fs::write(
            &stub,
            format!(
                r#"#!/bin/sh
case " $* " in
  *" diff-tree "*) printf ':100644 SENSITIVE'; {command} ;;
esac
PATH="$ORIGINAL_PATH" exec git "$@"
"#
            ),
        )
        .unwrap();
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o700)).unwrap();
        check(&g, 1, "inspect private history");
    }
    fs::remove_file(stub).unwrap();
    let id = g.git(&["rev-parse", "pefleet/a:one.txt"]);
    fs::remove_file(g.repo().join(".git/objects").join(&id[..2]).join(&id[2..])).unwrap();
    check(&g, 1, "history");
}

#[test]
fn a_type_change_checks_the_new_contents() {
    let g = goal();
    let file = g.worktree().join("one.txt");
    fs::remove_file(&file).unwrap();
    symlink("safe", &file).unwrap();
    g.git_in("a", &["commit", "-am", "link"]);
    check(&g, 0, "");
    fs::remove_file(&file).unwrap();
    fs::write(file, WORD).unwrap();
    g.git_in("a", &["commit", "-am", "regular"]);
    check(&g, 20, "added");
}

#[test]
fn successful_git_output_can_still_be_incomplete() {
    let mut g = goal();
    let stub = g.path("bin/git");
    let path = std::env::var("PATH").unwrap();
    g.set
        .push(("PATH", format!("{}:{path}", g.path("bin").display())));
    g.set.push(("ORIGINAL_PATH", path));
    let tip = g.tip("pefleet/a");
    for (command, output) in [("diff-tree", ""), ("rev-list", tip.as_str())] {
        fs::write(
            &stub,
            format!(
                r#"#!/bin/sh
case " $* " in
  *" {command} "*) if test -n '{output}'; then echo '{output}'; fi; exit 0 ;;
esac
PATH="$ORIGINAL_PATH" exec git "$@"
"#
            ),
        )
        .unwrap();
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o700)).unwrap();
        check(&g, 1, "history");
    }
    // A policy edited during inspection cannot approve the old result.
    fs::write(
        &stub,
        r#"#!/bin/sh
case " $* " in
  *" diff-tree "*) echo '{}' > "$PEFLEET_PRIVATE_HISTORY_FILE" ;;
esac
PATH="$ORIGINAL_PATH" exec git "$@"
"#,
    )
    .unwrap();
    check(&g, 1, "configuration");
}
