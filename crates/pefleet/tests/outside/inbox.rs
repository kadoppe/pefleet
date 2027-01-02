//! `pefleet card` and `pefleet inbox`, next to a queue that moves

mod answers;
mod pehq;
mod proposal;
mod queues;

use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::common::pty::Pty;
use crate::common::{read, root, script, write};
use crate::follow::{at_gate, at_gate_watched_by, says};
use crate::scene::{Daemon, Scene, play_on_one_terminal, play_outside_of_a_sandbox, under_test};

fn no_pr(s: &mut Scene, pipeline: &str, step: &str) {
    s.repository();
    let steps: Vec<Value> =
        serde_json::from_str(&read(&root().join(format!("pipelines/{pipeline}.json")))).unwrap();
    let start = steps.iter().position(|v| v["name"] == step).unwrap();
    s.steps(&json!(&steps[start..]));
    s.run("add a A --steps-file steps.json");
    s.behave(
        "a",
        if step == "pr" {
            "commit:closed.txt"
        } else {
            "done"
        },
    );
    s.run("tick");
    let tip = s.tip("pefleet/a");
    write(
        &s.dir().join("question"),
        "title: Finished elsewhere?\nabout: Already covered elsewhere.\ndecide: End here?\nrecommend: Yes.\npurpose: Check the change\nprogress: Built\nobstacle: Review pending\nreason: Checks passed\nwaits: Release pending\nunsure: Check the result.\nmore: https://example.org/pull/7\nhttps://example.org/pull/8\n",
    );
    let command = format!(
        "card --goal a --no-pr {} --commit {} question",
        s.token("a").trim(),
        tip.trim()
    );
    assert!(s.last_request("a").contains("--no-pr"));
    s.refused(&command.replace(s.token("a").trim(), "old-token"));
    if step == "pr" {
        write(
            &s.goal_dir("a").join("prs.json"),
            r#"[{"url":"https://example.org/pull/7","state":"CLOSED"}]"#,
        );
    }
    let original = s.goal("a")["steps"].clone();
    let mut custom = original.clone();
    custom[0]["checks"] = json!(["review/ran"]);
    s.edit("a", "steps", custom);
    s.refused(&command);
    s.edit("a", "steps", original);
    if step == "pr" {
        let queue = s.home().join("queue.json");
        let before = read(&queue);
        s.edit("a", "pull_request", json!("https://example.org/pull/7"));
        assert!(s.refused(&command).contains("cannot finish without a PR"));
        write(&queue, &before);
    }
    s.run(&command);
    s.run("tick");
    assert_eq!(s.status("a"), "gate");
    s.refused("approve a");
    s.refused(&command);
    assert!(!s.log().contains("asks for a fix"));
}

#[test]
fn no_pr_empty_split_waits_for_one_yes() {
    play_on_one_terminal(|s| {
        no_pr(s, "full-pr", "split");
        let (mut view, _inbox) = s.view("inbox --here");
        view.wait_until_it_shows("Already covered elsewhere");
        view.wait_until_it_shows("verify");
        say_yes(&mut view, "Finish a without a PR");
        s.wait_until("approved", || s.status("a") == "done");
        let decision = &s.goal("a")["no_pr_decisions"][0];
        assert_eq!(decision["reason"], "Already covered elsewhere.");
        let result = s.run("wait --json --timeout-min 0");
        assert!(
            result.contains("decision_applied")
                && result.contains("\"action\":\"approved\"")
                && result.contains("\"state\":\"done\""),
            "{result}"
        );
        assert!(!result.contains("Already covered"));
        assert_eq!(
            decision["links"],
            json!(["https://example.org/pull/7", "https://example.org/pull/8"])
        );
        let history = read(&s.home().join("history.jsonl"));
        assert!(
            history.contains("no_pr")
                && !history.contains("example.org")
                && !history.contains("Already covered")
        );
    });
}

#[test]
fn no_pr_rejection_goes_back_to_the_proposing_step() {
    play_on_one_terminal(|s| {
        no_pr(s, "quick-pr", "pr");
        let original = read(&s.goal_dir("a").join("prs.json"));
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("y yes");
        send(&mut view, "n");
        view.wait_until_it_shows("Send a back to pr");
        send_later(&mut view, "Check again");
        send_later(&mut view, "\r");
        s.wait_until("rejected", || s.status("a") == "waiting");
        assert!(s.goal("a")["no_pr_request"].is_null());
        s.behave("a", "done");
        s.run("tick");
        assert!(s.last_request("a").contains("Check again"));
        assert_eq!(s.step("a"), "1/2 pr");
        assert_eq!(original, read(&s.goal_dir("a").join("prs.json")));
        assert_eq!(s.goal("a")["no_pr_decisions"][0]["decision"], "rejected");
        s.run(&format!(
            "card --goal a --no-pr {} --commit {} question",
            s.token("a").trim(),
            s.tip("pefleet/a").trim()
        ));
        s.run("tick");
        let (mut new_view, _next) = s.view("inbox");
        say_yes(&mut new_view, "Finish a without a PR");
        s.wait_until("finished after a fresh proposal", || {
            s.status("a") == "done"
        });
        let history = &s.goal("a")["no_pr_decisions"];
        let results = s.run("wait --json --timeout-min 0");
        assert_eq!(results.matches("decision_applied").count(), 2);
        assert!(results.contains("\"action\":\"rejected\"") && !results.contains("Check again"));
        assert_eq!(history[1]["decision"], "approved");
        assert_ne!(history[0]["revision"], history[1]["revision"]);
    });
}

#[test]
fn no_pr_changed_evidence_invalidates_a_yes() {
    play_on_one_terminal(|s| {
        no_pr(s, "full-pr", "verify");
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("y yes");
        write(&s.goal_dir("a").join("prs.json"), "[]");
        say_yes(&mut view, "Finish a without a PR");
        s.wait_until("expired", || s.status("a") == "waiting");
        assert_eq!(s.goal("a")["no_pr_decisions"][0]["decision"], "expired");
        assert!(
            !s.run("wait --json --timeout-min 0")
                .contains("decision_applied")
        );
    });
}

pub const TITLE: &str = "Ｌｅｔ search include ｔａｇｓ？";

/// The observer keeps both child handles. The test holding the owner lock
/// cannot help with cleanup once it has been interrupted.
#[test]
fn a_silent_git_ends_when_its_test_fails_or_is_killed() {
    use crate::common::{Started, Temp, silence::SlowGit, within};
    use std::env;
    use std::process::{Command, Stdio};

    if let Some(dir) = crate::common::silence::control("PEFLEET_TEST_GIT_OWNER") {
        let dir = Path::new(&dir);
        let _owner = SlowGit::new(dir);
        fs::File::create_new(dir.join("ready")).unwrap();
        assert!(within(Duration::from_secs(10), || dir
            .join("fail")
            .exists()));
        panic!("the test failed");
    }
    for interrupt in [false, true] {
        let dir = Temp::new();
        let mut owner = Started(
            Command::new(env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap()])
                .env("PEFLEET_TEST_GIT_OWNER", &*dir)
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        );
        assert!(within(Duration::from_secs(5), || dir
            .join("ready")
            .exists()));
        let mut git = Started(
            Command::new(env::current_exe().unwrap())
                .args(["--exact", "common::silence::wait_for_git"])
                .env("PEFLEET_TEST_SLOW_GIT", &*dir)
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        );
        assert!(within(Duration::from_secs(5), || dir
            .join("started")
            .exists()));
        assert!(git.try_wait().unwrap().is_none());
        if interrupt {
            owner.kill().unwrap();
        } else {
            write(&dir.join("fail"), "yes");
        }
        assert!(!owner.wait().unwrap().success());
        assert!(
            within(Duration::from_secs(2), || git.try_wait().unwrap().is_some()),
            "git outlived its test"
        );
        assert_eq!(git.wait().unwrap().code(), Some(1));
    }
}

#[test]
fn leaving_the_inbox_ends_the_git_question() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        write_card(s, TITLE);
        s.run(&format!(
            "card --goal search --commit {} card.json",
            s.tip("pefleet/search").trim()
        ));
        let dir = crate::common::Temp::new();
        let mut git = crate::common::silence::SlowGit::new(&dir);
        s.before_git("refs/heads/pefleet/search", 1, &git.action());
        let shown = inbox(s);
        assert!(shown.contains("git has not answered"), "{shown}");
        git.end();
    });
}

#[test]
fn quitting_the_inbox_ends_the_git_question() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        let dir = crate::common::Temp::new();
        let mut git = crate::common::silence::SlowGit::new(&dir);
        s.before_git("refs/heads/pefleet/search", 1, &git.action());
        let (mut view, mut command) = s.view("inbox");
        view.wait_until_it_shows("1 needs you");
        assert!(git.active());
        view.keys.write_all(b"q").unwrap();
        assert_eq!(command.ends(), Some(0));
        git.end();
    });
}

#[test]
fn interrupting_the_inbox_ends_the_git_question() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        let dir = crate::common::Temp::new();
        let mut git = crate::common::silence::SlowGit::new(&dir);
        s.before_git("refs/heads/pefleet/search", 1, &git.action());
        let (mut view, mut command) = s.view("inbox");
        view.wait_until_it_shows("1 needs you");
        assert!(git.active());
        command.signal(libc::SIGTERM);
        assert_eq!(command.ends(), Some(143));
        git.end();
    });
}

pub fn write_card(s: &Scene, title: &str) {
    let card = json!({
        "title": title,
        "about": "The search only looks at the text of a page.",
        "decide": "May this go onto main?",
        "recommend": "Yes.",
        "purpose":"Check the change","progress":"Built","obstacle":"Review pending","reason":"Checks passed","waits":"Release pending","unsure": "Nobody has tried it on a large site.",
    });
    write(&s.dir().join("card.json"), &card.to_string());
}

/// A goal with a commit at a gate
pub fn goal_at_gate(s: &mut Scene) {
    s.repository();
    s.steps(&json!([
        {"name": "impl", "prompt": "I"},
        {"name": "look", "type": "gate"},
        {"name": "again", "type": "gate"},
    ]));
    s.run("add search 'Include tags in the search' --steps-file steps.json");
    s.behave("search", "commit:work.txt");
    s.run("tick");
    s.run("tick");
    assert_eq!(s.step("search"), "2/3 look");
}

