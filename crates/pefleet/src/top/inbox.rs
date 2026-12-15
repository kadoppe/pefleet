//! `inbox`: everything that needs the person, on the whole screen, and all day. On one side is the list, and on the other
//! the whole text of the chosen entry, so that nobody has to press a key to read. It only looks and changes nothing.
//!
//! Each queue is an object with `entries`. What is in them comes from the caller, also what goes first.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use serde_json::Value;

use super::all::{in_queue, names};
use super::full::{AMBER, BG, DIM, GREEN, INK, MID, RED, ago};
use super::object::{diff, list, number, text as text_of, words};
use super::rows::{Place, Row, cut, flow, keys, piece};
use super::signs::Signs;
use super::{End, Eye, From, INPUT, OUTPUT, ShowDiff, Source};
use super::{real_time, small, too_small, until_the_next_second, why_gone};
use crate::screen::{Depth, Grid, Key, Screen, Style, columns, harmless};

/// From this width on, the text is beside the list, and not below it.
const WIDE: usize = 100;
/// Below this, there is only room for one of the two.
const BOTH: (usize, usize) = (60, 16);
/// The most columns of the list beside the text, and of the text. Longer lines are hard to read.
const LIST: usize = 46;
const TEXT: usize = 90;
/// After how many seconds without a look the view says how old a queue is
const OLD: i64 = 60;

/// Something that needs the person
struct Entry<'a> {
    /// What stays the same for as long as it is in the list
    key: String,
    /// With the name of its queue, if there are several
    name: String,
    /// What comes before the names of other goals of its queue
    queue: Option<&'a str>,
    value: &'a Value,
    rank: i64,
    since: Option<i64>,
}

impl Entry<'_> {
    /// Another stop of the same goal is news.
    fn news(&self) -> String {
        format!("{} {:?}", self.key, self.since)
    }

    fn why(&self) -> &str {
        match text_of(self.value, "goal") {
            "" => "card",
            _ => text_of(&self.value["needs_person"], "why"),
        }
    }

    /// One word for the list
    fn kind(&self) -> &str {
        match self.why() {
            "park" => "parked",
            why => why,
        }
    }

    fn other(&self, goal: &str) -> String {
        match self.queue {
            Some(queue) => in_queue(queue, goal),
            None => goal.into(),
        }
    }
}

/// Those of all queues, in the order in which the person should look at them. Among equal ones, the oldest is first.
fn entries<'a>(objects: &[&'a Value], names: &'a [String]) -> Vec<Entry<'a>> {
    let mut all = Vec::new();
    let mut names = names.iter();
    for object in objects {
        let is_queue = object["queue"].is_object();
        let queue = if is_queue { names.next() } else { None };
        let many = objects.iter().filter(|object| object["queue"].is_object());
        let queue = queue.filter(|_| many.count() > 1).map(String::as_str);
        for value in list(object, "entries") {
            let (name, goal) = (text_of(value, "name"), text_of(value, "goal"));
            let place = match is_queue {
                true => text_of(&object["queue"], "home"),
                false => text_of(value, "place"),
            };
            let shown = match queue {
                Some(queue) => in_queue(queue, name),
                // A goal of a queue that is not here
                None if !is_queue && !goal.is_empty() => {
                    in_queue(text_of(&value["card"], "from"), name)
                }
                None => name.into(),
            };
            all.push(Entry {
                key: format!("{place}\n{}\n{name}", goal.is_empty()),
                name: shown,
                queue,
                value,
                rank: number(value, "rank").unwrap_or(2),
                since: number(value, "since"),
            });
        }
    }
    all.sort_by(|one, other| {
        (one.rank, one.since, &one.key).cmp(&(other.rank, other.since, &other.key))
    });
    all
}

/// The names of the queues, in the order of the objects. Other objects have none.
fn queue_names(objects: &[&Value]) -> Vec<String> {
    let queues = objects.iter().copied();
    let queues: Vec<&Value> = queues
        .filter(|object| object["queue"].is_object())
        .collect();
    names(&queues)
}

// --- What an entry says -----------------------------------------------------------

/// Rows of text, as they are collected for one entry
struct Pages {
    rows: Vec<Row>,
    width: usize,
}

impl Pages {
    fn put(&mut self, x: usize, text: &str, style: impl Into<Style>) {
        let style = style.into();
        for line in flow(text, self.width.saturating_sub(x)) {
            self.rows.push(vec![piece(x, line, style)]);
        }
    }

