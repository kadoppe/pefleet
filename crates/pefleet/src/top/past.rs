//! The past: TRACE with a line for each goal, or FLOW with how many goals were where.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::full::{
    Area, BG, BLUE, DIM, GRAY, GREEN, INK, LINE, Look, MID, PINK, RED, SPANS, color, panel,
};
use super::object::{Kind, Steps, done, list, more_for_names, number, text};
use super::panels::bars;
use crate::screen::{Color, Grid, Style, cut, mix};

/// Columns before the time begins: the names, or the legend
const NAMES: usize = 19;

/// From this span on, single goals would be too small.
const FLOW: i64 = 12 * 3600;

/// How a goal was, from the bottom of FLOW to its top
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum State {
    Last,
    Gate,
    Parked,
    Waiting,
    Resource,
    Plain,
    First,
}

impl State {
    const ALL: [State; 7] = [
        State::Last,
        State::Gate,
        State::Parked,
        State::Waiting,
        State::Resource,
        State::Plain,
        State::First,
    ];

    fn of(line: &Value, steps: &Steps) -> State {
        match text(line, "state") {
            "parked" => State::Parked,
            "waiting" => State::Waiting,
            _ => match steps.kind_of_trace(line) {
                Kind::Last => State::Last,
                Kind::Gate => State::Gate,
                Kind::Resource => State::Resource,
                Kind::Plain => State::Plain,
                Kind::First => State::First,
            },
        }
    }

    fn color(self) -> Color {
        match self {
            State::Last => color(Kind::Last),
            State::Gate => color(Kind::Gate),
            State::Parked => RED,
            State::Waiting => GRAY,
            State::Resource => color(Kind::Resource),
            State::Plain => color(Kind::Plain),
            State::First => color(Kind::First),
        }
    }
}

/// The time that the columns stand for
struct Window {
    from: i64,
    to: i64,
    columns: usize,
    /// Before this, nothing is known.
    known: i64,
}

impl Window {
    fn of(object: &Value, look: &Look, columns: usize) -> Window {
        let (span, _) = SPANS[look.span.min(SPANS.len() - 1)];
        // The object may have less than what is to be shown. Both are about what nobody can know from it.
        let read = number(object, "span").map(|span| look.now - span);
        let written = number(object, "history_since").unwrap_or(look.now);
        Window {
            from: look.now - span,
            to: look.now,
            columns,
            known: read.map_or(written, |read| read.max(written)),
        }
    }

    fn secs(&self) -> f64 {
        (self.to - self.from) as f64 / self.columns as f64
    }

    /// The column of a time, with its fraction
    fn column(&self, time: i64) -> f64 {
        (time - self.from) as f64 / self.secs()
    }

    fn is_known(&self, column: usize) -> bool {
        self.column(self.known) < column as f64 + 1.0
    }

    /// The columns that a line of `trace` touches, and how much of each, from 0 to 1
    fn touched(&self, line: &Value) -> impl Iterator<Item = (usize, f64)> + use<> {
        let from = number(line, "from").unwrap_or(self.from).max(self.from);
        let to = number(line, "to").unwrap_or(self.to).min(self.to);
        let (from, to) = (self.column(from), self.column(to));
        let columns = if to > from { self.columns } else { 0 };
        (from as usize..columns)
            .take_while(move |column| (*column as f64) < to)
            .map(move |column| {
                let here = column as f64;
                (column, to.min(here + 1.0) - from.max(here))
            })
    }
}

pub fn draw(grid: &mut Grid, object: &Value, look: &Look, steps: &Steps, area: Area) {
    let (span, name) = SPANS[look.span.min(SPANS.len() - 1)];
    let names = match span < FLOW {
        true => NAMES + more_for_names(object, grid.width),
        false => NAMES,
    };
    let window = Window::of(object, look, area.width - names - 3);
    let title = if span < FLOW { "TRACE" } else { "FLOW" };
    panel(grid, look, area, (title, BLUE), name, 0.0);
    if span < FLOW {
        trace(grid, object, look, steps, (area, names), &window);
    } else {
        flow(grid, object, look, steps, area, &window);
    }
}

/// What stands for a step where there are no colors
fn letter(step: &str) -> char {
    let mut letters = step.chars().filter(char::is_ascii_alphanumeric);
    letters.next().unwrap_or('?')
}

