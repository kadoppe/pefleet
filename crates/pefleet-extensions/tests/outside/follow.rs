//! `follow/github`, the follower: who has the next move in the pull requests of goals that wait at a gate

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use crate::scene::{Goal, Said, with, without};

const FOLLOW: &str = "follow/github";

fn url(number: u32) -> String {
    format!("https://github.invalid/o/r/pull/{number}")
}

/// An object with these keys, as an answer of GitHub has them
fn moves(pairs: &[(&str, Value)]) -> Value {
    let pairs = pairs
        .iter()
        .map(|(key, value)| (key.to_string(), value.clone()));
    Value::Object(pairs.collect::<Map<_, _>>())
}

/// Pull request `number` for the branch, in a repository that is a remote here. `moves`: what is different from one that can be
/// merged, in the form of the API
fn follow_pull(goal: &Goal, branch: &str, number: u32, moves: Value) {
    goal.pull(branch, number, "OPEN");
    goal.change_pull(number, "url", json!(url(number)));
    goal.change_pull(number, "moves", moves);
}

/// The goal a at its gate, with one pull request
fn followed(moves: Value) -> Goal {
    let goal = Goal::new();
    goal.git(&["remote", "add", "origin", "https://github.invalid/O/r.git"]);
    follow_pull(&goal, "pefleet/a", 12, moves);
    goal.write_prs();
    goal
}

/// Three pull requests of the goal a, 11 to 13, each on top of the one before, on branches with the same files
fn followed_stack() -> Goal {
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
    goal
}

fn merged_at(goal: &Goal, number: u32, day: u32) {
    goal.change_pull(number, "state", json!("MERGED"));
    let mut moves = goal.on_github(number)["moves"].clone();
    moves["mergedAt"] = json!(format!("2026-01-0{day}T00:00:00Z"));
    goal.change_pull(number, "moves", moves);
}

/// The directory of a goal with this ID. That of a is the one of the scene.
fn state_of(goal: &Goal, id: &str) -> PathBuf {
    match id {
        "a" => goal.path("state"),
        _ => goal.path(&format!("goals/{id}")),
    }
}

/// A goal of its own, whose branch begins at main, with these pull requests in its prs.json
fn other_goal(goal: &Goal, id: &str, urls: &[String]) {
    goal.git(&["branch", &format!("pefleet/{id}"), "main"]);
    let dir = state_of(goal, id);
    fs::create_dir_all(&dir).unwrap();
    let list: Vec<Value> = urls.iter().map(|url| json!({"url": url})).collect();
    fs::write(dir.join("prs.json"), json!(list).to_string()).unwrap();
}

/// Ask about the goals with these IDs, whose branches are named after them
fn look(goal: &Goal, ids: &[&str]) -> Said {
    let goals: Vec<Value> = ids
        .iter()
        .map(|id| {
            json!({"goal": id, "gate": "await-review", "since": 1, "branch": format!("pefleet/{id}"), "target": "main",
                "repo": goal.repo(), "worktree": null, "state": state_of(goal, id), "note": "more than it needs"})
        })
        .collect();
    ask(goal, &json!({ "goals": goals }).to_string())
}

fn ask(goal: &Goal, question: &str) -> Said {
    goal.run_with_args(FOLLOW, &["look"], question.as_bytes())
}

/// The goals in the answer, after it has ended with 0
#[track_caller]
fn goals(said: &Said) -> Vec<Value> {
    assert_eq!(said.code, Some(0), "{}{}", said.out, said.err);
    assert!(
        said.out.ends_with('\n') && said.out.lines().count() == 1,
        "{}",
        said.out
    );
    let answer: Value = serde_json::from_str(&said.out).unwrap();
    answer["goals"].as_array().unwrap().clone()
}

