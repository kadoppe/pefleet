//! `inbox`: everything that needs the person, on the whole screen, and all day. On one side is the list, and on the other
//! the whole text of the chosen entry, so that nobody has to press a key to read.
//!
//! The person can answer here. What an answer does is up to the caller: this only knows which keys an entry offers, asks
//! once more, and has a place to write a few lines. The keys are those of vim where one fits.
//!
//! Each queue is an object with `entries`. What is in them comes from the caller, also what goes first. Its last ranks are
//! for what waits for somebody else. The view only counts that until the person wants to see it.

use std::collections::{BTreeMap, BTreeSet};
use std::mem;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::all::{in_queue, whole_names};
use super::field::{Field, Typed};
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
/// The fewest columns that the name of a goal keeps behind that of its queue
const LEAST_OF_NAME: usize = 4;
/// After how many seconds without a look the view says how old a queue is
const OLD: i64 = 60;
/// After how many seconds the view says that nobody has read an answer
const UNREAD: i64 = 120;
/// The same for a program that reads the answer itself. It only looks from time to time.
const UNREAD_BY_PROGRAM: i64 = 900;
/// How long after a question has appeared no key counts. A text that is pasted or meant for another window can have an
/// enter in it, and that must not answer anything.
const GUARD: Duration = Duration::from_millis(300);
/// How many milliseconds after an enter nothing may come, so that it sends a text
const PIECE: u64 = 50;
/// For a terminal in which nobody can answer
const LOCKED: &str = "This terminal was opened by an agent, so nothing can be answered here. Open the inbox in one of your own.";
/// Why there is no yes to a goal at a gate for the moment
const CHANGED: &str = "The work has changed while you were reading, so look at it again. y works after d for the diff, or after j, k, g or G.";
/// The most lines of a text that can be seen while somebody writes it
const LINES: usize = 6;
/// The ranks of what waits for others, and for its worker. The person has nothing to do there now.
const FOR_OTHERS: i64 = 5;
const FOR_WORKER: i64 = 6;

/// What the person has answered
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Say<'a> {
    Yes,
    No,
    /// No at a gate, and what has to change
    Reject(&'a str),
    /// From 1 on
    Option(usize),
    Text(&'a str),
    Back,
}

/// Answers an entry, as it was on the screen. Returns what is kept, which is then in the `answered` of the entry as
/// `given`. The error is for the person, and then nothing was answered.
pub type Give<'a> = &'a dyn Fn(&Value, Say) -> Result<Value, String>;

/// Lets the person go on with their text about an entry in an editor, while the terminal is lent.
pub type Edit<'a> = &'a dyn Fn(&Value, &str) -> Result<String, String>;

/// What the caller does with the answers
#[derive(Clone, Copy)]
pub struct Answering<'a> {
    pub give: Give<'a>,
    pub edit: Edit<'a>,
}

/// Something that needs the person, or did until a moment ago
#[derive(Clone)]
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
        match (self.rank, self.why()) {
            (FOR_OTHERS, _) => "others",
            (FOR_WORKER, _) => "worker",
            (_, "gate") if self.card_errand().is_some_and(|(is_failed, _)| !is_failed) => "card…",
            (_, "park") => "parked",
            (_, why) => why,
        }
    }

    /// What has become of the card that its worker was asked for, and whether that has failed. Nothing if a card is there
    /// that is right
    fn card_errand(&self) -> Option<(bool, &Value)> {
        let errand = &self.value["card_errand"];
        let has_card = self.value["card"].is_object() && self.value["fit"] != "changed";
        let is_asked = errand.is_object() && !has_card;
        is_asked.then(|| (errand["state"] == "failed", errand))
    }

    fn waits_elsewhere(&self) -> bool {
        self.rank >= FOR_OTHERS
    }

    fn title(&self) -> &str {
        text_of(&self.value["card"], "title").trim()
    }

    /// Does this entry offer that key now?
    fn offers(&self, key: &str) -> bool {
        self.value["keys"][key] == true
    }

    /// Does a yes or no go to pefleet, and not to an agent?
    fn is_for_pefleet(&self) -> bool {
        self.value["verdict"].is_object()
    }

    /// What the person says yes or no to, if it is a goal. It is another question once the goal has moved on.
    fn stop(&self) -> (&Value, &Value) {
        let needs = &self.value["needs_person"];
        (&needs["gate"], &needs["since"])
    }

    /// The same as text, with the goal
    fn visit(&self) -> String {
        format!("{}\n{:?}", self.key, self.stop())
    }

    /// The commit and the other files that a yes at a gate is for. `None` if nobody knows them at the moment
    fn work(&self) -> Option<(&Value, &Value)> {
        let work = (&self.value["commit"], &self.value["files"]);
        work.0.is_string().then_some(work)
    }

    /// The commit as a person reads it, or nothing
    fn commit(&self) -> &str {
        let commit = text_of(self.value, "commit");
        commit.get(..7).unwrap_or(commit)
    }

    fn options(&self) -> Vec<&str> {
        words(&self.value["keys"], "options")
    }

    /// The option that a yes stands for, from 1 on
    fn yes_is(&self) -> Option<usize> {
        let number = usize::try_from(number(&self.value["keys"], "yes_is")?).ok()?;
        (1..=self.options().len())
            .contains(&number)
            .then_some(number)
    }

    /// The program that reads the answer itself, so that no agent does
    fn program(&self) -> Option<&str> {
        self.value["card"]["to"].as_str()
    }

    /// The name for the list, in this many columns. That of the queue is there as a whole or not at all, because half of
    /// one says nothing. The text of the entry always has it.
    fn label(&self, room: usize) -> String {
        let own = text_of(self.value, "name");
        let queue = self.name.strip_suffix(own).unwrap_or_default();
        if queue.is_empty() || columns(queue) + columns(own).min(LEAST_OF_NAME) <= room {
            return cut(&self.name, room);
        }
        cut(&format!("…/{own}"), room)
    }

    fn other(&self, goal: &str) -> String {
        match self.queue {
            Some(queue) => in_queue(queue, goal),
            None => goal.into(),
        }
    }
}

/// Those of all queues, in the order in which the person should look at them. Among equal ones, the oldest is first. What
/// was answered comes after that, the latest first, and at the end what waits for somebody else.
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
                // One name can be there twice: what was closed, or is about an earlier stop, and what is open now
                key: format!(
                    "{place}\n{}\n{name}\n{}\n{}",
                    goal.is_empty(),
                    value["closed_at"],
                    value["moved_on"].is_boolean()
                ),
                name: shown,
                queue,
                value,
                rank: number(value, "rank").unwrap_or(2),
                since: number(value, "since"),
            });
        }
    }
    let place = |entry: &Entry| {
        let since = entry.since;
        let since = if (3..FOR_OTHERS).contains(&entry.rank) {
            since.map(|at| -at)
        } else {
            since
        };
        (entry.rank, since)
    };
    all.sort_by(|one, other| (place(one), &one.key).cmp(&(place(other), &other.key)));
    all
}

/// All entries, divided into what is in the list and what is only counted
struct Entries<'a> {
    shown: Vec<Entry<'a>>,
    hidden: Vec<Entry<'a>>,
}

