//! The panels of the view that show how things are now.

use serde_json::Value;

use super::choice::{Choice, Part};
use super::full::{
    AMBER, Area, BG, CYAN, DIM, GREEN, INK, Look, MID, PINK, RED, ago, block, color, panel,
};
use super::object::{
    Kind, Steps, Wait, at_dialog, at_work, call, done, goals, holds_up, is_damaged, list, merged,
    more_for_names, number, numbers, open, queues, text, under_way, waits, waits_elsewhere,
};
use crate::screen::{Color, Grid, Style, columns, cut, mix};

/// Half of `PEFLEET_STALL_SECS`, for an object that does not say it
pub const QUIET: i64 = 150;

/// The last of these values as a line of bars
pub fn bars(values: &[usize]) -> String {
    let top = values.iter().copied().max().unwrap_or(0).max(1);
    let bar = |value: &usize| {
        let eighths = (value * 8).div_ceil(top);
        " ▁▂▃▄▅▆▇█".chars().nth(eighths).unwrap_or('█')
    };
    values.iter().map(bar).collect()
}

/// A curve of dots that stands on the last line, two values for each cell. `values` are between 0 and 1.
fn curve(grid: &mut Grid, look: &Look, area: Area, values: &[f64], color: Color) {
    const DOTS: [[u32; 4]; 2] = [[1, 2, 4, 64], [8, 16, 32, 128]];
    let used = &values[values.len().saturating_sub(2 * area.width)..];
    let rows = area.height * 4;
    let mut cells = vec![0; area.width * area.height];
    for (value, i) in used.iter().zip(2 * area.width - used.len()..) {
        // A minute without a record has no dot, one with a single record has one.
        for up in 0..(value * rows as f64).ceil() as usize {
            let row = rows - 1 - up.min(rows - 1);
            cells[row / 4 * area.width + i / 2] |= DOTS[i % 2][row % 4];
        }
    }
    for (bits, at) in cells.into_iter().zip(0..) {
        let (x, y) = (at % area.width, at / area.width);
        if let Some(dots) = char::from_u32(0x2800 + bits).filter(|_| bits > 0) {
            let new = x as f64 / area.width as f64;
            let high = 1.0 - y as f64 / area.height as f64;
            let color = look.brighter(mix(color, BG, 0.55 - 0.5 * new), 0.35 * high * new);
            grid.set(area.x + x, area.y + y, dots, color, None, false);
        }
    }
}

/// A column of LINE: a step, all gates together, or the last steps together
struct Column {
    title: String,
    steps: Vec<String>,
    color: Color,
}

/// One for each step of the goals under way, or fewer if they do not fit into `most`
fn line_columns(object: &Value, steps: &Steps, most: usize) -> Vec<Column> {
    let under_way = under_way(object);
    let lists: Vec<&[Value]> = under_way.iter().map(|goal| list(goal, "steps")).collect();
    let mut all: Vec<Column> = merged(&lists)
        .into_iter()
        .map(|name| Column {
            title: name.clone(),
            color: color(steps.kind(&name)),
            steps: vec![name],
        })
        .collect();
    if all.len() > most {
        let gate = |column: &Column| steps.kind(&column.steps[0]) == Kind::Gate;
        if let Some(at) = all.iter().position(gate) {
            let (gates, mut others): (Vec<_>, Vec<_>) = all.into_iter().partition(gate);
            let gates = Column {
                title: "gates".into(),
                color: PINK,
                steps: gates.into_iter().flat_map(|gate| gate.steps).collect(),
            };
            others.insert(at, gates);
            all = others;
        }
    }
    while all.len() > most {
        let is_empty = |column: &Column| {
            let here = |goal: &&Value| column.steps.iter().any(|name| name == text(goal, "step"));
            !under_way.iter().any(here)
        };
        let Some(at) = all.iter().position(is_empty) else {
            break;
        };
        all.remove(at);
    }
    if all.len() > most {
        let rest = all.split_off(most.saturating_sub(1));
        all.push(Column {
            title: format!("+{}", rest.len()),
            color: MID,
            steps: rest.into_iter().flat_map(|column| column.steps).collect(),
        });
    }
    all
}

/// The mark of a goal, and whether it is bright
fn mark(goal: &Value, at: Color) -> (char, Color) {
    match text(goal, "status") {
        _ if at_dialog(goal) => ('?', AMBER),
        "waiting" => ('○', mix(at, BG, 0.4)),
        "gate" => ('◆', PINK),
        "park" => ('✖', RED),
        _ => ('●', at),
    }
}

