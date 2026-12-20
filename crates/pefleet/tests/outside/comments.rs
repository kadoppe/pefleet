//! Comments on a pull request, from GitHub to the card of the person and back. The many small cases are in
//! `crates/pefleet-extensions`, with a stand-in for `pefleet card`. Here it is the real one.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

use crate::common::pty::Pty;
use crate::common::{root, write};
use crate::scene::{Daemon, Scene, play_on_one_terminal};

const THREAD: &str = "T1";

/// What people write has tabs, blanks at the ends, blank lines and other scripts, and can be longer than a card. The card has
/// to come back as it was written, or pefleet takes it for another one and posts nothing.
fn ugly_comment() -> String {
    let long = "\u{540d}\u{524d}\u{3092}\u{5909}\u{3048}\u{3066} ".repeat(800);
    format!(
        "  Please rename it  \r\n\r\n\n\n\tlet a = 1;\t\n\u{200b}\u{1f469}\u{200d}\u{1f4bb} e\u{301}\n{long}\n\n  \n"
    )
}

/// The goal `a` is at its gate with the pull request 12, and alice, who has reviewed it, asks for another name there.
fn commented(s: &mut Scene) {
    s.repository();
    s.set("PEFLEET_WATCH_SECS", "0");
    s.set("PEFLEET_GITHUB_RETRY_SECS", "0");
    s.set("PEFLEET_GITHUB_COMMENT_PEOPLE", "github:1001");
    let gh = root().join("tests/fake-gh");
    s.set("PEFLEET_GH", gh.to_str().unwrap());
    // They need the next version, and this one does not call itself that yet.
    for name in ["github/comments", "github/answers"] {
        let text = fs::read_to_string(root().join("extensions").join(name)).unwrap();
        s.extension_as_it_is(name, &text.replace("pefleet>=0.14", ""));
    }
    s.steps(&json!([
        {"name": "pr", "prompt": "P", "push": true, "checks": ["github/pr"]},
        {"name": "await-review", "type": "gate", "watch": ["github/comments"], "watch_checks": ["github/answers", "github/pr"]}
    ]));
    s.run("add a A --steps-file steps.json");
    s.behave("a", "commit:one.txt");
    s.run("tick");
    s.pull("pefleet/a", 12, "OPEN");
    s.run("tick");
    assert_eq!(s.status("a"), "gate", "{}", s.log());

    let alice = json!({"__typename": "User", "login": "alice", "id": "U_1001", "databaseId": 1001});
    let said = |id: &str, body: &str| {
        json!({
            "id": id, "url": format!("https://github.invalid/pull/12#{id}"), "state": "SUBMITTED", "body": body,
            "createdAt": "2026-01-01T00:00:00Z", "submittedAt": "2026-01-01T00:00:00Z", "lastEditedAt": null,
            "authorAssociation": "MEMBER", "viewerDidAuthor": false, "isMinimized": false, "reactionGroups": [],
            "author": alice, "editor": null,
        })
    };
    let talk = json!({
        "threads": [{"id": THREAD, "isResolved": false, "path": "one.txt", "line": 1, "originalLine": 1,
            "comments": [said("C1", &ugly_comment())]}],
        "reviews": [said("R1", "")], "comments": [],
    });
    s.change_pull(12, "talk", talk);
}

fn proposal() -> Value {
    json!({
        "id": THREAD, "do": "change", "why": "The name is wrong.", "change": "Rename it in one.txt, 1 line.",
        "replies": {"change": "Renamed.", "answer": "The name stays."}, "unsure": "Nothing.",
    })
}

/// The next errand begins, and the worker writes this and ends it. If it is told to commit, that is on GitHub then.
#[track_caller]
fn errand(s: &mut Scene, asked: &str, file: &str, entry: impl FnOnce(&Scene) -> Value) {
    s.behave("a", "working");
    s.run("tick");
    let request = s.last_request("a");
    assert!(request.contains(asked), "{request}\n{}", s.log());
    assert!(!request.contains("rename"), "{request}");
    let entry = entry(s);
    let entries = json!({"threads": [entry]});
    write(&s.goal_dir("a").join(file), &entries.to_string());
    s.change_pull(12, "headRefOid", json!(s.tip("pefleet/a")));
    s.finish("a");
    s.run("tick");
    let errands = s.goal("a")["errands"].clone();
    let last = errands.as_array().unwrap().last().unwrap();
    assert_eq!(last["result"], "done", "{errands}\n{}", s.log());
}

