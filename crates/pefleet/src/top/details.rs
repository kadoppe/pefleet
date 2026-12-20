//! What is open over the view: everything about one goal, or the help.

use serde_json::Value;

use super::choice::Page;
use super::full::{AMBER, Area, CYAN, DIM, GREEN, INK, Look, MID, PINK, RED, SMALLEST, ago, panel};
use super::object::{self, Steps, at_dialog, holds_up, list, number, text, words};
use super::panels::{doing, needs_of, stillness};
use super::rows::{Place, Row, clear, keys, piece, put, wrap};
use super::small::{DIFF, KEYS, mark};
use crate::screen::{Color, Grid, Style, columns};

/// Where the texts begin, after what they are about
const TEXT: usize = 10;

/// The widest that the box in the full view gets. Longer lines are hard to read.
const WIDEST: usize = 104;

/// Put a goal or the help over what is in the grid: in a box if there is room around it, otherwise on all of it.
pub fn over(grid: &mut Grid, object: &Value, look: &Look, page: &Page) {
    let (width, height) = (grid.width, grid.height);
    let rows = |width: usize, height: usize| match page {
        Page::Goal(goal) => of_goal(object, look, goal, width, height),
        _ => help(look),
    };
    let rows = |width, height| fitting(rows(width, height), height);
    let title = match page {
        Page::Goal(_) => "GOAL",
        _ => "HELP",
    };
    let has_diff = match page {
        Page::Goal(name) => object::goal(object, name).and_then(object::diff).is_some(),
        _ => false,
    };
    if width < SMALLEST.0 || height < SMALLEST.1 {
        let place = Place {
            x: 0,
            y: 0,
            width,
            height,
        };
        clear(grid, place);
        let room = height - 1;
        put(
            grid,
            look,
            &rows(width, room),
            Place {
                height: room,
                ..place
            },
        );
        let first = [("esc", "back"), DIFF];
        let first = &first[..if has_diff { 2 } else { 1 }];
        keys(grid, height - 1, &[first, &KEYS[2..]].concat());
        return;
    }
    let wide = (width - 8).min(WIDEST);
    // One column more on the right, so that nothing touches the edge
    let rows = rows(wide - 3, height - 8);
    let high = (rows.len() + 2).min(height - 6);
    let area = Area {
        x: (width - wide) / 2,
        y: (height - high) / 2,
        width: wide,
        height: high,
    };
    let around = Place {
        x: area.x - 1,
        y: area.y,
        width: wide + 2,
        height: high,
    };
    clear(grid, around);
    let right = if has_diff {
        "d diff   esc back"
    } else {
        "esc back"
    };
    panel(grid, look, area, (title, CYAN), right, 0.5);
    let inside = Place {
        x: area.x + 1,
        y: area.y + 1,
        width: wide - 3,
        height: high - 2,
    };
    put(grid, look, &rows, inside);
}

/// As many rows as there is room for. If that is not all, the last one says so.
fn fitting(mut rows: Vec<Row>, height: usize) -> Vec<Row> {
    if rows.len() > height {
        let shown = height.saturating_sub(1);
        let more = format!("{} more lines need a higher terminal", rows.len() - shown);
        rows.truncate(shown);
        rows.push(vec![piece(1, more, AMBER)]);
    }
    rows
}

/// A command in lines of this width, which a shell takes as one. A line that goes on ends with `\`, and only between
/// two words, because a word can have quotes. One that is too long for a line is taken apart all the same.
fn wrap_command(command: &str, width: usize) -> Vec<String> {
    let (mut words, mut word) = (Vec::new(), String::new());
    let (mut quote, mut escaped) = (None, false);
    for ch in command.chars() {
        match ch {
            _ if escaped => escaped = false,
            '\\' if quote != Some('\'') => escaped = true,
            _ if quote == Some(ch) => quote = None,
            '\'' | '"' if quote.is_none() => quote = Some(ch),
            ' ' if quote.is_none() => {
                words.push(std::mem::take(&mut word));
                continue;
            }
            _ => {}
        }
        word.push(ch);
    }
    words.push(word);

    let width = width.max(3);
    let (count, mut lines, mut line) = (words.len(), Vec::new(), String::new());
    for (n, word) in words.into_iter().enumerate() {
        let end = if n + 1 < count { 2 } else { 0 };
        if n > 0 && columns(&line) + 1 + columns(&word) + end > width {
            lines.push(format!("{line} \\"));
            line.clear();
        } else if n > 0 {
            line.push(' ');
        }
        for ch in word.chars() {
            if columns(&line) + crate::screen::width(ch) + end > width {
                lines.push(std::mem::take(&mut line));
            }
            line.push(ch);
        }
    }
    lines.push(line);
    lines
}

