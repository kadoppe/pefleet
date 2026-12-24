//! Asking for another review on GitHub, with the real questions of `pefleet card`. What the watcher does in each case is
//! tested in `crates/pefleet-extensions/tests/outside/ask_again.rs`, with a stand-in for them. This keeps the stand-in
//! honest.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::common::{root, write};
use crate::scene::play_on_one_terminal;

/// The cards in a directory
fn cards(dir: &Path) -> Vec<(PathBuf, Value)> {
    let files = fs::read_dir(dir).into_iter().flatten();
    let files = files.map(|file| file.unwrap().path());
    let files = files.filter(|file| file.extension().is_some_and(|end| end == "json"));
    let read = |file: &Path| serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap();
    files.map(|file| (file.clone(), read(&file))).collect()
}

#[test]
fn a_yes_asks_the_reviewer_again_after_a_push() {
    asks_alice(false);
}

/// The question was a 20 already, and pefleet does not pass on a second one before a 0.
#[test]
fn the_person_hears_that_github_refuses() {
    asks_alice(true);
}

fn asks_alice(refused: bool) {
    play_on_one_terminal(|s| {
        s.repository();
        s.set("PEFLEET_WATCH_SECS", "0");
        let gh = root().join("tests/fake-gh");
        s.set("PEFLEET_GH", gh.to_str().unwrap());
        s.steps(&json!([
            {"name": "pr", "prompt": "P", "push": true, "checks": ["github/pr"]},
            {"name": "await-review", "type": "gate", "watch": ["github/ask-again"], "watch_checks": ["github/pr"]}
        ]));
        s.run("add a A --steps-file steps.json");
        s.behave("a", "commit:one.txt");
        s.run("tick");
        s.pull("pefleet/a", 1, "OPEN");
        s.run("tick");
        assert_eq!(s.status("a"), "gate", "{}", s.log());

        let users = json!([{"id": "U_alice", "login": "alice"}]);
        write(&s.stage.stub.join("gh-users.json"), &users.to_string());
        let review = json!({
            "state": "APPROVED", "submittedAt": "2026-01-01T00:00:00Z", "authorCanPushToRepository": true,
            "author": {"__typename": "User", "login": "alice", "id": "U_alice"},
            "commit": {"oid": s.tip("pefleet/a")},
        });
        s.change_pull(1, "behind", json!({"reviews": {"nodes": [review]}}));
        let worktree = s.worktree("a");
        let commit = "commit -q --allow-empty -m";
        fs::write(worktree.join("two.txt"), "2").unwrap();
        s.git(&format!("-C {} add two.txt", worktree.display()));
        s.git(&format!("-C {} {commit} More", worktree.display()));
        s.change_pull(1, "headRefOid", json!(s.tip("pefleet/a")));
        s.run("tick");
        s.run("tick");

        let dir = s.stage.dir.join("state/cards");
        let open = cards(&dir);
        assert_eq!(open.len(), 1, "{}", s.log());
        let (file, mut card) = open.into_iter().next().unwrap();
        let inbox = s.run("inbox");
        assert!(inbox.contains("Ask alice again to review #1?"), "{inbox}");
        // So the person answers with y or n.
        assert!(card["options"].as_array().is_none_or(Vec::is_empty));
        let calls = || fs::read_to_string(s.stage.stub.join("gh-calls.log")).unwrap();
        assert!(!calls().contains("mutation"));

        if refused {
            write(&s.stage.stub.join("gh-again"), "U_alice");
        }
        card["answers"] = json!([{"answer": "yes", "text": "", "at": 5, "via": "inbox"}]);
        write(&file, &card.to_string());
        s.run("tick");
        s.run("tick");
        let asked = calls().matches("query=mutation again(").count();
        assert_eq!(asked, 1, "{}", s.log());
        assert!(cards(&dir).is_empty());
        let closed = cards(&dir.join("closed"));
        let report = if refused {
            "GitHub did not let me ask alice."
        } else {
            "Asked alice for another review of #1."
        };
        assert!(closed[0].1.to_string().contains(report), "{closed:?}");
        assert_eq!(s.status("a"), "gate");
        let told = "WATCH a: github/ask-again: GitHub did not let me ask alice again on #1.";
        assert_eq!(s.log().contains(told), refused, "{}", s.log());
    });
}

#[test]
fn merge_stack_requires_a_separate_choice_and_reports_the_merge_at_the_gate() {
    play_on_one_terminal(|s| {
        s.repository();
        s.git("remote add origin https://github.invalid/o/r");
        s.set("PEFLEET_WATCH_SECS", "0");
        s.set("PEFLEET_GH", root().join("tests/fake-gh").to_str().unwrap());
        s.set("PEFLEET_GITHUB_MERGE_REVIEWERS", "U_alice");
        s.steps(&json!([
            {"name":"pr","prompt":"P","checks":["github/pr"],"push":true},
            {"name":"review","type":"gate","watch":["github/merge-stack"]}
        ]));
        s.run("add a A --steps-file steps.json");
        s.behave("a", "commit:one.txt");
        s.run("tick");
        s.pull("pefleet/a", 12, "OPEN");
        s.change_pull(12, "isDraft", json!(false));
        s.change_pull(12, "url", json!("https://github.invalid/o/r/pull/12"));
        s.run("tick");
        s.run("tick");
        let dir = s.stage.dir.join("state/cards");
        let mut open = cards(&dir);
        assert_eq!(open.len(), 1, "{}", s.log());
        let (file, mut card) = open.pop().unwrap();
        let head = s.tip("pefleet/a");
        assert!(card.to_string().contains(&format!("12@{head}")), "{card}");
        let calls = || fs::read_to_string(s.stage.stub.join("gh-calls.log")).unwrap();
        assert!(!calls().contains("mutation"));
        card["answers"] =
            json!([{"answer":"option","option":2,"text":card["options"][1],"at":5,"via":"inbox"}]);
        write(&file, &card.to_string());
        for _ in 0..4 {
            s.run("tick");
        }
        assert_eq!(
            calls().matches("query=mutation merge(").count(),
            1,
            "{}",
            s.log()
        );
        assert!(calls().contains(&format!("head={head}")));
        assert!(cards(&dir).is_empty(), "{}", s.log());
        assert!(s.log().contains("1/1 merged"), "{}", s.log());
        assert_eq!(s.status("a"), "gate");
    });
}
