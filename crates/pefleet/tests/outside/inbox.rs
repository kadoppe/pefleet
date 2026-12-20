//! `pefleet card` and `pefleet inbox`, next to a queue that moves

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

pub const TITLE: &str = "Ｌｅｔ search include ｔａｇｓ？";

pub fn write_card(s: &Scene, title: &str) {
    let card = json!({
        "title": title,
        "about": "The search only looks at the text of a page.",
        "decide": "May this go onto main?",
        "recommend": "Yes.",
        "unsure": "Nobody has tried it on a large site.",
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
            "search: Include tags in the search\n",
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
    let from = request.find("\nPEFLEET_SANDBOX=").expect("a command");
    let to = request.find("\nCARD\n").expect("its end");
    format!("{}\nCARD\n", &request[from..to])
}

/// The same on every terminal
pub fn write_as_the_request_says(s: &Scene, tip: &str) -> String {
    write_with(s, tip, "")
}

/// `before` is what the shell of the worker does first.
fn write_with(s: &Scene, tip: &str, before: &str) -> String {
    let command = card_command(s).replace("SHA", tip).replace(
        "title: the question, on one line of at most 100 characters",
        &format!("title: {TITLE}"),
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
        write(&file, &card.to_string());
        s.run("card release card.json --from notes");
        edit_card(s, "asked_at", json!(1));
        let (file, mut original) = the_card(s);
        write_card(s, "When?");
        s.run("card timing card.json --from notes");
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("Which format?");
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
fn a_text_typed_in_the_view_reaches_the_agent_and_its_report_comes_back() {
    play_on_one_terminal(|s| {
        let (mut view, _inbox) = view_with_question(s);
        // While somebody can answer there, nothing has to be said in the chat.
        let said = s.run("card release card.json --from notes");
        assert!(!said.contains("No inbox is open"), "{said}");

        send(&mut view, "a");
        view.wait_until_it_shows("To the agent, about");
        let first = "\u{307e}\u{305a}CSV\u{3002}".as_bytes();
        view.keys.write_all(&first[..4]).unwrap();
        thread::sleep(Duration::from_millis(200));
        view.keys.write_all(&first[4..]).unwrap();
        // Letters are letters here.
        send_later(&mut view, "\nqyu \u{6b21}");
        let screen = view.wait_until_it_shows("qyu \u{6b21}");
        assert!(screen.contains("\u{307e}\u{305a}CSV\u{3002}"), "{screen}");
        send_later(&mut view, "\r");
        view.wait_until_it_shows("Not read yet.");
        // The person has thought again.
        send(&mut view, "u");
        view.wait_until_it_shows("Taken back.");
        assert!(
            s.refused("card --take release")
                .contains("nobody has answered")
        );
        view.wait_until_it_shows("y yes");

        send(&mut view, "a");
        view.wait_until_it_shows("To the agent, about");
        // What was sent is there again.
        send_later(&mut view, "!");
        send_later(&mut view, "\r");
        view.wait_until_it_shows("Not read yet.");
        let answer = taken(s);
        assert_eq!(answer["answer"], "text", "{answer}");
        assert_eq!(
            answer["text"], "\u{307e}\u{305a}CSV\u{3002}\nqyu \u{6b21}!",
            "{answer}"
        );
        let screen = view.wait_until_it_shows(" ago. Read ");
        assert!(!screen.contains("Not here"), "{screen}");
        assert!(!screen.contains("u take back"), "{screen}");
        // Another question with the same name is as new as with another one.
        let before = s.notices();
        s.run("card release card.json --from notes");
        s.run("card release card.json --from notes");
        assert_eq!(s.notices(), before + 1);
        view.wait_until_it_shows("y yes");
        send(&mut view, "y");
        view.wait_until_it_shows("Answer yes to");
        send_later(&mut view, "\r");
        view.wait_until_it_shows("Not read yet.");
        assert_eq!(taken(s)["answer"], "yes");
        s.run("card --close release --say 'CSV it is.'");
        let screen = view.wait_until_it_shows("CSV it is.");
        assert!(screen.contains(" CLOSED WITH A REPORT"), "{screen}");
        assert!(screen.contains("nothing needs you"), "{screen}");
    });
}

#[test]
fn keys_that_come_in_one_piece_answer_nothing() {
    play_on_one_terminal(|s| {
        let (mut view, _inbox) = view_with_question(s);
        for paste in ["y\r", "yes\r", "a\rall of this\r", "\x1b[200~y\r\x1b[201~"] {
            send_later(&mut view, paste);
            thread::sleep(Duration::from_millis(500));
            send(&mut view, "\x1b");
            view.wait_until_it_shows("y yes");
            assert!(
                s.refused("card --take release")
                    .contains("nobody has answered"),
                "{paste:?}"
            );
        }
        // Also not in two pieces, if the second one comes before anybody could have read the question.
        send(&mut view, "y");
        view.wait_for_times("Answer yes to", 2);
        send(&mut view, "\r");
        thread::sleep(Duration::from_millis(500));
        send(&mut view, "\x1b");
        view.wait_until_it_shows("  y yes");
        assert!(
            s.refused("card --take release")
                .contains("nobody has answered")
        );
        // While somebody writes, only an enter that comes alone sends, and not right after the place has opened.
        for parts in [&["one\rtwo\r"][..], &["\r\r"], &["one\r", "two\r"]] {
            send(&mut view, "a");
            view.wait_until_it_shows("To the agent, about");
            thread::sleep(Duration::from_millis(500));
            for part in parts {
                send(&mut view, part);
            }
            thread::sleep(Duration::from_millis(500));
            let refused = s.refused("card --take release");
            assert!(refused.contains("nobody has answered"), "{parts:?}");
            send(&mut view, "\x1b");
            view.wait_until_it_shows("  y yes");
        }
        // A paste in pieces, of which one is only the end of a line
        send(&mut view, "a");
        view.wait_until_it_shows("To the agent, about");
        send_later(&mut view, "one");
        send_later(&mut view, "\r");
        thread::sleep(Duration::from_millis(5));
        send(&mut view, "two");
        view.wait_until_it_shows("two");
        assert!(
            s.refused("card --take release")
                .contains("nobody has answered")
        );
        send(&mut view, "\x1b");
        view.wait_until_it_shows("  y yes");
        // A long paste without marks. What is behind it presses no keys either.
        send(&mut view, "a");
        view.wait_until_it_shows("To the agent, about");
        thread::sleep(Duration::from_millis(500));
        send(&mut view, &format!("{}n", "xxx\r".repeat(700)));
        thread::sleep(Duration::from_millis(700));
        let screen = view.wait_until_it_shows("To the agent, about");
        assert!(!screen.contains("Answer no to"), "{screen}");
        assert!(
            s.refused("card --take release")
                .contains("nobody has answered")
        );
        send(&mut view, "\x1b");
        view.wait_until_it_shows("  y yes");
        // Something has written over the view. That says nothing about the answer.
        send(&mut view, "y\x0c");
        view.wait_until_it_shows("Answer yes to");
        send_later(&mut view, "\r\x0c");
        view.wait_until_it_shows("Not read yet.");
        assert_eq!(taken(s)["answer"], "yes");
    });
}

#[test]
fn a_long_text_is_written_in_the_editor_and_sent_from_the_view() {
    play_on_one_terminal(|s| {
        let editor = s.dir().join("editor");
        write(
            &editor,
            "#!/bin/sh\ncp \"$2\" seen\n{ echo \"from $1\"; cat seen; } > \"$2\"\nexit \"$(cat code)\"\n",
        );
        write(&s.dir().join("code"), "1");
        s.set("VISUAL", &format!("sh '{}' editor", editor.display()));
        let (mut view, _inbox) = view_with_question(s);
        send(&mut view, "a");
        view.wait_until_it_shows("To the agent, about");
        send_later(&mut view, "short");
        view.wait_until_it_shows("short");
        send(&mut view, "\x07");
        let screen = view.wait_until_it_shows("has failed");
        assert!(!screen.contains("from editor"), "{screen}");
        write(&s.dir().join("code"), "0");
        send(&mut view, "\x07");
        view.wait_until_it_shows("from editor");
        let seen = std::fs::read_to_string(s.dir().join("seen")).unwrap();
        assert!(
            seen.starts_with("short\n") && seen.contains(TITLE),
            "{seen}"
        );
        assert!(
            s.refused("card --take release")
                .contains("nobody has answered")
        );
        send_later(&mut view, "\r");
        view.wait_until_it_shows("Not read yet.");
        assert_eq!(taken(s)["text"], "from editor\nshort");
    });
}

#[test]
fn a_terminal_that_an_agent_has_opened_takes_no_answers() {
    play_on_one_terminal(|s| {
        write_card(s, TITLE);
        s.run("card release card.json --from notes");
        s.set("CLAUDE_CODE_SESSION_ID", "me");
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("was opened by an agent");
        let said = s.run("card release card.json --from notes");
        assert!(said.contains("No inbox is open"), "{said}");
        send(&mut view, "y");
        thread::sleep(Duration::from_millis(500));
        send(&mut view, "\r");
        view.wait_until_it_shows("was opened by an agent");
        assert!(
            s.refused("card --take release")
                .contains("nobody has answered")
        );

        // The same at a gate, with or without a card
        s.run("card --close release");
        goal_at_gate(s);
        let (_daemon, tip) = (waiting_daemon(s), s.tip("pefleet/search"));
        for _ in 0..2 {
            view.wait_until_it_shows(&tip[..7]);
            view.wait_until_it_shows("was opened by an agent");
            send(&mut view, "y");
            send_later(&mut view, "\r");
            send(&mut view, "nno");
            send_later(&mut view, "\r");
            thread::sleep(Duration::from_millis(500));
            assert_eq!(verdicts(s), [""; 0]);
            assert_eq!(s.step("search"), "2/3 look");
            assert!(!s.log().contains("VERDICT"), "{}", s.log());
            write_card(s, TITLE);
            s.run(&format!(
                "card --goal search --commit {} card.json",
                tip.trim()
            ));
            view.wait_until_it_shows("May this go onto main?");
        }
    });
}

#[test]
fn at_a_gate_the_agent_gets_a_text_also_when_the_goal_has_moved_on() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        write_card(s, TITLE);
        let tip = s.tip("pefleet/search").trim().to_string();
        s.run(&format!("card --goal search --commit {tip} card.json"));
        // The view asks when it starts. Asking again only because of an answer would take too long.
        s.before_git("pefleet/search", 2, "sleep 3");
        let (mut view, _inbox) = s.view("inbox");
        let screen = view.wait_until_it_shows("a write");
        assert!(
            screen.contains("Answer here, or in the chat of"),
            "{screen}"
        );
        // Wait for what git says. An answer must not bring the doubt back, not even for one picture.
        while view.screen().contains("git has not answered") {}
        let before = view.text().len();
        send(&mut view, "a");
        view.wait_until_it_shows("To the agent, about");
        send_later(&mut view, "Why so?");
        send_later(&mut view, "\r");
        view.wait_until_it_shows("Not read yet.");
        assert!(!view.text()[before..].contains("git has not answered"));

        s.run("approve search");
        assert_eq!(s.step("search"), "3/3 again");
        // The next gate is in the place of this one, and the answer is an entry of its own.
        let screen = view.wait_until_it_shows("at again for");
        assert!(screen.contains("YOU HAVE ANSWERED"), "{screen}");
        assert!(!screen.contains("search new"), "{screen}");
        send(&mut view, "G");
        view.wait_until_it_shows("The goal has moved on.");
        let said = s.run("card --take --goal search");
        // Behind the answer, there is a warning.
        let mut values = serde_json::Deserializer::from_str(&said).into_iter::<Value>();
        let answer = values.next().unwrap().unwrap();
        assert!(said.contains("Ask again before you act"), "{said}");
        assert_eq!(answer["text"], "Why so?", "{answer}");
        assert_eq!(answer["fit"], "over", "{answer}");
        s.run("card --close --goal search --say 'It was only a question.'");
        view.wait_until_it_shows(" CLOSED WITH A REPORT");
    });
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

        // The answer stays, and the list says that it may be wrong.
        let mut old = s.goal("a")["next_move"].clone();
        old["at"] = 5.into();
        s.edit("a", "next_move", old);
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
            "unsure": "Nobody has tried it on a large site.",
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

#[test]
fn a_queue_has_the_name_of_its_project_in_every_view() {
    play_on_one_terminal(|s| {
        s.run("add a A");
        s.edit("a", "status", Value::from("park"));
        s.edit("a", "parked_at", Value::from(5));
        s.edit("a", "park_reason", Value::from("which format counts?"));
        // Two projects, both with their queue in a directory of the same name
        let top = s.stage.dir.to_path_buf();
        for project in ["shop", "wiki"] {
            let home = top.join(project).join(".local/pefleet");
            fs::create_dir_all(&home).unwrap();
            for file in ["queue.json", ".sandbox"] {
                fs::copy(s.home().join(file), home.join(file)).unwrap();
            }
            s.set("PEFLEET_HOME", home.to_str().unwrap());
            // The daemon leaves the note by which the views find the queue, and ends.
            s.run("run");
        }

        let said = s.run("state --all");
        let names = said.lines().map(|line| {
            let object: Value = serde_json::from_str(line).unwrap();
            object["queue"]["name"].as_str().unwrap().to_string()
        });
        assert_eq!(names.collect::<Vec<_>>(), ["wiki", "shop"]);
        let shown = inbox(s);
        for name in ["\nwiki/a · ", "\nshop/a · "] {
            assert!(shown.contains(name), "no {name:?} in\n{shown}");
        }
        // A second queue in one of them, and a path that is not the shortest
        let home = top.join("shop/.pefleet");
        fs::create_dir_all(&home).unwrap();
        for file in ["queue.json", ".sandbox"] {
            fs::copy(s.home().join(file), home.join(file)).unwrap();
        }
        s.set("PEFLEET_HOME", home.to_str().unwrap());
        s.run("run");
        s.set("PEFLEET_HOME", "wiki/../shop/.local/pefleet");
        for (view, second) in [("inbox", "shop/.local/a"), ("top --all", "shop/.loc…/a")] {
            let (mut pty, mut view) = s.view(view);
            let screen = pty.wait_until_it_shows("shop/a");
            for name in ["wiki/a", second] {
                assert!(screen.contains(name), "no {name:?} in\n{screen}");
            }
            assert!(!screen.contains("pefleet/a"), "{screen}");
            assert!(screen.contains("NEEDS YOU"), "{screen}");
            assert!(!screen.contains("THE OTHERS"), "{screen}");
            pty.keys.write_all(b"q").unwrap();
            assert_eq!(view.ends(), Some(0));
        }
    });
}

/// A daemon that stays at a gate
pub fn waiting_daemon(s: &mut Scene) -> Daemon {
    s.set("PEFLEET_WAIT_HUMAN", "1");
    let daemon = s.daemon();
    s.wait_until("run waits", || s.log().contains("RUN waiting"));
    daemon
}

/// The verdicts that a round has still to apply
fn verdicts(s: &Scene) -> Vec<String> {
    let files = std::fs::read_dir(s.home().join("verdicts"));
    let names = files.into_iter().flatten();
    let names = names.map(|file| file.unwrap().file_name().into_string().unwrap());
    names.filter(|name| name.contains("inbox-")).collect()
}

/// Say yes to the goal in view, once there is a question with this in it.
pub fn say_yes(view: &mut Pty, question: &str) {
    view.wait_until_it_shows("y yes");
    send(view, "y");
    view.wait_until_it_shows(question);
    send_later(view, "\r");
}

#[test]
fn a_yes_opens_the_gate_and_a_no_sends_the_work_back_with_the_text() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        let tip = s.tip("pefleet/search").trim().to_string();
        let _daemon = waiting_daemon(s);
        let (mut view, _inbox) = s.view("inbox");
        let question = format!(
            "Nobody has looked at search for you. Approve it at {}? Next: again.",
            &tip[..7]
        );
        say_yes(&mut view, &question);
        // The file is moved after the goal.
        let applied = || {
            std::fs::read_dir(s.home().join("verdicts/applied"))
                .ok()?
                .next()
        };
        s.wait_until("the yes is applied", || applied().is_some());
        assert_eq!(s.step("search"), "3/3 again");
        // The log comes after the file.
        s.wait_until("the log has the yes", || {
            s.log()
                .contains("VERDICT search: approved gate look (by inbox, inbox-search-")
        });
        let file = applied().unwrap().unwrap();
        let verdict = std::fs::read_to_string(file.path()).unwrap();
        let verdict: Value = serde_json::from_str(&verdict).unwrap();
        assert_eq!(verdict["commit"], tip, "{verdict}");

        view.wait_until_it_shows("at again for");
        s.behave("search", "working");
        send(&mut view, "n");
        view.wait_until_it_shows("Send search back to impl. What has to change?");
        send_later(&mut view, "Ｆａｓｔｅｒ, please");
        send_later(&mut view, "\r");
        s.wait_until("the work goes back", || s.step("search") == "1/3 impl");
        s.wait_until("the worker hears why", || {
            s.last_request("search").contains("Ｆａｓｔｅｒ, please")
        });
        view.wait_until_it_shows("Nothing needs you.");
    });
}