pub fn line(grid: &mut Grid, object: &Value, look: &Look, steps: &Steps, area: Area) {
    let remark = "each mark is a goal   ● at work  ○ waiting  ◆ needs you  ? at a dialog  ✖ parked";
    panel(grid, look, area, ("LINE", GREEN), remark, 0.0);
    let room = area.width - 4;
    let columns_of_steps = line_columns(object, steps, (room / 16).saturating_sub(1));
    let wide = room / (columns_of_steps.len() + 1);
    let under_way = under_way(object);
    let jam = &object["bottleneck"];
    let jammed = match text(jam, "kind") {
        "resource" => super::object::words(jam, "goals"),
        _ => Vec::new(),
    };
    let in_jam = |goal: &&&Value| jammed.contains(&text(goal, "goal"));
    let here = |column: &Column| -> Vec<&Value> {
        let goals = under_way.iter().copied();
        let mut goals: Vec<&Value> = goals
            .filter(|goal| column.steps.iter().any(|name| name == text(goal, "step")))
            .collect();
        goals.sort_by_key(|goal| text(goal, "status") == "waiting");
        goals
    };
    // The word stands where most of the goals in question are, and only there.
    let most = columns_of_steps.iter().enumerate();
    let most = most
        .map(|(at, column)| (here(column).iter().filter(in_jam).count(), at))
        .filter(|(count, _)| *count > 0)
        .max_by_key(|(count, at)| (*count, std::cmp::Reverse(*at)));
    let t = look.flicker(6.0);
    let step = (t * 6.0) as usize % 7;
    let (top, marks, arrows) = (area.y + 1, area.y + 2, area.y + 3);
    for (column, i) in columns_of_steps.iter().zip(0..) {
        let x = 3 + i * wide;
        let goals = here(column);
        let count = goals.len().to_string();
        let title = cut(&column.title, wide - 4 - count.len());
        let end = grid.put(x, top, &title, Style::bold(column.color)) + 1;
        let end = grid.put(end, top, &count, if goals.is_empty() { DIM } else { INK });
        if most.is_some_and(|(_, at)| at == i) {
            let word =
                |of: &str| format!(" BOTTLENECK {of}{} {} ", text(jam, "name"), jammed.len());
            let fits = |word: &String| end + 2 + columns(word) < x + wide;
            // Among several queues, its own comes first, if there is room.
            let queue = jam["queue"].as_str().map(|queue| format!("{queue}/"));
            let words = [word(&queue.unwrap_or_default()), word("")];
            if let Some(word) = words.iter().find(|word| fits(word)) {
                grid.put(end + 2, top, word, block(AMBER));
            } else {
                grid.put(end - count.len(), top, &count, Style::bold(AMBER));
            }
        }
        let room = (wide - 4) / 2;
        let shown = if goals.len() > room {
            room - 2
        } else {
            goals.len()
        };
        for (goal, j) in goals.iter().zip(0..shown) {
            let (mark, mut color) = mark(goal, column.color);
            let fresh = number(goal, "record_at").is_some_and(|at| look.now - at < 60);
            if mark == '●' && fresh {
                color = look.brighter(color, 0.55);
            } else if mark == '●' {
                color = mix(color, BG, 0.15);
            }
            grid.set(x + 2 * j, marks, mark, color, None, false);
        }
        if shown < goals.len() {
            let more = format!("+{}", goals.len() - shown);
            grid.put(x + 2 * shown, marks, &more, MID);
        }
        for j in 0..wide - 2 {
            let moves = !look.still && !goals.is_empty();
            let (ch, color) = match moves && j % 7 == step {
                true => ('▸', look.brighter(column.color, 0.4)),
                false => ('╌', mix(column.color, BG, 0.68)),
            };
            grid.set(x + j, arrows, ch, color, None, false);
        }
    }
    let x = 3 + columns_of_steps.len() * wide;
    let end = grid.put(x, top, "done ", Style::bold(GREEN));
    let count = goals(object, &["done"]).len();
    grid.put(end, top, &count.to_string(), INK);
    let mut bins = vec![0; 24.min(wide - 4)];
    let last = bins.len() - 1;
    for at in done(object) {
        let back = usize::try_from((look.now - at).max(0) / 1800).unwrap_or(usize::MAX);
        if back <= last {
            bins[last - back] += 1;
        }
    }
    grid.put(x, marks, &bars(&bins), GREEN);
    grid.put(x, arrows, &cut("per 30 minutes", wide - 2), DIM);
}