/// What `inbox` prints, below the line about the sandbox
#[track_caller]
fn inbox(s: &Scene) -> String {
    let shown = s.run("inbox");
    let (place, shown) = shown.split_once('\n').unwrap();
    assert!(place.starts_with("SANDBOX "), "{place}");
    shown.to_string()
}

#[test]
fn a_gate_is_listed_without_a_card_gets_its_text_from_one_and_leaves_with_the_answer() {
    play_on_one_terminal(|s| {
        assert!(inbox(s).starts_with("nothing needs you\n"));
        goal_at_gate(s);
        let shown = inbox(s);
        assert!(shown.starts_with("1 needs you\n"), "{shown}");
        for what in [
            "search\n",
            "No card. Nobody has written what this is about",
            "pefleet approve search\n",
        ] {
            assert!(shown.contains(what), "no {what:?} in\n{shown}");
        }
        s.run("change search --theme tags");
        let shown = s.run("inbox");
        assert!(shown.contains("search · theme tags · at look"), "{shown}");

        write_card(s, TITLE);
        let tip = s.tip("pefleet/search").trim().to_string();
        let said = s.run(&format!(
            "card --goal search --commit {} card.json",
            &tip[..9]
        ));
        assert_eq!(
            said,
            format!(
                "card \"{TITLE}\" (1 card is open in this queue). No inbox is open, so say it in the chat as well.\n"
            )
        );
        let shown = inbox(s);
        assert!(
            shown.contains(&format!("\n{TITLE}\nsearch · theme tags · at look for ")),
            "{shown}"
        );
        assert!(!shown.contains("No card."), "{shown}");
        assert!(!shown.contains("has changed"), "{shown}");

        // A new commit, which the author of the card has not read
        s.git("-C ../repo.worktrees/search commit -q --allow-empty -m more");
        let shown = inbox(s);
        assert!(shown.contains("The work has changed since"), "{shown}");
        assert!(shown.contains(TITLE), "{shown}");
        let refused = s.refused(&format!("card --goal search --commit {tip} card.json"));
        assert!(refused.contains("Read what has changed since"), "{refused}");

        // The next gate is another question.
        s.run("approve search");
        assert_eq!(s.step("search"), "3/3 again");
        let shown = inbox(s);
        assert!(shown.contains("No card."), "{shown}");
        assert!(!shown.contains(TITLE), "{shown}");
        s.run("approve search");
        assert!(inbox(s).starts_with("nothing needs you\n"));
    });
}

/// The worker of `search` is at the step before the gate `look`, and has committed something.
fn worker_before_gate(s: &mut Scene) -> String {
    s.repository();
    s.steps(&json!([{"name": "impl", "prompt": "I"}, {"name": "look", "type": "gate"}]));
    s.run("add search 'Include tags in the search' --steps-file steps.json");
    s.behave("search", "working");
    s.run("tick");
    write(&s.worktree("search").join("work.txt"), "done");
    s.git("-C ../repo.worktrees/search add work.txt");
    s.git("-C ../repo.worktrees/search commit -q -m work");
    write_card(s, TITLE);
    s.tip("pefleet/search").trim().to_string()
}

/// The only open card, and its file
pub fn the_card(s: &Scene) -> (PathBuf, Value) {
    let cards = s.stage.dir.join("state/cards");
    let files = fs::read_dir(&cards).unwrap().flatten();
    let mut files = files.map(|file| file.path());
    let file = files.find(|path| path.extension().is_some_and(|end| end == "json"));
    let file = file.expect("a card");
    let card = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    (file, card)
}

fn edit_card(s: &Scene, key: &str, value: Value) {
    let (file, mut card) = the_card(s);
    card[key] = value;
    write(&file, &card.to_string());
}

/// The person has just written an answer, as `inbox` keeps it.
pub fn answer_in_the_file(s: &Scene) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let answer = json!({"answer": "text", "text": "Why?", "at": now.as_secs(), "via": "inbox"});
    edit_card(s, "answers", json!([answer]));
}

/// The worker does exactly what its request says, with texts of its own, and needs no permission for it.
fn do_as_the_request_says(s: &Scene, tip: &str) -> String {
    may_call(s, &card_command(s));
    write_as_the_request_says(s, tip)
}

/// The worker may run what begins like this, and nothing else.
#[track_caller]
fn may_call(s: &Scene, command: &str) {
    let (allowed, _) = command.trim().split_once(" --goal ").unwrap();
    let launch = format!("--allowedTools=Bash({allowed}:*)");
    let calls = fs::read_to_string(s.stage.stub.join("calls.log")).unwrap();
    assert!(calls.contains(&launch), "no {launch} in\n{calls}");
}

fn card_command(s: &Scene) -> String {
    let request = s.last_request("search");
    request
        .lines()
        .find(|line| line.starts_with("PEFLEET_SANDBOX=") && line.ends_with(" -"))
        .expect("card write")
        .to_string()
}

/// The same on every terminal
pub fn write_as_the_request_says(s: &Scene, tip: &str) -> String {
    write_with(s, tip, "")
}

/// `before` is what the shell of the worker does first.
fn write_with(s: &Scene, tip: &str, before: &str) -> String {
    let command = card_command(s).replace("SHA", tip);
    let command = format!(
        "{command} <<'CARD'
title: {TITLE}
purpose: Find tagged pages
about: Search includes tags. A local query found the tagged page.
progress: Implementation complete
obstacle: None
waits: Landing awaits review
decide: Accept tag lookup or return it for changes
recommend: Accept
reason: It finds pages without the term in their body
unsure: Large indexes untested
CARD\n"
    );
    // A worker does not get the variable. The request has to say it.
    s.run_script(&format!("unset PEFLEET_SANDBOX\n{before}\n{command}"), &[])
}

/// An older pefleet, which does not know the form of the card that the request asks for, and `PATH`s with it and with the
/// one under test
struct Installed {
    older: String,
    own: String,
    rest: String,
}

impl Installed {
    fn new(s: &Scene) -> Installed {
        let dir = |name: &str| s.stage.dir.join(name);
        let older = "#!/bin/bash\necho \"$*\" >> \"$STUB/older-calls\"\necho 'pefleet: the card is not JSON' >&2\nexit 1";
        for name in ["older", "own"] {
            fs::create_dir(dir(name)).unwrap();
        }
        script(&dir("older/pefleet"), older);
        symlink(under_test(), dir("own/pefleet")).unwrap();
        let text = |name| dir(name).to_str().unwrap().to_string();
        Installed {
            older: text("older"),
            own: text("own"),
            rest: format!(
                "{}:{}",
                s.stage.agents().display(),
                s.stage.path_without_pefleet()
            ),
        }
    }

    fn path(&self, dirs: &[&String]) -> String {
        let dirs = dirs.iter().map(|dir| format!("{dir}:"));
        dirs.collect::<String>() + &self.rest
    }
}

/// The terminal and the shell of the worker decide what comes first in its `PATH`, and pefleet does not see that.
#[test]
fn a_worker_reaches_the_pefleet_that_asks_it_whatever_else_is_installed() {
    for order in ["none", "older", "older own", "own older"] {
        play_on_one_terminal(|s| {
            let installed = Installed::new(s);
            let dirs = order.split_whitespace().filter(|_| order != "none");
            let dirs = dirs.map(|name| match name {
                "own" => &installed.own,
                _ => &installed.older,
            });
            s.set("PATH", &installed.path(&dirs.collect::<Vec<_>>()));
            let tip = worker_before_gate(s);
            may_call(s, &card_command(s));
            let older = &installed.older;
            let said = write_with(s, &tip, &format!("export PATH='{older}':\"$PATH\""));
            assert!(said.contains("is ready for the gate look"), "{said}");
            let calls = s.stage.stub.join("older-calls");
            assert!(!calls.exists(), "{order}: {}", read(&calls));
        });
    }
}

#[test]
fn the_request_stays_short_if_only_this_pefleet_is_in_the_path() {
    play_on_one_terminal(|s| {
        let installed = Installed::new(s);
        s.set("PATH", &installed.path(&[&installed.own]));
        worker_before_gate(s);
        let command = card_command(s);
        assert!(command.contains(" pefleet card --goal "), "{command}");
        may_call(s, &command);

        // Another one is installed while the worker lives. It has the permission for the path from its start.
        s.finish("search");
        s.run("tick");
        s.set("PATH", &installed.path(&[&installed.older, &installed.own]));
        s.behave("search", "working");
        s.run("reject search 'Again'");
        s.run("tick");
        assert_eq!(s.opened(), 1);
        let command = card_command(s);
        assert!(command.contains("/pefleet card --goal "), "{command}");
        may_call(s, &command);
    });
}

#[test]
fn the_card_of_a_worker_is_there_when_its_goal_reaches_the_gate() {
    play_on_one_terminal(|s| {
        let tip = worker_before_gate(s);
        let write_it = format!("card --goal search --commit {tip} card.json");
        // An unrelated damaged card prevents the lookup. The request still gives
        // enough information to submit a review without a skill or a stamp.
        s.run("card previous card.json");
        let (file, previous) = the_card(s);
        write(&file, "bad data");
        s.refused("card --guidance worker");
        assert!(s.last_request("search").contains("without a stamp"));
        write(&file, &previous.to_string());
        s.run("card --close previous");
        s.set("CLAUDE_CODE_SESSION_ID", "worker");
        assert_eq!(
            do_as_the_request_says(s, &tip),
            format!("card \"{TITLE}\" is ready for the gate look\n")
        );
        // Writing a card tidies away those that are over, and this one is not.
        s.run("card release card.json");
        s.run("card --close release");
        let shown = inbox(s);
        assert!(shown.starts_with("nothing needs you\n"), "{shown}");

        s.finish("search");
        s.run("tick");
        assert_eq!(s.step("search"), "2/2 look");
        let shown = inbox(s);
        for what in [
            TITLE,
            "Written by the worker of search, not by whoever looks after",
        ] {
            assert!(shown.contains(what), "no {what:?} in\n{shown}");
        }
        assert!(!shown.contains("No card."), "{shown}");
        assert!(!shown.contains("has changed"), "{shown}");

        // The worker waits for no answer, so whoever looks after the queue hears of it at once.
        s.set("CLAUDE_CODE_SESSION_ID", "other");
        s.run("wait --timeout-min 0");
        let asked_at = the_card(s).1["asked_at"].clone();
        answer_in_the_file(s);
        let said = s.run("wait --timeout-min 0");
        assert!(said.contains("search has an answer"), "{said}");
        edit_card(s, "answers", json!([]));

        // Whoever looks after the queue has read the work.
        thread::sleep(Duration::from_millis(1100));
        write_card(s, "Read and tried");
        s.run(&write_it);
        let shown = inbox(s);
        assert!(shown.contains("Read and tried"), "{shown}");
        assert!(!shown.contains("Written by the worker"), "{shown}");
        // It is still the same question.
        assert_eq!(the_card(s).1["asked_at"], asked_at);
    });
}

