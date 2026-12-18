//! The small view, for terminals without enough room for the full one: words instead of curves. It moves only when
//! something changes. Also one part alone, for either view.

use serde_json::Value;

use super::choice::{Choice, Part, Picture, once};
use super::full::{
    AMBER, BG, BLUE, CYAN, DIM, GREEN, INK, Look, MID, PINK, RED, SMALLEST, ago, color,
};
use super::heads;
use super::object::{
    Steps, at_dialog, at_work, call, goals, is_damaged, list, number, text, under_way, words,
};
use super::panels::{Need, elsewhere, needs, quiet, stillness, word};
use super::rows::{Piece, Place, Row, cut, keys, piece, put};
use crate::screen::{Color, Grid, Style, columns};

/// Below this, not even the number of each part has room.
pub const LEAST: (usize, usize) = (40, 8);

/// Where the marks of the steps are in the line of a goal, where the name of the step is, and where the time ends
const MARKS: usize = 17;
const STEP: usize = 24;
const TIME: usize = 43;

pub const KEYS: [(&str, &str); 4] = [
    ("↑↓", "select"),
    ("enter", "open"),
    ("?", "help"),
    ("q", "quit"),
];

pub const DIFF: (&str, &str) = ("d", "diff");

/// What to leave out, in the order in which that happens when there is too little room
#[derive(Clone, Copy)]
struct Fit {
    events: bool,
    /// Lines between the parts
    blanks: bool,
    /// A line for each goal that comes after others, and not only their names. Only next to the other half
    next_rows: Option<usize>,
    /// The same for those that wait
    waiting_rows: bool,
    /// Lines with names of goals that come after others
    next: usize,
    running: usize,
    /// The names of those that wait. The reasons stay.
    waiting: bool,
    needs: usize,
    /// Why goals wait, if there is more than one reason
    reasons: usize,
}

const ALL: usize = usize::MAX;

impl Fit {
    const FIRST: Fit = Fit {
        events: true,
        blanks: true,
        next_rows: None,
        waiting_rows: false,
        next: ALL,
        running: ALL,
        waiting: true,
        needs: ALL,
        reasons: ALL,
    };

    /// Everything that can be tried, from all there is down to the numbers alone
    /// for this many lines. More rows than that are not worth a try.
    fn all(wide: bool, height: usize, parts: &Parts) -> Vec<Fit> {
        let mut fit = Fit::FIRST;
        let mut all = Vec::new();
        let next = parts.next.len();
        if wide {
            fit.events = false;
            fit.waiting_rows = true;
            // With less than three, the names say more.
            for rows in (3.min(next)..=next.min(height)).rev() {
                fit.next_rows = Some(rows);
                all.push(fit);
            }
            fit.next_rows = None;
            all.push(fit);
            fit.waiting_rows = false;
        }
        all.push(fit);
        fit.events = false;
        all.push(fit);
        fit.blanks = false;
        all.push(fit);
        for lines in (0..next.min(20)).rev() {
            fit.next = lines;
            all.push(fit);
        }
        let quiet = parts.running.iter().filter(|goal| parts.is_quiet(goal));
        let quiet = quiet.count();
        for rows in (quiet..parts.running.len().min(height)).rev() {
            fit.running = rows;
            all.push(fit);
        }
        fit.waiting = false;
        all.push(fit);
        for rows in (0..quiet.min(height)).rev() {
            fit.running = rows;
            all.push(fit);
        }
        for rows in (0..parts.needs.len().min(height)).rev() {
            fit.needs = rows;
            all.push(fit);
        }
        for rows in (0..parts.groups.len().min(height)).rev() {
            fit.reasons = rows;
            all.push(fit);
        }
        all
    }
}

/// Goals in line that wait for the same
struct Group<'a> {
    why: String,
    goals: Vec<&'a Value>,
}

/// Each goal that is not done is in one of them.
struct Parts<'a> {
    object: &'a Value,
    needs: Vec<Need<'a>>,
    /// Quiet ones first, where not all have room
    running: Vec<&'a Value>,
    groups: Vec<Group<'a>>,
    next: Vec<&'a Value>,
}