    /// What the person must not miss. Only the mark has a color, because yellow is hard to read on white.
    fn warn(&mut self, x: usize, text: &str) {
        let first = self.rows.len();
        self.put(x + 2, text, Style::bold(INK));
        if let Some(row) = self.rows.get_mut(first) {
            row.insert(0, piece(x, "!", Style::bold(AMBER)));
        }
    }

    fn part(&mut self, title: &str, text: &str, style: impl Into<Style>) {
        if text.trim().is_empty() {
            return;
        }
        self.heading(title);
        self.put(2, text, style);
    }

    fn heading(&mut self, title: &str) {
        self.rows.push(Vec::new());
        self.put(0, title, Style::bold(GREEN));
    }
}

/// All that there is to read about an entry. `now` is the time for how long it waits.
fn pages(entry: &Entry, width: usize, now: i64) -> Vec<Row> {
    let (value, card) = (entry.value, &entry.value["card"]);
    let mut pages = Pages {
        rows: Vec::new(),
        width,
    };
    let title = match card.is_object() {
        true => text_of(card, "title").trim().to_string(),
        false => match text_of(value, "first_line") {
            "" => text_of(value, "name").into(),
            line => format!("{}: {line}", text_of(value, "name")),
        },
    };
    pages.put(0, &title, Style::bold(INK));
    pages.put(0, &where_it_is(entry, now), MID);
    let is_goal = entry.why() != "card";
    if card.is_object() && is_goal {
        let doubt = match text_of(value, "fit") {
            "now" if value["unchecked"] == true => {
                "git has not answered, so nobody knows whether the work has changed since."
            }
            "now" => "",
            "changed" => "The work has changed since this was written.",
            _ => "Nobody can see here how this goal is now. It may have moved on.",
        };
        if !doubt.is_empty() {
            pages.rows.push(Vec::new());
            pages.warn(0, doubt);
        }
    }
    if card.is_object() {
        pages.part("ABOUT", text_of(card, "about"), INK);
        pages.part("DECIDE", text_of(card, "decide"), INK);
        pages.part("RECOMMENDED", text_of(card, "recommend"), INK);
        pages.part("NOT SURE", text_of(card, "unsure"), INK);
    } else {
        pages.part("DECIDE", what_to_do(entry), INK);
        if value["can_have_card"] == true {
            let nobody = "No card. Nobody has written what this is about or looked at it for you.";
            pages.heading("RECOMMENDED");
            pages.warn(2, nobody);
        }
    }
    let waiting = words(value, "holds_up").into_iter();
    let waiting: Vec<String> = waiting.map(|goal| entry.other(goal)).collect();
    pages.part("WAITING FOR THIS", &waiting.join(", "), INK);
    pages.part("WAITING FOR THIS", text_of(card, "blocks"), INK);
    pages.part("MORE", &words(card, "more").join("\n"), INK);
    if card.is_object() {
        pages.rows.push(Vec::new());
        let (from, name) = (text_of(card, "from"), text_of(value, "name"));
        pages.put(0, &format!("Answer in the chat of \"{from}\": {name}"), INK);
    } else {
        let mut how = words(value, "commands").join("\n");
        let look = text_of(value, "look");
        if !look.is_empty() {
            how += &format!("\nIts worker: {look}");
        }
        pages.part("HOW", how.trim(), INK);
    }
    pages.rows
}

/// For an entry without a card
fn what_to_do<'a>(entry: &'a Entry) -> &'a str {
    match (entry.why(), text_of(&entry.value["needs_person"], "text")) {
        ("dialog", _) => "Its worker asks something in its terminal. Answer it there.",
        ("gate", "") => "May this goal pass its gate?",
        (_, "") => "pefleet does not know more about it.",
        (_, text) => text,
    }
}

/// The line below the title
fn where_it_is(entry: &Entry, now: i64) -> String {
    let needs = &entry.value["needs_person"];
    let lasts = entry.since.map(|since| ago(now - since));
    let lasts = |word: &str| match &lasts {
        Some(lasts) => format!("{word} for {lasts}"),
        None => word.into(),
    };
    let how = match entry.why() {
        "card" => lasts("open"),
        "gate" => {
            let quick = match needs["quick_decision"] == true {
                true => ", a quick decision",
                false => "",
            };
            lasts(&format!("at {}", text_of(needs, "gate"))) + quick
        }
        "park" => lasts("parked"),
        "ready" => format!("{}, meets its conditions by now", lasts("parked")),
        "dialog" => lasts("at a dialog"),
        "watch" => "a watcher has found something".into(),
        _ => "a check does not end".into(),
    };
    let card = &entry.value["card"];
    let by = card.is_object().then(|| {
        let session = if card["by"].is_null() {
            ""
        } else {
            "the session "
        };
        format!(" · by {session}\"{}\"", text_of(card, "from"))
    });
    format!("{} · {how}{}", entry.name, by.unwrap_or_default())
}

