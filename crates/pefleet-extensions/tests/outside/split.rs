//! `split/check` and `split/parts`

use std::fs;
use std::os::unix::fs::PermissionsExt;

use serde_json::{Value, json};

use crate::scene::{Goal, Said, command};

const CHECK: &str = "split/check";
const PARTS: &str = "split/parts";

const ONE: [&str; 3] = ["one", "pefleet/a-1", "main"];
const TWO: [&str; 3] = ["two", "pefleet/a-2", "pefleet/a-1"];
const THREE: [&str; 3] = ["three", "pefleet/a-3", "pefleet/a-2"];

/// The goal with two commits, `one.txt` and `ui/two.txt`. `main` has `sub/keep.txt`, which it has not changed yet.
fn goal_with_work() -> Goal {
    let mut goal = Goal::new();
    goal.commit("repo", "sub/keep.txt");
    goal.anew();
    goal.commit("a", "one.txt");
    goal.commit("a", "ui/two.txt");
    goal.set = vec![("PEFLEET_GOAL_BASE", goal.tip("main"))];
    goal
}

/// Split the goal into `pefleet/a-1` with `one.txt` and `pefleet/a-2` with everything.
fn two_segments(goal: &Goal, base: &str) {
    goal.git(&["branch", "pefleet/a-1", "pefleet/a~1"]);
    goal.git(&["branch", "pefleet/a-2", "pefleet/a"]);
    goal.segments(&[["one", "pefleet/a-1", base], TWO]);
}

/// The same files in three segments, made the way the request for the step `split` says. They share no commit with the goal.
fn three_segments(goal: &Goal) {
    for (branch, base, files) in [
        ("pefleet/a-1", "main", "one.txt"),
        ("pefleet/a-2", "pefleet/a-1", "ui"),
        ("pefleet/a-3", "pefleet/a-2", "sub"),
    ] {
        goal.git(&["branch", branch, base]);
        change(
            goal,
            branch,
            &format!("git checkout -q pefleet/a -- {files}"),
        );
    }
    goal.segments(&[ONE, TWO, THREE]);
}

/// The goal, which has changed `sub/keep.txt` too, with such a split
fn goal_in_three_segments() -> Goal {
    let goal = goal_with_work();
    change(&goal, "pefleet/a", "echo 3 > sub/keep.txt");
    three_segments(&goal);
    agrees(&goal);
    goal
}

/// Commit on a branch what a command changes.
#[track_caller]
fn change(goal: &Goal, branch: &str, what: &str) {
    goal.git(&["worktree", "add", "-q", "-f", "../change", branch]);
    let commit = "git add -A && { git diff --cached --quiet || git commit -q -m change; }";
    let mut sh = command("sh");
    sh.args(["-e", "-c", &format!("{what}\n{commit}")])
        .current_dir(goal.repo().join("../change"));
    let said = Said::of(&mut sh);
    assert_eq!(said.code, Some(0), "{what}: {}{}", said.out, said.err);
    goal.git(&["worktree", "remove", "--force", "../change"]);
}

#[track_caller]
fn agrees(goal: &Goal) {
    assert_eq!(goal.run(CHECK).answers(0, "").out, "");
}

/// The file as a worker could have written it
fn write(goal: &Goal, text: impl AsRef<[u8]>) {
    fs::write(goal.state("segments.json"), text).unwrap();
}

/// From now on, git fails if this is one of its arguments.
fn git_fails_at(goal: &mut Goal, word: &str) {
    let real = Said::of(command("sh").args(["-c", "command -v git"])).out;
    let dir = goal.state("bin");
    fs::create_dir_all(&dir).unwrap();
    let text = format!(
        "#!/bin/sh\nfor word; do [ \"$word\" != '{word}' ] || {{ echo 'no such luck' >&2; exit 128; }}; done\nexec {} \"$@\"\n",
        real.trim_end()
    );
    let git = dir.join("git");
    fs::write(&git, text).unwrap();
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", dir.display(), std::env::var("PATH").unwrap());
    goal.set.push(("PATH", path));
}