impl<'a> Parts<'a> {
    fn of(object: &'a Value) -> Parts<'a> {
        let is_after = |goal: &&Value| {
            let mut on = list(goal, "waits_for").iter();
            text(goal, "status") == "pending" && on.any(|wait| text(wait, "kind") == "after")
        };
        let pending = goals(object, &["pending"]);
        let (next, free): (Vec<_>, Vec<_>) = pending.into_iter().partition(is_after);
        let mut in_line = goals(object, &["waiting"]);
        in_line.extend(free);
        let order = words(object, "order");
        in_line.sort_by_key(|goal| {
            let place = order.iter().position(|next| *next == text(goal, "goal"));
            place.unwrap_or(usize::MAX)
        });
        // An errand is for a goal that is at a gate or done. Others at a gate ask their conditions.
        let mut running = at_work(object);
        for goal in under_way(object) {
            let is_in = running
                .iter()
                .any(|other| text(other, "goal") == text(goal, "goal"));
            if !is_in && text(goal, "status") != "waiting" {
                running.push(goal);
            }
        }
        running.retain(|goal| goal["needs_person"].is_null());
        Parts {
            object,
            needs: needs(object),
            running,
            groups: groups(object, in_line),
            next,
        }
    }

    fn is_quiet(&self, goal: &Value) -> bool {
        quiet(self.object, goal).is_some()
    }

    fn in_line(&self) -> usize {
        self.groups.iter().map(|group| group.goals.len()).sum()
    }
}

/// Each reason once, the one of the next goal first
fn groups<'a>(object: &'a Value, in_line: Vec<&'a Value>) -> Vec<Group<'a>> {
    type Key<'a> = (&'a str, Vec<&'a str>);
    let mut all: Vec<(Key, Vec<&Value>)> = Vec::new();
    for goal in in_line {
        let on = list(goal, "waits_for");
        let kinds = ["resource", "turn"].into_iter();
        let kind = kinds
            .chain(on.iter().map(|wait| text(wait, "kind")))
            .find(|kind| on.iter().any(|wait| text(wait, "kind") == *kind));
        let kind = kind.unwrap_or_default();
        let same = on.iter().filter(|wait| text(wait, "kind") == kind);
        let mut others: Vec<&str> = same.flat_map(|wait| words(wait, "goals")).collect();
        others.sort_unstable();
        others.dedup();
        let key = (kind, others);
        match all.iter_mut().find(|(other, _)| *other == key) {
            Some((_, goals)) => goals.push(goal),
            None => all.push((key, vec![goal])),
        }
    }
    let group = |((kind, others), goals): (Key, Vec<&'a Value>)| {
        // As for a bottleneck: the one that most of them need
        let mut names: Vec<(&str, usize)> = Vec::new();
        for wait in goals.iter().flat_map(|goal| list(goal, "waits_for")) {
            let name = text(wait, "resource");
            match names.iter_mut().find(|(other, _)| *other == name) {
                _ if text(wait, "kind") != kind => {}
                Some((_, count)) => *count += 1,
                None => names.push((name, 1)),
            }
        }
        let most = names.iter().rev().max_by_key(|(_, count)| *count);
        let name = most.map_or("", |(name, _)| *name);
        let whose = others.join(", ");
        let why = match kind {
            "resource" => {
                let holds = if others.len() > 1 { "hold" } else { "holds" };
                let how = match &others[..] {
                    [holder] => how_it_is(object, holder),
                    _ => "",
                };
                format!("for {name}, which {whose} {holds}{how}")
            }
            "turn" => format!("for {name}, behind {whose}"),
            "slot" => "for a slot".into(),
            "check" => "for a check".into(),
            "usage_limit" => "for the end of the usage limit".into(),
            "disk" => "for room on the disk".into(),
            "after" => format!("for {whose}"),
            "" => "for the next round".into(),
            other => format!("for {other}"),
        };
        Group { why, goals }
    };
    all.into_iter().map(group).collect()
}

/// Why the one that holds something does not go on by itself
fn how_it_is(object: &Value, name: &str) -> &'static str {
    let mut goals = list(object, "goals").iter();
    let goal = goals.find(|goal| text(goal, "goal") == name);
    match goal.map(|goal| (at_dialog(goal), text(goal, "status"))) {
        Some((true, _)) => " (at a dialog)",
        Some((_, "park")) => " (parked)",
        Some((_, "gate")) => " (at a gate)",
        _ => "",
    }
}

