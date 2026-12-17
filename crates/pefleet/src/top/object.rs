//! Reading the object that says how a queue is: its keys, the steps of its goals, and what waits for what. A key that is
//! missing or has another form counts as nothing, so that an object of another version can still be shown.

use std::collections::BTreeMap;

use serde_json::Value;

pub fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

pub fn number(value: &Value, key: &str) -> Option<i64> {
    value[key].as_i64()
}

pub fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map_or(&[], Vec::as_slice)
}

pub fn words<'a>(value: &'a Value, key: &str) -> Vec<&'a str> {
    list(value, key).iter().filter_map(Value::as_str).collect()
}

pub fn goal<'a>(object: &'a Value, name: &str) -> Option<&'a Value> {
    let mut goals = list(object, "goals").iter();
    goals.find(|goal| text(goal, "goal") == name)
}

/// Where the changes of a goal are, and between which commits. The object can come from a file that anybody has written,
/// so nothing else in there counts, and nothing that git could take for an option.
pub fn diff(goal: &Value) -> Option<(&str, &str)> {
    match words(goal, "diff")[..] {
        ["git", "-C", dir, "diff", between] if !between.starts_with('-') => Some((dir, between)),
        _ => None,
    }
}

pub fn numbers(value: &Value, key: &str) -> Vec<f64> {
    let numbers = list(value, key).iter();
    numbers
        .map(|n| n.as_f64().unwrap_or(0.0).max(0.0))
        .collect()
}

/// The parts of the object that are about a whole queue. Several queues in one object have one each.
pub fn queues(object: &Value) -> Vec<&Value> {
    match object["queues"].as_array() {
        Some(queues) => queues.iter().collect(),
        None => vec![object],
    }
}

/// Can the queue be read, although there is something in it with which nothing goes on? Then its goals are there.
pub fn is_damaged(queue: &Value) -> bool {
    !queue["queue"]["problem"].is_null() && !queue["slots"]["taken"].is_null()
}

/// How many goals of a queue are not done
pub fn open(queue: &Value) -> usize {
    let all = list(queue, "goals").iter();
    let count = all.filter(|goal| text(goal, "status") != "done").count();
    let told = number(queue, "open").and_then(|open| usize::try_from(open).ok());
    told.unwrap_or(count)
}

/// How many more columns the names of goals get when those of their queues come before them, if there is room
pub fn more_for_names(object: &Value, width: usize) -> usize {
    match object["queues"].is_array() && width >= 150 {
        true => 8,
        false => 0,
    }
}

/// How a person calls pefleet for a queue
pub fn call(queue: &Value) -> &str {
    queue["queue"]["call"].as_str().unwrap_or("pefleet")
}

/// The goals in one of these states
pub fn goals<'a>(object: &'a Value, states: &[&str]) -> Vec<&'a Value> {
    let goals = list(object, "goals").iter();
    goals
        .filter(|goal| states.contains(&text(goal, "status")))
        .collect()
}

/// Those whose worker has something to do. On an errand, it works while its goal is at a gate.
pub fn at_work(object: &Value) -> Vec<&Value> {
    let goals = list(object, "goals").iter();
    goals
        .filter(|goal| {
            ["launching", "running"].contains(&text(goal, "status"))
                || text(goal, "busy_with") == "errand"
        })
        .collect()
}

/// Those that have begun and are not done
pub fn under_way(object: &Value) -> Vec<&Value> {
    let goals = list(object, "goals").iter();
    goals
        .filter(|goal| !["pending", "done"].contains(&text(goal, "status")))
        .collect()
}

/// Is the goal at a gate where others or its worker have the next move, as the follower says? Then it does not need the
/// person, although `needs_person` is set.
pub fn waits_elsewhere(goal: &Value) -> bool {
    text(&goal["needs_person"], "why") == "gate" && !goal["waits_elsewhere"].is_null()
}

/// Does the worker ask something? On an errand, its goal is at a gate or done.
pub fn at_dialog(goal: &Value) -> bool {
    text(&goal["needs_person"], "why") == "dialog"
}

pub fn holds_up(goal: &Value) -> usize {
    list(goal, "holds_up").len()
}

