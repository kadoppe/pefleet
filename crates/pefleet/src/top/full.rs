//! The full view: where everything is. An object, a size and a time go in, and cells come out.

use std::collections::BTreeMap;

use serde_json::Value;

use super::choice::{Choice, Picture, once};
use super::object::{
    Kind, Steps, at_dialog, at_work, done, goals, list, number, text, under_way, waits_elsewhere,
    words,
};
use super::rows::chosen_or;
use super::signs::Signs;
use super::{heads, panels, past, pulse};
use crate::screen::{Color, Grid, Style, columns, mix};

pub const BG: Color = [0x03, 0x08, 0x05];
pub const LINE: Color = [0x15, 0x50, 0x2f];
pub const DIM: Color = [0x2d, 0x7a, 0x4e];
pub const MID: Color = [0x62, 0xb5, 0x87];
pub const INK: Color = [0xd6, 0xff, 0xe6];
pub const GREEN: Color = [0x35, 0xff, 0x8a];
pub const CYAN: Color = [0x2f, 0xe3, 0xd3];
pub const PINK: Color = [0xff, 0x4f, 0x9a];
pub const BLUE: Color = [0x7f, 0xa8, 0xff];
pub const AMBER: Color = [0xff, 0xb0, 0x2e];
pub const RED: Color = [0xff, 0x45, 0x45];
pub const EMBER: Color = [0xff, 0x7a, 0x1a];
/// Goals in line, where they are an area and not a mark
pub const GRAY: Color = [0x3b, 0x5a, 0x48];

pub const SMALLEST: (usize, usize) = (110, 38);

/// The spans of the past: how long, and what they are called
pub const SPANS: [(i64, &str); 5] = [
    (3600, "the last hour"),
    (3 * 3600, "the last 3 hours"),
    (12 * 3600, "the last 12 hours"),
    (24 * 3600, "the last 24 hours"),
    (7 * 86400, "the last 7 days"),
];
pub const FIRST_SPAN: usize = 1;

/// Everything that decides the picture apart from the object
pub struct Look<'a> {
    pub size: (usize, usize),
    /// The time that the object speaks of
    pub now: i64,
    /// How old the object is, in seconds
    pub age: i64,
    /// Seconds since the start, for what is only decoration
    pub clock: f64,
    /// Without decoration
    pub still: bool,
    /// Which of the [`SPANS`]
    pub span: usize,
    /// With 256 colors, a tint behind a panel would be another color.
    pub tint: bool,
    /// The scheme of a terminal has no shades. Between two of its colors is another one, which means something else.
    pub shades: bool,
    /// How often the worker of a goal has written something since the start
    pub turns: &'a BTreeMap<String, usize>,
    /// Can the person choose one of several queues?
    pub many: bool,
    /// `YYYY-MM-DD hh:mm:ss` where the person is
    pub local: fn(i64) -> String,
    /// What the person has chosen
    pub chosen: Option<&'a Choice>,
    /// Without colors, letters say what they would say.
    pub colors: bool,
    /// What the terminal cannot show. Who draws something that another character would not do for has to look at it.
    pub signs: Signs,
    /// Is this only somebody's trial?
    pub sandbox: bool,
}

impl Look<'_> {
    /// The clock for decoration that changes this often in a second. It stands when nothing is to move.
    pub fn flicker(&self, times: f64) -> f64 {
        match self.still {
            true => 0.0,
            false => (self.clock * times).floor() / times,
        }
    }

    /// The color of what is new or current
    pub fn brighter(&self, color: Color, part: f64) -> Color {
        match self.shades {
            true => mix(color, INK, part),
            false => color,
        }
    }

    pub fn local(&self, time: i64) -> String {
        (self.local)(time)
    }

    /// The style of the name of a goal, which can be the chosen one
    pub fn of_goal(&self, goal: &str, style: impl Into<Style>) -> Style {
        match self.chosen {
            Some(Choice::Goal(chosen)) if chosen == goal => block(INK),
            _ => style.into(),
        }
    }

    /// Put the number of goals that do not fit, which can be chosen too.
    pub fn more(
        &self,
        grid: &mut Grid,
        (x, y): (usize, usize),
        (text, color): (&str, Color),
        choice: &Choice,
    ) {
        grid.put(x, y, text, chosen_or(self, choice, color));
    }

    /// `hh:mm:ss`
    pub fn time(&self, time: i64) -> String {
        self.local(time).split_off(11)
    }
}