#[test]
fn at_a_gate_for_questions_the_worker_gets_the_answer_with_what_it_has_asked() {
    play_on_one_terminal(|s| {
        s.repository();
        s.steps(&json!([
            {"name": "design", "prompt": "D"},
            {"name": "decisions", "type": "gate", "only_if_asked": true},
            {"name": "impl", "prompt": "I"},
        ]));
        s.run("add search 'Include tags in the search' --steps-file steps.json");
        s.behave("search", "working");
        s.run("tick");
        let ask = |s: &Scene, decide: &str| {
            let card = json!({"title": "Which format?", "about": "A", "decide": decide, "recommend": "1: the new\n2: no",
                "unsure": "U"});
            write(&s.dir().join("card.json"), &card.to_string());
            let tip = s.tip("pefleet/search");
            s.run(&format!(
                "card --goal search --commit {} card.json",
                tip.trim()
            ));
            s.finish("search");
        };
        ask(s, "1. Old or new?\n2. Both?");
        s.run("tick");
        assert_eq!(s.step("search"), "2/3 decisions", "{}", s.log());
        let _daemon = waiting_daemon(s);
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("a write");
        send(&mut view, "a");
        view.wait_until_it_shows("Your answer for the worker of search");
        send_later(&mut view, "1: the old");
        send_later(&mut view, "\r");
        s.wait_until("the design goes back", || s.step("search") == "1/3 design");
        let expected = "A person has answered what you asked.";
        s.wait_until("the worker hears it", || {
            s.last_request("search").contains(expected)
        });
        let request = s.last_request("search");
        let answer = "- (from decisions) 1: the old\n\nThis is what was asked:\n\n> 1. Old or new?\n> 2. Both?\n\n\
                      This was recommended:\n\n> 1: the new\n> 2: no\n";
        assert!(request.contains(answer), "{request}");

        // While it counts as launching, there is nothing to decide about it.
        s.wait_until("the worker is at it", || s.status("search") == "running");
        ask(s, "1. Really?");
        s.wait_until("it asks again", || s.step("search") == "2/3 decisions");
        view.wait_until_it_shows("1. Really?");
        let tip = s.tip("pefleet/search");
        let question = format!(
            "Take all recommendations for search at {}? Next: impl.",
            &tip[..7]
        );
        say_yes(&mut view, &question);
        s.wait_until("the code begins", || s.step("search") == "3/3 impl");
    });
}