/// When goals got done, each once. A goal that is gone from the queue is only in `done` or in `wire`.
pub fn done(object: &Value) -> Vec<i64> {
    let mut done = Vec::new();
    for event in list(object, "done") {
        done.push((text(event, "goal"), number(event, "at")));
    }
    for goal in goals(object, &["done"]) {
        done.push((text(goal, "goal"), number(goal, "done_at")));
    }
    for event in list(object, "wire") {
        if text(event, "event") == "done" {
            done.push((text(event, "goal"), number(event, "at")));
        }
    }
    done.sort_unstable();
    done.dedup();
    done.into_iter().filter_map(|(_, at)| at).collect()
}

/// What decides the color of a step
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// The last step, if it needs a resource, such as the trunk
    Last,
    Gate,
    Resource,
    Plain,
    /// The first one of those that need nothing
    First,
}

/// The names of all steps, in the order in which goals come to them
pub struct Steps {
    pub names: Vec<String>,
    kinds: BTreeMap<String, Kind>,
}

impl Steps {
    pub fn of(object: &Value) -> Steps {
        let all = list(object, "goals").iter();
        let all: Vec<&[Value]> = all.map(|goal| list(goal, "steps")).collect();
        let names = merged(&all);
        let mut kinds = BTreeMap::new();
        let mut first = true;
        for name in &names {
            let (mut gate, mut resource, mut in_the_middle) = (false, false, false);
            for steps in &all {
                for (step, n) in steps.iter().zip(1..) {
                    if text(step, "name") == name {
                        gate |= step["gate"] == true;
                        resource |= !list(step, "resources").is_empty();
                        in_the_middle |= n < steps.len();
                    }
                }
            }
            let kind = match (gate, resource) {
                (true, _) => Kind::Gate,
                (_, true) if in_the_middle => Kind::Resource,
                (_, true) => Kind::Last,
                _ if std::mem::take(&mut first) => Kind::First,
                _ => Kind::Plain,
            };
            kinds.insert(name.clone(), kind);
        }
        Steps { names, kinds }
    }

    pub fn kind(&self, name: &str) -> Kind {
        self.kinds.get(name).copied().unwrap_or(Kind::Plain)
    }

    /// The step of a line in `trace`. Its goal can be gone, and then the line alone says what it was.
    pub fn kind_of_trace(&self, line: &Value) -> Kind {
        let known = self.kinds.get(text(line, "step")).copied();
        known.unwrap_or_else(|| {
            let last = number(line, "index").map(|index| index + 1) == number(line, "of");
            match (line["gate"] == true, list(line, "resources").is_empty()) {
                (true, _) => Kind::Gate,
                (_, false) if last => Kind::Last,
                (_, false) => Kind::Resource,
                _ => Kind::Plain,
            }
        })
    }
}

/// One list of names from many: the longest, and each further name before the next one that is known
pub fn merged(lists: &[&[Value]]) -> Vec<String> {
    let mut lists = lists.to_vec();
    lists.sort_by_key(|steps| std::cmp::Reverse(steps.len()));
    let mut names: Vec<String> = Vec::new();
    for steps in lists {
        let mut before = names.len();
        for step in steps.iter().rev() {
            let name = text(step, "name");
            match names.iter().position(|known| known == name) {
                Some(at) => before = at,
                None => names.insert(before, name.into()),
            }
        }
    }
    names
}

/// A line of what waits for what
#[derive(Debug, PartialEq)]
pub enum Wait {
    /// A reason, how many goals it stops, and a remark
    Reason(String, usize, String),
    /// A goal that is not in line itself, but others come after it
    Before(String),
    /// A goal in line
    Goal(String),
    /// A goal that comes after the one above: the lines of the tree, its name, and what else it waits for
    After(String, String, String),
}

