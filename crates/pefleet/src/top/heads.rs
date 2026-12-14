//! Several queues in the first line: for each its slots, or what is wrong with it.

use serde_json::Value;

use super::full::{AMBER, CYAN, Look, MID, RED, ago};
use super::object::{list, number, text};
use crate::screen::{Grid, Style, columns, cut};

/// From this age on, in seconds, an object looks as if nobody made it anew.
const OLD: i64 = 15;

/// Returns the column after them. Those that do not fit are only a number.
pub fn draw(grid: &mut Grid, queues: &[Value], look: &Look, mut x: usize) -> usize {
    if queues.is_empty() {
        return grid.put(x, 0, "no queue has a daemon or an open goal", MID) + 2;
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
    let slots = &queue["slots"];
    let jam = &queue["bottleneck"];
    if !queue["queue"]["problem"].is_null() {
        parts.push(("UNREADABLE".into(), Style::bold(RED)));
    } else if queue["daemon"].is_null() {
        parts.push(("NO DAEMON".into(), Style::bold(RED)));
    } else {
        let count = |key| number(slots, key).unwrap_or(0);
        let mut text = format!("{}/{}", count("taken"), count("limit"));
        let is_short = super::object::text(jam, "kind") == "slot";
        if is_short {
            text += &format!(" {} wait", list(jam, "goals").len());
        }
        parts.push((text, Style::bold(if is_short { AMBER } else { CYAN })));
    }
    // Behind the newest of them. How old that one is stands at the end of the line.
    let age = number(queue, "as_of").map_or(0, |at| look.now - at);
    if age > OLD {
        parts.push((format!("{} ago", ago(age + look.age.max(0))), AMBER.into()));
    }
    parts
}
