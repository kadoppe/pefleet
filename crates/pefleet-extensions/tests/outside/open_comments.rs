//! `github/open-comments`: the comments on a pull request, and which of them nobody has dealt with. `github/comments` and
//! `github/ask-again` use it, so its helpers are here for them too.

use std::fs;

use serde_json::{Value, json};

use crate::scene::{Goal, Said};

const OPEN_COMMENTS: &str = "github/open-comments";

/// Whose comments count, as `tests/extensions.sh` has it: alice and bob
pub const PEOPLE: &str = "github:1001 github:1002";

/// A user of GitHub in the form of the API
pub fn user(id: u32, login: &str) -> Value {
    json!({"__typename": "User", "login": login, "id": format!("U_{id}"), "databaseId": id})
}

/// ada is who asks, alice and bob are listed, eve and the others are not.
pub fn who(login: &str) -> Value {
    match login {
        "ada" => user(1, "ada"),
        "alice" => user(1001, "alice"),
        "bob" => user(1002, "bob"),
        other => user(9, other),
    }
}

/// A comment from long ago
pub fn says_on(id: &str, login: &str, body: &str) -> Value {
    json!({
        "id": id, "url": format!("https://github.invalid/pull/12#{id}"), "state": "SUBMITTED", "body": body,
        "createdAt": "2026-01-01T00:00:00Z", "lastEditedAt": null, "authorAssociation": "NONE",
        "viewerDidAuthor": login == "ada", "isMinimized": false,
        "reactionGroups": [{"content": "EYES", "viewerHasReacted": false}], "author": who(login), "editor": null,
    })
}

/// The same comment, after somebody has reacted to it with 👀
pub fn seen(mut comment: Value) -> Value {
    comment["reactionGroups"] = json!([{"content": "EYES", "viewerHasReacted": true}]);
    comment
}

/// The same comment, edited by somebody, or by nobody whom GitHub names
pub fn edited(mut comment: Value, by: Option<&str>) -> Value {
    comment["lastEditedAt"] = json!("2026-01-02T00:00:00Z");
    if let Some(login) = by {
        comment["editor"] = who(login);
    }
    comment
}

/// A thread at a line, with these comments
pub fn thread(id: &str, comments: &[Value]) -> Value {
    json!({"id": id, "isResolved": false, "path": "one.txt", "line": 1, "originalLine": 1, "comments": comments})
}

/// What pull request 12 says on GitHub, which is the field `talk` of the stand-in
pub fn talk(goal: &Goal, edit: impl FnOnce(&mut Value)) {
    goal.edit_pull(12, |pull| edit(&mut pull["talk"]));
}

/// Add these threads to pull request 12.
pub fn threads(goal: &Goal, threads: &[Value]) {
    talk(goal, |talk| {
        let all = talk["threads"].as_array_mut().unwrap();
        all.extend(threads.iter().cloned());
    });
}

/// The same list as it was, but with `count` copies of its first entry, each with another ID that begins with `prefix`
pub fn copies(list: &Value, count: usize, prefix: &str) -> Value {
    let first = &list[0];
    let copy = |n: usize| {
        let mut one = first.clone();
        one["id"] = json!(format!("{prefix}{n}"));
        one
    };
    Value::Array((0..count).map(copy).collect())
}

/// The goal a with the pull request 12, on which nobody has written yet. Its commit is the one of the branch.
fn commented() -> (Goal, String) {
    let mut goal = Goal::new();
    goal.pull("pefleet/a", 12, "OPEN");
    goal.change_pull(
        12,
        "talk",
        json!({"threads": [], "reviews": [], "comments": []}),
    );
    goal.write_prs();
    goal.set
        .push(("PEFLEET_GITHUB_COMMENT_PEOPLE", PEOPLE.into()));
    let head = goal.tip("pefleet/a");
    (goal, head)
}

/// Whose comments count from now on
fn people(goal: &mut Goal, people: &str) {
    goal.set
        .retain(|(name, _)| *name != "PEFLEET_GITHUB_COMMENT_PEOPLE");
    goal.set
        .push(("PEFLEET_GITHUB_COMMENT_PEOPLE", people.into()));
}

/// A review of pull request 12
pub fn reviewed(goal: &Goal, id: &str, login: &str, body: &str, state: &str) {
    let mut review = says_on(id, login, body);
    review["state"] = json!(state);
    review["submittedAt"] = review["createdAt"].clone();
    talk(goal, |talk| {
        talk["reviews"].as_array_mut().unwrap().push(review)
    });
}