#[test]
fn the_card_of_a_worker_does_not_come_back_after_a_rejection() {
    play_on_one_terminal(|s| {
        let tip = worker_before_gate(s);
        let write_it = format!("card --goal search --commit {tip} card.json");
        s.run(&write_it);
        s.finish("search");
        s.run("tick");
        assert!(inbox(s).contains(TITLE));
        // The time tells the two attempts apart.
        thread::sleep(Duration::from_millis(1100));
        s.run("reject search 'Not yet'");
        s.run("tick");
        assert_eq!(s.status("search"), "running");
        s.finish("search");
        s.run("tick");
        assert_eq!(s.step("search"), "2/2 look");
        let shown = inbox(s);
        assert!(shown.contains("No card."), "{shown}");
        assert!(!shown.contains(TITLE), "{shown}");
    });
}

/// `search` at its gate `look`, with a card that the person has answered, and nobody has read that yet
fn answered_card_at_gate(s: &mut Scene) {
    goal_at_gate(s);
    write_card(s, TITLE);
    let tip = s.tip("pefleet/search").trim().to_string();
    s.run(&format!("card --goal search --commit {tip} card.json"));
    answer_in_the_file(s);
}

/// Is a card about this goal open?
fn is_open(s: &Scene, goal: &str) -> bool {
    cards_in(&s.stage.dir.join("state/cards"))
        .iter()
        .any(|card| card["goal"] == goal)
}

/// The cards that were closed, and the reports on them
fn closed_cards(s: &Scene) -> Vec<Value> {
    cards_in(&s.stage.dir.join("state/cards/closed"))
}

fn cards_in(dir: &Path) -> Vec<Value> {
    let files = fs::read_dir(dir).into_iter().flatten().flatten();
    let files = files.filter(|file| file.path().extension().is_some_and(|end| end == "json"));
    files
        .map(|file| serde_json::from_str(&read(&file.path())).unwrap())
        .collect()
}

/// Nothing of such a card is open any more, but whoever reads it later finds the answer and how the goal has ended.
#[test]
fn an_answered_card_is_closed_with_a_report_once_its_goal_is_done() {
    play_on_one_terminal(|s| {
        answered_card_at_gate(s);
        // The goal is still in the queue, so the card stays, although it is not about the gate of the goal any more.
        s.run("approve search");
        s.run("tick");
        assert_eq!(s.step("search"), "3/3 again");
        assert_eq!(the_card(s).1["name"], "search");
        assert!(closed_cards(s).is_empty());

        s.run("approve search");
        assert_eq!(s.status("search"), "done");
        s.run("tick");
        assert!(!is_open(s, "search"));
        let closed = closed_cards(s);
        assert_eq!(closed.len(), 1, "{closed:?}");
        assert_eq!(closed[0]["answers"][0]["text"], "Why?");
        let report = closed[0]["report"].as_str().unwrap_or_default();
        assert!(report.starts_with("search is done,"), "{report}");
        let shown = inbox(s);
        assert!(shown.contains(TITLE), "{shown}");
    });
}

#[test]
fn an_answered_card_is_closed_with_a_report_once_its_goal_is_taken_out() {
    play_on_one_terminal(|s| {
        answered_card_at_gate(s);
        s.run("rm search");
        // Writing another card tidies too, without a round.
        s.run("card release card.json");
        assert!(!is_open(s, "search"));
        let closed = closed_cards(s);
        assert_eq!(closed.len(), 1, "{closed:?}");
        assert_eq!(closed[0]["answers"][0]["text"], "Why?");
        let report = closed[0]["report"].as_str().unwrap_or_default();
        assert!(report.starts_with("search has left the queue,"), "{report}");
    });
}

/// A goal can be in the list for another reason while its worker is at the step before the gate.
#[test]
fn a_card_for_the_gate_to_come_says_nothing_about_something_else() {
    play_on_one_terminal(|s| {
        let tip = worker_before_gate(s);
        s.run(&format!("card --goal search --commit {tip} card.json"));
        let check = json!({"phase": "running", "index": 0, "name": "slow", "run": "r", "stuck": true, "cancelled": true});
        s.edit("search", "check_run", check);
        let shown = inbox(s);
        assert!(
            shown.contains("the check slow has lost its pefleet"),
            "{shown}"
        );
        assert!(!shown.contains(TITLE), "{shown}");
    });
}

#[test]
fn a_worker_is_not_told_to_take_the_answer_of_the_person() {
    play_on_one_terminal(|s| {
        let tip = worker_before_gate(s);
        let write_it = format!("card --goal search --commit {tip} card.json");
        s.run(&write_it);
        answer_in_the_file(s);
        let refused = s.refused(&write_it);
        assert!(refused.contains("go on without a card"), "{refused}");
        assert!(!refused.contains("--take"), "{refused}");
    });
}

#[test]
fn a_card_needs_a_goal_that_waits_and_the_commit_that_was_read() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        s.run("add later B");
        write_card(s, TITLE);
        let refused = s.refused("card --goal later card.json");
        assert!(refused.contains("later is pending"), "{refused}");
        assert!(
            s.refused("card --goal nobody card.json")
                .contains("no such goal")
        );
        // The commit is not offered, because then nobody would have to look.
        let refused = s.refused("card --goal search card.json");
        assert!(refused.contains("Say with --commit"), "{refused}");
        let tip = s.tip("pefleet/search");
        assert!(!refused.contains(&tip.trim()[..7]), "{refused}");
        // Too short to mean this commit and no other one
        s.refused(&format!(
            "card --goal search --commit {} card.json",
            &tip[..3]
        ));
        write(
            &s.dir().join("card.json"),
            "{\"title\": \"T\", \"more\": 3}",
        );
        let refused = s.refused("card question card.json");
        for what in ["about", "decide", "recommend", "unsure"] {
            assert!(
                refused.contains(&format!("{what} is missing: ")),
                "{refused}"
            );
        }
        assert!(inbox(s).contains("No card."));
        // The queue has nothing from all that, and neither has the log.
        assert!(!s.log().contains("card"), "{}", s.log());
    });
}

#[test]
fn the_view_shows_a_question_once_it_is_there() {
    play_on_one_terminal(|s| {
        s.run("add a A");
        s.edit("a", "status", Value::from("park"));
        s.edit("a", "parked_at", Value::from(5));
        s.edit("a", "park_reason", Value::from("which format counts?"));
        let (mut view, mut inbox) = s.view("inbox");
        let screen = view.wait_until_it_shows("which format counts?");
        assert!(screen.contains("1 needs you"), "{screen}");
        // In the colors of the terminal, and on its background
        let sent = view.text();
        assert!(sent.contains("\x1b[0;1;32m"), "{sent:?}");
        for own in ["38;2;", "48;2;", "38;5;", "48;5;"] {
            assert!(!sent.contains(own), "{own} in {sent:?}");
        }
        write_card(s, TITLE);
        s.run("card release card.json --from 'the notes'");
        let screen = view.wait_until_it_shows("release new");
        // What was read stays.
        assert!(screen.contains("which format counts?"), "{screen}");
        view.keys.write_all(b"\x1b[B").unwrap();
        view.wait_until_it_shows("by \"the notes\"");
        assert!(view.text().contains(TITLE));
        s.run("card --close release");
        view.wait_until_it_shows("1 needs you");
        view.keys.write_all(b"q").unwrap();
        assert_eq!(inbox.ends(), Some(0));
    });
}

#[test]
fn a_closed_report_is_not_new_but_another_question_with_the_same_name_is() {
    play_on_one_terminal(|s| {
        let (mut view, _inbox) = view_with_question(s);
        write_card(s, "Which format?");
        s.run("card format card.json --from notes");
        view.wait_until_it_shows("format new");
        s.run("card --close format --say 'CSV it is.'");
        let closed = view.wait_until_it_shows("CLOSED WITH A REPORT");

        write_card(s, "Which format for the export?");
        s.run("card format card.json --from notes");
        let screen = view.wait_until_it_shows("2 need you");
        let (questions, reports) = screen.split_once("CLOSED WITH A REPORT").unwrap();
        assert!(questions.contains("format new"), "{screen}");
        send(&mut view, "G");
        view.wait_until_it_shows("CSV it is.");
        assert!(!closed.contains("format new"), "{closed}");
        assert!(!reports.contains("format new"), "{screen}");
    });
}

#[test]
fn answers_are_no_news_in_either_view() {
    play_on_one_terminal(|s| {
        write_card(s, TITLE);
        s.run("card release card.json --from notes");
        // The question and the answer must have different times even on a fast machine.
        edit_card(s, "asked_at", json!(1));
        write_card(s, "Which format?");
        s.run("card format card.json --from notes");
        let (mut view, _inbox) = s.view("inbox");
        let (mut other, _second) = s.view("inbox");
        view.wait_until_it_shows(TITLE);
        other.wait_until_it_shows(TITLE);
        send(&mut other, "G");
        other.wait_until_it_shows("Which format?");

        send(&mut view, "a");
        view.wait_until_it_shows("To the agent, about");
        send_later(&mut view, "Friday");
        s.run("card version card.json --from notes");
        send_later(&mut view, "\r");
        for reader in [&mut view, &mut other] {
            let screen = reader.wait_until_it_shows("YOU HAVE ANSWERED");
            assert!(!screen.contains("release new"), "{screen}");
            assert!(screen.contains("version new"), "{screen}");
        }
        assert_eq!(taken(s)["text"], "Friday");
        s.run("card --close release --say 'Scheduled.'");
        let screen = other.wait_until_it_shows("CLOSED WITH A REPORT");
        assert!(!screen.contains("release new"), "{screen}");
    });
}

