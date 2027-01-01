use serde_json::{Value, json};

use super::super::full::{AMBER, INK};
use super::super::signs::Signs;
use super::reader::Writes;
use super::{
    Act, Look, Mode, Opened, Order, Reader, Say, WIDE, draw, entries, in_words, queue_names, title,
};
use crate::screen::{Grid, Key};

/// Two queues and a question that belongs to none, all of them made up
const OBJECTS: &str = include_str!("../../../tests/texts/inbox.json");
const NOW: i64 = 1797258000;

/// The hiragana that small letters stand for: those that no rule for the end of a line names
const HIRAGANA: &str = "\u{3042}\u{3046}\u{304b}\u{304c}\u{304f}\u{3050}\u{3053}\u{3055}\u{3056}\u{3059}\u{305a}\u{305d}\u{305f}\u{3060}\u{3064}\u{3065}\u{3066}\u{3067}\u{3068}\u{3069}\u{306a}\u{306b}\u{306c}\u{306e}\u{306f}\u{307b}";

/// The files have full-width Latin in place of Japanese: capital letters for kanji, digits for katakana, and small letters
/// for hiragana. Each has its own, so that a picture can be translated back.
fn japanese(ch: char) -> char {
    let nth = |first: char| ch as u32 - first as u32;
    let other = match ch {
        'Ａ'..='Ｚ' => char::from_u32(0x4e00 + nth('Ａ')),
        '０'..='９' => char::from_u32(0x30ab + nth('０')),
        'ａ'..='ｚ' => HIRAGANA.chars().nth(nth('ａ') as usize),
        _ => None,
    };
    other.unwrap_or(ch)
}

fn in_japanese(text: &str) -> String {
    text.chars().map(japanese).collect()
}

fn in_latin(text: &str) -> String {
    let letters = || ('Ａ'..='Ｚ').chain('０'..='９').chain('ａ'..='ｚ');
    let back = |ch| letters().find(|letter| japanese(*letter) == ch);
    text.chars().map(|ch| back(ch).unwrap_or(ch)).collect()
}