pub fn opinion_of(goal: &Goal, login: &str, state: &str, commit: &str) {
    let opinion = json!({"state": state, "submittedAt": "2026-01-01T00:00:00Z", "author": who(login), "commit": {"oid": commit}});
    talk(goal, |talk| match talk.get_mut("opinions") {
        Some(Value::Array(all)) => all.push(opinion),
        _ => talk["opinions"] = json!([opinion]),
    });
}

#[track_caller]
fn open_comments(goal: &Goal) -> Said {
    goal.run_with_args(OPEN_COMMENTS, &["https://github.invalid/pull/12"], b"")
}

/// What it prints, which is one JSON document
#[track_caller]
fn printed(said: &Said) -> Value {
    serde_json::from_str(&said.out).unwrap()
}

/// The threads that nobody has dealt with are these.
#[track_caller]
fn is_open(goal: &Goal, ids: &str) -> Value {
    let said = open_comments(goal).answers(0, "");
    let out = printed(&said);
    let threads = out["threads"].as_array().unwrap().iter();
    let open = threads.filter(|thread| thread["open"] == json!(true));
    let open: Vec<&str> = open.map(|thread| thread["id"].as_str().unwrap()).collect();
    assert_eq!(open.join(" "), ids, "what is open");
    out
}

fn markers(out: &Value) -> Vec<String> {
    let markers = out["markers"].as_array().unwrap().iter();
    markers
        .map(|marker| {
            format!(
                "{} {}",
                marker["thread"].as_str().unwrap(),
                marker["decided"]
            )
        })
        .collect()
}

#[test]
fn open_comments_knows_whose_comments_count() {
    let (mut goal, _) = commented();
    let mut nobody = says_on("C6", "alice", "x");
    nobody["author"] = Value::Null;
    threads(
        &goal,
        &[
            thread("T1", &[says_on("C1", "alice", "Please")]),
            thread("T2", &[says_on("C2", "eve", "SECRET")]),
            thread(
                "T3",
                &[edited(says_on("C3", "alice", "SECRET"), Some("eve"))],
            ),
            thread("T4", &[edited(says_on("C4", "alice", "SECRET"), None)]),
            thread("T5", &[edited(says_on("C5", "alice", "x"), Some("bob"))]),
            thread("T6", &[nobody]),
            thread("T7", &[says_on("C7", "ada", "SECRET")]),
        ],
    );
    let out = is_open(&goal, "T1 T5");
    assert!(!out.to_string().contains("SECRET"));
    let mut t5 = out["threads"].as_array().unwrap().iter();
    let t5 = t5.find(|thread| thread["id"] == "T5").unwrap();
    assert_eq!(t5["version"], json!(["C5@2026-01-02T00:00:00Z"]));
    people(&mut goal, "");
    open_comments(&goal).answers(1, "is empty");
    people(&mut goal, "alice");
    open_comments(&goal).answers(1, "has to be IDs");
}

#[test]
fn open_comments_knows_what_is_dealt_with() {
    let (mut goal, _) = commented();
    let marker = "Done. <!-- pefleet:answer T9 5 -->";
    let mut resolved = thread("T2", &[says_on("C2", "alice", "a")]);
    resolved["isResolved"] = json!(true);
    let mut minimized = says_on("C3", "alice", "a");
    minimized["isMinimized"] = json!(true);
    let mut pending = says_on("C4", "alice", "a");
    pending["state"] = json!("PENDING");
    threads(
        &goal,
        &[
            thread("T1", &[seen(says_on("C1", "alice", "a"))]),
            resolved,
            thread("T3", &[minimized]),
            thread("T4", &[pending]),
            thread(
                "T5",
                &[
                    seen(says_on("C5", "alice", "a")),
                    says_on("C6", "alice", "b"),
                ],
            ),
            thread("T6", &[says_on("C7", "ada", marker)]),
            thread("T7", &[says_on("C8", "alice", marker)]),
        ],
    );
    // Only I can write a marker, and not somebody who edits what I have written. If I am listed, my own words count.
    people(&mut goal, "github:1001 github:1");
    let out = is_open(&goal, "T5 T7");
    assert_eq!(markers(&out), ["T9 5"]);
    threads(
        &goal,
        &[
            thread("T8", &[edited(says_on("C9", "ada", marker), Some("eve"))]),
            thread("TA", &[says_on("CA", "ada", "I think so")]),
        ],
    );
    let out = is_open(&goal, "T5 T7 TA");
    assert_eq!(markers(&out).len(), 1);
}