#[test]
fn a_yes_is_only_for_the_work_that_was_shown() {
    play_on_one_terminal(|s| {
        s.repository();
        s.steps(&json!([
            {"name": "design", "prompt": "D", "done_when": {"artifacts": ["{{state}}/design.md"]}},
            {"name": "look", "type": "gate"},
        ]));
        s.run("add search A --steps-file steps.json");
        let design = s.goal_dir("search").join("design.md");
        write(&design, "one");
        s.behave("search", "commit:work.txt");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.step("search"), "2/2 look");
        let _daemon = waiting_daemon(s);
        // What was shown is not looked up again for 30 seconds, so each of these is news for the view.
        type Change<'a> = &'a dyn Fn(&Scene);
        let commit: Change = &|s| {
            s.git("-C ../repo.worktrees/search commit -q --allow-empty -m more");
        };
        let other_design: Change = &|_| write(&design, "two");
        for change in [commit, other_design] {
            let (mut view, _inbox) = s.view("inbox");
            view.wait_until_it_shows("y yes");
            change(s);
            say_yes(&mut view, "Then it is done.");
            view.wait_until_it_shows("The work has changed since you have seen it.");
            assert_eq!(verdicts(s), [""; 0]);
            assert_eq!(s.step("search"), "2/2 look");
        }
        assert!(!s.log().contains("VERDICT"), "{}", s.log());
        // Somebody who looks now sees what is there now.
        let (mut view, _inbox) = s.view("inbox");
        say_yes(&mut view, "Then it is done.");
        s.wait_until("the end", || s.status("search") == "done");
    });
}