impl Entries<'_> {
    /// How many wait for others, and how many for their worker, whether or not they are shown
    fn elsewhere(&self) -> (usize, usize) {
        let all = || self.shown.iter().chain(&self.hidden);
        let of_rank = |rank| all().filter(|entry| entry.rank == rank).count();
        (of_rank(FOR_OTHERS), of_rank(FOR_WORKER))
    }
}

/// The names of the queues, in the order of the objects. Other objects have none.
fn queue_names(objects: &[&Value]) -> Vec<String> {
    let queues = objects.iter().copied();
    let queues: Vec<&Value> = queues
        .filter(|object| object["queue"].is_object())
        .collect();
    whole_names(&queues)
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

/// Where somebody reads an entry
#[derive(Clone, Copy)]
enum Reading<'a> {
    Printed,
    /// In a terminal that an agent has opened
    Locked,
    /// With the answers that this view has taken, and whether the work has changed while the person was reading
    Open(&'a [Value], bool),
}

/// All that there is to read about an entry. `now` is the time for how long it waits.
fn pages(entry: &Entry, width: usize, now: i64, reading: Reading) -> Vec<Row> {
    let (value, card) = (entry.value, &entry.value["card"]);
    let mut pages = Pages {
        rows: Vec::new(),
        width,
    };
    let title = match card.is_object() {
        true => entry.title().to_string(),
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
        if let Some((_, errand)) = entry.card_errand() {
            pages.warn(0, &format!("No new card{}", after_no_card(errand, now)));
        }
    }
    let has_changed = matches!(reading, Reading::Open(_, true));
    if has_changed && entry.is_for_pefleet() && value["fit"] != "changed" {
        pages.rows.push(Vec::new());
        pages.warn(0, CHANGED);
    }
    if value["moved_on"] == true {
        pages.rows.push(Vec::new());
        pages.warn(0, "The goal has moved on.");
    }
    if value["with_is_over"] == true {
        let goal = entry.other(text_of(card, "with"));
        pages.rows.push(Vec::new());
        pages.warn(0, &format!("The goal {goal} is over."));
    }
    if let Some(goal) = card["worker"].as_str() {
        let worker = entry.other(goal);
        let text =
            format!("Written by the worker of {worker}, not by whoever looks after the queue.");
        pages.rows.push(Vec::new());
        pages.warn(0, &text);
    }
    if value["refused"].is_object() {
        put_refused(&mut pages, &value["refused"], now);
    }
    if value["answered"].is_object() {
        put_answer(&mut pages, entry, now, reading);
    }
    pages.part("NEXT MOVE", &next_move(value, now), INK);
    if card.is_object() {
        pages.part("ABOUT", text_of(card, "about"), INK);
        pages.part("DECIDE", text_of(card, "decide"), INK);
        let options = words(card, "options").into_iter().zip(1..);
        let options: Vec<String> = options.map(|(text, n)| format!("{n}  {text}")).collect();
        pages.part("CHOOSE", &options.join("\n"), INK);
        pages.part("RECOMMENDED", text_of(card, "recommend"), INK);
        pages.part("NOT SURE", text_of(card, "unsure"), INK);
    } else if !entry.waits_elsewhere() {
        pages.part("DECIDE", what_to_do(entry), INK);
        if value["can_have_card"] == true {
            let nobody = match entry.card_errand() {
                Some((_, errand)) => format!("No card{}", after_no_card(errand, now)),
                None => {
                    "No card. Nobody has written what this is about or looked at it for you.".into()
                }
            };
            pages.heading("RECOMMENDED");
            pages.warn(2, &nobody);
        }
        if entry.is_for_pefleet() && matches!(reading, Reading::Locked) {
            pages.rows.push(Vec::new());
            pages.put(0, LOCKED, INK);
        }
    }
    let waiting = words(value, "holds_up").into_iter();
    let waiting: Vec<String> = waiting.map(|goal| entry.other(goal)).collect();
    pages.part("WAITING FOR THIS", &waiting.join(", "), INK);
    pages.part("WAITING FOR THIS", text_of(card, "blocks"), INK);
    pages.part("MORE", &words(card, "more").join("\n"), INK);
    if card.is_object() {
        put_where(&mut pages, entry, reading);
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

/// What an answer says, whoever it is for
fn in_short(given: &Value) -> String {
    let text = text_of(given, "text");
    match (text_of(given, "answer"), number(given, "option")) {
        ("option", Some(n)) => format!("{n}  {text}"),
        ("text", _) => text.into(),
        (answer, _) if text.is_empty() => answer.into(),
        (answer, _) => format!("{answer}: {text}"),
    }
}

/// A yes or no at this gate that pefleet has not applied
fn put_refused(pages: &mut Pages, refused: &Value, now: i64) {
    let given = &refused["given"];
    pages.part("THIS ANSWER DID NOT COUNT", &in_short(given), INK);
    let at = ago(now - number(given, "at").unwrap_or(now));
    pages.warn(2, &format!("{at} ago: {}", text_of(refused, "why")));
}

/// What is known about who has the next move, since when, and where. Empty if nobody has said it
fn next_move(value: &Value, now: i64) -> String {
    let next = &value["next"];
    let mut text = text_of(next, "text").to_string();
    if let Some(since) = number(next, "since") {
        text += &format!(", for {}", ago(now - since));
    }
    format!("{text}\n{}", text_of(next, "url"))
}

/// What the person has answered, and what has become of it
fn put_answer(pages: &mut Pages, entry: &Entry, now: i64, reading: Reading) {
    let answered = &entry.value["answered"];
    let given = &answered["given"];
    let before = |value: &Value| ago(now - value.as_i64().unwrap_or(now));
    pages.part("YOUR ANSWER", &in_short(given), INK);
    let at = before(&given["at"]);
    let from = text_of(&entry.value["card"], "from");
    let can_take_back = matches!(reading, Reading::Open(..)) && entry.offers("back");
    let is_old = now - number(given, "at").unwrap_or(now) >= UNREAD;
    let (state, is_bad) = match text_of(answered, "state") {
        "to_apply" | "applying" if answered["start"].is_string() => {
            let start = text_of(answered, "start");
            let text = format!("No daemon is running, so nobody applies this: {start}");
            (text, true)
        }
        "to_apply" | "applying" if is_old => {
            let text = format!(
                "Not applied for {at}. A round waits for checks, and a yes waits for an errand of the worker. If it is neither, look into pefleet.log."
            );
            (text, true)
        }
        "to_apply" => (format!("{at} ago. The next round applies it."), false),
        "applying" => (format!("{at} ago. pefleet is applying it."), false),
        "waiting" if entry.program().is_some() => {
            let waits = now - number(given, "at").unwrap_or(now);
            waits_for_program(entry, waits, can_take_back)
        }
        "waiting" if is_old => (
            format!(
                "Nobody has read this for {at}. Is the session \"{from}\" still running? A new one starts with: pefleet orchestrate"
            ),
            true,
        ),
        "waiting" => (format!("{at} ago. Not read yet."), false),
        "taken" => {
            let read = before(&answered["taken_at"]);
            (format!("{at} ago. Read {read} ago."), false)
        }
        "forgotten" => {
            let read = before(&answered["taken_at"]);
            (
                format!("Read {read} ago, and nobody has said what came of it."),
                true,
            )
        }
        _ if given.is_object() => (format!("{at} ago."), false),
        _ => (String::new(), false),
    };
    match is_bad {
        true => pages.warn(2, &state),
        false => pages.put(2, &state, MID),
    }
    let is_own = match reading {
        Reading::Open(own, _) => own.contains(given),
        // There is nothing to compare it with.
        _ => true,
    };
    if !is_own && given.is_object() {
        let via = text_of(given, "via");
        let via = match via {
            "" => String::new(),
            via => format!(" ({via})"),
        };
        let text = format!("Answered in another inbox{via}. Not here.");
        pages.warn(2, &text);
    }
    pages.part("WHAT CAME OF IT", text_of(answered, "report"), INK);
}

/// What to expect of the program that reads an answer, and whether something is wrong with that
fn waits_for_program(entry: &Entry, waits: i64, can_take_back: bool) -> (String, bool) {
    let program = entry.program().unwrap_or_default();
    let reader = &entry.value["reader"];
    let back = if can_take_back {
        " u takes it back until then."
    } else {
        ""
    };
    if entry.value["with_is_gone"] == true {
        let text =
            format!("Not read yet, and {program} may never read it, because its goal is gone.");
        let back = if can_take_back {
            " u takes it back."
        } else {
            ""
        };
        return (text + back, true);
    }
    let start = text_of(reader, "start");
    if !start.is_empty() {
        let text = format!("Nobody reads this: no daemon is running. Start it with: {start}");
        return (text, true);
    }
    let every = number(reader, "every");
    if waits >= UNREAD_BY_PROGRAM.max(every.unwrap_or(0).saturating_mul(3)) {
        let doubt = match text_of(&entry.value["card"], "with") {
            "" => format!("Does {program} still run?"),
            goal => format!("Does {} have its worker?", entry.other(goal)),
        };
        return (
            format!("Nobody has read this for {}. {doubt}", ago(waits)),
            true,
        );
    }
    let when = match every {
        Some(secs) => format!("{program} reads this within about {}.", ago(secs)),
        None => format!("{program} reads this itself."),
    };
    (when + back, false)
}

/// The last lines about a card: where the person can answer it
fn put_where(pages: &mut Pages, entry: &Entry, reading: Reading) {
    if entry.value["closed_at"].is_i64() {
        return;
    }
    let (from, name) = (
        text_of(&entry.value["card"], "from"),
        text_of(entry.value, "name"),
    );
    let chat = format!("in the chat of \"{from}\": {name}");
    let offers_choice = entry.offers("yes") || entry.offers("no") || !entry.options().is_empty();
    let is_gate = entry.why() == "gate";
    if is_gate {
        let how = words(entry.value, "commands").join("\n");
        pages.part("HOW", &how, INK);
    }
    pages.rows.push(Vec::new());
    let text = match reading {
        _ if entry.program().is_some() => {
            let program = entry.program().unwrap_or_default();
            let acts = format!("{program} acts on your answer. No agent reads it before.");
            match reading {
                Reading::Printed => format!("Answer in pefleet inbox. {acts}"),
                _ => acts,
            }
        }
        Reading::Open(..) if offers_choice => format!("Answer here, or {chat}"),
        Reading::Open(..) if is_gate && !entry.offers("back") => {
            format!("Or say yes or no {chat}")
        }
        Reading::Open(..) if entry.value["keys"].is_object() => return,
        _ => format!("Answer {chat}"),
    };
    pages.put(0, &text, INK);
    if matches!(reading, Reading::Locked) {
        pages.put(0, LOCKED, INK);
    }
}

/// How it goes on with the card that the worker was asked for, after the words "No card"
fn after_no_card(errand: &Value, now: i64) -> String {
    let lasts = number(errand, "since").map_or("a moment".into(), |since| ago(now - since));
    match text_of(errand, "state") {
        "failed" => format!(
            ". The worker was asked for one, but: {}",
            text_of(errand, "why")
        ),
        "asked" => match text_of(errand, "start") {
            "" => format!(
                " yet. It was asked for {lasts} ago, and is written as soon as there is room for an errand."
            ),
            start => format!(
                " yet. It was asked for {lasts} ago, but no daemon is running. Start one: {start}"
            ),
        },
        "starting" => " yet. A new worker is starting for it.".into(),
        _ => format!(" yet. The worker has been writing it for {lasts}."),
    }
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
        _ if entry.value["closed_at"].is_i64() => "done".into(),
        _ if entry.rank == 3 => "answered".into(),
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
    let theme = entry.value["theme"].as_str();
    let theme = theme.map(|theme| format!(" · theme {theme}"));
    let card = &entry.value["card"];
    let by = card.is_object().then(|| {
        let session = if card["by"].is_null() {
            ""
        } else {
            "the session "
        };
        format!(" · by {session}\"{}\"", text_of(card, "from"))
    });
    let with = card["with"].as_str();
    let with = with.map(|goal| format!(" · {}", entry.other(goal)));
    let commit = match entry.commit() {
        "" => String::new(),
        commit => format!(" · {commit}"),
    };
    format!(
        "{}{}{} · {how}{commit}{}",
        entry.name,
        theme.unwrap_or_default(),
        with.unwrap_or_default(),
        by.unwrap_or_default()
    )
}

/// What is wrong with the queues, as far as that keeps something away from the person
fn problems(objects: &[&Value], names: &[String], now: i64) -> Vec<(String, bool)> {
    let queues = objects.iter().filter(|object| object["queue"].is_object());
    let problems = queues.zip(names).flat_map(|(object, name)| {
        let age = now - number(object, "as_of").unwrap_or(now);
        let problem = match object["queue"]["problem"].as_str() {
            Some(why) => Some((format!("{name}: {why}"), true)),
            None if age > OLD => Some((format!("{name}: as it was {} ago", ago(age)), false)),
            None if object["no_daemon"] == true => {
                Some((format!("{name}: no daemon is running"), false))
            }
            None => None,
        };
        // Why what is hidden could need the person all the same
        let doubt = object["follower"].as_str();
        let doubt = doubt.map(|why| (format!("{name}: {why}"), false));
        problem.into_iter().chain(doubt)
    });
    let mut problems: Vec<_> = problems.collect();
    // There is not room for all of them, and behind these are goals that nobody sees.
    problems.sort_by_key(|(_, is_bad)| !is_bad);
    problems
}

/// How many need the person, and how many wait for somebody else. With less than `room` columns, it says less.
fn how_many(
    entries: &Entries,
    problems: &[(String, bool)],
    shows_all: bool,
    room: usize,
) -> String {
    let need = how_many_need(&entries.shown, problems);
    let (others, workers) = entries.elsewhere();
    let all = others + workers;
    if all == 0 {
        return need;
    }
    let wait = |count| if count == 1 { "waits" } else { "wait" };
    let worker = if workers == 1 { "a worker" } else { "workers" };
    let why = match (others, workers) {
        (_, 0) => format!("{others} {} for others", wait(others)),
        (0, _) => format!("{workers} {} for {worker}", wait(workers)),
        _ => format!(
            "{others} {} for others, {workers} for {worker}",
            wait(others)
        ),
    };
    let word = if shows_all { "not yours" } else { "hidden" };
    let short = need.split(',').next().unwrap_or_default();
    let forms = [
        format!("{need} · {word}: {why}"),
        format!("{short} · {word}: {why}"),
        format!("{short} · {all} {word}"),
        format!("{short} +{all}"),
    ];
    let mut forms = forms.into_iter();
    let fits = forms.find(|form| columns(form) <= room);
    fits.unwrap_or_else(|| format!("{all} {word}"))
}

fn how_many_need(entries: &[Entry], problems: &[(String, bool)]) -> String {
    let of_rank = |rank| entries.iter().filter(|entry| entry.rank == rank).count();
    // What was answered does not need the person any more.
    let all = entries.iter().filter(|entry| entry.rank <= 2).count();
    match (all, of_rank(0), of_rank(1)) {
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

/// An entry as it was when the person began to answer it
#[derive(Clone)]
struct Held {
    key: String,
    name: String,
    queue: Option<String>,
    value: Value,
    /// Is it not in the list any more?
    is_gone: bool,
    /// Does the person write what has to change, and no text to an agent?
    rejects: bool,
}

impl Held {
    fn of(entry: &Entry) -> Held {
        Held {
            key: entry.key.clone(),
            name: entry.name.clone(),
            queue: entry.queue.map(String::from),
            value: entry.value.clone(),
            is_gone: false,
            rejects: false,
        }
    }

    /// The same, for a no at a gate
    fn to_reject(entry: &Entry) -> Held {
        Held {
            rejects: true,
            ..Held::of(entry)
        }
    }

    /// Where the text is kept that was not sent. One to an agent is none for the worker, and what has to change is about
    /// one stop of the goal.
    fn draft(&self) -> String {
        match self.rejects {
            true => self.entry().visit(),
            false => self.key.clone(),
        }
    }

    fn entry(&self) -> Entry<'_> {
        Entry {
            key: self.key.clone(),
            name: self.name.clone(),
            queue: self.queue.as_deref(),
            value: &self.value,
            rank: number(&self.value, "rank").unwrap_or(2),
            since: number(&self.value, "since"),
        }
    }
}

/// What the keys are for at the moment
#[derive(Default)]
enum Mode {
    #[default]
    Look,
    /// Is this really the answer?
    Ask(Held, Say<'static>),
    Write(Held, Field),
}

/// What has to be done outside of the view after a key
#[derive(Debug, PartialEq)]
enum Act {
    Nothing,
    Leave,
    /// The list is another one now.
    Again,
    Diff,
    Edit,
    /// Send what was asked or written. With `true`, take back the last answer instead.
    Give(bool),
}

/// What the person has chosen, what they have seen, and what they are about to answer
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
    /// Was the text in the last picture? Nobody answers what they cannot see.
    reads: bool,
    seen: Option<BTreeSet<String>>,
    /// False in a terminal that an agent has opened
    can_answer: bool,
    /// Is also in the list what waits for somebody else?
    shows_all: bool,
    /// What the person has just answered, or taken back an answer to. It stays until they go elsewhere.
    kept: Option<String>,
    mode: Mode,
    /// What the person has to hear, until the next key
    note: Option<String>,
    /// What was written and not sent, for each entry
    drafts: BTreeMap<String, String>,
    /// The answers that this view has taken
    given: Vec<Value>,
    /// For each stop of a goal at a gate, its work as it was when the person began to read. It stays when the goal is out of
    /// the list for a while, such as during an errand.
    read: BTreeMap<String, (Value, Value)>,
    /// Is the work another one by now? Then there is no yes until they have looked again.
    has_changed: bool,
}

impl Reader {
    /// What waits for somebody else is not in the list, unless the person wants to see it or is writing about it.
    fn divide<'a>(&self, all: Vec<Entry<'a>>) -> Entries<'a> {
        let held = match &self.mode {
            Mode::Look => None,
            Mode::Ask(held, _) | Mode::Write(held, _) => Some(&held.key),
        };
        let is_shown = |entry: &Entry| {
            !entry.waits_elsewhere()
                || self.shows_all
                || [held, self.kept.as_ref()].contains(&Some(&entry.key))
        };
        let (shown, hidden) = all.into_iter().partition(is_shown);
        Entries { shown, hidden }
    }

    /// Take up what is there now. A new entry changes nothing of what the person is reading. Only if the chosen one is
    /// gone, the one in its place follows, but not while they write about it.
    fn settle(&mut self, all: &Entries) {
        let entries = &all.shown[..];
        // What is there at the start is not new.
        let at_start = || entries.iter().map(Entry::news).collect();
        let seen = self.seen.get_or_insert_with(at_start);
        // What waits for somebody else is new once it comes back to the person.
        let elsewhere = entries.iter().chain(&all.hidden);
        for entry in elsewhere.filter(|entry| entry.waits_elsewhere()) {
            seen.remove(&entry.news());
        }
        let here = |key: &String| entries.iter().position(|entry| entry.key == *key);
        let found = self.chosen.as_ref().and_then(here);
        match (&mut self.mode, found) {
            (Mode::Write(held, _), found) => {
                let is_there =
                    |at: usize| !held.rejects || entries[at].stop() == held.entry().stop();
                held.is_gone = !found.is_some_and(is_there);
            }
            (Mode::Ask(..), None) => {
                self.mode = Mode::Look;
                self.note = Some("It is not open any more. Nothing was answered.".into());
            }
            (Mode::Ask(held, _), Some(at)) if entries[at].value["id"] != held.value["id"] => {
                self.mode = Mode::Look;
                self.note = Some("The card has changed. Nothing was answered.".into());
            }
            (Mode::Ask(held, _), Some(at)) if entries[at].stop() != held.entry().stop() => {
                self.mode = Mode::Look;
                self.note = Some("It is not at this gate any more. Nothing was answered.".into());
            }
            (Mode::Ask(held, _), Some(at))
                if held.entry().is_for_pefleet() && entries[at].work() != held.entry().work() =>
            {
                self.mode = Mode::Look;
                self.note = Some(
                    "The work has changed, or git does not answer any more. Nothing was approved."
                        .into(),
                );
            }
            (Mode::Ask(held, Say::Yes), Some(at))
                if entries[at].value["verdict"]["next"] != held.value["verdict"]["next"] =>
            {
                self.mode = Mode::Look;
                self.note = Some("Another step comes next by now. Nothing was approved.".into());
            }
            (Mode::Ask(held, Say::Yes), Some(at))
                if held.entry().is_for_pefleet() && !entries[at].offers("yes") =>
            {
                self.mode = Mode::Look;
                self.note = Some("There is an answer already. Look at that first.".into());
            }
            // Another view was faster, or this is the own answer from a moment ago.
            (Mode::Ask(held, _), Some(at))
                if entries[at].value["card"]["answers"] != held.value["card"]["answers"] =>
            {
                self.mode = Mode::Look;
                self.note = Some("There is an answer already. Look at that first.".into());
            }
            _ => {}
        }
        match found {
            Some(at) => self.at = at,
            None if matches!(self.mode, Mode::Write(..)) => return,
            None => {
                let is_chosen = |entry: &&Entry| self.chosen.as_ref() == Some(&entry.key);
                if let Some(entry) = all.hidden.iter().find(is_chosen) {
                    let whom = match entry.rank {
                        FOR_WORKER => "its worker",
                        _ => "others",
                    };
                    let text = format!("{} waits for {whom} now. h shows it.", entry.name);
                    self.note.get_or_insert(text);
                }
                self.at = self.at.min(entries.len().saturating_sub(1));
                self.chosen = entries.get(self.at).map(|entry| entry.key.clone());
                (self.top, self.open) = (0, false);
            }
        }
        let chosen = entries.get(self.at);
        let chosen = chosen.filter(|entry| !entry.waits_elsewhere());
        seen.extend(chosen.map(Entry::news));
        self.compare(entries.get(self.at));
    }

    /// Is the work of the chosen goal still the one that the person has begun to read?
    fn compare(&mut self, entry: Option<&Entry>) {
        let Some(entry) = entry.filter(|entry| entry.is_for_pefleet()) else {
            self.has_changed = false;
            return;
        };
        // While git is silent, nobody knows, and there is no yes anyway.
        let Some((commit, files)) = entry.work() else {
            // Not what was true of another goal
            let then = self.read.get(&entry.visit());
            self.has_changed &= then.is_some();
            return;
        };
        let then = self.read.entry(entry.visit());
        let (then, then_files) = then.or_insert_with(|| (commit.clone(), files.clone()));
        self.has_changed = (&*then, &*then_files) != (commit, files);
    }

    /// The person looks at this one anew.
    fn read_again(&mut self, entry: Option<&Entry>) {
        if let Some(entry) = entry {
            self.read.remove(&entry.visit());
        }
        self.compare(entry);
    }

    fn is_new(&self, entry: &Entry) -> bool {
        let seen = self.seen.as_ref();
        !entry.waits_elsewhere() && seen.is_some_and(|seen| !seen.contains(&entry.news()))
    }

    fn reading(&self) -> Reading<'_> {
        match self.can_answer {
            true => Reading::Open(&self.given, self.has_changed),
            false => Reading::Locked,
        }
    }

    /// With `may_send`, enter sends a text. Otherwise it is a new line in it.
    fn press(&mut self, key: Key, entries: &Entries, may_send: bool) -> Act {
        // The last picture can be of other entries, or of none if the terminal was too small.
        self.settle(entries);
        if matches!(self.mode, Mode::Look) {
            self.note = None;
            return self.look(key, entries);
        }
        // The terminal has become too small to show anything. Leaving still works, and sending does not.
        if !self.reads && key == Key::Enter {
            return Act::Nothing;
        }
        self.note = None;
        match &mut self.mode {
            Mode::Look => {}
            Mode::Ask(..) if key == Key::Enter => return Act::Give(false),
            Mode::Ask(..) => {
                self.mode = Mode::Look;
                self.note = Some("Nothing was answered.".into());
            }
            Mode::Write(held, field) => match key {
                Key::Up => self.top = self.top.saturating_sub(1),
                Key::Down => self.top = (self.top + 1).min(self.last_top),
                key => match field.press(key, may_send) {
                    Typed::Stays => {}
                    Typed::Editor => return Act::Edit,
                    Typed::Send if held.is_gone => {
                        self.note = Some("It is not open any more, so nothing was sent.".into());
                    }
                    Typed::Send => return Act::Give(false),
                    Typed::Close => {
                        match field.text() {
                            text if text.trim().is_empty() => self.drafts.remove(&held.draft()),
                            text => self.drafts.insert(held.draft(), text),
                        };
                        self.mode = Mode::Look;
                    }
                },
            },
        }
        Act::Nothing
    }

    /// A key while nobody asks or writes anything
    fn look(&mut self, key: Key, all: &Entries) -> Act {
        let entries = &all.shown[..];
        let last = entries.len().saturating_sub(1);
        let to = match key {
            Key::Up | Key::Char('k') => self.at.saturating_sub(1),
            Key::Down | Key::Char('j') => (self.at + 1).min(last),
            Key::Char('g') => 0,
            Key::Char('G') => last,
            _ => self.at,
        };
        if to != self.at {
            self.chosen = Some(entries[to].key.clone());
            self.kept = None;
            self.top = 0;
            self.settle(all);
        }
        // Also if there is no other entry to go to
        if let Key::Up | Key::Down | Key::Char('j' | 'k' | 'g' | 'G') = key {
            self.read_again(entries.get(self.at));
        }
        let half = (self.page / 2).max(1);
        match key {
            Key::Char('q' | '\u{3}') => return Act::Leave,
            Key::Char('d') => return Act::Diff,
            Key::Char(' ') => self.top = (self.top + self.page).min(self.last_top),
            Key::Char('b') => self.top = self.top.saturating_sub(self.page),
            // Ctrl-D and Ctrl-U
            Key::Char('\u{4}') => self.top = (self.top + half).min(self.last_top),
            Key::Char('\u{15}') => self.top = self.top.saturating_sub(half),
            Key::Enter | Key::NewLine => self.open = !entries.is_empty(),
            Key::Escape => self.open = false,
            Key::Char('h') if all.elsewhere() != (0, 0) => {
                self.shows_all = !self.shows_all;
                self.kept = None;
                // The person hides it, so nobody has to say that it is gone.
                let chosen = entries.get(self.at);
                if !self.shows_all && chosen.is_some_and(Entry::waits_elsewhere) {
                    self.chosen = None;
                }
                return Act::Again;
            }
            Key::Char(ch) if ch.is_ascii() => {
                let chosen = entries.get(self.at);
                let chosen = chosen.filter(|_| self.can_answer && self.reads);
                return chosen.map_or(Act::Nothing, |entry| self.answer(ch, entry));
            }
            Key::Char(_) => {
                self.note = Some("Only letters without an input method are keys here.".into());
            }
            _ => {}
        }
        Act::Nothing
    }

    fn answer(&mut self, key: char, entry: &Entry) -> Act {
        // It stays in view if the terminal gets smaller meanwhile.
        self.open = true;
        let is_for_pefleet = entry.is_for_pefleet();
        let say = match key {
            'y' if entry.offers("yes") && self.has_changed => {
                self.note = Some(CHANGED.into());
                return Act::Nothing;
            }
            'y' if entry.offers("yes") => Say::Yes,
            'n' if entry.offers("no") && is_for_pefleet => {
                return self.write(Held::to_reject(entry));
            }
            'n' if entry.offers("no") => Say::No,
            // While an answer is there, that one is the reason.
            'y' | 'n' if is_for_pefleet && !entry.offers("back") => {
                let why = if key == 'y' { "not_yes" } else { "not_no" };
                let why = text_of(&entry.value["verdict"], why);
                self.note = (!why.is_empty()).then(|| why.into());
                return Act::Nothing;
            }
            // As that number, so that the person sees what it means before it is sent.
            'y' if entry.yes_is().is_some() => Say::Option(entry.yes_is().unwrap_or_default()),
            'u' if entry.offers("back") => return Act::Give(true),
            'a' if entry.offers("text") => return self.write(Held::of(entry)),
            '1'..='9' => {
                let number = key as usize - '0' as usize;
                if number > entry.options().len() {
                    return Act::Nothing;
                }
                Say::Option(number)
            }
            _ => return Act::Nothing,
        };
        self.mode = Mode::Ask(Held::of(entry), say);
        Act::Nothing
    }

    /// Open the place to write, with what was there before.
    fn write(&mut self, held: Held) -> Act {
        let draft = self.drafts.get(&held.draft());
        let field = Field::new(draft.map(String::as_str).unwrap_or_default());
        self.mode = Mode::Write(held, field);
        Act::Nothing
    }

    /// Send what was asked or written, or take back the last answer.
    fn give(&mut self, entries: &[Entry], back: bool, give: Give) {
        let result = match &self.mode {
            _ if back => match entries.get(self.at) {
                Some(entry) => give(entry.value, Say::Back),
                None => return,
            },
            Mode::Look => return,
            Mode::Ask(held, say) => give(&held.value, *say),
            Mode::Write(held, field) => {
                let text = field.text();
                let text = text.trim();
                let say = if held.rejects {
                    Say::Reject(text)
                } else {
                    Say::Text(text)
                };
                give(&held.value, say)
            }
        };
        if result.is_ok() {
            self.kept = match &self.mode {
                Mode::Ask(held, _) | Mode::Write(held, _) => Some(held.key.clone()),
                Mode::Look => self.chosen.clone(),
            };
        }
        match result {
            Err(why) => {
                self.note = Some(why);
                let now = entries.get(self.at);
                match &mut self.mode {
                    // The text stays, and the next enter is for the card as it is now.
                    Mode::Write(held, _) => {
                        let same = |entry: &&Entry| {
                            entry.key == held.key
                                && (!held.rejects || entry.stop() == held.entry().stop())
                        };
                        if let Some(entry) = now.filter(same) {
                            let rejects = held.rejects;
                            *held = Held::of(entry);
                            held.rejects = rejects;
                        }
                    }
                    mode => *mode = Mode::Look,
                }
            }
            Ok(_) if back => {
                self.note = Some("Taken back.".into());
                // To write it better, and not once more
                if let Some(entry) = entries.get(self.at) {
                    let given = &entry.value["answered"]["given"];
                    let held = match text_of(given, "answer") {
                        "text" => Some(Held::of(entry)),
                        "no" if entry.is_for_pefleet() => Some(Held::to_reject(entry)),
                        _ => None,
                    };
                    if let Some(held) = held {
                        let text = text_of(given, "text").into();
                        self.drafts.entry(held.draft()).or_insert(text);
                    }
                }
            }
            Ok(given) => {
                let text = match &self.mode {
                    Mode::Write(held, _) if held.rejects => {
                        "Sent back with the next round. Until then, u takes it back."
                    }
                    Mode::Ask(held, _) if held.entry().is_for_pefleet() => {
                        "Approved with the next round. Until then, u takes it back."
                    }
                    _ => "Sent. u takes it back until somebody has read it.",
                };
                if let Mode::Write(held, _) = &self.mode {
                    self.drafts.remove(&held.draft());
                }
                self.given.push(given);
                self.mode = Mode::Look;
                self.note = Some(text.into());
            }
        }
    }

    /// Put what the person has written in their editor in place of the text.
    fn take_text(&mut self, written: Result<String, String>) {
        match (written, &mut self.mode) {
            (Ok(text), Mode::Write(_, field)) => *field = Field::new(&text),
            (Err(why), _) => self.note = Some(why),
            _ => {}
        }
    }
}

/// The lines above the keys, for what the person is asked or writes there
#[derive(Default)]
struct Prompt {
    rows: Vec<(usize, String, Style)>,
    /// Its column, and its line among the rows
    cursor: Option<(usize, usize)>,
}

fn prompt(reader: &Reader, (width, height): (usize, usize)) -> Prompt {
    let mut prompt = Prompt::default();
    let mut say = |text: &str, style: Style, most: usize| {
        for line in flow(text, width - 2).into_iter().take(most) {
            prompt.rows.push((1, line, style));
        }
    };
    let note = reader.note.as_deref();
    match &reader.mode {
        Mode::Look => {
            if let Some(note) = note {
                say(note, Style::bold(INK), 2);
            }
        }
        Mode::Ask(held, answer) => {
            let entry = held.entry();
            let title = entry.title();
            let changed = match text_of(&held.value, "fit") {
                "changed" => "The work has changed since. ",
                _ => "",
            };
            let question = match answer {
                Say::Yes if entry.is_for_pefleet() => to_approve(&entry),
                Say::Yes => format!("Answer yes to \"{title}\"?"),
                Say::No => format!("Answer no to \"{title}\"?"),
                Say::Option(n) => {
                    let options = entry.options();
                    let option = options.get(n - 1).copied().unwrap_or_default();
                    format!("Answer {n}, \"{option}\", to \"{title}\"?")
                }
                // Neither of the two is asked about.
                Say::Text(_) | Say::Reject(_) | Say::Back => String::new(),
            };
            say(
                &format!("{changed}{question}"),
                Style::bold(INK),
                height / 2,
            );
        }
        Mode::Write(held, field) => {
            let entry = held.entry();
            let title = match held.rejects {
                true => {
                    let back_to = text_of(&held.value["verdict"], "back_to");
                    format!("Send {} back to {back_to}. What has to change?", entry.name)
                }
                false => {
                    let to = entry.program().unwrap_or("the agent");
                    format!("To {to}, about \"{}\"", entry.title())
                }
            };
            let title = match note {
                Some(note) => format!("! {note}"),
                None if field.is_full() => "! 4000 characters at most".into(),
                None => title,
            };
            say(&cut(&title, width - 2), Style::bold(INK), 1);
            let (rows, (x, y)) = field.rows(width - 4);
            let most = LINES.min((height / 2).saturating_sub(1)).max(1);
            let first = y.saturating_sub(most / 2);
            let first = first.min(rows.len().saturating_sub(most));
            let top = prompt.rows.len();
            for row in rows.into_iter().skip(first).take(most) {
                prompt.rows.push((3, row, INK.into()));
            }
            prompt.cursor = Some((3 + x, top + y - first));
        }
    }
    prompt
}

/// What a yes at a gate does
fn to_approve(entry: &Entry) -> String {
    let name = &entry.name;
    let commit = match entry.commit() {
        "" => String::new(),
        commit => format!(" at {commit}"),
    };
    let next = match text_of(&entry.value["verdict"], "next") {
        "" => "Then it is done.".into(),
        next => format!("Next: {next}."),
    };
    match entry.value["card"].is_object() {
        true => format!("Approve {name}{commit}? {next}"),
        false => format!("Nobody has looked at {name} for you. Approve it{commit}? {next}"),
    }
}

/// Everything that decides the picture
struct Look<'a> {
    size: (usize, usize),
    now: i64,
    /// `hh:mm`
    clock: &'a str,
    signs: Signs,
    sandbox: bool,
}