#[test]
fn a_choice_is_no_news_but_a_different_question_in_the_same_second_is() {
    play_on_one_terminal(|s| {
        write_card(s, "Which format?");
        let file = s.dir().join("card.json");
        let mut card: Value = serde_json::from_str(&read(&file)).unwrap();
        card["options"] = json!(["CSV", "JSON"]);
        card["pick"] = json!(1);
        write(&file, &card.to_string());
        s.run("card release card.json --from notes");
        edit_card(s, "asked_at", json!(1));
        let (file, mut original) = the_card(s);
        write_card(s, "When?");
        s.run("card timing card.json --from notes");
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("Which format?");
        view.wait_until_it_shows("2  JSON");
        send(&mut view, "1");
        view.wait_until_it_shows("Answer 1, \"CSV\", to");
        send_later(&mut view, "\r");
        let screen = view.wait_until_it_shows("YOU HAVE ANSWERED");
        assert_eq!(taken(s)["option"], 1);
        // Replace the question without relying on the resolution of the clock.
        original["title"] = "Which format for export?".into();
        write(&file, &original.to_string());
        let next = view.wait_until_it_shows("2 need you");
        assert!(!screen.contains("release new"), "{screen}");
        assert!(next.contains("release new"), "{next}");
    });
}

#[test]
fn resuming_a_gate_is_no_news_to_somebody_who_paused_it() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("p pause");
        write_card(s, "When?");
        s.run("card timing card.json --from notes");
        view.wait_until_it_shows("timing new");
        send(&mut view, "p");
        view.wait_until_it_shows("1 paused");
        s.run("pause search --off");
        let screen = view.wait_until_it_shows("2 need you");
        assert!(!screen.contains("search new"), "{screen}");
    });
}

/// A view with one question that is open, and can be answered
fn view_with_question(s: &Scene) -> (Pty, Daemon) {
    write_card(s, TITLE);
    s.run("card release card.json --from notes");
    let (mut view, inbox) = s.view("inbox");
    view.wait_until_it_shows("y yes");
    (view, inbox)
}

/// Send this in one piece.
pub fn send(view: &mut Pty, keys: &str) {
    view.keys.write_all(keys.as_bytes()).unwrap();
}

/// Send this once a person could have seen what the keys are for now.
pub fn send_later(view: &mut Pty, keys: &str) {
    thread::sleep(Duration::from_millis(500));
    send(view, keys);
}

fn taken(s: &Scene) -> Value {
    let said = s.run("card --take release");
    serde_json::from_str(&said).unwrap_or_else(|error| panic!("{error} in {said}"))
}

#[test]
fn the_agent_hears_in_which_language_the_person_reads() {
    play_on_one_terminal(|s| {
        let unset = s.run("card --language");
        assert!(unset.contains("the language of the person"), "{unset}");
        s.set("PEFLEET_CARD_LANGUAGE", "Brazilian\nPortuguese ");
        let set = s.run("card --language");
        assert_eq!(set, "Write cards in Brazilian Portuguese.\n");
        assert!(s.refused("card --language card.json").contains("usage: "));
    });
}

/// Its worker has the permission from its start, and another process can send it the next request.
#[test]
fn a_worker_may_still_write_its_card_if_the_home_is_named_in_another_way() {
    for named_first in [true, false] {
        play_outside_of_a_sandbox(|s| {
            s.repository();
            s.set(
                "PATH",
                &format!(
                    "{}:{}",
                    s.stage.agents().display(),
                    s.stage.path_without_pefleet()
                ),
            );
            let home = s.dir().join(".pefleet");
            let name = |named: bool| if named { home.to_str().unwrap() } else { "" };
            s.set("PEFLEET_HOME", name(named_first));
            s.run("init");
            s.steps(&json!([{"name": "impl", "prompt": "I"}, {"name": "look", "type": "gate"}]));
            s.run("add search 'Include tags' --steps-file steps.json");
            s.behave("search", "working");
            s.run("tick");
            s.finish("search");
            s.run("tick");
            s.set("PEFLEET_HOME", name(!named_first));
            s.behave("search", "working");
            s.run("reject search 'Again'");
            s.run("tick");
            assert_eq!(s.opened(), 1);
            let request = s.last_request("search");
            let line = request
                .lines()
                .find(|line| line.contains("pefleet card --goal "));
            let (command, _) = line.unwrap().split_once(" --goal ").unwrap();
            assert!(command.ends_with("/pefleet card"), "{command}");
            assert_eq!(!command.contains("PEFLEET_HOME="), named_first);
            let calls = fs::read_to_string(s.stage.stub.join("calls.log")).unwrap();
            assert!(
                calls.contains(&format!("--allowedTools=Bash({command}:*)")),
                "{command}\n{calls}"
            );
        });
    }
}

/// What `inbox` says of somebody else's gates, at the end
fn hidden_lines(shown: &str) -> &str {
    let found = shown.split_once("\nNot yours at the moment:\n");
    found.unwrap_or_else(|| panic!("{shown}")).1
}

const PULL: &str = "https://h.invalid/o/r/pull/12";

#[test]
fn a_gate_that_waits_for_others_is_hidden_and_counted_also_with_a_card() {
    play_on_one_terminal(|s| {
        at_gate(s);
        // Without a follower, every gate is for the person, with a card or without.
        says(s, "others", "#12 waits for a review by bob", &[]);
        s.run("tick");
        assert!(inbox(s).starts_with("1 needs you\n"));
        write_card(s, TITLE);
        let tip = s.tip("pefleet/a").trim().to_string();
        let card = format!("card --goal a --commit {tip} card.json");
        assert!(!s.run(&card).contains("hides it"));
        assert!(inbox(s).starts_with("1 needs you\n"));

        // As long as the follower has said nothing, nobody knows better.
        s.set("PEFLEET_FOLLOW", "follow/x");
        assert!(inbox(s).starts_with("1 needs you\n"));
        s.run("tick");
        let shown = inbox(s);
        let first = "nothing needs you · hidden: 1 waits for others\n";
        assert!(shown.starts_with(first), "{shown}");
        assert_eq!(
            hidden_lines(&shown),
            format!("a \"{TITLE}\" · others: #12 waits for a review by bob · {PULL}\n")
        );
        let said = s.run(&card);
        let why = "The inbox hides it while the goal waits for others.";
        assert!(said.contains(why), "{said}");

        // A question is always for the person.
        assert!(!s.run("card release card.json").contains("hides it"));
        let shown = inbox(s);
        let first = "1 needs you · hidden: 1 waits for others\n";
        assert!(shown.starts_with(first), "{shown}");

        // Expiry and a broken refresh both put the question back.
        let mut old = s.goal("a")["next_move"].clone();
        old["at"] = 5.into();
        s.edit("a", "next_move", old);
        let first = "2 need you";
        let shown = inbox(s);
        assert!(shown.starts_with(first), "{shown}");
        let why = "who has the next move is as of ";
        assert!(shown.contains(why), "{shown}");
        write(&s.home().join("says"), "no JSON");
        s.run("tick");
        let shown = inbox(s);
        assert!(shown.starts_with(first), "{shown}");
        assert!(shown.contains("the follower is broken: "), "{shown}");
    });
}

#[test]
fn a_gate_with_a_move_of_the_person_is_listed_and_says_what_it_is() {
    play_on_one_terminal(|s| {
        at_gate(s);
        s.set("PEFLEET_FOLLOW", "follow/x");
        for (next, text) in [
            ("others", "#12 waits for a review by bob"),
            ("you", "alice wants changes on #12"),
            ("merge", "#12 can be merged"),
            ("over", "#12 is merged"),
        ] {
            says(s, next, text, &[]);
            s.run("tick");
            let shown = inbox(s);
            let is_listed = shown.starts_with("1 needs you\n");
            assert_eq!(is_listed, next != "others", "{shown}");
            if is_listed {
                assert!(
                    shown.contains(&format!("\nNEXT MOVE\n  {text}, for ")),
                    "{shown}"
                );
                assert!(shown.contains(&format!("\n  {PULL}\n")), "{shown}");
                assert!(shown.contains("pefleet approve a\n"), "{shown}");
            }
        }
    });
}

#[test]
fn a_gate_that_waits_for_its_worker_is_hidden_until_a_watcher_asks_for_the_person() {
    play_on_one_terminal(|s| {
        s.extension("w/ci", "exit 0");
        at_gate_watched_by(s, &["w/ci"]);
        s.set("PEFLEET_FOLLOW", "follow/x");
        says(s, "worker", "#12 conflicts with its base", &[]);
        s.run("tick");
        // With 0, there is no time in which an errand could still come.
        s.set("PEFLEET_WATCH_SECS", "600");
        let first = "nothing needs you · hidden: 1 waits for a worker\n";
        let shown = inbox(s);
        assert!(shown.starts_with(first), "{shown}");
        assert_eq!(
            hidden_lines(&shown),
            format!("a · worker: #12 conflicts with its base · {PULL}\n")
        );

        // Nobody has sent the worker anything for long. It can be at a dialog, or the watcher does not mind.
        let known = s.goal("a")["next_move"].clone();
        let mut old = known.clone();
        old["since"] = 5.into();
        s.edit("a", "next_move", old);
        let shown = inbox(s);
        assert!(shown.starts_with("1 needs you\n"), "{shown}");
        let why = "#12 conflicts with its base. Its worker could repair it, but is not at it, for ";
        assert!(shown.contains(why), "{shown}");
        s.edit("a", "next_move", known);
        assert!(inbox(s).starts_with(first));

        s.set("PEFLEET_WATCH_SECS", "0");
        // The follower goes on saying that it is up to the worker, but the watcher knows more.
        s.extension("w/ci", "echo 'the login has expired'; exit 20");
        s.run("tick");
        let shown = inbox(s);
        assert!(shown.starts_with("1 needs you\n"), "{shown}");
        assert!(shown.contains("w/ci: the login has expired"), "{shown}");

        s.extension("w/ci", "printf 'ci:1\\nThe build fails\\n'; exit 10");
        s.behave("a", "working");
        s.run("tick");
        assert!(s.run("list").contains("working on an errand"));
        let shown = inbox(s);
        assert!(shown.starts_with(first), "{shown}");
        assert_eq!(
            hidden_lines(&shown),
            "a · worker: Its worker is on an errand.\n"
        );
        // Only the person can answer a dialog.
        s.edit("a", "dialog_since", Value::from(5));
        let shown = inbox(s);
        assert!(
            shown.starts_with("1 needs you, and goes first\n"),
            "{shown}"
        );
        assert!(shown.contains("Answer it there."), "{shown}");
    });
}