#[test]
fn a_card_that_was_not_read_gets_no_yes() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        let tip = s.tip("pefleet/search").trim().to_string();
        let _daemon = waiting_daemon(s);
        // The view is stopped, so that it still has what was there before when it reads the enter.
        let (mut view, mut inbox) = s.view("inbox");
        view.wait_until_it_shows("y yes");
        send(&mut view, "y");
        view.wait_until_it_shows("Nobody has looked at search");
        thread::sleep(Duration::from_millis(500));
        inbox.signal(libc::SIGSTOP);
        write_card(s, TITLE);
        s.run(&format!("card --goal search --commit {tip} card.json"));
        send(&mut view, "\r");
        inbox.signal(libc::SIGCONT);
        view.wait_until_it_shows("The card has changed. Read it, and answer again.");
        assert_eq!(s.step("search"), "2/3 look");

        // A card about other work says nothing about this one.
        s.git("-C ../repo.worktrees/search commit -q --allow-empty -m more");
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("The work has changed since this was written.");
        send(&mut view, "y");
        view.wait_until_it_shows("Ask for a new card, or read the work");
        send_later(&mut view, "\r");
        thread::sleep(Duration::from_millis(500));
        assert_eq!(s.step("search"), "2/3 look");
        assert!(!s.log().contains("VERDICT"), "{}", s.log());
    });
}