#[test]
fn split_check() {
    let mut goal = goal_with_work();
    let file = goal.state("segments.json").display().to_string();
    let says = |goal: &Goal, text: &str| {
        let said = goal.run(CHECK).answers(10, "");
        assert_eq!(said.out, format!("{text}\n"));
    };
    let none = format!("There is no {file}. Write it as described in the request.");
    says(&goal, &none);
    write(&goal, "");
    says(&goal, &none);

    let wrong = format!("{file} has to be a JSON object with a non-empty array \"segments\".");
    for text in [
        "\n",
        "no json",
        "[]",
        "{}",
        r#"{"segments": []}"#,
        r#"{"segments": {"a": {}}}"#,
        r#"{"segments": [1]}"#,
        r#"{"segments": [["one", "pefleet/a", "main", "w"]]}"#,
        r#"[[{"name": "one"}]]"#,
        r#"{"segments": [{}]} {"segments": [{}]}"#,
    ] {
        write(&goal, text);
        says(&goal, &wrong);
    }

    // All that is missing, and not only the first
    let gaps = json!({"segments": [
        {"name": "x"},
        {"name": "", "branch": 1, "base": null, "releasable_why": "w"},
        {"name": "x", "branch": "b", "base": "main", "releasable_why": "w"},
        {"name": "x", "branch": "c", "base": "main"},
    ]});
    write(&goal, gaps.to_string());
    says(
        &goal,
        &format!(
            "{file} is incomplete:\nsegments[0] has no branch\nsegments[0] has no base\nsegments[0] has no releasable_why\nsegments[1] has no name\nsegments[1] has no branch\nsegments[1] has no base\nsegments[3] has no releasable_why"
        ),
    );

    let all = ["all", "pefleet/a", "main"];
    goal.segments(&[all]);
    agrees(&goal);
    two_segments(&goal, "main");
    agrees(&goal);
    goal.segments(&[TWO, ONE]);
    says(
        &goal,
        "Segment two builds on pefleet/a-1, which comes later. List the segments in the order in which they can be merged.",
    );
    goal.segments(&[["one", "pefleet/a-1", "nowhere"]]);
    says(
        &goal,
        "Segment one: the base nowhere is neither an earlier segment nor an existing branch. If it exists on the remote, run git fetch.",
    );
    goal.segments(&[["one", "pefleet/a-9", "main"]]);
    says(&goal, "Segment one: there is no branch pefleet/a-9.");
    goal.segments(&[ONE]);
    goal.run(CHECK).answers(10, "ui/two.txt");
    goal.segments(&[
        ["one", "pefleet/a-2", "main"],
        ["two", "pefleet/a", "pefleet/a-2"],
    ]);
    says(
        &goal,
        "Segment two is empty: pefleet/a-2 and pefleet/a do not differ.",
    );
    goal.segments(&[TWO, ONE, ["again", "pefleet/a-2", "main"], ONE]);
    says(
        &goal,
        "Several segments use the branch pefleet/a-1\npefleet/a-2.",
    );

    goal.git(&["checkout", "-q", "--orphan", "other"]);
    goal.git(&["commit", "-q", "-m", "other"]);
    goal.git(&["checkout", "-q", "main"]);
    goal.segments(&[["all", "pefleet/a", "other"]]);
    says(
        &goal,
        "Segment all: pefleet/a and other have no common history.",
    );

    goal.segments(&[all]);
    goal.set.push(("PEFLEET_GOAL_BRANCH", "gone".into()));
    goal.run(CHECK).answers(1, "cannot compare");
}

/// What would break a line in a message is printed as `jq` does it.
#[test]
fn split_check_and_parts_with_a_strange_name() {
    let goal = goal_with_work();
    let segment = |name: &str, branch: &str| {
        json!({"segments": [{"name": name, "branch": branch, "base": "main", "releasable_why": "w"}]}).to_string()
    };
    let name = "a\tb\nc\\d\re ü";
    write(&goal, segment(name, "pefleet/a"));
    agrees(&goal);
    let part: Value = serde_json::from_str(&goal.run(PARTS).answers(0, "").out).unwrap();
    assert_eq!(part["name"], r"a\tb\nc\\d\re ü");
    write(&goal, segment(name, "none"));
    let said = goal.run(CHECK).answers(10, "");
    assert_eq!(
        said.out,
        "Segment a\\tb\\nc\\\\d\\re ü: there is no branch none.\n"
    );

    // A text that was cut in the middle of an emoji, and one with a byte that is no UTF-8
    let half = segment("NAME", "pefleet/a").replace("NAME", r"\ude00 half");
    write(&goal, half);
    agrees(&goal);
    goal.run(PARTS).answers(0, "\u{fffd} half");
    let text = segment("NAME", "pefleet/a");
    let (before, after) = text.split_once("NAME").unwrap();
    write(
        &goal,
        [before.as_bytes(), b"\xff byte", after.as_bytes()].concat(),
    );
    agrees(&goal);
    goal.run(PARTS).answers(0, "\u{fffd} byte");
}