/// How a step of a goal is, as a mark. `n` is its place.
pub fn mark(goal: &Value, steps: &Steps, n: usize) -> (char, Color) {
    let all = list(goal, "steps");
    let step = &all[n];
    let here = color(steps.kind(text(step, "name")));
    let current = all.iter().position(|step| step["name"] == goal["step"]);
    let is_gate = step["gate"] == true;
    match n.cmp(&current.unwrap_or(0)) {
        _ if text(goal, "status") == "done" => ('●', here),
        std::cmp::Ordering::Less => ('●', here),
        std::cmp::Ordering::Greater if is_gate => ('◇', DIM),
        std::cmp::Ordering::Greater => ('○', DIM),
        std::cmp::Ordering::Equal => match text(goal, "status") {
            "park" => ('!', RED),
            _ if at_dialog(goal) => ('?', AMBER),
            _ if is_gate => ('◆', PINK),
            "waiting" | "pending" => ('○', here),
            _ => ('◐', here),
        },
    }
}

struct View<'a> {
    look: &'a Look<'a>,
    steps: Steps,
    parts: Parts<'a>,
}

fn goal_choice(goal: &Value) -> Choice {
    Choice::Goal(text(goal, "goal").into())
}

impl View<'_> {
    /// The name, the steps, where it is and for how long. `width` is the room of the line.
    fn goal(&self, goal: &Value, since: Option<i64>, width: usize, remark: Option<Piece>) -> Row {
        const X: usize = 2;
        let name = piece(X, cut(text(goal, "goal"), 16), Style::bold(INK));
        let mut row = vec![name.choose(goal_choice(goal))];
        let all = list(goal, "steps");
        let current = all.iter().position(|step| step["name"] == goal["step"]);
        if all.len() > 6 {
            let way = format!("{}/{}", current.unwrap_or(0) + 1, all.len());
            row.push(piece(X + MARKS, way, MID));
        } else {
            for n in 0..all.len() {
                let (mark, color) = mark(goal, &self.steps, n);
                row.push(piece(X + MARKS + n, mark, color));
            }
        }
        let step = text(goal, "step");
        // Where there is no room for both, the marks say enough about the step.
        let less = if width < X + TIME { TIME - STEP - 5 } else { 0 };
        if less == 0 {
            let step_color = color(self.steps.kind(step));
            row.push(piece(X + STEP, cut(step, TIME - STEP - 6), step_color));
        }
        let end = X + TIME - less;
        if let Some(since) = since.or(number(goal, "since")) {
            let since = ago(self.look.now - since);
            row.push(piece(end - columns(&since), since, MID));
        }
        row.extend(remark.map(|remark| Piece {
            x: end + remark.x,
            ..remark
        }));
        row
    }

    fn heading(&self, (name, color): (&str, Color), count: usize, hidden: Option<Part>) -> Row {
        let title = piece(1, format!("{name} {count}"), Style::bold(color));
        vec![match hidden.filter(|_| count > 0) {
            Some(part) => title.choose(Choice::More(part)),
            None => title,
        }]
    }

    fn more(count: usize, part: Part) -> Row {
        vec![piece(2, format!("+{count}"), MID).choose(Choice::More(part))]
    }

    fn needs(&self, width: usize, most: usize) -> Vec<Row> {
        let needs = &self.parts.needs;
        let title = match needs.is_empty() {
            true => piece(1, "NOTHING NEEDS YOU", Style::bold(GREEN)),
            false => piece(1, format!("NEEDS YOU {}", needs.len()), Style::bold(PINK)),
        };
        // Gates where somebody else has the next move
        let others = elsewhere(self.parts.object);
        let others =
            (others > 0).then(|| piece(title.end() + 2, format!("+{others} elsewhere"), DIM));
        if needs.is_empty() {
            return vec![[title].into_iter().chain(others).collect()];
        }
        let hidden = (most == 0).then_some(Part::Needs);
        let mut rows = vec![self.heading(("NEEDS YOU", PINK), needs.len(), hidden)];
        rows[0].extend(others);
        for need in needs.iter().take(most) {
            let Some(goal) = need.goal else {
                rows.push(vec![piece(2, need.in_words(), need.color)]);
                continue;
            };
            let remark = match (need.quick, need.holds_up) {
                (false, 0) => None,
                (false, count) => Some((format!("holds up {count}"), AMBER)),
                (true, 0) => Some(("quick".into(), GREEN)),
                (true, count) => Some((format!("quick, holds up {count}"), GREEN)),
            };
            let remark = remark.map(|(text, color)| piece(2, text, Style::bold(color)));
            rows.push(self.goal(goal, need.since, width, remark));
            if need.says_why {
                rows.push(vec![piece(5, need.in_words(), INK)]);
            }
        }
        if most > 0 && most < needs.len() {
            rows.push(View::more(needs.len() - most, Part::Needs));
        }
        rows
    }

    fn running(&self, width: usize, most: usize) -> Vec<Row> {
        let all = &self.parts.running;
        let hidden = (most == 0).then_some(Part::Running);
        let mut rows = vec![self.heading(("RUNNING", CYAN), all.len(), hidden)];
        // Those that are worth a look stay the longest, all in their old order.
        let mut shown: Vec<usize> = (0..all.len()).collect();
        shown.sort_by_key(|n| !self.parts.is_quiet(all[*n]));
        shown.truncate(most);
        shown.sort_unstable();
        for n in shown {
            let goal = all[n];
            let still = stillness(self.parts.object, goal, self.look.now);
            let remark = match goal["busy_with"].as_str() {
                Some(busy) => Some(piece(
                    3,
                    format!("on a{} {busy}", if busy == "errand" { "n" } else { "" }),
                    MID,
                )),
                None => still.map(|still| piece(3, still, AMBER)),
            };
            rows.push(self.goal(goal, None, width, remark));
        }
        if most > 0 && most < all.len() {
            rows.push(View::more(all.len() - most, Part::Running));
        }
        rows
    }

    fn waiting(&self, width: usize, fit: Fit) -> Vec<Row> {
        let (as_rows, names) = (fit.waiting_rows, fit.waiting);
        let groups = &self.parts.groups;
        let count = self.parts.in_line();
        if count == 0 {
            return Vec::new();
        }
        let hidden = (!names).then_some(Part::Waiting);
        let mut rows = vec![self.heading(("WAITING", AMBER), count, hidden)];
        if let [group] = &groups[..] {
            let x = rows[0][0].end() + 3;
            rows[0].push(piece(x, cut(&group.why, width.saturating_sub(x)), DIM));
        } else if fit.reasons == 0 {
            let x = rows[0][0].end() + 3;
            rows[0].push(piece(x, format!("for {} reasons", groups.len()), DIM));
            return rows;
        }
        for group in groups.iter().take(fit.reasons) {
            let mut begin = Vec::new();
            if groups.len() > 1 {
                let end = if as_rows { "" } else { ":" };
                begin.push(piece(2, format!("{}{end}", group.why), AMBER));
            }
            if !names {
                if groups.len() > 1 {
                    let count = group.goals.len().to_string();
                    let room = width.saturating_sub(2 + 2 + columns(&count));
                    let why = piece(2, format!("{}:", cut(&group.why, room)), AMBER);
                    let count = piece(why.end() + 1, count, INK);
                    rows.push(vec![why, count]);
                }
            } else if as_rows {
                rows.extend((!begin.is_empty()).then_some(begin));
                let goals = group.goals.iter();
                rows.extend(goals.map(|goal| self.goal(goal, None, width, None)));
            } else {
                rows.extend(flow(&group.goals, begin, width, (ALL, Part::Waiting)));
            }
        }
        if fit.reasons < groups.len() {
            let more = format!("{} more reasons", groups.len() - fit.reasons);
            rows.push(vec![piece(2, more, MID)]);
        }
        rows
    }

    fn next(&self, width: usize, fit: Fit) -> Vec<Row> {
        let next = &self.parts.next;
        if next.is_empty() {
            return Vec::new();
        }
        let hidden = (fit.next == 0).then_some(Part::Next);
        let mut rows = vec![self.heading(("NEXT", BLUE), next.len(), hidden)];
        let Some(most) = fit.next_rows else {
            let x = rows[0][0].end() + 3;
            rows[0].push(piece(x, "each after another goal", DIM));
            if fit.next > 0 {
                rows.extend(flow(next, Vec::new(), width, (fit.next, Part::Next)));
            }
            return rows;
        };
        for goal in next.iter().take(most) {
            let mut after = Vec::new();
            for wait in list(goal, "waits_for") {
                let step = wait["step"].as_str();
                let step = step.map_or(String::new(), |step| format!("@{step}"));
                after.extend(
                    words(wait, "goals")
                        .iter()
                        .map(|goal| format!("{goal}{step}")),
                );
            }
            let name = piece(
                2,
                cut(text(goal, "goal"), 16),
                color(super::object::Kind::First),
            );
            rows.push(vec![
                name.choose(goal_choice(goal)),
                piece(2 + MARKS, format!("after {}", after.join(", ")), DIM),
            ]);
        }
        if most < next.len() {
            rows.push(View::more(next.len() - most, Part::Next));
        }
        rows
    }

    /// What happened last, the newest first, as far as it fits into a line
    fn events(&self, width: usize) -> Option<Row> {
        let mut row: Row = Vec::new();
        for event in list(self.parts.object, "wire").iter().rev() {
            let (what, color) = match text(event, "event") {
                "tool" => continue,
                "arrive" => ("at a gate".into(), PINK),
                _ => word(event),
            };
            let time = number(event, "at").map_or(String::new(), |at| self.clock(at));
            let x = row.last().map_or(1, |last| last.end() + 3);
            let time = piece(x, time, DIM);
            let goal = piece(time.end() + 1, text(event, "goal"), MID);
            let what = piece(goal.end() + 1, what.trim_end(), color);
            if what.end() > width {
                break;
            }
            row.extend([time, goal, what]);
        }
        (!row.is_empty()).then_some(row)
    }

    /// `hh:mm`
    fn clock(&self, time: i64) -> String {
        self.look.time(time).chars().take(5).collect()
    }

    /// The parts one below the other
    fn narrow(&self, width: usize, fit: Fit) -> Vec<Row> {
        together(
            fit.blanks,
            vec![
                self.needs(width, fit.needs),
                self.running(width, fit.running),
                self.waiting(width, fit),
                self.next(width, fit),
                self.events(width)
                    .filter(|_| fit.events)
                    .into_iter()
                    .collect(),
            ],
        )
    }

    fn left(&self, width: usize, fit: Fit) -> Vec<Row> {
        together(
            fit.blanks,
            vec![
                self.needs(width, fit.needs),
                self.running(width, fit.running),
            ],
        )
    }

    fn right(&self, width: usize, fit: Fit) -> Vec<Row> {
        together(
            fit.blanks,
            vec![self.waiting(width, fit), self.next(width, fit)],
        )
    }

    /// Everything that fits into this many lines, and what was left out for that
    fn fitting(
        &self,
        wide: bool,
        height: usize,
        rows: impl Fn(Fit) -> Vec<Row>,
    ) -> (Fit, Vec<Row>) {
        let mut last = (Fit::FIRST, Vec::new());
        for fit in Fit::all(wide, height, &self.parts) {
            last = (fit, rows(fit));
            if last.1.len() <= height {
                break;
            }
        }
        last
    }
}

