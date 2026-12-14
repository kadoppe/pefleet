//! Several queues in the first line: for each its slots, or what is wrong with it.

use serde_json::Value;

use super::full::{AMBER, CYAN, Look, MID, RED, ago};
use super::object::{is_damaged, list, number, text};
use crate::screen::{Color, Grid, Style, columns, cut};

/// From this age on, in seconds, an object looks as if nobody made it anew.
const OLD: i64 = 15;

/// What there is to say without any queue
pub const NOTHING: &str = "no queue has a daemon or an open goal";

/// Returns the column after them. Those that do not fit are only a number.
pub fn draw(grid: &mut Grid, queues: &[Value], look: &Look, mut x: usize) -> usize {
    if queues.is_empty() {
        return grid.put(x, 0, NOTHING, MID) + 2;
    }
    // The time, how old it all is if that is said, and how many queues are missing
    let old = match look.age > OLD {
        true => columns(&format!("as it was {} ago", ago(look.age))) + 2,
        false => 0,
    };
    let end = grid.width.saturating_sub(16 + old);
    for (queue, n) in queues.iter().zip(0..) {
        let parts = about(queue, look);
        let wide: usize = parts.iter().map(|(text, _)| columns(text) + 1).sum();
        if x + wide > end {
            return grid.put(x, 0, &format!("+{}", queues.len() - n), MID) + 2;
        }
        for (text, style) in parts {
            x = grid.put(x, 0, &text, style) + 1;
        }
        x += 1;
    }
    x
}

fn about(queue: &Value, look: &Look) -> Vec<(String, Style)> {
    let mut parts = vec![(cut(text(&queue["queue"], "name"), 20), Style::from(MID))];
    let (text, color) = how(queue);
    parts.push((text, Style::bold(color)));
    // Behind the newest of them. How old that one is stands at the end of the line.
    let age = number(queue, "as_of").map_or(0, |at| look.now - at);
    if age > OLD {
        parts.push((format!("{} ago", ago(age + look.age.max(0))), AMBER.into()));
    }
    parts
}

/// The slots of a queue, or what is wrong with it
pub fn how(queue: &Value) -> (String, Color) {
    if is_damaged(queue) {
        return ("DAMAGED".into(), RED);
    }
    if !queue["queue"]["problem"].is_null() {
        return ("UNREADABLE".into(), RED);
    }
    if queue["daemon"].is_null() {
        return ("NO DAEMON".into(), RED);
    }
    let count = |key| number(&queue["slots"], key).unwrap_or(0);
    let slots = format!("{}/{}", count("taken"), count("limit"));
    let jam = &queue["bottleneck"];
    if text(jam, "kind") == "slot" {
        return (format!("{slots} {} wait", list(jam, "goals").len()), AMBER);
    }
    (slots, CYAN)
}