#[test]
fn split_check_wants_stacked_segments() {
    let goal = goal_with_work();
    two_segments(&goal, "main");
    change(&goal, "pefleet/a-1", "echo extra > extra");
    let said = goal.run(CHECK).answers(10, "");
    assert_eq!(
        said.out,
        "Segment two: pefleet/a-2 does not contain the latest commits of pefleet/a-1. Merge pefleet/a-1 into it.\n"
    );
}

#[test]
fn split_check_after_a_fix_in_the_last_segment() {
    let goal = goal_in_three_segments();
    let fix = "echo fixed > one.txt; echo more > new.txt";
    change(&goal, "pefleet/a-3", fix);
    agrees(&goal);
    // What comes to the goal later has to come to the segments too.
    change(&goal, "pefleet/a", "echo late > late.txt");
    let said = goal.run(CHECK).answers(10, " late.txt ");
    said.has("The last segment (pefleet/a-3) has never had the same files as pefleet/a, so something may be missing. They differ:\n ")
        .has("\n\nBoth branches need the same files now:
1. If pefleet/a-3 lacks work, bring it into the segment where it belongs, and merge that one into the later ones. Keep the fixes that only the segments have.
2. Merge pefleet/a-3 into pefleet/a. Remove there too what was taken out of the segments on purpose.
3. This has to show nothing: git diff pefleet/a pefleet/a-3 --\n");
    change(&goal, "pefleet/a-3", "echo late > late.txt");
    change(&goal, "pefleet/a", "git merge -q -X theirs pefleet/a-3");
    agrees(&goal);
}

/// A long list would hide what to do about it.
#[test]
fn split_check_names_at_most_twenty_files() {
    let goal = goal_with_work();
    let many = "for n in $(seq 10 40); do echo $n > many-$n; done";
    two_segments(&goal, "main");
    change(&goal, "pefleet/a", many);
    let said = goal.run(CHECK).answers(10, "never had the same files");
    said.has("many-29").lacks("many-30");
    goal.git(&["branch", "-f", "pefleet/a-2", "pefleet/a"]);
    agrees(&goal);
    change(&goal, "pefleet/a-2", "git rm -q 'many-*'");
    let said = goal.run(CHECK).answers(10, "has lost");
    said.has("many-29\n").lacks("many-30");
}

#[test]
fn split_check_after_a_fix_in_a_segment_in_the_middle() {
    let goal = goal_in_three_segments();
    change(&goal, "pefleet/a-2", "echo fixed > ui/two.txt");
    let behind = "pefleet/a-3 does not contain the latest commits of pefleet/a-2";
    goal.run(CHECK).answers(10, behind);
    change(&goal, "pefleet/a-3", "git merge -q pefleet/a-2");
    agrees(&goal);
}

#[test]
fn split_check_notices_files_that_got_lost_after_the_split() {
    let goal = goal_in_three_segments();
    change(&goal, "pefleet/a-3", "git rm -q ui/two.txt");
    let lost = "The last segment (pefleet/a-3) has lost what pefleet/a has changed in these files:\nui/two.txt\n\nBoth";
    goal.run(CHECK).answers(10, lost);
    // Only renamed
    let rename = "mkdir -p ui; printf ui/two.txt > ui/second.txt";
    change(&goal, "pefleet/a-3", rename);
    agrees(&goal);
    change(&goal, "pefleet/a-3", "printf sub/keep.txt > sub/keep.txt");
    let said = goal.run(CHECK).answers(10, "files:\nsub/keep.txt\n\n");
    said.lacks("ui/two.txt");
    // It was on purpose, and so the goal does the same.
    let same = "git merge -q -X theirs pefleet/a-3; git rm -q --ignore-unmatch ui/two.txt; printf sub/keep.txt > sub/keep.txt";
    change(&goal, "pefleet/a", same);
    agrees(&goal);
}

/// git puts a name with a tab or an umlaut into quotes.
#[test]
fn split_check_notices_a_lost_file_with_a_strange_name() {
    let goal = goal_with_work();
    let files = "echo 1 > \"$(printf 'a\\tb')\"; echo 2 > ü.txt";
    change(&goal, "pefleet/a", files);
    two_segments(&goal, "main");
    goal.git(&["branch", "-f", "pefleet/a-2", "pefleet/a"]);
    agrees(&goal);
    change(&goal, "pefleet/a-2", "git mv ü.txt ö.txt");
    agrees(&goal);
    change(&goal, "pefleet/a-2", "git rm -q a*");
    let said = goal.run(CHECK).answers(10, "files:\n\"a\\tb\"\n\n");
    said.lacks("303");
}

#[test]
fn split_check_after_a_merge_of_the_goal_that_dropped_its_work() {
    let goal = goal_in_three_segments();
    change(&goal, "pefleet/a-3", "echo fixed > one.txt");
    change(&goal, "pefleet/a", "echo late > one.txt");
    goal.run(CHECK).answers(10, "one.txt");
    change(&goal, "pefleet/a-3", "git merge -q -X ours pefleet/a");
    goal.run(CHECK).answers(10, "never had the same files");
}

/// The files can have been the same before a branch was merged into the last segment, and not on its own line.
#[test]
fn split_check_finds_the_files_of_the_goal_in_a_merged_branch() {
    let goal = goal_with_work();
    goal.git(&["branch", "pefleet/a-1", "main"]);
    goal.git(&["branch", "side", "main"]);
    change(&goal, "side", "git checkout -q pefleet/a -- one.txt ui");
    change(&goal, "pefleet/a-1", "echo fix > fix.txt");
    change(&goal, "pefleet/a-1", "git merge -q --no-ff --no-edit side");
    goal.segments(&[ONE]);
    agrees(&goal);
}

#[test]
fn split_check_takes_a_fix_that_undoes_a_change_for_a_fix() {
    let goal = goal_with_work();
    change(&goal, "pefleet/a", "echo 3 > sub/keep.txt");
    change(&goal, "pefleet/a", "echo 1b > one.txt");
    three_segments(&goal);
    agrees(&goal);
    change(&goal, "pefleet/a-3", "printf one.txt > one.txt");
    agrees(&goal);
}

/// A question that fails must not look like one that has found nothing.
#[test]
fn split_check_without_an_answer_of_git() {
    for word in [
        "--first-parent",
        "^GOAL",
        "--ancestry-path",
        "--no-renames",
        "--diff-filter=R",
        "--stat",
        "merge-base",
    ] {
        let mut goal = goal_in_three_segments();
        // Each is asked only if the questions before it have found nothing wrong, and --stat only if one has.
        change(&goal, "pefleet/a-3", "echo fixed > one.txt");
        if word == "--stat" {
            change(&goal, "pefleet/a", "echo late > late.txt");
        }
        if word == "merge-base" {
            // It is also asked about each segment, but not with this commit.
            let start = goal.tip("main~1");
            goal.set.push(("PEFLEET_GOAL_BASE", start.clone()));
            git_fails_at(&mut goal, &start);
        } else {
            let word = word.replace("GOAL", &goal.tip("pefleet/a"));
            git_fails_at(&mut goal, &word);
        }
        let said = goal.run(CHECK);
        assert_eq!((said.code, &*said.out), (Some(1), ""), "{word}");
        let expected = "cannot compare pefleet/a and pefleet/a-3";
        assert!(said.err.contains(expected), "{word}: {}", said.err);
    }
}

/// Nor is it the fault of the worker.
#[test]
fn split_check_blames_nobody_if_git_fails() {
    for word in ["--is-ancestor", "remote", "merge-base"] {
        let mut goal = goal_with_work();
        two_segments(&goal, "main");
        git_fails_at(&mut goal, word);
        goal.run(CHECK).answers(1, "git has failed: no such luck");
    }
}

#[test]
fn split_check_notices_what_the_goal_has_taken_back() {
    let goal = goal_in_three_segments();
    change(&goal, "pefleet/a", "echo no > no.txt");
    change(&goal, "pefleet/a-3", "echo no > no.txt");
    agrees(&goal);
    change(&goal, "pefleet/a", "git rm -q no.txt");
    let back = "pefleet/a has taken something back, and the last segment (pefleet/a-3) has not been in that state since.\n\nBoth";
    goal.run(CHECK).answers(10, back);
    let late = "git rm -q no.txt; echo fix > fix.txt";
    change(&goal, "pefleet/a-3", late);
    goal.run(CHECK).answers(10, back);
    change(&goal, "pefleet/a", "git merge -q -X theirs pefleet/a-3");
    agrees(&goal);
}

/// What the segment has had before it took the same back does not count.
#[test]
fn split_check_after_both_have_taken_something_back() {
    let goal = goal_in_three_segments();
    for what in ["echo no > no.txt", "git rm -q no.txt"] {
        change(&goal, "pefleet/a", what);
        change(&goal, "pefleet/a-3", what);
    }
    change(&goal, "pefleet/a-3", "echo fix > fix.txt");
    agrees(&goal);
}

/// Then the base of the first segment can have gone on, and the goal has not lost what is new there.
#[test]
fn split_check_without_a_start_after_a_merge_of_the_trunk() {
    let mut goal = goal_in_three_segments();
    goal.set.push(("PEFLEET_GOAL_BASE", String::new()));
    goal.commit("repo", "other.txt");
    change(&goal, "pefleet/a-1", "git merge -q --no-edit main");
    change(&goal, "pefleet/a-2", "git merge -q --no-edit pefleet/a-1");
    change(&goal, "pefleet/a-3", "git merge -q --no-edit pefleet/a-2");
    agrees(&goal);
}

#[test]
fn split_check_after_a_fix_and_a_merge_of_the_trunk() {
    let goal = goal_in_three_segments();
    change(&goal, "pefleet/a-3", "echo fixed > one.txt");
    goal.git(&["merge", "-q", "--squash", "pefleet/a-1"]);
    goal.git(&["commit", "-q", "-m", "one, squashed"]);
    goal.commit("repo", "other.txt");
    change(&goal, "pefleet/a-2", "git merge -q main");
    change(&goal, "pefleet/a-3", "git merge -q pefleet/a-2");
    agrees(&goal);
    // A person merges the last pull request into the one below it. The worker takes its segment out.
    let merge = "git merge -q --no-ff pefleet/a-3";
    change(&goal, "pefleet/a-2", merge);
    goal.segments(&[["two", "pefleet/a-2", "main"]]);
    agrees(&goal);
}

#[test]
fn split_check_without_the_commit_that_the_goal_began_with() {
    let mut goal = goal_in_three_segments();
    // With the same files, nothing can be missing.
    goal.set.push(("PEFLEET_GOAL_BASE", format!("{:040}", 1)));
    assert_eq!(goal.run(CHECK).code, Some(0));
    change(&goal, "pefleet/a-3", "echo fixed > one.txt");
    goal.set.push(("PEFLEET_GOAL_BASE", String::new()));
    agrees(&goal);
    goal.set.push(("PEFLEET_GOAL_BASE", format!("{:040}", 1)));
    goal.run(CHECK).answers(1, "");
}

/// Then each segment is compared with its own base, also if that is not a part of the split.
#[test]
fn split_check_compares_each_segment_with_its_own_base() {
    let mut goal = goal_with_work();
    goal.set = vec![("PEFLEET_GOAL_BASE", String::new())];
    two_segments(&goal, "main");
    goal.git(&["branch", "other", "pefleet/a"]);
    goal.segments(&[ONE, ["two", "pefleet/a-2", "other"]]);
    let said = goal.run(CHECK).answers(10, "");
    let expected = "Segment two is empty: other and pefleet/a-2 do not differ.\n";
    assert_eq!(said.out, expected);

    // The history to look at begins with the base of the first one.
    change(&goal, "pefleet/a-2", "echo fix > fix.txt");
    agrees(&goal);

    // The second one is in main already, and that is not its base.
    goal.git(&["branch", "old", "main~1"]);
    goal.git(&["branch", "-f", "pefleet/a-1", "main"]);
    goal.segments(&[
        ["two", "pefleet/a-2", "main"],
        ["one", "pefleet/a-1", "old"],
    ]);
    goal.set.push(("PEFLEET_GOAL_BRANCH", "pefleet/a-1".into()));
    agrees(&goal);
}

#[test]
fn split_check_after_the_first_merge() {
    let goal = goal_with_work();
    two_segments(&goal, "main");
    goal.git(&["merge", "-q", "--no-ff", "-m", "merged", "pefleet/a-1"]);
    agrees(&goal);
}

#[test]
fn split_check_with_a_remote_of_another_name() {
    let goal = goal_with_work();
    goal.git(&["init", "-q", "--bare", "../remote.git"]);
    goal.git(&["remote", "add", "upstream", "../remote.git"]);
    goal.git(&["push", "-q", "upstream", "main:trunk"]);
    two_segments(&goal, "trunk");
    goal.git(&["update-ref", "-d", "refs/remotes/upstream/trunk"]);
    goal.run(CHECK).answers(10, "git fetch");
    goal.git(&["fetch", "-q", "upstream"]);
    agrees(&goal);
}

#[test]
fn split_check_with_a_branch_named_like_a_directory() {
    let mut goal = goal_with_work();
    goal.git(&["branch", "sub", "pefleet/a"]);
    goal.segments(&[["all", "pefleet/a", "main"]]);
    goal.set = vec![
        ("PEFLEET_GOAL_BASE", String::new()),
        ("PEFLEET_GOAL_BRANCH", "sub".into()),
    ];
    agrees(&goal);
}

/// The parts that `split/parts` prints, one object on each line
#[track_caller]
fn parts(goal: &Goal) -> Vec<Value> {
    let said = goal.run(PARTS).answers(0, "");
    let lines = said.out.lines();
    lines
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[track_caller]
fn names(goal: &Goal) -> Vec<String> {
    let names = parts(goal).into_iter();
    names
        .map(|part| part["name"].as_str().unwrap().into())
        .collect()
}

#[test]
fn split_parts() {
    let goal = goal_with_work();
    let nothing = || assert_eq!(goal.run(PARTS).answers(0, "").out, "");
    nothing();
    for text in ["", "\n", r#"{"segments": []}"#] {
        write(&goal, text);
        nothing();
    }
    two_segments(&goal, "main");
    let (main, one, two) = (
        goal.tip("main"),
        goal.tip("pefleet/a-1"),
        goal.tip("pefleet/a-2"),
    );
    let expected = format!(
        "{{\"name\":\"one\",\"branch\":\"pefleet/a-1\",\"from\":\"{main}\",\"to\":\"{one}\"}}\n{{\"name\":\"two\",\"branch\":\"pefleet/a-2\",\"from\":\"{one}\",\"to\":\"{two}\"}}\n"
    );
    assert_eq!(goal.run(PARTS).answers(0, "").out, expected);
    // What has come to the base since is no change of a part.
    goal.commit("repo", "later.txt");
    assert_eq!(goal.run(PARTS).answers(0, "").out, expected);

    // The first one is merged, and later its branch is gone.
    goal.git(&["merge", "-q", "--no-ff", "-m", "merge", "pefleet/a-1"]);
    assert_eq!(names(&goal), ["two"]);
    goal.segments(&[
        ["one", "pefleet/a-9", "main"],
        ["two", "pefleet/a-2", "main"],
    ]);
    assert_eq!(names(&goal), ["two"]);

    let broken = |text: &str| {
        let said = goal.run(PARTS).answers(1, "");
        assert_eq!(said.err, format!("{text}\n"));
    };
    goal.segments(&[["two", "pefleet/a-2", "nowhere"]]);
    broken("There is no branch nowhere, on which two builds.");
    let file = goal.state("segments.json").display().to_string();
    for text in [
        "{",
        "[]",
        "{}",
        r#"{"segments": [1]}"#,
        r#"{"segments": [{"name": "x"}]}"#,
        r#"{"segments": [{"name": "", "branch": "pefleet/a", "base": "main"}]}"#,
        r#"{"segments": [{"name": "x", "branch": "pefleet/a", "base": 1}]}"#,
    ] {
        write(&goal, text);
        broken(&format!("{file} does not say which parts there are."));
    }
    goal.git(&["checkout", "-q", "--orphan", "other"]);
    goal.git(&["commit", "-q", "-m", "other"]);
    goal.segments(&[["two", "pefleet/a-2", "other"]]);
    broken("pefleet/a-2 and other have no common history.");
}

/// What is on a remote is newer, but the parts below are those that are here.
#[test]
fn split_parts_begin_where_the_part_below_is_here() {
    let goal = goal_with_work();
    two_segments(&goal, "main");
    let (main, one) = (goal.tip("main"), goal.tip("pefleet/a-1"));
    goal.git(&["init", "-q", "--bare", "../remote.git"]);
    goal.git(&["remote", "add", "upstream", "../remote.git"]);
    goal.git(&["push", "-q", "upstream", "main:pefleet/a-1"]);
    goal.git(&["push", "-q", "upstream", "pefleet/a-1:main"]);
    // The whole of the first part is in the main of the remote.
    let found = parts(&goal);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0]["from"], *one);
    // Without the branch here, there is still that of the remote.
    goal.git(&["branch", "-q", "-D", "pefleet/a-1"]);
    let found = parts(&goal);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0]["from"], *main);
}