/// Parts with or without a line before each
fn together(blanks: bool, parts: Vec<Vec<Row>>) -> Vec<Row> {
    let mut rows = Vec::new();
    for part in parts.into_iter().filter(|part| !part.is_empty()) {
        if blanks {
            rows.push(Vec::new());
        }
        rows.extend(part);
    }
    rows
}

/// Names one after the other behind what is there already. Further lines begin a bit more to the right then. What does
/// not fit into this many lines is only a number, which stands for the whole part.
fn flow(goals: &[&Value], begin: Row, width: usize, (lines, part): (usize, Part)) -> Vec<Row> {
    let (mut x, indent) = match begin.last() {
        Some(why) => (why.end() + 1, 4),
        None => (2, 2),
    };
    let mut rows = vec![begin];
    let mut left = goals.len();
    for goal in goals {
        let name = cut(text(goal, "goal"), width.saturating_sub(indent));
        // The number has to fit behind the last name.
        let is_last_line = rows.len() >= lines;
        let number = match is_last_line && left > 1 {
            true => 3 + (left - 1).to_string().len(),
            false => 0,
        };
        if x + columns(&name) + number > width && !(is_last_line && x == indent) {
            if is_last_line {
                let more = piece(x, format!("+{left}"), MID).choose(Choice::More(part));
                rows.last_mut().expect("it begins with a row").push(more);
                break;
            }
            rows.push(Vec::new());
            x = indent;
        }
        let name = piece(x, name, INK).choose(goal_choice(goal));
        x = name.end() + 2;
        rows.last_mut().expect("it begins with a row").push(name);
        left -= 1;
    }
    rows
}