fn objects() -> Vec<Value> {
    serde_json::from_str(&in_japanese(OBJECTS)).unwrap()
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
            reader: Reader {
                can_answer: true,
                ..Reader::default()
            },
        }
    }

    fn draw(&mut self) -> Grid {
        let look = Look {
            sandbox: false,
            here: false,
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
        self.act(key);
        self.text()
    }

    /// Press a key, and return what has to be done outside of the view.
    fn act(&mut self, key: Key) -> Act {
        self.act_with(key, true)
    }

    fn act_with(&mut self, key: Key, may_send: bool) -> Act {
        let objects: Vec<&Value> = self.objects.iter().collect();
        let names = queue_names(&objects);
        let entries = self.reader.divide(entries(&objects, &names));
        self.reader.press(key, &entries, may_send)
    }

    /// Press these, look at the picture after each, and carry out what they lead to. Returns what was answered: the name
    /// of the entry and the answer, or with `refusal` what the person was told.
    fn say(&mut self, keys: &str, refusal: Option<&str>) -> Vec<(String, String)> {
        let given = std::cell::RefCell::new(Vec::new());
        let give = |entry: &Value, say: Say| {
            let name = entry["name"].as_str().unwrap().to_string();
            given.borrow_mut().push((name, format!("{say:?}")));
            match refusal {
                Some(why) => Err(why.to_string()),
                None => Ok((
                    json!({"answer": "yes", "at": 5, "via": "here"}),
                    entry["test_hint"].as_str().map(String::from),
                )),
            }
        };
        for ch in keys.chars() {
            let key = match ch {
                '\r' => Key::Enter,
                '\x1b' => Key::Escape,
                ch => Key::Char(ch),
            };
            if let Act::Give(back) = self.act(key) {
                let objects: Vec<&Value> = self.objects.iter().collect();
                let names = queue_names(&objects);
                let entries = self.reader.divide(entries(&objects, &names));
                self.reader.give(&entries, back, &give);
            }
            self.draw();
        }
        given.into_inner()
    }

    /// Choose the question, which is the first one that can be answered with yes.
    fn at_question(size: (usize, usize)) -> View {
        let mut view = View::new(size);
        view.draw();
        view.say("jj", None);
        assert_eq!(view.chosen(), "release-0-12");
        view
    }

    fn question(&mut self) -> &mut Value {
        &mut self.entries(2)[0]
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
    let text = in_latin(text);
    if text != expected {
        let path = std::env::temp_dir().join(format!("pefleet-{name}"));
        std::fs::write(&path, &text).unwrap();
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
    let next = small.press(Key::Char(' '));
    assert!(
        next.contains("[1] https://example.com/web/issues/12"),
        "{next}"
    );
    assert!(
        next.find("[1]").unwrap() < next.find("CHOICES").unwrap(),
        "{next}"
    );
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
            view.say("jyjaone\x15\u{65e5}\u{672c}\u{8a9e}", None);
            view.press(Key::Pasted('\n'));
            for _ in 0..9 {
                view.press(Key::NewLine);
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
    assert!(!text.contains("in the chat of"), "{text}");
    let mut text = String::new();
    for _ in 0..5 {
        text = view.press(Key::Char(' '));
    }
    assert!(
        text.contains("Answer here, or in the chat of \"web\": search"),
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

/// A view with so many entries of each rank and nothing else. Their names begin with the rank.
fn of_ranks(size: (usize, usize), ranks: &[(i64, usize)]) -> View {
    let mut view = View::new(size);
    view.objects.truncate(1);
    let one = view.entries(0)[1].clone();
    view.entries(0).clear();
    for (rank, many) in ranks {
        for n in 0..*many {
            let mut entry = one.clone();
            entry["name"] = format!("r{rank}-{n}").into();
            entry["rank"] = (*rank).into();
            entry["since"] = (NOW - 100).into();
            view.entries(0).push(entry);
        }
    }
    view
}

/// What the list shows, without the first line, the keys and the text beside it: the titles, the ranks of the entries
/// with the place of the chosen one among them, and the last line if it counts what is missing
fn listed(view: &mut View) -> (Vec<String>, Option<String>) {
    let text = view.text();
    // Beside the text, there is a line of air above the list.
    let top = if view.size.0 >= WIDE { 2 } else { 1 };
    let lines = text.lines().skip(top).take(view.size.1 - top - 1);
    let lines = lines.map(|line| line.split('│').next().unwrap().trim_end().to_string());
    let mut lines: Vec<String> = lines.take_while(|line| !line.starts_with('─')).collect();
    while lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    let is_count = |line: &mut String| line.contains(" more ");
    let count = lines.pop_if(is_count);
    (lines, count)
}

/// Go down and up again through the whole list. At each entry, look whether the list says what it has to.
fn walk(view: &mut View, ranks: &[(i64, usize)]) {
    let all: Vec<i64> = ranks
        .iter()
        .flat_map(|(rank, many)| vec![*rank; *many])
        .collect();
    let last = all.len() - 1;
    view.draw();
    for at in (0..=last).chain((0..last).rev()) {
        if at > view.reader.at {
            view.press(Key::Down);
        } else if at < view.reader.at {
            view.press(Key::Up);
        }
        let (lines, count) = listed(view);
        let shown = format!("{:?}, at {at}:\n{}\n{count:?}", view.size, lines.join("\n"));
        let (mut under, mut titles, mut entries, mut chosen) = ("", Vec::new(), Vec::new(), None);
        for line in lines.iter().filter(|line| !line.is_empty()) {
            let rank = line
                .trim_start_matches(['▌', ' '])
                .strip_prefix('r')
                .and_then(|rest| rest.split('-').next()?.parse::<i64>().ok());
            match rank {
                None => {
                    under = line.trim();
                    titles.push(under);
                }
                Some(rank) => {
                    assert_eq!(under, title(rank), "{shown}");
                    if line.starts_with('▌') {
                        chosen = Some(entries.len());
                    }
                    entries.push(rank);
                }
            }
        }
        let chosen = chosen.unwrap_or_else(|| panic!("nothing is chosen in {shown}"));
        assert_eq!(lines[0].trim(), title(entries[0]), "{shown}");
        assert!(lines[1].contains(&format!("r{}-", entries[0])), "{shown}");
        let mut once = titles.clone();
        once.dedup();
        assert_eq!(once, titles, "{shown}");
        let above = at - chosen;
        let below = all.len() - above - entries.len();
        assert_eq!(all[above..above + entries.len()], entries, "{shown}");
        let expected = match (above, below) {
            (0, 0) => None,
            (0, below) => Some(format!(" {below} more below")),
            (above, 0) => Some(format!(" {above} more above")),
            (above, below) => Some(format!(" {above} more above, {below} below")),
        };
        assert_eq!(count, expected, "{shown}");
        // What needs nothing from the person is only there if they have gone to it, or all that needs them is there too.
        if all[at] < 3 && entries.iter().any(|rank| *rank >= 3) {
            assert_eq!(above, 0, "{shown}");
        }
    }
}

#[test]
fn a_list_keeps_its_titles_however_long_it_is() {
    // 24 lines without the first one and the keys are 22.
    let fits = [(1, 2), (2, 7), (3, 5), (4, 1)];
    let mut view = of_ranks((50, 24), &fits);
    let (lines, count) = listed(&mut view);
    assert_eq!((lines.len(), count), (22, None));
    walk(&mut view, &fits);

    let too_long = [(1, 2), (2, 7), (3, 5), (4, 2)];
    let mut view = of_ranks((50, 24), &too_long);
    let (lines, count) = listed(&mut view);
    assert!(lines.contains(&" YOU HAVE ANSWERED".into()), "{lines:?}");
    assert_eq!(count.as_deref(), Some(" 2 more below"));
    walk(&mut view, &too_long);

    // Several screens. Alone, above the text and beside it, also in the smallest terminals
    let long = [(0, 1), (1, 6), (2, 27), (3, 12), (4, 13), (5, 2), (6, 1)];
    for size in [
        (50, 24),
        (80, 24),
        (140, 67),
        (140, 24),
        (100, 16),
        (60, 16),
        (40, 8),
    ] {
        let mut view = of_ranks(size, &long);
        view.reader.shows_all = true;
        walk(&mut view, &long);
    }
}

#[test]
fn the_last_one_that_needs_the_person_comes_before_what_is_closed() {
    let mut view = of_ranks((140, 67), &[(2, 34), (3, 12), (4, 30)]);
    view.draw();
    for _ in 0..33 {
        view.press(Key::Down);
    }
    let (lines, _) = listed(&mut view);
    let many = |rank: &str| lines.iter().filter(|line| line.contains(rank)).count();
    assert_eq!(many("r2-"), 34, "{lines:?}");
}

#[test]
fn far_below_what_needs_the_person_the_next_entries_are_in_view_too() {
    let mut view = of_ranks((50, 24), &[(2, 3), (4, 40)]);
    view.draw();
    view.say("Gkkkkkkkkkkkkkkk", None);
    let (lines, _) = listed(&mut view);
    let chosen = lines.iter().position(|line| line.starts_with('▌')).unwrap();
    assert!(chosen + 5 < lines.len(), "{lines:?}");
}

#[test]
fn the_list_stays_at_its_end_when_the_last_entry_goes_while_somebody_writes_about_it() {
    let mut view = of_ranks((140, 24), &[(2, 30)]);
    view.draw();
    view.say("Gn", None);
    assert!(matches!(view.reader.mode, Mode::Write(..)));
    let chosen = view.reader.chosen.clone().unwrap();
    let name = chosen.split('\n').nth(2).unwrap().to_string();
    view.entries(0).retain(|entry| entry["name"] != *name);
    let text = view.text();
    assert!(
        text.contains("more above") && !text.contains(" below"),
        "{text}"
    );
}

#[test]
fn a_long_list_fits_into_every_height_also_below_a_question() {
    for height in 1..50 {
        for keys in ["y", "GG", "jjjn"] {
            let mut view = of_ranks((140, 40), &[(1, 3), (2, 9), (3, 9)]);
            view.draw();
            view.say(keys, None);
            // The terminal gets smaller while the question is there.
            for width in [40, 60, 100] {
                view.size = (width, height);
                let text = view.text();
                // With room for only one of the two, the question is below the text, and there is no list.
                let has_list = height >= 8 && (!view.reader.open || width >= 60 && height >= 16);
                assert_eq!(text.contains('▌'), has_list, "{width}x{height}:\n{text}");
            }
        }
    }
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
    assert!(at("! The work has changed since this was written.") < at("WHY NOW / EVIDENCE"));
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
fn the_name_of_a_queue_is_there_as_a_whole_or_not_at_all() {
    let label = |queue: &str, size| {
        let mut view = View::new(size);
        view.objects[0]["queue"]["name"] = queue.into();
        view.chosen()
    };
    let long = "customer-dashboard";
    assert_eq!(
        label("customer-portals", (140, 40)),
        "customer-portals/sear~"
    );
    assert_eq!(label(long, (80, 40)), "customer-dashboard/search");
    assert_eq!(label(long, (100, 40)), "…/search");
    assert_eq!(label("a-project-with-a-long-name", (50, 14)), "…/search");
}

#[test]
fn two_queues_of_one_project_are_told_apart() {
    let mut view = View::new((140, 40));
    view.objects[0]["queue"] = json!({"name": "web", "home": "/home/ada/web/.local/pefleet"});
    view.objects[1]["queue"] = json!({"name": "web", "home": "/home/ada/web/.pefleet"});
    let text = view.text();
    assert!(text.contains(" ! web: no daemon"), "{text}");
    assert!(text.contains("▌web/.local/search "), "{text}");
    assert!(text.contains(" web/import "), "{text}");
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
fn a_card_that_was_asked_for_says_how_far_it_is() {
    let errand = |state: &str| json!({"state": state, "since": NOW - 300, "why": "git broke"});
    let begun = "No card yet. The worker has been writing it for 5m.";
    for (state, said, kind) in [
        ("asked", "No card yet. It was asked for 5m ago", "card…"),
        ("starting", "No card yet. A new worker is starting", "card…"),
        ("writing", begun, "card…"),
        (
            "failed",
            "No card. The worker was asked for one, but: git broke",
            "gate",
        ),
    ] {
        let mut objects = objects();
        let entry = objects[0]["entries"][1].as_object_mut().unwrap();
        assert!(entry["card"].is_null() && entry["needs_person"]["why"] == "gate");
        entry.insert("card_errand".into(), errand(state));
        let text = in_words(&objects.iter().collect::<Vec<_>>(), NOW);
        assert!(text.contains(said), "no {said:?} in\n{text}");

        let mut view = View::new((140, 40));
        view.objects = objects;
        let text = view.text();
        let line = text.lines().find(|line| line.contains("help-typo"));
        assert!(line.is_some_and(|line| line.contains(kind)), "{text}");

        // One that is about older work is still there to read. One that is right says it all.
        let entry = &mut view.entries(0)[0];
        entry["card_errand"] = errand(state);
        for (fit, says) in [("changed", true), ("now", false)] {
            view.entries(0)[0]["fit"] = fit.into();
            let text = in_words(&view.objects.iter().collect::<Vec<_>>(), NOW);
            assert_eq!(text.contains("No new card"), says, "{text}");
            assert!(text.contains("Let search include tags?"), "{text}");
        }
    }
}

#[test]
fn as_text_it_has_everything_and_steers_no_terminal() {
    let mut objects = objects();
    let card = &mut objects[0]["entries"][0]["card"];
    card["unsure"] = "red \u{1b}[31mtext\u{7}\u{202e}".into();
    let url = format!("https://example.com/{}?view=diff#L42", "a".repeat(200));
    card["more"] = json!(["review notes.md", url]);
    objects[0]["entries"][0]["next"] = json!({"text":"Inspect the diff", "url":url});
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
    assert_eq!(text.matches(&url).count(), 1);
    assert!(
        text.contains(&format!("[1] review notes.md\n  [2] {url}\nCHOICES")),
        "{text}"
    );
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
    assert!(at("QUICK DECISIONS") < at("NEEDS YOU FIRST"), "{text}");
    at("4 need you, 1 quick, 2 first");
    at("at await-review for 5m, a quick decision");
    view.objects = vec![view.objects.remove(0)];
    view.entries(0).remove(0);
    let text = view.text();
    assert!(text.contains("1 needs you, a quick decision"), "{text}");
}

/// Let the next move be that of somebody else. The rank is the one that the caller gives for that.
fn goes_to(entry: &mut Value, who: &str) {
    entry["rank"] = if who == "worker" { 6 } else { 5 }.into();
    entry["can_have_card"] = false.into();
    entry["next"] = json!({"who": who, "text": "#15 waits for a review by bob", "url": "https://example.com/pull/15",
        "since": NOW - 7500, "at": NOW});
}

#[test]
fn what_waits_for_somebody_else_is_counted_and_one_key_shows_it() {
    let mut view = View::new((140, 40));
    let mut other = view.entries(0)[1].clone();
    other["name"] = "tags".into();
    goes_to(&mut other, "others");
    let mut broken = other.clone();
    broken["name"] = "export".into();
    goes_to(&mut broken, "worker");
    view.entries(0).extend([broken, other]);
    let text = view.text();
    let count = "4 need you, 2 first · hidden: 1 waits for others, 1 for a worker ";
    assert!(text.contains(count), "{text}");
    assert!(
        !text.contains("web/tags") && !text.contains("web/export"),
        "{text}"
    );
    assert!(text.contains("h hidden"), "{text}");

    // Nobody can answer in a terminal of an agent, but look.
    view.reader.can_answer = false;
    assert_eq!(view.act(Key::Char('h')), Act::Again);
    let text = view.text();
    let at = |what: &str| {
        text.find(what)
            .unwrap_or_else(|| panic!("no {what} in\n{text}"))
    };
    at("4 need you, 2 first · not yours: 1 waits for others, 1 for a worker ");
    at("h hide");
    assert!(at(" NEEDS YOU ") < at("WAIT FOR OTHERS"), "{text}");
    assert!(
        at("WAIT FOR OTHERS") < at("WAIT FOR THEIR WORKER"),
        "{text}"
    );
    let row = |name: &str| text.lines().find(|line| line.contains(name)).unwrap();
    assert!(row("web/tags").contains(" others "), "{text}");
    assert!(row("web/export").contains(" worker "), "{text}");
    assert!(!text.contains(" new"), "{text}");
    view.say("G", None);
    let text = view.text();
    assert!(text.contains("NEXT MOVE"), "{text}");
    assert!(text.contains("review by bob, for 2h05"), "{text}");
    assert!(text.contains("https://example.com/pull/15"), "{text}");
    assert!(!text.contains("DECIDE"), "{text}");

    // The chosen one goes, and nobody has to hear why.
    view.say("h", None);
    let text = view.text();
    assert!(!text.contains("web/export"), "{text}");
    assert!(!text.contains("waits for its worker now"), "{text}");
}

#[test]
fn a_paused_gate_is_counted_and_shown_after_h_and_p_pauses_or_ends_that() {
    let mut view = View::new((140, 40));
    let mut paused = view.entries(0)[1].clone();
    paused["name"] = "tags".into();
    paused["goal"] = "tags".into();
    paused["rank"] = 7.into();
    paused["needs_person"]["paused_since"] = (NOW - 7200).into();
    view.entries(0).push(paused);
    let text = view.text();
    assert!(
        text.contains("4 need you, 2 first · hidden: 1 paused "),
        "{text}"
    );
    assert!(!text.contains("web/tags"), "{text}");
    // On a gate that is not paused, p pauses it.
    assert_eq!(view.act(Key::Char('p')), Act::Pause(true));

    assert_eq!(view.act(Key::Char('h')), Act::Again);
    view.say("G", None);
    let text = view.text();
    assert!(text.contains(" PAUSED "), "{text}");
    let row = text
        .lines()
        .find(|line| line.trim_start_matches(['▌', ' ']).starts_with("web/tags"));
    assert!(row.unwrap().contains(" paused "), "{text}");
    assert!(
        text.contains("Paused for 2h00. No watcher runs for it"),
        "{text}"
    );
    assert!(text.contains("p unpause"), "{text}");
    assert_eq!(view.act(Key::Char('p')), Act::Pause(false));

    // Nobody pauses anything in a terminal of an agent.
    view.reader.can_answer = false;
    assert_eq!(view.act(Key::Char('p')), Act::Nothing);
}

#[test]
fn the_count_of_what_is_hidden_fits_into_the_top_line() {
    for (width, expected) in [
        (
            140,
            "4 need you, 2 first · hidden: 25 wait for others, 3 for workers ",
        ),
        (
            80,
            " 4 need you · hidden: 25 wait for others, 3 for workers ",
        ),
        (50, " 4 need you · 28 hidden "),
        (40, " 4 need you +28 "),
    ] {
        let mut view = View::new((width, 20));
        for n in 0..28 {
            let mut other = view.entries(0)[1].clone();
            other["name"] = format!("other-{n}").into();
            goes_to(&mut other, if n < 25 { "others" } else { "worker" });
            view.entries(0).push(other);
        }
        let text = view.text();
        let first = text.lines().next().unwrap();
        assert!(first.contains(expected), "{first}");
    }
    let mut view = View::new((40, 10));
    view.objects.truncate(1);
    goes_to(&mut view.entries(0)[0], "others");
    goes_to(&mut view.entries(0)[1], "worker");
    assert!(view.text().contains("pefleet inbox   2 hidden "));
    let mut view = View::new((100, 30));
    view.objects.truncate(1);
    goes_to(&mut view.entries(0)[0], "worker");
    goes_to(&mut view.entries(0)[1], "worker");
    let text = view.text();
    assert!(
        text.contains("nothing needs you · hidden: 2 wait for workers "),
        "{text}"
    );
    assert!(
        text.contains("h shows 2 that wait for somebody else."),
        "{text}"
    );
}

#[test]
fn a_chosen_entry_that_goes_to_others_says_so_and_is_new_when_it_comes_back() {
    let mut view = View::new((140, 40));
    assert_eq!(view.chosen(), "web/search");
    let before = view.entries(0)[0].clone();
    goes_to(&mut view.entries(0)[0], "others");
    let text = view.text();
    assert!(
        text.contains("web/search waits for others now. h shows it."),
        "{text}"
    );
    assert_eq!(view.chosen(), "api/import");
    view.entries(0)[0] = before;
    assert!(view.text().contains("web/search new"));

    // What the person writes goes to the agent all the same.
    view.say("k", None);
    assert_eq!(view.chosen(), "web/search");
    view.say("ah", None);
    goes_to(&mut view.entries(0)[0], "others");
    view.entries(0)[0]["card"]["title"] = "Still here".into();
    let text = view.text();
    assert!(text.contains("Still here"), "{text}");
    assert_eq!(view.chosen(), "web/search");
    assert_eq!(view.say("\r", None), [own("search", "Text(\"h\")")]);
    // The queue does not know of the answer yet. It stays in the list until the person goes on with a key.
    assert_eq!(view.chosen(), "web/help-typo");
    assert!(view.text().contains(" web/search "));
    view.say("k", None);
    assert!(!view.text().contains("web/search"));
}

#[test]
fn the_first_word_about_a_listed_gate_makes_it_no_news() {
    let mut view = View::new((140, 40));
    view.draw();
    let typo = &mut view.entries(0)[1];
    typo["next"] = json!({"who": "person", "text": "alice wants changes on #12", "url": null, "since": NOW, "at": NOW});
    let text = view.text();
    assert!(!text.contains("web/help-typo new"), "{text}");
    view.say("G", None);
    let text = view.text();
    let at = |what: &str| {
        text.find(what)
            .unwrap_or_else(|| panic!("no {what} in\n{text}"))
    };
    assert!(at("alice wants changes on #12, for 0s") < at("DECIDE"));
}

#[test]
fn doubts_about_what_is_hidden_stand_beside_the_other_problems() {
    let mut view = View::new((140, 40));
    view.objects[1]["follower"] = "the follower is broken: exit code 3".into();
    let text = view.text();
    let line = "! api: no daemon is running   api: the follower is broken: exit code 3";
    assert!(text.contains(line), "{text}");
}

#[test]
fn as_text_what_is_hidden_has_a_line_each() {
    let mut objects = objects();
    goes_to(&mut objects[0]["entries"][0], "others");
    goes_to(&mut objects[0]["entries"][1], "worker");
    let text = in_words(&objects.iter().collect::<Vec<_>>(), NOW);
    assert!(
        text.starts_with("2 need you, 1 first · hidden: 1 waits for others, 1 for a worker\n"),
        "{text}"
    );
    let end = "\nNot yours at the moment:
web/search \"Let search include tags?\" · others: #15 waits for a review by bob · https://example.com/pull/15
web/help-typo · worker: #15 waits for a review by bob · https://example.com/pull/15\n";
    assert!(text.ends_with(end), "{text}");
}

fn own(name: &str, answer: &str) -> (String, String) {
    (name.into(), answer.into())
}

#[test]
fn the_keys_of_vim_move_and_those_that_answer_are_others() {
    let mut view = View::new((140, 20));
    view.draw();
    for (keys, chosen) in [
        ("j", "api/import"),
        ("k", "web/search"),
        ("G", "web/help-typo"),
        ("j", "web/help-typo"),
        ("gg", "web/search"),
    ] {
        assert_eq!(view.say(keys, None), []);
        assert_eq!(view.chosen(), chosen, "after {keys}");
    }
    let top = view.text();
    view.say("\x04", None);
    assert_ne!(view.text(), top);
    view.say("\x15", None);
    assert_eq!(view.text(), top);
    assert_eq!(view.act(Key::Char('d')), Act::Diff);
    assert_eq!(view.act(Key::Char('q')), Act::Leave);
    // No options, and nothing to take back
    assert_eq!(view.say("1\ru", None), []);
    let text = view.press(Key::Char('\u{ff4a}'));
    assert!(text.contains("without an input method"), "{text}");
}

#[test]
fn a_slow_read_cannot_turn_an_early_enter_into_an_answer() {
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    let mut view = View::at_question((140, 40));
    view.press(Key::Char('y'));
    let shown = Instant::now();
    let mut until = Some(shown + super::GUARD);
    let now = Cell::new(shown + Duration::from_millis(299));
    let mut read = |view: &mut View, pieces: &[(u64, Vec<Key>)]| {
        let mut pieces = pieces.iter();
        let input = super::read_keys(
            &mut until,
            || now.get(),
            1000,
            &view.reader.mode,
            |ms| {
                let (expected, keys) = pieces.next().unwrap();
                assert_eq!(ms, *expected);
                now.set(shown + Duration::from_millis(500));
                Some((keys.clone(), false))
            },
        )
        .unwrap();
        assert!(pieces.next().is_none());
        for key in input.keys {
            let act = view.act_with(key, input.may_send);
            if act != Act::Nothing {
                return act;
            }
        }
        Act::Nothing
    };
    // Enter wakes the read before the deadline. The view runs again only after it.
    assert_eq!(
        read(&mut view, &[(1, vec![Key::Enter]), (0, vec![Key::Escape])]),
        Act::Nothing
    );
    // Another fragment was waiting behind Escape.
    assert_eq!(
        read(&mut view, &[(0, vec![Key::Enter]), (0, vec![])]),
        Act::Nothing
    );
    assert!(matches!(view.reader.mode, Mode::Ask(..)));
    assert_eq!(
        read(&mut view, &[(1000, vec![Key::Enter]), (50, vec![])]),
        Act::Give(false)
    );
}

#[test]
fn an_enter_split_from_either_side_of_a_paste_does_not_send() {
    use std::io::Write;
    use std::time::{Duration, Instant};

    crate::screen::with_pty(|writer, screen| {
        let shown = Instant::now();
        for key in *b"ay" {
            let mut view = View::at_question((140, 40));
            writer.write_all(&[key]).unwrap();
            let (keys, partial) = screen.input_keys(1000).unwrap();
            assert_eq!(keys, [Key::Char(char::from(key))]);
            assert!(!partial);
            view.press(keys[0]);
            let mut until = Some(shown + super::GUARD);
            let mut press = |view: &mut View, ms, parts: &[&[u8]]| {
                let mut parts = parts.iter();
                let input = super::read_keys(
                    &mut until,
                    || shown + Duration::from_millis(ms),
                    1000,
                    &view.reader.mode,
                    |wait| {
                        // Write the next part only once the previous read has returned.
                        writer.write_all(parts.next().unwrap()).unwrap();
                        screen.input_keys(wait)
                    },
                )
                .unwrap();
                assert!(parts.next().is_none());
                for key in input.keys {
                    assert_eq!(view.act_with(key, input.may_send), Act::Nothing);
                }
                view.draw();
            };
            press(&mut view, 299, &[b"\r"]);
            press(&mut view, 400, &[b"", b""]);
            if key == b'y' {
                assert!(matches!(view.reader.mode, Mode::Ask(..)));
            }
            let symbol = "\u{20ac}";
            let (first, rest) = symbol.as_bytes().split_at(1);
            press(&mut view, 500, &[b"\r", first]);
            press(&mut view, 501, &[rest]);
            if key == b'a' {
                press(&mut view, 502, &[b"\r"]);
                assert!(view.text().contains(symbol));
                press(&mut view, 600, &[b"", b""]);
                press(&mut view, 700, &[b"\r", b"two"]);
                assert!(view.text().contains("two"));
            }
        }
    });
}

#[test]
fn an_answer_is_asked_once_and_every_other_key_ends_that() {
    let mut view = View::at_question((140, 40));
    let text = view.press(Key::Char('y'));
    assert!(
        text.contains("Answer yes to \"Release 0.12 this week?\"?")
            && text.contains("enter send   esc cancel"),
        "{text}"
    );
    for key in ["y", "j", "q", "\x1b", "\x03"] {
        assert_eq!(view.say(&format!("{key}\r"), None), [], "{key:?}");
        assert_eq!(view.chosen(), "release-0-12");
        view.say("y", None);
    }
    assert_eq!(view.say("\r", None), [own("release-0-12", "Yes")]);
    let text = view.text();
    assert!(
        text.contains("Answered release-0-12. u takes it back."),
        "{text}"
    );
    view.say("k", None);
    assert_eq!(view.say("n\r", None), [own("release-0-12", "No")]);
    view.say("k", None);
    // A paste is no key.
    for ch in "y\n".chars() {
        assert_eq!(view.act(Key::Pasted(ch)), Act::Nothing);
    }
    assert!(matches!(view.reader.mode, Mode::Look));
    // The question is about what was on the screen.
    view.say("y", None);
    view.question()["id"] = "3".into();
    let text = view.text();
    assert!(text.contains("The card has changed."), "{text}");
    assert_eq!(view.say("\r", None), []);
    view.say("y", None);
    view.question()["name"] = "another".into();
    assert!(view.text().contains("It is not open any more."));
    assert_eq!(view.say("\r", None), []);
    let refused = view.say("ggjjy\r", Some("Somebody was faster."));
    assert_eq!(refused, [own("another", "Yes")]);
    assert!(view.text().contains("Somebody was faster."));
}

#[test]
fn with_options_a_number_answers() {
    let mut view = View::at_question((140, 40));
    view.question()["card"]["options"] = json!(["This week", "The next one"]);
    view.question()["keys"] = json!({"yes": false, "no": false, "text": true, "back": false,
        "options": ["This week", "The next one"]});
    let text = view.text();
    assert!(
        text.contains("2  The next one") && text.contains("1-2 pick"),
        "{text}"
    );
    // There are no counts as in vim.
    assert_eq!(view.say("2j\ry\r3\r", None), []);
    let text = view.press(Key::Char('2'));
    assert!(text.contains("Answer 2, \"The next one\", to"), "{text}");
    assert_eq!(view.say("\r", None), [own("release-0-12", "Option(2)")]);
}

#[test]
fn a_text_is_written_in_place_and_stays_until_it_is_sent() {
    let mut view = View::at_question((80, 40));
    view.say("a", None);
    assert_eq!(view.say("qy1 d\u{ff21}\u{ff22}", None), []);
    view.press(Key::NewLine);
    let text = view.press(Key::Char('\u{ff23}'));
    let expected = include_str!("../../../tests/texts/inbox-write-80x40.txt");
    assert_picture("inbox-write-80x40.txt", &text, expected);
    assert_eq!(view.draw().cursor, Some((5, 38)));

    // The list moves, and the person goes on writing about the same question.
    let mut new = view.entries(0)[0].clone();
    new["name"] = "older".into();
    view.entries(0).push(new);
    assert_eq!(view.chosen(), "release-0-12");
    // Another entry has another text.
    view.say("\x1bgaother\x1b", None);
    view.say("jjj", None);
    assert_eq!(view.chosen(), "release-0-12");
    let sent = own("release-0-12", "Text(\"qy1 d\u{ff21}\u{ff22}\\n\u{ff23}\")");
    let refused = view.say("a\r", Some("The card has changed."));
    assert_eq!(refused, std::slice::from_ref(&sent));
    assert!(view.text().contains("The card has changed."));
    assert_eq!(view.say("\r", None), [sent]);
    assert!(view.draw().cursor.is_none());
    // It was sent, so the next one begins anew.
    view.say("ka", None);
    assert!(matches!(&view.reader.mode, Mode::Write(_, field) if field.text().is_empty()));
}

#[test]
fn what_is_written_about_a_question_that_is_gone_goes_to_nobody_else() {
    let mut view = View::at_question((140, 40));
    view.say("atext", None);
    view.entries(2).clear();
    let text = view.text();
    assert!(
        text.contains("The last version is three weeks old.") && text.contains("text"),
        "{text}"
    );
    assert_eq!(view.say("\r", None), []);
    assert!(view.text().contains("so nothing was sent"));
    view.say("\x1b", None);
    assert_ne!(view.chosen(), "release-0-12");
    view.say("a", None);
    if let Mode::Write(_, field) = &view.reader.mode {
        assert_eq!(field.text(), "");
    }
}

#[test]
fn the_editor_gets_the_text_and_gives_it_back_without_sending_it() {
    let mut view = View::at_question((140, 40));
    view.say("aone", None);
    assert_eq!(view.act(Key::Char('\u{7}')), Act::Edit);
    view.reader.take_text(Err("The editor has failed".into()));
    assert!(view.text().contains("The editor has failed"));
    view.reader.take_text(Ok("one\ntwo".into()));
    let sent = own("release-0-12", "Text(\"one\\ntwo\")");
    assert_eq!(view.say("\r", None), [sent]);
}

#[test]
fn bounded_handoff_fits_the_smallest_screen_and_clears_on_take() {
    let mut view = View::at_question((140, 40));
    view.question()["test_hint"] = "No listener".into();
    view.say("y\r", None);
    view.size = (40, 8);
    let text = view.text();
    assert!(
        text.contains("Return to the original chat") && text.contains("u takes it back"),
        "{text}"
    );
    let question = view.question();
    question["answered"] = json!({"state":"taken","given":{"answer":"yes","at":5,"via":"here"}});
    assert!(!view.text().contains("Return to the original chat"));
}

#[test]
fn in_a_small_terminal_only_an_open_text_can_be_answered() {
    let mut view = View::at_question((40, 14));
    assert_eq!(view.say("y\x1ba\x1b", None), []);
    assert!(matches!(view.reader.mode, Mode::Look));
    let text = view.press(Key::Enter);
    let keys = text.lines().last().unwrap();
    assert_eq!(keys, " esc back  y yes  n no  a write  q quit");
    assert_eq!(view.say("y\r", None), [own("release-0-12", "Yes")]);
}

#[test]
fn taking_back_an_answer_and_moving_before_refresh_is_no_news() {
    let mut view = View::new((140, 40));
    let open = view.question().clone();
    let question = view.question();
    question["rank"] = 3.into();
    question["since"] = NOW.into();
    question["keys"] = json!({"back": true});
    question["answered"] = json!({"state": "waiting", "given": {"answer": "yes", "at": NOW}});
    view.draw();
    assert_eq!(view.say("Gug", None), [own("release-0-12", "Back")]);
    *view.question() = open;
    let text = view.text();
    assert!(!text.contains("release-0-12 new"), "{text}");
}

#[test]
fn an_answer_stays_in_the_list_until_it_is_over() {
    let mut view = View::at_question((140, 40));
    let given = json!({"answer": "yes", "option": null, "text": "", "at": NOW - 12, "via": "inbox t1 (pid 2)"});
    let question = view.question();
    question["rank"] = 3.into();
    question["since"] = (NOW - 12).into();
    question["keys"] =
        json!({"yes": false, "no": false, "options": [], "text": false, "back": true});
    question["answered"] = json!({"state": "waiting", "given": given, "taken_at": null});
    let mut done = question.clone();
    done["rank"] = 4.into();
    done["closed_at"] = (NOW - 5).into();
    done["keys"] = Value::Null;
    done["answered"]["state"] = "closed".into();
    done["answered"]["report"] = "Released it.".into();
    view.entries(2).push(done);
    let text = view.text();
    for what in [
        "3 need you, 2 first",
        " YOU HAVE ANSWERED ",
        " CLOSED WITH A REPORT ",
        "12s ago. Not read yet.",
        "Answered in another inbox (inbox t1 (pid 2)). Not here.",
        "u take back",
    ] {
        assert!(text.contains(what), "no {what:?} in\n{text}");
    }
    view.reader.given.push(given);
    assert!(!view.text().contains("Not here"));
    assert_eq!(view.say("yna\ru", None), [own("release-0-12", "Back")]);
    view.now += 300;
    assert!(view.text().contains("Nobody has read this for 5m"));
    view.say("G", None);
    let text = view.text();
    assert!(
        text.contains("Released it.") && !text.contains("y yes"),
        "{text}"
    );
}

#[test]
fn in_a_terminal_of_an_agent_nothing_can_be_answered() {
    let mut view = View::at_question((140, 40));
    view.reader.can_answer = false;
    assert_eq!(view.say("y\ra\r", None), []);
    let text = view.text();
    assert!(text.contains("was opened by an agent"), "{text}");
    assert!(
        !text.contains("y yes") && !text.contains("a write"),
        "{text}"
    );
}

#[test]
fn the_theme_of_a_goal_is_behind_its_name() {
    let mut view = View::new((140, 40));
    assert!(!view.text().contains("theme"));
    view.entries(0)[0]["theme"] = "inbox".into();
    assert!(
        view.text()
            .contains("web/search · theme inbox · at await-review for 2h00 · 3f2a9c1")
    );
}

#[test]
fn a_question_of_a_worker_says_so() {
    let mut view = View::new((140, 40));
    view.entries(0)[0]["card"]["worker"] = "filter".into();
    assert!(
        view.text()
            .contains("Written by the worker of web/filter, not by")
    );
}

#[test]
fn a_question_ends_when_somebody_else_has_answered() {
    let mut view = View::at_question((140, 40));
    view.say("y", None);
    view.question()["card"]["answers"] = json!([{"answer": "no", "at": NOW, "taken_at": NOW}]);
    let text = view.text();
    assert!(text.contains("There is an answer already."), "{text}");
    assert_eq!(view.say("\r", None), []);
}

#[test]
fn nothing_is_answered_while_the_terminal_shows_nothing() {
    for begun in ["", "y", "atext"] {
        let mut view = View::at_question((140, 40));
        view.say(begun, None);
        view.size = (30, 40);
        view.draw();
        assert_eq!(view.say("\r", None), [], "{begun:?}");
        view.say("\x1b", None);
        assert!(matches!(view.reader.mode, Mode::Look));
        view.size = (140, 40);
        view.draw();
        view.say(begun, None);
        // With room for one of the two, what is asked about is in view.
        view.size = (50, 14);
        let text = view.text();
        if !begun.is_empty() {
            assert!(text.contains("The last version is three"), "{text}");
            assert_eq!(view.say("\r", None).len(), 1, "{begun:?}");
        }
    }
}

#[test]
fn an_answer_beside_its_own_goal_can_be_chosen() {
    let mut view = View::new((140, 40));
    view.draw();
    // The goal is on an errand, whose worker is at a dialog. So its card is not with it.
    let mut left = view.entries(0)[0].clone();
    left["moved_on"] = false.into();
    left["rank"] = 3.into();
    view.entries(0).push(left);
    view.draw();
    let mut places = Vec::new();
    for _ in 0..4 {
        view.say("j", None);
        places.push(view.reader.at);
    }
    assert_eq!(places, [1, 2, 3, 4]);
}

#[test]
fn a_text_that_was_taken_back_can_be_written_better() {
    let mut view = View::at_question((140, 40));
    view.question()["keys"]["back"] = true.into();
    view.question()["answered"] =
        json!({"state": "waiting", "given": {"answer": "text", "text": "long", "at": NOW}});
    assert_eq!(view.say("u", None).len(), 1);
    view.say("a", None);
    assert!(matches!(&view.reader.mode, Mode::Write(_, field) if field.text() == "long"));
}

/// Give the work of the first goal at a gate another commit.
fn new_commit(view: &mut View) {
    view.entries(0)[0]["commit"] = "b".repeat(40).into();
}

#[test]
fn a_hidden_scope_warning_prevents_approval_until_the_terminal_is_larger() {
    let mut view = View::new((140, 40));
    let entry = &mut view.objects[0]["entries"][0];
    entry["issue_scope"] =
        json!({"command":"pefleet approve search --whole-issue","url":"https://example.org/1"});
    entry["verdict"]["next"] = json!("finish-the-local-landing");
    entry["card"] = Value::Null;
    view.text();
    view.press(Key::Char('y'));
    view.size = (40, 8);
    let small = view.text();
    assert!(small.contains("Enlarge the terminal"), "{small}");
    assert!(matches!(view.act(Key::Enter), Act::Nothing));
    view.size = (140, 40);
    assert!(view.text().contains("Target stays Building"));
    assert_eq!(view.say("\r", None), [own("search", "Yes")]);
}

#[test]
fn at_a_gate_yes_names_the_commit_and_what_comes_next() {
    let mut view = View::new((140, 40));
    assert!(view.text().contains("for 2h00 \u{b7} 3f2a9c1 \u{b7} by"));
    let text = view.press(Key::Char('y'));
    assert!(
        text.contains("Approve web/search at 3f2a9c1? Next: land."),
        "{text}"
    );
    assert_eq!(view.say("\r", None), [own("search", "Yes")]);
    view.say("G", None);
    assert_eq!(view.chosen(), "web/help-typo");
    let text = view.press(Key::Char('y'));
    let question =
        "Nobody has looked at web/help-typo for you. Approve it at 77aa001? Then it is done.";
    assert!(text.contains(question), "{text}");
    assert_eq!(view.say("\r", None), [own("help-typo", "Yes")]);
}

#[test]
fn at_a_gate_no_needs_a_text_which_is_not_the_one_for_the_agent() {
    let mut view = View::new((140, 40));
    view.draw();
    view.say("afor the agent\x1b", None);
    let text = view.press(Key::Char('n'));
    assert!(
        text.contains("Send web/search back to impl. What has to change?")
            && !text.contains("for the agent"),
        "{text}"
    );
    view.say("all\x1b", None);
    // A new commit does not matter here, but another stop does.
    new_commit(&mut view);
    let sent = own("search", "Reject(\"all\")");
    assert_eq!(
        view.say("n\r", Some("Not now.")),
        std::slice::from_ref(&sent)
    );
    assert!(view.text().contains("Not now."));
    assert_eq!(view.say("\r", None), [sent]);
    assert_eq!(
        view.say("ga\r", None),
        [own("search", "Text(\"for the agent\")")]
    );

    view.say("gnsomething", None);
    view.entries(0)[0]["needs_person"]["since"] = (NOW - 5).into();
    assert_eq!(view.say("\r", None), []);
    assert!(view.text().contains("so nothing was sent"));
    view.say("\x1bn", None);
    assert!(matches!(&view.reader.mode, Mode::Write(_, field) if field.text().is_empty()));
}

#[test]
fn at_a_gate_for_questions_a_text_is_the_answer_and_yes_takes_the_recommendations() {
    let mut view = View::new((140, 40));
    view.entries(0)[0]["verdict"]["asks"] = true.into();
    view.draw();
    let text = view.press(Key::Char('y'));
    let question = "Take all recommendations for web/search at 3f2a9c1? Next: land.";
    assert!(text.contains(question), "{text}");
    assert_eq!(view.say("\r", None), [own("search", "Yes")]);
    // Both keys are for the same text, and both send it to the worker.
    view.say("ga1: the old one\x1b", None);
    let text = view.press(Key::Char('n'));
    for what in ["Your answer for the worker of web/search", "1: the old one"] {
        assert!(text.contains(what), "no {what:?} in\n{text}");
    }
    let sent = own("search", "Reject(\"1: the old one\")");
    let refused = view.say("\r", Some("Not now."));
    assert_eq!(refused, std::slice::from_ref(&sent));
    assert_eq!(view.say("\x1ba\r", None), [sent]);
    view.say("g", None);

    // What was taken back is there again, for whichever key.
    let entry = &mut view.entries(0)[0];
    entry["keys"] = json!({"yes": false, "no": false, "options": [], "text": false, "back": true});
    entry["answered"] =
        json!({"state": "to_apply", "given": {"answer": "text", "text": "2: both", "at": NOW - 8}});
    assert!(view.text().contains("2: both"));
    view.say("u", None);
    let entry = &mut view.entries(0)[0];
    entry["keys"] = json!({"yes": true, "no": true, "options": [], "text": true, "back": false});
    entry["answered"] = Value::Null;
    view.say("a", None);
    assert!(
        matches!(&view.reader.mode, Mode::Write(held, field) if held.writes == Writes::Reject && field.text() == "2: both")
    );
}

#[test]
fn work_that_changes_while_somebody_reads_gets_no_yes_until_they_look_again() {
    let mut view = View::new((140, 40));
    view.draw();
    view.say("y", None);
    new_commit(&mut view);
    assert!(view.text().contains("Nothing was approved."));
    assert_eq!(view.say("\ry\r", None), []);
    let text = view.text();
    assert!(
        text.contains("! The work has changed while you were reading")
            && !text.contains("y yes")
            && text.contains("n no"),
        "{text}"
    );
    // While git is silent, nobody knows. After that, it is still the other commit.
    let commit = view.entries(0)[0]["commit"].take();
    view.draw();
    view.entries(0)[0]["commit"] = commit;
    assert_eq!(view.say("y\r", None), []);
    assert_eq!(view.say("jky\r", None), [own("search", "Yes")]);
    // A design is on no branch.
    view.entries(0)[0]["files"] = "other".into();
    view.draw();
    assert_eq!(view.say("y\r", None), []);
    // Also if there is nothing else in the list
    view.entries(0).truncate(1);
    view.entries(1).clear();
    view.entries(2).clear();
    view.draw();
    assert_eq!(view.say("ky\r", None), [own("search", "Yes")]);
}

#[test]
fn a_question_about_a_gate_ends_at_the_next_one() {
    let mut view = View::new((140, 40));
    view.say("Gy", None);
    assert!(matches!(view.reader.mode, Mode::Ask(..)));
    view.entries(0)[1]["needs_person"]["since"] = (NOW - 5).into();
    let text = view.text();
    assert!(text.contains("It is not at this gate any more."), "{text}");
    assert_eq!(view.say("\r", None), []);
}

#[test]
fn a_gate_says_what_became_of_the_answer_and_why_there_is_no_yes() {
    let mut view = View::new((140, 40));
    let given = json!({"answer": "no", "option": null, "text": "Faster", "at": NOW - 8, "via": ""});
    let before = view.entries(0)[0].clone();
    let entry = &mut view.entries(0)[0];
    entry["keys"] = json!({"yes": false, "no": false, "options": [], "text": true, "back": true});
    entry["answered"] = json!({"state": "to_apply", "given": given, "start": null});
    let text = view.text();
    for what in [
        "no: Faster",
        "8s ago. The next round applies it.",
        "Answered in another inbox. Not here.",
        "u take back",
    ] {
        assert!(text.contains(what), "no {what:?} in\n{text}");
    }
    assert_eq!(view.say("y\rn\r", None), []);
    assert!(matches!(view.reader.mode, Mode::Look));
    assert_eq!(view.say("u", None), [own("search", "Back")]);
    view.say("n", None);
    view.entries(0)[0]["answered"]["start"] = "pefleet start".into();
    let text = view.text();
    assert!(
        text.contains("! No daemon is running, so nobody applies this: pefleet start"),
        "{text}"
    );

    view.entries(0)[0] = before;
    let entry = &mut view.entries(0)[0];
    entry["refused"] = json!({"given": given, "why": "the work has changed since"});
    entry["keys"]["yes"] = false.into();
    entry["verdict"]["not_yes"] = "git has not answered.".into();
    let text = view.press(Key::Char('y'));
    for what in [
        "THIS ANSWER DID NOT COUNT",
        "! 8s ago: the work has changed since",
        "git has not answered.",
    ] {
        assert!(text.contains(what), "no {what:?} in\n{text}");
    }
    // What was taken back is there again.
    view.say("n", None);
    assert!(matches!(&view.reader.mode, Mode::Write(_, field) if field.text() == "Faster"));
}

#[test]
fn a_question_ends_when_another_step_comes_next() {
    let mut view = View::new((140, 40));
    view.draw();
    view.say("y", None);
    view.entries(0)[0]["verdict"]["next"] = "publish".into();
    assert!(view.text().contains("Another step comes next by now."));
    assert_eq!(view.say("\r", None), []);
}

#[test]
fn work_that_changes_while_its_goal_is_out_of_the_list_is_noticed() {
    let mut view = View::new((140, 40));
    view.entries(0).truncate(1);
    view.entries(1).clear();
    view.entries(2).clear();
    view.draw();
    // An errand makes another commit.
    let entry = view.entries(0).remove(0);
    view.draw();
    view.entries(0).push(entry);
    new_commit(&mut view);
    assert!(view.text().contains("changed while you were reading"));
    assert_eq!(view.say("y\r", None), []);
}

/// The question is for a program and ends with a goal, and yes stands for the second option.
fn for_a_program(size: (usize, usize)) -> View {
    let mut view = View::at_question(size);
    let options = json!(["Leave it", "Delete it"]);
    let card = &mut view.question()["card"];
    card["options"] = options.clone();
    card["to"] = "team/thread".into();
    card["with"] = "search".into();
    view.question()["keys"] = json!({"yes": false, "no": false, "text": true, "back": false,
        "options": options, "yes_is": 2});
    view
}

#[test]
fn yes_can_stand_for_an_option() {
    let mut view = for_a_program((140, 40));
    let text = view.text();
    for what in [
        "y as 2   1-2 pick   a write",
        "release-0-12 \u{b7} search \u{b7} open for",
        "team/thread acts on your answer. No agent reads it before.",
    ] {
        assert!(text.contains(what), "no {what:?} in\n{text}");
    }
    assert!(!text.contains("in the chat of"), "{text}");
    let text = view.press(Key::Char('y'));
    assert!(text.contains("Answer 2, \"Delete it\", to"), "{text}");
    let sent = view.say("\r", None);
    assert_eq!(sent, [own("release-0-12", "Option(2)")]);
    view.say("k", None);
    let text = view.press(Key::Char('a'));
    assert!(text.contains("To team/thread, about"), "{text}");
    view.say("\x1b", None);
    // Without it, or with one that is not there, y is no key.
    for number in [json!(null), json!(0), json!(3)] {
        view.question()["keys"]["yes_is"] = number;
        assert!(!view.text().contains("y as"));
        assert_eq!(view.say("y\r", None), []);
    }
}

#[test]
fn while_a_program_has_not_read_an_answer_it_says_what_to_expect() {
    let mut view = for_a_program((140, 40));
    let mut text = |waits: i64, reader: Value, with: Value| {
        let entry = view.question();
        entry["card"]["with"] = with;
        entry["keys"] = json!({"back": true});
        entry["reader"] = reader;
        let given =
            json!({"answer": "option", "option": 2, "text": "Delete it", "at": NOW - waits});
        entry["answered"] = json!({"state": "waiting", "given": given});
        // Without the line ends and the list beside it
        let text = view.text();
        let lines = text
            .lines()
            .map(|line| line.rsplit('\u{2502}').next().unwrap().trim());
        lines.collect::<Vec<_>>().join(" ")
    };
    let known = json!({"every": 300, "start": null});
    let back = "u takes it back until then.";
    for (waits, reader, with, expected) in [
        (
            899,
            known.clone(),
            json!("search"),
            format!("team/thread reads this within about 5m. {back}"),
        ),
        (
            899,
            json!({"every": null, "start": null}),
            json!("search"),
            format!("team/thread reads this itself. {back}"),
        ),
        // Of a queue that is not known here
        (
            0,
            Value::Null,
            json!("search"),
            format!("team/thread reads this itself. {back}"),
        ),
        (
            900,
            known.clone(),
            json!("search"),
            "Nobody has read this for 15m. Does search have its worker?".into(),
        ),
        (
            900,
            known,
            Value::Null,
            "Nobody has read this for 15m. Does team/thread still run?".into(),
        ),
        // It looks once in an hour.
        (
            900,
            json!({"every": 3600, "start": null}),
            json!("search"),
            format!("within about 1h00. {back}"),
        ),
        (
            0,
            json!({"every": 300, "start": "pefleet start"}),
            json!("search"),
            "! Nobody reads this: no daemon is running. Start it with: pefleet start".into(),
        ),
    ] {
        let shown = text(waits, reader, with);
        assert!(shown.contains(&expected), "no {expected:?} in\n{shown}");
    }
    // No daemon helps when the goal has left the queue.
    view.question()["with_is_gone"] = true.into();
    let shown = view.text();
    assert!(shown.contains("may never read it"), "{shown}");
    assert!(!shown.contains("pefleet start"), "{shown}");
}

/// What a review of the first goal looks like in the object
fn review(state: &str, more: &Value) -> Value {
    let mut one = json!({"tool": "crit", "terminal": false, "part": null, "commit": "3f2a9c1", "state": state,
        "has_moved": false, "address": null, "trouble": null, "errors": "/q/err", "since": NOW - 5, "why": "",
        "how_much": null});
    let more = more.as_object().unwrap().clone();
    one.as_object_mut().unwrap().extend(more);
    one
}

fn at_review(reviews: &[Value]) -> View {
    let mut view = View::new((140, 40));
    let waits = reviews.iter().any(|one| one["state"] == "comments");
    view.entries(0)[0]["review"] = json!({"offers": true, "tool": "crit", "command": "pefleet review search",
        "waits": waits.then_some("2 lines from your review in crit"), "list": reviews});
    view.draw();
    view
}

#[test]
fn without_a_review_tool_there_is_no_word_about_it() {
    let mut view = View::new((140, 40));
    let text = view.text();
    assert!(
        !text.contains("REVIEW") && !text.contains("r review"),
        "{text}"
    );
    assert!(matches!(view.act(Key::Char('r')), Act::Nothing));
}

#[test]
fn what_became_of_a_review_is_above_the_card() {
    let says = |state: &str, more: Value, expected: &[&str]| {
        let text = at_review(&[review(state, &more)]).text();
        let text: Vec<&str> = text.split_whitespace().collect();
        let text = text.join(" ");
        for part in expected {
            assert!(text.contains(part), "no {part:?} in {text}");
        }
        text
    };
    let text = at_review(&[]).text();
    assert!(
        text.contains("r review") && !text.contains("REVIEW"),
        "{text}"
    );
    says("open", json!({}), &["crit is starting."]);
    let silent = [
        "! crit runs for",
        "has given no address. What it says: /q/err",
    ];
    says("open", json!({"since": NOW - 60}), &silent);
    let address = json!({"address": "http://localhost:1", "since": NOW - 720});
    let text = says(
        "open",
        address,
        &["REVIEW", "http://localhost:1", "is open in crit for 12m"],
    );
    assert!(
        text.find("REVIEW").unwrap() < text.find("WHY NOW / EVIDENCE").unwrap(),
        "{text}"
    );
    let older = json!({"address": "http://localhost:1", "commit": "1a2b3c4", "has_moved": true});
    let words = [
        "http://localhost:1",
        "! Review out of date.",
        "It is about 1a2b3c4, and the work is at 3f2a9c1.",
    ];
    says("open", older, &words);
    says(
        "open",
        json!({"has_moved":null}),
        &["current branch tip is unknown"],
    );
    says(
        "nothing",
        json!({}),
        &["of 3f2a9c1 in crit, without a comment. Approve it? y"],
    );
    let text = says(
        "nothing",
        json!({"has_moved": true, "commit": "1a2b3c4"}),
        &["r opens it anew."],
    );
    assert!(!text.contains("Approve it? y"), "{text}");
    let why = json!({"why": "crit was stopped."});
    says(
        "broken",
        why,
        &["! The review in crit has ended without a result: crit was stopped. r opens it again."],
    );
    let wait =
        json!({"how_much": "2 lines from your review in crit", "why": "No daemon is running."});
    let words = [
        "2 lines from your review in crit (3f2a9c1) wait for you.",
        "No daemon is running. n sends them to the worker.",
    ];
    says("comments", wait, &words);
}

#[test]
fn comments_that_wait_go_along_with_a_no_and_a_yes_says_that_they_get_lost() {
    let mut view = at_review(&[review(
        "comments",
        &json!({"how_much": "2 lines from your review in crit"}),
    )]);
    let text = view.press(Key::Char('n'));
    let question =
        "Send web/search back to impl with 2 lines from your review in crit. Anything to add?";
    assert!(text.contains(question), "{text}");
    view.say("\x1b", None);
    let text = view.press(Key::Char('y'));
    assert!(
        text.contains("Nobody gets the 2 lines from your review in crit."),
        "{text}"
    );
}

#[test]
fn a_yes_opens_the_review_that_a_gate_needs_or_says_what_is_missing() {
    let at_gate = |first: Value, offers: bool| {
        let mut view = at_review(&[]);
        let entry = &mut view.entries(0)[0];
        entry["keys"]["yes"] = false.into();
        entry["review"]["offers"] = offers.into();
        entry["verdict"]["review_first"] = first;
        entry["verdict"]["not_yes"] = "search needs a finished review: so it is.".into();
        view.draw();
        view
    };
    let mut view = at_gate(true.into(), true);
    let text = view.text();
    assert!(
        text.contains("REVIEW") && text.contains("y opens it."),
        "{text}"
    );
    assert!(!text.contains("y yes"), "{text}");
    assert!(matches!(view.act(Key::Char('y')), Act::Review(order) if !order.is_chosen));
    view.entries(0)[0]["comparison"] = json!({"number":1});
    assert!(view.text().contains("y compares"));
    assert!(
        matches!(view.act(Key::Char('y')),Act::Review(order) if order.compare==Some(Value::Null))
    );
    assert!(matches!(view.act(Key::Char('r')),Act::Review(order) if order.compare.is_none()));

    for (first, offers) in [(false, true), (true, false)] {
        let mut view = at_gate(first.into(), offers);
        let text = view.text();
        assert!(
            text.contains("needs a finished review: so it is."),
            "{text}"
        );
        assert!(matches!(view.act(Key::Char('y')), Act::Nothing));
        assert!(matches!(view.reader.mode, Mode::Look));
    }
}

#[test]
fn a_part_is_chosen_and_an_older_review_ends_only_after_a_question() {
    let open = |view: &mut View, order: Order, comes: fn() -> Opened| {
        let mut asked = None;
        let objects: Vec<&Value> = view.objects.iter().collect();
        let names = queue_names(&objects);
        let entries = view.reader.divide(entries(&objects, &names));
        view.reader
            .review(&entries.shown, order, &mut |entry, order| {
                asked = Some((entry["name"].as_str().unwrap().to_string(), order.clone()));
                Ok(comes())
            });
        asked.unwrap()
    };
    let parts = || Opened::Parts(vec!["schema".into(), "api".into()], None);
    let older = || Opened::Older("End it?".into());
    let mut view = at_review(&[]);
    let Act::Review(order) = view.act(Key::Char('r')) else {
        panic!()
    };
    let (name, _) = open(&mut view, order, parts);
    assert_eq!(name, "search");
    let text = view.text();
    assert!(
        text.contains("Review which? 1 schema  2 api  0 the whole"),
        "{text}"
    );
    assert!(matches!(view.act(Key::Char('3')), Act::Nothing));
    assert!(view.text().contains("Nothing was opened."));

    open(&mut view, Order::default(), parts);
    let Act::Review(order) = view.act(Key::Char('2')) else {
        panic!()
    };
    assert_eq!(
        (order.part.as_deref(), order.is_chosen, order.again),
        (Some("api"), true, false)
    );
    open(&mut view, order.clone(), older);
    assert!(view.text().contains("End it?"));
    assert!(matches!(view.act(Key::Char('y')), Act::Nothing));
    open(&mut view, order, older);
    let Act::Review(order) = view.act(Key::Enter) else {
        panic!()
    };
    assert_eq!((order.part.as_deref(), order.again), (Some("api"), true));

    // The goal goes on while the question is there.
    open(&mut view, order, older);
    view.entries(0)[0]["needs_person"]["since"] = (NOW - 5).into();
    assert!(view.text().contains("Nothing was opened."));
    assert!(matches!(view.reader.mode, Mode::Look));
}

#[test]
fn what_a_review_has_sent_back_is_the_own_answer_of_the_person() {
    let mut view = at_review(&[]);
    let given = json!({"answer": "no", "option": null, "text": "", "at": NOW, "via": "",
        "review": "12 lines from your review in crit", "tool": "crit"});
    view.entries(0)[0]["answered"] = json!({"state": "to_apply", "given": given, "start": null});
    let text = view.text();
    assert!(
        text.contains("with 12 lines from your review in crit"),
        "{text}"
    );
    assert!(!text.contains("another inbox"), "{text}");
}

#[test]
fn a_question_for_the_worker_is_a_text_of_its_own() {
    let mut view = View::new((140, 40));
    view.entries(0)[0]["keys"]["ask"] = true.into();
    assert!(view.text().contains("? ask"), "{}", view.text());
    view.say("nall\x1b", None);
    let text = view.press(Key::Char('?'));
    let title = "Ask the worker of web/search. It changes nothing";
    assert!(text.contains(title) && !text.contains("all_"), "{text}");
    assert!(matches!(&view.reader.mode, Mode::Write(_, field) if field.text().is_empty()));
    // In the text it is a character like any other, and other work does not matter.
    view.say("why?\x1b", None);
    new_commit(&mut view);
    let sent = own("search", "Ask(\"why?\")");
    let refused = view.say("?\r", Some("Not now."));
    assert_eq!(refused, std::slice::from_ref(&sent));
    assert_eq!(view.say("\r", None), [sent]);
    assert!(
        view.text()
            .contains("Its worker gets this as soon as it can.")
    );

    // Until a round has it, it can be taken back, and the person still has to decide.
    let entry = &mut view.entries(0)[0];
    entry["keys"]["ask"] = false.into();
    entry["keys"]["back"] = true.into();
    entry["answered"] =
        json!({"state": "to_apply", "given": {"answer": "ask", "text": "why?", "at": NOW - 8}});
    let text = view.text();
    for what in ["YOUR QUESTION FOR ITS WORKER", "asked\u{2026}"] {
        assert!(text.contains(what), "no {what:?} in\n{text}");
    }
    assert_eq!(view.say("u", None), [own("search", "Back")]);
    let entry = &mut view.entries(0)[0];
    entry["keys"]["ask"] = true.into();
    entry["keys"]["back"] = false.into();
    entry["answered"] = Value::Null;
    view.say("?", None);
    assert!(
        matches!(&view.reader.mode, Mode::Write(held, field) if held.writes == Writes::Ask && field.text() == "why?")
    );
    // It is about this stop.
    view.entries(0)[0]["needs_person"]["since"] = (NOW - 5).into();
    assert_eq!(view.say("\r", None), []);
    assert!(view.text().contains("so nothing was sent"));

    let entry = &mut view.entries(0)[0];
    entry["keys"]["ask"] = false.into();
    entry["verdict"]["not_ask"] = "Its worker has another question.".into();
    let text = {
        view.say("\x1b", None);
        view.press(Key::Char('?'))
    };
    assert!(text.contains("Its worker has another question."), "{text}");
}

#[test]
fn what_the_worker_has_answered_stands_below_the_card() {
    let said = |n: i64, errand: &str| {
        json!({"errand": errand, "question": format!("Question {n}?"), "asked_at": NOW - 900,
            "answer": format!("Answer {n}.\n\nMore."), "answered_at": NOW - 600 / n, "commit": null, "by": null})
    };
    let question = |state: &str| json!({"state": state, "text": "And now?", "since": NOW - 300, "why": "git broke", "errand": "c"});
    let mut objects = objects();
    for (state, shown, kind) in [
        (
            "asked",
            "5m ago. Its worker gets it as soon as",
            "asked\u{2026}",
        ),
        (
            "starting",
            "A new worker is starting to answer",
            "asked\u{2026}",
        ),
        (
            "answering",
            "Its worker has been answering it for 5m.",
            "asked\u{2026}",
        ),
        ("failed", "! No answer: git broke", "gate"),
    ] {
        let entry = &mut objects[0]["entries"][0];
        // The last one is of the errand that has not ended.
        entry["talk"] = json!([said(1, "a"), said(2, "b"), said(3, "c")]);
        entry["question"] = question(state);
        let text = in_words(&objects.iter().collect::<Vec<_>>(), NOW);
        let place = |what: &str| {
            text.find(what)
                .unwrap_or_else(|| panic!("no {what:?} in\n{text}"))
        };
        let order = [
            "NOT SURE",
            "YOU ASKED",
            "And now?",
            shown,
            "Question 2?",
            "Its worker said 5m ago:",
            "Answer 2.",
            "Question 1?",
            "Its worker said 10m ago:",
        ];
        assert!(order.map(place).is_sorted(), "{text}");
        assert!(!text.contains("Answer 3."), "{text}");
        let mut view = View::new((140, 40));
        view.objects = objects.clone();
        let text = view.text();
        let line = text.lines().find(|line| line.contains("web/search"));
        assert!(line.is_some_and(|line| line.contains(kind)), "{text}");
    }
}

/// Three goals at a gate and nothing else, the oldest first
fn three_gates() -> View {
    let mut view = of_ranks((140, 40), &[(2, 3)]);
    for (at, name) in ["one", "two", "three"].into_iter().enumerate() {
        let entry = &mut view.entries(0)[at];
        entry["name"] = name.into();
        entry["goal"] = name.into();
        entry["since"] = (NOW - 100 + at as i64).into();
    }
    view.draw();
    view
}

/// The next look at the queue, which has this answer now. The harness gives the same one to each.
fn now_in_view(view: &mut View, at: usize) {
    let entry = &mut view.entries(0)[at];
    entry["rank"] = 3.into();
    entry["since"] = (NOW + at as i64).into();
    entry["keys"] = json!({"yes": false, "no": false, "options": [], "text": false, "back": true});
    entry["answered"] =
        json!({"state": "to_apply", "given": {"answer": "yes", "at": 5, "via": "here"}});
    view.draw();
}

#[test]
fn after_an_answer_the_next_one_that_waits_is_chosen() {
    let yes = |name: &str| own(name, "Yes");
    // Also before the queues were looked at again
    for is_in_view in [false, true] {
        let mut view = three_gates();
        for (at, name) in ["one", "two", "three"].into_iter().enumerate() {
            assert_eq!(view.say("y\r", None), [yes(name)], "{is_in_view}");
            if is_in_view {
                now_in_view(&mut view, at);
            }
        }
        // Nothing waits any more, so it stays.
        assert_eq!(view.chosen(), "three");
        let text = view.text();
        assert!(text.contains("Approved with the next round."), "{text}");
    }
    // After the last one comes the one above it, which is not what was answered a moment ago.
    let mut view = three_gates();
    assert_eq!(view.say("jy\rnall\r", None).len(), 2);
    assert_eq!(view.chosen(), "one");
    // A refusal moves nothing, and neither does a question for the worker.
    view.say("y\r", Some("Not now."));
    assert_eq!(view.chosen(), "one");
    view.entries(0)[0]["keys"]["ask"] = true.into();
    assert_eq!(view.say("?why\r", None).len(), 1);
    assert_eq!(view.chosen(), "one");
}

#[test]
fn the_last_answer_can_be_taken_back_from_another_entry() {
    let back = |name: &str| [own(name, "Back")];
    let mut view = three_gates();
    view.say("y\r", None);
    let text = view.text();
    assert!(text.contains("Answered one. u takes it back."), "{text}");
    // What is in view is from before the answer, and must not be sent.
    assert!(!text.contains("u take back"), "{text}");
    assert_eq!(view.say("u", None), []);
    assert!(view.text().contains("not in view yet"));
    now_in_view(&mut view, 0);
    assert_eq!(view.chosen(), "two");
    assert!(view.text().contains("u take back"));
    let before = view.entries(0)[0].clone();
    // Other keys change nothing about that, and the person sees what they have taken back.
    assert_eq!(view.say("jn\x1bu", None), back("one"));
    assert_eq!(view.chosen(), "one");
    assert!(view.text().contains("Took back the answer to one."));
    // Only once
    view.entries(0)[0] = three_gates().entries(0)[0].clone();
    view.draw();
    assert_eq!(view.say("Gu", None), []);

    // Right after an answer, it is that one, also if the next entry has something to take back too.
    let mut view = three_gates();
    view.say("y\r", None);
    now_in_view(&mut view, 0);
    view.entries(0)[1]["keys"]["back"] = true.into();
    assert_eq!(view.say("u", None), back("one"));
    view.entries(0)[0] = three_gates().entries(0)[0].clone();
    view.say("y\r", None);
    now_in_view(&mut view, 0);
    // After another key, it is the chosen one.
    assert_eq!(view.say("jku", None), back("two"));

    // Somebody has read it, or has given another answer.
    let mut view = three_gates();
    view.say("y\r", None);
    now_in_view(&mut view, 0);
    view.entries(0)[0]["keys"]["back"] = false.into();
    assert_eq!(view.say("u", None), []);
    assert!(
        view.text()
            .contains("The answer to one cannot be taken back any more.")
    );
    view.entries(0)[0] = before;
    view.entries(0)[0]["answered"]["given"]["at"] = 6.into();
    assert_eq!(view.say("u", None), []);
    assert!(view.text().contains("one has another answer now."));
    // There, it is as for every other answer.
    assert_eq!(view.say("Gu", None), back("one"));

    // Whoever goes to an older answer means that one, and not the last, also if it is too late for it.
    let mut view = three_gates();
    view.say("y\r", None);
    now_in_view(&mut view, 0);
    view.say("y\r", None);
    now_in_view(&mut view, 1);
    view.entries(0)[0]["keys"]["back"] = false.into();
    view.say("G", None);
    assert_eq!(view.chosen(), "one");
    assert_eq!(view.say("u", None), []);
    assert!(
        view.text()
            .contains("The answer to one cannot be taken back any more.")
    );
    assert_eq!(view.say("gu", None), back("two"));
}

#[test]
fn an_answer_that_never_comes_into_view_does_not_hide_its_goal_for_ever() {
    let mut view = three_gates();
    // A round can take a question before the next look, and then the goal is as before.
    view.entries(0)[0]["keys"]["ask"] = true.into();
    view.say("?why\r", None);
    view.reader.sent[0].1 -= std::time::Duration::from_secs(6);
    assert_eq!(view.say("jy\ry\r", None).len(), 2);
    assert_eq!(view.chosen(), "one");
}

#[test]
fn the_only_answer_for_a_worker_says_until_when_it_can_be_taken_back() {
    let mut view = three_gates();
    view.entries(0).truncate(1);
    view.entries(0)[0]["verdict"]["asks"] = true.into();
    view.say("n1: the old one\r", None);
    assert!(
        view.text()
            .contains("Its worker gets this with the next round.")
    );
}

#[test]
fn inbox_here_keeps_the_scope_on_a_narrow_screen() {
    for sandbox in [false, true] {
        let look = Look {
            sandbox,
            here: true,
            size: (40, 10),
            now: NOW,
            clock: "23:41",
            signs: Signs::default(),
        };
        let text = draw(&[], &look, &mut Reader::default()).text();
        let first = text.lines().next().unwrap();
        assert!(
            first.contains("inbox --here") && first.contains("23:41"),
            "{text}"
        );
        assert_eq!(first.contains("SANDBOX"), sandbox);
    }
}

#[test]
fn a_followers_link_stays_with_its_next_move_without_a_card_reference() {
    let mut view = View::new((50, 60));
    let entry = &mut view.entries(0)[0];
    let url = "https://example.org/review";
    entry["next"] = json!({"text": "Changes requested", "url": url, "since": NOW});
    entry["card"]["about"] = "Tags are ignored.".into();
    entry["card"]["more"] = json!([]);
    entry["fit"] = "changed".into();
    view.draw();
    let narrow = view.press(Key::Enter);
    let printed = in_words(&[&view.objects[0]], NOW);
    for text in [narrow, printed] {
        let order = [
            "Let search include tags?",
            "The work has changed",
            "Changes requested",
            url,
            "WHY NOW / EVIDENCE",
            "Tags are ignored.",
            "CHOICES",
            "May this go onto main?",
            "RECOMMENDED",
            "NOT SURE",
            "pefleet approve search",
        ];
        let positions = order.map(|s| text.find(s).unwrap_or_else(|| panic!("no {s} in\n{text}")));
        assert!(positions.is_sorted(), "{text}");
        assert_eq!(text.matches(url).count(), 1);
    }
}