#[test]
fn split_parts_without_an_answer_of_git() {
    let mut goal = goal_with_work();
    two_segments(&goal, "main");
    git_fails_at(&mut goal, "diff");
    let said = goal.run(PARTS);
    assert_eq!(said.code, Some(1));
    let expected = "git cannot compare main and pefleet/a-1.";
    assert!(said.err.contains(expected), "{}", said.err);
}

const SIZE: &str = "split/size";

#[test]
fn size_does_not_drop_work_pushed_to_a_forks_same_named_branch() {
    let mut g = goal_with_work();
    g.set.push(("PEFLEET_PR_LINES", "0".into()));
    for remote in ["origin", "fork"] {
        g.git(&["remote", "add", remote, "."]);
        g.git(&["update-ref", &format!("refs/remotes/{remote}/main"), "main"]);
    }
    g.git(&["update-ref", "refs/remotes/fork/main", "pefleet/a~1"]);
    g.run(SIZE).answers(10, "2 added, 0 deleted");
    g.git(&["branch", "--set-upstream-to=fork/main", "main"]);
    g.git(&["update-ref", "refs/remotes/fork/main", "main"]);
    g.git(&["update-ref", "refs/remotes/origin/main", "pefleet/a~1"]);
    g.run(SIZE).answers(10, "2 added, 0 deleted");
}

