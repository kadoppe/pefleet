use serde_json::{Value, json};

use super::super::full::{AMBER, INK};
use super::super::signs::Signs;
use super::{Look, Reader, draw, entries, in_words, queue_names};
use crate::screen::{Grid, Key};

/// Two queues and a question that belongs to none, all of them made up
const OBJECTS: &str = include_str!("../../../tests/texts/inbox.json");
const NOW: i64 = 1797258000;

fn objects() -> Vec<Value> {
    serde_json::from_str(OBJECTS).unwrap()
}

struct View {
    objects: Vec<Value>,
    size: (usize, usize),
    now: i64,
    reader: Reader,
}

impl View {
    fn new(size: (usize, usize)) -> View {
        View {
            objects: objects(),
            size,
            now: NOW,
            reader: Reader::default(),
        }
    }

    fn draw(&mut self) -> Grid {
        let look = Look {
            size: self.size,
            now: self.now,
            clock: "23:41",
            signs: Signs::default(),
        };
        let objects: Vec<&Value> = self.objects.iter().collect();
        draw(&objects, &look, &mut self.reader)
    }

    fn text(&mut self) -> String {
        self.draw().text()
    }

    fn press(&mut self, key: Key) -> String {
        let objects: Vec<&Value> = self.objects.iter().collect();
        let names = queue_names(&objects);
        self.reader.press(key, &entries(&objects, &names));
        self.text()
    }

    fn entries(&mut self, queue: usize) -> &mut Vec<Value> {
        self.objects[queue]["entries"].as_array_mut().unwrap()
    }

    /// What stands beside the mark of the chosen one
    fn chosen(&mut self) -> String {
        let text = self.text();
        let line = text.lines().find_map(|line| line.split_once('▌'));
        let name = line.and_then(|(_, rest)| rest.split_whitespace().next());
        name.unwrap_or_else(|| panic!("nothing is chosen in\n{text}"))
            .into()
    }
}

#[track_caller]
fn assert_picture(name: &str, text: &str, expected: &str) {
    if text != expected {
        let path = std::env::temp_dir().join(format!("pefleet-{name}"));
        std::fs::write(&path, text).unwrap();
        let path = path.display();
        panic!("{name} is different. It is now:\n{text}\nalso in {path}");
    }
}

#[test]
fn the_list_is_beside_the_text_above_it_or_alone() {
    let wide = include_str!("../../../tests/texts/inbox-140x40.txt");
    assert_picture("inbox-140x40.txt", &View::new((140, 40)).text(), wide);
    let narrow = include_str!("../../../tests/texts/inbox-80x40.txt");
    assert_picture("inbox-80x40.txt", &View::new((80, 40)).text(), narrow);
    let mut small = View::new((50, 14));
    let alone = small.text();
    let both = format!("{alone}{}", small.press(Key::Enter));
    let expected = include_str!("../../../tests/texts/inbox-50x14.txt");
    assert_picture("inbox-50x14.txt", &both, expected);
    assert_eq!(small.press(Key::Escape), alone);
}

#[test]
fn it_fits_into_every_size() {
    for width in (1..130).step_by(3) {
        for height in (1..50).step_by(2) {
            let mut view = View::new((width, height));
            view.draw();
            for key in [Key::Down, Key::Enter, Key::Char(' '), Key::Char('b')] {
                view.press(key);
            }
        }
    }
    // Also with nothing in it, and with something else than expected
    for objects in [vec![], vec![json!({"entries": [3, {}]}), Value::Null]] {
        for size in [(140, 40), (80, 24), (50, 14)] {
            let mut view = View::new(size);
            view.objects = objects.clone();
            view.draw();
            for key in [Key::Up, Key::Down, Key::Enter, Key::Char(' ')] {
                view.press(key);
            }
        }
    }
}