/// The first line: slots and who has which resource, or why nothing goes on. The same over a part alone
fn head(grid: &mut Grid, view: &View) {
    let (object, look) = (view.parts.object, view.look);
    let mut x = grid.put(1, 0, "pefleet", Style::bold(GREEN)) + 3;
    if look.sandbox {
        x = grid.put(x, 0, "SANDBOX", Style::bold(AMBER)) + 3;
    }
    let mut facts: Vec<(String, String, Style)> = Vec::new();
    let goals = list(object, "goals");
    let open = goals.iter().filter(|goal| text(goal, "status") != "done");
    let open = open.count();
    if let Some(queues) = object["queues"].as_array() {
        for queue in queues {
            let (value, color) = heads::how(queue);
            let name = text(&queue["queue"], "name").into();
            facts.push((name, value, Style::bold(color)));
        }
        if queues.is_empty() {
            facts.push((heads::NOTHING.into(), String::new(), MID.into()));
        }
    } else if is_damaged(object) {
        facts.push(("QUEUE DAMAGED".into(), String::new(), Style::bold(RED)));
    } else if !object["queue"]["problem"].is_null() {
        facts.push(("NO QUEUE".into(), String::new(), Style::bold(RED)));
    } else if open == 0 {
        let none = match goals.is_empty() {
            true => "no goals. Add one:",
            false => "nothing open. Add a goal:",
        };
        let add = format!("{none} {} add ID \"what to do\"", call(object));
        facts.push((add, String::new(), MID.into()));
    } else if object["daemon"].is_null() {
        facts.push(("NO DAEMON".into(), String::new(), Style::bold(RED)));
    } else {
        let slots = &object["slots"];
        let of = |key| number(slots, key).map_or("?".into(), |n| n.to_string());
        let short = text(&object["bottleneck"], "kind") == "slot";
        let color = if short { AMBER } else { CYAN };
        let slots = format!("{}/{}", of("taken"), of("limit"));
        facts.push(("slots".into(), slots, Style::bold(color)));
    }
    for resource in list(object, "resources") {
        let holders = words(resource, "held_by").join(", ");
        if !holders.is_empty() {
            facts.push((text(resource, "name").into(), holders, AMBER.into()));
        }
    }
    let focus = words(object, "focus").join(", ");
    if !focus.is_empty() {
        facts.push(("focus".into(), focus, CYAN.into()));
    }
    let long = |(name, value, _): &(String, String, Style)| {
        columns(name) + usize::from(!value.is_empty()) + columns(value)
    };
    let clock = view.clock(look.now);
    let mut room = grid.width - columns(&clock);
    grid.put(room, 0, &clock, Style::bold(INK));
    room -= 2;
    // An object that nobody makes anew must not look as if it were live.
    if look.age > 15 {
        let old = ago(look.age);
        let old = [format!("as it was {old} ago"), format!("{old} ago")];
        let first = x + long(&facts[0]) + 2;
        let fits = |old: &&String| first + columns(old) <= room;
        let old = old.iter().find(fits).unwrap_or(&old[1]);
        room -= columns(old);
        grid.put(room, 0, old, AMBER);
        room -= 2;
    }
    for (n, fact) in facts.iter().enumerate() {
        if n > 0 && x + long(fact) > room {
            break;
        }
        let (name, value, style) = fact;
        let (name_style, after) = match value.is_empty() {
            true => (*style, 3),
            false => (DIM.into(), 1),
        };
        x = grid.put(x, 0, &cut(name, room.saturating_sub(x)), name_style) + after;
        if !value.is_empty() {
            x = grid.put(x, 0, value, *style) + 3;
        }
    }
}