#[test]
fn with_a_follower_parked_goals_and_dialogs_are_listed_as_before() {
    play_on_one_terminal(|s| {
        at_gate(s);
        s.set("PEFLEET_FOLLOW", "follow/x");
        says(s, "others", "#12 waits for a review by bob", &[]);
        s.run("add parked B");
        s.edit("parked", "status", Value::from("park"));
        s.edit("parked", "parked_at", Value::from(5));
        s.edit("parked", "park_reason", Value::from("which format counts?"));
        s.run("add asks C");
        s.behave("asks", "blocked");
        s.run("tick");
        s.run("tick");
        let shown = inbox(s);
        let first = "2 need you, 1 first · hidden: 1 waits for others\n";
        assert!(shown.starts_with(first), "{shown}");
        assert!(shown.contains("which format counts?"), "{shown}");
        assert!(shown.contains("Answer it there."), "{shown}");
    });
}

#[test]
fn one_key_shows_what_is_hidden_and_hides_it_again() {
    play_on_one_terminal(|s| {
        at_gate(s);
        s.set("PEFLEET_FOLLOW", "follow/x");
        says(s, "others", "#12 waits for a review by bob", &[]);
        s.run("tick");
        let (mut view, mut inbox) = s.view("inbox");
        let screen = view.wait_until_it_shows("h shows 1 that waits for somebody else.");
        let first = "nothing needs you · hidden: 1 waits for others";
        assert!(screen.contains(first), "{screen}");
        send(&mut view, "h");
        let screen = view.wait_until_it_shows("WAIT FOR OTHERS");
        assert!(screen.contains("#12 waits for a review by bob"), "{screen}");
        send(&mut view, "h");
        view.wait_until_it_shows("h shows 1 that");
        send(&mut view, "q");
        assert_eq!(inbox.ends(), Some(0));
    });
}

/// A checker that leaves what it got in files, and then does this
fn checker(s: &mut Scene, then: &str) {
    s.set("PEFLEET_CARD_CHECK", "card/x");
    let keep = "dir=$PEFLEET_HOME/seen; mkdir -p \"$dir\"; echo \"$*\" > \"$dir/words\"; cat > \"$dir/card\"; env > \"$dir/env\"";
    s.extension("card/x", &format!("{keep}\n{then}\n"));
}

#[test]
fn a_checker_of_the_person_can_refuse_the_text_of_a_card() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        write_card(s, "Old");
        // Without the setting, the option changes nothing.
        s.run("card release --as-is card.json");
        checker(
            s,
            "grep -q Bad \"$dir/card\" || exit 0\necho 'title: say what is bad'\nexit 10",
        );
        s.set("PEFLEET_CARD_LANGUAGE", "Japanese");
        s.set("PEFLEET_GOAL_ID", "other");
        let seen = s.home().join("seen");

        // What pefleet refuses by itself needs no program.
        write(&s.dir().join("half.json"), r#"{"title": "Bad"}"#);
        assert!(
            s.refused("card release half.json")
                .contains("about is missing")
        );
        write_card(s, "Bad");
        let other = format!("card --goal search --commit {} card.json", "0".repeat(40));
        assert!(s.refused(&other).contains("Read what has changed"));
        assert!(!seen.exists());

        let said = s.refused("card release card.json");
        assert!(
            said.starts_with("the card was not stored. extensions/card/x wants its text changed:\ntitle: say what is bad\nChange the texts"),
            "{said}"
        );
        assert!(said.contains("add --as-is"), "{said}");
        let shown = inbox(s);
        assert!(
            shown.contains("\nOld\n") && !shown.contains("Bad"),
            "{shown}"
        );

        let read = |name: &str| fs::read_to_string(seen.join(name)).unwrap();
        assert_eq!(read("words"), "check\n");
        let got: Value = serde_json::from_str(&read("card")).unwrap();
        let wanted = json!({"card": {
            "title": "Bad",
            "about": "The search only looks at the text of a page.",
            "decide": "May this go onto main?",
            "recommend": "Yes.",
            "purpose":"Check the change","progress":"Built","obstacle":"Review pending","reason":"Checks passed","waits":"Release pending","unsure": "Nobody has tried it on a large site.",
            "blocks": null, "more": [], "options": [],
        }});
        assert_eq!(got, wanted);
        let env = read("env");
        assert!(env.contains("PEFLEET_CARD_LANGUAGE=Japanese\n"), "{env}");
        assert!(!env.contains("PEFLEET_GOAL_ID="), "{env}");

        fs::remove_dir_all(&seen).unwrap();
        // Nobody is there to write the text of a program anew.
        s.run("card ask --to x/y card.json");
        assert!(!seen.exists());
        s.run("card release --as-is card.json");
        assert!(!seen.exists());
        assert!(inbox(s).contains("\nBad\n"));
        write_card(s, "Good");
        let said = s.run("card release card.json");
        assert!(!said.contains("not checked"), "{said}");
        assert!(inbox(s).contains("\nGood\n"));
        assert!(
            s.refused("card --close release --as-is")
                .contains("usage: ")
        );
    });
}

#[test]
fn a_checker_that_fails_keeps_no_card_from_the_person() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_EXTENSION_TIMEOUT_SECS", "1");
        for (i, (then, why)) in [
            (
                "echo no login >&2; exit 1",
                "extensions/card/x is broken (exit code 1): no login",
            ),
            (
                "exit 10",
                "extensions/card/x is broken: it asked for a change without saying what",
            ),
            (
                "echo who knows; exit 20",
                "extensions/card/x is broken (exit code 20)",
            ),
            (
                "echo offline >&2; exit 30",
                "extensions/card/x cannot tell now: offline",
            ),
            (
                "sleep 30",
                "extensions/card/x took longer than 1s (PEFLEET_EXTENSION_TIMEOUT_SECS)",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            checker(s, then);
            write_card(s, &format!("Question {i}"));
            let said = s.run(&format!("card q{i} card.json"));
            let warning = format!("the card is stored, but its text was not checked: {why}");
            assert!(said.contains(&warning), "{said}");
            assert!(inbox(s).contains(&format!("\nQuestion {i}\n")));
        }
        s.set("PEFLEET_CARD_CHECK", "card/none");
        write_card(s, "Last");
        let said = s.run("card last card.json");
        assert!(
            said.contains("card/none, but there is no such extension"),
            "{said}"
        );
        assert!(inbox(s).contains("\nLast\n"));
    });
}

/// The checker does itself what another session can do while it runs.
#[test]
fn what_another_session_does_during_the_check_is_not_undone() {
    play_on_one_terminal(|s| {
        write_card(s, "Old");
        s.run("card release card.json");
        fs::rename(s.dir().join("card.json"), s.dir().join("old.json")).unwrap();
        write_card(s, "New");
        let pefleet = under_test();
        let other = |words: &str| format!("'{}' {words} >&2 || exit 1", pefleet.display());

        checker(s, &other("card release --as-is card.json"));
        let said = s.refused("card release old.json");
        assert!(said.contains("the card release has changed"), "{said}");
        let shown = inbox(s);
        assert!(
            shown.contains("\nNew\n") && !shown.contains("\nOld\n"),
            "{shown}"
        );

        checker(s, &other("card --close release"));
        s.refused("card release old.json");
        assert!(inbox(s).starts_with("nothing needs you\n"));
    });
}

/// A daemon that stays at a gate
pub fn waiting_daemon(s: &mut Scene) -> Daemon {
    s.set("PEFLEET_WAIT_HUMAN", "1");
    let daemon = s.daemon();
    s.wait_until("run waits", || s.log().contains("RUN waiting"));
    daemon
}

/// Say yes to the goal in view, once there is a question with this in it.
pub fn say_yes(view: &mut Pty, question: &str) {
    view.wait_until_it_shows("y yes");
    send(view, "y");
    view.wait_until_it_shows(question);
    send_later(view, "\r");
}

/// People copy it, so it has to do what the page says.
#[test]
fn the_example_of_the_page_does_only_what_was_chosen() {
    play_on_one_terminal(|s| {
        let page = fs::read_to_string(root().join("docs/EXTENSIONS.md")).unwrap();
        let begin = "#!/usr/bin/env bash\n# Watcher: asks before it deletes";
        let example = &page[page.find(begin).unwrap()..];
        let example = &example[..example.find("```").unwrap()];
        let example = example.replace("pefleet>=0.14", "");
        let delete = "touch \"$PEFLEET_GOAL_STATE/deleted\"";
        let example = example.replace("./delete-preview >&2", delete);
        assert!(example.contains(delete));
        s.extension_as_it_is("team/preview", &example);
        s.set("PEFLEET_WATCH_SECS", "0");
        s.repository();
        s.steps(&json!([
            {"name": "impl", "prompt": "I"},
            {"name": "look", "type": "gate", "watch": ["team/preview"]},
        ]));
        let cards = s.stage.dir.join("state/cards");
        let files = |dir: &Path| -> Vec<PathBuf> {
            let all = fs::read_dir(dir).into_iter().flatten();
            let all = all.map(|file| file.unwrap().path());
            all.filter(|file| file.extension().is_some_and(|end| end == "json"))
                .collect()
        };
        for (id, answer, deletes) in [
            (
                "a",
                json!({"answer": "text", "text": "Yes, but keep the data"}),
                false,
            ),
            (
                "b",
                json!({"answer": "option", "option": 1, "text": "Delete it"}),
                true,
            ),
        ] {
            s.run(&format!("add {id} A --steps-file steps.json"));
            s.behave(id, &format!("commit:{id}.txt"));
            for _ in 0..4 {
                s.run("tick");
            }
            let open = files(&cards);
            assert_eq!(open.len(), 1, "{}", s.log());
            let mut card: Value =
                serde_json::from_str(&fs::read_to_string(&open[0]).unwrap()).unwrap();
            assert_eq!(card["with"], id);
            let mut answer = answer;
            answer["at"] = json!(5);
            answer["via"] = json!("inbox");
            card["answers"] = json!([answer]);
            write(&open[0], &card.to_string());
            s.run("tick");
            assert_eq!(s.goal_dir(id).join("deleted").exists(), deletes);
            assert!(files(&cards).is_empty());
            let reports = files(&cards.join("closed")).into_iter();
            let reports: String = reports
                .map(|file| fs::read_to_string(file).unwrap())
                .collect();
            let report = if deletes {
                "Deleted it."
            } else {
                "Did nothing."
            };
            assert!(reports.contains(report), "{reports}");
        }
    });
}

