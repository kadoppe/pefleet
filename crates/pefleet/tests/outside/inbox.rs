//! `pefleet card` and `pefleet inbox`, next to a queue that moves

use std::io::Write;

use serde_json::{Value, json};

use crate::common::write;
use crate::scene::{Scene, play_on_one_terminal};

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
            format!("card \"{TITLE}\" (1 card is open in this queue)\n")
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
