//! Extensions that cannot run, and those that come with pefleet, each run by hand

use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;

use serde_json::{Value, json};

use crate::scene::play_on_one_terminal;

#[test]
fn a_check_that_is_not_executable_is_refused_and_parks_a_goal_that_is_there() {
    play_on_one_terminal(|s| {
        s.repository();
        s.extension("mine", "exit 0");
        let file = s.home().join("extensions/mine");
        let mode = |mode| fs::set_permissions(&file, Permissions::from_mode(mode)).unwrap();
        s.steps(&json!([{"name": "one", "prompt": "x", "checks": ["mine"]}]));
        s.run("add a A --steps-file steps.json");
        mode(0o644);

        let repair = format!("Repair: chmod +x {}", file.display());
        let refusal = |id: &str| format!("{id}: not executable: mine. {repair}");
        for (line, id) in [
            ("add b B --steps-file steps.json", "b"),
            ("check", "a"),
            (
                "adopt c C --steps-file steps.json --branch other --at one",
                "c",
            ),
        ] {
            s.git("branch -f other");
            let said = s.refused(line);
            assert!(said.contains(&refusal(id)), "{line}: {said}");
        }

        // The rounds go on, and a person hears how to repair it.
        s.behave("a", "commit:one.txt");
        s.run("tick");
        assert_eq!(s.status("a"), "running");
        s.run("tick");
        let reason = s.goal("a")["park_reason"].to_string();
        let start = "cannot use the check mine: it is broken (exit code 126) [extensions/mine]: ";
        assert!(reason.contains(start), "{reason}");
        assert!(reason.contains(&repair), "{reason}");
        mode(0o755);
        s.run("accept a");
        assert_eq!(s.status("a"), "done");
    });
}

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
