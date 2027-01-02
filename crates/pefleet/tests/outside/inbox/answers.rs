//! Giving and taking back answers while the queue moves.

use std::fs;
use std::io::Write;
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

use super::{
    TITLE, goal_at_gate, inbox, say_yes, send, send_later, taken, view_with_question,
    waiting_daemon, write_card,
};
use crate::common::write;
use crate::follow::{at_gate, says};
use crate::scene::{Scene, play_on_one_terminal};

#[test]
fn inbox_evidence_stays_with_the_question_through_both_verdicts() {
    for approve in [false, true] {
        play_on_one_terminal(|s| {
            s.repository();
            s.steps(&json!([
                {"name":"impl","prompt":"I"},
                {"name":"look","type":"gate"},
                {"name":"land","type":"gate"}
            ]));
            s.run("add layout 'Show evidence in inbox' --steps-file steps.json");
            s.behave("layout", "commit:work.txt");
            s.run("tick");
            s.run("tick");
            let tip = s.tip("pefleet/layout");
            let source = "crates/pefleet/src/inbox_view/inbox/entries.rs";
            let title = "Send the inbox evidence layout to the land gate?";
            let card = json!({
                "title": title,
                "about": "Readers can check the source before choosing.\n[1] pages now shows more immediately before decide.",
                "more": [source],
                "decide": "Yes waits for approval at land. No returns to impl with feedback. Waiting blocks progress at look.",
                "recommend": "Approve. Both views put the source beside the finding.",
                "purpose":"Check the change","progress":"Built","obstacle":"Review pending","reason":"Checks passed","waits":"Release pending","unsure": "CI has not been checked."
            });
            write(&s.dir().join("layout.json"), &card.to_string());
            s.run(&format!(
                "card --goal layout --commit {} layout.json",
                tip.trim()
            ));
            let _daemon = waiting_daemon(s);
            let (mut view, _inbox) = s.view("inbox");
            let screen = view.wait_until_it_shows("NOT SURE");
            for text in [inbox(s), screen] {
                let order = [
                    title,
                    "[1] pages",
                    &format!("[1] {source}"),
                    "Yes waits",
                    "No returns",
                    "Waiting blocks",
                    "Approve. Both views",
                    "CI",
                ];
                let positions = order.map(|word| {
                    text.find(word)
                        .unwrap_or_else(|| panic!("no {word} in {text}"))
                });
                assert!(positions.is_sorted(), "{text}");
                assert_eq!(text.matches(source).count(), 1);
            }
            assert_eq!(s.step("layout"), "2/3 look");
            if approve {
                say_yes(&mut view, "Next: land.");
                s.wait_until("next gate", || s.step("layout") == "3/3 land");
            } else {
                s.behave("layout", "working");
                view.wait_until_it_shows("y yes");
                send(&mut view, "n");
                view.wait_until_it_shows("Send layout back to impl");
                send_later(&mut view, "Check CI");
                send_later(&mut view, "\r");
                s.wait_until("returned", || s.step("layout") == "1/3 impl");
            }
        });
    }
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

// Only the view is stalled. The terminal can still receive input.
fn while_stopped(s: &Scene, inbox: &mut crate::scene::Daemon, write: impl FnOnce()) {
    struct Resume<'a>(&'a mut crate::scene::Daemon);
    impl Drop for Resume<'_> {
        fn drop(&mut self) {
            if self.0.is_running() {
                self.0.signal(libc::SIGCONT);
            }
        }
    }
    let resume = Resume(inbox);
    stop_child(s, resume.0);
    write();
}

// The guard starts after the first picture. Request another to know it has started,
// then get a redraw after its deadline, even if the view was stalled in the meantime.
fn after_guard(view: &mut super::Pty, shown: &str) {
    view.wait_until_it_shows(shown);
    assert!(view.screen().contains(shown));
    thread::sleep(Duration::from_millis(300));
    let screen = view.screen();
    assert!(screen.contains(shown), "{screen}");
}

