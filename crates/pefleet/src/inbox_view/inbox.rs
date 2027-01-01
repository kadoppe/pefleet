//! `inbox`: everything that needs the person, on the whole screen, and all day. On one side is the list, and on the other
//! the whole text of the chosen entry, so that nobody has to press a key to read.
//!
//! The person can answer here. What an answer does is up to the caller: this only knows which keys an entry offers, asks
//! once more, and has a place to write a few lines. The keys are those of vim where one fits.
//!
//! Each queue is an object with `entries`. What is in them comes from the caller, also what goes first. Its last ranks are
//! for what waits for somebody else. The view only counts that until the person wants to see it.

mod entries;
mod picture;
mod reader;
mod selection;

use std::mem;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::object::{diff, text as text_of};
use super::{End, Eye, INPUT, OUTPUT, ShowDiff, Source};
use super::{real_time, until_the_next_second, why_gone};
use crate::screen::{Depth, Key, Screen, columns, harmless};
use entries::{Reading, entries, how_many, pages, problems, queue_names};
use picture::{Look, draw};
// Only the tests name these here.
#[cfg(test)]
use picture::{WIDE, title};
pub use reader::Order;
use reader::{Act, Mode, Reader};

/// How long after a question has appeared no key counts. A text that is pasted or meant for another window can have an
/// enter in it, and that must not answer anything.
const GUARD: Duration = Duration::from_millis(300);
/// How many milliseconds after Enter to listen for the next piece of a paste
const PIECE: u64 = 50;

struct Input {
    keys: Vec<Key>,
    may_send: bool,
    redraw: bool,
}

/// A key that wakes a guarded read may wait in the terminal while we are descheduled.
/// End the guard only after the deadline and an empty poll of the terminal.
fn read_keys(
    until: &mut Option<Instant>,
    now: impl Fn() -> Instant,
    wait: u64,
    mode: &Mode,
    mut read: impl FnMut(u64) -> Option<(Vec<Key>, bool)>,
) -> Option<Input> {
    let early = until.is_some();
    let wait = match *until {
        Some(end) => wait.min(end.saturating_duration_since(now()).as_millis() as u64),
        None => wait,
    };
    let (mut keys, mut partial) = read(wait)?;
    if until.is_some_and(|end| now() >= end) {
        let (pending, incomplete) = read(0)?;
        if pending.is_empty() && !incomplete {
            *until = None;
        } else {
            keys.extend(pending);
        }
    }
    // A paste without marks can come in pieces, and one can end at the end of a line.
    if matches!(mode, Mode::Write(..) | Mode::Ask(..)) && !early {
        while !partial
            && keys.iter().rev().find(|key| **key != Key::Char('\u{c}')) == Some(&Key::Enter)
        {
            let (more, begun) = read(PIECE)?;
            partial = begun;
            if more.is_empty() {
                break;
            }
            keys.extend(more);
        }
    }
    // Ctrl-L asks for a redraw, and does not count as another key.
    let before = keys.len();
    keys.retain(|key| *key != Key::Char('\u{c}'));
    let redraw = keys.len() < before;
    if early && mode.asks() {
        keys.retain(|key| *key == Key::Char('\u{3}'));
    }
    let may_send = keys.len() == 1 && !early && !partial;
    // The last piece can also be just Enter, split from the text before it.
    if matches!(mode, Mode::Write(..)) && !keys.is_empty() {
        *until = (*until).max(Some(now() + Duration::from_millis(PIECE)));
    }
    Some(Input {
        keys,
        may_send,
        redraw,
    })
}