fn proposes(s: &mut Scene) {
    errand(s, "Propose what to do", "pr-proposals.json", |_| proposal());
    assert_eq!(changes(s), "");
}

fn commit(s: &Scene) -> String {
    let worktree = s.worktree("a");
    s.git(&format!(
        "-C {} commit -q --allow-empty -m renamed",
        worktree.display()
    ));
    s.tip("pefleet/a")
}

/// The mutations that have reached GitHub
fn changes(s: &Scene) -> String {
    let changes = fs::read_to_string(s.stage.stub.join("gh-changes.log")).unwrap_or_default();
    changes
        .lines()
        .map(|line| line.trim_start_matches("mutation "))
        .collect::<Vec<_>>()
        .join(" ")
}

/// What was posted, and all else that was sent with a mutation
fn sent(s: &Scene) -> String {
    fs::read_to_string(s.stage.stub.join("gh-input.log")).unwrap_or_default()
}

/// The inbox with the card in front. The goal itself is at its gate too.
fn inbox(s: &Scene, title: &str) -> (Pty, Daemon) {
    let (mut view, inbox) = s.view("inbox");
    view.wait_until_it_shows(" pr12-");
    view.keys.write_all(b"j").unwrap();
    view.wait_until_it_shows(title);
    view.wait_until_it_shows("y as 1");
    (view, inbox)
}

/// Send this once a person could have seen what the keys are for now.
fn send_later(view: &mut Pty, keys: &str) {
    thread::sleep(Duration::from_millis(500));
    view.keys.write_all(keys.as_bytes()).unwrap();
}

/// Wait until the answer is in the card, and go back to it: the goal waits too, so it is chosen now.
fn is_sent(view: &mut Pty) {
    view.wait_until_it_shows("u takes it back.");
    view.keys.write_all(b"j").unwrap();
    view.wait_until_it_shows("Nobody reads this: no daemon is running.");
}

fn picks(view: &mut Pty, key: &str, asks: &str) {
    send_later(view, key);
    view.wait_until_it_shows(asks);
    send_later(view, "\r");
    is_sent(view);
}

/// The report on the card that was closed last
fn report(s: &Scene) -> String {
    let closed = s.stage.dir.join("state/cards/closed");
    let files = fs::read_dir(Path::new(&closed)).into_iter().flatten();
    files
        .map(|file| fs::read_to_string(file.unwrap().path()).unwrap())
        .collect()
}

#[test]
fn a_comment_becomes_a_change_and_a_reply_after_the_person_has_agreed() {
    play_on_one_terminal(|s| {
        commented(s);
        proposes(s);
        s.run("tick");
        let (mut view, _inbox) = inbox(s, "Follow the proposal for alice on #12?");
        assert_eq!(changes(s), "");
        picks(&mut view, "y", "Answer 1, ");
        errand(
            s,
            "Do what",
            "pr-done.json",
            |s| json!({"id": THREAD, "commit": commit(s)}),
        );
        assert_eq!(changes(s), "reply react again");
        assert!(sent(s).contains("Renamed."), "{}", sent(s));
        let commit = format!("Changed in {}.", &s.tip("pefleet/a")[..8]);
        assert!(sent(s).contains(&commit), "{}", sent(s));
        assert!(report(s).contains(&commit), "{}", report(s));
        // Nothing is left to do.
        s.run("tick");
        assert_eq!(s.goal("a")["errands"].as_array().unwrap().len(), 2);
        assert_eq!(changes(s), "reply react again");
    });
}