#[test]
fn without_a_daemon_nothing_is_answered_at_a_gate() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        let daemon = waiting_daemon(s);
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("y yes");
        drop(daemon);
        say_yes(&mut view, "Next: again.");
        view.wait_until_it_shows("No daemon is running, so nothing was answered. Start one: ");
        send(&mut view, "n");
        view.wait_until_it_shows("What has to change?");
        send_later(&mut view, "this");
        send_later(&mut view, "\r");
        let screen = view.wait_until_it_shows("! No daemon is running, so nothing was answered.");
        assert!(screen.contains("\u{2502} this"), "the text stays: {screen}");
        assert_eq!(verdicts(s), [""; 0]);
        s.run("tick");
        assert_eq!(s.step("search"), "2/3 look");
    });
}

#[test]
fn until_a_round_applies_it_an_answer_can_be_taken_back_and_is_for_that_commit() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        let tip = s.tip("pefleet/search").trim().to_string();
        write_card(s, TITLE);
        s.run(&format!("card --goal search --commit {tip} card.json"));
        let mut daemon = waiting_daemon(s);
        // It is there, but makes no round.
        daemon.signal(libc::SIGSTOP);
        let (mut view, mut inbox) = s.view("inbox");
        // A text for the agent is another answer, and stays when this one goes.
        view.wait_until_it_shows("a write");
        send(&mut view, "a");
        view.wait_until_it_shows("To the agent, about");
        send_later(&mut view, "Why?");
        send_later(&mut view, "\r");
        view.wait_until_it_shows("Not read yet.");
        let question = format!("Approve search at {}? Next: again.", &tip[..7]);
        say_yes(&mut view, &question);
        let screen = view.wait_until_it_shows("The next round applies it.");
        assert!(screen.contains("ANSWERED"), "{screen}");
        assert!(!screen.contains("Not here"), "{screen}");
        assert!(!screen.contains("y yes"), "{screen}");
        assert_eq!(verdicts(s).len(), 1);
        send(&mut view, "u");
        view.wait_until_it_shows("Taken back.");
        assert_eq!(verdicts(s), [""; 0]);
        let screen = view.wait_until_it_shows("Not read yet.");
        assert!(screen.contains("Why?"), "{screen}");
        daemon.signal(libc::SIGCONT);
        thread::sleep(Duration::from_secs(1));
        assert_eq!(s.step("search"), "2/3 look");
        assert!(!s.home().join("verdicts/ignored").exists());

        // Somebody commits after the yes.
        daemon.signal(libc::SIGSTOP);
        say_yes(&mut view, &question);
        view.wait_until_it_shows("The next round applies it.");
        s.git("-C ../repo.worktrees/search commit -q --allow-empty -m more");
        daemon.signal(libc::SIGCONT);
        let screen = view.wait_until_it_shows("THIS ANSWER DID NOT COUNT");
        assert!(
            screen.contains("the work of search has changed"),
            "{screen}"
        );
        assert_eq!(s.step("search"), "2/3 look");

        // Whoever is too late hears so. The view has not looked again in between.
        send(&mut view, "n");
        view.wait_until_it_shows("What has to change?");
        send_later(&mut view, "this");
        daemon.signal(libc::SIGSTOP);
        send_later(&mut view, "\r");
        view.wait_until_it_shows("no: this");
        inbox.signal(libc::SIGSTOP);
        std::fs::remove_file(s.home().join("verdicts").join(&verdicts(s)[0])).unwrap();
        send(&mut view, "u");
        inbox.signal(libc::SIGCONT);
        view.wait_until_it_shows("Too late: pefleet has it already.");
        daemon.signal(libc::SIGCONT);
    });
}

