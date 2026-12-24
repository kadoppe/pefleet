//! `github/mergeable` and `github/merge`: may a pull request of the goal be merged, and merging exactly what a person has
//! allowed. The follower decides first which pull request is next, so these tests use its form of the answers too.

use std::fs;
use std::os::unix::fs::PermissionsExt;

use serde_json::{Value, json};

use crate::scene::{Goal, Said};

const MERGEABLE: &str = "github/mergeable";
const MERGE: &str = "github/merge";

fn url(number: u32) -> String {
    format!("https://github.invalid/o/r/pull/{number}")
}

/// Pull request `number` for the branch, in a repository that is a remote here. `moves`: what the follower sees otherwise
fn follow_pull(goal: &Goal, branch: &str, number: u32, moves: Value) {
    goal.pull(branch, number, "OPEN");
    goal.change_pull(number, "url", json!(url(number)));
    goal.change_pull(number, "moves", moves);
}

/// The goal, as `pefleet extension run` gives it to these two
struct Merging {
    goal: Goal,
    /// The commit of the branch of the goal, which is that of its pull request too
    head: String,
}

impl Merging {
    /// The goal a with the pull request 12, which can be merged
    fn new() -> Self {
        let goal = Goal::new();
        goal.git(&["remote", "add", "origin", "https://github.invalid/O/r.git"]);
        follow_pull(&goal, "pefleet/a", 12, json!({}));
        goal.write_prs();
        Merging::of(goal)
    }

    /// Three pull requests of the goal a, 11 to 13, each on top of the one before, on branches with the same files
    fn stack() -> Self {
        let goal = Goal::new();
        goal.git(&["remote", "add", "origin", "https://github.invalid/o/r"]);
        for n in 1..=3 {
            let branch = format!("pefleet/a-{n}");
            goal.git(&["branch", &branch, "pefleet/a"]);
            follow_pull(&goal, &branch, 10 + n, json!({}));
        }
        goal.change_pull(12, "baseRefName", json!("pefleet/a-1"));
        goal.change_pull(13, "baseRefName", json!("pefleet/a-2"));
        goal.segments(&[
            ["one", "pefleet/a-1", "main"],
            ["two", "pefleet/a-2", "pefleet/a-1"],
            ["three", "pefleet/a-3", "pefleet/a-2"],
        ]);
        goal.write_prs();
        Merging::of(goal)
    }

    fn of(mut goal: Goal) -> Self {
        let repo = goal.repo().display().to_string();
        goal.set.push(("PEFLEET_GOAL_REPO", repo));
        goal.set.push(("PEFLEET_STEP", "await-review".into()));
        let head = goal.tip("pefleet/a");
        Merging { goal, head }
    }