/// The way from a watcher to the person and back, without an agent
#[test]
fn a_watcher_asks_the_person_and_acts_on_the_answer() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_WATCH_SECS", "0");
        s.repository();
        s.steps(&json!([
            {"name": "impl", "prompt": "I"},
            {"name": "look", "type": "gate", "watch": ["team/preview"]},
        ]));
        s.extension(
            "team/preview",
            r#"state=$("$PEFLEET_PROGRAM" card --state preview | jq -er .state) || exit 1
echo "$state" >>"$PEFLEET_GOAL_STATE/states"
case $state in
  open) exit 20 ;;
  none)
    jq -n '{title: "Delete the preview?", about: "A", decide: "D", recommend: "R", unsure: "U",
      options: ["Delete it", "Keep it"], yes: 1}' |
      "$PEFLEET_PROGRAM" card preview --to team/preview --with "$PEFLEET_GOAL_ID" - || exit 1
    echo "A question waits in pefleet inbox."
    exit 20 ;;
  answered)
    "$PEFLEET_PROGRAM" card --take preview --to team/preview >"$PEFLEET_GOAL_STATE/answer" || exit 1 ;;
  taken)
    "$PEFLEET_PROGRAM" card --take preview --to team/preview >"$PEFLEET_GOAL_STATE/again" || exit 1
    "$PEFLEET_PROGRAM" card --close preview --say "It is deleted." || exit 1 ;;
esac"#,
        );
        s.run("add a A --steps-file steps.json");
        s.behave("a", "commit:one.txt");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "gate", "{}", s.log());
        let files = s.goal_dir("a");
        let file = |name: &str| fs::read_to_string(files.join(name)).unwrap_or_default();
        while !file("states").contains("none") {
            s.run("tick");
        }
        let (mut view, _inbox) = s.view("inbox");
        // The goal itself is at its gate, and older.
        let screen = view.wait_until_it_shows("preview");
        send(&mut view, if screen.contains("CHOOSE") { "" } else { "j" });
        view.wait_until_it_shows("y as 1   1-2 pick");
        send_later(&mut view, "y");
        view.wait_until_it_shows("Answer 1, \"Delete it\", to");
        send_later(&mut view, "\r");
        // The goal waits too, so it is chosen now.
        view.wait_until_it_shows("Answered preview. u takes it back.");
        send(&mut view, "j");
        view.wait_until_it_shows("Nobody reads this: no daemon is running.");

        // Set back, because whoever looks after the queue would not hear of any answer for 2 minutes.
        let cards = s.stage.dir.join("state/cards");
        let cards = fs::read_dir(&cards)
            .unwrap()
            .map(|file| file.unwrap().path());
        let mut cards = cards.filter(|file| file.extension().is_some_and(|end| end == "json"));
        let path = cards.next().unwrap();
        let mut card: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let at = card["answers"][0]["at"].as_i64().unwrap();
        card["answers"][0]["at"] = json!(at - 121);
        write(&path, &card.to_string());
        let said = s.run("wait --timeout-min 0");
        assert!(!said.contains("preview has an answer"), "{said}");

        s.run("tick");
        s.run("tick");
        for (name, is_first) in [("answer", true), ("again", false)] {
            let answer: Value = serde_json::from_str(&file(name)).unwrap();
            assert_eq!(answer["option"], 1, "{answer}");
            assert_eq!(answer["taken_at"].is_null(), is_first, "{answer}");
        }
        view.wait_until_it_shows("It is deleted.");
        assert!(
            s.goal("a")["errands"].is_null(),
            "the worker has nothing to do"
        );

        // The program says itself that it has asked, so nobody hears of one question twice.
        write_card(s, TITLE);
        let before = s.notices();
        assert_eq!(s.run("card other card.json --to team/preview"), "");
        assert_eq!(s.notices(), before);
    });
}

#[test]
fn card_context_keeps_both_old_forms_and_their_choices() {
    play_on_one_terminal(|s| {
        let lines = "title: Keep the sample?\nabout: Demo ended. CI did not run.\ndecide: Choose its fate.\noptions: Keep it\nDelete it\nyes: 1\npick: 1\nrecommend: Reuse it.\npurpose: Check the change\nprogress: Built\nobstacle: Review pending\nreason: Checks passed\nwaits: Release pending\nunsure: Date unknown.";
        let card = json!({
            "title": "Keep the sample?", "about": "Demo ended. CI did not run.", "decide": "Choose its fate.",
            "options": ["Keep it", "Delete it"], "yes": 1,"pick":1,
            "recommend": "Reuse it.", "purpose":"Check the change","progress":"Built","obstacle":"Review pending","reason":"Checks passed","waits":"Release pending","unsure": "Date unknown."
        });
        for input in [lines.to_string(), card.to_string()] {
            write(&s.dir().join("sample"), &input);
            s.run("card demo sample");
            let text = inbox(s);
            assert!(!text.contains("[1]"), "{text}");
            let order = [
                "Keep the sample?",
                "WHY NOW / EVIDENCE",
                "Demo ended. CI did not run.",
                "CHOICES",
                "Choose its fate.",
                "CHOOSE",
                "1  Keep it",
                "2  Delete it",
                "Reuse it.",
                "Date unknown.",
            ];
            let positions =
                order.map(|s| text.find(s).unwrap_or_else(|| panic!("no {s} in\n{text}")));
            assert!(positions.is_sorted(), "{text}");
        }
    });
}

#[test]
fn card_openings_locate_the_action_before_the_evidence() {
    let docs = read(&root().join("docs/OPERATING.md"));
    let (_, examples) = docs
        .split_once("**Three fictional card openings.**")
        .unwrap();
    let (examples, _) = examples
        .split_once("**Hypothetical Japanese edit.**")
        .unwrap();
    let mut blocks = examples.split("\n```text\n").skip(1);
    for facts in [
        [
            "suggest a reply on your phone",
            "you must confirm it",
            "on your computer before it takes effect",
        ],
        [
            "When you select Publish",
            "Larkspur asks the review agent",
            "check the draft for missing links",
        ],
        [
            "when a draft fails its check",
            "Editors see the warning only in Drafts and Preview",
            "never on the editor canvas",
        ],
    ] {
        let (pair, _) = blocks.next().unwrap().split_once("\n```").unwrap();
        let (title, about) = pair.split_once('\n').unwrap();
        play_on_one_terminal(|s| {
            let card = json!({
                "title": title, "about": format!("{about} Evidence follows."),
                "decide": "Make this change?", "recommend": "Yes.", "purpose":"Check the change","progress":"Built","obstacle":"Review pending","reason":"Checks passed","waits":"Release pending","unsure": "Timing unknown."
            });
            write(&s.dir().join("card.json"), &card.to_string());
            s.run("card sample card.json");
            let text = inbox(s).split_whitespace().collect::<Vec<_>>().join(" ");
            let (top, rest) = text.split_once("WHY NOW / EVIDENCE").unwrap();
            assert!(top.contains(title), "{text}");
            let (evidence, _) = rest.split_once("CHOICES").unwrap();
            let (first, later) = evidence.split_once(". ").unwrap();
            assert!(later.contains("Evidence follows."), "{text}");
            let opening = format!("{title} {first}");
            for fact in facts {
                assert!(opening.contains(fact), "missing {fact} in {opening}");
            }
        });
    }
}

#[test]
fn a_decision_before_the_first_goal_is_stored_even_with_no_inbox_open() {
    let rules = read(&root().join("claude-plugin/skills/operate/cards.md"));
    play_on_one_terminal(|s| {
        let title = "File the missing row bug?";
        write_card(s, title);
        let said = s.run("card missing-row card.json");
        let warning = "No inbox is open";
        assert!(said.contains(warning), "{said}");
        assert!(rules.contains(warning) && rules.contains("already stored"));
        // The next session can check the same name before asking again.
        s.set("CODEX_THREAD_ID", "next");
        let state: Value = serde_json::from_str(&s.run("card --state missing-row")).unwrap();
        assert_eq!(state["state"], "open");
        let shown = s.run("inbox --here");
        assert_eq!(shown.matches(title).count(), 1, "{shown}");
        assert!(
            s.refused("card --take missing-row")
                .contains("nobody has answered")
        );
    });
}

fn until(s: &Scene, condition: &str) {
    write_card(s, "Release it?");
    let path = s.dir().join("card.json");
    let mut card: Value = serde_json::from_str(&read(&path)).unwrap();
    card["until"] = json!(condition);
    write(&path, &card.to_string());
}

#[test]
fn recheck_named_question_and_park_when_another_card_ends() {
    play_on_one_terminal(|s| {
        s.run("add a A");
        s.edit("a", "status", json!("park"));
        s.edit("a", "parked_at", json!(5));
        s.edit("a", "park_reason", json!("waiting for format"));
        write_card(s, "Format?");
        s.run("card format card.json");
        until(s, "card format answered");
        s.run("card release card.json");
        s.run("card --goal a card.json");
        let shown = inbox(s);
        assert!(shown.contains("2 wait for others"), "{shown}");
        assert!(s.run("list").contains("waiting for card format"));
        assert!(!s.run("wait --timeout-min 0").contains("waiting for format"));
        // The work can change while deferred. No log event announces that
        // the card no longer describes this stop.
        s.edit("a", "parked_at", json!(6));
        let changed = s.run("wait --json --timeout-min 0");
        assert!(
            changed.contains("wait_changed") && changed.contains("check the park"),
            "{changed}"
        );
        s.run("card --goal a card.json");
        s.run("wait --json --timeout-min 0");
        s.run("card --close format");
        assert!(inbox(s).contains("Release it?"));
        let news = s.run("wait --json --timeout-min 0");
        assert!(
            news.contains("wait_changed") && news.contains("release"),
            "{news}"
        );
        assert!(
            !s.run("wait --json --timeout-min 0")
                .contains("wait_changed")
        );
        assert_eq!(s.status("a"), "park");
    });
}

