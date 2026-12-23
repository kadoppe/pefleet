//! `github/conflicts`

use std::fs;

use serde_json::json;

use crate::scene::Goal;

const CONFLICTS: &str = "github/conflicts";

#[test]
fn github_conflicts_without_pull_requests() {
    let goal = Goal::new();
    let prs = goal.state("prs.json");
    goal.run(CONFLICTS).answers(0, "");
    fs::write(&prs, "[]\n").unwrap();
    goal.run(CONFLICTS).answers(0, "");
    for bad in [
        "",
        "{}",
        r#"[{"url": 1}]"#,
        "no json",
        "[] []",
        r#"[{"url": "u", "branch": "b", "state": null}]"#,
        r#"[["https://github.invalid/pull/1", "b", "MERGED"]]"#,
    ] {
        fs::write(&prs, format!("{bad}\n")).unwrap();
        let said = goal
            .run(CONFLICTS)
            .answers(1, "is not what github/pr writes");
        assert!(said.err.contains(prs.to_str().unwrap()), "{}", said.err);
    }
    assert_eq!(goal.gh_calls(""), 0);
}

#[test]
fn github_conflicts_watcher() {
    let goal = Goal::new();
    goal.pull("pefleet/a", 7, "OPEN");
    goal.write_prs();
    let said = goal.run(CONFLICTS).answers(0, "");
    assert_eq!(said.out, "");

    goal.change_pull(7, "mergeable", json!("CONFLICTING"));
    let said = goal.run(CONFLICTS);
    let said = said.answers(10, "https://github.invalid/pull/7 conflicts");
    let key = format!("conflict:7@{}+bbbbbbbbbbbb", &goal.tip("pefleet/a")[..12]);
    assert_eq!(said.key(), key);
    said.has("- pefleet/a, merge main into it (https://github.invalid/pull/7)");
    said.lacks("Merge pefleet/a into");
    assert_eq!(goal.run(CONFLICTS).key(), key);

    // A new commit on either side makes it another errand. The baseRefOid can be older than the base.
    goal.change_pull(7, "baseRefOid", json!("old"));
    goal.change_pull(7, "baseTip", json!("c".repeat(40)));
    let key = key.replace("bbbbbbbbbbbb", "cccccccccccc");
    assert_eq!(goal.run(CONFLICTS).key(), key);
    goal.change_pull(7, "headRefOid", json!("d".repeat(40)));
    let said = goal.run(CONFLICTS);
    assert_eq!(said.key(), "conflict:7@dddddddddddd+cccccccccccc");
}

#[test]
fn github_conflicts_waits_for_the_answer() {
    let goal = Goal::with_stack_of_three();
    goal.change_pull(2, "mergeable", json!(["UNKNOWN", "UNKNOWN", "CONFLICTING"]));
    goal.run(CONFLICTS).answers(10, "pull/2 conflicts");
    goal.change_pull(1, "mergeable", json!("UNKNOWN"));
    fs::remove_file(goal.stub("gh-calls.log")).unwrap();
    let said = goal.run(CONFLICTS).answers(30, "");
    let expected =
        "GitHub is still computing whether https://github.invalid/pull/1 can be merged\n";
    assert_eq!(said.out, expected);
    // Three times, and each time about all of them
    assert_eq!(goal.gh_calls("api graphql"), 9);
    goal.change_pull(1, "state", json!("MERGED"));
    goal.run(CONFLICTS).answers(20, "#2 still targets");
    goal.change_pull(2, "baseRefName", json!("main"));
    goal.run(CONFLICTS).answers(10, "");
}