pub fn color(kind: Kind) -> Color {
    match kind {
        Kind::Last => GREEN,
        Kind::Gate => PINK,
        Kind::Resource => AMBER,
        Kind::First => BLUE,
        Kind::Plain => CYAN,
    }
}

/// A duration in at most five characters, such as `26s`, `4m`, `1h05` or `3d04h`
pub fn ago(secs: i64) -> String {
    match secs.max(0) {
        secs @ 0..60 => format!("{secs}s"),
        secs @ 60..3600 => format!("{}m", secs / 60),
        secs @ 3600..86400 => format!("{}h{:02}", secs / 3600, secs % 3600 / 60),
        secs => format!("{}d{:02}h", secs / 86400, secs % 86400 / 3600),
    }
}

/// Text on a colored block
pub fn block(color: Color) -> Style {
    Style::bold(BG).on(color)
}

/// Where a panel is
#[derive(Clone, Copy)]
pub struct Area {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

impl Area {
    /// The column after the last one inside of the edge
    pub fn right(&self) -> usize {
        self.x + self.width - 1
    }

    /// The line after the last one inside of the edge
    pub fn bottom(&self) -> usize {
        self.y + self.height - 1
    }

    pub fn inside(&self) -> usize {
        self.height - 2
    }
}

/// The edge of a panel with its title, and a remark on the right. `heat` makes it brighter, from 0 to 1.
pub fn panel(
    grid: &mut Grid,
    look: &Look,
    area: Area,
    (title, color): (&str, Color),
    remark: &str,
    heat: f64,
) {
    let edge = match look.shades {
        true => mix(LINE, color, 0.25 + 0.6 * heat),
        false => LINE,
    };
    let (right, bottom) = (area.right(), area.bottom());
    if look.tint {
        let behind = mix(BG, color, 0.035 + 0.02 * heat);
        for y in area.y..=bottom {
            for x in area.x..=right {
                grid.set(x, y, ' ', INK, Some(behind), false);
            }
        }
    }
    for x in area.x + 1..right {
        grid.set(x, area.y, '─', edge, None, false);
        grid.set(x, bottom, '─', edge, None, false);
    }
    for y in area.y + 1..bottom {
        grid.set(area.x, y, '│', edge, None, false);
        grid.set(right, y, '│', edge, None, false);
    }
    for (x, y, corner) in [
        (area.x, area.y, '┏'),
        (right, area.y, '┓'),
        (area.x, bottom, '┗'),
        (right, bottom, '┛'),
    ] {
        grid.set(x, y, corner, color, None, false);
    }
    let x = grid.put(area.x + 2, area.y, "┤", color);
    let x = grid.put(x, area.y, &format!(" {title} "), block(color));
    let x = grid.put(x, area.y, "├", color);
    let long = columns(remark) + 2;
    if !remark.is_empty() && x + long + 2 < right {
        grid.put(right - 1 - long, area.y, &format!(" {remark} "), DIM);
    }
}

/// This needs at least the size [`SMALLEST`].
pub fn draw(object: &Value, look: &Look) -> Picture {
    let (width, height) = look.size;
    let mut grid = Grid::new(width, height, BG);
    let steps = Steps::of(object);
    let Layout {
        pulse,
        upper,
        worker,
    } = layout(object, height);
    head(&mut grid, object, look);
    pulse::draw(&mut grid, object, look, 1, pulse);
    let y = 1 + pulse;
    let line = Area {
        x: 0,
        y,
        width,
        height: 5,
    };
    panels::line(&mut grid, object, look, &steps, line);
    let y = y + 5;
    let left = width * 58 / 100;
    let workers = Area {
        x: 0,
        y,
        width: left,
        height: upper,
    };
    let at_work = panels::workers(&mut grid, object, look, &steps, workers, worker);
    let right = Area {
        x: left + 1,
        width: width - left - 1,
        ..workers
    };
    let needs = panels::needs_height(object, upper);
    let needs = Area {
        height: needs,
        ..right
    };
    let mut choices = panels::needs_you(&mut grid, object, look, needs);
    choices.extend(at_work);
    let queue = Area {
        y: y + needs.height,
        height: upper - needs.height,
        ..right
    };
    choices.extend(panels::queue(&mut grid, object, look, queue));
    let y = y + upper;
    let lower = height - 1 - y;
    let trace = Area {
        y,
        height: lower,
        ..workers
    };
    past::draw(&mut grid, object, look, &steps, trace);
    let wire = Area {
        y,
        height: lower,
        ..right
    };
    panels::wire(&mut grid, object, look, wire);
    keys(&mut grid, look, height - 1);
    Picture {
        grid,
        choices: once(choices),
    }
}

struct Layout {
    /// Lines of the graph at the top
    pulse: usize,
    /// Lines of the workers and of what is next to them
    upper: usize,
    /// Lines for each worker
    worker: usize,
}

/// What gets smaller first when there is not enough room: the line between two workers, their second line, the past,
/// the graph at the top. After that, some workers are only a number.
fn layout(object: &Value, height: usize) -> Layout {
    let limit = number(&object["slots"], "limit").unwrap_or(0);
    let limit = usize::try_from(limit).unwrap_or(0).min(8);
    let workers = at_work(object).len();
    let places = workers.max(limit).max(4);
    // Without the first line, the line of steps, and the last one
    let rest = |pulse: usize| height - pulse - 7;
    for (pulse, worker, least) in [
        (5, 3, rest(5) * 45 / 100),
        (5, 2, rest(5) * 45 / 100),
        (5, 1, rest(5) * 45 / 100),
        (5, 1, 10),
        (3, 1, 10),
    ] {
        let room = rest(pulse) - least;
        // The places of workers that may still come have no claim when it gets tight.
        let wanted = 2 + worker * if worker == 3 { places } else { workers.max(4) };
        if wanted <= room {
            // What is next to the workers may need more than they do.
            let upper = wanted.max(panels::right_height(object).min(rest(pulse) * 55 / 100));
            return Layout {
                pulse,
                upper,
                worker,
            };
        }
    }
    Layout {
        pulse: 3,
        upper: rest(3) - 10,
        worker: 1,
    }
}

/// The name of the queue and its daemon. Returns the column after them.
fn head_of_one(grid: &mut Grid, object: &Value, look: &Look, x: usize) -> usize {
    let queue = &object["queue"];
    let daemon = &object["daemon"];
    let x = grid.put(x, 0, &crate::screen::cut(text(queue, "name"), 20), MID) + 2;
    let end = match daemon.is_null() {
        true => grid.put(x, 0, "○ NO DAEMON", Style::bold(RED)),
        false => {
            let up = number(daemon, "since").map(|since| ago(look.now - since));
            let up = format!("● up {}", up.unwrap_or_default());
            grid.put(x, 0, &up, Style::bold(GREEN))
        }
    };
    end + 2
}

fn head(grid: &mut Grid, object: &Value, look: &Look) {
    let mut x = grid.put(1, 0, "▓▒░", GREEN);
    x = grid.put(x, 0, " pefleet ", block(GREEN));
    if look.sandbox {
        x = grid.put(x, 0, " SANDBOX ", block(AMBER));
    }
    x = grid.put(x, 0, "░▒▓ ", GREEN);
    let several = object["queues"].as_array();
    x = match several {
        Some(queues) => heads::draw(grid, queues, look, x),
        None => head_of_one(grid, object, look, x),
    };

    let count = |states: &[&str]| goals(object, states).len();
    let taken = number(&object["slots"], "taken").unwrap_or(0).max(0) as usize;
    let limit = number(&object["slots"], "limit").unwrap_or(0).max(0) as usize;
    let marks = "▮".repeat(taken.min(12)) + &"▯".repeat(limit.saturating_sub(taken).min(12));
    let jam = &object["bottleneck"];
    let slots_are_short = text(jam, "kind") == "slot";
    let mut slots = format!("{marks} {taken}/{limit}");
    if slots_are_short {
        slots += &format!("  {} wait", list(jam, "goals").len());
    }
    let you = under_way(object);
    let you = you
        .iter()
        .filter(|goal| !goal["needs_person"].is_null() && !waits_elsewhere(goal));
    let on_errand = goals(object, &["done"]);
    let you = you.count() + on_errand.iter().filter(|goal| at_dialog(goal)).count();
    let today = look.time(look.now);
    let part = |at: usize| today.get(at..at + 2).and_then(|n| n.parse::<i64>().ok());
    let passed = [(0, 3600), (3, 60), (6, 1)].map(|(at, secs)| part(at).unwrap_or(0) * secs);
    let midnight = look.now - passed.iter().sum::<i64>();
    let today = done(object).into_iter().filter(|at| *at >= midnight);
    let focus = words(object, "focus").join(", ");
    let mut facts = vec![
        ("slots", slots, if slots_are_short { AMBER } else { CYAN }),
        ("you", you.to_string(), if you > 0 { PINK } else { DIM }),
        ("waiting", count(&["waiting"]).to_string(), AMBER),
        ("next", count(&["pending"]).to_string(), BLUE),
        ("done today", today.count().to_string(), GREEN),
    ];
    if !focus.is_empty() {
        facts.push(("focus", focus, CYAN));
    }

    let time = look.time(look.now);
    let mut end = grid.width - 2 - columns(&time);
    grid.put(end, 0, &time, Style::bold(INK));
    // An object that nobody makes anew must not look as if it were live.
    if look.age > 15 {
        let old = format!("as it was {} ago", ago(look.age));
        end -= columns(&old) + 2;
        grid.put(end, 0, &old, AMBER);
    }
    // Several queues have said it already, each for itself.
    let facts = facts.into_iter().skip(usize::from(several.is_some()));
    for (name, value, color) in facts {
        if x + columns(name) + columns(&value) + 4 > end {
            break;
        }
        x = grid.put(x, 0, "│ ", LINE);
        x = grid.put(x, 0, &format!("{name} "), DIM);
        x = grid.put(x, 0, &value, Style::bold(color)) + 1;
    }
    let counts = super::object::numbers(&object["pulse"], "counts");
    let every = number(&object["pulse"], "every").unwrap_or(5).max(1);
    let minute = counts.iter().rev().take((60 / every).max(1) as usize);
    let minute = format!("{} records in the last minute", minute.sum::<f64>() as u64);
    if x + columns(&minute) + 2 < end {
        grid.put(end - columns(&minute) - 2, 0, &minute, DIM);
    }
}

fn keys(grid: &mut Grid, look: &Look, y: usize) {
    let mut x = 1;
    let movement = if look.still { "move" } else { "hold still" };
    for (key, what) in [
        ("↑↓", "select"),
        ("enter", "open"),
        ("d", "diff"),
        ("t", "longer"),
        ("T", "shorter"),
        ("m", movement),
        ("tab", "queue"),
        ("?", "help"),
        ("q", "quit"),
    ] {
        if key == "tab" && !look.many {
            continue;
        }
        x = grid.put(x, y, &format!("[{key}]"), Style::bold(GREEN));
        x = grid.put(x, y, &format!(" {what}  "), DIM);
    }
}