/// Each reason once with the goals in line, and below each goal what comes after it
pub fn waits(object: &Value) -> Vec<Wait> {
    let order = words(object, "order");
    let place = |goal: &Value| {
        let name = text(goal, "goal");
        order.iter().position(|next| *next == name)
    };
    let mut waiting = goals(object, &["waiting"]);
    let mut after: BTreeMap<&str, Vec<(&str, String)>> = BTreeMap::new();
    for goal in goals(object, &["pending"]) {
        let all = list(goal, "waits_for").iter();
        let all = all.filter(|wait| text(wait, "kind") == "after");
        let mut all = all.flat_map(|wait| words(wait, "goals"));
        match all.next() {
            Some(first) => {
                let others: Vec<&str> = all.collect();
                let others = match others.len() {
                    0 => String::new(),
                    _ => format!("& {}", others.join(", ")),
                };
                after
                    .entry(first)
                    .or_default()
                    .push((text(goal, "goal"), others));
            }
            None => waiting.push(goal),
        }
    }
    waiting.sort_by_key(|goal| place(goal).unwrap_or(usize::MAX));
    let mut groups: Vec<((String, String), Vec<&str>)> = Vec::new();
    for goal in waiting {
        let why = reason(goal);
        let name = text(goal, "goal");
        match groups.iter_mut().find(|(other, _)| *other == why) {
            Some((_, goals)) => goals.push(name),
            None => groups.push((why, vec![name])),
        }
    }
    groups.sort_by_key(|(_, goals)| std::cmp::Reverse(goals.len()));

    let mut lines = Vec::new();
    for ((why, remark), goals) in groups {
        lines.push(Wait::Reason(why, goals.len(), remark));
        for goal in goals {
            lines.push(Wait::Goal(goal.into()));
            below(goal, " ", &mut after, &mut lines);
        }
    }
    // Under goals that are not in line: those that hold up most first, as in NEEDS YOU
    let mut others: Vec<&Value> = list(object, "goals").iter().collect();
    others.sort_by_key(|goal| std::cmp::Reverse(holds_up(goal)));
    for goal in others {
        let name = text(goal, "goal");
        // A goal that comes after one of these is below that one.
        if after.contains_key(name) && text(goal, "status") != "pending" {
            lines.push(Wait::Before(name.into()));
            below(name, "", &mut after, &mut lines);
        }
    }
    // What is left comes after a goal that is not in the queue, or after itself.
    while let Some(name) = after.keys().next().copied() {
        lines.push(Wait::Before(name.into()));
        below(name, "", &mut after, &mut lines);
    }
    lines
}

/// Takes what it shows out of `after`, so that a circle ends.
fn below<'a>(
    goal: &str,
    lead: &str,
    after: &mut BTreeMap<&'a str, Vec<(&'a str, String)>>,
    lines: &mut Vec<Wait>,
) {
    let next = after.remove(goal).unwrap_or_default();
    let count = next.len();
    for ((name, others), n) in next.into_iter().zip(1..) {
        let (branch, more) = match n == count {
            true => ("└─", "  "),
            false => ("├─", "│ "),
        };
        lines.push(Wait::After(format!("{lead}{branch}"), name.into(), others));
        below(name, &format!("{lead}{more}"), after, lines);
    }
}

/// What a goal in line waits for, and a remark about it
fn reason(goal: &Value) -> (String, String) {
    let all = list(goal, "waits_for");
    let of = |kind: &str| -> Vec<&Value> {
        let all = all.iter();
        all.filter(|wait| text(wait, "kind") == kind).collect()
    };
    let named = |waits: &[&Value]| {
        let names: Vec<&str> = waits.iter().map(|wait| text(wait, "resource")).collect();
        let mut goals: Vec<&str> = waits.iter().flat_map(|wait| words(wait, "goals")).collect();
        goals.sort_unstable();
        goals.dedup();
        (names.join(" + "), goals.join(", "))
    };
    let (held, turns) = (of("resource"), of("turn"));
    if !held.is_empty() {
        let (names, goals) = named(&held);
        return (names, format!("{goals} has it"));
    }
    if !turns.is_empty() {
        let (names, goals) = named(&turns);
        return (names, format!("{goals} goes first"));
    }
    match all.first().map(|wait| text(wait, "kind")) {
        Some("slot") => ("a slot".into(), String::new()),
        Some("check") => ("a check".into(), String::new()),
        Some("usage_limit") => ("the usage limit".into(), String::new()),
        Some("disk") => ("room on the disk".into(), String::new()),
        Some("after") => ("another goal".into(), String::new()),
        Some(other) => (other.into(), String::new()),
        None => ("nothing".into(), "starts with the next round".into()),
    }
}

/// Is this the queue of a sandbox, or are these several of one?
pub fn is_in_sandbox(object: &Value) -> bool {
    let is_one = |object: &Value| object["queue"]["sandbox"].is_string();
    is_one(object) || list(object, "queues").iter().any(is_one)
}