#[test]
fn keys_that_come_in_one_piece_answer_nothing() {
    play_on_one_terminal(|s| {
        let (mut view, mut inbox) = view_with_question(s);

        for (paste, shown) in [
            ("y\r", "Answer yes to"),
            ("yes\r", "Answer yes to"),
            ("a\rall of this\r", "To the agent, about"),
            ("\x1b[200~y\r\x1b[201~", "y yes"),
        ] {
            if paste == "y\r" {
                while_stopped(s, &mut inbox, || {
                    send(&mut view, paste);
                    // The old test already sent Escape by the time the view could read the paste.
                    thread::sleep(Duration::from_millis(500));
                });
            } else {
                send(&mut view, paste);
            }
            after_guard(&mut view, shown);
            send(&mut view, "\x1b");
            view.wait_until_it_shows("y yes");
            assert!(
                s.refused("card --take release")
                    .contains("nobody has answered"),
                "{paste:?}"
            );
        }
        // Also not in two pieces, if the second one comes before anybody could have read the question.
        while_stopped(s, &mut inbox, || {
            send(&mut view, "y");
            send(&mut view, "\r");
        });
        after_guard(&mut view, "Answer yes to");
        send(&mut view, "\x1b");
        view.wait_until_it_shows("  y yes");
        assert!(
            s.refused("card --take release")
                .contains("nobody has answered")
        );
        // Even after the guard, an enter at the start of a paste cannot confirm.
        send(&mut view, "y");
        after_guard(&mut view, "Answer yes to");
        send(&mut view, "\rX");
        view.wait_until_it_shows("Nothing was answered.");
        assert!(
            s.refused("card --take release")
                .contains("nobody has answered")
        );
        // While somebody writes, only an enter that comes alone sends, and not right after the place has opened.
        for parts in [&["one\rtwo\r"][..], &["\r\r"], &["one\r", "two\r"]] {
            send(&mut view, "a");
            after_guard(&mut view, "To the agent, about");
            for part in parts {
                send(&mut view, part);
            }
            assert!(view.screen().contains("To the agent, about"), "{parts:?}");
            let refused = s.refused("card --take release");
            assert!(refused.contains("nobody has answered"), "{parts:?}");
            send(&mut view, "\x1b");
            view.wait_until_it_shows("  y yes");
        }
        // A paste in pieces, of which one is only the end of a line
        send(&mut view, "a");
        after_guard(&mut view, "To the agent, about");
        send(&mut view, "one");
        after_guard(&mut view, "│ one");
        while_stopped(s, &mut inbox, || {
            send(&mut view, "\r");
            send(&mut view, "two");
        });
        view.wait_until_it_shows("two");
        assert!(
            s.refused("card --take release")
                .contains("nobody has answered")
        );
        send(&mut view, "\x1b");
        view.wait_until_it_shows("  y yes");
        // A long paste without marks. What is behind it presses no keys either.
        send(&mut view, "a");
        after_guard(&mut view, "To the agent, about");
        send(&mut view, &format!("{}n", "xxx\r".repeat(700)));
        let screen = view.wait_until_it_shows("│ n");
        assert!(screen.contains("To the agent, about"), "{screen}");
        assert!(!screen.contains("Answer no to"), "{screen}");
        assert!(
            s.refused("card --take release")
                .contains("nobody has answered")
        );
        send(&mut view, "\x1b");
        view.wait_until_it_shows("  y yes");
        // Something has written over the view. That says nothing about the answer.
        send(&mut view, "y\x0c");
        after_guard(&mut view, "Answer yes to");
        send(&mut view, "\r\x0c");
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

/// The verdicts that a round has still to apply
fn verdicts(s: &Scene) -> Vec<String> {
    let files = std::fs::read_dir(s.home().join("verdicts"));
    let names = files.into_iter().flatten();
    let names = names.map(|file| file.unwrap().file_name().into_string().unwrap());
    names.filter(|name| name.contains("inbox-")).collect()
}

#[test]
fn a_refused_approval_ends_the_git_question() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        let tip = s.tip("pefleet/search").trim().to_string();
        let _daemon = waiting_daemon(s);
        let dir = crate::common::Temp::new();
        let mut git = crate::common::silence::SlowGit::new(&dir);
        s.before_git("refs/heads/pefleet/search", 2, &git.action());
        let (mut view, _inbox) = s.view("inbox");
        say_yes(&mut view, &format!("Approve it at {}?", &tip[..7]));
        view.wait_until_it_shows("git does not answer, so nothing was approved");
        git.end();
        assert!(verdicts(s).is_empty());
    });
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
                "purpose":"Check the change","progress":"Built","obstacle":"Review pending","reason":"Checks passed","waits":"Release pending","unsure": "U"});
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