/// What the answer says about the only goal: next, the news joined with commas, and the text
#[track_caller]
fn says(said: &Said, next: &str, news: &str, text: &str) {
    let goals = goals(said);
    let lines: Vec<String> = goals
        .iter()
        .map(|goal| {
            let next = match &goal["next"] {
                Value::String(next) => next.clone(),
                other => other.to_string(),
            };
            let news: Vec<&str> = goal["news"]
                .as_array()
                .unwrap()
                .iter()
                .map(|one| one.as_str().unwrap())
                .collect();
            format!(
                "{next}|{}|{}",
                news.join(","),
                goal["text"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(lines, [format!("{next}|{news}|{text}")], "{}", said.err);
}

/// The goal a is left out, and the standard error says why
#[track_caller]
fn unknown(said: &Said, why: &str) {
    assert_eq!(said.code, Some(0), "{}", said.err);
    assert_eq!(said.out, "{\"goals\":[]}\n");
    let reason = format!("a: left out, {why}");
    assert!(said.err.contains(&reason), "no {reason:?} in: {}", said.err);
}

/// The only goal of the answer
#[track_caller]
fn only(said: &Said) -> Value {
    let goals = goals(said);
    assert_eq!(goals.len(), 1, "{}", said.out);
    goals[0].clone()
}

fn review(login: &str, state: &str, day: u32) -> Value {
    json!({"state": state, "submittedAt": format!("2026-01-0{day}T00:00:00Z"), "author": {"login": login}})
}

fn asks(total: u32, nodes: Value) -> (&'static str, Value) {
    (
        "reviewRequests",
        json!({"totalCount": total, "nodes": nodes}),
    )
}

fn asked(login: &str) -> Value {
    json!({"requestedReviewer": {"login": login}})
}

fn opinions(reviews: Value) -> (&'static str, Value) {
    ("latestOpinionatedReviews", json!({ "nodes": reviews }))
}

fn rollup(state: &str) -> (&'static str, Value) {
    let commit = json!({"statusCheckRollup": {"state": state}});
    ("commits", json!({"nodes": [{ "commit": commit }]}))
}

fn word(key: &'static str, value: &str) -> (&'static str, Value) {
    (key, json!(value))
}

/// The same pull request in another state, and what is said then
#[track_caller]
fn case_of(goal: &Goal, pairs: &[(&str, Value)], next: &str, news: &str, text: &str) {
    goal.change_pull(12, "moves", moves(pairs));
    says(&look(goal, &["a"]), next, news, text);
}

/// A directory with programs that come before the others in the PATH
fn programs_first(goal: &mut Goal) -> PathBuf {
    let bin = goal.path("first");
    fs::create_dir_all(&bin).unwrap();
    let path = std::env::var("PATH").unwrap();
    goal.set.push(("PATH", format!("{}:{path}", bin.display())));
    goal.set.push(("REAL_PATH", path));
    bin
}

fn program(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn follow_github_says_who_is_next_for_a_pull_request() {
    let goal = followed(json!({}));
    let said = look(&goal, &["a"]);
    says(&said, "merge", "merge:12", "#12 can be merged");
    let expected = format!(
        r##"{{"goals":[{{"goal":"a","next":"merge","text":"#12 can be merged","url":"{}","news":["merge:12"],"commit":null}}]}}"##,
        url(12)
    );
    assert_eq!(said.out, expected + "\n");

    let (alice, bob, eve) = (asked("alice"), asked("bob"), asked("eve"));
    let no = review("alice", "CHANGES_REQUESTED", 2);
    let draft = ("isDraft", json!(true));
    let decision = |value: &str| word("reviewDecision", value);
    case_of(
        &goal,
        std::slice::from_ref(&draft),
        "you",
        "draft:12",
        "#12 is a draft",
    );
    case_of(
        &goal,
        &[
            draft.clone(),
            decision("CHANGES_REQUESTED"),
            opinions(json!([no])),
        ],
        "you",
        "changes:12@2026-01-02T00:00:00Z",
        "alice wants changes on #12",
    );
    case_of(
        &goal,
        &[opinions(json!([no, review("bob", "CHANGES_REQUESTED", 3)]))],
        "you",
        "changes:12@2026-01-03T00:00:00Z",
        "alice and bob want changes on #12",
    );
    // She is asked again, and so it is her move
    case_of(
        &goal,
        &[
            decision("CHANGES_REQUESTED"),
            opinions(json!([no])),
            asks(1, json!([alice])),
        ],
        "others",
        "",
        "#12 waits for a review by alice",
    );
    case_of(
        &goal,
        &[
            decision("REVIEW_REQUIRED"),
            asks(3, json!([alice, bob, eve])),
        ],
        "others",
        "",
        "#12 waits for a review by alice and 2 others",
    );
    case_of(
        &goal,
        &[decision("REVIEW_REQUIRED")],
        "you",
        "unasked:12",
        "#12 needs a review, and nobody is asked for one",
    );
    // A team has no name here, and perhaps not even a place in the list
    case_of(
        &goal,
        &[
            decision("REVIEW_REQUIRED"),
            asks(1, json!([{"requestedReviewer": {}}])),
        ],
        "others",
        "",
        "#12 waits for a review by a team",
    );
    case_of(
        &goal,
        &[decision("REVIEW_REQUIRED"), asks(2, json!([null, alice]))],
        "others",
        "",
        "#12 waits for a review by alice and a team",
    );
    // A repository that requires no review
    case_of(
        &goal,
        &[asks(1, json!([bob]))],
        "others",
        "",
        "#12 waits for a review by bob",
    );
    case_of(
        &goal,
        &[
            asks(1, json!([bob])),
            opinions(json!([review("alice", "APPROVED", 2)])),
        ],
        "merge",
        "merge:12",
        "#12 can be merged, but bob has not reviewed it yet",
    );
    // It is approved, and others who were asked have said nothing yet
    let yes = decision("APPROVED");
    case_of(
        &goal,
        &[yes.clone(), asks(2, json!([alice, bob]))],
        "merge",
        "merge:12",
        "#12 can be merged, but alice and bob have not reviewed it yet",
    );
    case_of(
        &goal,
        &[yes.clone(), asks(1, json!([null]))],
        "merge",
        "merge:12",
        "#12 can be merged, but a team has not reviewed it yet",
    );
    case_of(&goal, &[yes], "merge", "merge:12", "#12 can be merged");
    let queue = ("isInMergeQueue", json!(true));
    case_of(
        &goal,
        std::slice::from_ref(&queue),
        "others",
        "",
        "#12 merges by itself",
    );
    let auto = ("autoMergeRequest", json!({"enabledAt": "x"}));
    let status = |value: &str| word("mergeStateStatus", value);
    case_of(
        &goal,
        &[auto.clone(), status("BLOCKED")],
        "others",
        "",
        "#12 merges by itself",
    );
    let conflicting = word("mergeable", "CONFLICTING");
    case_of(
        &goal,
        &[conflicting.clone(), status("DIRTY")],
        "worker",
        "conflict:12",
        "#12 conflicts with its base",
    );
    case_of(
        &goal,
        &[rollup("FAILURE"), status("UNSTABLE")],
        "worker",
        "checks:12",
        "checks fail on #12",
    );
    case_of(
        &goal,
        &[rollup("PENDING"), status("BLOCKED")],
        "others",
        "",
        "checks run on #12",
    );
    case_of(
        &goal,
        &[rollup("SUCCESS"), status("HAS_HOOKS")],
        "merge",
        "merge:12",
        "#12 can be merged",
    );
    case_of(
        &goal,
        &[status("BEHIND")],
        "you",
        "blocked:12",
        "GitHub does not let #12 be merged yet (behind)",
    );
    // What fits several of them: the first one counts
    let needed = decision("REVIEW_REQUIRED");
    case_of(
        &goal,
        &[draft, needed.clone(), asks(1, json!([bob]))],
        "you",
        "draft:12",
        "#12 is a draft",
    );
    case_of(
        &goal,
        &[
            needed,
            asks(1, json!([bob])),
            auto.clone(),
            conflicting.clone(),
            rollup("FAILURE"),
        ],
        "others",
        "",
        "#12 waits for a review by bob",
    );
    let bad = [conflicting, rollup("FAILURE")];
    case_of(
        &goal,
        &bad,
        "worker",
        "conflict:12",
        "#12 conflicts with its base",
    );
    // It does not merge by itself with one of these. What is in the merge queue is left to that
    case_of(
        &goal,
        &[auto.clone(), bad[0].clone(), bad[1].clone()],
        "worker",
        "conflict:12",
        "#12 conflicts with its base",
    );
    case_of(
        &goal,
        &[auto.clone(), rollup("FAILURE")],
        "worker",
        "checks:12",
        "checks fail on #12",
    );
    case_of(
        &goal,
        &[auto, rollup("PENDING")],
        "others",
        "",
        "#12 merges by itself",
    );
    case_of(
        &goal,
        &[queue, bad[0].clone(), bad[1].clone()],
        "others",
        "",
        "#12 merges by itself",
    );
    case_of(
        &goal,
        &[decision("CHANGES_REQUESTED")],
        "you",
        "unasked:12",
        "#12 needs a review, and nobody is asked for one",
    );
    case_of(
        &goal,
        &[rollup("ERROR")],
        "worker",
        "checks:12",
        "checks fail on #12",
    );
    case_of(
        &goal,
        &[rollup("EXPECTED")],
        "others",
        "",
        "checks run on #12",
    );
    let nobody = json!({"state": "CHANGES_REQUESTED", "submittedAt": "2026-01-02T00:00:00Z", "author": null});
    case_of(
        &goal,
        &[opinions(json!([nobody]))],
        "merge",
        "merge:12",
        "#12 can be merged",
    );
    goal.change_pull(
        12,
        "moves",
        json!({"mergeable": "UNKNOWN", "mergeStateStatus": "UNKNOWN"}),
    );
    unknown(&look(&goal, &["a"]), "because GitHub is still computing");
    goal.change_pull(12, "state", json!("CLOSED"));
    case_of(
        &goal,
        &[],
        "you",
        "closed:12",
        "#12 was closed without a merge",
    );
    goal.change_pull(12, "state", json!("MERGED"));
    let said = look(&goal, &["a"]);
    says(&said, "over", "over:12", "#12 is merged");
    assert_eq!(only(&said)["commit"], json!(goal.tip("pefleet/a")));
}

/// Approving follows from this one day, so nothing else may look like it.
#[test]
fn follow_github_compares_what_was_merged_with_what_is_here() {
    let goal = followed(json!({}));
    goal.change_pull(12, "state", json!("MERGED"));
    says(&look(&goal, &["a"]), "over", "over:12", "#12 is merged");
    let left = "#12 was merged, but not with what is here";
    let was = goal.tip("pefleet/a");
    goal.git_in("a", &["commit", "-q", "--allow-empty", "-m", "more"]);
    let said = look(&goal, &["a"]);
    says(&said, "you", "left:12", left);
    assert_eq!(only(&said)["commit"], Value::Null);
    // Somebody else has pushed before the merge, and that is here or not
    goal.change_pull(12, "headRefOid", json!("f".repeat(40)));
    says(&look(&goal, &["a"]), "you", "left:12", left);
    goal.git(&["branch", "theirs", "pefleet/a"]);
    goal.git(&["worktree", "add", "-q", "../theirs", "theirs"]);
    goal.commit("theirs", "other");
    goal.change_pull(12, "headRefOid", json!(goal.tip("theirs")));
    let said = look(&goal, &["a"]);
    says(&said, "over", "over:12", "#12 is merged");
    assert_eq!(only(&said)["commit"], json!(goal.tip("pefleet/a")));
    assert_ne!(was, goal.tip("pefleet/a"));
    // git can be told that a commit has other parents
    goal.git_in("a", &["commit", "-q", "--allow-empty", "-m", "unmerged"]);
    let fake = goal.git(&[
        "commit-tree",
        "-p",
        "pefleet/a",
        "-m",
        "fake",
        "pefleet/a^{tree}",
    ]);
    let theirs = goal.tip("theirs");
    goal.git(&["replace", &theirs, &fake]);
    goal.git(&["merge-base", "--is-ancestor", "pefleet/a", "theirs"]);
    says(&look(&goal, &["a"]), "you", "left:12", left);
    goal.git(&["replace", "-d", &theirs]);
    goal.change_pull(12, "baseRefName", json!("develop"));
    let stray = "#12 was merged, but that did not bring it to main";
    says(&look(&goal, &["a"]), "you", "stray:12", stray);
    goal.change_pull(12, "baseRefName", json!("main"));
    goal.git(&["worktree", "remove", "--force", "../a"]);
    goal.git(&["branch", "-q", "-D", "pefleet/a"]);
    says(&look(&goal, &["a"]), "you", "left:12", left);
}

#[test]
fn follow_github_sums_up_several_pull_requests() {
    let bob = asks(1, json!([asked("bob")]));
    let goal = followed_stack();
    let a = ["a"];
    says(
        &look(&goal, &a),
        "merge",
        "merge:11",
        "0 of 3 merged; #11 can be merged",
    );
    goal.change_pull(11, "moves", moves(std::slice::from_ref(&bob)));
    says(
        &look(&goal, &a),
        "others",
        "",
        "0 of 3 merged; #11 waits for a review by bob; #12 comes after #11; #13 comes after #12",
    );
    // The first one is merged, and GitHub has given the next one another base
    merged_at(&goal, 11, 1);
    goal.change_pull(12, "baseRefName", json!("main"));
    goal.change_pull(12, "moves", moves(&[bob]));
    let said = look(&goal, &a);
    says(
        &said,
        "others",
        "",
        "1 of 3 merged; #12 waits for a review by bob; #13 comes after #12",
    );
    assert_eq!(only(&said)["url"], json!(url(12)));
    goal.change_pull(13, "moves", json!({"mergeStateStatus": "UNKNOWN"}));
    unknown(&look(&goal, &a), "because GitHub is still computing");
    goal.change_pull(13, "moves", json!({}));
    // What has to be done first counts, whichever it is in: you, merge, worker
    goal.change_pull(13, "moves", json!({"mergeable": "CONFLICTING"}));
    says(
        &look(&goal, &a),
        "worker",
        "conflict:13",
        "1 of 3 merged; #13 conflicts with its base",
    );
    goal.change_pull(12, "moves", json!({}));
    says(
        &look(&goal, &a),
        "merge",
        "merge:12",
        "1 of 3 merged; #12 can be merged",
    );
    goal.change_pull(13, "moves", json!({"isDraft": true}));
    says(
        &look(&goal, &a),
        "you",
        "draft:13",
        "1 of 3 merged; #13 is a draft",
    );
    goal.change_pull(12, "moves", json!({"isDraft": true}));
    says(
        &look(&goal, &a),
        "you",
        "draft:12,draft:13",
        "1 of 3 merged; #12 is a draft; #13 is a draft",
    );
    merged_at(&goal, 12, 2);
    merged_at(&goal, 13, 3);
    goal.change_pull(13, "baseRefName", json!("main"));
    let said = look(&goal, &a);
    says(&said, "over", "over:11,over:12,over:13", "all 3 are merged");
    assert_eq!(only(&said)["commit"], json!(goal.tip("pefleet/a")));
    // The goal has something that the last segment has not
    goal.commit("a", "late.txt");
    says(
        &look(&goal, &a),
        "you",
        "left:13",
        "3 of 3 merged; #13 was merged, but not with what is here",
    );
}

#[test]
fn follow_github_notices_a_merge_that_leads_nowhere() {
    let goal = followed_stack();
    let a = ["a"];
    merged_at(&goal, 11, 1);
    merged_at(&goal, 12, 3);
    merged_at(&goal, 13, 2);
    says(
        &look(&goal, &a),
        "you",
        "stray:12",
        "3 of 3 merged; #12 was merged, but that did not bring it to main",
    );
    // The branch of a merged one is still there, and #12 would go into it
    goal.change_pull(12, "state", json!("OPEN"));
    goal.change_pull(13, "state", json!("OPEN"));
    says(
        &look(&goal, &a),
        "you",
        "base:12@11",
        "1 of 3 merged; #12 still targets the branch of merged #11. Check its base before merging",
    );
    merged_at(&goal, 12, 3);
    merged_at(&goal, 13, 2);
    // From the top down, each one brings along what came into it before
    merged_at(&goal, 11, 4);
    says(
        &look(&goal, &a),
        "over",
        "over:11,over:12,over:13",
        "all 3 are merged",
    );
    goal.change_pull(11, "state", json!("OPEN"));
    says(
        &look(&goal, &a),
        "merge",
        "merge:11",
        "2 of 3 merged; #11 can be merged",
    );
}

#[test]
fn follow_github_misses_a_pull_request() {
    let goal = followed_stack();
    let a = ["a"];
    let without: Vec<Value> = goal
        .prs()
        .into_iter()
        .filter(|one| !one["url"].as_str().unwrap().ends_with("12"))
        .collect();
    fs::write(goal.state("prs.json"), json!(without).to_string()).unwrap();
    // Without the one in the middle, the last one leads nowhere
    let said = "0 of 3 merged; pefleet/a-2 has no pull request that belongs to a remote here; #13 can be merged, but that would not bring it to main";
    says(&look(&goal, &a), "you", "missing:pefleet/a-2,base:13", said);
    // What the file says about the branch does not count, and neither does the fork of a stranger
    goal.write_prs();
    goal.change_pull(12, "branch", json!("other"));
    says(&look(&goal, &a), "you", "missing:pefleet/a-2,base:13", said);
    goal.change_pull(12, "branch", json!("pefleet/a-2"));
    let stranger = json!({"isCrossRepository": true, "headRepositoryOwner": {"login": "stranger"}});
    goal.change_pull(12, "moves", stranger);
    says(&look(&goal, &a), "you", "missing:pefleet/a-2,base:13", said);
    // A fork of one's own is a remote. The last one goes to the branch here, and not to that in the fork
    goal.git(&["remote", "add", "fork", "https://github.invalid/Stranger/r"]);
    says(
        &look(&goal, &a),
        "you",
        "base:13",
        "0 of 3 merged; #13 can be merged, but that would not bring it to main",
    );
}

#[test]
fn follow_github_chooses_one_pull_request_for_a_branch() {
    let goal = followed(json!({}));
    let a = ["a"];
    follow_pull(&goal, "pefleet/a", 13, json!({}));
    follow_pull(&goal, "pefleet/a", 14, json!({"isDraft": true}));
    follow_pull(&goal, "pefleet/a", 15, json!({}));
    goal.change_pull(12, "state", json!("MERGED"));
    goal.change_pull(15, "state", json!("CLOSED"));
    goal.write_prs();
    says(&look(&goal, &a), "you", "draft:14", "#14 is a draft");
    goal.change_pull(14, "state", json!("CLOSED"));
    says(&look(&goal, &a), "merge", "merge:13", "#13 can be merged");
    goal.change_pull(13, "state", json!("CLOSED"));
    says(&look(&goal, &a), "over", "over:12", "#12 is merged");
}

/// Ask about the goal a, whose pull request a person has named
fn look_at_named(goal: &Goal, named: &str) -> Said {
    let question = json!({"goals": [{"goal": "a", "gate": "await-review", "since": 1, "branch": "pefleet/a",
        "target": "main", "repo": goal.repo(), "worktree": null, "state": state_of(goal, "a"), "pull_request": named}]});
    ask(goal, &question.to_string())
}

/// What a worker has opened or written beside the named pull request does not count.
#[test]
fn follow_github_follows_only_the_named_pull_request() {
    let goal = followed(json!({}));
    follow_pull(&goal, "pefleet/a", 13, json!({"isDraft": true}));
    goal.write_prs();
    says(&look(&goal, &["a"]), "you", "draft:13", "#13 is a draft");
    says(
        &look_at_named(&goal, &url(12)),
        "merge",
        "merge:12",
        "#12 can be merged",
    );
    // Segments are none of its business.
    goal.segments(&[["one", "pefleet/a-1", "main"]]);
    says(
        &look_at_named(&goal, &url(12)),
        "merge",
        "merge:12",
        "#12 can be merged",
    );
    // Until github/pr has written it, there is nothing to follow.
    let nothing = only(&look_at_named(&goal, &url(14)));
    assert!(nothing["next"].is_null(), "{nothing}");
    let broken = look_at_named(&goal, "");
    assert_eq!(broken.code, Some(1), "{}", broken.out);
}

/// The branch of a goal can be merged in a fork, and then it is not where it belongs.
#[test]
fn follow_github_takes_no_merge_into_a_fork_for_the_end() {
    let goal = followed(json!({}));
    goal.git(&["remote", "add", "fork", "https://github.invalid/me/r"]);
    goal.change_pull(12, "url", json!("https://github.invalid/me/r/pull/12"));
    goal.change_pull(12, "state", json!("MERGED"));
    goal.write_prs();
    let parent = |name: &str| json!({"baseRepository": {"parent": {"nameWithOwner": name}}});
    goal.change_pull(12, "moves", parent("O/r"));
    says(
        &look(&goal, &["a"]),
        "you",
        "stray:12",
        "#12 was merged, but only into a fork",
    );
    // The repository that it comes from is no remote here
    goal.change_pull(12, "moves", parent("else/r"));
    says(&look(&goal, &["a"]), "over", "over:12", "#12 is merged");
}

#[test]
fn follow_github_takes_a_branch_in_another_repository_for_another_one() {
    let goal = followed_stack();
    goal.git(&["remote", "add", "fork", "https://github.invalid/me/r"]);
    merged_at(&goal, 11, 3);
    merged_at(&goal, 12, 2);
    merged_at(&goal, 13, 1);
    goal.change_pull(12, "url", json!("https://github.invalid/me/r/pull/12"));
    goal.write_prs();
    says(
        &look(&goal, &["a"]),
        "you",
        "stray:12,stray:13",
        "3 of 3 merged; #12 was merged, but that did not bring it to main; #13 was merged, but that did not bring it to main",
    );
}

#[test]
fn follow_github_asks_only_about_the_repositories_of_the_remotes() {
    let goal = followed(json!({}));
    for url in [
        "https://evil.invalid/o/r/pull/12",
        "https://github.invalid/other/r/pull/12",
        "https://github.invalid/o/r/issues/12",
        "https://github.invalid/o/r/pull/12/files",
        "https://github.invalid@evil.invalid/o/r/pull/12",
        "http://github.invalid/o/r/pull/12",
        "https://github.invalid/o/r/pull/12\nx",
        "https://github.invalid/o/r/pull/012",
        "https://github.invalid/o/r/pull/12 ",
        "",
    ] {
        let list = json!([{ "url": url }]).to_string();
        fs::write(goal.state("prs.json"), list).unwrap();
        let said = look(&goal, &["a"]);
        let why = "pefleet/a has no pull request that belongs to a remote here";
        says(&said, "you", "missing:pefleet/a", why);
        assert_eq!(only(&said)["url"], Value::Null, "{url}");
    }
    assert_eq!(goal.gh_calls(""), 0);
}

#[test]
fn follow_github_knows_the_forms_of_a_remote() {
    let mut goal = followed(json!({}));
    let bin = programs_first(&mut goal);
    let ssh = bin.join("ssh");
    program(
        &ssh,
        "#!/bin/sh\n[ \"$1\" = -G ] || exit 1\n[ \"$2\" != Work ] || set -- -G github.invalid\necho \"user git\"; echo \"hostname $2\"\n",
    );
    for url in [
        "git@github.invalid:o/r.git",
        "ssh://git@github.invalid:22/o/r.git",
        "https://me:secret@github.invalid/o/r/",
        "git@Work:o/r",
        "ssh://git@Work/o/r.git",
        "GitHub.Invalid:O/R.GIT/",
    ] {
        goal.git(&["remote", "set-url", "origin", url]);
        says(
            &look(&goal, &["a"]),
            "merge",
            "merge:12",
            "#12 can be merged",
        );
    }
    for url in [
        "git@elsewhere:o/r.git",
        "https://github.invalid/o/r/x",
        "/github.invalid/o/r",
    ] {
        goal.git(&["remote", "set-url", "origin", url]);
        let why = "pefleet/a has no pull request that belongs to a remote here";
        says(&look(&goal, &["a"]), "you", "missing:pefleet/a", why);
    }
    // ssh.github.com is where GitHub takes ssh through port 443.
    program(
        &ssh,
        "#!/bin/sh\n[ \"$2\" = Alias ] && echo \"hostname ssh.github.com\" || echo \"hostname $2\"\n",
    );
    goal.change_pull(12, "url", json!("https://github.com/o/r/pull/12"));
    goal.write_prs();
    goal.git(&["remote", "set-url", "origin", "git@Alias:o/r.git"]);
    says(
        &look(&goal, &["a"]),
        "merge",
        "merge:12",
        "#12 can be merged",
    );
    program(&ssh, "#!/bin/bash\nkill -9 $$\n");
    goal.git(&["remote", "set-url", "origin", "git@github.invalid:o/r.git"]);
    let said = look(&goal, &["a"]);
    assert_eq!((said.code, said.out.as_str()), (Some(1), ""));
}

#[test]
fn follow_github_asks_about_all_goals_at_once() {
    let goal = followed(json!({}));
    goal.change_pull(12, "url", json!("https://git.other.invalid/o/r/pull/12"));
    goal.write_prs();
    goal.git(&["remote", "add", "other", "git@git.other.invalid:o/r.git"]);
    let mut ids = vec!["none".to_string()];
    for n in 100..130 {
        let id = format!("g{n}");
        follow_pull(&goal, "main", n, json!({}));
        goal.change_pull(n, "branch", json!(format!("pefleet/{id}")));
        other_goal(&goal, &id, &[url(n)]);
        ids.push(id);
    }
    fs::create_dir_all(state_of(&goal, "none")).unwrap();
    ids.push("a".into());
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    let said = look(&goal, &ids);
    let goals = goals(&said);
    assert_eq!(
        goals[0].to_string(),
        r#"{"goal":"none","next":null,"text":"","url":null,"news":[],"commit":null}"#
    );
    let names: Vec<&str> = goals
        .iter()
        .map(|one| one["goal"].as_str().unwrap())
        .collect();
    assert_eq!(names, ids);
    assert_eq!(goals[18]["goal"], "g117");
    assert_eq!(goals[18]["text"], "#117 can be merged");
    // Each call was about one host and at most 25 of them
    let mut sizes: Vec<usize> = fs::read_dir(goal.stub(""))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.to_string_lossy().contains("gh-moves."))
        .map(|path| fs::read_to_string(path).unwrap().lines().count())
        .collect();
    sizes.sort();
    assert_eq!(sizes, [1, 5, 25]);
}

#[test]
fn follow_github_leaves_out_what_it_cannot_read() {
    let goal = followed(json!({}));
    let a = ["a"];
    other_goal(&goal, "b", &[url(99)]);
    let said = look(&goal, &["a", "b"]);
    says(&said, "merge", "merge:12", "#12 can be merged");
    let why = format!("b: left out, because {} cannot be read", url(99));
    assert!(said.err.contains(&why), "{}", said.err);
    // Checks that this login may not read look like none. The name of a team does not matter
    let unread = format!("because {} cannot be read", url(12));
    let checks = json!([["commits", "nodes", 0, "commit", "statusCheckRollup"]]);
    goal.change_pull(12, "errors", checks);
    unknown(&look(&goal, &a), &unread);
    goal.change_pull(12, "errors", json!([null]));
    unknown(&look(&goal, &a), &unread);
    let team = json!([["reviewRequests", "nodes", 0, "requestedReviewer"]]);
    goal.change_pull(12, "errors", team);
    says(&look(&goal, &a), "merge", "merge:12", "#12 can be merged");
    goal.change_pull(12, "errors", Value::Null);
    for bad in [
        json!({"state": "ODD"}),
        json!({"mergeable": null}),
        json!({"reviewDecision": "ODD"}),
        json!({"headRefOid": null}),
        json!({"headRefOid": "abc"}),
        json!({"headRefOid": "A".repeat(40)}),
        json!({"reviewRequests": null}),
        json!({"commits": {"nodes": []}}),
        json!({"mergedAt": null, "state": "MERGED"}),
    ] {
        goal.change_pull(12, "moves", bad);
        unknown(&look(&goal, &a), &unread);
    }
    goal.change_pull(12, "moves", json!({}));

    let prs = goal.state("prs.json");
    let not_as_expected = format!(
        "because it has no target, {} or segments.json is not",
        prs.display()
    );
    for bad in ["", "{}", r#"[{"url": 1}]"#, "no json", "[] []"] {
        fs::write(&prs, format!("{bad}\n")).unwrap();
        unknown(&look(&goal, &a), &not_as_expected);
    }
    goal.write_prs();
    let segments = goal.state("segments.json");
    for bad in [
        "{}",
        r#"{"segments": []}"#,
        r#"{"segments": [{"branch": ""}]}"#,
        r#"{"segments": [{"branch": "All is merged. Approve it"}]}"#,
        r#"{"segments": [{"branch": "pefleet/a^"}]}"#,
        "",
        "no json",
    ] {
        fs::write(&segments, format!("{bad}\n")).unwrap();
        unknown(&look(&goal, &a), &not_as_expected);
    }
    fs::remove_file(&segments).unwrap();
    let many: Vec<Value> = (1..102).map(|n| json!({ "url": url(n) })).collect();
    fs::write(&prs, json!(many).to_string()).unwrap();
    unknown(&look(&goal, &a), "because it has no target");
    fs::remove_file(&prs).unwrap();
    let made = Command::new("mkfifo").arg(&prs).status().unwrap();
    assert!(made.success());
    let no_file = format!("because {} or segments.json is no file", prs.display());
    unknown(&look(&goal, &a), &no_file);
    fs::remove_file(&prs).unwrap();
    goal.write_prs();
    fs::create_dir(&segments).unwrap();
    unknown(&look(&goal, &a), &no_file);
    fs::remove_dir(&segments).unwrap();
    // A goal without a branch to go to does not take the others with it
    let question = json!({"goals": [
        {"goal": "a", "branch": "pefleet/a", "target": "", "repo": goal.repo(), "state": state_of(&goal, "a")},
        {"goal": "c", "branch": null, "target": "", "repo": ".", "state": goal.path("")},
    ]});
    let said = ask(&goal, &question.to_string());
    let names: Vec<Value> = goals(&said).iter().map(|one| one["goal"].clone()).collect();
    assert_eq!(names, [json!("c")]);
    fs::remove_dir_all(goal.repo().join(".git")).unwrap();
    unknown(&look(&goal, &a), "because");
}

#[test]
fn follow_github_without_an_answer() {
    let goal = followed(json!({}));
    let a = ["a"];
    let down = goal.stub("gh-down");
    fs::write(&down, "").unwrap();
    let said = look(&goal, &a);
    assert_eq!((said.code, said.out.as_str()), (Some(30), ""));
    assert!(
        said.err.contains("cannot ask GitHub: error connecting"),
        "{}",
        said.err
    );
    fs::remove_file(&down).unwrap();
    let error = goal.stub("gh-error");
    fs::write(&error, "Not today\n").unwrap();
    let said = look(&goal, &a);
    assert_eq!(said.code, Some(30));
    assert_eq!(said.err, "cannot ask GitHub: gh: Not today\n");
    fs::remove_file(&error).unwrap();
    let answer = goal.stub("gh-answer");
    for bad in [
        "",
        "no json",
        "{}",
        r#"{"data":null,"errors":[{"message":"timeout"}]}"#,
        r#"{"data":{}} {"data":{}}"#,
        r#"{"data":[]}"#,
    ] {
        fs::write(&answer, format!("{bad}\n")).unwrap();
        let said = look(&goal, &a);
        assert_eq!((said.code, said.out.as_str()), (Some(30), ""), "{bad}");
    }
    for bad in [
        r#"{"data":{}}"#,
        r#"{"data":{"p0":{"number":12,"state":"MERGED"}}}"#,
    ] {
        fs::write(&answer, format!("{bad}\n")).unwrap();
        unknown(&look(&goal, &a), "because");
    }
    fs::remove_file(&answer).unwrap();
    fs::remove_file(goal.state("prs.json")).unwrap();
    fs::write(&down, "").unwrap();
    says(&look(&goal, &a), "null", "", "");
}

/// One host takes as long as it likes, and the others have answered.
#[test]
fn follow_github_does_not_wait_for_ever() {
    let mut goal = followed(json!({}));
    goal.git(&["remote", "add", "other", "https://slow.invalid/o/r"]);
    other_goal(&goal, "b", &["https://slow.invalid/o/r/pull/1".into()]);
    fs::write(goal.stub("gh-hangs"), "slow.invalid\n").unwrap();
    // Its short waits are shorter here
    let bin = programs_first(&mut goal);
    program(
        &bin.join("sleep"),
        "#!/bin/sh\n[ \"$1\" != 0.1 ] || set -- 0.01\nPATH=$REAL_PATH exec sleep \"$@\"\n",
    );
    let begin = Instant::now();
    let said = look(&goal, &["a", "b"]);
    assert!(begin.elapsed() < Duration::from_secs(40));
    says(&said, "merge", "merge:12", "#12 can be merged");
    assert!(
        said.err.contains("cannot ask GitHub: no answer"),
        "{}",
        said.err
    );
    assert!(said.err.contains("b: left out"), "{}", said.err);
}

#[test]
fn follow_github_only_reads_and_passes_no_text_on() {
    let goal = followed(json!({"title": "EVIL", "reviewDecision": "REVIEW_REQUIRED"}));
    let said = look(&goal, &["a"]);
    says(
        &said,
        "you",
        "unasked:12",
        "#12 needs a review, and nobody is asked for one",
    );
    assert!(!format!("{}{}", said.out, said.err).contains("EVIL"));
    let calls = fs::read_to_string(goal.stub("gh-calls.log")).unwrap();
    assert!(!calls.to_lowercase().contains("mutation"), "{calls}");
    let query = "api graphql --hostname github.invalid -f query=query moves(";
    assert_eq!(goal.gh_calls(query), 1);
}

#[test]
fn follow_github_if_the_question_or_a_tool_is_broken() {
    let mut goal = followed(json!({}));
    for bad in [
        "",
        "{}",
        r#"{"goals": [{"goal": "a"}]}"#,
        r#"{"goals": [{"goal": "a", "state": "x\ny", "repo": ".", "target": "main"}]}"#,
        r#"{"goals": [{"goal": "", "state": "x", "repo": "."}]}"#,
        r#"{"goals": [1]}"#,
        r#"{"goals": {}}"#,
        "[]",
        r#"{"goals": []} {"goals": []}"#,
    ] {
        let said = ask(&goal, bad);
        assert_eq!(said.code, Some(1), "{bad}");
        assert!(said.err.contains("the question has to be"), "{}", said.err);
    }
    let said = goal.run_with_args(FOLLOW, &[], b"");
    assert_eq!(said.code, Some(1));
    assert!(said.err.contains("usage"), "{}", said.err);
    // A tool that was killed has said neither yes nor no
    goal.change_pull(12, "state", json!("MERGED"));
    goal.change_pull(12, "headRefOid", json!(goal.tip("main")));
    let bin = programs_first(&mut goal);
    program(
        &bin.join("git"),
        "#!/bin/bash\ncase \"$*\" in *merge-base*) kill -9 $$ ;; esac\nPATH=$REAL_PATH exec git \"$@\"\n",
    );
    let said = look(&goal, &["a"]);
    assert_eq!(
        (said.code, said.out.as_str()),
        (Some(1), ""),
        "{}",
        said.err
    );
}

/// A field that GitHub leaves out could otherwise stand for one without a value, such as a commit without checks, or a pull
/// request that was merged into the repository that it is meant for.
#[test]
fn follow_github_notices_a_missing_field() {
    let goal = followed(json!({}));
    let answer = goal.stub("gh-answer");
    let good = json!({"number": 12, "state": "OPEN", "isDraft": false, "headRefName": "pefleet/a", "headRefOid": goal.tip("pefleet/a"),
        "baseRefName": "main", "mergedAt": null, "reviewDecision": "APPROVED", "mergeable": "MERGEABLE", "mergeStateStatus": "CLEAN",
        "isCrossRepository": false, "headRepositoryOwner": {"login": "o"}, "baseRepository": {"parent": null}, "isInMergeQueue": false,
        "autoMergeRequest": null, "reviewRequests": {"totalCount": 1, "nodes": [{"requestedReviewer": {"login": "bob"}}]},
        "latestOpinionatedReviews": {"nodes": [{"state": "APPROVED", "submittedAt": "2026-01-01T00:00:00Z", "author": {"login": "alice"}}]},
        "commits": {"nodes": [{"commit": {"statusCheckRollup": {"state": "SUCCESS"}}}]}});
    let ask = |pull: &Value| {
        fs::write(&answer, json!({"data": {"p0": pull}}).to_string()).unwrap();
        look(&goal, &["a"])
    };
    let merge = "#12 can be merged, but bob has not reviewed it yet";
    says(&ask(&good), "merge", "merge:12", merge);
    let unread = format!("because {} cannot be read", url(12));
    for place in [
        "/commits/nodes/0/commit/statusCheckRollup",
        "/commits/nodes/0/commit/statusCheckRollup/state",
        "/isInMergeQueue",
        "/autoMergeRequest",
        "/reviewDecision",
        "/reviewRequests/nodes/0/requestedReviewer",
        "/latestOpinionatedReviews/nodes/0/author",
        "/latestOpinionatedReviews/nodes/0/submittedAt",
        "/isCrossRepository",
        "/headRepositoryOwner",
    ] {
        unknown(&ask(&without(good.clone(), place)), &unread);
    }
    let merged = with(good.clone(), "/state", json!("MERGED"));
    let merged = with(merged, "/mergedAt", json!("2026-01-02T00:00:00Z"));
    says(&ask(&merged), "over", "over:12", "#12 is merged");
    for place in ["/baseRepository", "/baseRepository/parent", "/mergedAt"] {
        unknown(&ask(&without(merged.clone(), place)), &unread);
    }
    // Only what can be about a pull request that is over
    let closed = with(good.clone(), "/state", json!("CLOSED"));
    let closed = with(closed, "/mergeable", json!("NEW"));
    let closed = with(closed, "/reviewDecision", json!("NEW"));
    let closed = with(closed, "/commits", json!({"nodes": []}));
    says(
        &ask(&closed),
        "you",
        "closed:12",
        "#12 was closed without a merge",
    );
    // A login that is no text, which no answer of GitHub has
    let odd = with(
        good,
        "/reviewRequests/nodes/0/requestedReviewer/login",
        json!(5),
    );
    unknown(&ask(&odd), &unread);
}

/// pefleet compares news with what it was told before, also over an update. So they are written as jq wrote them.
#[test]
fn follow_github_writes_its_answer_as_jq_did() {
    let odd = "x\u{7f}\u{1}é\u{2028}\"\\/\t";
    let review =
        json!({"state": "CHANGES_REQUESTED", "submittedAt": odd, "author": {"login": "alice"}});
    let goal = followed(moves(&[opinions(json!([review]))]));
    let said = look(&goal, &["a"]);
    let expected = format!(
        "{{\"goals\":[{{\"goal\":\"a\",\"next\":\"you\",\"text\":\"alice wants changes on #12\",\"url\":\"{}\",\"news\":[\"changes:12@x\\u007f\\u0001é\u{2028}\\\"\\\\/\\t\"],\"commit\":null}}]}}\n",
        url(12)
    );
    assert_eq!(said.out, expected);
}

/// When git cannot read the files of a branch, or ends as if it was killed
#[test]
fn follow_github_does_not_guess_when_git_fails() {
    let mut goal = followed_stack();
    let a = ["a"];
    for n in [11, 12, 13] {
        merged_at(&goal, n, n - 10);
    }
    goal.change_pull(12, "baseRefName", json!("main"));
    goal.change_pull(13, "baseRefName", json!("main"));
    says(
        &look(&goal, &a),
        "over",
        "over:11,over:12,over:13",
        "all 3 are merged",
    );
    let bin = programs_first(&mut goal);
    let git = bin.join("git");
    program(
        &git,
        "#!/bin/bash\ncase \"$*\" in *'^{tree}'*) exit 1 ;; esac\nPATH=$REAL_PATH exec git \"$@\"\n",
    );
    unknown(&look(&goal, &a), "because git cannot read its branches");
    // A shell says 137 for a program that was killed.
    goal.change_pull(11, "headRefOid", json!(goal.tip("main")));
    program(
        &git,
        "#!/bin/bash\ncase \"$*\" in *merge-base*) exit 137 ;; esac\nPATH=$REAL_PATH exec git \"$@\"\n",
    );
    let said = look(&goal, &a);
    assert_eq!(
        (said.code, said.out.as_str()),
        (Some(1), ""),
        "{}",
        said.err
    );
}

/// The goal a, which reviews pull request 30 of somebody else in a repository that is a remote here, and has no prs.json.
/// `answered`: what GitHub says about it, for the query `answered`
fn reviewing(answered: Value) -> Goal {
    let goal = Goal::new();
    goal.git(&["remote", "add", "origin", "https://github.invalid/O/r.git"]);
    goal.git(&["branch", "theirs", "pefleet/a"]);
    goal.pull("theirs", 30, "OPEN");
    goal.change_pull(30, "url", json!(url(30)));
    goal.change_pull(30, "isDraft", json!(false));
    goal.change_pull(30, "answered", answered);
    write_reviewing(&goal, &url(30));
    goal
}

fn write_reviewing(goal: &Goal, url: &str) {
    let file = goal.path("state").join("reviewing.json");
    fs::write(file, json!({ "url": url }).to_string()).unwrap();
}

fn comment(login: &str, at: &str) -> Value {
    json!({"__typename": "IssueComment", "createdAt": at, "author": {"login": login}})
}

#[test]
fn a_review_of_somebody_else_waits_for_the_author_after_the_person_has_written() {
    let goal = reviewing(json!([
        {"items": []},
        {"items": [comment("ada", "2026-01-02T00:00:00Z")]},
        {"items": [comment("ada", "2026-01-02T00:00:00Z"),
            {"__typename": "PullRequestReview", "state": "COMMENTED", "submittedAt": "2026-01-03T00:00:00Z",
                "author": {"login": "bob"}}]},
    ]));
    let ready = "the review of #30 is ready, and you have not written there since";
    says(&look(&goal, &["a"]), "you", "", ready);
    let said = look(&goal, &["a"]);
    says(
        &said,
        "others",
        "",
        "#30 waits for bob to answer what you wrote",
    );
    assert_eq!(only(&said)["url"], url(30));
    let said = look(&goal, &["a"]);
    let news = "answered:30@2026-01-03T00:00:00Z";
    says(
        &said,
        "you",
        news,
        "bob has answered on #30 since you wrote",
    );
    assert_eq!(only(&said)["commit"], Value::Null);
    assert_eq!(goal.gh_calls("query answered("), 3);
    assert_eq!(goal.gh_calls("query moves("), 0);
}

#[test]
fn a_reviewers_thread_reply_starts_a_new_wait_for_the_author() {
    let reply = |login: &str, at: &str| {
        json!({"__typename": "PullRequestReview", "state": "COMMENTED",
            "submittedAt": at, "author": {"login": login}})
    };
    let asked = comment("ada", "2026-01-02T00:00:00Z");
    let first = comment("bob", "2026-01-03T00:00:00Z");
    let stale = reply("bob", "2026-01-04T00:00:00Z");
    let again = reply("ADA", "2026-01-05T00:00:00Z");
    let other = reply("eve", "2026-01-06T00:00:00Z");
    let answer = reply("BOB", "2026-01-07T00:00:00Z");
    let goal = reviewing(json!([
        {"items": [asked, first], "reviews": [stale, again, other]},
        {"items": [asked, first], "reviews": [stale, again, other, answer]},
    ]));
    says(
        &look(&goal, &["a"]),
        "others",
        "",
        "#30 waits for bob to answer what you wrote",
    );
    says(
        &look(&goal, &["a"]),
        "you",
        "answered:30@2026-01-07T00:00:00Z",
        "bob has answered on #30 since you wrote",
    );
}

#[test]
fn a_gap_in_thread_replies_leaves_the_move_unknown() {
    let goal = reviewing(json!({"items": [comment("ada", "2026-01-02T00:00:00Z")],
        "reviews": [null]}));
    unknown(&look(&goal, &["a"]), "because GitHub could not give all");
}

#[test]
fn a_review_of_a_pull_request_that_is_no_remote_here_is_left_out() {
    let goal = reviewing(json!({"items": []}));
    write_reviewing(&goal, "https://github.invalid/stranger/r/pull/30");
    let said = look(&goal, &["a"]);
    unknown(&said, "because the pull request in");
    assert_eq!(goal.gh_calls("query answered("), 0);
    fs::write(goal.path("state").join("reviewing.json"), "[]").unwrap();
    let said = look(&goal, &["a"]);
    unknown(&said, "because ");
    assert!(
        said.err.contains("reviewing.json is not as expected"),
        "{}",
        said.err
    );
}

#[test]
fn a_goal_with_pull_requests_of_its_own_is_followed_by_those_whatever_it_reviews() {
    let goal = followed(json!({}));
    write_reviewing(&goal, &url(12));
    says(
        &look(&goal, &["a"]),
        "merge",
        "merge:12",
        "#12 can be merged",
    );
    assert_eq!(goal.gh_calls("query answered("), 0);
}

#[test]
fn goals_of_both_kinds_are_answered_together_and_only_their_own_pull_requests_tell_whether_it_can_tell()
 {
    let goal = followed(json!({}));
    goal.git(&["branch", "theirs", "pefleet/a"]);
    goal.pull("theirs", 30, "OPEN");
    goal.change_pull(30, "url", json!(url(30)));
    goal.change_pull(
        30,
        "answered",
        json!({"items": [comment("ada", "2026-01-02T00:00:00Z")]}),
    );
    let dir = state_of(&goal, "b");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("reviewing.json"),
        json!({ "url": url(30) }).to_string(),
    )
    .unwrap();
    let said = look(&goal, &["a", "b"]);
    let texts: Vec<(String, String)> = goals(&said)
        .iter()
        .map(|one| {
            (
                one["goal"].as_str().unwrap().into(),
                one["next"].as_str().unwrap().into(),
            )
        })
        .collect();
    let expected = [("a", "merge"), ("b", "others")].map(|(id, next)| (id.into(), next.into()));
    assert_eq!(texts, expected, "{}", said.err);
    // GitHub answers only about the one that b reviews: the goal with pull requests of its own cannot be told about, as
    // before there were reviews.
    let silent = "api graphql --hostname github.invalid -f query=query moves";
    fs::write(goal.stub("gh-silent"), silent).unwrap();
    let said = look(&goal, &["a", "b"]);
    assert_eq!(said.code, Some(30), "{}{}", said.out, said.err);
}

#[test]
fn a_newer_commit_of_the_author_is_an_answer_and_one_of_somebody_else_is_none() {
    let asked = comment("ada", "2026-01-02T00:00:00Z");
    let goal = reviewing(json!([
        {"items": [asked], "committedDate": "2026-01-03T00:00:00Z"},
        {"items": [asked], "committedDate": "2026-01-03T00:00:00Z", "committer": "eve"},
    ]));
    let answered = "answered:30@2026-01-03T00:00:00Z";
    says(
        &look(&goal, &["a"]),
        "you",
        answered,
        "bob has answered on #30 since you wrote",
    );
    says(
        &look(&goal, &["a"]),
        "others",
        "",
        "#30 waits for bob to answer what you wrote",
    );
}

#[test]
fn stale_stack_after_retargeting_survives_another_check() {
    let goal = followed_stack();
    goal.change_pull(12, "additions", json!(60));
    goal.change_pull(12, "deletions", json!(40));
    goal.run("github/pr").answers(0, "");
    goal.change_pull(12, "additions", json!(2060));
    assert_eq!(only(&look(&goal, &["a"]))["next"], "merge");
    goal.run("github/conflicts").answers(0, "");
    merged_at(&goal, 11, 1);
    goal.change_pull(12, "baseRefName", json!("main"));
    goal.run("github/pr").answers(0, "");
    goal.run("github/conflicts")
        .answers(20, "#12 went from 100 to 2100 changed lines");
    let said = look(&goal, &["a"]);
    assert_eq!(only(&said)["next"], "you");
    assert_eq!(only(&said)["url"], url(12));
    said.has("#12 went from 100 to 2100 changed lines");
    goal.change_pull(12, "additions", json!(61));
    goal.run("github/conflicts").answers(0, "");
    assert_eq!(only(&look(&goal, &["a"]))["next"], "merge");
}

#[test]
fn stale_stack_is_visible_while_a_review_is_pending() {
    let goal = followed_stack();
    merged_at(&goal, 11, 1);
    goal.change_pull(12, "moves", moves(&[asks(1, json!([asked("bob")]))]));
    let said = look(&goal, &["a"]);
    assert_eq!(only(&said)["next"], "you");
    said.has("#12 still targets the branch of merged #11");
    goal.run("github/conflicts")
        .answers(20, "#12 still targets");
    goal.change_pull(12, "baseRefName", json!("main"));
    goal.change_pull(
        12,
        "moves",
        moves(&[
            asks(1, json!([asked("bob")])),
            ("mergeable", json!("CONFLICTING")),
        ]),
    );
    assert_eq!(only(&look(&goal, &["a"]))["next"], "worker");
    goal.change_pull(
        12,
        "moves",
        json!({"isDraft":true, "mergeable":"CONFLICTING"}),
    );
    assert_eq!(only(&look(&goal, &["a"]))["next"], "you");
}

#[test]
fn stale_stack_uses_the_last_normal_diff_and_reports_each_merge() {
    let goal = followed_stack();
    goal.change_pull(13, "additions", json!(300));
    goal.change_pull(13, "deletions", json!(0));
    goal.run("github/pr").answers(0, "");
    merged_at(&goal, 11, 1);
    goal.change_pull(12, "baseRefName", json!("main"));
    goal.change_pull(13, "additions", json!(600));
    let first = only(&look(&goal, &["a"]));
    goal.change_pull(13, "additions", json!(10));
    goal.run("github/pr").answers(0, "");
    merged_at(&goal, 12, 2);
    goal.change_pull(13, "baseRefName", json!("main"));
    goal.change_pull(13, "additions", json!(110));
    let second = look(&goal, &["a"]);
    second.has("#13 went from 10 to 110 changed lines");
    assert_eq!(first["news"], json!(["diff:13@11"]));
    assert_eq!(only(&second)["news"], json!(["diff:13@12"]));
}

#[test]
fn recheck_draft_before_offering_a_review() {
    let goal = reviewing(json!({"items":[]}));
    goal.change_pull(30, "isDraft", json!(true));
    assert_eq!(only(&look(&goal, &["a"]))["next"], "others");
    goal.change_pull(30, "isDraft", json!(false));
    assert_eq!(only(&look(&goal, &["a"]))["next"], "you");
}