fn trace(
    grid: &mut Grid,
    object: &Value,
    look: &Look,
    steps: &Steps,
    (area, names): (Area, usize),
    window: &Window,
) {
    let mut of_goals: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
    for line in list(object, "trace") {
        let seen = number(line, "to").is_none_or(|to| to > window.from);
        if seen && number(line, "from").is_some_and(|from| from <= window.to) {
            of_goals.entry(text(line, "goal")).or_default().push(line);
        }
    }
    let mut rows: Vec<(bool, i64, &str, Vec<&Value>)> = of_goals
        .into_iter()
        .map(|(goal, lines)| {
            let over = lines.iter().all(|line| number(line, "to").is_some());
            let moves = lines
                .iter()
                .filter_map(|line| number(line, "to").or(number(line, "from")));
            (over, -moves.max().unwrap_or(0), goal, lines)
        })
        .collect();
    rows.sort_by_key(|(over, moved, goal, _)| (*over, *moved, *goal));

    let legend = area.height >= 12;
    let room = area.inside() - usize::from(legend);
    let shown = if rows.len() > room {
        room - 1
    } else {
        rows.len()
    };
    let x = area.x + names;
    for ((over, _, goal, lines), n) in rows.iter().zip(0..shown) {
        let y = area.y + 1 + n;
        grid.put(
            area.x + 2,
            y,
            &cut(goal, names - 3),
            if *over { DIM } else { INK },
        );
        for (column, part) in (0..window.columns).zip(0..) {
            if part * 6 % window.columns < 6 {
                grid.set(x + column, y, '┊', mix(LINE, BG, 0.5), None, false);
            }
        }
        // Each cell shows what the goal did for most of its time.
        let mut cells: Vec<(f64, Option<State>)> = vec![(0.0, None); window.columns];
        // Only for the first letter
        let mut names = vec![""; window.columns];
        for line in lines {
            for (column, part) in window.touched(line) {
                if part >= cells[column].0 {
                    cells[column] = (part, Some(State::of(line, steps)));
                    names[column] = text(line, "step");
                }
            }
            // How it is now has to be seen, even if it began a moment ago.
            if number(line, "to").is_none() {
                cells[window.columns - 1] = (f64::INFINITY, Some(State::of(line, steps)));
                names[window.columns - 1] = text(line, "step");
            }
        }
        // Between two lines that do not meet, the history has a hole.
        let first = cells.iter().position(|(_, state)| state.is_some());
        let last = cells.iter().rposition(|(_, state)| state.is_some());
        for (column, (_, state)) in cells.iter().enumerate() {
            let pale = if *over { 0.55 } else { 0.0 };
            let (ch, color, bold) = match state {
                Some(State::Gate) => ('▒', mix(PINK, BG, pale), true),
                Some(State::Waiting) => ('·', mix(DIM, BG, pale / 2.0), false),
                Some(State::Parked) => ('×', mix(RED, BG, pale), false),
                Some(state) => ('━', mix(state.color(), BG, pale), true),
                None if first.is_some_and(|first| first < column)
                    && last.is_some_and(|last| column < last) =>
                {
                    ('┈', LINE, false)
                }
                None if !window.is_known(column) => ('┈', LINE, false),
                None => continue,
            };
            let begins =
                column == 0 || cells[column - 1].1 != *state || names[column - 1] != names[column];
            let is_at_work = !matches!(state, None | Some(State::Waiting | State::Parked));
            let ch = match !look.colors && begins && is_at_work {
                true => letter(names[column]),
                false => ch,
            };
            grid.set(x + column, y, ch, color, None, bold);
        }
    }
    if rows.is_empty() {
        let text = match window.is_known(window.columns - 1) && window.known < window.to {
            true => "no goal was under way",
            false => "nothing is known yet",
        };
        grid.put(area.x + 2, area.y + 1, text, DIM);
    }
    if shown < rows.len() {
        let more = format!("+{} more", rows.len() - shown);
        grid.put(area.x + 2, area.y + 1 + shown, &more, MID);
    }
    if !legend {
        return;
    }
    let y = area.bottom() - 1;
    let seen: BTreeSet<&str> = list(object, "trace")
        .iter()
        .map(|line| text(line, "step"))
        .collect();
    let end = area.right() - 5;
    let mut left = x;
    for name in steps.names.iter().filter(|name| seen.contains(&name[..])) {
        let kind = steps.kind(name);
        let line = if kind == Kind::Gate { '▒' } else { '━' };
        let first = if look.colors { line } else { letter(name) };
        let mark = format!("{first}{line} ");
        left = entry(grid, (left, y), end, (&mark, color(kind)), name);
    }
    left = entry(grid, (left, y), end, ("·· ", DIM), "waiting");
    entry(grid, (left, y), end, ("×× ", RED), "parked");
    grid.put(x + window.columns - 3, y, "now", MID);
}

/// One entry of a legend, if it fits. Returns where the next one goes.
fn entry(
    grid: &mut Grid,
    (x, y): (usize, usize),
    end: usize,
    (mark, color): (&str, Color),
    name: &str,
) -> usize {
    if x + 3 + crate::screen::columns(name) > end {
        return end;
    }
    let x = grid.put(x, y, mark, Style::bold(color));
    grid.put(x, y, name, DIM) + 2
}