#[test]
fn a_comment_that_is_left_alone_needs_no_worker_and_gets_no_reply() {
    play_on_one_terminal(|s| {
        commented(s);
        proposes(s);
        let (mut view, _inbox) = inbox(s, "Follow the proposal for alice on #12?");
        picks(&mut view, "3", "Answer 3, ");
        s.run("tick");
        assert_eq!(changes(s), "react");
        assert_eq!(s.goal("a")["errands"].as_array().unwrap().len(), 1);
        assert!(report(s).contains("Posted nothing."), "{}", report(s));
    });
}

#[test]
fn what_the_person_has_typed_is_done_and_its_reply_is_shown_first() {
    play_on_one_terminal(|s| {
        commented(s);
        proposes(s);
        let (mut view, daemon) = inbox(s, "Follow the proposal for alice on #12?");
        send_later(&mut view, "a");
        view.wait_until_it_shows("To github/comments, about");
        send_later(&mut view, "Use a longer one");
        view.wait_until_it_shows("Use a longer one");
        send_later(&mut view, "\r");
        is_sent(&mut view);
        drop((view, daemon));
        errand(s, "Do what", "pr-done.json", |s| {
            let decided = fs::read_to_string(s.goal_dir("a").join("pr-decided.json")).unwrap();
            assert!(decided.contains("Use a longer one"), "{decided}");
            json!({"id": THREAD, "commit": commit(s), "reply": "It is longer now."})
        });
        assert_eq!(changes(s), "");
        let (mut view, _inbox) = inbox(s, "Post this reply to alice on #12?");
        picks(&mut view, "y", "Answer 1, ");
        s.run("tick");
        assert_eq!(changes(s), "reply react again");
        assert!(sent(s).contains("It is longer now."), "{}", sent(s));
    });
}

fn choices(s: &mut Scene) -> (Pty, Daemon) {
    commented(s);
    let pulls: Value =
        serde_json::from_str(&fs::read_to_string(s.stage.stub.join("gh.json")).unwrap()).unwrap();
    let mut talk = pulls[0]["talk"].clone();
    let mut proposals = vec![];
    for i in 1..=4 {
        let mut row = talk["threads"][0].clone();
        row["id"] = json!(format!("T{i}"));
        row["comments"][0]["id"] = json!(format!("C{i}"));
        row["comments"][0]["body"] = json!(format!("Please fix {i}"));
        if i == 1 {
            talk["threads"][0] = row;
        } else {
            talk["threads"].as_array_mut().unwrap().push(row);
        }
        let mut p = proposal();
        p["id"] = json!(format!("T{i}"));
        p["do"] = json!("answer");
        p["replies"]["change"] = json!(format!("{}Last line {i}", "A line.\n".repeat(18)));
        proposals.push(p);
    }
    s.change_pull(12, "talk", talk);
    s.behave("a", "working");
    s.run("tick");
    write(
        &s.goal_dir("a").join("pr-proposals.json"),
        &json!({"threads": proposals}).to_string(),
    );
    s.finish("a");
    s.run("tick");
    for name in ["github/comments", "github/answers"] {
        fs::remove_file(s.home().join("extensions").join(name)).unwrap();
    }
    let (mut view, daemon) = inbox(s, "Follow the proposal for alice on #12?");
    send_later(&mut view, "f");
    view.wait_until_it_shows("0 of 4 selected");
    (view, daemon)
}

fn records(s: &Scene) -> Vec<(std::path::PathBuf, Value)> {
    fs::read_dir(s.stage.dir.join("state/cards"))
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_file() && e.file_name().to_string_lossy().contains("-card-pr12-"))
        .map(|e| {
            (
                e.path(),
                serde_json::from_slice(&fs::read(e.path()).unwrap()).unwrap(),
            )
        })
        .collect()
}

fn preview(view: &mut Pty) {
    send_later(view, "xjxjx\r");
    view.wait_until_it_shows("push");
    send_later(view, "G");
    view.wait_until_it_shows("Last line");
    view.wait_until_it_shows("y confirm");
}

