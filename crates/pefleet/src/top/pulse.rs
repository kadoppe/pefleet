//! The top of the screen: the mark of pefleet, and a graph of how much the workers did.

use serde_json::Value;

use super::full::{BG, DIM, EMBER, GREEN, INK, LINE, Look};
use super::object::{done, number, numbers};
use crate::screen::{Color, Grid, columns, cut, mix};

/// Three lanes side by side, whose tops sweep up. The columns between them keep them apart without color too.
#[rustfmt::skip]
const MARK: [&str; 4] = [
    "     ▂▄    ",
    "    ▅██  ▁▄",
    "▁▅▇ ███ ▅██",
    "███ ███ ███",
];

/// Where the mark begins, in line with the titles of the panels
const LEFT: usize = 3;

/// Where the scale of the graph begins when the mark is there
const SCALE: usize = 16;

/// The columns of the scale, and a free one after it
const WIDE: usize = 9;

/// How many values of the pulse one column of the graph stands for
const VALUES: i64 = 2;

pub fn draw(grid: &mut Grid, object: &Value, look: &Look, y: usize, lines: usize) {
    // The mark has one size, and a free line keeps it apart from the panel below.
    let left = if lines > MARK.len() {
        mark(grid, y);
        SCALE
    } else {
        1
    };
    graph(grid, object, look, (left, y), lines - 1);
}

fn mark(grid: &mut Grid, y: usize) {
    for (line, cells) in MARK.iter().enumerate() {
        for (x, ch) in cells.chars().enumerate().filter(|(_, ch)| *ch != ' ') {
            let color = if x / 4 == 1 { EMBER } else { INK };
            full_or_part(grid, (LEFT + x, y + line), ch, color);
        }
    }
}

/// A full cell has the color behind it too, so that no font leaves a gap to the next one.
fn full_or_part(grid: &mut Grid, (x, y): (usize, usize), ch: char, color: Color) {
    let behind = (ch == '█').then_some(color);
    grid.set(x, y, ch, color, behind, false);
}

/// The records in the minute that ends with each column, the newest last. A column stands for the same time until it
/// leaves the graph, so it changes only while its time is not over. For that, the values have to be for parts of time
/// that begin at a multiple of `every`, and the last one for the part that `now` is in. Both are in seconds.
fn minutes(counts: &[f64], now: i64, every: i64, room: usize) -> Vec<f64> {
    let newest = now.div_euclid(every);
    let last = newest.div_euclid(VALUES);
    let minute = 60 / every;
    let in_column = |column: i64| -> f64 {
        let end = (column + 1) * VALUES;
        let parts = (end - minute..end).filter_map(|part| usize::try_from(newest - part).ok());
        parts.filter_map(|back| counts.iter().rev().nth(back)).sum()
    };
    // Of an older column, only a part of its minute is known.
    let known = newest + 1 - counts.len() as i64 + minute;
    let first = (known + VALUES - 1).div_euclid(VALUES) - 1;
    let first = first.max(last + 1 - room as i64);
    (first..=last).map(in_column).collect()
}

/// The end of the scale: a round number, so that it seldom changes, and with it the height of all columns
fn round_up(most: f64) -> f64 {
    let mut ten = 10.0;
    loop {
        let steps = [1.0, 1.5, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0].map(|step| step * ten);
        match steps.into_iter().find(|step| *step >= most) {
            Some(step) => return step,
            None => ten *= 10.0,
        }
    }
}