pub fn draw(object: &Value, look: &Look) -> Picture {
    let (width, height) = look.size;
    let mut grid = Grid::new(width, height, BG);
    let view = View {
        look,
        steps: Steps::of(object),
        parts: Parts::of(object),
    };
    head(&mut grid, &view);
    let room = height - 2;
    let place = Place {
        x: 0,
        y: 1,
        width,
        height: room,
    };
    let parts = &view.parts;
    let is_empty = parts.needs.is_empty()
        && parts.running.is_empty()
        && parts.groups.is_empty()
        && parts.next.is_empty();
    let mut choices = Vec::new();
    if is_empty {
        // The first line says it all.
    } else if width < SMALLEST.0 {
        let (fit, mut rows) = view.fitting(false, room, |fit| view.narrow(width, fit));
        // What happened last is right above the keys, also if there is more room.
        if let Some(events) = view.events(width).filter(|_| fit.events) {
            rows.pop();
            let bottom = Place {
                y: height - 2,
                height: 1,
                ..place
            };
            put(&mut grid, look, &[events], bottom);
        }
        choices = put(&mut grid, look, &rows, place);
    } else {
        let left = width / 2;
        let (_, rows) = view.fitting(true, room, |fit| view.left(left, fit));
        choices.extend(put(
            &mut grid,
            look,
            &rows,
            Place {
                width: left,
                ..place
            },
        ));
        let x = left + 2;
        let right = width - x;
        let (_, rows) = view.fitting(true, room, |fit| view.right(right, fit));
        let place = Place {
            x,
            width: right,
            ..place
        };
        choices.extend(put(&mut grid, look, &rows, place));
    }
    // With less, there is no room for it.
    let tab = (look.many && width >= 60).then_some(("tab", "queue"));
    let diff = width >= if tab.is_some() { 62 } else { 50 };
    let all: Vec<_> = KEYS[..2]
        .iter()
        .copied()
        .chain(diff.then_some(DIFF))
        .chain(tab)
        .chain(KEYS[2..].iter().copied())
        .collect();
    keys(&mut grid, height - 1, &all);
    Picture {
        grid,
        choices: once(choices),
    }
}