fn draw(objects: &[&Value], look: &Look, reader: &mut Reader) -> Grid {
    let (width, height) = look.size;
    let mut grid = if width < small::LEAST.0 || height < small::LEAST.1 {
        reader.reads = false;
        too_small(look.size)
    } else {
        let names = queue_names(objects);
        let entries = reader.divide(entries(objects, &names));
        reader.settle(&entries);
        picture(&entries, &problems(objects, &names, look.now), look, reader)
    };
    look.signs.replace(&mut grid);
    grid
}

fn picture(all: &Entries, problems: &[(String, bool)], look: &Look, reader: &mut Reader) -> Grid {
    let (width, height) = look.size;
    let entries = &all.shown[..];
    let mut grid = Grid::new(width, height, BG);
    let mut x = grid.put(1, 0, "pefleet inbox", Style::bold(GREEN)) + 3;
    if look.sandbox {
        x = grid.put(x, 0, "SANDBOX", Style::bold(AMBER)) + 3;
    }
    let room = width - columns(look.clock) - 1;
    grid.put(room, 0, look.clock, Style::bold(INK));
    let left = room.saturating_sub(x + 1);
    let count = cut(&how_many(all, problems, reader.shows_all, left), left);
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
    let prompt = prompt(reader, look.size);
    let body = Place {
        x: 0,
        y,
        width,
        height: height - y - 1 - prompt.rows.len(),
    };
    // From the whole size, so that nothing jumps when the person begins to write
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
        let rows = list_rows(entries).len().max(1);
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
            let mut text = match problems.iter().any(|(_, is_bad)| *is_bad) {
                true => "Not every queue can be read, so something may need you all the same.",
                false => "Nothing needs you.",
            }
            .to_string();
            match all.hidden.len() {
                0 => {}
                1 => text += "\nh shows 1 that waits for somebody else.",
                many => text += &format!("\nh shows {many} that wait for somebody else."),
            }
            for (line, y) in flow(&text, place.width).iter().zip(place.y..height - 1) {
                grid.put(place.x, y, line, MID);
            }
        }
    }
    reader.reads = text.is_some();
    for ((x, text, style), y) in prompt.rows.iter().zip(body.y + body.height..) {
        if *x > 1 {
            grid.put(1, y, "│", GREEN);
        }
        grid.put(*x, y, text, *style);
    }
    if let Some((x, line)) = prompt.cursor {
        grid.cursor = Some((x, body.y + body.height + line));
    }
    let help = match &reader.mode {
        Mode::Look => help(all, reader, both, lines.is_some()),
        Mode::Ask(..) => vec![(0, ("enter", "send")), (0, ("esc", "cancel"))],
        Mode::Write(..) => vec![
            (0, ("enter", "send")),
            (1, ("^J", "new line")),
            (1, ("^G", "editor")),
            (0, ("esc", "close")),
        ],
    };
    let end = put_help(&mut grid, height - 1, help);
    if let Some(lines) = lines.filter(|lines| end + 2 + columns(lines) < width) {
        grid.put(width - columns(&lines) - 1, height - 1, &lines, MID);
    }
    grid
}