    /// Run one of them with these settings. Nothing that GitHub has from strangers comes through.
    #[track_caller]
    fn run(&mut self, extension: &str, set: &[(&'static str, &str)], args: &[&str]) -> Said {
        let before = self.goal.set.len();
        let set = set.iter().map(|(name, value)| (*name, value.to_string()));
        self.goal.set.extend(set);
        let said = self.goal.run_with_args(extension, args, b"");
        self.goal.set.truncate(before);
        let all = format!("{}{}", said.out, said.err);
        assert!(!all.contains("EVIL"), "{all}");
        said
    }

    #[track_caller]
    fn mergeable(&mut self) -> Said {
        self.run(MERGEABLE, &[], &[])
    }

    #[track_caller]
    fn merge(&mut self, allowed: &str) -> Said {
        self.run(MERGE, &[("PEFLEET_MERGE_ALLOWED", allowed)], &[])
    }

    /// The permission for the pull request 12 at the commit of the goal
    fn allowed(&self) -> String {
        format!("12@{}", self.head)
    }

    /// Pull request 12 in another state, and what is said then. `ready`: what is different from one that alice has
    /// approved and that can be merged by squash, in the form of the API
    #[track_caller]
    fn ready(&mut self, ready: Value, code: i32, text: &str) -> Said {
        self.goal.change_pull(12, "ready", ready);
        self.mergeable().answers(code, text)
    }

    /// How many merges were asked for
    fn mutations(&self) -> usize {
        self.goal.gh_calls("query=mutation ")
    }

    /// What the stand-in for GitHub does with the next merge, or with all
    fn stub(&self, name: &str, text: &str) {
        fs::write(self.goal.stub(name), format!("{text}\n")).unwrap();
    }

    fn unstub(&self, name: &str) {
        fs::remove_file(self.goal.stub(name)).unwrap();
    }

    /// The same stack as `stack`, which GitHub treats as one: only the asynchronous merge takes them.
    fn github_stack() -> Self {
        let m = Merging::stack();
        for n in 11..=13 {
            m.goal
                .change_pull(n, "stack", json!({"__typename": "Stack"}));
        }
        m
    }

    /// How many merges in the background were asked for
    fn backgrounds(&self) -> usize {
        self.goal.gh_calls("--method PUT")
    }
}

fn reviews(reviews: &[Value]) -> Value {
    json!({"latestOpinionatedReviews": {"totalCount": reviews.len(), "nodes": reviews}})
}

/// An opinion of a reviewer: `kind` is User, Bot or another kind of account
fn opinion(login: &str, kind: &str, state: &str, day: u32, commit: &str) -> Value {
    json!({"state": state, "submittedAt": format!("2026-01-0{day}T00:00:00Z"), "author": {"__typename": kind, "login": login},
        "commit": {"oid": commit}})
}

fn asks(total: u32, nodes: Value) -> Value {
    json!({"reviewRequests": {"totalCount": total, "nodes": nodes}})
}

fn asked(login: &str) -> Value {
    json!({"requestedReviewer": {"login": login}})
}

/// The checks of the last commit, which is that of the goal
fn rollup(head: &str, rollup: Value) -> Value {
    json!({"commits": {"nodes": [{"commit": {"oid": head, "statusCheckRollup": rollup}}]}})
}

/// The beginning of a commit, as the answers name it
fn short(commit: &str) -> &str {
    &commit[..12]
}

fn zeros_and_one() -> String {
    format!("{:040}", 1)
}

#[test]
fn github_mergeable_says_what_would_be_merged() {
    let mut m = Merging::new();
    let head = m.head.clone();
    let said = m.mergeable();
    assert_eq!(
        said.out,
        format!(
            "may-merge: 12@{head}\n#12 can be merged into main (squash). Approved by alice. All checks passed.\n{}\n",
            url(12)
        )
    );
    assert_eq!((said.code, said.err.as_str()), (Some(0), ""));
    assert_eq!(m.mutations(), 0);
    let said = m.run(MERGEABLE, &[], &["--json"]);
    let text = format!(
        "#12 can be merged into main (squash). Approved by alice. All checks passed.\\n{}",
        url(12)
    );
    assert_eq!(
        said.out,
        format!(
            r#"{{"key":"12@{head}","url":"{}","id":"PR_12","number":12,"commit":"{head}","method":"SQUASH","text":"{text}","above":[]}}"#,
            url(12)
        ) + "\n"
    );
    assert_eq!((said.code, said.err.as_str()), (Some(0), ""));
    m.goal.change_pull(12, "state", json!("MERGED"));
    let said = m.mergeable().answers(0, "");
    assert_eq!(said.out, "everything is merged\n");
    let said = m.run(MERGEABLE, &[], &["--json"]).answers(0, "");
    assert_eq!(
        said.out,
        "{\"key\":null,\"text\":\"everything is merged\"}\n"
    );
}

#[test]
fn github_mergeable_passes_on_what_the_follower_says() {
    let mut m = Merging::new();
    for (moves, code, text) in [
        (json!({"isDraft": true}), 20, "#12 is a draft"),
        (
            json!({"mergeable": "CONFLICTING"}),
            30,
            "#12 conflicts with its base",
        ),
        (json!({"isInMergeQueue": true}), 30, "#12 merges by itself"),
    ] {
        m.goal.change_pull(12, "moves", moves);
        m.mergeable().answers(code, text);
    }
    m.goal.change_pull(12, "moves", json!({}));
    m.goal.change_pull(12, "errors", json!([null]));
    let said = m.mergeable().answers(30, "");
    let why = "cannot tell now, because https://github.invalid/o/r/pull/12 cannot be read\n";
    assert_eq!(said.out, why);
    m.goal.change_pull(12, "errors", json!(null));
    let set = [("PEFLEET_GOAL_TARGET", "")];
    m.run(MERGEABLE, &set, &[])
        .answers(20, "has not noted which branch");
    fs::remove_file(m.goal.state("prs.json")).unwrap();
    m.mergeable().answers(20, "there is nothing to merge");
    assert_eq!(m.goal.gh_calls("query mergeable("), 0);
}

/// A pull request that a worker has opened and written into `prs.json` is never merged if a person has named another one.
#[test]
fn github_mergeable_looks_only_at_the_named_pull_request() {
    let mut m = Merging::new();
    follow_pull(&m.goal, "pefleet/a", 13, json!({}));
    m.goal.write_prs();
    let named = url(12);
    let set = [("PEFLEET_GOAL_PULL_REQUEST", named.as_str())];
    let head = m.head.clone();
    m.run(MERGEABLE, &set, &[])
        .answers(0, &format!("may-merge: 12@{head}\n"));
    m.goal.change_pull(12, "moves", json!({"isDraft": true}));
    m.run(MERGEABLE, &set, &[]).answers(20, "#12 is a draft");
    m.run(
        MERGE,
        &[set[0], ("PEFLEET_MERGE_ALLOWED", &format!("13@{head}"))],
        &[],
    )
    .answers(20, "#12 is a draft");
    assert_eq!(m.mutations(), 0);
}

#[test]
fn github_mergeable_waits_for_the_person_who_has_to_do_something_first() {
    let mut m = Merging::new();
    let before = m.goal.state("before-merge.md");
    fs::write(&before, " \n").unwrap();
    m.mergeable().answers(0, "may-merge");
    fs::write(&before, "set the key\n").unwrap();
    m.mergeable()
        .answers(20, "before-merge.md in the directory of the goal");
    let allowed = m.allowed();
    m.merge(&allowed).answers(20, "before-merge.md");
    assert_eq!(m.mutations(), 0);
    // Not once GitHub has been asked in vain, but before
    m.goal
        .change_pull(12, "moves", json!({"mergeStateStatus": "UNKNOWN"}));
    m.mergeable().answers(20, "before-merge.md");
    m.goal.change_pull(12, "state", json!("MERGED"));
    m.mergeable().answers(0, "everything is merged");
}

#[test]
fn github_mergeable_has_conditions_of_its_own() {
    let mut m = Merging::new();
    let head = m.head.clone();
    m.ready(json!({"viewerDidAuthor": false}), 20, "#12 is not yours");
    m.ready(
        json!({"isMergeQueueEnabled": true}),
        20,
        "#12 goes through a merge queue",
    );
    m.ready(
        asks(1, json!([asked("alice")])),
        20,
        "#12: alice was asked and has not answered",
    );
    m.ready(
        asks(2, json!([asked("alice"), asked("bob")])),
        20,
        "#12: alice and bob were asked and have not answered",
    );
    m.ready(
        asks(1, json!([null])),
        20,
        "#12: a team was asked and has not answered",
    );
    let alice = opinion("alice", "User", "APPROVED", 1, &head);
    let bob = opinion("bob", "User", "CHANGES_REQUESTED", 1, &head);
    m.ready(reviews(&[alice, bob]), 20, "#12: bob wants changes");
    m.ready(
        json!({"reviewDecision": "REVIEW_REQUIRED"}),
        20,
        "#12 is not approved",
    );
    m.ready(reviews(&[]), 20, "nobody has approved #12");
    let mut many = reviews(&[]);
    many["latestOpinionatedReviews"]["totalCount"] = json!(101);
    m.ready(many, 20, "too many reviews");
    for state in ["PENDING", "EXPECTED"] {
        let checks = rollup(&head, json!({ "state": state }));
        m.ready(checks, 30, "checks run on #12");
    }
    for state in ["FAILURE", "ERROR", "ODD"] {
        let checks = rollup(&head, json!({ "state": state }));
        m.ready(checks, 20, "a check failed on #12");
    }
    m.ready(rollup(&head, json!(null)), 20, "#12 has no checks");
    let set = [("PEFLEET_GITHUB_MERGE_UNCHECKED", "1")];
    m.run(MERGEABLE, &set, &[])
        .answers(0, "Approved by alice. It has no checks.");
    for state in ["BEHIND", "BLOCKED", "UNSTABLE"] {
        let lower = state.to_lowercase();
        let text = format!("GitHub does not let #12 be merged ({lower})");
        m.ready(json!({ "mergeStateStatus": state }), 20, &text);
    }
    m.ready(
        json!({"mergeStateStatus": "HAS_HOOKS", "reviewDecision": null}),
        0,
        "may-merge",
    );
    // The follower has seen it otherwise a moment ago
    m.ready(json!({"isDraft": true}), 30, "#12 is changing");
    m.ready(json!({"baseRefName": "other"}), 30, "#12 is changing");
    m.ready(json!({"state": "CLOSED"}), 30, "#12 is changing");
    // The first one that fits counts
    let mut both = asks(1, json!([null]));
    both["viewerDidAuthor"] = json!(false);
    m.ready(both, 20, "#12 is not yours");
    assert_eq!(m.mutations(), 0);
}

#[test]
fn github_mergeable_counts_the_approval_of_a_bot_only_if_it_is_named() {
    let mut m = Merging::new();
    let head = m.head.clone();
    let bot = opinion("claude", "Bot", "APPROVED", 1, &head);
    m.ready(
        reviews(std::slice::from_ref(&bot)),
        20,
        "#12: only claude has approved, and PEFLEET_GITHUB_MERGE_BOTS does not name it",
    );
    let bots = |names| [("PEFLEET_GITHUB_MERGE_BOTS", names)];
    m.run(MERGEABLE, &bots("other claudette"), &[])
        .answers(20, "only claude has approved");
    m.run(MERGEABLE, &bots("other claude"), &[])
        .answers(0, "Approved by claude.");
    m.run(MERGEABLE, &bots("Claude[bot]"), &[])
        .answers(0, "Approved by claude.");
    let alice = opinion("alice", "User", "APPROVED", 1, &head);
    m.ready(reviews(&[bot, alice]), 0, "Approved by alice.");
    let ghost = opinion("ghost", "Mannequin", "APPROVED", 1, &head);
    m.ready(reviews(&[ghost]), 20, "nobody has approved #12");
}

/// Who has said what, also if an account is gone or GitHub names nobody
#[test]
fn github_mergeable_names_who_has_said_what() {
    let mut m = Merging::new();
    let head = m.head.clone();
    let old = m.goal.tip("pefleet/a~1");
    let main = m.goal.tip("main");
    let mut gone = opinion("x", "User", "CHANGES_REQUESTED", 1, &head);
    gone["author"] = json!(null);
    let alice = opinion("alice", "User", "APPROVED", 1, &head);
    m.ready(
        reviews(&[alice.clone(), gone.clone()]),
        20,
        "#12: somebody wants changes",
    );
    let bob = opinion("bob", "User", "CHANGES_REQUESTED", 1, &head);
    m.ready(
        reviews(&[gone.clone(), bob, alice.clone()]),
        20,
        "#12: somebody and bob want changes",
    );
    gone["state"] = json!("APPROVED");
    m.ready(reviews(&[gone]), 20, "nobody has approved #12");
    m.ready(
        asks(2, json!([null, null])),
        20,
        "#12: 2 reviewers were asked and have not answered",
    );
    m.ready(
        asks(3, json!([asked("alice"), null])),
        20,
        "#12: alice and 2 others were asked and have not answered",
    );
    m.ready(
        asks(3, json!([asked("alice"), asked("bob"), asked("carol")])),
        20,
        "#12: alice, bob and carol were asked and have not answered",
    );
    // Of two approvals at the same time, the last one in the answer counts.
    let approved = |login: &str, commit: &str| opinion(login, "User", "APPROVED", 1, commit);
    m.ready(
        reviews(&[approved("alice", &old), approved("bob", &main)]),
        0,
        "2 commits came after the approval of bob.",
    );
    m.ready(
        reviews(&[approved("bob", &main), approved("alice", &old)]),
        0,
        "1 commit came after the approval of alice.",
    );
    let bots = [("PEFLEET_GITHUB_MERGE_BOTS", "x")];
    let two = [
        opinion("claude", "Bot", "APPROVED", 1, &head),
        opinion("other[bot]", "Bot", "APPROVED", 1, &head),
    ];
    m.goal.change_pull(12, "ready", reviews(&two));
    m.run(MERGEABLE, &bots, &[]).answers(
        20,
        "#12: only claude and other[bot] have approved, and PEFLEET_GITHUB_MERGE_BOTS does not name them",
    );
}

#[test]
fn github_mergeable_wants_a_clear_method() {
    let mut m = Merging::new();
    let all = json!({"baseRepository": {"mergeCommitAllowed": true, "squashMergeAllowed": true, "rebaseMergeAllowed": false}});
    m.ready(
        all,
        20,
        "main allows merge and squash. Choose with PEFLEET_GITHUB_MERGE_METHOD",
    );
    let method = |name| [("PEFLEET_GITHUB_MERGE_METHOD", name)];
    m.run(MERGEABLE, &method("merge"), &[])
        .answers(0, "into main (merge)");
    m.run(MERGEABLE, &method("rebase"), &[])
        .answers(20, "main does not allow rebase");
    m.run(MERGEABLE, &method("both"), &[])
        .answers(1, "PEFLEET_GITHUB_MERGE_METHOD has to be");
}

#[test]
fn github_mergeable_compares_the_pull_request_with_what_is_here() {
    let mut m = Merging::new();
    let head = m.head.clone();
    let old = m.goal.tip("pefleet/a~1");
    let main = m.goal.tip("main");
    let approved = |login: &str, day, commit: &str| opinion(login, "User", "APPROVED", day, commit);
    let said = m.ready(
        reviews(&[approved("alice", 1, &old)]),
        0,
        "1 commit came after the approval of alice.",
    );
    assert_eq!(said.key(), format!("may-merge: 12@{head}"));
    assert_eq!(said.out.lines().count(), 4);
    m.ready(
        reviews(&[approved("alice", 1, &main)]),
        0,
        "2 commits came after the approval of alice.",
    );
    m.ready(
        reviews(&[approved("alice", 1, &zeros_and_one())]),
        0,
        "An unknown number of commits came after the approval of alice.",
    );
    // Somebody has approved this commit, and a bot that does not count tells nothing
    let said = m.ready(
        reviews(&[approved("alice", 1, &old), approved("bob", 2, &head)]),
        0,
        "Approved by alice and bob.",
    );
    said.lacks("came after");
    let bot = opinion("claude", "Bot", "APPROVED", 2, &head);
    m.ready(
        reviews(&[approved("alice", 1, &old), bot]),
        0,
        "1 commit came after the approval of alice.",
    );
    // Two have approved older ones, and the later approval counts
    m.ready(
        reviews(&[approved("alice", 1, &main), approved("bob", 2, &old)]),
        0,
        "1 commit came after the approval of bob.",
    );
    m.ready(json!({}), 0, "");
    m.goal.commit("a", "late.txt");
    m.mergeable().answers(20, "#12 lacks commits of pefleet/a");
    m.goal.change_pull(12, "headRefOid", json!(zeros_and_one()));
    m.ready(json!({}), 20, "#12 has commits that are not here");
}

#[test]
fn github_mergeable_lets_a_stack_on_github_be_merged() {
    let mut m = Merging::new();
    m.goal
        .change_pull(12, "stack", json!({"__typename": "Stack"}));
    m.mergeable()
        .answers(0, "may-merge")
        .has("It is in a stack on GitHub, so GitHub merges it in the background.");
    // An older GitHub Enterprise has no such field. Any other error is no answer
    m.stub("gh-no-stack", "");
    m.mergeable()
        .answers(0, "may-merge")
        .lacks("in a stack on GitHub");
    for bad in [
        "",
        "{}",
        r#"{"data":{"resource":{}}}"#,
        r#"{"errors":[]}"#,
        r#"{"errors":[{"message":"timeout"}]}"#,
        r#"{"errors":[{"extensions":{"code":"undefinedField","fieldName":"other"}}]}"#,
    ] {
        m.stub("gh-answer-stack", bad);
        m.mergeable().answers(30, "cannot ask GitHub");
    }
}

#[test]
fn github_mergeable_waits_until_github_has_computed_it() {
    let mut m = Merging::new();
    let unknown = json!({"mergeable": "UNKNOWN", "mergeStateStatus": "UNKNOWN"});
    m.goal.change_pull(12, "moves", json!([unknown, {}]));
    m.goal.change_pull(12, "ready", json!([unknown, {}]));
    m.mergeable().answers(0, "may-merge");
    assert_eq!(m.goal.gh_calls("query mergeable("), 2);
    m.goal.change_pull(12, "ready", unknown.clone());
    m.mergeable().answers(30, "GitHub is still computing");
    assert_eq!(m.goal.gh_calls("query mergeable("), 7);
    m.goal.change_pull(12, "moves", unknown);
    m.mergeable().answers(30, "GitHub is still computing");
    assert_eq!(m.goal.gh_calls("query mergeable("), 7);
}

#[test]
fn github_mergeable_without_an_answer() {
    let mut m = Merging::new();
    m.stub("gh-down", "");
    m.mergeable().answers(30, "error connecting");
    m.unstub("gh-down");
    for bad in [
        "",
        "no json",
        "{}",
        r#"{"data":{"resource":null}}"#,
        r#"{"data":{"resource":{"number":12,"state":"OPEN"}}}"#,
    ] {
        m.stub("gh-answer-mergeable", bad);
        let said = m.mergeable().answers(30, "");
        let why = format!("cannot ask GitHub: unexpected answer about {}\n", url(12));
        assert_eq!(said.out, why, "{bad}");
    }
    m.unstub("gh-answer-mergeable");
    // The name of a reviewer may be missing, and nothing else
    let reviewer = json!([["reviewRequests", "nodes", 0, "requestedReviewer"]]);
    m.goal.change_pull(12, "unread", reviewer);
    m.ready(asks(1, json!([null])), 20, "a team was asked");
    m.goal.change_pull(12, "unread", json!([["commits"]]));
    let said = m.ready(json!({}), 30, "");
    assert_eq!(said.out, "cannot ask GitHub: gh: there are errors\n");
    m.goal.change_pull(12, "unread", json!([null]));
    m.ready(json!({}), 30, "cannot ask GitHub");
}

/// A tool that was killed has said neither yes nor no.
#[test]
fn github_mergeable_takes_no_broken_tool_for_an_answer() {
    let mut m = Merging::new();
    m.goal.commit("a", "late.txt");
    let bin = m.goal.path("first");
    fs::create_dir_all(&bin).unwrap();
    let git = bin.join("git");
    let text = "#!/bin/bash\ncase \"$*\" in *merge-base*) exit 137 ;; esac\nPATH=$REAL_PATH exec git \"$@\"\n";
    fs::write(&git, text).unwrap();
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::var("PATH").unwrap();
    m.goal
        .set
        .push(("PATH", format!("{}:{path}", bin.display())));
    m.goal.set.push(("REAL_PATH", path));
    m.mergeable()
        .answers(1, "git cannot compare pefleet/a with its pull request");
    let allowed = m.allowed();
    // The script printed an empty line too.
    let said = m.merge(&allowed);
    assert_eq!(said.code, Some(1));
    assert!(said.err.contains("git cannot compare"), "{}", said.err);
    assert_eq!(m.mutations(), 0);
}

#[test]
fn github_merge_without_a_permission_only_looks() {
    let mut m = Merging::new();
    let head = m.head.clone();
    let said = m.merge("");
    assert_eq!(said.code, Some(0), "{}", said.err);
    assert!(said.out.starts_with(&format!("may-merge: 12@{head}\n")));
    assert!(said.err.contains("This only looks"), "{}", said.err);
    for bad in [
        "12".to_string(),
        format!("12@{}", short(&head)),
        format!("#12@{head}"),
        format!("12@{head} "),
        format!("12@{head}\n12@{head}"),
        format!("012@{head}"),
        format!("12@{}", head.to_uppercase()),
    ] {
        m.merge(&bad).answers(
            20,
            "nothing was merged, because PEFLEET_MERGE_ALLOWED is not",
        );
    }
    // Its own arguments are not for github/mergeable.
    let set = [("PEFLEET_MERGE_ALLOWED", "")];
    let said = m.run(MERGE, &set, &["--json", "more"]);
    assert_eq!(said.code, Some(0), "{}", said.err);
    assert!(said.out.starts_with("may-merge: "), "{}", said.out);
    m.goal.change_pull(12, "moves", json!({"isDraft": true}));
    let said = m.merge("");
    assert_eq!(said.code, Some(20));
    assert_eq!(said.out, "#12 is a draft\n");
    assert!(said.err.contains("This only looks"), "{}", said.err);
    assert_eq!(m.mutations(), 0);
}

#[test]
fn github_merge_merges_what_was_allowed() {
    let mut m = Merging::new();
    let head = m.head.clone();
    fs::write(m.goal.state("after-merge.md"), "tell the team\n").unwrap();
    let before = m.goal.git(&["for-each-ref"]);
    let other = format!("12@{}", zeros_and_one());
    let text = format!(
        "#12 is at {} now, and 000000000000 was allowed",
        short(&head)
    );
    m.merge(&other).answers(20, &text);
    assert_eq!(m.mutations(), 0);
    let allowed = m.allowed();
    let said = m.merge(&allowed).answers(0, "");
    assert_eq!(
        said.out,
        format!(
            "#12 is merged into main as {}\nafter-merge.md in the directory of the goal says what a person has to do now\n",
            "7".repeat(40)
        )
    );
    assert_eq!(m.mutations(), 1);
    let calls = fs::read_to_string(m.goal.stub("gh-calls.log")).unwrap();
    let mutation = calls.lines().find(|call| call.contains("query=mutation "));
    let names = format!("-f id=PR_12 -f head={head} -f method=SQUASH");
    assert!(mutation.unwrap().contains(&names), "{calls}");
    assert_eq!(m.goal.on_github(12)["state"], "MERGED");
    assert_eq!(m.goal.git(&["for-each-ref"]), before);
    assert_eq!(m.goal.gh_calls("merge-async"), 0);
    // Once more
    let said = m.merge(&allowed).answers(0, "everything is merged");
    said.has("after-merge.md");
    assert_eq!(m.mutations(), 1);
}

/// GitHub has more commits than the branch here, and all of the branch. The permission names what GitHub has, and the
/// merge asks GitHub for exactly that commit.
#[test]
fn github_merge_merges_only_the_commit_that_was_allowed() {
    let mut m = Merging::new();
    let here = m.head.clone();
    m.goal.commit("a", "more.txt");
    let github = m.goal.tip("pefleet/a");
    m.goal
        .git(&["branch", "-f", "pefleet/a-there", "pefleet/a"]);
    m.goal.git_in("a", &["reset", "-q", "--hard", &here]);
    m.goal.change_pull(12, "headRefOid", json!(github));
    let said = m.mergeable().answers(0, "");
    assert_eq!(said.key(), format!("may-merge: 12@{github}"));
    let text = format!(
        "#12 is at {} now, and {} was allowed",
        short(&github),
        short(&here)
    );
    m.merge(&format!("12@{here}")).answers(20, &text);
    assert_eq!(m.mutations(), 0);
    m.merge(&format!("12@{github}"))
        .answers(0, "#12 is merged into main");
    let calls = fs::read_to_string(m.goal.stub("gh-calls.log")).unwrap();
    let mutations: Vec<&str> = calls
        .lines()
        .filter(|call| call.contains("query=mutation "))
        .collect();
    assert_eq!(mutations.len(), 1);
    assert!(
        mutations[0].contains(&format!("-f head={github} ")),
        "{calls}"
    );
}

#[test]
fn github_merge_says_what_became_of_it() {
    let mut m = Merging::new();
    let head = m.head.clone();
    let allowed = m.allowed();
    m.stub("gh-merge", "refuse");
    let said = m.merge(&allowed).answers(20, "");
    assert_eq!(said.out, "#12 is still open: gh: refused by fake-gh\n");
    // GitHub says yes, and then still calls it open
    m.stub("gh-merge", "slow");
    m.merge(&allowed)
        .answers(30, "nobody knows whether #12 was merged. Ask again");
    assert_eq!(m.mutations(), 2);
    let merged = |state: &str, head: &str, base: &str| {
        json!({"data": {"resource": {"state": state, "headRefOid": head, "baseRefName": base, "mergeCommit": null}}}).to_string()
    };
    m.stub("gh-answer-merged", &merged("MERGED", "other", "main"));
    let text = format!("#12 was merged at other, and {} was allowed", short(&head));
    m.merge(&allowed).answers(20, &text);
    m.stub("gh-answer-merged", &merged("MERGED", &head, "other"));
    m.merge(&allowed)
        .answers(20, "#12 was merged into other and not into main");
    m.stub("gh-answer-merged", &merged("CLOSED", "x", "main"));
    m.merge(&allowed)
        .answers(20, "#12 was closed without a merge");
    m.stub("gh-answer-merged", r#"{"data":{"resource":null}}"#);
    m.merge(&allowed).answers(30, "nobody knows");
    // GitHub refuses, and gh says nothing but a hint
    m.unstub("gh-answer-merged");
    m.unstub("gh-merge");
    let refused = r#"{"data":{"mergePullRequest":null},"errors":[{"type":"UNPROCESSABLE"}]}"#;
    m.stub("gh-answer-merge", refused);
    let said = m.merge(&allowed).answers(20, "");
    assert_eq!(said.out, "#12 is still open: GitHub gave no reason\n");
    // Not every answer with errors is a refusal.
    for odd in [
        r#"{"data":{"mergePullRequest":null},"errors":[]}"#,
        r#"{"data":{"mergePullRequest":null},"errors":[{"message":"no type"}]}"#,
        r#"{"data":{},"errors":[{"type":"UNPROCESSABLE"}]}"#,
        r#"{"errors":[{"type":"UNPROCESSABLE"}]}"#,
    ] {
        m.stub("gh-answer-merge", odd);
        m.merge(&allowed)
            .answers(30, "nobody knows whether #12 was merged");
    }
    assert_eq!(m.goal.on_github(12)["state"], "OPEN");
}

#[test]
fn github_merge_if_the_answer_gets_lost() {
    let mut m = Merging::new();
    let allowed = m.allowed();
    m.stub("gh-merge", "die");
    m.merge(&allowed)
        .answers(30, "nobody knows whether #12 was merged. Ask again");
    m.unstub("gh-down");
    m.merge(&allowed).answers(0, "everything is merged");
    assert_eq!(m.mutations(), 1);
    for how in ["lost", "late"] {
        m.goal.change_pull(12, "state", json!("OPEN"));
        m.stub("gh-merge", how);
        m.merge(&allowed).answers(0, "#12 is merged into main");
    }
    // GitHub itself took too long, which is no refusal
    m.goal.change_pull(12, "state", json!("OPEN"));
    let slow = r#"{"data":null,"errors":[{"message":"Something went wrong"}]}"#;
    m.stub("gh-answer-merge", slow);
    m.unstub("gh-merge");
    m.merge(&allowed).answers(30, "nobody knows");
}

/// The commit moves between the last look and the merge.
#[test]
fn github_merge_leaves_it_to_github_to_compare_the_commit() {
    let mut m = Merging::new();
    let head = m.head.clone();
    let ready = rollup(&head, json!({"state": "SUCCESS"}));
    let mut ready = ready.as_object().unwrap().clone();
    ready.insert("headRefOid".into(), json!(head));
    m.goal.change_pull(12, "ready", Value::Object(ready));
    m.goal.change_pull(12, "headRefOid", json!("1".repeat(40)));
    let allowed = m.allowed();
    let said = m.merge(&allowed).answers(20, "");
    assert_eq!(
        said.out,
        "#12 is still open: gh: Head branch was modified. Review and try the merge again.\n"
    );
    assert_eq!(m.mutations(), 1);
    assert_eq!(m.goal.on_github(12)["state"], "OPEN");
}

#[test]
fn github_merge_takes_only_the_lowest_of_a_stack() {
    let mut m = Merging::stack();
    let head = m.head.clone();
    let allowed = format!("11@{head}");
    m.merge(&allowed).answers(0, "#11 is merged into main");
    let states: Vec<Value> = (11..=13)
        .map(|n| m.goal.on_github(n)["state"].clone())
        .collect();
    assert_eq!(states, ["MERGED", "OPEN", "OPEN"]);
    // Asked again, it says that the one that was allowed is merged, whatever is next now
    m.merge(&allowed).answers(0, "#11 is merged into main");
    m.mergeable().answers(
        20,
        "#12 still targets the branch of merged #11. Check its base before merging",
    );
    // GitHub has changed the base, because the branch is gone there
    m.goal.change_pull(12, "baseRefName", json!("main"));
    m.merge(&allowed).answers(0, "#11 is merged into main");
    m.merge(&format!("13@{head}"))
        .answers(20, "#12 is next now, and #13 was allowed");
    assert_eq!(m.mutations(), 1);
    let said = m.mergeable();
    assert_eq!(said.key(), format!("may-merge: 12@{head}"));
    // The goal has something that its last segment has not. Only there does it say something
    m.goal.commit("a", "late.txt");
    m.mergeable().answers(0, "").lacks("other files");
    m.goal.change_pull(12, "state", json!("MERGED"));
    m.goal
        .change_pull(12, "moves", json!({"mergedAt": "2026-01-02T00:00:00Z"}));
    m.goal.change_pull(13, "baseRefName", json!("main"));
    m.mergeable()
        .answers(0, "pefleet/a has other files than this last pull request");
}

/// What the follower cannot answer, and what git cannot tell about the last segment
#[test]
fn github_mergeable_when_the_follower_or_git_cannot_answer() {
    let mut m = Merging::new();
    let set = [("PEFLEET_GOAL_ID", "a\nb")];
    m.run(MERGEABLE, &set, &[])
        .answers(1, "follow/github is broken: the question has to be");
    m.goal.segments(&[["one", "pefleet/a", "main"]]);
    m.mergeable()
        .answers(0, "may-merge")
        .lacks("Nobody can tell");
    let bin = m.goal.path("first");
    fs::create_dir_all(&bin).unwrap();
    let git = bin.join("git");
    let text = "#!/bin/bash\ncase \"$*\" in *'diff --quiet'*) exit 128 ;; esac\nPATH=$REAL_PATH exec git \"$@\"\n";
    fs::write(&git, text).unwrap();
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::var("PATH").unwrap();
    m.goal
        .set
        .push(("PATH", format!("{}:{path}", bin.display())));
    m.goal.set.push(("REAL_PATH", path));
    m.mergeable().answers(
        0,
        "Nobody can tell whether this last pull request has everything that is on pefleet/a.",
    );
}

/// GitHub refuses, and has merged it all the same, because somebody else was faster
#[test]
fn github_merge_believes_what_github_says_after_a_refusal() {
    let mut m = Merging::new();
    let head = m.head.clone();
    let allowed = m.allowed();
    let refused = r#"{"data":{"mergePullRequest":null},"errors":[{"type":"UNPROCESSABLE"}]}"#;
    m.stub("gh-answer-merge", refused);
    let merged = format!(
        r#"{{"data":{{"resource":{{"state":"MERGED","headRefOid":"{head}","baseRefName":"main","mergeCommit":{{"oid":"abc"}}}}}}}}"#
    );
    m.stub("gh-answer-merged", &merged);
    let said = m.merge(&allowed).answers(0, "");
    assert_eq!(said.out, "#12 is merged into main as abc\n");
}

/// The answer of GitHub about pull request 12 as the stand-in gives it, for a change that it cannot make itself
fn answer_of(head: &str) -> Value {
    json!({"data": {"resource": {"id": "PR_12", "number": 12, "state": "OPEN", "isDraft": false, "headRefName": "pefleet/a",
        "headRefOid": head, "baseRefName": "main", "reviewDecision": "APPROVED", "mergeable": "MERGEABLE",
        "mergeStateStatus": "CLEAN", "viewerDidAuthor": true, "isMergeQueueEnabled": false,
        "baseRepository": {"mergeCommitAllowed": false, "squashMergeAllowed": true, "rebaseMergeAllowed": false},
        "reviewRequests": {"totalCount": 0, "nodes": []}, "latestOpinionatedReviews": {"totalCount": 1, "nodes": [
            {"state": "APPROVED", "submittedAt": "2026-01-01T00:00:00Z", "author": {"__typename": "User", "login": "alice"},
                "commit": {"oid": head}}]},
        "commits": {"nodes": [{"commit": {"oid": head, "statusCheckRollup": {"state": "SUCCESS"}}}]}}}})
}

/// A change to the answer of GitHub
type Change = Box<dyn Fn(&mut Value)>;

/// What GitHub leaves out or says only half is no yes: it is asked again
#[test]
fn github_mergeable_takes_nothing_missing_for_a_yes() {
    let mut m = Merging::new();
    let head = m.head.clone();
    let unchecked = [("PEFLEET_GITHUB_MERGE_UNCHECKED", "1")];
    let answer = answer_of(&head);
    m.stub("gh-answer-mergeable", &answer.to_string());
    m.run(MERGEABLE, &unchecked, &[]).answers(0, "may-merge");
    let why = format!("cannot ask GitHub: unexpected answer about {}", url(12));
    let mut changes: Vec<Change> = vec![
        Box::new(|pull| drop(pull.as_object_mut().unwrap().remove("reviewDecision"))),
        Box::new(|pull| {
            let commit = &mut pull["commits"]["nodes"][0]["commit"];
            commit.as_object_mut().unwrap().remove("statusCheckRollup");
        }),
        Box::new(|pull| pull["headRefOid"] = json!("not a commit")),
        Box::new(|pull| {
            pull["headRefOid"] = json!(pull["headRefOid"].as_str().unwrap().to_uppercase())
        }),
    ];
    let node = json!({"commit": {"oid": head, "statusCheckRollup": {"state": "SUCCESS"}}});
    let both = json!([node, node]);
    changes.push(Box::new(move |pull| {
        pull["commits"]["nodes"] = both.clone()
    }));
    for change in changes {
        let mut answer = answer.clone();
        change(&mut answer["data"]["resource"]);
        m.stub("gh-answer-mergeable", &answer.to_string());
        let said = m.run(MERGEABLE, &unchecked, &[]).answers(30, "");
        assert_eq!(said.out, format!("{why}\n"));
    }
}

#[test]
fn github_mergeable_waits_for_either_half_of_the_computation() {
    let mut m = Merging::new();
    let head = m.head.clone();
    for (key, value) in [("mergeable", "UNKNOWN"), ("mergeStateStatus", "UNKNOWN")] {
        let mut answer = answer_of(&head);
        answer["data"]["resource"][key] = json!(value);
        m.stub("gh-answer-mergeable", &answer.to_string());
        m.mergeable().answers(30, "GitHub is still computing");
    }
}

/// The last commit that GitHub names is not the head that it names: somebody pushes just now
#[test]
fn github_mergeable_sees_a_pull_request_that_changes_while_it_looks() {
    let mut m = Merging::new();
    let old = m.goal.tip("pefleet/a~1");
    let mut answer = answer_of(&m.head);
    answer["data"]["resource"]["commits"]["nodes"][0]["commit"]["oid"] = json!(old);
    m.stub("gh-answer-mergeable", &answer.to_string());
    m.mergeable()
        .answers(30, "#12 is changing at this moment. Ask again");
}

#[test]
fn github_mergeable_wants_the_branch_here() {
    let mut m = Merging::stack();
    m.goal.git(&["branch", "-D", "pefleet/a-1"]);
    m.mergeable().answers(
        20,
        "pefleet/a-1 is not here any more, so nobody can tell whether #11 has all of it",
    );
}

/// An approval without a commit tells nothing about what came after it
#[test]
fn github_mergeable_counts_nothing_after_an_approval_without_a_commit() {
    let mut m = Merging::new();
    let mut alice = opinion("alice", "User", "APPROVED", 1, "x");
    alice["commit"] = Value::Null;
    m.ready(
        reviews(&[alice]),
        0,
        "An unknown number of commits came after the approval of alice.",
    );
}

/// JSON escapes DEL as jq does, which agents and the old scripts have seen until now
#[test]
fn github_mergeable_writes_json_as_jq_did() {
    let mut m = Merging::new();
    let head = m.head.clone();
    let alice = opinion("al\u{7f}ice", "User", "APPROVED", 1, &head);
    m.goal.change_pull(12, "ready", reviews(&[alice]));
    let said = m.run(MERGEABLE, &[], &["--json"]).answers(0, "");
    assert!(
        said.out.contains("Approved by al\\u007fice."),
        "{}",
        said.out
    );
}

/// A merge that GitHub refuses is not looked at again and again
#[test]
fn github_merge_looks_once_after_a_refusal() {
    let mut m = Merging::new();
    let allowed = m.allowed();
    m.stub("gh-merge", "refuse");
    m.merge(&allowed).answers(20, "#12 is still open");
    assert_eq!(m.goal.gh_calls("query merged("), 1);
}

/// The case of the issue: three pull requests that GitHub treats as a stack, all approved, are merged one by one, the lowest
/// first. Each ends merged, and nothing deletes a branch or closes a pull request.
#[test]
fn github_merge_merges_a_stack_on_github_bottom_first() {
    let mut m = Merging::github_stack();
    let head = m.head.clone();
    let said = m.mergeable().answers(0, "");
    assert_eq!(said.key(), format!("may-merge: 11@{head}"));
    said.has(&format!(
        "\nAbove it, to be merged after it at these commits: 12@{head}, 13@{head}\n{}\n",
        url(11)
    ));
    let said = m.run(MERGEABLE, &[], &["--json"]).answers(0, "");
    said.has(&format!(r#""above":["12@{head}","13@{head}"]}}"#));
    // GitHub does not say it for one of them: nothing is shown
    m.stub("gh-answer-above", "{}");
    m.mergeable().answers(0, "may-merge: 11@").lacks("Above it");
    let said = m.run(MERGEABLE, &[], &["--json"]).answers(0, "");
    said.has(r#""above":null}"#);
    m.unstub("gh-answer-above");

    for n in 11..=13 {
        let key = format!("{n}@{head}");
        assert_eq!(
            m.mergeable().answers(0, "").key(),
            format!("may-merge: {key}")
        );
        let said = m
            .merge(&key)
            .answers(0, &format!("#{n} is merged into main as "));
        if n < 13 {
            said.has(&format!("\n#{} goes into main now.\n", n + 1));
        } else {
            said.lacks("goes into");
        }
    }
    let states: Vec<Value> = (11..=13)
        .map(|n| m.goal.on_github(n)["state"].clone())
        .collect();
    assert_eq!(states, ["MERGED", "MERGED", "MERGED"]);
    let calls = fs::read_to_string(m.goal.stub("gh-calls.log")).unwrap();
    let puts: Vec<&str> = calls
        .lines()
        .filter(|call| call.contains("--method PUT"))
        .collect();
    assert_eq!(puts.len(), 3, "{calls}");
    for (put, n) in puts.iter().zip(11..) {
        let asked = format!(
            "--method PUT repos/o/r/pulls/{n}/merge-async -f merge_method=squash -f merge_action=direct_merge -f sha={head}"
        );
        assert!(put.contains(&asked), "{put}");
    }
    assert_eq!(m.mutations(), 0);
    for never in ["DELETE", "git/refs", "pr close", "updatePullRequest"] {
        assert_eq!(m.goal.gh_calls(never), 0, "{never}: {calls}");
    }
    m.mergeable().answers(0, "everything is merged");
}

/// GitHub merges in the background, and only the pull request says when it is done.
#[test]
fn github_merge_waits_for_github_to_merge_in_the_background() {
    let mut m = Merging::github_stack();
    let head = m.head.clone();
    let allowed = format!("11@{head}");
    m.stub("gh-merge-async", "slow");
    m.merge(&allowed).answers(
        30,
        "GitHub is still merging #11 in the background (status: queued). Ask again with the same permission",
    );
    assert_eq!(m.goal.on_github(11)["state"], "OPEN");
    assert_eq!(m.backgrounds(), 1);
    // It is merged before the next call, and GitHub has not moved the base of the next one yet
    m.goal.change_pull(11, "state", json!("MERGED"));
    m.merge(&allowed).answers(0, "#11 is merged into main");
    assert_eq!(m.backgrounds(), 1);

    // Nothing runs in the background any more
    let anew = |m: &Merging| {
        m.goal.edit_pull(11, |pull| {
            pull["state"] = json!("OPEN");
            pull.as_object_mut().unwrap().remove("async");
        })
    };
    anew(&m);
    m.stub("gh-merge-async", "refuse");
    let said = m.merge(&allowed).answers(20, "");
    assert_eq!(
        said.out,
        "#11 is still open: gh: Pull request is not mergeable by fake-gh (HTTP 422)\n"
    );
    m.stub("gh-merge-async", "fail");
    let said = m.merge(&allowed).answers(20, "");
    assert_eq!(
        said.out,
        "#11 is still open: GitHub's merge in the background says failed\n"
    );
    assert_eq!(m.goal.on_github(11)["state"], "OPEN");
    // Too many calls are no refusal
    anew(&m);
    m.stub("gh-merge-async", "limit");
    m.merge(&allowed).answers(
        30,
        "GitHub is still merging #11 in the background (status: unknown)",
    );
    // GitHub gives no answer about the pull request, or the answer to the merge gets lost: only the pull request counts
    m.stub("gh-answer-merged", r#"{"data":{"resource":null}}"#);
    m.stub("gh-merge-async", "slow");
    m.merge(&allowed)
        .answers(30, "nobody knows whether #11 was merged. Ask again");
    m.unstub("gh-answer-merged");
    anew(&m);
    m.stub("gh-merge-async", "lost");
    m.merge(&allowed).answers(0, "#11 is merged into main");
    assert_eq!(m.goal.on_github(11)["state"], "MERGED");
    assert_eq!(m.goal.on_github(12)["baseRefName"], "main");
    assert_eq!(m.goal.on_github(11)["async"]["status"], "merged");
}

/// A call comes back while the merge that the call before has asked for still runs. GitHub refuses a second one, and the
/// first one ends with a merge.
#[test]
fn github_merge_again_while_github_merges_in_the_background() {
    let mut m = Merging::github_stack();
    let allowed = format!("11@{}", m.head);
    m.stub("gh-merge-async", "slow");
    m.merge(&allowed)
        .answers(30, "GitHub is still merging #11 in the background");
    m.unstub("gh-merge-async");
    m.merge(&allowed).answers(0, "#11 is merged into main");
    assert_eq!(m.backgrounds(), 2);
    assert_eq!(m.goal.on_github(11)["state"], "MERGED");
}

/// Somebody pushes between the look and the merge: GitHub compares the commit, and nothing is merged.
#[test]
fn github_merge_in_the_background_merges_only_the_commit_that_was_allowed() {
    let mut m = Merging::new();
    m.goal
        .change_pull(12, "stack", json!({"__typename": "Stack"}));
    let head = m.head.clone();
    // The look still sees the commit that was allowed
    m.stub("gh-answer-mergeable", &answer_of(&head).to_string());
    m.goal.change_pull(12, "headRefOid", json!(zeros_and_one()));
    let said = m.merge(&m.allowed()).answers(20, "");
    assert_eq!(
        said.out,
        "#12 is still open: gh: Head branch was modified. Review and try the merge again. (HTTP 409)\n"
    );
    assert_eq!(m.goal.on_github(12)["state"], "OPEN");
}

/// GitHub answers `stack: null` and still refuses the merge as part of a stack.
#[test]
fn github_merge_takes_the_background_when_github_says_it_is_a_stack() {
    let mut m = Merging::new();
    m.stub("gh-stack-refuses", "");
    let allowed = m.allowed();
    m.merge(&allowed).answers(0, "#12 is merged into main");
    assert_eq!((m.mutations(), m.backgrounds()), (1, 1));
    assert_eq!(m.goal.on_github(12)["state"], "MERGED");
}

#[test]
fn github_merge_says_whether_the_next_one_goes_into_the_target() {
    let mut m = Merging::github_stack();
    let head = m.head.clone();
    m.stub("gh-base-late", "");
    let said = m.merge(&format!("11@{head}")).answers(0, "");
    assert_eq!(
        said.out,
        format!(
            "#11 is merged into main as {}\nGitHub has not said yet that #12 goes into main. Look again in a minute.\n",
            "7".repeat(40)
        )
    );
}

const WATCH: &str = "github/merge-stack";

impl Merging {
    fn watching(mut self) -> Self {
        let home = self.goal.path("home");
        fs::create_dir_all(home.join("goals")).unwrap();
        let dir = home.join("goals/a");
        fs::rename(self.goal.path("state"), &dir).unwrap();
        self.goal.set.extend([
            ("PEFLEET_HOME", home.display().to_string()),
            ("PEFLEET_GOAL_STATE", dir.display().to_string()),
            ("PEFLEET_GITHUB_MERGE_REVIEWERS", "U_alice".into()),
            ("PEFLEET_GITHUB_MERGE_BOTS", "alice".into()),
            ("PEFLEET_GITHUB_MERGE_UNCHECKED", "1".into()),
        ]);
        let gate = json!({"goal":"a","gate":"await-review","since":7,"branch":"pefleet/a",
            "worktree":self.goal.worktree(),"commit":self.head,"paused_since":null,"errand":false});
        self.stub("gates", &gate.to_string());
        self
    }

    fn armed(self) -> Self {
        self.goal.run(WATCH).answers(20, "inbox");
        assert_eq!(self.mutations() + self.backgrounds(), 0);
        let path = fs::read_dir(self.goal.stub("cards"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let mut card: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert!(
            card["card"]["decide"]
                .as_str()
                .unwrap()
                .contains(&self.head)
        );
        card["answers"] = json!([{"answer":"option","option":2,"text":card["card"]["options"][1],"at":9,"via":"inbox"}]);
        fs::write(path, card.to_string()).unwrap();
        self.goal.run(WATCH).answers(0, "");
        self
    }
}

#[test]
fn merge_stack_waits_for_the_new_base_and_never_repeats_an_async_send() {
    let m = Merging::github_stack().watching().armed();
    m.stub("gh-base-late", "1");
    m.stub("gh-merge-async", "lost");
    let first = m.goal.start(WATCH);
    let second = m.goal.start(WATCH);
    for child in [first, second] {
        let said = Said::of_child(child);
        assert!(
            matches!(said.code, Some(0 | 20 | 30)),
            "{}{}",
            said.out,
            said.err
        );
    }
    m.goal.run(WATCH).has("#12");
    assert_eq!(m.backgrounds(), 1);
    assert_eq!(m.goal.on_github(11)["state"], "MERGED");
    m.unstub("gh-base-late");
    m.unstub("gh-merge-async");
    m.goal.change_pull(12, "baseRefName", json!("main"));
    for _ in 0..5 {
        m.goal.run(WATCH);
    }
    m.goal.run(WATCH).answers(20, "3/3 merged");
    assert_eq!(m.mutations(), 0);
    assert_eq!(m.backgrounds(), 3);
    let log = fs::read_to_string(m.goal.stub("gh-calls.log")).unwrap();
    let puts: Vec<_> = log
        .lines()
        .filter(|line| line.contains("--method PUT"))
        .collect();
    for (line, n) in puts.iter().zip(11..=13) {
        assert!(
            line.contains(&format!("pulls/{n}/merge-async"))
                && line.contains(&format!("sha={}", m.head)),
            "{line}"
        );
    }
}

#[test]
fn merge_stack_requires_live_human_evidence_even_with_manual_overrides() {
    let m = Merging::new().watching().armed();
    for change in [
        json!({"isDraft":true}),
        json!({"reviewDecision":"REVIEW_REQUIRED"}),
        json!({"mergeable":"UNKNOWN"}),
        json!({"baseRefOid":"d".repeat(40)}),
        {
            let stale = json!({"commit":{"oid":"b".repeat(40)},"author":{"id":"U_alice","__typename":"User","login":"alice"},"state":"APPROVED"});
            json!({"writers":{"nodes":[stale]},"allReviews":{"nodes":[stale]}})
        },
        json!({"writers":{"nodes":[],"totalCount":0}}),
        json!({"commits":{"nodes":[{"commit":{"oid":m.head,"statusCheckRollup":{"state":"PENDING","contexts":{"nodes":[{"__typename":"StatusContext","context":"ci","state":"PENDING"}],"totalCount":1,"pageInfo":{"hasNextPage":false}}}}}]}}),
    ] {
        m.goal.change_pull(12, "strict", change.clone());
        let said = m.goal.run(WATCH);
        assert_eq!(m.mutations(), 0, "{change}");
        assert!(
            matches!(said.code, Some(0 | 30)),
            "{change} {}{}",
            said.out,
            said.err
        );
    }
    m.goal.change_pull(12, "strict", json!({}));
    m.goal.run(WATCH);
    assert_eq!(m.mutations(), 1);
}

#[test]
fn merge_stack_stops_on_blockers_and_does_not_rearm_itself() {
    for change in [
        json!({"headRefOid":"a".repeat(40)}),
        json!({"reviewDecision":"CHANGES_REQUESTED"}),
        json!({"isInMergeQueue":true}),
        json!({"commits":{"nodes":[{"commit":{"oid":"a".repeat(40),"statusCheckRollup":null}}]}}),
        json!({"allReviews":{"pageInfo":{"hasNextPage":true}}}),
        json!({"writers":{"nodes":[{"state":"APPROVED","author":{"id":"U_alice","__typename":"Bot","login":"alice"}}]}}),
    ] {
        let m = Merging::new().watching().armed();
        m.goal.change_pull(12, "strict", change.clone());
        for _ in 0..3 {
            m.goal.run(WATCH);
        }
        m.goal.change_pull(12, "strict", json!({}));
        m.goal.run(WATCH).answers(20, "#12");
        assert_eq!(m.mutations() + m.backgrounds(), 0, "{change}");
    }
}

#[test]
fn merge_stack_reconciles_an_open_request_after_restart_without_retry() {
    let m = Merging::new().watching().armed();
    m.stub("gh-merge", "slow");
    m.goal.run(WATCH);
    m.unstub("gh-merge");
    m.goal.run(WATCH).answers(20, "#12");
    assert_eq!(m.mutations(), 1);
    m.goal.change_pull(12, "state", json!("MERGED"));
    m.goal.run(WATCH).answers(20, "1/1 merged");
    assert_eq!(m.mutations(), 1);
}

#[test]
fn merge_stack_remembers_a_changed_upper_head_while_confirming_the_lower_one() {
    let m = Merging::github_stack().watching().armed();
    m.stub("gh-merge-async", "slow");
    m.goal.run(WATCH);
    assert_eq!(m.backgrounds(), 1);
    m.goal.change_pull(13, "headRefOid", json!("a".repeat(40)));
    m.goal.run(WATCH).answers(20, "#13");
    m.goal.change_pull(13, "headRefOid", json!(m.head));
    m.unstub("gh-merge-async");
    for _ in 0..3 {
        m.goal.run(WATCH);
    }
    assert_eq!(m.backgrounds(), 1);
}

#[test]
fn merge_stack_refuses_inconsistent_reviews_and_checks_the_last_answer() {
    let m = Merging::new().watching().armed();
    let stranger = json!({"state":"APPROVED","author":{"__typename":"User","login":"bob","id":"U_bob"},"commit":{"oid":m.head}});
    let alice = json!({"state":"APPROVED","author":{"__typename":"User","login":"alice","id":"U_alice"},"commit":{"oid":m.head}});
    m.goal.change_pull(
        12,
        "strict",
        json!({"writers":{"nodes":[alice,stranger],"totalCount":2}}),
    );
    m.goal.run(WATCH).answers(30, "#12");
    assert_eq!(m.mutations(), 0);
    m.goal.change_pull(12, "strict", json!({}));
    m.stub("cards-stop", "1");
    m.goal.run(WATCH).answers(20, "permission");
    assert_eq!(m.mutations(), 0);
}

#[test]
fn merge_stack_observes_a_pause_during_the_last_github_read() {
    let m = Merging::new().watching().armed();
    m.stub("pause-before-send", "1");
    m.goal.run(WATCH).answers(30, "gate");
    assert_eq!(m.mutations(), 0);
}

#[test]
fn merge_stack_waits_for_main_to_contain_the_previous_merge() {
    let m = Merging::github_stack().watching();
    m.goal.change_pull(11, "state", json!("MERGED"));
    m.goal.change_pull(12, "baseRefName", json!("main"));
    m.goal.change_pull(
        12,
        "strict",
        json!({"baseRefOid":"b".repeat(40),
        "baseRepository":{"defaultBranchRef":{"target":{"oid":"b".repeat(40)}}}}),
    );
    let m = m.armed();
    m.goal.run(WATCH).answers(30, "previous merge");
    assert_eq!(m.backgrounds(), 0);
}

#[test]
fn merge_stack_recovers_an_unwritten_offer_and_retires_it_at_the_next_gate() {
    let m = Merging::new().watching();
    m.goal.run(WATCH).answers(20, "inbox");
    let dir = m.goal.stub("cards");
    let first = fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
    fs::write(&first, r#"{"closed":true,"none":true}"#).unwrap();
    m.goal.run(WATCH).answers(20, "inbox");
    let offered = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p != &first)
        .unwrap();
    let mut gate: Value = serde_json::from_slice(&fs::read(m.goal.stub("gates")).unwrap()).unwrap();
    gate["since"] = json!(8);
    m.stub("gates", &gate.to_string());
    m.goal.run(WATCH).answers(20, "inbox");
    let old: Value = serde_json::from_slice(&fs::read(offered).unwrap()).unwrap();
    assert_eq!(old["closed"], true);
    assert_eq!(m.mutations(), 0);
}

#[test]
fn merge_stack_reports_failed_checks_above_a_higher_numbered_merge_on_the_same_poll() {
    let m = Merging::github_stack();
    m.goal.change_pull(11, "url", json!(url(21)));
    m.goal.write_prs();
    let m = m.watching().armed();
    m.goal.run(WATCH);
    assert_eq!(m.goal.gh_calls("pulls/21/merge-async -f"), 1);
    m.goal.change_pull(
        12,
        "strict",
        json!({"commits":{"nodes":[{"commit":{
            "oid":m.head,"statusCheckRollup":{"state":"PENDING","contexts":{"totalCount":2,
            "pageInfo":{"hasNextPage":false},"nodes":[
                {"__typename":"StatusContext","context":"ci","state":"PENDING"},
                {"__typename":"CheckRun","id":"C2","status":"COMPLETED","conclusion":"FAILURE"}
            ]}}
        }}]}}),
    );
    m.goal
        .run(WATCH)
        .answers(20, "1/3 merged")
        .has("#12")
        .has("check did not pass");
    assert_eq!(m.backgrounds(), 1);
}
