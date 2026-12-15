//! `pefleet card` and `pefleet inbox`, next to a queue that moves

use std::io::Write;
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

use crate::common::pty::Pty;
use crate::common::write;
use crate::scene::{Daemon, Scene, play_on_one_terminal};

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

#[test]
fn a_gate_is_listed_without_a_card_gets_its_text_from_one_and_leaves_with_the_answer() {
    play_on_one_terminal(|s| {
        assert!(s.run("inbox").starts_with("nothing needs you\n"));
        goal_at_gate(s);
        let shown = s.run("inbox");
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
        let shown = s.run("inbox");
        assert!(
            shown.contains(&format!("\n{TITLE}\nsearch · at look for ")),
            "{shown}"
        );
        assert!(!shown.contains("No card."), "{shown}");
        assert!(!shown.contains("has changed"), "{shown}");

        // A new commit, which the author of the card has not read
        s.git("-C ../repo.worktrees/search commit -q --allow-empty -m more");
        let shown = s.run("inbox");
        assert!(shown.contains("The work has changed since"), "{shown}");
        assert!(shown.contains(TITLE), "{shown}");
        let refused = s.refused(&format!("card --goal search --commit {tip} card.json"));
        assert!(refused.contains("Read what has changed since"), "{refused}");

        // The next gate is another question.
        s.run("approve search");
        assert_eq!(s.step("search"), "3/3 again");
        let shown = s.run("inbox");
        assert!(shown.contains("No card."), "{shown}");
        assert!(!shown.contains(TITLE), "{shown}");
        s.run("approve search");
        assert!(s.run("inbox").starts_with("nothing needs you\n"));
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
        assert!(s.run("inbox").contains("No card."));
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
        assert!(screen.contains(" DONE"), "{screen}");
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
        view.wait_until_it_shows(" DONE");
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

/// A daemon that stays at a gate
fn waiting_daemon(s: &mut Scene) -> Daemon {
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
fn say_yes(view: &mut Pty, question: &str) {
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
        assert!(
            s.log()
                .contains("VERDICT search: approved gate look (by inbox, inbox-search-")
        );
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
