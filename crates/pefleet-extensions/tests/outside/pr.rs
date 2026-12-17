//! `github/pr`

use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;

use serde_json::{Value, json};

use crate::scene::{Goal, check_run, root};

const PR: &str = "github/pr";
/// The worker has an errand, so this is one of the `watch_checks`.
const ERRAND: (&str, &str) = ("PEFLEET_ERRAND_KEY", "ci:1");
const CLOSE_STALE: (&str, &str) = ("PEFLEET_GITHUB_CLOSE_STALE", "1");

fn set(goal: &mut Goal, all: &[(&'static str, &str)]) {
    goal.set = all
        .iter()
        .map(|(name, value)| (*name, value.to_string()))
        .collect();
}

fn url(number: u32) -> String {
    format!("https://github.invalid/pull/{number}")
}

/// The addresses in `prs.json`
fn urls(goal: &Goal) -> Vec<Value> {
    goal.prs().iter().map(|pull| pull["url"].clone()).collect()
}

/// Like `answers`, but the standard error may say more.
#[track_caller]
fn says_later(goal: &Goal, why: &str) {
    let said = goal.run(PR);
    let expected = format!("cannot ask GitHub: {why}\n");
    assert_eq!((said.code, said.out), (Some(30), expected));
}

fn empty_commit(goal: &Goal) {
    goal.git_in("a", &["commit", "-q", "--allow-empty", "-m", "more"]);
}

#[test]
fn github_pr_check_after_a_merge() {
    let goal = Goal::new();
    goal.pull("pefleet/a", 1, "MERGED");
    goal.run(PR).answers(0, "");
    empty_commit(&goal);
    let said = goal.run(PR).answers(10, "");
    let expected = "The pull requests are not complete:
- The pull request https://github.invalid/pull/1 was merged without the latest commits of pefleet/a. Push them and open another pull request.
";
    assert_eq!(said.out, expected);
    goal.pull("pefleet/a", 2, "OPEN");
    goal.run(PR).answers(0, "");
    assert_eq!(urls(&goal), [url(2)]);
    // Without the branch, nobody knows what was merged.
    let mut goal = goal;
    goal.forget_pulls();
    goal.pull("pefleet/a", 3, "MERGED");
    set(&mut goal, &[("PEFLEET_GOAL_BRANCH", "gone")]);
    goal.change_pull(3, "branch", json!("gone"));
    goal.run(PR)
        .answers(10, "without the latest commits of gone");
}

/// What this writes is read by the scripts of older versions, and by those that people have copied or written.
#[test]
fn github_pr_writes_its_list() {
    let goal = Goal::with_stack_of_three();
    fs::remove_file(goal.state("prs.json")).unwrap();
    goal.segments(&[
        ["one", "pefleet/a-1", "main"],
        ["two", "pefleet/a-2", "pefleet/a-1"],
    ]);
    for number in [1, 2] {
        goal.change_pull(number, "headRefOid", json!(goal.tip("pefleet/a")));
    }
    goal.change_pull(2, "isDraft", json!(false));
    let said = goal.run(PR).answers(0, "");
    assert_eq!(said.out, "");
    let entry = |number, base: &str, is_draft| {
        json!({
            "branch": format!("pefleet/a-{number}"), "url": url(number), "state": "OPEN", "isDraft": is_draft,
            "headRefOid": goal.tip("pefleet/a"), "baseRefName": base,
        })
    };
    let expected = [entry(1, "main", true), entry(2, "pefleet/a-1", false)];
    assert_eq!(goal.prs(), expected);
    assert!(!goal.state("prs.json.tmp").exists());
    goal.run("github/ci").answers(0, "");
    goal.run("github/conflicts").answers(0, "");
}

/// This is a file as the script wrote it, with what the real gh says in its order.
#[test]
fn github_pr_and_the_others_read_the_list_of_the_script() {
    let mut goal = Goal::new();
    let mine = goal.tip("pefleet/a");
    let text = format!(
        "[{{\"branch\":\"pefleet/a\",\"baseRefName\":\"main\",\"headRefOid\":\"{mine}\",\"isDraft\":false,\"state\":\"OPEN\",\"url\":\"{}\"}}]\n",
        url(1)
    );
    let write = || fs::write(goal.state("prs.json"), &text).unwrap();
    write();
    goal.pull("pefleet/a", 1, "OPEN");
    goal.checks(1, &[check_run("a", Some("FAILURE"))]);
    goal.run("github/ci").answers(10, "- a:");
    goal.change_pull(1, "mergeable", json!("CONFLICTING"));
    goal.run("github/conflicts").answers(10, "pull/1 conflicts");
    // It knows from there which commit was here.
    goal.change_pull(1, "state", json!("MERGED"));
    goal.change_pull(1, "headRefOid", json!("f".repeat(40)));
    goal.run(PR).answers(0, "");
    // And it knows the drafts that a new split has left behind.
    write();
    goal.git(&["branch", "pefleet/a-1", "pefleet/a"]);
    goal.change_pull(1, "state", json!("OPEN"));
    goal.pull("pefleet/a-1", 2, "OPEN");
    goal.segments(&[["one", "pefleet/a-1", "main"]]);
    set(&mut goal, &[CLOSE_STALE]);
    goal.run(PR).answers(0, "");
    assert_eq!(goal.on_github(1)["state"], "CLOSED");
    goal.set = vec![("PEFLEET_SCREENSHOT_PATHS", "^ui/".into())];
    fs::remove_file(goal.state("segments.json")).unwrap();
    fs::write(goal.state("prs.json"), &text).unwrap();
    goal.run("github/screenshots").answers(10, "ui/two.txt");
}

#[test]
fn github_pr_check_compares_the_base() {
    let goal = Goal::new();
    goal.git(&["branch", "pefleet/a-1", "pefleet/a~1"]);
    goal.git(&["branch", "pefleet/a-2", "pefleet/a"]);
    let split = |base| {
        goal.segments(&[["one", "pefleet/a-1", "main"], ["two", "pefleet/a-2", base]]);
    };
    split("pefleet/a-1");
    goal.pull("pefleet/a-1", 1, "OPEN");
    goal.pull("pefleet/a-2", 2, "OPEN");
    let why = "\n- The pull request https://github.invalid/pull/2 goes to main, but segments.json says pefleet/a-1. Change one of them.\n";
    goal.run(PR).answers(10, why);
    assert!(!goal.state("prs.json").exists());
    // Without a base, there is nothing to compare.
    split("");
    goal.run(PR).answers(0, "");
    // With anything but a text, nobody can compare it, and that is never a yes.
    let text = fs::read_to_string(goal.state("segments.json")).unwrap();
    for wrong in ["1", "true", "false", "{}", r#"["main"]"#] {
        let text = text.replace(r#""base":"""#, &format!(r#""base":{wrong}"#));
        fs::write(goal.state("segments.json"), text).unwrap();
        goal.run(PR).answers(10, "segments.json");
    }
    // GitHub has changed the base after the merge of the lower one, and that of a merged one does not matter.
    goal.forget_pulls();
    split("pefleet/a-1");
    goal.pull("pefleet/a-1", 1, "MERGED");
    goal.change_pull(1, "baseRefName", json!("other"));
    goal.pull("pefleet/a-2", 2, "OPEN");
    goal.run(PR).answers(0, "");
    // Another one that was merged is no reason.
    split("pefleet/b");
    goal.run(PR).answers(10, "segments.json says pefleet/b");
}

#[test]
fn github_pr_tells_everything_at_once() {
    let goal = Goal::with_stack_of_three();
    goal.segments(&[
        ["one", "pefleet/a-1", "main"],
        ["none", "pefleet/a-0", "main"],
        ["two", "pefleet/a-2", "main"],
    ]);
    let said = goal.run(PR).answers(10, "");
    let expected = "The pull requests are not complete:
- The branch pefleet/a-1 here and its pull request https://github.invalid/pull/1 are at different commits. Push your commits, without force.
- There is no pull request for the branch pefleet/a-0.
- The branch pefleet/a-2 here and its pull request https://github.invalid/pull/2 are at different commits. Push your commits, without force.
- The pull request https://github.invalid/pull/2 goes to pefleet/a-1, but segments.json says main. Change one of them.
";
    assert_eq!(said.out, expected);
}

#[test]
fn github_pr_check_accepts_what_a_person_closed_during_an_errand() {
    let mut goal = Goal::new();
    for (n, at) in [(1, "pefleet/a~1"), (2, "pefleet/a~1"), (3, "pefleet/a")] {
        goal.git(&["branch", &format!("pefleet/a-{n}"), at]);
    }
    goal.segments(&[
        ["one", "pefleet/a-1", "main"],
        ["two", "pefleet/a-2", "pefleet/a-1"],
        ["three", "pefleet/a-3", "pefleet/a-2"],
    ]);
    goal.pull("pefleet/a-1", 1, "OPEN");
    goal.pull("pefleet/a-2", 2, "CLOSED");
    goal.pull("pefleet/a-3", 3, "OPEN");
    goal.change_pull(2, "headRefOid", json!("old"));
    let none = "no pull request for the branch pefleet/a-2";
    goal.run(PR).answers(10, none);

    set(&mut goal, &[ERRAND]);
    goal.run(PR).answers(0, "");
    let states: Vec<Value> = goal
        .prs()
        .iter()
        .map(|pull| pull["state"].clone())
        .collect();
    assert_eq!(states, ["OPEN", "CLOSED", "OPEN"]);
    // Of several closed ones, the first in the list is the newest.
    goal.pull("pefleet/a-2", 4, "CLOSED");
    goal.run(PR).answers(0, "");
    assert_eq!(urls(&goal)[1], url(2));
    // A merged one for the same branch counts more, and an open one even more.
    goal.pull("pefleet/a-2", 5, "MERGED");
    goal.run(PR).answers(0, "");
    assert_eq!(urls(&goal)[1], url(5));
    goal.pull("pefleet/a-2", 6, "OPEN");
    goal.change_pull(6, "baseRefName", json!("pefleet/a-1"));
    goal.change_pull(3, "baseRefName", json!("pefleet/a-2"));
    goal.change_pull(1, "baseRefName", json!("main"));
    goal.run(PR).answers(0, "");
    assert_eq!(urls(&goal)[1], url(6));
    // The other demands are the same as in a step.
    goal.change_pull(1, "headRefOid", json!("old"));
    goal.run(PR).answers(10, "pull/1 are at different commits");
}

#[test]
fn github_pr_check_after_somebody_else_pushed_and_merged() {
    let goal = Goal::new();
    goal.pull("pefleet/a", 1, "OPEN");
    goal.run(PR).answers(0, "");
    let known = goal.tip("pefleet/a");
    // The commit of the other person is not here.
    goal.change_pull(1, "state", json!("MERGED"));
    goal.change_pull(1, "headRefOid", json!("f".repeat(40)));
    for _ in 0..2 {
        goal.run(PR).answers(0, "");
        assert_eq!(goal.prs()[0]["headRefOid"], known);
    }
    // What another pull request had does not count.
    let text = fs::read_to_string(goal.state("prs.json")).unwrap();
    fs::write(goal.state("prs.json"), text.replace("pull/1", "pull/2")).unwrap();
    goal.run(PR).answers(10, "was merged without");
    fs::write(goal.state("prs.json"), text).unwrap();
    empty_commit(&goal);
    goal.run(PR).answers(10, "was merged without");
    // It is here, and contains what the branch has.
    goal.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "theirs",
        "../theirs",
        "pefleet/a",
    ]);
    goal.commit("theirs", "other");
    goal.change_pull(1, "headRefOid", json!(goal.tip("theirs")));
    goal.run(PR).answers(0, "");
    assert_eq!(goal.prs()[0]["headRefOid"], goal.tip("pefleet/a"));
    // An open one has to have the same commits.
    goal.change_pull(1, "state", json!("OPEN"));
    goal.run(PR).answers(10, "different commits");
}

#[test]
fn github_pr_check_leaves_out_the_forks_of_strangers() {
    let goal = Goal::new();
    goal.git(&[
        "remote",
        "add",
        "origin",
        "https://github.invalid/Me/repo.git",
    ]);
    goal.pull("pefleet/a", 2, "OPEN");
    goal.pull("pefleet/a", 1, "OPEN");
    let from = |number, login: Value| {
        goal.change_pull(number, "isCrossRepository", json!(true));
        goal.change_pull(number, "headRepositoryOwner", login);
    };
    from(2, json!({"login": "stranger"}));
    goal.run(PR).answers(0, "");
    assert_eq!(urls(&goal), [url(1)]);
    // A fork of one's own is a remote.
    from(1, json!({"login": "mE"}));
    goal.run(PR).answers(0, "");
    for nobody in [
        json!(null),
        json!({"login": ""}),
        json!({"login": "repo.git"}),
    ] {
        from(1, nobody);
        goal.run(PR).answers(10, "no pull request");
    }
    goal.git(&[
        "remote",
        "add",
        "other",
        "git@github.invalid:Stranger/repo.git",
    ]);
    goal.run(PR).answers(0, "");
    assert_eq!(urls(&goal), [url(2)]);
}

#[test]
fn github_pr_closes_stale_drafts_only_if_asked() {
    let mut goal = Goal::new();
    goal.git(&["branch", "pefleet/a-1", "pefleet/a"]);
    goal.pull("pefleet/a", 1, "OPEN");
    goal.run(PR).answers(0, "");
    let before = fs::read(goal.state("prs.json")).unwrap();
    goal.pull("pefleet/a-1", 2, "OPEN");
    goal.segments(&[["one", "pefleet/a-1", "main"]]);
    let again = |goal: &Goal| {
        fs::write(goal.state("prs.json"), &before).unwrap();
        goal.run(PR).answers(0, "");
        assert_eq!(goal.on_github(2)["state"], "OPEN");
        goal.on_github(1)["state"].clone()
    };
    assert_eq!(again(&goal), "OPEN", "nothing is closed by default");
    for other in ["0", "yes", ""] {
        set(&mut goal, &[(CLOSE_STALE.0, other)]);
        assert_eq!(again(&goal), "OPEN", "{other:?}");
    }
    set(&mut goal, &[CLOSE_STALE]);
    // One that is ready for review is left to a person.
    goal.change_pull(1, "isDraft", json!(false));
    assert_eq!(again(&goal), "OPEN");
    goal.change_pull(1, "isDraft", json!(true));
    fs::write(goal.state("prs.json"), &before).unwrap();
    goal.refused_by_github(PR);
    assert_eq!(fs::read(goal.state("prs.json")).unwrap(), before);
    assert_eq!(again(&goal), "CLOSED");
    let comment = format!(
        "pr close {} --comment Closed because this work was split differently. It is now in {} ",
        url(1),
        url(2)
    );
    assert_eq!(goal.gh_calls(&comment), 1);
    // The draft that the goal has now is in the list too, and stays open.
    goal.run(PR).answers(0, "");
    assert_eq!(goal.on_github(2)["state"], "OPEN");
    assert_eq!(goal.gh_calls("pr close"), 1);
    // It is closed already.
    assert_eq!(again(&goal), "CLOSED");
    assert_eq!(goal.gh_calls("pr close"), 1);
}

/// The next run has to close the rest, so it has to find them in the list.
#[test]
fn github_pr_keeps_its_list_if_it_cannot_close_one() {
    let mut goal = Goal::new();
    goal.git(&["branch", "old", "pefleet/a"]);
    goal.pull("old", 8, "OPEN");
    goal.pull("old", 9, "OPEN");
    goal.write_prs();
    let before = fs::read(goal.state("prs.json")).unwrap();
    goal.pull("pefleet/a", 1, "OPEN");
    let gh = goal.stub("gh");
    let fake = root().join("tests/fake-gh").display().to_string();
    let text = format!(
        "#!/bin/bash\n[ \"$1 $2 $3\" != \"pr close {}\" ] || {{ echo refused >&2; exit 1; }}\nexec {fake:?} \"$@\"\n",
        url(9)
    );
    fs::write(&gh, text).unwrap();
    fs::set_permissions(&gh, Permissions::from_mode(0o755)).unwrap();
    set(
        &mut goal,
        &[CLOSE_STALE, ("PEFLEET_GH", gh.to_str().unwrap())],
    );
    says_later(&goal, "refused");
    assert_eq!(goal.on_github(8)["state"], "CLOSED");
    assert_eq!(fs::read(goal.state("prs.json")).unwrap(), before);
    set(&mut goal, &[CLOSE_STALE]);
    goal.run(PR).answers(0, "");
    assert_eq!(goal.on_github(9)["state"], "CLOSED");
    assert_eq!(urls(&goal), [url(1)]);
}

/// A merge with later commits, and a list that nobody can read. It says nothing about what was here before.
#[test]
fn github_pr_check_after_a_merge_with_a_blank_list() {
    let goal = Goal::new();
    goal.pull("pefleet/a", 1, "MERGED");
    empty_commit(&goal);
    for text in ["\n", "", "no json", "{}"] {
        fs::write(goal.state("prs.json"), text).unwrap();
        goal.run(PR).answers(10, "was merged without");
    }
}

/// If the list cannot be read, nobody knows what to close. Then this one stays, for a person to look at.
#[test]
fn github_pr_closes_nothing_without_its_list() {
    let mut goal = Goal::new();
    goal.pull("pefleet/a", 1, "OPEN");
    set(&mut goal, &[CLOSE_STALE]);
    fs::write(goal.state("prs.json"), "no json").unwrap();
    goal.run(PR).answers(1, "prs.json");
    assert_eq!(fs::read(goal.state("prs.json")).unwrap(), b"no json");
    // An empty one names none.
    for text in ["", "\n", "[]"] {
        fs::write(goal.state("prs.json"), text).unwrap();
        goal.run(PR).answers(0, "");
        assert_eq!(urls(&goal), [url(1)]);
    }
    assert_eq!(goal.gh_calls("pr view"), 0);
}

#[test]
fn github_pr_closes_nothing_without_an_answer() {
    let mut goal = Goal::new();
    goal.git(&["branch", "pefleet/a-1", "pefleet/a"]);
    goal.pull("pefleet/a-1", 9, "OPEN");
    goal.write_prs();
    let before = fs::read(goal.state("prs.json")).unwrap();
    goal.pull("pefleet/a", 1, "OPEN");
    set(&mut goal, &[CLOSE_STALE]);
    let silent = goal.stub("gh-silent");
    fs::write(&silent, "pr view").unwrap();
    let why = "unexpected answer about https://github.invalid/pull/9";
    says_later(&goal, why);
    assert_eq!(goal.gh_calls("pr close"), 0);
    // The old draft stays in the list, so that the next run closes it.
    assert_eq!(fs::read(goal.state("prs.json")).unwrap(), before);
    fs::remove_file(silent).unwrap();
    goal.run(PR).answers(0, "");
    assert_eq!(goal.on_github(9)["state"], "CLOSED");
    assert_eq!(goal.on_github(1)["state"], "OPEN");
    assert_eq!(urls(&goal), [url(1)]);
}

#[test]
fn github_pr_takes_no_silence_for_an_answer() {
    let goal = Goal::new();
    let silent = goal.stub("gh-silent");
    fs::write(&silent, "pr list").unwrap();
    says_later(&goal, "unexpected answer about the branch pefleet/a");
    fs::remove_file(silent).unwrap();
    goal.run(PR)
        .answers(10, "no pull request for the branch pefleet/a");
    fs::write(goal.stub("gh-down"), "").unwrap();
    goal.run(PR)
        .answers(30, "cannot ask GitHub: error connecting");
}

#[test]
fn github_pr_asks_for_no_branch_without_a_name() {
    let mut goal = Goal::new();
    goal.git(&["branch", "other", "main"]);
    goal.pull("other", 9, "CLOSED");
    goal.pull("main", 8, "CLOSED");
    set(&mut goal, &[ERRAND]);
    let segments = goal.state("segments.json");
    for bad in [
        "\n",
        r#"{"segments": []}"#,
        r#"{"segments": {}}"#,
        r#"{"segments": [1]}"#,
        r#"{"segments": [{"base": "main"}]}"#,
        r#"{"segments": [{"branch": "", "base": "main"}]}"#,
        r#"{"segments": [{"branch": "main"}, {"branch": 1}]}"#,
        "{} {}",
        "no json",
    ] {
        fs::write(&segments, bad).unwrap();
        let said = goal.run(PR).answers(10, "");
        let expected = format!(
            "{} has to be a JSON object with a non-empty array \"segments\", and each segment needs a \"branch\".\n",
            segments.display()
        );
        assert_eq!(said.out, expected, "{bad}");
    }
    // An empty file is none.
    fs::write(&segments, "").unwrap();
    set(&mut goal, &[ERRAND, ("PEFLEET_GOAL_BRANCH", "")]);
    goal.run(PR).answers(1, "the goal has no branch");
    assert!(!goal.state("prs.json").exists());
    assert_eq!(goal.gh_calls("pr list"), 0);
}

/// The script went on with most of these.
#[test]
fn github_pr_with_unexpected_answers() {
    let mut goal = Goal::new();
    goal.pull("pefleet/a", 1, "OPEN");
    let pull = goal.on_github(1);
    for (key, value) in [
        ("url", json!(null)),
        ("url", json!("")),
        ("state", json!("ODD")),
        ("isDraft", json!(null)),
        ("headRefOid", json!(null)),
        ("headRefOid", json!("")),
        ("baseRefName", json!("")),
        ("isCrossRepository", json!(null)),
        ("headRepositoryOwner", json!({})),
    ] {
        goal.change_pull(1, key, value);
        says_later(&goal, "unexpected answer about the branch pefleet/a");
        goal.forget_pulls();
        goal.pull("pefleet/a", 1, "OPEN");
        assert_eq!(goal.on_github(1), pull);
    }
    assert!(!goal.state("prs.json").exists());

    goal.git(&["branch", "old", "pefleet/a"]);
    goal.pull("old", 9, "OPEN");
    goal.change_pull(9, "isDraft", json!("yes"));
    goal.write_prs();
    let before = fs::read(goal.state("prs.json")).unwrap();
    set(&mut goal, &[CLOSE_STALE]);
    says_later(&goal, &format!("unexpected answer about {}", url(9)));
    assert_eq!(fs::read(goal.state("prs.json")).unwrap(), before);
}

const NAMED: &str = "https://github.invalid/o/r/pull/12";

/// The goal names the pull request 12 of the remote `o/r`, which is open and has the commits of the branch. The worker has
/// opened another one, 13, from the same branch.
fn with_named_pull_request() -> Goal {
    let mut goal = Goal::new();
    goal.git(&["remote", "add", "origin", "https://github.invalid/o/r.git"]);
    goal.pull("pefleet/a", 12, "OPEN");
    goal.change_pull(12, "url", json!(NAMED));
    goal.pull("pefleet/a", 13, "OPEN");
    goal.change_pull(13, "url", json!("https://github.invalid/o/r/pull/13"));
    set(&mut goal, &[("PEFLEET_GOAL_PULL_REQUEST", NAMED)]);
    goal
}

#[test]
fn github_pr_follows_only_the_pull_request_that_a_person_has_named() {
    let goal = with_named_pull_request();
    // What the worker writes does not count.
    fs::write(
        goal.state("prs.json"),
        json!([{"url": "https://github.invalid/o/r/pull/13", "branch": "pefleet/a"}]).to_string(),
    )
    .unwrap();
    goal.run(PR).answers(0, "");
    assert_eq!(urls(&goal), [json!(NAMED)]);
    assert_eq!(goal.prs()[0]["branch"], "pefleet/a");
    assert_eq!(goal.gh_calls("pr list"), 0);
    // Only a definite answer is for a person.
    let answer = goal.stub("gh-answer");
    let partly = r#"{"data":{"resource":null},"errors":[{"type":"FORBIDDEN"}]}"#;
    fs::write(&answer, partly).unwrap();
    says_later(&goal, &format!("unexpected answer about {NAMED}"));
    fs::remove_file(answer).unwrap();
    fs::write(goal.stub("gh-down"), "").unwrap();
    says_later(&goal, "error connecting to api.github.com");
    fs::remove_file(goal.stub("gh-down")).unwrap();

    empty_commit(&goal);
    goal.run(PR)
        .answers(10, "different commits. Push your commits");
    goal.change_pull(12, "headRefOid", json!(goal.tip("pefleet/a")));
    goal.run(PR).answers(0, "");

    goal.segments(&[["one", "pefleet/a", "main"]]);
    goal.run(PR).answers(10, "must not be split. Remove");
}

#[test]
fn github_pr_stops_at_a_named_pull_request_that_does_not_fit() {
    let mut goal = with_named_pull_request();
    let missing = "https://github.invalid/o/r/pull/99";
    set(&mut goal, &[("PEFLEET_GOAL_PULL_REQUEST", missing)]);
    goal.run(PR).answers(
        20,
        "The pull request https://github.invalid/o/r/pull/99 that the goal names does not exist",
    );
    for odd in ["12", "https://github.invalid/o/r/issues/12"] {
        set(&mut goal, &[("PEFLEET_GOAL_PULL_REQUEST", odd)]);
        goal.run(PR).answers(20, "is no address of a pull request.");
    }
    // GitHub's spelling is the one that the others compare with.
    let typed = format!("{NAMED}/files");
    set(&mut goal, &[("PEFLEET_GOAL_PULL_REQUEST", &typed)]);
    let answer = goal.stub("gh-answer");
    let canonical = json!({"data": {"resource": {"url": NAMED, "state": "OPEN", "isDraft": false,
        "headRefOid": goal.tip("pefleet/a"), "headRefName": "pefleet/a", "baseRefName": "main",
        "isCrossRepository": false, "headRepositoryOwner": {"login": "o"}}}});
    fs::write(&answer, canonical.to_string()).unwrap();
    goal.run(PR).answers(
        20,
        &format!("The pull request {typed} is at {NAMED}. Add the goal again with --pr {NAMED}."),
    );
    fs::remove_file(answer).unwrap();
    set(&mut goal, &[("PEFLEET_GOAL_PULL_REQUEST", NAMED)]);

    goal.change_pull(12, "branch", json!("theirs"));
    goal.run(PR).answers(
        20,
        "is from the branch theirs, but the goal works on pefleet/a.",
    );
    goal.change_pull(12, "branch", json!("pefleet/a"));

    goal.change_pull(12, "baseRefName", json!("develop"));
    goal.run(PR).answers(
        20,
        "goes into develop, but the goal's work is meant for main. Add the goal again with --base origin/develop.",
    );
    goal.change_pull(12, "baseRefName", json!("main"));

    goal.change_pull(12, "isCrossRepository", json!(true));
    goal.change_pull(12, "headRepositoryOwner", json!({"login": "stranger"}));
    goal.run(PR)
        .answers(20, "is not in a repository that is a remote here.");
    goal.change_pull(12, "isCrossRepository", json!(false));
    goal.git(&[
        "remote",
        "set-url",
        "origin",
        "https://github.invalid/o/other.git",
    ]);
    goal.run(PR)
        .answers(20, "is not in a repository that is a remote here.");
    goal.git(&[
        "remote",
        "set-url",
        "origin",
        "https://github.invalid/o/r.git",
    ]);

    goal.change_pull(12, "state", json!("CLOSED"));
    goal.run(PR).answers(20, "that the goal names is closed.");
    let mut during_errand = with_named_pull_request();
    set(
        &mut during_errand,
        &[("PEFLEET_GOAL_PULL_REQUEST", NAMED), ERRAND],
    );
    during_errand.change_pull(12, "state", json!("CLOSED"));
    during_errand.run(PR).answers(0, "");

    goal.change_pull(12, "state", json!("MERGED"));
    goal.run(PR).answers(0, "");
    empty_commit(&goal);
    // What the worker writes does not make it complete.
    let forged = json!([{"url": NAMED, "branch": "pefleet/a", "state": "MERGED", "headRefOid": goal.tip("pefleet/a")}]);
    fs::write(goal.state("prs.json"), forged.to_string()).unwrap();
    goal.run(PR).answers(
        20,
        "was merged without the latest commits of pefleet/a. A goal that names its pull request opens no other one.",
    );
    assert_eq!(goal.gh_calls("pr list"), 0);
}

#[test]
fn github_pr_closes_nothing_for_a_goal_that_names_its_pull_request() {
    let mut goal = with_named_pull_request();
    set(
        &mut goal,
        &[("PEFLEET_GOAL_PULL_REQUEST", NAMED), CLOSE_STALE],
    );
    fs::write(
        goal.state("prs.json"),
        json!([{"url": "https://github.invalid/o/r/pull/13", "branch": "pefleet/a"}]).to_string(),
    )
    .unwrap();
    goal.run(PR).answers(0, "");
    assert_eq!(goal.on_github(13)["state"], "OPEN");
    assert_eq!(goal.gh_calls("pr close"), 0);
}