#[test]
fn what_the_person_reads_stays_while_the_list_moves() {
    let mut view = View::new((140, 40));
    view.press(Key::Down);
    assert_eq!(view.chosen(), "api/import");
    // It goes before all others, because it is older.
    let mut new = view.entries(0)[0].clone();
    new["name"] = "older".into();
    new["goal"] = "older".into();
    new["since"] = 5.into();
    view.entries(0).push(new);
    assert_eq!(view.chosen(), "api/import");
    let line = |text: &str, what: &str| {
        let line = text.lines().find(|line| line.contains(what));
        line.unwrap_or_else(|| panic!("no {what} in\n{text}"))
            .to_string()
    };
    let text = view.text();
    assert!(line(&text, "web/older").contains("web/older new"), "{text}");
    assert!(!line(&text, "web/help-typo").contains("new"), "{text}");
    // Once it was chosen, it is not new any more.
    view.press(Key::Up);
    view.press(Key::Up);
    assert_eq!(view.chosen(), "web/older");
    let text = view.press(Key::Down);
    assert!(!text.contains(" new"), "{text}");
    // A gate that was passed leaves the list, and the next one is in its place.
    assert_eq!(view.chosen(), "web/search");
    view.entries(0).remove(0);
    assert_eq!(view.chosen(), "api/import");
}

#[test]
fn a_goal_at_its_next_stop_is_new() {
    let mut view = View::new((140, 40));
    view.draw();
    view.entries(0)[1]["since"] = (NOW - 10).into();
    assert!(view.text().contains("web/help-typo new"));
}

#[test]
fn a_text_without_enough_room_can_be_read_to_its_end() {
    let mut view = View::new((100, 20));
    let text = view.text();
    assert!(
        text.contains("Let search include tags?") && text.contains("space more"),
        "{text}"
    );
    assert!(!text.contains("Answer in the chat"), "{text}");
    let mut text = String::new();
    for _ in 0..5 {
        text = view.press(Key::Char(' '));
    }
    assert!(
        text.contains("Answer in the chat of \"web\": search"),
        "{text}"
    );
    assert!(!text.contains("Let search include tags?"), "{text}");
    // Another one begins at its top.
    let text = view.press(Key::Down);
    assert!(text.contains("import: Import the old orders"), "{text}");
}

#[test]
fn a_list_without_enough_room_says_how_many_are_missing() {
    let mut view = View::new((80, 24));
    let one = view.entries(0)[1].clone();
    for n in 0..20 {
        let mut other = one.clone();
        other["name"] = format!("typo-{n}").into();
        other["since"] = (NOW - 100 + n).into();
        view.entries(0).push(other);
    }
    assert!(view.text().contains("more below"));
    for _ in 0..23 {
        view.press(Key::Down);
        view.chosen();
    }
    assert_eq!(view.chosen(), "web/typo-19");
    assert!(view.text().contains("more above"));
}

#[test]
fn doubts_about_a_card_stand_above_its_text() {
    let mut view = View::new((140, 40));
    assert!(!view.text().contains("The work has changed"));
    view.entries(0)[0]["fit"] = "changed".into();
    let text = view.text();
    let at = |what: &str| {
        text.find(what)
            .unwrap_or_else(|| panic!("no {what} in\n{text}"))
    };
    assert!(at("! The work has changed since this was written.") < at("ABOUT"));
    // Yellow is hard to read on white, so only the mark has it.
    let grid = view.draw();
    let shown = grid.text();
    let mut lines = shown.lines().zip(0..);
    let (line, y) = lines.find(|(line, _)| line.contains("! The work")).unwrap();
    let x = line[..line.find("! The work").unwrap()].chars().count();
    let ink = |x: usize| grid.cell(x, y).unwrap().fg;
    assert_eq!((ink(x), ink(x + 2)), (AMBER, INK));
    view.entries(0)[0]["fit"] = Value::Null;
    assert!(
        view.text()
            .contains("Nobody can see here how this goal is now.")
    );
}

