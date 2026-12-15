//! `pefleet card` and `pefleet inbox`, next to a queue that moves

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

use crate::common::pty::Pty;
use crate::common::{root, write};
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
            fs::copy(s.home().join("queue.json"), home.join("queue.json")).unwrap();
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
        let shown = s.run("inbox");
        for name in ["\nwiki/a · ", "\nshop/a · "] {
            assert!(shown.contains(name), "no {name:?} in\n{shown}");
        }
        // A second queue in one of them, and a path that is not the shortest
        let home = top.join("shop/.pefleet");
        fs::create_dir_all(&home).unwrap();
        fs::copy(s.home().join("queue.json"), home.join("queue.json")).unwrap();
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

/// People copy it, so it has to do what the page says.
#[test]
fn the_example_of_the_page_does_only_what_was_chosen() {
    play_on_one_terminal(|s| {
        let page = fs::read_to_string(root().join("docs/EXTENSIONS.md")).unwrap();
        let begin = "#!/usr/bin/env bash\n# Watcher: asks before it deletes";
        let example = &page[page.find(begin).unwrap()..];
        let example = &example[..example.find("```").unwrap()];
        let example = example.replace("pefleet>=0.13", "");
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
        let cards = s.stage.dir.join("state-home/pefleet/cards");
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
        view.wait_until_it_shows("Nobody reads this: no daemon is running.");

        // Set back, because whoever looks after the queue would not hear of any answer for 2 minutes.
        let cards = s.stage.dir.join("state-home/pefleet/cards");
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