/// For how long the worker of a goal has been quiet, if that is worth a word. Of several queues, each has its own limit.
/// Not while it waits for the end of a usage limit: there is nothing that it could do.
pub fn quiet(object: &Value, goal: &Value) -> Option<i64> {
    if !goal["usage_limit"]["again_at"].is_null() {
        return None;
    }
    let from = number(goal, "quiet_from").or(number(object, "quiet_from"));
    number(goal, "quiet").filter(|quiet| *quiet >= from.unwrap_or(QUIET))
}

/// Why nothing is heard of a worker, and for how long
pub fn stillness(object: &Value, goal: &Value, now: i64) -> Option<String> {
    let limit = &goal["usage_limit"];
    if !limit["again_at"].is_null() {
        let since = number(limit, "since").unwrap_or(now);
        return Some(format!("usage limit {}", ago(now - since)));
    }
    quiet(object, goal).map(|quiet| format!("quiet {}", ago(quiet)))
}

pub fn workers(
    grid: &mut Grid,
    object: &Value,
    look: &Look,
    steps: &Steps,
    area: Area,
    lines: usize,
) -> Vec<Choice> {
    let at_work = at_work(object);
    let remark = "records per minute, the last hour";
    panel(grid, look, area, ("WORKERS", CYAN), remark, 0.0);
    if at_work.is_empty() {
        grid.put(area.x + 2, area.y + 1, "nobody is at work", DIM);
    }
    // The line between two workers is not needed after the last one.
    let room = (area.inside() + lines / 3) / lines;
    let shown = if at_work.len() > room {
        room - 1
    } else {
        at_work.len()
    };
    let all = at_work.iter().map(|goal| numbers(goal, "activity"));
    let top = all.flatten().fold(1.0, f64::max);
    let more = more_for_names(object, grid.width);
    let curve_width = (area.width - 52 - more).min(30);
    let curve_x = area.right() - 1 - curve_width;
    for (goal, n) in at_work.iter().zip(0..shown) {
        let y = area.y + 1 + n * lines;
        let name = text(goal, "goal");
        let here = color(steps.kind(text(goal, "step")));
        let still = stillness(object, goal, look.now);
        let turns = look.turns.get(name).copied().unwrap_or(0);
        let turning = "⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏".chars().nth(turns % 10).unwrap_or('⠋');
        let alive = if still.is_some() {
            mix(here, BG, 0.5)
        } else {
            here
        };
        grid.set(area.x + 2, y, turning, alive, None, true);
        grid.put(
            area.x + 4,
            y,
            &cut(name, 16 + more),
            look.of_goal(name, Style::bold(INK)),
        );
        let x = way(grid, look, steps, goal, (area.x + 21 + more, y));
        let since = number(goal, "since").map_or(String::new(), |since| ago(look.now - since));
        let end = curve_x - 2;
        let mut left = end - columns(&since);
        grid.put(left, y, &since, MID);
        if let Some(still) = still {
            left = left.saturating_sub(columns(&still) + 2);
            if left > x + 4 {
                grid.put(left, y, &still, AMBER);
            } else {
                left = end - columns(&since);
            }
        }
        grid.put(
            x,
            y,
            &cut(text(goal, "step"), left.saturating_sub(x + 1)),
            here,
        );
        if lines > 1 {
            let x = grid.put(area.x + 4, y + 1, "└╴ ", DIM);
            let (tool, what) = doing(goal);
            let x = grid.put(x, y + 1, &format!("{:9}", cut(&tool, 8)), MID);
            let room = end.saturating_sub(x);
            grid.put(x, y + 1, &cut(&what, room), mix(MID, BG, 0.15));
        }
        let values: Vec<f64> = numbers(goal, "activity")
            .iter()
            .map(|value| (value / top).sqrt())
            .collect();
        let curve_area = Area {
            x: curve_x,
            y,
            width: curve_width,
            height: lines.min(2),
        };
        curve(grid, look, curve_area, &values, here);
    }
    let mut choices: Vec<Choice> = at_work[..shown].iter().map(|goal| of_goal(goal)).collect();
    if shown < at_work.len() {
        let more = format!("+{} more at work", at_work.len() - shown);
        let place = (area.x + 4, area.y + 1 + shown * lines);
        choices.push(Choice::More(Part::Running));
        look.more(grid, place, (&more, MID), &choices[shown]);
    }
    choices
}