/// Workers read this, and the key stands in queues. So it has to stay the same, also over an update.
#[test]
fn github_conflicts_in_a_stack() {
    let goal = Goal::with_stack_of_three();
    goal.change_pull(3, "mergeable", json!("CONFLICTING"));
    goal.change_pull(1, "mergeable", json!("CONFLICTING"));
    let said = goal.run(CONFLICTS).answers(10, "");
    let expected = "\
conflict:1@111111111111+bbbbbbbbbbbb,3@333333333333+bbbbbbbbbbbb
https://github.invalid/pull/1 conflicts with its base.
https://github.invalid/pull/3 conflicts with its base.

1. Fetch. If somebody else pushed to one of the branches below, bring your local branch up to date first.
2. Go through the branches below in this order, and merge into each the base named after it. If the base is in the list too, use your local branch with the merges you just made. Otherwise use the version from the remote. Never rebase, and never force a push.
3. Keep the changes of the base, and fit the work of this goal to them. If a conflict needs a decision about how the software should behave, abort the merge, push nothing, and ask for a human decision.
4. Merge pefleet/a-3 into pefleet/a too. Both must have the same files afterwards. Check it with: git diff pefleet/a pefleet/a-3 --
5. Run the checks that the repository asks for before a commit.
6. Only then push the branches listed below, and nothing else.

Leave merged branches alone. Do not reopen a closed pull request, and do not open another one for it.

Branches:
- pefleet/a-1, merge main into it (https://github.invalid/pull/1)
- pefleet/a-2, merge pefleet/a-1 into it (https://github.invalid/pull/2)
- pefleet/a-3, merge pefleet/a-2 into it (https://github.invalid/pull/3)
";
    assert_eq!(said.out, expected);

    // The bottom one was merged since github/pr ran, and its branch deleted
    goal.change_pull(1, "state", json!("MERGED"));
    goal.change_pull(2, "baseRefName", json!("main"));
    let said = goal.run(CONFLICTS);
    let said = said.answers(10, "- pefleet/a-2, merge main into it");
    said.lacks("pefleet/a-1");
    assert!(said.key().starts_with("conflict:3@"), "{}", said.key());
    // It is not asked about once prs.json knows
    goal.write_prs();
    fs::remove_file(goal.stub("gh-calls.log")).unwrap();
    goal.run(CONFLICTS).answers(10, "");
    assert_eq!(goal.gh_calls("pull/1"), 0);
    assert_eq!(goal.gh_calls("pull/2"), 1);
}

#[test]
fn github_conflicts_after_a_merge_into_the_branch_below() {
    let mut goal = Goal::new();
    goal.git(&["branch", "pefleet/a-1", "pefleet/a~1"]);
    goal.git(&["branch", "pefleet/a-2", "pefleet/a"]);
    goal.segments(&[
        ["one", "pefleet/a-1", "main"],
        ["two", "pefleet/a-2", "pefleet/a-1"],
    ]);
    goal.pull("pefleet/a-1", 1, "OPEN");
    goal.pull("pefleet/a-2", 2, "MERGED");
    goal.change_pull(2, "baseRefName", json!("pefleet/a-1"));
    goal.write_prs();
    goal.change_pull(1, "mergeable", json!("CONFLICTING"));
    let said = goal.run(CONFLICTS);
    let said = said.answers(10, "Merge pefleet/a-1 into pefleet/a too");
    let segments = goal.state("segments.json").display().to_string();
    said.lacks("pefleet/a-2").has(&format!(
        "another one for it. If a pull request was merged into a branch below it, its branch is no longer part of the stack: take its segment out of {segments}, and base what was built on it, there and on GitHub, on the branch it was merged into.\n"
    ));

    // What the request asks for passes the checks
    goal.git(&["branch", "-f", "pefleet/a-1", "pefleet/a-2"]);
    goal.git(&["worktree", "add", "-q", "../fix", "pefleet/a-1"]);
    goal.commit("fix", "fix");
    goal.git_in("a", &["merge", "-q", "pefleet/a-1"]);
    goal.segments(&[["one", "pefleet/a-1", "main"]]);
    goal.change_pull(1, "headRefOid", json!(goal.tip("pefleet/a-1")));
    goal.set = vec![("PEFLEET_ERRAND_KEY", "x".into())];
    goal.run("split/check").answers(0, "");
    goal.run("github/pr").answers(0, "");
    let prs = fs::read(goal.state("prs.json")).unwrap();
    let prs: Vec<serde_json::Value> = serde_json::from_slice(&prs).unwrap();
    assert_eq!(prs.len(), 1);
}

#[test]
fn github_conflicts_in_too_many_pull_requests() {
    let goal = Goal::new();
    for number in 10..70 {
        goal.pull("pefleet/a", number, "OPEN");
    }
    goal.write_prs();
    goal.change_pull(10, "mergeable", json!("CONFLICTING"));
    let said = goal.run(CONFLICTS).answers(20, "");
    let expected =
        "Pull requests conflict with their base, but there are too many for one request\n";
    assert_eq!(said.out, expected);
}

#[test]
fn github_conflicts_and_closed_pull_requests() {
    let goal = Goal::with_stack_of_three();
    goal.change_pull(1, "mergeable", json!("CONFLICTING"));
    goal.change_pull(1, "state", json!("CLOSED"));
    goal.run(CONFLICTS).answers(0, "");
    goal.change_pull(3, "mergeable", json!("CONFLICTING"));
    let said = goal.run(CONFLICTS).answers(10, "- pefleet/a-2, merge");
    said.lacks("\n- pefleet/a-1");
    goal.change_pull(1, "state", json!("OPEN"));
    goal.change_pull(1, "mergeable", json!("MERGEABLE"));
    goal.change_pull(2, "state", json!("CLOSED"));
    let said = goal.run(CONFLICTS);
    let closed = "- pefleet/a-2, merge pefleet/a-1 into it (https://github.invalid/pull/2, closed)";
    said.answers(10, closed).has("Do not reopen");
}

#[test]
fn github_conflicts_with_unexpected_answers() {
    let goal = Goal::new();
    goal.pull("pefleet/a", 1, "OPEN");
    goal.write_prs();
    // Each is good but for one thing.
    let answer = |change: fn(&mut serde_json::Value)| {
        let mut pull = json!({
            "number": 1, "state": "OPEN", "mergeable": "CONFLICTING", "headRefOid": "h", "baseRefName": "main",
            "baseRef": {"target": {"oid": "b"}},
        });
        change(&mut pull);
        json!({"data": {"resource": pull}}).to_string()
    };
    let nonsense = [
        answer(|pull| pull["mergeable"] = json!("ODD")),
        answer(|pull| pull["mergeable"] = json!(null)),
        answer(|pull| pull["baseRef"] = json!(null)),
        answer(|pull| pull["baseRef"]["target"]["oid"] = json!("")),
        answer(|pull| pull["headRefOid"] = json!("")),
        answer(|pull| pull["baseRefName"] = json!(null)),
        answer(|pull| pull["number"] = json!("1")),
        answer(|pull| pull["baseRef"] = json!([{"oid": "b"}])),
        answer(|pull| pull["baseRef"]["target"] = json!(["b"])),
        answer(|_| ())
            .replace(r#""data":{"#, r#""data":[{"#)
            .replace("}}}}", "}}}]}"),
        answer(|pull| {
            pull.as_object_mut().unwrap().remove("state");
        }),
    ];
    goal.nonsense(CONFLICTS, &nonsense);
    fs::write(goal.stub("gh-answer"), answer(|_| ())).unwrap();
    let said = goal.run(CONFLICTS).answers(10, "");
    assert_eq!(said.key(), "conflict:1@h+b");
}

/// A wrong number of seconds was never a reason to give no answer.
#[test]
fn github_conflicts_goes_on_if_it_cannot_wait() {
    let mut goal = Goal::new();
    goal.pull("pefleet/a", 1, "OPEN");
    goal.write_prs();
    goal.change_pull(1, "mergeable", json!(["UNKNOWN", "CONFLICTING"]));
    goal.set = vec![("PEFLEET_GITHUB_RETRY_SECS", "soon".into())];
    assert_eq!(goal.run(CONFLICTS).code, Some(10));
}

/// What a worker has added to `prs.json` is not followed for a goal whose pull request a person has named.
#[test]
fn github_conflicts_follows_only_the_named_pull_request() {
    let mut goal = Goal::with_stack_of_three();
    goal.change_pull(2, "mergeable", json!("CONFLICTING"));
    goal.run(CONFLICTS).answers(10, "pull/2 conflicts");
    goal.set = vec![(
        "PEFLEET_GOAL_PULL_REQUEST",
        "https://github.invalid/pull/1".into(),
    )];
    goal.run(CONFLICTS).answers(0, "");
}