// Once the card has an answer, every round can lock it for cleanup.
// Keep the daemon out of that section until it has actually stopped.
pub(super) fn stop_between_card_writes(s: &Scene, daemon: &mut crate::scene::Daemon) {
    let _guard = pefleet::flock::hold(&s.stage.dir.join("state/cards/.lock")).unwrap();
    stop_child(s, daemon);
}

fn stop_child(s: &Scene, daemon: &mut crate::scene::Daemon) {
    daemon.signal(libc::SIGSTOP);
    let pid = daemon.pid().cast_signed();
    let mut status = 0;
    s.wait_until("daemon stopped", || {
        // SAFETY: pid names our child and status is writable for this call.
        let result = unsafe { libc::waitpid(pid, &mut status, libc::WUNTRACED | libc::WNOHANG) };
        if result == -1 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
        {
            return false;
        }
        assert!(result >= 0);
        result == pid && libc::WIFSTOPPED(status)
    });
}

#[test]
fn until_a_round_applies_it_an_answer_can_be_taken_back_and_is_for_that_commit() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        s.run("monitor on");
        let tip = s.tip("pefleet/search").trim().to_string();
        write_card(s, TITLE);
        s.run(&format!("card --goal search --commit {tip} card.json"));
        let mut daemon = waiting_daemon(s);
        // It is there, but makes no round.
        stop_between_card_writes(s, &mut daemon);
        let (mut view, mut inbox) = s.view("inbox");
        // A text for the agent is another answer, and stays when this one goes.
        view.wait_until_it_shows("a write");
        send(&mut view, "a");
        view.wait_until_it_shows("To the agent, about");
        send_later(&mut view, "Why?");
        send_later(&mut view, "\r");
        view.wait_until_it_shows("Not read yet.");
        view.wait_until_it_shows("For gate approval, use y");
        let question = format!("Approve search at {}? Next: again.", &tip[..7]);
        say_yes(&mut view, &question);
        let screen = view.wait_until_it_shows("The next round applies it.");
        assert!(!screen.contains("Return to the original chat"));
        assert!(screen.contains("ANSWERED"), "{screen}");
        let recovery = s.run("inbox --here");
        assert!(
            recovery.contains("Why?") && recovery.contains("Operator: read"),
            "{recovery}"
        );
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
        stop_between_card_writes(s, &mut daemon);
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
        stop_between_card_writes(s, &mut daemon);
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

#[test]
fn only_a_monitored_queue_warns_of_an_inbox_reply_without_a_daemon() {
    play_on_one_terminal(|s| {
        let (mut view, _inbox) = view_with_question(s);
        for mode in ["on", "off"] {
            s.run(&format!("monitor {mode}"));
            say_yes(&mut view, "Answer yes to");
            let shown = view.wait_until_it_shows("Not read yet.");
            assert_eq!(
                shown.contains("Return to the original chat"),
                mode == "on",
                "{shown}"
            );
            assert_eq!(s.notices_about("unread inbox reply"), 1);
            send(&mut view, "u");
            view.wait_until_it_shows("Taken back.");
        }

        // Leave the usual gap warning to the running daemon.
        s.run("monitor on");
        s.run("add a A");
        s.behave("a", "human");
        let _daemon = waiting_daemon(s);
        say_yes(&mut view, "Answer yes to");
        // The view may stay on the card or move to the newly parked goal.
        view.wait_until_it_shows("u takes it back");
        assert_eq!(taken(s)["answer"], "yes");
        assert_eq!(s.notices_about("unread inbox reply"), 1);
    });
    crate::scene::play_with_fake_clock(|s| {
        let (mut view, _inbox) = view_with_question(s);
        // A stopped daemon leaves this reply to the inbox. Starting up
        // with that answer still outstanding must not report it again.
        s.run("monitor on");
        say_yes(&mut view, "Answer yes to");
        view.wait_until_it_shows("Not read yet.");
        assert_eq!(s.notices_about("unread inbox reply"), 1);
        s.run("add a A");
        s.behave("a", "human");
        let _daemon = waiting_daemon(s);
        s.wait_until("missing", || {
            s.run("monitor status").contains("on, missing")
        });
        s.ahead(180);
        s.wait_until("warning", || s.notices_about("no queue wait") == 1);
        s.behave("b", "human");
        s.run("add b B");
        s.wait_until("another round", || s.status("b") == "park");
        assert_eq!(s.notices_about("unread inbox replies"), 0);
        assert_eq!(taken(s)["answer"], "yes");
        assert_eq!(s.notices_about("unread inbox reply"), 1);
    });
}

