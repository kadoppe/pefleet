//! `github/screenshots`

use std::fs;

use serde_json::json;

use crate::scene::Goal;

const SCREENSHOTS: &str = "github/screenshots";
const PATHS: &str = "PEFLEET_SCREENSHOT_PATHS";
const IGNORE: &str = "PEFLEET_SCREENSHOT_IGNORE";
const PICTURE: &str = "text\n![x](https://github.com/user-attachments/assets/1)\n";

/// The goal with the pull request 1, whose files below `ui/` need a picture
fn with_pull_request() -> Goal {
    let mut goal = Goal::new();
    goal.pull("pefleet/a", 1, "OPEN");
    goal.write_prs();
    goal.set = vec![(PATHS, "^ui/".into())];
    goal
}

#[test]
fn github_screenshots_check() {
    let mut goal = with_pull_request();
    goal.change_pull(1, "body", json!("text"));
    let said = goal.run(SCREENSHOTS).answers(10, "");
    let expected = "These files change what people see, but no pull request of this goal has a screenshot in its description:
ui/two.txt
Take screenshots of the running application and upload them into the description.
";
    assert_eq!(said.out, expected);

    goal.set.push((IGNORE, "two".into()));
    goal.run(SCREENSHOTS).answers(0, "");
    goal.set = vec![(PATHS, "^UI/".into())];
    goal.run(SCREENSHOTS).answers(0, "");
    let calls = goal.gh_calls("");
    goal.set = vec![];
    goal.run(SCREENSHOTS).answers(0, "");
    assert_eq!(goal.gh_calls(""), calls);

    goal.set = vec![(PATHS, "^ui/".into())];
    goal.change_pull(1, "body", json!(PICTURE));
    assert_eq!(goal.run(SCREENSHOTS).answers(0, "").out, "");
    // One from elsewhere is not uploaded.
    let elsewhere = PICTURE.replace("github.com", "githubXcom");
    goal.change_pull(1, "body", json!(elsewhere));
    goal.run(SCREENSHOTS).answers(10, "ui/two.txt");
}

/// One picture is enough for the goal.
#[test]
fn github_screenshots_in_a_stack() {
    let mut goal = Goal::with_stack_of_three();
    goal.set = vec![(PATHS, "^ui/".into())];
    goal.change_pull(2, "body", json!(PICTURE));
    goal.run(SCREENSHOTS).answers(0, "");
    assert_eq!(goal.gh_calls("pull/3"), 0);
}

#[test]
fn github_screenshots_names_at_most_ten_files() {
    let goal = with_pull_request();
    for n in 10..25 {
        goal.commit("a", &format!("ui/{n}"));
    }
    let said = goal.run(SCREENSHOTS).answers(10, "\nui/10\n");
    said.has("\nui/19\nTake").lacks("ui/20");
}

#[test]
fn github_screenshots_compares_names_as_grep_does() {
    let mut goal = with_pull_request();
    goal.commit("a", "ui/é.txt");
    let locale = ("LC_ALL", "C.UTF-8".to_string());
    // One character, and not two bytes
    goal.set = vec![(PATHS, r"^ui/.\.txt$".into()), locale.clone()];
    let said = goal.run(SCREENSHOTS).answers(10, "\nui/é.txt\n");
    said.lacks("two.txt");
    // The same letter again
    goal.commit("a", "ui/oo");
    goal.set = vec![(PATHS, r"/(.)\1$".into()), locale.clone()];
    goal.run(SCREENSHOTS).answers(10, "\nui/oo\nTake");
    goal.set = vec![
        (PATHS, "^ui/".into()),
        (IGNORE, r"/(.)\1$|\.txt$".into()),
        locale,
    ];
    goal.run(SCREENSHOTS).answers(0, "");
}

/// Only what the goal has committed on its branch counts, since that has parted from where it started.
#[test]
fn github_screenshots_looks_at_the_branch() {
    let mut goal = with_pull_request();
    goal.anew();
    goal.run(SCREENSHOTS).answers(0, "");
    goal.commit("repo", "ui/of-main");
    goal.set.push(("PEFLEET_GOAL_BASE", goal.tip("main")));
    goal.run(SCREENSHOTS).answers(0, "");
    goal.set.pop();
    fs::create_dir_all(goal.worktree().join("ui")).unwrap();
    fs::write(goal.worktree().join("ui/new"), "new").unwrap();
    goal.run(SCREENSHOTS).answers(0, "");
    goal.commit("a", "ui/new");
    goal.git_in("a", &["checkout", "-q", "--detach", "main"]);
    goal.run(SCREENSHOTS).answers(10, "\nui/new\n");
}