/// A key and what it does, with how easily one can do without reading that. 0 is always there.
type Help = (u8, (&'static str, &'static str));

fn help(entries: &Entries, reader: &Reader, both: bool, is_cut: bool) -> Vec<Help> {
    let chosen = entries.shown.get(reader.at);
    let is_list = !both && !reader.open;
    let is_alone = !both && reader.open;
    let mut help: Vec<Help> = Vec::new();
    help.extend(is_alone.then_some((1, ("esc", "back"))));
    help.push((3, ("j/k", "choose")));
    help.extend(is_list.then_some((1, ("enter", "read"))));
    if let Some(entry) = chosen.filter(|_| reader.can_answer && reader.reads) {
        let has_yes = entry.offers("yes") && !reader.has_changed;
        help.extend(has_yes.then_some((2, ("y", "yes"))));
        const YES_IS: [&str; 7] = ["", "as 1", "as 2", "as 3", "as 4", "as 5", "as 6"];
        let yes_is = entry.yes_is().and_then(|number| YES_IS.get(number));
        help.extend(yes_is.map(|what| (2, ("y", *what))));
        help.extend(entry.offers("no").then_some((2, ("n", "no"))));
        const PICK: [&str; 7] = ["", "1", "1-2", "1-3", "1-4", "1-5", "1-6"];
        let pick = PICK.get(entry.options().len());
        let pick = pick.filter(|pick| !pick.is_empty());
        help.extend(pick.map(|pick| (2, (*pick, "pick"))));
        help.extend(entry.offers("text").then_some((2, ("a", "write"))));
        help.extend(entry.offers("back").then_some((2, ("u", "take back"))));
    }
    help.extend(is_cut.then_some((4, ("space", "more"))));
    help.extend((reader.top > 0 && !is_list).then_some((6, ("b", "up"))));
    let has_diff = chosen.is_some_and(|entry| diff(entry.value).is_some());
    help.extend(has_diff.then_some((5, small::DIFF)));
    let what = if reader.shows_all { "hide" } else { "hidden" };
    let has_hidden = entries.elsewhere() != (0, 0);
    help.extend(has_hidden.then_some((1, ("h", what))));
    help.push((0, ("q", "quit")));
    help
}