#[test]
fn a_yes_that_waits_for_an_errand_is_not_for_the_design_that_comes_out_of_it() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_WATCH_SECS", "0");
        // The yes comes while the watcher looks.
        let (started, go) = (s.dir().join("started"), s.dir().join("go"));
        s.extension(
            "ci",
            &format!(
                "touch '{}'; until [ -e '{}' ]; do sleep 0.1; done; printf 'ci:1\\nFix it\\n'; exit 10",
                started.display(),
                go.display()
            ),
        );
        s.steps(&json!([
            {"name": "design", "prompt": "D", "done_when": {"artifacts": ["{{state}}/design.md"]}},
            {"name": "look", "type": "gate", "watch": ["ci"]},
        ]));
        s.run("add search A --steps-file steps.json");
        let design = s.goal_dir("search").join("design.md");
        write(&design, "one");
        s.set("PEFLEET_WAIT_HUMAN", "1");
        let _daemon = s.daemon();
        s.wait_until("the watcher looks", || started.exists());
        s.behave("search", "working");
        let (mut view, _inbox) = s.view("inbox");
        say_yes(&mut view, "Then it is done.");
        view.wait_until_it_shows("The next round applies it.");
        write(&go, "");
        s.wait_until("the errand", || {
            s.goal("search")["errand"]["sent_at"].is_number()
        });
        // Nobody else has to do anything, but this can still be taken back.
        thread::sleep(Duration::from_millis(1500));
        let screen = view.wait_until_it_shows("The next round applies it.");
        assert!(screen.contains("u take back"), "{screen}");
        write(&design, "two");
        s.extension("ci", "exit 0");
        s.finish("search");
        s.wait_until("the yes is refused", || {
            s.log().contains("VERDICT ignored: inbox-search-")
        });
        assert_eq!(s.step("search"), "2/2 look");
        view.wait_until_it_shows("such as a design, has changed since");
    });
}