#[test]
fn size_is_zero_after_only_a_fast_forward() {
    let mut g = goal_with_work();
    g.anew();
    g.set.push(("PEFLEET_PR_LINES", "0".into()));
    g.commit("repo", "incoming");
    g.git_in("a", &["merge", "--ff-only", "main"]);
    g.commit("repo", "later");
    g.run(SIZE).answers(0, "");
}

#[test]
fn size_counts_only_the_merged_remote_history_as_inherited() {
    let mut g = goal_with_work();
    g.set.push(("PEFLEET_PR_LINES", "0".into()));
    g.git(&["remote", "add", "upstream", "."]);
    g.git(&["branch", "incoming", "main"]);
    change(&g, "incoming", "echo incoming > new");
    let tracking = "refs/remotes/upstream/main";
    g.git(&["update-ref", tracking, "incoming"]);
    g.run(SIZE).answers(10, "2 added, 0 deleted");
    g.git_in("a", &["merge", "--no-edit", tracking]);
    change(&g, "incoming", "echo later > later");
    g.git(&["update-ref", tracking, "incoming"]);
    g.run(SIZE).answers(10, "2 added, 0 deleted");
}

#[test]
fn size_keeps_each_parts_work_when_they_merge_different_target_updates() {
    let mut g = goal_with_work();
    g.set.push(("PEFLEET_PR_LINES", "0".into()));
    g.set.push(("PEFLEET_GOAL_TARGET", String::new()));
    g.git(&["branch", "release", "main"]);
    two_segments(&g, "release");
    let both = "pefleet/a-1: 1 added, 0 deleted, pefleet/a-2: 1 added, 0 deleted";
    g.run(SIZE).answers(10, both);
    change(&g, "release", "echo first > first");
    change(&g, "pefleet/a-1", "git merge --no-edit release");
    change(&g, "pefleet/a-2", "git merge --no-edit pefleet/a-1");
    change(&g, "release", "echo second > second");
    change(&g, "pefleet/a-2", "git merge --no-edit release");
    g.run(SIZE).answers(10, both);
    change(&g, "pefleet/a-2", "echo extra > extra");
    g.set.push(("PEFLEET_PR_LINES", "1".into()));
    let said = g.run(SIZE).answers(10, "pefleet/a-2: 2 added, 0 deleted");
    assert!(!said.out.contains("pefleet/a-1"));
}