/// Put there what has room, the most important first, and return the column after it.
fn put_help(grid: &mut Grid, y: usize, mut help: Vec<Help>) -> usize {
    let between = if grid.width < 45 { 2 } else { 3 };
    loop {
        let wide = help
            .iter()
            .map(|(_, (key, what))| columns(key) + 1 + columns(what));
        let end = 1 + wide.sum::<usize>() + between * help.len().saturating_sub(1);
        let least = help.iter().map(|(order, _)| *order).max().unwrap_or(0);
        if end <= grid.width || least == 0 {
            let all: Vec<_> = help.into_iter().map(|(_, item)| item).collect();
            keys(grid, y, &all);
            return end;
        }
        if let Some(at) = help.iter().rposition(|(order, _)| *order == least) {
            help.remove(at);
        }
    }
}

/// A line of the list: a title, an entry by its place, or nothing
enum Line {
    Title(&'static str),
    Entry(usize),
    Blank,
}

/// What stands above the entries of a rank
fn title(rank: i64) -> &'static str {
    match rank {
        0 => "QUICK DECISIONS",
        1 => "NEEDS YOU FIRST",
        3 => "YOU HAVE ANSWERED",
        4 => "CLOSED WITH A REPORT",
        FOR_OTHERS => "WAIT FOR OTHERS",
        FOR_WORKER => "WAIT FOR THEIR WORKER",
        _ => "NEEDS YOU",
    }
}

