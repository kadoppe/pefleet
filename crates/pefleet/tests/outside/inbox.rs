//! `pefleet card` and `pefleet inbox`, next to a queue that moves

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::common::pty::Pty;
use crate::common::write;
use crate::follow::{at_gate, at_gate_watched_by, says};
use crate::scene::{Daemon, Scene, play_on_one_terminal, play_outside_of_a_sandbox};

const TITLE: &str = "Ｌｅｔ search include ｔａｇｓ？";

fn write_card(s: &Scene, title: &str) {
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
fn goal_at_gate(s: &mut Scene) {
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
            shown.contains(&format!("\n{TITLE}\nsearch · at look for ")),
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
fn the_card(s: &Scene) -> (PathBuf, Value) {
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
fn answer_in_the_file(s: &Scene) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let answer = json!({"answer": "text", "text": "Why?", "at": now.as_secs(), "via": "inbox"});
    edit_card(s, "answers", json!([answer]));
}

/// The worker does exactly what its request says, with texts of its own.
fn do_as_the_request_says(s: &Scene, tip: &str) -> String {
    let request = s.last_request("search");
    let from = request.find("\nPEFLEET_SANDBOX=").expect("a command");
    let to = request.find("\nCARD\n").expect("its end");
    let command = format!("{}\nCARD\n", &request[from..to]);
    // It may run what begins like this, and nothing else.
    let (allowed, _) = command.trim().split_once(" --goal ").unwrap();
    let launch = format!("--allowedTools=Bash({allowed}:*)");
    let calls = fs::read_to_string(s.stage.stub.join("calls.log")).unwrap();
    assert!(calls.contains(&launch), "no {launch} in\n{calls}");
    let command = command.replace("SHA", tip).replace(
        "title: the question, on one line of at most 100 characters",
        &format!("title: {TITLE}"),
    );
    // A worker does not get the variable. The request has to say it.
    s.run_script(&format!("unset PEFLEET_SANDBOX\n{command}"), &[])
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

/// A view with one question that is open, and can be answered
fn view_with_question(s: &Scene) -> (Pty, Daemon) {
    write_card(s, TITLE);
    s.run("card release card.json --from notes");
    let (mut view, inbox) = s.view("inbox");
    view.wait_until_it_shows("y yes");
    (view, inbox)
}

/// Send this in one piece.
fn send(view: &mut Pty, keys: &str) {
    view.keys.write_all(keys.as_bytes()).unwrap();
}

/// Send this once a person could have seen what the keys are for now.
fn send_later(view: &mut Pty, keys: &str) {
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
        assert!(!screen.contains("  y yes"), "{screen}");
        assert!(
            screen.contains("Or say yes or no in the chat of"),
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
        view.wait_until_it_shows("search new");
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
            assert_eq!(command == "pefleet card", named_first);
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