/// What is wrong with the queues, as far as that keeps something away from the person
fn problems(objects: &[&Value], names: &[String], now: i64) -> Vec<(String, bool)> {
    let queues = objects.iter().filter(|object| object["queue"].is_object());
    let problems = queues.zip(names).filter_map(|(object, name)| {
        let age = now - number(object, "as_of").unwrap_or(now);
        match object["queue"]["problem"].as_str() {
            Some(why) => Some((format!("{name}: {why}"), true)),
            None if age > OLD => Some((format!("{name}: as it was {} ago", ago(age)), false)),
            None if object["no_daemon"] == true => {
                Some((format!("{name}: no daemon is running"), false))
            }
            None => None,
        }
    });
    let mut problems: Vec<_> = problems.collect();
    // There is not room for all of them, and behind these are goals that nobody sees.
    problems.sort_by_key(|(_, is_bad)| !is_bad);
    problems
}

fn how_many(entries: &[Entry], problems: &[(String, bool)]) -> String {
    let of_rank = |rank| entries.iter().filter(|entry| entry.rank == rank).count();
    match (entries.len(), of_rank(0), of_rank(1)) {
        (0, ..) if problems.iter().any(|(_, is_bad)| *is_bad) => "not all is known".into(),
        (0, ..) => "nothing needs you".into(),
        (1, 0, 0) => "1 needs you".into(),
        (1, 0, _) => "1 needs you, and goes first".into(),
        (1, ..) => "1 needs you, a quick decision".into(),
        (all, 0, 0) => format!("{all} need you"),
        (all, 0, first) => format!("{all} need you, {first} first"),
        (all, quick, 0) => format!("{all} need you, {quick} quick"),
        (all, quick, first) => format!("{all} need you, {quick} quick, {first} first"),
    }
}

// --- The view ---------------------------------------------------------------------

/// What the person has chosen, and what they have seen
#[derive(Default)]
struct Reader {
    /// A name and not a place, because the list moves
    chosen: Option<String>,
    at: usize,
    /// The first line of the text that is shown
    top: usize,
    /// How far down that can be, and how many lines one step is, as of the last picture
    last_top: usize,
    page: usize,
    /// Is the text open where only one of the two has room?
    open: bool,
    seen: Option<BTreeSet<String>>,
}

impl Reader {
    /// Take up what is there now. A new entry changes nothing of what the person is reading. Only if the chosen one is
    /// gone, the one in its place follows.
    fn settle(&mut self, entries: &[Entry]) {
        // What is there at the start is not new.
        let all = || entries.iter().map(Entry::news).collect();
        let seen = self.seen.get_or_insert_with(all);
        let here = |key: &String| entries.iter().position(|entry| entry.key == *key);
        match self.chosen.as_ref().and_then(here) {
            Some(at) => self.at = at,
            None => {
                self.at = self.at.min(entries.len().saturating_sub(1));
                self.chosen = entries.get(self.at).map(|entry| entry.key.clone());
                (self.top, self.open) = (0, false);
            }
        }
        seen.extend(entries.get(self.at).map(Entry::news));
    }

    fn is_new(&self, entry: &Entry) -> bool {
        let seen = self.seen.as_ref();
        seen.is_some_and(|seen| !seen.contains(&entry.news()))
    }

    fn press(&mut self, key: Key, entries: &[Entry]) {
        // The last picture can be of other entries, or of none if the terminal was too small.
        self.settle(entries);
        let to = match key {
            Key::Up => self.at.saturating_sub(1),
            Key::Down => (self.at + 1).min(entries.len().saturating_sub(1)),
            _ => self.at,
        };
        if to != self.at {
            self.chosen = Some(entries[to].key.clone());
            self.top = 0;
            self.settle(entries);
        }
        match key {
            Key::Char(' ') => self.top = (self.top + self.page).min(self.last_top),
            Key::Char('b') => self.top = self.top.saturating_sub(self.page),
            Key::Enter => self.open = !entries.is_empty(),
            Key::Escape => self.open = false,
            _ => {}
        }
    }
}