fn list_rows(entries: &[Entry]) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut rank = None;
    for (at, entry) in entries.iter().enumerate() {
        if rank != Some(entry.rank) {
            if rank.is_some() {
                lines.push(Line::Blank);
            }
            lines.push(Line::Title(title(entry.rank)));
            rank = Some(entry.rank);
        }
        lines.push(Line::Entry(at));
    }
    lines
}

/// Put the part of the list there that has room. The chosen entry is always in it, with the title of its section above
/// it. How many entries are missing is in the last line.
fn put_list(grid: &mut Grid, entries: &[Entry], place: Place, now: i64, reader: &Reader) {
    let mut lines = list_rows(entries);
    let is_cut = lines.len() > place.height;
    // A list that is cut has at least three lines: a title, the chosen entry, and how many are missing.
    let room = place.height - usize::from(is_cut);
    let mut first = 0;
    if is_cut {
        let is_at = |line: &Line| matches!(line, Line::Entry(at) if *at == reader.at);
        let chosen = lines.iter().position(is_at).unwrap_or(lines.len() - 1);
        // What was answered or waits for others does not push out what needs the person, unless they go down to it.
        let needs = |line: &Line| matches!(line, Line::Entry(at) if entries[*at].rank < 3);
        let end = lines.iter().rposition(needs).map_or(0, |at| at + 1);
        let least = (chosen + 1).saturating_sub(room);
        // Further down, where nothing needs the person any more, the chosen one gets back to the middle step by step.
        first = (least + least.saturating_sub(end))
            .max(end.saturating_sub(room))
            .min(chosen.saturating_sub(room / 2))
            .min(lines.len() - room)
            .max(least);
        // The first line is for a title. If nothing of its section would be below it, the next section begins there.
        if matches!(lines[first + 1], Line::Blank) {
            first += 1;
        }
        if matches!(lines[first], Line::Blank) {
            first += 1;
        }
        if let Line::Entry(at) = lines[first] {
            lines[first] = Line::Title(title(entries[at].rank));
        }
    }
    let shown = &lines[first..lines.len().min(first + room)];
    for (line, y) in shown.iter().zip(place.y..) {
        match line {
            Line::Blank => {}
            Line::Title(title) => drop(grid.put(place.x + 1, y, title, Style::bold(INK))),
            Line::Entry(at) => {
                put_entry(grid, &entries[*at], (place.x, y), place.width, now, reader)
            }
        }
    }
    if is_cut {
        let mut there = shown.iter().filter_map(|line| match line {
            Line::Entry(at) => Some(*at),
            _ => None,
        });
        let above = there.next().unwrap_or(0);
        let below = entries.len() - 1 - there.next_back().unwrap_or(above);
        let text = match (above, below) {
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
    let name = entry.label(room.saturating_sub(x + 1 + columns(mark)));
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
    let held = match &reader.mode {
        Mode::Write(held, _) if held.is_gone => Some(held.entry()),
        _ => None,
    };
    let entry = held.as_ref().or(entries.get(reader.at))?;
    let rows = pages(entry, place.width, now, reader.reading());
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

/// Show the view until the person leaves. `local` is the time where the person is, as `YYYY-MM-DD hh:mm:ss`. Without
/// `answering`, nothing can be answered, because an agent has opened this terminal. With `sandbox`, the first line says
/// that these are not the person's queues.
pub fn run(
    eyes: Vec<Eye>,
    sandbox: bool,
    local: fn(i64) -> String,
    show_diff: ShowDiff,
    answering: Option<Answering>,
) -> Result<End, String> {
    let mut source = Source::open(From::Looks(eyes))?;
    let end = show(&mut source, sandbox, local, show_diff, answering)?;
    match source.broken {
        Some(why) if end == End::Left => Err(format!("inbox could not look any more: {why}")),
        _ => Ok(end),
    }
}

fn show(
    source: &mut Source,
    sandbox: bool,
    local: fn(i64) -> String,
    show_diff: ShowDiff,
    answering: Option<Answering>,
) -> Result<End, String> {
    let env = |name: &str| std::env::var(name).ok();
    let mut screen = Screen::open(INPUT, OUTPUT, Depth::of(env).in_scheme())?;
    let signs = super::signs(&mut screen, false, env);
    let mut reader = Reader {
        can_answer: answering.is_some(),
        ..Reader::default()
    };
    // Since when the person sees what the keys are for now. `None` if that is not on the screen yet
    let mut seen_since = Some(Instant::now());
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
            sandbox,
        };
        if screen.show(draw(&objects, &look, &mut reader)).is_err() {
            return Ok(why_gone(&screen));
        }
        let since = *seen_since.get_or_insert_with(Instant::now);
        // Nothing moves here, so a picture each second is enough, a bit after the looks at the queues. Keys come at once.
        let wait = until_the_next_second() + Duration::from_millis(150);
        let keys = screen.keys(wait.as_millis() as u64);
        if screen.is_told_to_end() {
            return Ok(End::Signal);
        }
        let Some(mut keys) = keys else {
            return Ok(End::Left);
        };
        let is_early = since.elapsed() < GUARD;
        // A paste without marks can come in pieces, and one can end at the end of a line.
        while matches!(reader.mode, Mode::Write(..)) && keys.last() == Some(&Key::Enter) {
            match screen.keys(PIECE) {
                Some(more) if more.is_empty() => break,
                Some(more) => keys.extend(more),
                None => return Ok(End::Left),
            }
        }
        // Ctrl-L, as elsewhere: something has written over the view. It has nothing to do with the other keys.
        let before = keys.len();
        keys.retain(|key| *key != Key::Char('\u{c}'));
        if keys.len() < before {
            screen.forget();
        }
        if is_early && matches!(reader.mode, Mode::Ask(..)) {
            keys.retain(|key| *key == Key::Char('\u{3}'));
        }
        let names = queue_names(&objects);
        let entries = reader.divide(entries(&objects, &names));
        // A person presses enter alone. Together with something else, it is from a paste.
        let may_send = keys.len() == 1 && !is_early;
        for key in keys {
            let mode = mem::discriminant(&reader.mode);
            match reader.press(key, &entries, may_send) {
                Act::Nothing => {}
                Act::Leave => return Ok(End::Left),
                // The other keys were typed for the list before.
                Act::Again => break,
                Act::Diff => {
                    let chosen = entries.shown.get(reader.at);
                    if let Some((dir, between)) = chosen.and_then(|entry| diff(entry.value)) {
                        let lent = screen.lend(|| show_diff(Path::new(dir), between));
                        if lent.is_err() {
                            return Ok(why_gone(&screen));
                        }
                        // If there is something new since the last picture, that is not what they have looked for.
                        reader.read_again(entries.shown.get(reader.at));
                        // The other keys are from before the diff.
                        break;
                    }
                }
                Act::Give(back) => {
                    if let Some(answering) = answering {
                        reader.give(&entries.shown, back, answering.give);
                    }
                    // After a refusal, an enter that was already on its way must not send.
                    seen_since = None;
                    break;
                }
                Act::Edit => {
                    let (Mode::Write(held, field), Some(answering)) = (&reader.mode, answering)
                    else {
                        break;
                    };
                    let mut written = Ok(field.text());
                    let lent = screen.lend(|| {
                        written = (answering.edit)(&held.value, &field.text());
                        None
                    });
                    if lent.is_err() {
                        return Ok(why_gone(&screen));
                    }
                    reader.take_text(written);
                    seen_since = None;
                    break;
                }
            }
            // The rest was typed for what was there before, or is from a paste.
            if mem::discriminant(&reader.mode) != mode {
                seen_since = None;
                break;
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
    let entries = Reader::default().divide(entries(objects, &names));
    let problems = problems(objects, &names, now);
    let mut lines = vec![how_many(&entries, &problems, false, usize::MAX)];
    lines.extend(problems.into_iter().map(|(text, _)| format!("! {text}")));
    for entry in &entries.shown {
        lines.extend([String::new(), "-".repeat(40)]);
        // Whoever reads this breaks the lines, and an address stays in one piece.
        for row in pages(entry, usize::MAX, now, Reading::Printed) {
            let mut line = String::new();
            for piece in row {
                line += &" ".repeat(piece.x.saturating_sub(columns(&line)));
                line += &piece.text;
            }
            lines.push(line);
        }
    }
    // There is no key here that shows them.
    if !entries.hidden.is_empty() {
        lines.extend([
            String::new(),
            "-".repeat(40),
            "Not yours at the moment:".into(),
        ]);
    }
    for entry in &entries.hidden {
        let mut line = entry.name.clone();
        if !entry.title().is_empty() {
            line += &format!(" \"{}\"", entry.title());
        }
        let next = &entry.value["next"];
        line += &format!(" · {}: {}", entry.kind(), text_of(next, "text"));
        if let Some(url) = next["url"].as_str() {
            line += &format!(" · {url}");
        }
        lines.push(line);
    }
    let lines = lines.iter().map(|line| harmless(line).collect::<String>());
    lines.map(|line| line + "\n").collect()
}

#[cfg(test)]
mod tests;