#[test]
fn recheck_date_and_report_condition_time() {
    play_on_one_terminal(|s| {
        s.run("add a A");
        until(s, "at 2099-01-01");
        s.run("card release card.json");
        assert!(inbox(s).contains("1 waits for others"));
        s.behave("a", "working");
        s.run("tick");
        let token = s.goal("a")["token"].as_str().unwrap().to_owned();
        s.run(&format!("card --goal a --park {token} card.json"));
        // Ask before the second in which the worker actually parks.
        thread::sleep(Duration::from_millis(1050));
        s.replies(
            "a",
            &format!("PEFLEET_NEED_HUMAN: {token} choose"),
            "idle 99",
        );
        s.run("tick");
        assert!(inbox(s).contains("2 wait for others"));
        thread::sleep(Duration::from_millis(1050));
        s.run("card --until 'at 2020-01-01' release");
        assert!(inbox(s).contains("Release it?"));
        let report: Value = serde_json::from_str(&s.run("insights --json")).unwrap();
        assert!(
            report["person"]["parked_condition_secs"]
                .as_i64()
                .unwrap_or(0)
                >= 1,
            "{report}"
        );
        assert!(
            report["cards"]["condition_secs"].as_i64().unwrap() >= 1,
            "{report}"
        );
    });
}

#[test]
fn recheck_failed_gate_lookup_restores_the_decision() {
    play_on_one_terminal(|s| {
        at_gate(s);
        s.set("PEFLEET_FOLLOW", "follow/x");
        says(s, "others", "waiting", &[]);
        s.run("tick");
        assert!(!inbox(s).contains("No card."));
        fs::remove_file(s.home().join("says")).unwrap();
        s.run("tick");
        let shown = inbox(s);
        assert!(shown.contains("No card."), "{shown}");
    });
}

#[test]
fn clarification_changes_the_next_card_and_counts_decisions_once() {
    play_on_one_terminal(|s| {
        s.repository();
        s.set("PEFLEET_CARD_LANGUAGE", "Japanese");
        let command = |cmd: &str| -> Value { serde_json::from_str(&s.run(cmd)).unwrap() };
        let guidance = "card --guidance operator";
        let pending = "clarification --pending";
        for i in 0..20 {
            if i == 19 {
                thread::sleep(Duration::from_secs(1));
                let earlier = command("insights --json");
                let pair = &earlier["clarifications"]["comparisons"][0];
                assert_eq!(pair["after"]["assessed"], 9, "{pair}");
                assert_eq!(pair["after"]["same_reason"], 0);
                assert!(pair["percentage_points"].is_null());
            }
            let guide = command(guidance);
            let stamp = guide["stamp"].as_str().unwrap();
            assert_eq!(guide.to_string().contains("workaround"), i >= 10);
            let gap = i == 9 || i == 19;
            let about = if gap {
                "Use a local copy."
            } else {
                "Readers cannot open the manual offline."
            };
            write(
                &s.dir().join("draft"),
                &format!(
                    "title: Cache the manual?\nabout: {about}\ndecide: Keep a local copy\nrecommend: Yes\npurpose: Check the change\nprogress: Built\nobstacle: Review pending\nreason: Checks passed\nwaits: Release pending\nunsure: Disk use\n"
                ),
            );
            let issue = format!("card release draft --guidance-used {stamp}");
            s.run(&issue);
            let stale = command(pending)[0]["revision"].as_str().unwrap().to_owned();
            s.run(&issue);
            s.refused(&format!("clarification --record {stale} decision"));
            let row = &command(pending)[0];
            let handle = row["revision"].as_str().unwrap();
            s.run(&format!(
                "clarification --record {handle} review disagreement new_request unrelated"
            ));
            if gap {
                let question = "Tell me when readers need the copy";
                edit_card(
                    s,
                    "answers",
                    json!([{"answer":"text","text":question,"via":"inbox","at":1}]),
                );
                let reply = taken(s);
                let explanation = "Readers cannot open the manual offline.";
                assert_eq!(reply["text"], question);
                assert!(!reply["card"]["about"].as_str().unwrap().contains("offline"));
                assert!(explanation.contains("offline"));
                let handle = command(pending)[0]["answers"][0]
                    .as_str()
                    .unwrap()
                    .to_owned();
                let record = format!(
                    "clarification --record {handle} absent supplied gap-background disagreement"
                );
                s.refused(&format!("clarification --record {handle} gap-background"));
                assert!(s.run(&record).contains("workaround"));
                s.run(&record);
                assert!(
                    !the_card(s).1["clarification_v1"]
                        .to_string()
                        .contains(question)
                );
                assert!(!command(guidance).to_string().contains(question));
                if i == 9 {
                    s.run(&format!(
                        "clarification --record {} decision",
                        row["revision"].as_str().unwrap()
                    ));
                    s.run("card --close release");
                    thread::sleep(Duration::from_secs(1));
                    continue;
                }
                s.run(&format!(
                    "card release draft --revision {} --guidance-used {stamp}",
                    row["revision"].as_str().unwrap()
                ));
            }
            edit_card(
                s,
                "answers",
                json!([{"answer":"yes","text":"","via":"inbox","at":2}]),
            );
            assert_eq!(taken(s)["answer"], "yes");
            s.run("card --close release");
        }
        write_card(s, "Not assessed");
        s.run("card other card.json");
        answer_in_the_file(s);
        thread::sleep(Duration::from_secs(1));
        let report = command("insights --json")["clarifications"].clone();
        assert_eq!(report["assessed"], 20, "{report}");
        assert_eq!(report["positive"], 2);
        assert_eq!(report["unknown"], 1);
        assert_eq!(report["reasons"]["background"], 2);
        for side in ["before", "after"] {
            assert_eq!(report["comparisons"][0][side]["assessed"], 10, "{report}");
            assert_eq!(report["comparisons"][0][side]["same_reason"], 1);
        }
        assert!(!report.to_string().contains("release"));
        assert!(!report.to_string().contains("offline"));
        assert_eq!(report["comparisons"][0]["language"], 1);
        assert_eq!(report["findings"].as_array().unwrap().len(), 1);
        assert!(report["comparisons"][0]["percentage_points"].is_null());
        let file = the_card(s).0;
        write(&file, "bad data");
        let damaged = s.run("insights --json");
        assert!(
            damaged.contains("cannot verify the retained cards")
                && !damaged.contains("\"clarifications\""),
            "{damaged}"
        );
    });
}

fn taken_park(s: &mut Scene) -> String {
    s.set("CODEX_THREAD_ID", "operator");
    s.run("add a A");
    s.edit("a", "status", json!("park"));
    s.edit("a", "parked_at", json!(5));
    s.edit("a", "park_reason", json!("waiting for format"));
    write_card(s, "Format?");
    s.run("card --goal a card.json");
    answer_in_the_file(s);
    let taken: Value = serde_json::from_str(&s.run("card --take --goal a")).unwrap();
    taken["answer_ref"].as_str().unwrap().to_owned()
}

#[test]
fn kept_park_declines_close_and_waits_for_a_later_target() {
    crate::scene::play_with_fake_clock(|s| {
        s.steps(&json!([{"name":"work","prompt":"I"},{"name":"look","type":"gate","only_if_asked":true}]));
        s.run("add a A --steps-file steps.json");
        s.behave("a", "working");
        s.run("tick");
        let token = s.goal("a")["token"].as_str().unwrap().to_owned();
        write_card(s, "Format?");
        s.run(&format!("card --goal a --park {token} card.json"));
        s.replies(
            "a",
            &format!("PEFLEET_NEED_HUMAN: {token} waiting for format"),
            "idle 99",
        );
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        s.set("CODEX_THREAD_ID", "operator");
        answer_in_the_file(s);
        let taken: Value = serde_json::from_str(&s.run("card --take --goal a")).unwrap();
        let reference = taken["answer_ref"].as_str().unwrap();
        let keep = format!("card --keep --goal a --from-answer {reference}");
        let report = "--say 'Recorded the choice'";
        s.refused(&format!("card --close --goal a {report}"));
        s.run(&format!("{keep} {report}"));
        s.refused("card --goal a --nothing-open");
        s.ahead(86401);
        let aged = inbox(s);
        assert!(
            aged.contains("nothing needs you")
                && aged.contains("Recorded the choice")
                && !aged.contains("nobody has said"),
            "{aged}"
        );
        s.set("CODEX_THREAD_ID", "successor");
        s.refused(&format!("{keep} {report}"));
        let recovered: Value =
            serde_json::from_str(&s.run("card --take --goal a --again")).unwrap();
        assert_eq!(recovered["answer_ref"], reference);
        assert_eq!(recovered["park_follow_up"]["report"], "Recorded the choice");
        let shown = inbox(s);
        assert!(
            shown.contains("Recorded the choice") && !shown.contains("No card"),
            "{shown}"
        );
        assert!(
            shown.contains("operator to identify") && !shown.contains("nobody has said"),
            "{shown}"
        );
        assert!(s.run("list").contains("operator"));
        assert!(s.run("wait --card a --timeout-min 0").contains("operator"));
        assert!(s.run("wait --json --timeout-min 0").contains("operator"));
        let before = the_card(s).1;
        let bind = format!("{keep} --until 'goal fix done'");
        s.refused(&bind);
        s.refused("card --until 'at 2099-01-01' --goal a");
        assert_eq!(the_card(s).1, before);
        s.run("add fix Fix");
        s.run(&bind);
        let bound = the_card(s).1;
        s.run(&bind);
        s.run(&format!("{keep} {report}"));
        assert_eq!(the_card(s).1, bound);
        assert!(inbox(s).contains("1 waits for others"));
        assert!(s.run("list").contains("waiting for goal fix done"));
        assert!(
            !s.run("wait --json --timeout-min 0")
                .contains("waiting for format")
        );
        s.ahead(86411);
        let report: Value = serde_json::from_str(&s.run("insights --json")).unwrap();
        assert!(
            report["person"]["parked_condition_secs"]
                .as_i64()
                .unwrap_or_default()
                >= 9,
            "{report}"
        );
        s.edit("fix", "status", json!("park"));
        s.edit("fix", "parked_at", json!(6));
        s.edit("fix", "park_reason", json!("needs a choice"));
        let news = s.run("wait --json --timeout-min 0");
        assert!(
            news.contains("wait_changed") && news.contains("operator"),
            "{news}"
        );
        let shown = inbox(s);
        assert!(
            shown.contains("Recorded the choice") && shown.contains("needs a choice"),
            "{shown}"
        );
        assert!(
            !s.run("wait --json --timeout-min 0")
                .contains("wait_changed")
        );
        assert_eq!(s.status("a"), "park");

        // Block the temporary file after a replacement has started reading stdin.
        let (path, old) = the_card(s);
        let key = path.file_stem().unwrap().to_str().unwrap();
        let replace = format!("card --goal a --from-answer {reference} --as-is");
        let mut child = s
            .pefleet(&format!("{replace} -"))
            .stdin(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let blocked = path.with_file_name(format!(".{key}.{}", child.id()));
        fs::create_dir(&blocked).unwrap();
        write_card(s, "New decision?");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(read(&s.dir().join("card.json")).as_bytes())
            .unwrap();
        let result = child.wait_with_output().unwrap();
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("cannot write"),
            "{result:?}"
        );
        assert_eq!(the_card(s).1, old);
        assert!(closed_cards(s).is_empty());

        // A crash after linking must not create two visible reports.
        let alias = path.with_file_name("closed").join(format!(
            "{key}.{}.json",
            old["asked_at"].as_i64().unwrap() + 86400
        ));
        fs::hard_link(&path, &alias).unwrap();
        assert_eq!(inbox(s).matches("Recorded the choice").count(), 1);
        s.run(&format!("{replace} card.json"));
        s.refused(&format!("{replace} card.json"));
        assert_eq!(closed_cards(s).len(), 1);
        assert!(inbox(s).contains("New decision?"));
    });
}