fn timings(s: &Scene) -> Value {
    let report: Value = serde_json::from_str(&s.run("insights --json")).unwrap();
    report["cards"].clone()
}

#[test]
fn written_review_decisions_are_messages_until_the_operator_acts_once() {
    let gate =
        crate::common::read(&crate::common::root().join("claude-plugin/skills/operate/gate.md"));
    // Check the shipped examples against what the operator actually takes.
    // The test supplies the verdict, just as the operator must.
    // Pair synthetic Japanese replies with the English examples in the skill.
    for (reply, example, outcome) in [
        ("y", "y", "Approve once without merging"),
        (
            "\u{7d42}\u{4e86}\u{3067}\u{304a}\u{9858}\u{3044}\u{3057}\u{307e}\u{3059}",
            "Please finish",
            "Approve once without merging",
        ),
        ("n", "n", "Leave the gate shut"),
        (
            "\u{307e}\u{3060}\u{3067}\u{3059}",
            "Not yet",
            "Leave the gate shut",
        ),
        (
            "\u{7d22}\u{5f15}\u{3092}\u{518d}\u{78ba}\u{8a8d}",
            "Recheck the index",
            "Return with that feedback",
        ),
        (
            "\u{7d42}\u{4e86}\u{3057}\u{307e}\u{3059}\u{304b}",
            "Are we finishing?",
            "Answer the question",
        ),
    ] {
        play_on_one_terminal(|s| {
            s.repository();
            let rework = outcome == "Return with that feedback";
            s.steps(&json!([
                {"name":"inspect","prompt":"Review"},
                {"name":"review","type":"gate","needs_review":rework}
            ]));
            s.run("add search Review --steps-file steps.json");
            s.behave("search", "commit:work.txt");
            s.run("tick");
            s.run("tick");
            let base = s.tip("main");
            let tip = s.tip("pefleet/search");
            let title = "Finish the review without merging?";
            write_card(s, title);
            let path = s.dir().join("card.json");
            let mut card: Value = serde_json::from_str(&crate::common::read(&path)).unwrap();
            card["decide"] = json!("Yes ends the review. No leaves it pending.");
            write(&path, &card.to_string());
            s.run(&format!(
                "card --goal search --commit {} card.json",
                tip.trim()
            ));
            let (mut view, _inbox) = s.view("inbox");
            view.wait_until_it_shows("a write");
            send(&mut view, "a");
            view.wait_until_it_shows("To the agent, about");
            send_later(&mut view, reply);
            send_later(&mut view, "\r");
            view.wait_until_it_shows("Not read yet.");
            let answer: Value = serde_json::from_str(&s.run("card --take --goal search")).unwrap();
            assert_eq!(answer["answer"], "text");
            assert_eq!(answer["text"], reply);
            assert_eq!(answer["fit"], "now");
            assert_eq!(s.step("search"), "2/2 review");
            assert!(
                gate.lines()
                    .any(|line| line.contains(&format!("`{example}`")) && line.contains(outcome)),
                "{reply}: {outcome}"
            );
            let key = answer["answer_ref"].as_str().unwrap();
            if rework {
                assert!(s.run("gates").contains(r#""needs_review":true"#));
                s.run(&format!("reject --from-answer {key} search '{reply}'"));
                assert_eq!(s.step("search"), "1/2 inspect");
            } else if outcome == "Approve once without merging" {
                let approve = format!("approve --from-answer {key} search");
                s.run(&approve);
                s.refused(&approve);
                assert_eq!(s.status("search"), "done");
            }
            assert_eq!(s.tip("main"), base);
        });
    }
}

#[test]
fn answer_timing_separates_take_from_application_and_delivery() {
    crate::scene::play_with_fake_clock(|s| {
        s.repository();
        let land = json!({"name":"land","prompt":"Land","resources":["checkout"]});
        s.steps(&json!([{"name":"impl","prompt":"Work"},{"name":"look","type":"gate"},land]));
        s.run("add search Search --steps-file steps.json");
        s.behave("search", "commit:work.txt");
        s.run("tick");
        s.run("tick");
        s.steps(&json!([land]));
        s.run("add holder Holder --steps-file steps.json");
        s.behave("holder", "working");
        s.run("tick");
        write_card(s, TITLE);
        s.run(&format!(
            "card --goal search --commit {} card.json",
            s.tip("pefleet/search").trim()
        ));
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("a write");
        send(&mut view, "a");
        view.wait_until_it_shows("To the agent, about");
        send_later(&mut view, "Private approval");
        send_later(&mut view, "\r");
        view.wait_until_it_shows("Not read yet.");
        let answer: Value = serde_json::from_str(&s.run("card --take --goal search")).unwrap();
        s.ahead(1620);
        let cards = timings(s);
        assert_eq!(cards["taken"], 1, "{cards}");
        assert_eq!(
            cards["action"]["outstanding"]["disposition"]["count"], 1,
            "{cards}"
        );
        let key = answer["answer_ref"].as_str().unwrap();
        s.behave("search", "working");
        s.run(&format!("approve --from-answer {key} search"));
        s.ahead(1680);
        let cards = timings(s);
        let a = &cards["action"];
        assert_eq!(a["outstanding"]["start"]["count"], 1, "{cards}");
        assert!(
            a["taken_to_applied"]["spread"]["median_secs"]
                .as_i64()
                .unwrap()
                >= 1620
        );
        s.run("done holder");
        s.run("tick");
        s.ahead(1700);
        let cards = timings(s);
        let a = &cards["action"];
        assert_eq!(a["saved_to_start"]["count"], 1, "{cards}");
        assert!(
            a["applied_to_start"]["spread"]["median_secs"]
                .as_i64()
                .unwrap()
                >= 60
        );
        assert_eq!(a["outstanding"]["start"]["count"], 0);
        assert!(s.run("insights").contains("taken to applied"));
        let history = fs::read_to_string(s.home().join("history.jsonl")).unwrap();
        assert!(!history.contains(key) && !history.contains("Private approval"));
        fs::OpenOptions::new()
            .append(true)
            .open(s.home().join("history.jsonl"))
            .unwrap()
            .write_all(history.as_bytes())
            .unwrap();
        assert_eq!(timings(s)["action"]["saved_to_start"]["count"], 1);
    });
}

#[test]
fn answer_timing_for_a_daemon_verdict_needs_no_take() {
    crate::scene::play_with_fake_clock(|s| {
        goal_at_gate(s);
        let tip = s.tip("pefleet/search");
        write_card(s, TITLE);
        s.run(&format!(
            "card --goal search --commit {} card.json",
            tip.trim()
        ));
        let mut daemon = waiting_daemon(s);
        stop_between_card_writes(s, &mut daemon);
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("a write");
        send(&mut view, "a");
        view.wait_until_it_shows("To the agent, about");
        send_later(&mut view, "Send it back");
        send_later(&mut view, "\r");
        view.wait_until_it_shows("Not read yet.");
        let taken: Value = serde_json::from_str(&s.run("card --take --goal search")).unwrap();
        view.wait_until_it_shows(" ago. Read ");
        say_yes(
            &mut view,
            &format!("Approve search at {}? Next: again.", &tip[..7]),
        );
        view.wait_until_it_shows("The next round applies it.");
        s.ahead(90);
        let pending = timings(s);
        let prior: Value = serde_json::from_str(&s.run("insights --until 1m --json")).unwrap();
        let key = taken["answer_ref"].as_str().unwrap();
        s.run("monitor on");
        let poll = || -> Value {
            serde_json::from_str(&s.run("wait --follow --json --timeout-min 0")).unwrap()
        };
        let before = poll();
        assert!(!before.to_string().contains("decision_applied"));
        s.run(&format!(
            "monitor ack {}",
            before["batch"].as_str().unwrap()
        ));
        let refused = s.try_run(&format!("reject --from-answer {key} search changes"));
        daemon.signal(libc::SIGCONT);
        assert_ne!(refused, Some(0));
        assert_eq!(
            prior["cards"]["action"]["outstanding"]["apply"]["count"], 1,
            "{prior}"
        );
        s.wait_until("the verdict moves the goal", || {
            s.step("search") == "3/3 again"
        });
        let reader = s
            .home()
            .join(format!("shipped/{}/monitor-reader.json", daemon.pid()));
        let current = crate::common::read(&reader);
        let old = json!({"schema":1,"pid":daemon.pid(),"version":"older","features":["delivery-v1","next-conditions"]});
        write(&reader, &old.to_string());
        assert!(
            s.refused("wait --follow --json --timeout-min 0")
                .contains("next-results")
        );
        write(&reader, &current);
        let batch = poll();
        let results: Vec<_> = batch["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["event"] == "decision_applied")
            .collect();
        assert_eq!(results.len(), 1, "{batch}");
        assert_eq!(results[0]["decision"]["route"], "inbox");
        assert_eq!(results[0]["decision"]["action"], "approved");
        assert!(!batch.to_string().contains("Send it back"));
        s.ahead(100);
        assert_eq!(
            pending["action"]["outstanding"]["apply"]["count"], 1,
            "{pending}"
        );
        let a = timings(s)["action"].clone();
        assert_eq!(a["applied"]["inbox"], 1, "{a}");
        assert_eq!(a["without_start"], 1);
        assert_eq!(a["taken_to_applied"]["count"], 0);
        assert!(
            a["saved_to_applied"]["spread"]["median_secs"]
                .as_i64()
                .unwrap()
                >= 90
        );
    });
}

#[test]
fn answer_timing_of_a_correction_supersedes_a_late_take() {
    crate::scene::play_with_fake_clock(|s| {
        goal_at_gate(s);
        write_card(s, TITLE);
        s.run(&format!(
            "card --goal search --commit {} card.json",
            s.tip("pefleet/search").trim()
        ));
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("a write");
        let mut reply = |text: &str| {
            if text == "Wait" {
                view.wait_until_it_shows(" ago. Read ");
            }
            send(&mut view, "a");
            view.wait_until_it_shows("To the agent, about");
            send_later(&mut view, text);
            send_later(&mut view, "\r");
            view.wait_until_it_shows("Not read yet.");
        };
        reply("Proceed");
        s.ahead(1600);
        let answer: Value = serde_json::from_str(&s.run("card --take --goal search")).unwrap();
        s.ahead(1610);
        let cards = timings(s);
        assert_eq!(cards["action"]["saved"]["operator"], 1, "{cards}");
        assert!(cards["to_take"]["median_secs"].as_i64().unwrap() >= 1600);
        reply("Wait");
        let old = answer["answer_ref"].as_str().unwrap();
        s.refused(&format!("approve --from-answer {old} search"));
        s.run("card --take --goal search");
        s.run("card --close --goal search --say 'No action requested.'");
        s.ahead(1620);
        let a = timings(s)["action"].clone();
        assert_eq!(a["superseded"], 1, "{a}");
        assert_eq!(a["applied"]["operator"], 0);
        assert_eq!(a["outstanding"]["start"]["count"], 0);
    });
}

/// Free text at an ordinary gate is still text. The stand-in operator
/// independently decides what it authorizes after taking it.
#[test]
fn workflow_written_answer() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        let tip = s.tip("pefleet/search");
        let text = "Yes, advance search from look to again only.";
        write_card(s, "Advance search to again?");
        let file = s.dir().join("card.json");
        let mut card: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        card["decide"] = json!("Yes advances search to again only. No returns it for changes.");
        write(&file, &card.to_string());
        s.run(&format!(
            "card --goal search --commit {} card.json",
            tip.trim()
        ));
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("a write");
        send(&mut view, "a");
        view.wait_until_it_shows("To the agent, about");
        send_later(&mut view, text);
        send_later(&mut view, "\r");
        view.wait_until_it_shows("Not read yet.");
        s.run("tick");
        assert_eq!(s.step("search"), "2/3 look");
        let taken: Value = serde_json::from_str(&s.run("card --take --goal search")).unwrap();
        assert_eq!(taken["answer"], "text");
        assert_eq!(taken["text"], text);
        assert_eq!(taken["card"]["decide"], card["decide"]);
        assert_eq!(s.tip("pefleet/search"), tip);
        assert_eq!(s.step("search"), "2/3 look");
        let key = taken["answer_ref"].as_str().unwrap();
        let action = format!("approve --from-answer {key} search");
        let news = || s.run("wait --json --timeout-min 0");
        assert!(!news().contains("decision_applied"));
        s.run(&action);
        s.run("tick");
        assert_eq!(s.step("search"), "3/3 again");
        s.refused(&action);
        let said = news();
        assert!(!said.contains(text) && !said.contains(key));
        let results: Vec<Value> = said
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|e| e["event"] == "decision_applied")
            .collect();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0]["decision"]["route"], "operator");
        assert_eq!(results[0]["decision"]["state"], "gate");
        assert!(!news().contains("decision_applied"));
        assert_eq!(s.step("search"), "3/3 again");
        let cases = crate::common::read(&crate::common::root().join("tests/skill-evals/cases.txt"));
        assert!(cases.contains(text));
    });
}