#[test]
fn what_is_wrong_with_a_queue_is_said() {
    let mut view = View::new((140, 40));
    assert!(view.text().contains("api: no daemon is running"));
    view.objects[1]["queue"]["problem"] = "the queue cannot be read".into();
    view.now += 300;
    let text = view.text();
    assert!(text.contains("api: the queue cannot be read"), "{text}");
    assert!(text.contains("web: as it was 5m ago"), "{text}");
}

#[test]
fn a_worker_at_a_dialog_needs_no_card() {
    let mut view = View::new((140, 40));
    let entry = &mut view.entries(0)[0];
    entry["needs_person"]["why"] = "dialog".into();
    entry["can_have_card"] = false.into();
    entry["card"] = Value::Null;
    let text = view.text();
    assert!(text.contains("Answer it there."), "{text}");
    assert!(!text.contains("No card."), "{text}");
}

#[test]
fn as_text_it_has_everything_and_steers_no_terminal() {
    let mut objects = objects();
    let card = &mut objects[0]["entries"][0]["card"];
    card["unsure"] = "red \u{1b}[31mtext\u{7}\u{202e}".into();
    card["more"] = json!([format!("https://example.com/{}", "a".repeat(200))]);
    let text = in_words(&objects.iter().collect::<Vec<_>>(), NOW);
    assert!(
        text.starts_with("4 need you, 2 first\n! api: no daemon is running\n"),
        "{text}"
    );
    for what in [
        "Let search include tags?",
        "red  [31mtext",
        "No card.",
        "Release 0.12 this week?",
        "pefleet continue import",
        &"a".repeat(200),
    ] {
        assert!(text.contains(what), "no {what:?} in\n{text}");
    }
    let odd = |ch: char| ch.is_control() && ch != '\n' || ch == '\u{202e}';
    assert!(!text.contains(odd), "{text:?}");
}

#[test]
fn a_key_after_the_list_got_shorter_in_a_tiny_terminal_is_no_problem() {
    for key in [Key::Up, Key::Down] {
        let mut view = View::new((140, 40));
        for _ in 0..4 {
            view.press(Key::Down);
        }
        view.size = (30, 6);
        for object in &mut view.objects {
            object["entries"] = json!([]);
        }
        view.draw();
        view.press(key);
    }
}

#[test]
fn a_queue_that_cannot_be_read_comes_first_and_nobody_says_that_nothing_is_there() {
    let mut view = View::new((100, 30));
    for object in &mut view.objects {
        object["entries"] = json!([]);
        object["no_daemon"] = true.into();
    }
    view.objects[0]["queue"]["name"] = "a-project-with-a-long-name".into();
    assert!(view.text().contains("Nothing needs you."));
    view.objects[1]["queue"]["problem"] = "no answer yet".into();
    let text = view.text();
    assert!(text.contains("\n ! api: no answer yet"), "{text}");
    assert!(text.contains("not all is known"), "{text}");
    assert!(!text.to_lowercase().contains("nothing needs you"), "{text}");
}

#[test]
fn quick_decisions_have_a_group_of_their_own_at_the_top() {
    let mut view = View::new((140, 40));
    let typo = &mut view.entries(0)[1];
    typo["rank"] = 0.into();
    typo["needs_person"]["quick_decision"] = true.into();
    assert_eq!(view.chosen(), "web/help-typo");
    let text = view.text();
    let at = |what: &str| {
        text.find(what)
            .unwrap_or_else(|| panic!("no {what} in\n{text}"))
    };
    assert!(at("QUICK DECISIONS") < at("HOLDS UP OTHERS"), "{text}");
    at("4 need you, 1 quick, 2 first");
    at("at await-review for 5m, a quick decision");
    view.objects = vec![view.objects.remove(0)];
    view.entries(0).remove(0);
    let text = view.text();
    assert!(text.contains("1 needs you, a quick decision"), "{text}");
}