fn of_goal(goal: &Value) -> Choice {
    Choice::Goal(text(goal, "goal").into())
}

/// How far a goal is: a block for each step. Returns the column after it.
fn way(grid: &mut Grid, look: &Look, steps: &Steps, goal: &Value, (x, y): (usize, usize)) -> usize {
    let all = list(goal, "steps");
    let current = all.iter().position(|step| step["name"] == goal["step"]);
    let current = current.unwrap_or(0);
    if all.len() > 12 {
        let text = format!("[{}/{}] ", current + 1, all.len());
        return grid.put(x, y, &text, DIM);
    }
    let wide = if all.len() > 6 { 1 } else { 2 };
    let mut x = grid.put(x, y, "[", DIM);
    for (step, n) in all.iter().zip(0..) {
        let color = color(steps.kind(text(step, "name")));
        let (mark, color) = match n {
            _ if n < current => ("■", mix(color, BG, 0.25)),
            _ if n == current => ("■", look.brighter(color, 0.55)),
            _ => ("·", DIM),
        };
        x = grid.put(x, y, &mark.repeat(wide), color);
    }
    grid.put(x, y, "] ", DIM)
}

/// The tool that the worker uses, and for what. Or who else has the goal at the moment
pub fn doing(goal: &Value) -> (String, String) {
    let doing = &goal["doing"];
    match goal["busy_with"].as_str() {
        Some("check") => return ("check".into(), "a check runs".into()),
        Some(other) => return (other.into(), String::new()),
        None => {}
    }
    if doing.is_null() {
        let starts = text(goal, "status") == "launching";
        return (if starts { "starts" } else { "" }.into(), String::new());
    }
    (text(doing, "tool").into(), text(doing, "text").into())
}

/// Something that only a person can do
pub struct Need<'a> {
    /// `None` if it is about the whole queue
    pub goal: Option<&'a Value>,
    mark: char,
    pub color: Color,
    title: String,
    pub since: Option<i64>,
    pub holds_up: usize,
    /// It waits at a gate for a quick decision.
    pub quick: bool,
    pub why: String,
    /// Between these two where they are one sentence
    between: &'static str,
    /// `why` has more than the state of the goal says.
    pub says_why: bool,
}

impl Need<'_> {
    /// For a line of its own
    pub fn in_words(&self) -> String {
        match self.goal.map(|goal| text(goal, "status")) {
            None => format!("{}{}{}", self.title, self.between, self.why),
            Some("park") => format!("parked: {}", self.why),
            Some(_) => self.why.clone(),
        }
    }
}

/// Quick decisions come first, then what holds up most, and then what has waited longest. Not the gates where somebody
/// else has the next move
pub fn needs(object: &Value) -> Vec<Need<'_>> {
    needs_of(object, false)
}

/// How many goals at gates wait for others or for their worker, and not for the person
pub fn elsewhere(object: &Value) -> usize {
    let goals = list(object, "goals").iter();
    goals.filter(|goal| waits_elsewhere(goal)).count()
}

/// The same in words, for a line beside NEEDS YOU
pub fn elsewhere_in_words(count: usize) -> String {
    match count {
        1 => "1 waits for others or its worker".into(),
        _ => format!("{count} wait for others or their worker"),
    }
}