/// What the person has answered
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Say<'a> {
    Land,
    Retry,
    Yes,
    No,
    /// No at a gate, and what has to change
    Reject(&'a str),
    /// From 1 on
    Option(usize),
    Text(&'a str),
    /// For the worker of a goal at a gate, which changes nothing
    Ask(&'a str),
    Back,
}

/// Answers an entry, as it was on the screen. Returns what is kept, which is then in the `answered` of the entry as
/// `given`. The error is for the person, and then nothing was answered.
pub type Give<'a> = &'a dyn Fn(&Value, Say) -> Result<(Value, Option<String>), String>;

/// Lets the person go on with their text about an entry in an editor, while the terminal is lent.
pub type Edit<'a> = &'a dyn Fn(&Value, &str) -> Result<String, String>;

/// Pauses the goal of an entry at its gate, or ends that, at once. Returns what has come of it, for the person.
pub type Pause<'a> = &'a dyn Fn(&Value, bool) -> Result<String, String>;

/// What came of opening a review
pub enum Opened {
    Comparison(Value),
    /// For the person
    Said(String),
    /// The goal was split into these. With why there can be more
    Parts(Vec<String>, Option<String>),
    /// One of older work is open. This is the question whether to end it.
    Older(String),
    /// The tool needs the terminal, so nothing was opened yet.
    NeedsTerminal,
}

/// Opens an entry in the review tool of the person. The last one says whether the terminal is lent to the tool.
pub type Open<'a> = &'a dyn Fn(&Value, &Order, bool) -> Result<Opened, String>;

/// A report for the person and the answers actually recorded, even on partial failure.
pub type Submit<'a> = &'a dyn Fn(&Value) -> Result<(String, Vec<Value>), String>;

/// What the caller does with the answers
#[derive(Clone, Copy)]
pub struct Answering<'a> {
    pub preview_land: &'a dyn Fn(&Value) -> Result<(), String>,
    pub choices: &'a dyn Fn(&Value) -> Result<Value, String>,
    pub submit: Submit<'a>,
    pub give: Give<'a>,
    pub open: Open<'a>,
    pub edit: Edit<'a>,
    pub pause: Pause<'a>,
}

// --- Running ----------------------------------------------------------------------

/// Show the view until the person leaves. `local` is the time where the person is, as `YYYY-MM-DD hh:mm:ss`. Without
/// `answering`, nothing can be answered, because an agent has opened this terminal. With `sandbox`, the first line says
/// that these are not the person's queues.
pub fn run(
    eyes: Vec<Eye>,
    sandbox: bool,
    here: bool,
    local: fn(i64) -> String,
    show_diff: ShowDiff,
    answering: Option<Answering>,
) -> Result<End, String> {
    let mut source = Source::open(eyes);
    let end = show(&mut source, sandbox, here, local, show_diff, answering)?;
    match source.broken {
        Some(why) if end == End::Left => Err(format!("inbox could not look any more: {why}")),
        _ => Ok(end),
    }
}

fn show(
    source: &mut Source,
    sandbox: bool,
    here: bool,
    local: fn(i64) -> String,
    show_diff: ShowDiff,
    answering: Option<Answering>,
) -> Result<End, String> {
    let env = |name: &str| std::env::var(name).ok();
    let mut screen = Screen::open(INPUT, OUTPUT, Depth::of(env).in_scheme())?;
    let signs = super::signs(&mut screen, env);
    let mut reader = Reader {
        can_answer: answering.is_some(),
        ..Reader::default()
    };
    let mut new_mode = false;
    let mut until = Some(Instant::now() + GUARD);
    loop {
        if source.read_again() {
            screen.forget();
        }
        let objects: Vec<&Value> = source.shown().collect();
        let now = real_time();
        let look = Look {
            size: screen.size(),
            now,
            clock: &local(now)[11..16],
            signs,
            sandbox,
            here,
        };
        let choosing = matches!(reader.mode, Mode::Landing(..));
        if screen.show(draw(&objects, &look, &mut reader)).is_err() {
            return Ok(why_gone(&screen));
        }
        if choosing && !matches!(reader.mode, Mode::Landing(..)) {
            new_mode = true;
        }
        if new_mode {
            until = Some(Instant::now() + GUARD);
            new_mode = false;
        }
        // Nothing moves here, so a picture each second is enough, a bit after the looks at the queues. Keys come at once.
        let wait = until_the_next_second() + Duration::from_millis(150);
        let keys = read_keys(
            &mut until,
            Instant::now,
            wait.as_millis() as u64,
            &reader.mode,
            |ms| screen.input_keys(ms),
        );
        if screen.is_told_to_end() {
            return Ok(End::Signal);
        }
        let Some(Input {
            keys,
            may_send,
            redraw,
        }) = keys
        else {
            return Ok(End::Left);
        };
        if redraw {
            screen.forget();
        }
        let names = queue_names(&objects);
        let entries = reader.divide(entries(&objects, &names));
        if let Some(selection) = &mut reader.selection {
            for key in keys {
                if matches!(key, Key::Char('q' | '\u{3}')) {
                    return Ok(End::Left);
                }
                match selection.press(key, may_send && reader.reads) {
                    selection::Action::Stay => continue,
                    selection::Action::Cancel => reader.selection = None,
                    selection::Action::Preview => {}
                    selection::Action::Confirm(chosen) => {
                        if let Some(answering) = answering {
                            let (report, given) = (answering.submit)(&chosen)
                                .unwrap_or_else(|why| (format!("Nothing recorded. {why}"), vec![]));
                            reader.given.extend(given);
                            selection.finish(report);
                        }
                    }
                }
                new_mode = true;
                break;
            }
            continue;
        }
        for key in keys {
            let mode = mem::discriminant(&reader.mode);
            match reader.press(key, &entries, may_send) {
                Act::Nothing => {}
                Act::Leave => return Ok(End::Left),
                // The other keys were typed for the list before.
                Act::Again => break,
                Act::Select => {
                    if let (Some(answering), Some(entry)) =
                        (answering, entries.shown.get(reader.at))
                    {
                        match (answering.choices)(entry.value) {
                            Ok(rows) => reader.selection = Some(selection::Selection::new(rows)),
                            Err(why) => reader.note = Some(why),
                        }
                    }
                    new_mode = true;
                    break;
                }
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
                Act::Review(order) => {
                    let Some(answering) = answering else { break };
                    let mut is_gone = false;
                    reader.review(&entries.shown, order, &mut |entry, order| {
                        let mut came = (answering.open)(entry, order, false);
                        if matches!(came, Ok(Opened::NeedsTerminal)) {
                            let lent = screen.lend(|| {
                                came = (answering.open)(entry, order, true);
                                None
                            });
                            is_gone = lent.is_err();
                        }
                        came
                    });
                    if is_gone {
                        return Ok(why_gone(&screen));
                    }
                    new_mode = true;
                    break;
                }
                Act::PreviewLand => {
                    if let Some(answering) = answering {
                        reader.preview_land(answering.preview_land);
                    }
                    new_mode = true;
                    break;
                }
                Act::Give(back) => {
                    if let Some(answering) = answering {
                        reader.give(&entries, back, answering.give);
                    }
                    // After a refusal, an enter that was already on its way must not send.
                    new_mode = true;
                    break;
                }
                Act::Pause(on) => {
                    let chosen = entries.shown.get(reader.at);
                    if let (Some(answering), Some(entry)) = (answering, chosen) {
                        let said = (answering.pause)(entry.value, on);
                        reader.note = Some(said.unwrap_or_else(|why| why));
                    }
                    new_mode = true;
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
                    new_mode = true;
                    break;
                }
            }
            // The rest was typed for what was there before, or is from a paste.
            if mem::discriminant(&reader.mode) != mode {
                new_mode = true;
                break;
            }
        }
    }
}

/// All entries as text, for whoever has no terminal. Nothing in them can steer the one where this ends up.
pub fn text(eyes: Vec<Eye>) -> Result<String, String> {
    let source = Source::open(eyes);
    let objects: Vec<&Value> = source.shown().collect();
    Ok(in_words(&objects, real_time()))
}

fn in_words(objects: &[&Value], now: i64) -> String {
    let names = queue_names(objects);
    let entries = Reader::default().divide(entries(objects, &names));
    let problems = problems(objects, &names, now);
    let mut lines = vec![how_many(&entries, &problems, false, usize::MAX)];
    lines.extend(problems.into_iter().map(|(text, _)| format!("! {text}")));
    for warning in entries::recoveries(objects) {
        lines.push(format!(
            "! {}. Run pefleet monitor status. {}",
            warning.summary, warning.action
        ));
    }
    lines.extend(entries::inspections(objects, now));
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
        if entry.value["park_follow_up"] == true {
            line.push_str(" · Park follow-up, no new decision");
        } else if entry.value["card"]["wait_only"] == true {
            line.push_str(" · No decision requested");
        }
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