/// Everything that decides the picture
struct Look<'a> {
    size: (usize, usize),
    now: i64,
    /// `hh:mm`
    clock: &'a str,
    signs: Signs,
}

fn draw(objects: &[&Value], look: &Look, reader: &mut Reader) -> Grid {
    let (width, height) = look.size;
    let mut grid = if width < small::LEAST.0 || height < small::LEAST.1 {
        too_small(look.size)
    } else {
        let names = queue_names(objects);
        let entries = entries(objects, &names);
        reader.settle(&entries);
        picture(&entries, &problems(objects, &names, look.now), look, reader)
    };
    look.signs.replace(&mut grid);
    grid
}

fn picture(
    entries: &[Entry],
    problems: &[(String, bool)],
    look: &Look,
    reader: &mut Reader,
) -> Grid {
    let (width, height) = look.size;
    let mut grid = Grid::new(width, height, BG);
    let x = grid.put(1, 0, "pefleet inbox", Style::bold(GREEN)) + 3;
    let room = width - columns(look.clock) - 1;
    grid.put(room, 0, look.clock, Style::bold(INK));
    let count = cut(&how_many(entries, problems), room.saturating_sub(x + 1));
    grid.put(x, 0, &count, if entries.is_empty() { MID } else { INK });
    let mut y = 1;
    if !problems.is_empty() {
        let all: Vec<&str> = problems.iter().map(|(text, _)| text.as_str()).collect();
        let is_bad = problems.iter().any(|(_, is_bad)| *is_bad);
        let color = if is_bad { RED } else { AMBER };
        grid.put(1, 1, "!", Style::bold(color));
        grid.put(3, 1, &cut(&all.join("   "), width - 4), INK);
        y = 2;
    }
    let body = Place {
        x: 0,
        y,
        width,
        height: height - y - 1,
    };
    let both = width >= BOTH.0 && height >= BOTH.1;
    let (beside, text) = if !both {
        let text = reader.open.then_some(Place {
            x: 1,
            width: width - 2,
            ..body
        });
        (text.is_none().then_some(body), text)
    } else if width >= WIDE {
        let left = LIST.min(width * 2 / 5);
        for y in body.y..body.y + body.height {
            grid.set(left - 1, y, '│', DIM, None, false);
        }
        // A line of air, as above the text of a page
        let (y, height) = (body.y + 1, body.height - 1);
        let list = Place {
            y,
            width: left - 1,
            height,
            ..body
        };
        let x = left + 1;
        (
            Some(list),
            Some(Place {
                x,
                y,
                width: TEXT.min(width - x - 1),
                height,
            }),
        )
    } else {
        let rows = list_rows(entries, true).len().max(1);
        let lines = rows.min((body.height / 4).max(3));
        grid.put(0, body.y + lines, &"─".repeat(width), DIM);
        let list = Place {
            height: lines,
            ..body
        };
        let y = body.y + lines + 1;
        (
            Some(list),
            Some(Place {
                x: 1,
                y,
                width: TEXT.min(width - 2),
                height: body.y + body.height - y,
            }),
        )
    };
    if let Some(place) = beside {
        put_list(&mut grid, entries, place, look.now, reader);
    }
    let mut lines = None;
    if let Some(place) = text {
        lines = put_text(&mut grid, entries, place, look.now, reader);
        if entries.is_empty() {
            let text = match problems.iter().any(|(_, is_bad)| *is_bad) {
                true => "Not every queue can be read, so something may need you all the same.",
                false => "Nothing needs you.",
            };
            for (line, y) in flow(text, place.width).iter().zip(place.y..height - 1) {
                grid.put(place.x, y, line, MID);
            }
        }
    }
    let chosen = entries.get(reader.at);
    let is_list = !both && !reader.open;
    let is_alone = !both && reader.open;
    // With the text alone, there is hardly room for the keys, and this one works there too.
    let mut help = if is_alone {
        vec![]
    } else {
        vec![("↑↓", "choose")]
    };
    help.extend(is_list.then_some(("enter", "read")));
    help.extend(is_alone.then_some(("esc", "back")));
    help.extend(lines.is_some().then_some(("space", "more")));
    help.extend((reader.top > 0 && !is_list).then_some(("b", "up")));
    let has_diff = chosen.is_some_and(|entry| diff(entry.value).is_some());
    help.extend(has_diff.then_some(small::DIFF));
    help.push(("q", "quit"));
    keys(&mut grid, height - 1, &help);
    if let Some(lines) = lines.filter(|lines| columns(lines) + 55 < width) {
        grid.put(width - columns(&lines) - 1, height - 1, &lines, MID);
    }
    grid
}