#[test]
fn size_counts_conflict_edits_above_another_goals_work() {
    let mut g = goal_with_work();
    change(&g, "main", "printf 'original\\na\\nb\\nc\\nd\\n' > shared");
    change(
        &g,
        "pefleet/a",
        "git merge --no-edit main; printf 'below\\na\\nb\\nc\\nd\\n' > shared",
    );
    g.git(&["branch", "below", "pefleet/a"]);
    g.set.push(("PEFLEET_GOAL_BASE", g.tip("below")));
    g.set.push(("PEFLEET_PR_LINES", "0".into()));
    change(&g, "pefleet/a", "echo own > own; echo goal > sub/keep.txt");
    g.run(SIZE).answers(10, "2 added, 1 deleted");
    // The first conflict predates the goal. The second arises from its own edit.
    change(
        &g,
        "main",
        "printf 'target\\na\\nb\\nc\\nd\\nincoming\\n' > shared; echo target > sub/keep.txt",
    );
    change(
        &g,
        "pefleet/a",
        "git merge --no-edit main || test -f \"$(git rev-parse --git-path MERGE_HEAD)\"
        printf 'resolved\\na\\nb\\nc\\nd\\nincoming\\n' > shared; echo resolved > sub/keep.txt",
    );
    let snapshot = || {
        [
            g.git(&["show-ref"]),
            g.git_in("a", &["status", "--porcelain"]),
            g.git_in("a", &["write-tree"]),
        ]
    };
    let before = snapshot();
    g.run(SIZE).answers(10, "3 added, 2 deleted");
    assert_eq!(before, snapshot());
    g.set.push(("PEFLEET_PR_LINES", "3".into()));
    g.run(SIZE).answers(0, "");
    g.set.push(("PEFLEET_PR_DELETED", "1".into()));
    g.run(SIZE).answers(10, "3 added, 2 deleted");
}