/// What a merge of the branch that the goal is meant for brings is not a change of the goal, as on the page of its pull
/// request. Its own changes still are.
#[test]
fn github_screenshots_leaves_out_a_merge_of_the_target() {
    let goal = with_pull_request();
    goal.anew();
    goal.commit("repo", "ui/of-main");
    goal.git_in("a", &["merge", "-q", "--no-edit", "main"]);
    goal.commit("a", "docs.txt");
    goal.run(SCREENSHOTS).answers(0, "");

    // The local one is old, and the one of origin has what the worker has merged.
    goal.git(&["checkout", "-q", "-b", "elsewhere"]);
    goal.commit("repo", "ui/merged-elsewhere");
    goal.git(&["checkout", "-q", "main"]);
    goal.git(&["update-ref", "refs/remotes/origin/main", "elsewhere"]);
    goal.git_in("a", &["merge", "-q", "--no-edit", "origin/main"]);
    goal.run(SCREENSHOTS).answers(0, "");

    goal.commit("a", "ui/own");
    let said = goal.run(SCREENSHOTS).answers(10, "\nui/own\nTake");
    said.lacks("of-main").lacks("elsewhere");
}

/// The local branch has a commit that nobody has pushed, and that of origin has those of other pull requests. Both are
/// merged, and the one that leaves the fewest commits counts.
#[test]
fn github_screenshots_when_the_local_target_has_parted() {
    let goal = with_pull_request();
    goal.anew();
    goal.git(&["checkout", "-q", "-b", "elsewhere"]);
    goal.commit("repo", "ui/other-pr");
    goal.commit("repo", "ui/another-pr");
    goal.git(&["checkout", "-q", "main"]);
    goal.git(&["update-ref", "refs/remotes/origin/main", "elsewhere"]);
    goal.commit("repo", "not-pushed");
    goal.git_in("a", &["merge", "-q", "--no-edit", "main"]);
    goal.git_in("a", &["merge", "-q", "--no-edit", "origin/main"]);
    goal.commit("a", "docs.txt");
    goal.run(SCREENSHOTS).answers(0, "");
}

/// A goal on top of another one has not left the target where it started, so all of its branch since then counts.
#[test]
fn github_screenshots_of_a_goal_on_top_of_another() {
    let mut goal = with_pull_request();
    goal.git(&["checkout", "-q", "-b", "below"]);
    goal.commit("repo", "ui/below");
    goal.git(&["checkout", "-q", "main"]);
    goal.git_in("a", &["reset", "-q", "--hard", "below"]);
    goal.commit("a", "ui/own");
    goal.set.push(("PEFLEET_GOAL_BASE", goal.tip("below")));
    let said = goal.run(SCREENSHOTS).answers(10, "\nui/own\nTake");
    said.lacks("below");
}

#[test]
fn github_screenshots_that_cannot_look() {
    let mut goal = with_pull_request();
    for setting in [PATHS, IGNORE] {
        // The other one fits nothing, or lets nothing through.
        goal.set = vec![(PATHS, "none".into()), (setting, "(".into())];
        goal.run(SCREENSHOTS).answers(1, "");
    }
    goal.set = vec![(PATHS, "^ui/".into()), ("PEFLEET_GOAL_BASE", "".into())];
    goal.run(SCREENSHOTS)
        .answers(1, "the goal has no base commit");
    goal.set = vec![(PATHS, "^ui/".into()), ("PEFLEET_GOAL_BASE", "none".into())];
    goal.run(SCREENSHOTS).answers(1, "");

    goal.set = vec![(PATHS, "^ui/".into())];
    let prs = goal.state("prs.json");
    for bad in ["\n", "{}", "no json", "[] []", r#"[{"url": 1}]"#, "[1]"] {
        fs::write(&prs, bad).unwrap();
        let said = goal.run(SCREENSHOTS);
        said.answers(1, "is not what github/pr writes");
    }
    fs::remove_file(&prs).unwrap();
    goal.run(SCREENSHOTS).answers(1, "(run github/pr first)");
    assert_eq!(goal.gh_calls(""), 0);
    // Without anything that could need a picture, nothing of this matters.
    goal.set = vec![("PEFLEET_GOAL_BASE", "".into())];
    goal.run(SCREENSHOTS).answers(0, "");
}

#[test]
fn github_screenshots_without_an_answer() {
    let goal = with_pull_request();
    // An empty description is an answer.
    goal.run(SCREENSHOTS).answers(10, "ui/two.txt");
    goal.refused_by_github(SCREENSHOTS);
    let silent = goal.stub("gh-silent");
    fs::write(&silent, "pr view").unwrap();
    let said = goal.run(SCREENSHOTS).answers(30, "");
    let why = "unexpected answer about https://github.invalid/pull/1";
    assert_eq!(said.out, format!("cannot ask GitHub: {why}\n"));
    fs::remove_file(&silent).unwrap();
    fs::write(goal.stub("gh-down"), "").unwrap();
    goal.run(SCREENSHOTS).answers(30, "error connecting");
}

/// A picture in a pull request that the goal does not name does not count.
#[test]
fn github_screenshots_looks_only_at_the_named_pull_request() {
    let mut goal = Goal::with_stack_of_three();
    goal.change_pull(2, "body", json!(PICTURE));
    let named = "https://github.invalid/pull/1";
    goal.set = vec![
        (PATHS, "^ui/".into()),
        ("PEFLEET_GOAL_PULL_REQUEST", named.into()),
    ];
    goal.run(SCREENSHOTS).answers(10, "ui/two.txt");
    assert_eq!(goal.gh_calls("pull/2"), 0);
    goal.change_pull(1, "body", json!(PICTURE));
    goal.run(SCREENSHOTS).answers(0, "");
}