#[test]
fn selected_fixes_can_be_cancelled_and_only_marked_changes_are_answered() {
    play_on_one_terminal(|s| {
        let (mut view, _daemon) = choices(s);
        preview(&mut view);
        send_later(&mut view, "\x1b");
        view.wait_until_it_shows("y as 1");
        assert!(records(s).iter().all(|(_, c)| c["answers"].is_null()));
        send_later(&mut view, "f");
        view.wait_until_it_shows("0 of 4 selected");
        preview(&mut view);
        send_later(&mut view, "y");
        view.wait_until_it_shows("3 recorded");
        let cards = records(s);
        assert_eq!(cards.len(), 4);
        assert_eq!(
            cards
                .iter()
                .filter(|(_, c)| c["answers"][0]["option"] == 2)
                .count(),
            3
        );
        assert_eq!(
            cards.iter().filter(|(_, c)| c["answers"].is_null()).count(),
            1
        );
        s.run("tick");
        assert_eq!(s.goal("a")["errands"].as_array().unwrap().len(), 1);
        assert_eq!(changes(s), "");
        s.change_pull(12, "headRefOid", json!(commit(s)));
        s.run("tick");
        assert!(report(s).contains("revision changed"), "{}", report(s));
        assert_eq!(changes(s), "");
    });
}

#[test]
fn selected_fixes_recheck_proposals_and_exclude_other_revisions() {
    play_on_one_terminal(|s| {
        let (mut view, _daemon) = choices(s);
        preview(&mut view);
        let change = |card: &Value, revision: Option<usize>| {
            let file = s
                .home()
                .join("proposals")
                .join(format!("{}.json", card["name"].as_str().unwrap()));
            let mut p: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            p["proposal"]["replies"]["change"] = json!("Changed");
            if let Some(i) = revision {
                p["commit"] = json!(format!("{i:040}"));
                p["heads"]["pefleet/a"] = p["commit"].clone();
            }
            write(&file, &p.to_string());
        };
        for (_, card) in records(s) {
            change(&card, None);
        }
        send_later(&mut view, "y");
        view.wait_until_it_shows("Nothing recorded");
        assert!(records(s).iter().all(|(_, c)| c["answers"].is_null()));
        send_later(&mut view, "\x1b");
        for (i, (_, card)) in records(s).iter().enumerate() {
            change(card, Some(i));
        }
        send_later(&mut view, "f");
        view.wait_until_it_shows("0 of 1 selected");
    });
}

#[test]
fn selected_fixes_report_a_partial_write_and_do_not_repeat_it() {
    play_on_one_terminal(|s| {
        let (mut view, daemon) = choices(s);
        let screen = view.screen();
        let mut cards = records(s);
        cards.sort_by_key(|(_, c)| screen.find(c["name"].as_str().unwrap()).unwrap());
        let second = &cards[1].0;
        let obstruction = second.with_file_name(format!(
            ".{}.{}",
            second.file_stem().unwrap().to_str().unwrap(),
            daemon.pid()
        ));
        fs::create_dir(&obstruction).unwrap();
        preview(&mut view);
        send_later(&mut view, "y");
        view.wait_until_it_shows("1 recorded");
        view.wait_until_it_shows("failed");
        view.wait_until_it_shows("unattempted");
        assert_eq!(
            records(s)
                .iter()
                .filter(|(_, c)| c["answers"].is_array())
                .count(),
            1
        );
        send_later(&mut view, "\x1b");
        // Wait for the recorded card to move out of the unanswered group before navigating.
        view.wait_until_it_shows("YOU HAVE ANSWERED");
        send_later(&mut view, "gj");
        send_later(&mut view, "f");
        view.wait_until_it_shows("0 of 3 selected");
        fs::remove_dir(obstruction).unwrap();
        preview(&mut view);
        send_later(&mut view, "y");
        view.wait_until_it_shows("3 recorded");
        assert!(
            records(s)
                .iter()
                .all(|(_, card)| card["answers"].as_array().unwrap().len() == 1)
        );
        s.behave("a", "working");
        s.run("tick");
        let decided: Value =
            serde_json::from_slice(&fs::read(s.goal_dir("a").join("pr-decided.json")).unwrap())
                .unwrap();
        let actions = decided["cards"].as_array().unwrap();
        assert_eq!(actions.len(), 4);
        assert!(actions.iter().all(|card| card["action"] == "change"));
        assert_eq!(changes(s), "");
    });
}
