//! `focus`: which themes go first

use pefleet_kernel::text::visible;
use pefleet_kernel::themes::ThemeGoals;
use pefleet_kernel::{Event, Queue};

use crate::engine::{Engine, complain, say};
use crate::list::align;
use crate::options::{Done, failure, finish, need_queue, separated, told};

const USAGE: &str = "usage: focus [THEME,THEME... | --off]";

/// Without a list, this only reads. What a new one means for the goals is said by the kernel.
pub fn run(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let themes = match words {
        [] => return show(engine),
        ["--off"] => Vec::new(),
        [list] if !list.starts_with('-') => separated(list).into_iter().map(String::from).collect(),
        _ => return told(USAGE),
    };
    // Only --off takes the focus away, and not a variable that is empty by mistake.
    if themes.is_empty() && words != ["--off"] {
        return told(USAGE);
    }
    let event = Event::Focus { themes };
    let settled = engine.settle(&event, &mut |_| Ok(())).map_err(failure)?;
    finish(engine, engine.follow(settled)).map(drop)
}

fn show(engine: &Engine) -> Done {
    let queue = engine.store.read()?;
    say(in_words(&queue).trim_end_matches('\n'));
    if let Some(why) = unreadable(engine, &queue) {
        complain(&why);
    }
    Ok(())
}

/// Why nothing is in focus although the queue has something there, and what helps
pub fn unreadable(engine: &Engine, queue: &Queue) -> Option<String> {
    let why = queue.check_focus().err()?;
    Some(format!(
        "{why}. Until that is repaired, nothing is in focus. {}",
        repair(engine)
    ))
}

pub fn repair(engine: &Engine) -> String {
    let set = engine.settings.command("focus THEME,THEME");
    let off = engine.settings.command("focus --off");
    format!("Set it again with: {set}, or take it away with: {off}")
}

fn in_words(queue: &Queue) -> String {
    let (in_focus, others): (Vec<ThemeGoals>, Vec<ThemeGoals>) = queue
        .themes()
        .into_iter()
        .partition(|entry| entry.place.is_some());
    let rows: Vec<Vec<String>> = in_focus
        .iter()
        .map(|entry| {
            let place = entry.place.unwrap_or_default();
            let theme = entry.theme.as_deref().unwrap_or_default();
            vec![format!("{place}. {theme}"), doing(entry)]
        })
        .collect();
    let mut text = match rows.is_empty() {
        true => "Nothing is in focus\n".to_string(),
        false => align(&rows),
    };
    let others = others.iter().filter_map(|entry| match &entry.theme {
        Some(theme) => Some(format!("{} ({})", visible(theme), open(entry))),
        None if entry.open == 0 => None,
        None => Some(format!("{} without a theme", open(entry))),
    });
    let others: Vec<String> = others.collect();
    if !others.is_empty() {
        text += &format!("Not in focus: {}\n", others.join(", "));
    }
    text
}

fn open(entry: &ThemeGoals) -> String {
    match entry.open {
        0 => "nothing open".into(),
        open => format!("{open} open"),
    }
}

fn doing(entry: &ThemeGoals) -> String {
    let waits = if entry.for_a_person == 1 {
        "waits"
    } else {
        "wait"
    };
    let parts = [
        (entry.not_started, "not started".to_string()),
        (entry.under_way, "under way".into()),
        (entry.for_a_person, format!("{waits} for a person")),
    ];
    let parts = parts.iter().filter(|(count, _)| *count > 0);
    let parts: Vec<String> = parts
        .map(|(count, what)| format!("{count} {what}"))
        .collect();
    match parts.is_empty() {
        true => open(entry),
        false => format!("{}: {}", open(entry), parts.join(", ")),
    }
}