/// `lines` is the height of the columns. The line below them says how far back they go, and has a mark for each goal
/// that got done.
fn graph(grid: &mut Grid, object: &Value, look: &Look, (left, y): (usize, usize), lines: usize) {
    let every = number(&object["pulse"], "every").unwrap_or(5);
    // The columns need whole minutes, and at least two values in each.
    if !(1..=30).contains(&every) || 60 % every != 0 {
        return;
    }
    let counts = numbers(&object["pulse"], "counts");
    let minutes = minutes(&counts, look.now, every, grid.width - left - WIDE - 1);
    if minutes.is_empty() {
        return;
    }
    let x = grid.width - 1 - minutes.len();
    let top = round_up(minutes.iter().copied().fold(0.0, f64::max));
    let below = y + lines;

    let mut right = |y: usize, text: &str| {
        let text = cut(text, WIDE - 1);
        grid.put(x - 1 - columns(&text), y, &text, DIM);
    };
    right(y, &top.to_string());
    right(below - 1, "0");
    if lines > 3 {
        right(y + 1, "records");
        right(y + 2, "a minute");
    } else {
        right(below, "rec/min");
    }

    for (column, records) in minutes.iter().enumerate() {
        // In eighths of a line. Any record at all has to be seen.
        let height = match *records {
            0.0 => 0,
            records => ((records / top * (8 * lines) as f64).round() as usize).max(1),
        };
        if height == 0 {
            grid.set(x + column, below - 1, '·', LINE, None, false);
        }
        for line in 0..height.div_ceil(8) {
            let part = (height - 8 * line).min(8);
            let ch = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'][part - 1];
            // Darker towards the bottom, the same in all columns
            let color = mix(
                GREEN,
                BG,
                0.6 * (lines - 1 - line) as f64 / (lines - 1) as f64,
            );
            full_or_part(grid, (x + column, below - 1 - line), ch, color);
        }
    }

    let of_column = every * VALUES;
    let column = |at: i64| {
        let back = look.now.div_euclid(of_column) - at.div_euclid(of_column);
        let back = usize::try_from(back.max(0)).ok()?;
        minutes.len().checked_sub(back + 1)
    };
    for mark in done(object).into_iter().filter_map(column) {
        grid.set(x + mark, below, '▴', EMBER, None, true);
    }
    // The marks come first, and a label only goes where nothing is.
    let mut label = |at: usize, text: &str| -> bool {
        let end = at + columns(text);
        let blank = |at: usize| grid.cell(x + at, below).is_some_and(|cell| cell.ch == ' ');
        let free = end <= minutes.len() && (at.saturating_sub(1)..end).all(blank);
        if free {
            grid.put(x + at, below, text, DIM);
        }
        free
    };
    let long = |at: usize| (minutes.len() - at) as i64 * of_column / 60;
    label(minutes.len().saturating_sub(3), "now");
    (0..minutes.len() / 2).any(|at| label(at, &format!("{}m ago", long(at))));
    for ago in (1..).map(|n| 10 * n).take_while(|ago| *ago < long(0)) {
        let at = minutes.len() - 1 - (ago * 60 / of_column) as usize;
        label(at, &format!("╵{ago}m"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_column_is_the_minute_that_ends_with_it() {
        let mut counts = vec![0.0; 60];
        counts[29] = 3.0;
        counts[59] = 1.0;
        // The last value is for the time from 995 to 999, and so ends the column of 990 to 999.
        let columns = minutes(&counts, 999, 5, 20);
        let mut expected = vec![0.0; 20];
        expected[4..10].fill(3.0);
        expected[19] = 1.0;
        assert_eq!(columns, expected);
        // More room than is known: all columns have a whole minute.
        assert_eq!(minutes(&[1.0; 60], 999, 5, 100), [12.0; 25]);
        assert_eq!(minutes(&[1.0; 60], 994, 5, 100)[..24], [12.0; 24]);
        assert!(minutes(&[], 999, 5, 100).is_empty());
    }

    #[test]
    fn a_column_stays_as_it_is_when_time_goes_on() {
        let mut counts: Vec<f64> = (0..60).map(|n| f64::from(n * 7 % 5)).collect();
        let mut before = minutes(&counts, 999, 5, 20);
        for now in [1004, 1009, 1014, 1019] {
            counts.remove(0);
            counts.push(4.0);
            let after = minutes(&counts, now, 5, 20);
            // A new column comes with every second value. Until then, only the last one grows.
            if now % 10 == 4 {
                assert_eq!(after[..19], before[1..]);
            } else {
                assert_eq!(after[..19], before[..19]);
                assert_eq!(after[19], before[19] + 4.0);
            }
            before = after;
        }
    }

    #[test]
    fn the_scale_ends_with_a_round_number() {
        let ends = [0.0, 10.0, 11.0, 96.0, 150.0, 801.0].map(round_up);
        assert_eq!(ends, [10.0, 10.0, 15.0, 100.0, 150.0, 1000.0]);
    }
}