#[test]
fn kept_park_checks_the_latest_reply_and_stop_and_preserves_reports() {
    play_on_one_terminal(|s| {
        let reference = taken_park(s);
        s.run("add fix Fix");
        let keep = format!(
            "card --keep --goal a --from-answer {reference} --until 'goal fix done' --say 'First report'"
        );
        s.run(&keep);
        s.run("wait --json --timeout-min 0");
        s.edit("fix", "status", json!("done"));
        assert!(
            s.run("wait --json --timeout-min 0")
                .contains("wait_changed")
        );
        assert!(inbox(s).contains("First report"));
        s.edit("fix", "status", json!("pending"));
        let mut replies = the_card(s).1["answers"].clone();
        replies
            .as_array_mut()
            .unwrap()
            .push(json!({"answer":"text","text":"Changed","at":10,"via":"inbox"}));
        edit_card(s, "answers", replies);
        s.refused(&keep);
        assert!(!s.run("list").contains("waiting for goal fix done"));
        let taken: Value = serde_json::from_str(&s.run("card --take --goal a")).unwrap();
        let next = taken["answer_ref"].as_str().unwrap();
        s.refused(&keep);
        s.refused("card --goal a card.json");
        s.run(&format!("card --keep --goal a --from-answer {next} --say 'Second report' --until 'goal fix done'"));
        s.edit("a", "token", json!("another"));
        s.refused(&format!(
            "card --keep --goal a --from-answer {next} --say 'Second report'"
        ));
        assert!(!s.run("list").contains("waiting for goal fix done"));
        s.edit("a", "parked_at", json!(7));
        s.refused(&format!(
            "card --keep --goal a --from-answer {next} --say 'Second report'"
        ));
        assert!(!s.run("list").contains("waiting for goal fix done"));
        assert!(inbox(s).contains("No card"));
        write_card(s, "Another question?");
        s.run("card --goal a card.json");
        assert!(inbox(s).contains("Another question?"));
        s.refused(&format!(
            "card --close --goal a --from-answer {next} --say 'Stale'"
        ));
        let archive = closed_cards(s);
        assert!(
            archive
                .iter()
                .any(|c| c.to_string().contains("First report")
                    && c.to_string().contains("Second report"))
        );
    });
}

#[test]
fn standalone_decision_and_legacy_question() {
    play_on_one_terminal(|s| {
        let path = s.dir().join("format");
        let question = json!({"title":"Which export for orders?", "purpose":"Import orders",
            "about":"The importer rejected JSON.", "progress":"Orders ready", "obstacle":"JSON refused",
            "decide":"Export JSON or CSV", "options":["JSON","CSV"], "pick":2,
            "recommend":"CSV", "reason":"Only CSV is accepted", "waits":"Import awaits export", "unsure":"Large batches"});
        write(&path, &question.to_string());
        s.run("card format format");
        let shown = inbox(s);
        for field in [
            "Import orders",
            "Orders ready",
            "JSON refused",
            "2  CSV",
            "Only CSV is accepted",
            "Import awaits export",
            "option",
            "free text",
        ] {
            assert!(shown.contains(field), "{shown}");
        }
        let (saved, mut old) = the_card(s);
        for key in ["purpose", "progress", "obstacle", "reason", "waits", "pick"] {
            old.as_object_mut().unwrap().remove(key);
            for bad in [Value::Null, json!("  "), json!(false)] {
                let mut invalid = question.clone();
                invalid[key] = bad;
                write(&path, &invalid.to_string());
                assert!(s.refused("card format --as-is format").contains(key));
            }
        }
        for bad in [0, 3] {
            let mut invalid = question.clone();
            invalid["pick"] = bad.into();
            write(&path, &invalid.to_string());
            assert!(s.refused("card format format").contains("pick"));
        }
        assert_eq!(the_card(s).1["pick"], 2);
        write(&saved, &old.to_string());
        let shown = inbox(s);
        assert!(
            shown.contains("Which export")
                && shown.contains("free text")
                && shown.contains("2  CSV"),
            "{shown}"
        );
    });
}

#[test]
fn standalone_park_and_condition_have_different_replies() {
    play_on_one_terminal(|s| {
        assert!(
            s.refused("add a PRIVATE --purpose '   '")
                .contains("purpose")
        );
        s.run("add a PRIVATE --purpose 'Verify import'");
        s.edit("a", "status", json!("park"));
        s.edit("a", "parked_at", json!(5));
        s.edit("a", "park_reason", json!("waiting for fixture"));
        assert!(!inbox(s).contains("PRIVATE"));
        let file = s.dir().join("check");
        let common = "about: The import check stopped.\nprogress: Built\nobstacle: Fixture missing\nwaits: Test awaits fixture\nunsure: CI";
        write(
            &file,
            &format!(
                "title: Provide fixture?\n{common}\ndecide: Supply or skip\nrecommend: Supply\nreason: Needed for coverage"
            ),
        );
        s.run("card --goal a check");
        let shown = inbox(s);
        assert!(
            shown.contains("Verify import")
                && shown.contains("yes")
                && shown.contains("free text")
                && !shown.contains("PRIVATE"),
            "{shown}"
        );
        let (saved, mut old) = the_card(s);
        assert!(!old.to_string().contains("PRIVATE"));
        for key in ["purpose", "progress", "obstacle", "reason", "waits"] {
            old.as_object_mut().unwrap().remove(key);
        }
        write(&saved, &old.to_string());
        let legacy = inbox(s);
        assert!(
            legacy.contains("Provide fixture?")
                && legacy.contains("free text")
                && !legacy.contains("PRIVATE"),
            "{legacy}"
        );
        let wait = format!("title: Waiting for fixture\n{common}\nwait_only: true");
        write(&file, &wait);
        assert!(s.refused("card --goal a check").contains("until"));
        s.run("add fixture Generate");
        write(&file, &format!("{wait}\nuntil: goal fixture done"));
        s.run("card --goal a check");
        let hidden = inbox(s);
        assert!(
            hidden.contains("No decision requested")
                && hidden.contains("waiting for goal fixture done"),
            "{hidden}"
        );
        write(&file, &format!("{wait}\nuntil: at 2020-01-01"));
        s.run("card --goal a check");
        let shown = inbox(s);
        assert!(
            shown.contains("No decision")
                && shown.contains("Test awaits fixture")
                && shown.contains("free text")
                && !shown.contains("your decision")
                && !shown.contains("CHOICES"),
            "{shown}"
        );
        assert_eq!(the_card(s).1["purpose"], "Verify import");
        s.refused("card --goal a --until 'only the person can end this'");
        edit_card(
            s,
            "answers",
            json!([{"answer":"text","text":"Fixture received","at":7,"via":"inbox"}]),
        );
        let reply = s.run("card --take --goal a");
        assert!(!reply.contains("PRIVATE"));
        let taken: Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(taken["card"]["until"], "at 2020-01-01");
        assert_eq!(taken["card"]["purpose"], "Verify import");
        assert_eq!(s.status("a"), "park");
    });
}

#[test]
fn standalone_review_explains_the_verdict() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        let file = s.dir().join("review");
        let command = format!(
            "card --goal search --commit {} review",
            s.tip("pefleet/search").trim()
        );
        let review = "title: Approve tag search?\npurpose: Find tagged pages\nabout: Search now checks tags.\nprogress: Index built\nobstacle: Existing pages lack tags\nwaits: Deployment awaits review\ndecide: Accept index or revise\nrecommend: Accept\nunsure: Scale";
        write(&file, review);
        assert!(s.refused("card --goal search review").contains("reason"));
        assert!(s.refused(&command).contains("reason"));
        let long = review.replace(
            "Search now checks tags.",
            &format!("Search now checks tags.\n{}", "evidence\n".repeat(25)),
        );
        write(&file, &format!("{long}\nreason: Search tests passed"));
        s.run(&command);
        let shown = inbox(s);
        assert!(shown.find("Index built").unwrap() < shown.find("evidence").unwrap());
        for field in [
            "Find tagged pages",
            "Index built",
            "Existing pages lack tags",
            "Search tests passed",
            "Deployment awaits review",
            "verdict",
            "free text",
        ] {
            assert!(shown.contains(field), "{shown}");
        }
    });
}