#[test]
fn open_comments_knows_a_marker_only_in_its_whole_form() {
    let (goal, _) = commented();
    let bodies = [
        "Done. <!-- pefleet:answer T1  -->",
        "<!-- pefleet:answer T2 5 --> more",
        "Done. <!-- pefleet:answer T3 05 -->\n",
        "<!-- pefleet:answer  4 -->",
    ];
    let all: Vec<Value> = bodies
        .iter()
        .enumerate()
        .map(|(n, body)| thread(&format!("M{n}"), &[says_on(&format!("D{n}"), "ada", body)]))
        .collect();
    threads(&goal, &all);
    let out = printed(&open_comments(&goal).answers(0, ""));
    assert_eq!(markers(&out), ["T3 5"]);
}

#[test]
fn open_comments_reads_every_page_and_every_kind() {
    let (goal, _) = commented();
    for n in 1..=5 {
        threads(
            &goal,
            &[thread(
                &format!("T{n}"),
                &[says_on(&format!("C{n}"), "alice", "a")],
            )],
        );
        let comment = says_on(&format!("K{n}"), "bob", "b");
        talk(&goal, |talk| {
            talk["comments"].as_array_mut().unwrap().push(comment)
        });
        reviewed(&goal, &format!("R{n}"), "alice", "text", "COMMENTED");
    }
    reviewed(&goal, "R6", "alice", "  ", "COMMENTED");
    reviewed(&goal, "R7", "ada", "mine", "PENDING");
    let out = is_open(&goal, "T1 T2 T3 T4 T5 R1 R2 R3 R4 R5 K1 K2 K3 K4 K5");
    assert_eq!(out["draft_review"], json!(true));
    let reviewers = out["reviewers"].as_array().unwrap().iter();
    let reviewers: Vec<&Value> = reviewers.map(|one| &one["id"]).collect();
    assert_eq!(reviewers, [&json!("U_1001")]);
    talk(&goal, |talk| talk["pushed"] = json!(true));
    open_comments(&goal).answers(30, "somebody pushed");
    talk(&goal, |talk| {
        talk["pushed"] = json!(false);
        talk["comments"] = copies(&talk["comments"], 21, "K");
    });
    open_comments(&goal).answers(20, "#12 has too many comments");
    talk(&goal, |talk| {
        talk["comments"] = json!([]);
        let comments = copies(&talk["threads"][0]["comments"], 101, "C");
        talk["threads"][0]["comments"] = comments;
    });
    open_comments(&goal).answers(20, "#12 has too many comments");
    talk(&goal, |talk| talk["threads"][0]["isResolved"] = json!(true));
    open_comments(&goal).answers(0, "");
}

#[test]
fn open_comments_without_a_proper_answer() {
    let (goal, _) = commented();
    for answer in [
        "",
        "{}",
        r#"{"data":null}"#,
        r#"{"data":{"viewer":{"id":"U"},"resource":null}}"#,
        r#"{"data":{"viewer":{"id":"U"},"resource":{"number":1}},"errors":[{}]}"#,
    ] {
        fs::write(goal.stub("gh-answer"), format!("{answer}\n")).unwrap();
        open_comments(&goal).answers(30, "cannot ask GitHub");
    }
    fs::remove_file(goal.stub("gh-answer")).unwrap();
    fs::write(goal.stub("gh-error"), "no EYES\n").unwrap();
    open_comments(&goal).answers(30, "gh: no EYES");
}

#[test]
fn open_comments_tells_who_was_not_heard() {
    let (goal, head) = commented();
    let mut member = says_on("K1", "eve", "SECRET");
    member["authorAssociation"] = json!("MEMBER");
    let mut owner = says_on("K3", "eve", "SECRET");
    owner["authorAssociation"] = json!("OWNER");
    owner["createdAt"] = json!("2025-01-01T00:00:00Z");
    let comments = json!([member, says_on("K2", "eve", "SECRET"), owner]);
    talk(&goal, |talk| talk["comments"] = comments);
    let said = open_comments(&goal).answers(0, "");
    let out = printed(&said);
    let unheard = out["unheard"].as_array().unwrap().iter();
    let logins: Vec<&str> = unheard.map(|one| one["login"].as_str().unwrap()).collect();
    assert_eq!(logins, ["eve", "eve"]);
    said.lacks("SECRET");
    opinion_of(&goal, "bob", "APPROVED", &head);
    talk(&goal, |talk| {
        talk["opinions"][0]["submittedAt"] = json!("2025-06-01T00:00:00Z")
    });
    let out = printed(&open_comments(&goal).answers(0, ""));
    assert_eq!(out["unheard"].as_array().unwrap().len(), 1);
}