#[test]
fn size_reports_incomparable_merged_targets() {
    let g = goal_with_work();
    g.git(&["remote", "add", "upstream", "."]);
    g.git(&["branch", "incoming", "main"]);
    change(&g, "incoming", "echo incoming > new");
    g.git(&["update-ref", "refs/remotes/upstream/main", "incoming"]);
    g.commit("repo", "local");
    g.git_in("a", &["merge", "--no-edit", "main"]);
    g.git_in("a", &["merge", "--no-edit", "incoming"]);
    g.run(SIZE)
        .answers(1, "multiple merged targets for pefleet/a");
}

#[test]
fn size_needs_a_working_merge_tree_for_divergent_history() {
    let mut g = goal_with_work();
    g.set.push(("PEFLEET_GOAL_BASE", g.tip("pefleet/a~1")));
    g.commit("repo", "new");
    g.git_in("a", &["merge", "--no-edit", "main"]);
    git_fails_at(&mut g, "merge-tree");
    g.run(SIZE).answers(1, "merge-tree");
}

#[test]
fn size_counts_only_the_work_since_the_goal_started_on_an_existing_branch() {
    let mut goal = goal_with_work();
    goal.set = vec![
        ("PEFLEET_GOAL_BASE", goal.tip("pefleet/a~1")),
        ("PEFLEET_STEP_COMMIT", String::new()),
        ("PEFLEET_PR_LINES", "1".into()),
    ];
    change(
        &goal,
        "pefleet/a",
        "git rm -q sub/keep.txt one.txt; mkdir tests; echo test > tests/a; echo doc > README.md",
    );
    goal.run(SIZE).answers(0, "");
    goal.set.push(("PEFLEET_PR_DELETED", "25".into()));
    goal.run(SIZE).answers(10, "pefleet/a: 1 added, 2 deleted");
    goal.set.push(("PEFLEET_PR_IGNORE", "ui/**".into()));
    goal.run(SIZE).answers(10, "2 added, 2 deleted");
    goal.set.push(("PEFLEET_PR_IGNORE", "-".into()));
    goal.run(SIZE).answers(10, "3 added, 2 deleted");
}

