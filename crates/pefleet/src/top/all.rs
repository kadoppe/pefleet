//! Several queues in one view: one object out of those of all queues, so that each panel works as for a single one.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value, json};

use crate::screen::cut;

use super::object::{list, number, numbers, open, text};

/// As many events as a single object has
const EVENTS: usize = 100;

/// One object with the goals of all of these, each with the name of its queue before its own. `queues` has what is
/// different for each queue. `now` only counts without any object.
pub fn merged(objects: &[&Value], now: i64) -> Value {
    let names = names(objects);
    let as_of = objects.iter().filter_map(|object| number(object, "as_of"));
    let as_of = as_of.max().unwrap_or(now);
    let parts = objects.iter().zip(&names);
    let parts: Vec<Value> = parts
        .map(|(object, name)| with_name(object, name))
        .collect();
    let all = |key: &str| -> Vec<Value> {
        let lists = parts.iter().flat_map(|part| list(part, key));
        lists.cloned().collect()
    };
    let sum = |key: &str| -> i64 {
        let numbers = parts.iter();
        numbers.filter_map(|part| number(&part["slots"], key)).sum()
    };
    let least = |key: &str| parts.iter().filter_map(|part| number(part, key)).min();
    let mut wire = all("wire");
    wire.sort_by_key(|event| number(event, "at"));
    wire.drain(..wire.len().saturating_sub(EVENTS));
    let queues: Vec<Value> = parts
        .iter()
        .map(|part| {
            json!({"as_of": part["as_of"], "queue": part["queue"], "daemon": part["daemon"], "slots": part["slots"],
                "bottleneck": part["bottleneck"], "disk": part["disk"], "open": open(part)})
        })
        .collect();
    json!({
        "as_of": as_of,
        "queues": queues,
        "slots": {"limit": sum("limit"), "taken": sum("taken")},
        "resources": all("resources"),
        "order": all("order"),
        "bottleneck": bottleneck(&parts),
        "goals": all("goals"),
        "pulse": pulse(&parts, as_of),
        // Before this, nobody knows anything. Of some queues, more may be missing.
        "history_since": least("history_since"),
        "span": least("span"),
        "trace": all("trace"),
        "done": all("done"),
        "wire": wire,
    })
}

/// How the view calls each goal of a queue
pub fn in_queue(queue: &str, goal: &str) -> String {
    format!("{queue}/{goal}")
}

/// The same for what is counted by goal outside of the object
pub fn turns<'a>(
    queues: impl Iterator<Item = (&'a Value, &'a BTreeMap<String, usize>)>,
) -> BTreeMap<String, usize> {
    let (objects, turns): (Vec<&Value>, Vec<_>) = queues.unzip();
    let names = names(&objects);
    let turns = turns.into_iter().zip(&names);
    turns
        .flat_map(|(turns, name)| {
            let turns = turns.iter();
            turns.map(move |(goal, count)| (in_queue(name, goal), *count))
        })
        .collect()
}

/// So wide can the name of a queue be, because the column for goals needs room for the goal too.
const NAME: usize = 10;

/// A name for each queue. Long ones are cut if they are still different then.
pub fn names(objects: &[&Value]) -> Vec<String> {
    let whole = whole_names(objects);
    let short: Vec<String> = whole.iter().map(|name| cut(name, NAME)).collect();
    let is_alone = |name: &String| short.iter().filter(|other| *other == name).count() == 1;
    let names = whole.into_iter().zip(&short);
    names
        .map(|(whole, short)| {
            if is_alone(short) {
                short.clone()
            } else {
                whole
            }
        })
        .collect()
}