/// A line of the list: a title, an entry by its place, or nothing
enum Line {
    Title(&'static str),
    Entry(usize),
    Blank,
}

fn list_rows(entries: &[Entry], with_titles: bool) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut rank = None;
    for (at, entry) in entries.iter().enumerate() {
        if with_titles && rank != Some(entry.rank) {
            if rank.is_some() {
                lines.push(Line::Blank);
            }
            lines.push(Line::Title(match entry.rank {
                0 => "QUICK DECISIONS",
                1 => "HOLDS UP OTHERS",
                _ => "THE OTHERS",
            }));
            rank = Some(entry.rank);
        }
        lines.push(Line::Entry(at));
    }
    lines
}

fn put_list(grid: &mut Grid, entries: &[Entry], place: Place, now: i64, reader: &Reader) {
    let mut lines = list_rows(entries, true);
    if lines.len() > place.height {
        lines = list_rows(entries, false);
    }
    // What does not fit is a number in the last line, and the chosen one is always there.
    let is_cut = lines.len() > place.height;
    let room = place.height - usize::from(is_cut);
    let first = reader.at.saturating_sub(room / 2);
    let first = if is_cut {
        first.min(lines.len() - room)
    } else {
        0
    };
    for (line, y) in lines.iter().skip(first).zip(place.y..place.y + room) {
        match line {
            Line::Blank => {}
            Line::Title(title) => drop(grid.put(place.x + 1, y, title, Style::bold(INK))),
            Line::Entry(at) => {
                put_entry(grid, &entries[*at], (place.x, y), place.width, now, reader)
            }
        }
    }
    if is_cut {
        let below = lines.len() - first - room;
        let text = match (first, below) {
            (0, below) => format!("{below} more below"),
            (above, 0) => format!("{above} more above"),
            (above, below) => format!("{above} more above, {below} below"),
        };
        grid.put(place.x + 1, place.y + room, &text, MID);
    }
}

/// The name, how many wait, what it is, and since when
fn put_entry(
    grid: &mut Grid,
    entry: &Entry,
    (x, y): (usize, usize),
    width: usize,
    now: i64,
    reader: &Reader,
) {
    let is_chosen = reader.chosen.as_ref() == Some(&entry.key);
    if is_chosen {
        grid.put(x, y, "▌", Style::bold(GREEN));
    }
    let end = x + width - 1;
    let age = entry.since.map_or("?".into(), |since| short(now - since));
    grid.put(end - columns(&age), y, &age, MID);
    let kind = end - 12;
    grid.put(kind, y, entry.kind(), if is_chosen { INK } else { MID });
    let waiting = match list(entry.value, "holds_up").len() {
        0 => String::new(),
        1 => "1 waits".into(),
        many => format!("{many} wait"),
    };
    let mut room = kind - 1;
    if !waiting.is_empty() {
        room -= columns(&waiting).max(7) + 1;
        grid.put(room + 1, y, &waiting, Style::bold(INK));
    }
    let mark = if reader.is_new(entry) { " new" } else { "" };
    let name = cut(&entry.name, room.saturating_sub(x + 1 + columns(mark)));
    let style = if is_chosen {
        Style::bold(INK)
    } else {
        INK.into()
    };
    let after = grid.put(x + 1, y, &name, style);
    grid.put(after, y, mark, Style::bold(GREEN));
}

/// A duration with one unit, because a list is read at a glance
fn short(secs: i64) -> String {
    match secs.max(0) {
        secs @ 0..60 => format!("{secs}s"),
        secs @ 60..3600 => format!("{}m", secs / 60),
        secs @ 3600..86400 => format!("{}h", secs / 3600),
        secs => format!("{}d", secs / 86400),
    }
}