#[test]
fn size_reports_only_parts_over_the_limit_in_one_answer() {
    let mut goal = goal_with_work();
    goal.set.push(("PEFLEET_PR_LINES", "1".into()));
    two_segments(&goal, "main");
    goal.run(SIZE).answers(0, "");
    change(&goal, "pefleet/a-2", "echo more > ui/more.txt");
    let said = goal.run(SIZE).answers(10, "pefleet/a-2: 2 added");
    assert!(!said.out.contains("pefleet/a-1"));
    goal.set.push(("PEFLEET_PR_LINES", "0".into()));
    let said = goal.run(SIZE).answers(10, "limit of 0");
    let warning = said.out.lines().next().unwrap();
    assert!(warning.contains("pefleet/a-1: 1 added"));
    assert!(warning.contains("pefleet/a-2: 2 added"));
}

#[test]
fn size_cannot_pass_with_bad_settings_or_missing_evidence() {
    let mut goal = goal_with_work();
    goal.set.push(("PEFLEET_PR_DELETED", "101".into()));
    goal.run(SIZE).answers(1, "PEFLEET_PR_DELETED");
    goal.set.pop();
    write(&goal, "oops");
    goal.run(SIZE).answers(1, "segments.json");
    goal.segments(&[ONE]);
    goal.run(SIZE).answers(1, "pefleet/a-1");
}