/// A duration with its seconds, such as `16m58s`, `1h05m` or `3d04h`
fn long(secs: i64) -> String {
    match secs.max(0) {
        secs @ 0..60 => format!("{secs}s"),
        secs @ 60..3600 => format!("{}m{:02}s", secs / 60, secs % 60),
        secs @ 3600..86400 => format!("{}h{:02}m", secs / 3600, secs % 3600 / 60),
        secs => format!("{}d{:02}h", secs / 86400, secs % 86400 / 3600),
    }
}

/// The number of a place, such as `1st` or `12th`
fn nth(place: i64) -> String {
    let end = match (place % 100, place % 10) {
        (11..=13, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    };
    format!("{place}{end}")
}

/// What a person can copy into a shell for a program with its arguments
fn typed(words: &[&str]) -> String {
    let quoted = words.iter().map(|word| {
        let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+@%:,".contains(c);
        if !word.is_empty() && word.chars().all(plain) {
            return word.to_string();
        }
        format!("'{}'", word.replace('\'', r"'\''"))
    });
    quoted.collect::<Vec<_>>().join(" ")
}

/// How a goal is, in a word or two
fn state(goal: &Value) -> (&str, Color) {
    match text(goal, "status") {
        _ if at_dialog(goal) => ("at a dialog", AMBER),
        _ if text(goal, "busy_with") == "errand" => ("on an errand", CYAN),
        "launching" => ("starting", CYAN),
        "gate" => ("at a gate", PINK),
        "park" => ("parked", RED),
        "pending" => ("not started", DIM),
        "waiting" => ("waiting", AMBER),
        "done" => ("done", GREEN),
        other => (other, CYAN),
    }
}

fn about(title: &str, lines: Vec<String>, color: Color) -> Vec<Row> {
    let lines = lines.into_iter().enumerate();
    lines
        .map(|(n, line)| {
            let mut row = Row::new();
            if n == 0 {
                row.push(piece(1, title, Style::bold(MID)));
            }
            row.push(piece(TEXT, line, color));
            row
        })
        .collect()
}

fn of_goal(object: &Value, look: &Look, name: &str, width: usize, height: usize) -> Vec<Row> {
    let clock: String = look.time(look.now).chars().take(5).collect();
    let clock = piece(width.saturating_sub(5), clock, Style::bold(INK));
    let Some(goal) = object::goal(object, name) else {
        let name = piece(1, name, Style::bold(INK));
        let gone = piece(name.end() + 3, "is not in the queue any more", MID);
        return vec![vec![name, gone, clock]];
    };
    let steps = Steps::of(object);
    let room = width.saturating_sub(TEXT);
    let wrapped = |text: &str| wrap(text, room);

    let (how, color) = state(goal);
    let since = match text(goal, "status") {
        "done" => number(goal, "done_at"),
        _ => number(&goal["needs_person"], "since").or(number(goal, "since")),
    };
    let since = since.map_or(String::new(), |since| format!(" {}", ago(look.now - since)));
    let all = list(goal, "steps");
    let current = all.iter().position(|step| step["name"] == goal["step"]);
    let mut first = vec![piece(1, name, Style::bold(INK))];
    first.push(piece(first[0].end() + 3, format!("{how}{since}"), color));
    if let Some(current) = current {
        let step = text(goal, "step");
        let step = format!("{step}, step {} of {}", current + 1, all.len());
        let step = piece(first[1].end() + 3, step, MID);
        if step.end() < clock.x {
            first.push(step);
        }
    }
    first.push(clock);

    let need = needs_of(object, true)
        .into_iter()
        .find(|need| need.goal.is_some_and(|goal| text(goal, "goal") == name));
    let mut why = need.map_or(Vec::new(), |need| wrapped(&need.why));

    let mut rest = Vec::new();
    if let Some(theme) = goal["theme"].as_str() {
        let place = number(goal, "focus_place").map(nth);
        let place = place.map_or(String::new(), |nth| format!(", {nth} in focus"));
        rest.extend(about("THEME", vec![format!("{theme}{place}")], INK));
    }
    let waits = list(goal, "waits_for").iter().map(|wait| {
        let goals = words(wait, "goals").join(", ");
        let resource = text(wait, "resource");
        match (text(wait, "kind"), wait["step"].as_str()) {
            ("after", Some(step)) => format!("{goals}, to come to {step}"),
            ("after", None) => goals,
            ("resource", _) => format!("{resource}, which {goals} has"),
            ("turn", _) => format!("{resource}, behind {goals}"),
            ("slot" | "check", _) => format!("a {}", text(wait, "kind")),
            ("usage_limit", _) => "the end of the usage limit".into(),
            ("disk", _) => "room on the disk".into(),
            (other, _) => other.into(),
        }
    });
    let waits: Vec<String> = waits.collect();
    if !waits.is_empty() {
        rest.extend(about("WAITS", wrapped(&waits.join("; ")), AMBER));
    }
    let (tool, what) = doing(goal);
    if !tool.is_empty() {
        let still = stillness(object, goal, look.now);
        let still = still.map_or(String::new(), |still| format!(" ({still})"));
        rest.extend(about(
            "DOES",
            wrapped(&format!("{tool} {what}{still}")),
            INK,
        ));
    }
    if let Some(limit) = goal["usage_limit"]["text"].as_str() {
        rest.extend(about("LIMIT", wrapped(limit), AMBER));
    }
    if holds_up(goal) > 0 {
        rest.extend(about(
            "HOLDS UP",
            vec![some_of(&words(goal, "holds_up"), room)],
            INK,
        ));
    }
    let table = times(goal, &steps);
    let mut last = Vec::new();
    for command in words(goal, "commands") {
        let title = if last.is_empty() { "TYPE" } else { "" };
        last.extend(about(title, wrap_command(command, room), GREEN));
    }
    let worker = &goal["worker"];
    if let Some(command) = worker["look"].as_str() {
        last.extend(about("LOOK", wrap_command(command, room), INK));
    } else if !worker.is_null() {
        let place = format!("{} in {}", text(worker, "name"), text(worker, "terminal"));
        last.extend(about("LOOK", wrapped(&place), INK));
    }
    let diff = words(goal, "diff");
    if !diff.is_empty() {
        last.extend(about("DIFF", wrap_command(&typed(&diff), room), INK));
    }

    // What to type comes first when it gets tight, then why. The times go before both.
    let others = 1 + rest.len() + last.len();
    let table_end = table.iter().flatten().map(|piece| piece.end()).max();
    let has_table = table_end.is_none_or(|end| end <= width)
        && others + table.len() + why.len().min(2) <= height;
    let others = others + if has_table { table.len() } else { 0 };
    let most = height.saturating_sub(others).max(2);
    if why.len() > most {
        why.truncate(most);
        let end = &mut why[most - 1];
        while columns(end) + 4 > room && end.pop().is_some() {}
        end.push_str(" ...");
    }
    let mut rows = vec![first];
    rows.extend(about("WHY", why, INK));
    rows.extend(rest);
    if has_table {
        rows.extend(table);
    }
    rows.extend(last);

    // Keep the commands and the reason in view even with a long link.
    if rows.len() == height {
        return rows;
    }
    let link = text(&goal["next_move"], "url");
    let branch = text(goal, "branch");
    if !link.is_empty() {
        rows.extend(about("LINK", wrapped(link), INK));
    } else if !branch.is_empty()
        && !diff
            .last()
            .is_some_and(|range| range.ends_with(&format!("...{branch}")))
    {
        rows.extend(about("BRANCH", wrapped(branch), INK));
    }
    let lines = recent(object, name)
        .into_iter()
        .flat_map(|line| wrapped(&line))
        .collect();
    rows.extend(about("RECENT", lines, MID));
    rows
}

/// The latest of each kind on the wire, newest first. A removed goal may have had the same name.
fn recent(object: &Value, name: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut seen = Vec::new();
    for event in list(object, "wire")
        .iter()
        .rev()
        .filter(|event| text(event, "goal") == name)
    {
        let step = text(event, "step");
        let (kind, line) = match text(event, "event") {
            "remove" | "reset" => break,
            // On a done goal the return can name the last step instead of the gate.
            "return" => ("errand", "returned from errand".into()),
            _ if step.is_empty() => continue,
            "fix" => ("check", format!("check asked for a fix at {step}")),
            "reject" => ("reject", format!("sent back to {step}")),
            "errand" => ("errand", format!("started errand at {step}")),
            _ => continue,
        };
        if !seen.contains(&kind) {
            seen.push(kind);
            lines.push(line);
        }
    }
    lines
}

/// As many names as fit into a line, and the number of the others
fn some_of(names: &[&str], room: usize) -> String {
    let mut line = String::new();
    for (n, name) in names.iter().enumerate() {
        let between = if n == 0 { "" } else { "  " };
        // Behind the last name there has to be room for the number.
        let left = names.len() - n - 1;
        let number = if left > 0 {
            3 + left.to_string().len()
        } else {
            0
        };
        if n > 0 && columns(&line) + 2 + columns(name) + number > room {
            return format!("{line}{between}+{}", names.len() - n);
        }
        line.push_str(between);
        line.push_str(name);
    }
    line
}

/// How often the goal came to each step, and for how long it was there
fn times(goal: &Value, steps: &Steps) -> Vec<Row> {
    let all = list(&goal["times"], "steps");
    if all.is_empty() {
        return Vec::new();
    }
    let on_errand = all.iter().any(|step| number(step, "errand") > Some(0));
    let kinds = ["working", "waiting", "parked", "gate", "errand"];
    let kinds = &kinds[..if on_errand { 5 } else { 4 }];
    let right = |end: usize, text: String, color: Color| piece(end - columns(&text), text, color);
    let ends = (30..).step_by(10);
    let mut head = vec![right(20, "visits".into(), DIM)];
    let titles = kinds.iter().zip(ends.clone());
    head.extend(titles.map(|(kind, end)| right(end, kind.to_string(), DIM)));
    let mut rows = vec![head];
    for step in all {
        let name = text(step, "step");
        let place = list(goal, "steps")
            .iter()
            .position(|step| text(step, "name") == name);
        let mut row = Vec::new();
        if let Some(place) = place {
            let (mark, color) = mark(goal, steps, place);
            row.push(piece(2, mark, color));
        }
        row.push(piece(4, super::rows::cut(name, 13), INK));
        let visits = number(step, "visits").unwrap_or(0);
        row.push(right(20, visits.to_string(), MID));
        for (kind, end) in kinds.iter().zip(ends.clone()) {
            let secs = number(step, kind).unwrap_or(0);
            let secs = if secs > 0 { long(secs) } else { "-".into() };
            row.push(right(end, secs, MID));
        }
        rows.push(row);
    }
    rows
}

fn help(look: &Look) -> Vec<Row> {
    let is_full = look.size.0 >= SMALLEST.0 && look.size.1 >= SMALLEST.1;
    let line = |key: &str, what: &str, full_only: bool| {
        (is_full || !full_only)
            .then(|| vec![piece(1, key, Style::bold(GREEN)), piece(TEXT, what, INK)])
    };
    let lines = [
        line(
            "↑↓",
            "select a goal, or +3 for those that have no room",
            false,
        ),
        line("enter", "open it", false),
        line("esc", "back", false),
        line("d", "what the goal has changed, in the pager of git", false),
        line("t T", "a longer or a shorter time in TRACE and FLOW", true),
        line("m", "stop what only decorates, or let it move again", true),
        line("tab", "the next queue alone, or all again", false).filter(|_| look.many),
        line("Ctrl-L", "draw everything again", false),
        line("?", "this help", false),
        line("q", "quit", false),
    ];
    let mut rows: Vec<Row> = lines.into_iter().flatten().collect();
    rows.push(Vec::new());
    let marks = [
        ("●", GREEN, "a step that is over"),
        ("◐", CYAN, "the worker is at this step"),
        ("○", DIM, "a step that comes later, or waits for its turn"),
        (
            "◆",
            PINK,
            "a gate that needs you. One that comes later is ◇",
        ),
        ("?", AMBER, "the worker asks something in its terminal"),
        ("!", RED, "parked"),
    ];
    rows.extend(
        marks.map(|(mark, color, what)| vec![piece(1, mark, color), piece(TEXT, what, INK)]),
    );
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_in_several_lines_is_still_one() {
        let command = r"git -C '/a  b/it'\''s c' diff main...x";
        assert_eq!(wrap_command(command, 80), [command]);
        assert_eq!(
            wrap_command(command, 26),
            [r"git -C '/a  b/it'\''s c' \", "diff main...x"]
        );
        // A word that is longer than a line
        assert_eq!(wrap_command("a bcdefgh i", 6), ["a \\", "bcde", "fgh i"]);
    }

    #[test]
    fn a_command_can_be_typed_as_it_is() {
        let words = ["git", "-C", "/a b/it's", "diff", "main...x"];
        assert_eq!(typed(&words), r"git -C '/a b/it'\''s' diff main...x");
    }

    #[test]
    fn durations_have_their_seconds_as_long_as_these_matter() {
        let all = [9, 171, 1018, 3900, 273_600].map(long);
        assert_eq!(all, ["9s", "2m51s", "16m58s", "1h05m", "3d04h"]);
    }
}