/// Put the text of the chosen entry there. If it does not fit, this says which lines they are.
fn put_text(
    grid: &mut Grid,
    entries: &[Entry],
    place: Place,
    now: i64,
    reader: &mut Reader,
) -> Option<String> {
    let entry = entries.get(reader.at)?;
    let rows = pages(entry, place.width, now);
    reader.last_top = rows.len().saturating_sub(place.height);
    // Two lines stay, so that the eye finds where it was.
    reader.page = place.height.saturating_sub(2).max(1);
    // The text can be a shorter one by now, or have more room.
    reader.top = reader.top.min(reader.last_top);
    let shown = rows.iter().skip(reader.top);
    for (row, y) in shown.zip(place.y..place.y + place.height) {
        for piece in row {
            grid.put(place.x + piece.x, y, &piece.text, piece.style);
        }
    }
    let end = (reader.top + place.height).min(rows.len());
    (reader.last_top > 0).then(|| format!("lines {}-{end} of {}", reader.top + 1, rows.len()))
}

// --- Running ----------------------------------------------------------------------

/// Show the view until the person leaves. `local` is the time where the person is, as `YYYY-MM-DD hh:mm:ss`.
pub fn run(eyes: Vec<Eye>, local: fn(i64) -> String, show_diff: ShowDiff) -> Result<End, String> {
    let mut source = Source::open(From::Looks(eyes))?;
    let end = show(&mut source, local, show_diff)?;
    match source.broken {
        Some(why) if end == End::Left => Err(format!("inbox could not look any more: {why}")),
        _ => Ok(end),
    }
}

fn show(source: &mut Source, local: fn(i64) -> String, show_diff: ShowDiff) -> Result<End, String> {
    let env = |name: &str| std::env::var(name).ok();
    let mut screen = Screen::open(INPUT, OUTPUT, Depth::of(env).in_scheme())?;
    let signs = super::signs(&mut screen, false, env);
    let mut reader = Reader::default();
    loop {
        if source.read_again() {
            screen.forget();
        }
        let objects: Vec<&Value> = source.shown().map(|seen| &seen.object).collect();
        let now = real_time();
        let look = Look {
            size: screen.size(),
            now,
            clock: &local(now)[11..16],
            signs,
        };
        if screen.show(draw(&objects, &look, &mut reader)).is_err() {
            return Ok(why_gone(&screen));
        }
        // Nothing moves here, so a picture each second is enough, a bit after the looks at the queues. Keys come at once.
        let wait = until_the_next_second() + Duration::from_millis(150);
        let keys = screen.keys(wait.as_millis() as u64);
        if screen.is_told_to_end() {
            return Ok(End::Signal);
        }
        let Some(keys) = keys else {
            return Ok(End::Left);
        };
        let names = queue_names(&objects);
        let entries = entries(&objects, &names);
        for key in keys {
            match key {
                Key::Char('q' | '\u{3}') => return Ok(End::Left),
                // Ctrl-L, as elsewhere: something has written over the view.
                Key::Char('\u{c}') => screen.forget(),
                Key::Char('d') => {
                    let chosen = entries.get(reader.at);
                    if let Some((dir, between)) = chosen.and_then(|entry| diff(entry.value)) {
                        let lent = screen.lend(|| show_diff(Path::new(dir), between));
                        if lent.is_err() {
                            return Ok(why_gone(&screen));
                        }
                        // The other keys are from before the diff.
                        break;
                    }
                }
                key => reader.press(key, &entries),
            }
        }
    }
}

/// All entries as text, for whoever has no terminal. Nothing in them can steer the one where this ends up.
pub fn text(eyes: Vec<Eye>) -> Result<String, String> {
    let source = Source::open(From::Looks(eyes))?;
    let objects: Vec<&Value> = source.shown().map(|seen| &seen.object).collect();
    Ok(in_words(&objects, real_time()))
}

fn in_words(objects: &[&Value], now: i64) -> String {
    let names = queue_names(objects);
    let entries = entries(objects, &names);
    let problems = problems(objects, &names, now);
    let mut lines = vec![how_many(&entries, &problems)];
    lines.extend(problems.into_iter().map(|(text, _)| format!("! {text}")));
    for entry in &entries {
        lines.extend([String::new(), "-".repeat(40)]);
        // Whoever reads this breaks the lines, and an address stays in one piece.
        for row in pages(entry, usize::MAX, now) {
            let mut line = String::new();
            for piece in row {
                line += &" ".repeat(piece.x.saturating_sub(columns(&line)));
                line += &piece.text;
            }
            lines.push(line);
        }
    }
    let lines = lines.iter().map(|line| harmless(line).collect::<String>());
    lines.map(|line| line + "\n").collect()
}

#[cfg(test)]
mod tests;