#[test]
fn a_gate_that_waits_for_others_is_listed_while_it_has_an_answer_and_hidden_if_that_did_not_count()
{
    play_on_one_terminal(|s| {
        at_gate(s);
        s.set("PEFLEET_FOLLOW", "follow/x");
        says(s, "others", "#12 waits for a review by bob", &[]);
        s.run("tick");
        let is_hidden = |s: &Scene| {
            let shown = inbox(s);
            shown.contains("\nNot yours at the moment:\na · others: ")
        };
        assert!(is_hidden(s));
        let since = s.goal("a")["gate_since"].as_i64().unwrap();
        // As `y` after `h` writes it
        let yes = json!({"goal": "a", "gate": "review", "since": since, "source": "inbox",
            "verdict": "approve", "commit": "0".repeat(40)});
        let name = format!("verdicts/inbox-a-{since}.json");
        fs::create_dir_all(s.home().join("verdicts")).unwrap();
        write(&s.home().join(name), &yes.to_string());
        let shown = inbox(s);
        assert!(!shown.contains("Not yours"), "{shown}");
        assert!(shown.contains("a · answered · "), "{shown}");
        s.run("tick");
        assert_eq!(s.step("a"), "2/2 review");
        assert!(s.log().contains("VERDICT ignored: inbox-a-"), "{}", s.log());
        assert!(is_hidden(s), "{}", inbox(s));
    });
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

/// A second project also called home, with the same goals but its own queue.
fn peer(s: &Scene) -> PathBuf {
    let home = s.stage.dir.join("other/home");
    fs::create_dir_all(&home).unwrap();
    for file in ["queue.json", ".sandbox"] {
        fs::copy(s.home().join(file), home.join(file)).unwrap();
    }
    home
}

#[test]
fn inbox_here_skips_discovery_and_cards_of_unavailable_queues() {
    play_on_one_terminal(|s| {
        s.run("add a A");
        s.edit("a", "status", json!("park"));
        s.edit("a", "parked_at", json!(5));
        s.edit("a", "park_reason", json!("Which format?"));
        s.run("run");
        let other = peer(s);
        write_card(s, "First question");
        s.run("card release card.json");
        s.set("PEFLEET_HOME", other.to_str().unwrap());
        s.run("run");
        write_card(s, "Second question");
        s.run("card release card.json");
        let marker = other.join("loaded");
        write(
            &other.join("pefleet.conf"),
            &format!("touch '{}'\n", marker.display()),
        );

        s.set("PEFLEET_HOME", "missing");
        s.run("init");
        write_card(s, "Unavailable project");
        s.run("card prior card.json");
        fs::rename(s.dir().join("missing"), s.dir().join("moved")).unwrap();
        write_card(s, "Without a queue");
        s.run("card loose card.json");
        assert!(s.refused("inbox --here").contains("no queue at"));
        s.set("PEFLEET_HOME", "other/../home");
        let shown = s.run("inbox --here");
        assert!(
            shown.starts_with("SANDBOX ") && shown.contains("\ninbox --here\n2 need you"),
            "{shown}"
        );
        assert!(
            shown.contains("First question") && !shown.contains("Second question"),
            "{shown}"
        );
        assert!(!shown.contains("Without a queue"), "{shown}");
        assert!(!shown.contains("Unavailable project"), "{shown}");
        assert!(!marker.exists());
        let all = inbox(s);
        for title in [
            "First question",
            "Second question",
            "Without a queue",
            "Unavailable project",
        ] {
            assert!(all.contains(title), "{all}");
        }
        assert!(marker.exists());

        s.set("PEFLEET_HOME", other.to_str().unwrap());
        write(&other.join("queue.json"), "{");
        let shown = s.run("inbox --here");
        assert!(
            shown.contains("\n! ") && shown.contains("Second question"),
            "{shown}"
        );
        assert!(!shown.contains("First question"), "{shown}");
        s.set("PEFLEET_HOME", "../outside");
        assert!(s.refused("inbox --here").contains("PEFLEET_HOME"));
        s.unset("PEFLEET_HOME");
        s.run("init");
        assert!(
            s.run("inbox --here")
                .ends_with("inbox --here\nnothing needs you\n")
        );
        for bad in ["inbox --here --here", "inbox --all", "inbox --here extra"] {
            s.refused(bad);
        }
    });
}

#[test]
fn inbox_here_refreshes_and_answers_only_its_own_question() {
    play_on_one_terminal(|s| {
        at_gate(s);
        s.set("PEFLEET_FOLLOW", "follow/x");
        says(s, "others", "#12 waits for a review by bob", &[]);
        s.run("tick");
        let other = peer(s);
        let (mut view, mut process) = s.view("inbox --here");
        let screen = view.wait_until_it_shows("hidden: 1 waits for others");
        assert!(screen.contains("pefleet inbox --here"), "{screen}");
        send(&mut view, "h");
        view.wait_until_it_shows("WAIT FOR OTHERS");
        send(&mut view, "h");
        view.wait_until_it_shows("h shows 1 that");
        s.set("PEFLEET_HOME", other.to_str().unwrap());
        write_card(s, "Other question");
        assert!(s.run("card release card.json").contains("No inbox is open"));
        s.forget("PEFLEET_HOME");
        write_card(s, "Local question");
        assert!(!s.run("card release card.json").contains("No inbox is open"));
        let screen = view.wait_until_it_shows("Local question");
        assert!(
            screen.contains("1 needs you") && !screen.contains("Other question"),
            "{screen}"
        );
        say_yes(&mut view, "Answer yes to");
        view.wait_until_it_shows("Not read yet.");
        assert_eq!(taken(s)["answer"], "yes");
        s.run("card --close release --say 'Local report'");
        view.wait_until_it_shows("Local report");
        send(&mut view, "q");
        assert_eq!(process.ends(), Some(0));
        assert!(s.run("inbox --here").contains("Local report"));
        assert!(s.run("card another card.json").contains("No inbox is open"));
        s.set("PEFLEET_HOME", other.to_str().unwrap());
        assert!(
            s.refused("card --take release")
                .contains("nobody has answered")
        );
        let shown = s.run("inbox --here");
        assert!(
            shown.contains("Other question") && !shown.contains("Local report"),
            "{shown}"
        );
    });
}

#[test]
fn inbox_here_approves_only_the_selected_gate() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        let other = peer(s);
        let before = read(&other.join("queue.json"));
        let _daemon = waiting_daemon(s);
        let (mut view, _inbox) = s.view("inbox --here");
        say_yes(&mut view, "Next: again.");
        s.wait_until("the selected gate opens", || {
            s.step("search") == "3/3 again"
        });
        assert_eq!(read(&other.join("queue.json")), before);
        assert!(!other.join("verdicts").exists());
    });
}