/// One part on the whole screen, with a line for each goal. What does not fit comes when the choice goes there.
pub fn alone(object: &Value, look: &Look, part: Part) -> Picture {
    let (width, height) = look.size;
    let mut grid = Grid::new(width, height, BG);
    let view = View {
        look,
        steps: Steps::of(object),
        parts: Parts::of(object),
    };
    head(&mut grid, &view);
    let fit = Fit {
        next_rows: Some(ALL),
        waiting_rows: true,
        ..Fit::FIRST
    };
    let waiting = || view.waiting(width, fit);
    let rows = match part {
        Part::Needs => view.needs(width, ALL),
        Part::Running => view.running(width, ALL),
        Part::Waiting => waiting(),
        Part::Next => view.next(width, fit),
        Part::Queue => together(false, vec![waiting(), view.next(width, fit)]),
    };
    let room = height - 3;
    let is_chosen = |row: &Row| row.iter().any(|piece| piece.choice.as_ref() == look.chosen);
    let at = look.chosen.and_then(|_| rows.iter().position(is_chosen));
    // With the chosen one in the middle, and no empty lines at the end
    let first = at.unwrap_or(0).saturating_sub(room / 2);
    let first = first.min(rows.len().saturating_sub(room));
    let place = Place {
        x: 0,
        y: 2,
        width,
        height: room,
    };
    put(&mut grid, look, &rows[first..], place);
    let end = (first + room).min(rows.len());
    let help = [KEYS[0], KEYS[1], ("esc", "back"), KEYS[2], KEYS[3]];
    keys(&mut grid, height - 1, &help);
    if first > 0 || end < rows.len() {
        let text = format!("lines {}-{end} of {}", first + 1, rows.len());
        if columns(&text) + 55 < width {
            grid.put(width - columns(&text), height - 1, &text, MID);
        }
    }
    let choices = rows.into_iter().flatten().filter_map(|piece| piece.choice);
    Picture {
        grid,
        choices: once(choices),
    }
}