fn flow(grid: &mut Grid, object: &Value, look: &Look, steps: &Steps, area: Area, window: &Window) {
    // The average in each column, so that a short state counts too
    let mut piles = vec![[0.0; State::ALL.len()]; window.columns];
    for line in list(object, "trace") {
        let state = State::of(line, steps);
        for (column, part) in window.touched(line) {
            piles[column][state as usize] += part;
        }
    }
    let x = area.x + NAMES;
    let rows = area.inside() - 2;
    let base = area.y + rows;
    let totals = piles.iter().map(|pile| pile.iter().sum::<f64>());
    let top = totals.fold(4.0, f64::max).ceil();
    let names = |kind: Kind| {
        let names = steps.names.iter().filter(|name| steps.kind(name) == kind);
        names.map(String::as_str).collect::<Vec<_>>().join(", ")
    };
    let name = |state: State| match state {
        State::Last => names(Kind::Last),
        State::Gate => names(Kind::Gate),
        State::Parked => "parked".into(),
        State::Waiting => "waiting".into(),
        State::Resource => names(Kind::Resource),
        State::Plain => names(Kind::Plain),
        State::First => names(Kind::First),
    };
    let letters = State::ALL.map(|state| match state {
        State::Parked => '!',
        State::Waiting => '.',
        _ => letter(&name(state)),
    });
    for (column, pile) in piles.iter().enumerate() {
        // `part` is how high, from 0 to 1.
        let at = |part: f64| -> Option<State> {
            let goals = part * top;
            let mut below = 0.0;
            State::ALL.into_iter().find(|state| {
                below += pile[*state as usize];
                goals < below
            })
        };
        let color = |state: State| mix(state.color(), BG, 0.12);
        for row in 0..rows {
            let (x, y) = (x + column, base - row);
            let half = |half: usize| at((half as f64 + 0.5) / (2 * rows) as f64).map(color);
            let whole = at((row as f64 + 0.5) / rows as f64);
            match whole {
                _ if look.colors && !look.signs.blocks => {
                    half_blocks(grid, (x, y), half(2 * row + 1), half(2 * row));
                }
                Some(state) if look.colors => {
                    grid.set(x, y, ' ', BG, Some(color(state)), false);
                }
                Some(state) => {
                    grid.set(x, y, letters[state as usize], color(state), None, false);
                }
                None => {}
            }
        }
        if !window.is_known(column) {
            grid.set(x + column, base, '┈', LINE, None, false);
        }
    }
    let scale = |grid: &mut Grid, row: usize| {
        let goals = row as f64 / (rows - 1) as f64 * top;
        grid.put(x - 4, base - row, &format!("{goals:>3.0}"), DIM);
    };
    for row in [0, (rows - 1) / 2, rows - 1] {
        scale(grid, row);
    }

    grid.put(area.x + 2, area.y + 1, "goals", DIM);
    let mut y = area.y + 2;
    for state in State::ALL.into_iter().rev() {
        let used = piles.iter().any(|pile| pile[state as usize] > 0.0);
        if used && y < base {
            let (x, color) = (area.x + 2, state.color());
            match (look.colors, look.signs.blocks) {
                (true, false) => grid.set(x, y, '█', color, None, false),
                (true, true) => grid.set(x, y, ' ', BG, Some(color), false),
                (false, _) => grid.set(x, y, letters[state as usize], color, None, false),
            }
            grid.put(area.x + 4, y, &cut(&name(state), NAMES - 9), DIM);
            y += 1;
        }
    }

    let mut bins = vec![0; window.columns];
    for at in done(object) {
        let column = window.column(at).floor();
        if column >= 0.0 && at <= window.to {
            bins[(column as usize).min(window.columns - 1)] += 1;
        }
    }
    let count = format!("done {}", bins.iter().sum::<usize>());
    grid.put(area.x + 2, base + 1, &count, Style::bold(GREEN));
    grid.put(x, base + 1, &bars(&bins), GREEN);

    // Times that are easy to read: every third hour, or the days
    let local = look.local(window.to);
    let minutes: i64 = local[14..16].parse().unwrap_or(0);
    let secs: i64 = local[17..19].parse().unwrap_or(0);
    let mut hour = window.to - minutes * 60 - secs;
    let mut free = window.columns;
    while hour > window.from {
        let local = look.local(hour);
        let days = window.to - window.from > 86400;
        let label = match local[11..13].parse::<u32>().unwrap_or(1) {
            0 if days => &local[5..10],
            n if !days && n % 3 == 0 => &local[11..16],
            _ => "",
        };
        let column = window.column(hour) as usize;
        if !label.is_empty() && column + 1 + label.len() < free {
            grid.put(x + column, base + 2, &format!("╵{label}"), DIM);
            free = column;
        }
        hour -= 3600;
    }
}

/// Two pixels in one cell, the upper one first
fn half_blocks(grid: &mut Grid, (x, y): (usize, usize), up: Option<Color>, down: Option<Color>) {
    match (up, down) {
        (None, None) => {}
        // The background has the color too, so that no font leaves a gap.
        (Some(up), Some(down)) if up == down => grid.set(x, y, '█', up, Some(up), false),
        (Some(up), _) => grid.set(x, y, '▀', up, down, false),
        (None, Some(down)) => grid.set(x, y, '▄', down, None, false),
    }
}