/// [`needs`], and with `all` also the gates where somebody else has the next move
pub fn needs_of(object: &Value, all: bool) -> Vec<Need<'_>> {
    let mut needs = Vec::new();
    for goal in list(object, "goals") {
        let need = &goal["needs_person"];
        if need.is_null() || (!all && waits_elsewhere(goal)) {
            continue;
        }
        let (mark, color, default) = match text(need, "why") {
            "park" => ('✖', RED, "parked"),
            "ready" => ('✖', AMBER, "parked, and can be accepted now"),
            "watch" => ('◆', AMBER, "a watcher asks for you"),
            "dialog" => (
                '?',
                AMBER,
                "answer in the worker's terminal, it asks something",
            ),
            _ => ('◆', PINK, "waits for your approval"),
        };
        // Its text does not say what to do, and that is not done with pefleet.
        let why = Some(text(need, "text")).filter(|why| !why.is_empty() && !at_dialog(goal));
        needs.push(Need {
            goal: Some(goal),
            says_why: why.is_some() || at_dialog(goal),
            between: ": ",
            mark,
            color,
            title: text(goal, "goal").into(),
            since: number(need, "since"),
            holds_up: holds_up(goal),
            quick: need["quick_decision"] == true,
            why: why.unwrap_or(default).into(),
        });
    }
    needs.sort_by_key(|need| (!need.quick, std::cmp::Reverse(need.holds_up), need.since));
    let is_one = object["queues"].is_null();
    let missing = |title: &str, between, why: String| Need {
        goal: None,
        says_why: true,
        between,
        mark: '✖',
        color: RED,
        title: title.into(),
        since: None,
        holds_up: 0,
        quick: false,
        why,
    };
    let mut first = Vec::new();
    for queue in queues(object) {
        let name = text(&queue["queue"], "name");
        if let Some(problem) = queue["queue"]["problem"].as_str() {
            let what = match is_damaged(queue) {
                true => "the queue is damaged",
                false => "the queue cannot be read",
            };
            first.push(match is_one {
                true => missing(what, ": ", problem.into()),
                false => missing(name, ": ", format!("{what}: {problem}")),
            });
        }
        if let Some(why) = queue["disk"]["text"].as_str() {
            let what = "little disk space";
            first.push(match is_one {
                true => missing(what, ": ", why.into()),
                false => missing(name, ": ", format!("{what}: {why}")),
            });
        }
        if let Some(why) = queue["usage_limit"]["text"].as_str() {
            let what = "usage limit";
            first.push(match is_one {
                true => missing(what, ": ", why.into()),
                false => missing(name, ": ", format!("{what}: {why}")),
            });
        }
        let open = open(queue);
        if queue["daemon"].is_null() && open > 0 {
            let goals = if open == 1 { "goal is" } else { "goals are" };
            let (call, what) = (call(queue), "no daemon runs");
            first.push(match is_one {
                true => missing(
                    what,
                    ", and ",
                    format!("{open} {goals} open. Start it with: {call} run"),
                ),
                // The command can be long.
                false => missing(
                    name,
                    ": ",
                    format!("{what}, {open} {goals} open: {call} run"),
                ),
            });
        }
    }
    first.extend(needs);
    first
}

/// How high NEEDS YOU is when it has `upper` lines together with QUEUE. With two lines for each goal if they fit
pub fn needs_height(object: &Value, upper: usize) -> usize {
    let needs = needs(object).len() + usize::from(elsewhere(object) > 0);
    let queue = queue_height(object);
    let most = (upper / 2).max(upper.saturating_sub(queue)).max(4);
    let wanted = match 2 + 2 * needs {
        two if two <= most => two,
        _ => 2 + needs,
    };
    wanted.clamp(4, most)
}

/// For QUEUE in two columns, which most terminals have room for
fn queue_height(object: &Value) -> usize {
    (2 + waits(object).len().div_ceil(2)).max(4)
}

/// What both panels on the right would like to have
pub fn right_height(object: &Value) -> usize {
    let elsewhere = usize::from(elsewhere(object) > 0);
    (2 + 2 * needs(object).len() + elsewhere).max(4) + queue_height(object)
}