#[test]
fn inbox_home_changes_during_refresh() {
    play_on_one_terminal(|s| {
        let other = peer(s);
        let link = s.dir().join("current");
        symlink(s.home(), &link).unwrap();
        s.set("PEFLEET_HOME", link.to_str().unwrap());
        let (mut view, _process) = s.view("inbox --here");
        view.wait_until_it_shows("nothing needs you");
        let next = s.dir().join("next");
        symlink(other, &next).unwrap();
        fs::rename(next, link).unwrap();
        view.wait_until_it_shows("The queue has changed");
    });
}

#[test]
fn card_context_keeps_both_old_forms_and_their_choices() {
    play_on_one_terminal(|s| {
        let lines = "title: Keep the sample?\nabout: Demo ended.\ndecide: Choose its fate.\noptions: Keep it\nDelete it\nyes: 1\nrecommend: Reuse it.\nunsure: Date unknown.";
        let card = json!({
            "title": "Keep the sample?", "about": "Demo ended.", "decide": "Choose its fate.",
            "options": ["Keep it", "Delete it"], "yes": 1,
            "recommend": "Reuse it.", "unsure": "Date unknown."
        });
        for input in [lines.to_string(), card.to_string()] {
            write(&s.dir().join("sample"), &input);
            s.run("card demo sample");
            let text = inbox(s);
            let order = [
                "Keep the sample?",
                "WHY NOW AND CURRENT STATE",
                "Demo ended.",
                "DECIDE AND CONSEQUENCES",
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
