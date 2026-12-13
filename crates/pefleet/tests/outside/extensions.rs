//! The extensions that come with pefleet, each run by hand

use std::fs;

use serde_json::Value;

use crate::scene::play_on_one_terminal;

#[test]
fn github_pr_wants_a_pull_request_with_the_latest_commits() {
    play_on_one_terminal(|s| {
        s.repository();
        s.run("add a A");
        s.behave("a", "commit:one.txt");
        s.run("tick");
        s.answers("github/pr", 10, "no pull request for the branch pefleet/a");
        s.pull("pefleet/a", 1, "CLOSED");
        s.answers("github/pr", 10, "no pull request");
        s.pull("pefleet/a", 2, "OPEN");
        s.answers("github/pr", 0, "");
        let prs = fs::read_to_string(s.goal_dir("a").join("prs.json")).unwrap();
        let prs: Vec<Value> = serde_json::from_str(&prs).unwrap();
        let urls: Vec<_> = prs.iter().map(|pr| &pr["url"]).collect();
        assert_eq!(urls, ["https://github.invalid/pull/2"]);

        s.git("-C ../repo.worktrees/a commit -q --allow-empty -m more");
        s.answers("github/pr", 10, "different commits");
        s.github_is_down();
        s.answers("github/pr", 30, "error connecting");
    });
}