pub fn needs_you(grid: &mut Grid, object: &Value, look: &Look, area: Area) -> Vec<Choice> {
    let needs = needs(object);
    let elsewhere = elsewhere(object);
    if needs.is_empty() {
        panel(grid, look, area, ("NOTHING NEEDS YOU", GREEN), "", 0.0);
        let goals = list(object, "goals");
        let words = if elsewhere > 0 {
            &elsewhere_in_words(elsewhere)
        } else if goals.is_empty() {
            "the queue is empty"
        } else if goals.iter().all(|goal| text(goal, "status") == "done") {
            "all goals are done"
        } else {
            "all goals go on by themselves"
        };
        grid.put(area.x + 2, area.y + 1, words, DIM);
        return Vec::new();
    }
    let breath = match look.still {
        true => 0.5,
        // In few steps, because the whole edge changes with each
        false => ((0.5 + 0.5 * (look.flicker(4.0) * 2.5).sin()) * 5.0).round() / 5.0,
    };
    let title = format!("NEEDS YOU {}", needs.len());
    panel(grid, look, area, (&title, PINK), "", breath);
    // The last line inside says how many wait for others, if there is room for a goal more.
    let inside = area.inside().saturating_sub(usize::from(elsewhere > 0));
    let lines = if 2 * needs.len() <= inside { 2 } else { 1 };
    let room = (inside / lines).max(1);
    let shown = if needs.len() > room {
        room - 1
    } else {
        needs.len()
    };
    let end = area.right() - 1;
    // One below the other, so that the reasons are easy to compare
    let names = needs.iter().map(|need| columns(&need.title)).max();
    let names = names.unwrap_or(0).min(24);
    for (need, n) in needs.iter().zip(0..shown) {
        let y = area.y + 1 + n * lines;
        grid.set(area.x + 2, y, need.mark, need.color, None, true);
        let name = cut(&need.title, 24);
        let style = look.of_goal(&need.title, Style::bold(need.color));
        let x = grid.put(area.x + 4, y, &name, style);
        let x = if lines == 1 { area.x + 4 + names } else { x };
        let since = need.since.map_or(String::new(), |at| ago(look.now - at));
        let mut x = if lines == 1 {
            grid.put(x + 1, y, &format!("{since:>5}"), MID) + 1
        } else {
            grid.put(x + 1, y, &since, MID) + 1
        };
        if need.quick {
            x = grid.put(x, y, " quick ", block(GREEN)) + 1;
        }
        let holds_up = format!(" holds up {} ", need.holds_up);
        // Beside a long name, there is not always room for both blocks. This one is also in the view of the goal.
        if need.holds_up > 0 && x + columns(&holds_up) <= end {
            x = grid.put(x, y, &holds_up, block(AMBER)) + 1;
        }
        let (x, y) = if lines == 1 {
            (x, y)
        } else {
            (area.x + 4, y + 1)
        };
        grid.put(x, y, &cut(&need.why, end.saturating_sub(x)), INK);
    }
    let goals = needs[..shown].iter().filter_map(|need| need.goal);
    let mut choices: Vec<Choice> = goals.map(of_goal).collect();
    if shown < needs.len() {
        let more = format!("+{} more", needs.len() - shown);
        let place = (area.x + 4, area.y + 1 + shown * lines);
        let choice = Choice::More(Part::Needs);
        look.more(grid, place, (&more, PINK), &choice);
        choices.push(choice);
    }
    let last = area.y + area.inside();
    if elsewhere > 0 && area.y + 1 + shown.min(room) * lines <= last {
        let words = cut(
            &elsewhere_in_words(elsewhere),
            end.saturating_sub(area.x + 4),
        );
        grid.put(area.x + 4, last, &words, DIM);
    }
    choices
}