/// That of its project, with as much of the path before it as it takes to tell two apart
fn whole_names(objects: &[&Value]) -> Vec<String> {
    let queue = |at: usize| &objects[at]["queue"];
    let longer = |at: usize, parts: usize| {
        let home = Path::new(text(queue(at), "home"));
        let dir = home.parent().filter(|_| home.ends_with(".pefleet"));
        let dir: Vec<_> = dir.unwrap_or(home).iter().collect();
        let end = &dir[dir.len().saturating_sub(parts)..];
        end.iter().collect::<std::path::PathBuf>()
    };
    let name = |at: usize| text(queue(at), "name");
    (0..objects.len())
        .map(|at| {
            let others =
                (0..objects.len()).filter(|other| *other != at && name(*other) == name(at));
            let others: Vec<usize> = others.collect();
            if others.is_empty() {
                return name(at).into();
            }
            let most = text(queue(at), "home").matches('/').count() + 1;
            let is_enough = |parts: &usize| {
                let own = longer(at, *parts);
                others.iter().all(|other| longer(*other, *parts) != own)
            };
            match (2..=most).find(is_enough) {
                Some(parts) => longer(at, parts).to_string_lossy().into_owned(),
                None => text(queue(at), "home").into(),
            }
        })
        .collect()
}

/// The object of one queue, with the name of the queue before the name of each goal
fn with_name(object: &Value, name: &str) -> Value {
    let mut object = object.clone();
    let rename = |goal: &mut Value| {
        if let Some(text) = goal.as_str() {
            *goal = in_queue(name, text).into();
        }
    };
    let rename_all = |goals: Option<&mut Value>| {
        let goals = goals.and_then(Value::as_array_mut);
        goals.into_iter().flatten().for_each(rename);
    };
    for key in ["goals", "trace", "done", "wire"] {
        for one in object[key].as_array_mut().into_iter().flatten() {
            one.get_mut("goal").into_iter().for_each(rename);
        }
    }
    for goal in object["goals"].as_array_mut().into_iter().flatten() {
        rename_all(goal.get_mut("holds_up"));
        let waits = goal.get_mut("waits_for").and_then(Value::as_array_mut);
        for wait in waits.into_iter().flatten() {
            rename_all(wait.get_mut("goals"));
        }
    }
    for resource in object["resources"].as_array_mut().into_iter().flatten() {
        rename_all(resource.get_mut("held_by"));
    }
    rename_all(object.get_mut("order"));
    if let Some(jam) = object.get_mut("bottleneck").filter(|jam| jam.is_object()) {
        rename_all(jam.get_mut("goals"));
        // Another queue may have another resource of that name.
        jam["queue"] = name.into();
    }
    // Each queue has its own settings.
    let quiet_from = object["quiet_from"].clone();
    for goal in object["goals"].as_array_mut().into_iter().flatten() {
        if goal.is_object() {
            goal["quiet_from"] = quiet_from.clone();
        }
    }
    if object["queue"].is_object() {
        object["queue"]["name"] = name.into();
    } else {
        object["queue"] = json!({"name": name});
    }
    object
}

/// Each queue has its own. Only a resource has a word in the view, so the largest of those comes first.
fn bottleneck(parts: &[Value]) -> Value {
    let jams = parts.iter().map(|part| &part["bottleneck"]);
    let size = |jam: &&Value| (text(jam, "kind") == "resource", list(jam, "goals").len());
    let largest = jams.filter(|jam| jam.is_object()).max_by_key(size);
    largest.cloned().unwrap_or_default()
}

/// The records of all queues. The last number of each object is for the part of time that its `as_of` is in, and not all
/// objects are from the same moment.
fn pulse(parts: &[Value], as_of: i64) -> Value {
    let every = parts
        .iter()
        .find_map(|part| number(&part["pulse"], "every"));
    let every = every.unwrap_or(5).max(1);
    let mut sums: Vec<f64> = Vec::new();
    for part in parts {
        let pulse = &part["pulse"];
        let Some(now) = number(part, "as_of").filter(|_| number(pulse, "every") == Some(every))
        else {
            continue;
        };
        let late = as_of.div_euclid(every) - now.div_euclid(every);
        let counts = numbers(pulse, "counts");
        // So old that nothing of it is left
        let Some(late) = usize::try_from(late)
            .ok()
            .filter(|late| *late < counts.len())
        else {
            continue;
        };
        // From now backwards
        sums.resize(sums.len().max(counts.len()), 0.0);
        for (count, sum) in counts.iter().rev().zip(&mut sums[late..]) {
            *sum += count;
        }
    }
    sums.reverse();
    json!({"every": every, "counts": sums})
}