pub fn queue(grid: &mut Grid, object: &Value, look: &Look, area: Area) -> Vec<Choice> {
    panel(
        grid,
        look,
        area,
        ("QUEUE", AMBER),
        "who waits for what",
        0.0,
    );
    let waits = waits(object);
    if waits.is_empty() {
        let room = area.width.saturating_sub(4);
        let open = |goal: &Value| text(goal, "status") != "done";
        let goals = list(object, "goals");
        let lines = if goals.iter().any(open) {
            vec!["nobody waits for another goal".into()]
        } else {
            let none = match goals.is_empty() {
                true => "no goals. Add one:",
                false => "nothing open. Add a goal:",
            };
            let add = format!("{} add ID \"what to do\"", call(object));
            let both = format!("{none} {add}");
            match columns(&both) <= room {
                true => vec![both],
                false => vec![none.into(), add],
            }
        };
        for (line, y) in lines.iter().zip(area.y + 1..area.bottom()) {
            grid.put(area.x + 2, y, &cut(line, room), DIM);
        }
        return Vec::new();
    }
    let in_two = if area.width > 60 { 2 } else { 1 };
    let wide = (area.width - 3) / in_two;
    // A reason at the end of a column would stand there without its goals.
    let mut rows: Vec<Option<&Wait>> = Vec::new();
    for wait in &waits {
        let begins = matches!(wait, Wait::Reason(..) | Wait::Before(_));
        if begins && rows.len() % area.inside() == area.inside() - 1 {
            rows.push(None);
        }
        rows.push(Some(wait));
    }
    let room = area.inside() * in_two;
    let shown = if rows.len() > room {
        room - 1
    } else {
        rows.len()
    };
    let place = |n: usize| {
        let (column, row) = (n / area.inside(), n % area.inside());
        (area.x + 2 + column * wide, area.y + 1 + row)
    };
    let mut choices = Vec::new();
    for (wait, n) in rows.iter().zip(0..shown) {
        let (x, y) = place(n);
        let end = x + wide - 1;
        let Some(wait) = wait else { continue };
        if let Wait::Before(goal) | Wait::Goal(goal) | Wait::After(_, goal, _) = wait {
            choices.push(Choice::Goal(goal.clone()));
        }
        match wait {
            Wait::Reason(why, count, remark) => {
                let why = cut(why, wide.saturating_sub(8));
                let x = grid.put(x, y, &format!("{why} ◂ {count}"), Style::bold(AMBER));
                grid.put(x + 2, y, &cut(remark, end.saturating_sub(x + 2)), DIM);
            }
            Wait::Before(goal) => {
                grid.put(x, y, &cut(goal, wide - 1), look.of_goal(goal, CYAN));
            }
            Wait::Goal(goal) => {
                grid.put(x + 1, y, &cut(goal, wide - 2), look.of_goal(goal, INK));
            }
            Wait::After(lead, goal, others) => {
                // Of a long chain, the end of the lines is enough.
                let long = lead.chars().count().saturating_sub(wide / 2);
                let lead: String = lead.chars().skip(long).collect();
                let x = grid.put(x, y, &lead, DIM);
                let style = look.of_goal(goal, color(Kind::First));
                let x = grid.put(x, y, &cut(goal, end.saturating_sub(x)), style);
                grid.put(x + 1, y, &cut(others, end.saturating_sub(x + 1)), DIM);
            }
        }
    }
    if shown < rows.len() {
        let hidden = rows[shown..].iter().flatten();
        let goals = hidden.filter(|wait| matches!(wait, Wait::Goal(_) | Wait::After(..)));
        let (x, y) = place(shown);
        let more = format!("+{} more", goals.count());
        let choice = Choice::More(Part::Queue);
        look.more(grid, (x, y), (&more, MID), &choice);
        choices.push(choice);
    }
    choices
}

pub fn wire(grid: &mut Grid, object: &Value, look: &Look, area: Area) {
    panel(grid, look, area, ("WIRE", GREEN), "what happens", 0.0);
    let events = list(object, "wire");
    if events.is_empty() {
        grid.put(area.x + 2, area.y + 1, "nothing has happened yet", DIM);
    }
    let more = more_for_names(object, grid.width);
    let newest = events.iter().rev().take(area.inside());
    for (event, n) in newest.zip(0..) {
        let y = area.bottom() - 1 - n;
        let old = n as f64;
        let time = number(event, "at").map_or(String::new(), |at| look.time(at));
        grid.put(area.x + 2, y, &time, mix(DIM, BG, 0.2));
        let goal = cut(text(event, "goal"), 15 + more);
        let ink = mix(INK, BG, (0.04 * old).min(0.5));
        grid.put(area.x + 11, y, &goal, ink);
        let x = area.x + 27 + more;
        let end = area.right() - 1;
        if text(event, "event") == "tool" {
            let color = mix(GREEN, BG, (0.05 * old).min(0.62));
            let tool = format!("{:9}", cut(text(event, "tool"), 8));
            let x = grid.put(x, y, &tool, color);
            let what = cut(text(event, "text"), end.saturating_sub(x + 1));
            let x = grid.put(x, y, &what, color);
            let on = look.flicker(2.0).fract() < 0.5;
            if n == 0 && !look.still && on {
                grid.set(x, y, '█', color, None, false);
            }
            continue;
        }
        let (word, color) = word(event);
        let word = cut(word.trim_end(), end.saturating_sub(x + 2));
        grid.put(x, y, &format!(" {word} "), block(color));
    }
}

/// What a goal did, for an event that is no call of a tool
pub fn word(event: &Value) -> (String, Color) {
    let step = text(event, "step");
    match text(event, "event") {
        "start" => (format!("starts {step}"), CYAN),
        "wait" => (format!("waits for {step}"), AMBER),
        "arrive" => (format!("needs you at {step}"), PINK),
        "approve" => ("approved".into(), PINK),
        "reject" => ("sent back".into(), AMBER),
        "park" => ("parked".into(), RED),
        "continue" => ("goes on".into(), GREEN),
        "accept" => ("accepted".into(), GREEN),
        "done" => ("done".into(), GREEN),
        "reset" => ("back to the start".into(), MID),
        "remove" => ("removed".into(), MID),
        other => (other.into(), MID),
    }
}
