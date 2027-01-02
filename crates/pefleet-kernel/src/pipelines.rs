//! A pipeline of a person on top of one that comes with pefleet: only what differs is written, and the rest comes from
//! the base. This puts the two together, and says where each step comes from. Finding the files is for the caller.
//!
//! The difference is an object instead of the list of steps:
//!
//! ```json
//! { "base": "quick-pr",
//!   "change": { "impl": { "add_checks": ["deny"], "checks_before": "review/ran", "timeout_min": 240 } },
//!   "insert": [{ "after": "impl", "step": { "name": "deny", "prompt": "Run cargo deny." } }] }
//! ```
//!
//! Nothing can be taken away from the base, because a release would then not reach what was taken away without anybody
//! noticing. A full copy is for that.

use crate::json::{Map, get, items, text};
use crate::problems::KNOWN_KEYS;
use crate::text::visible;
use serde_json::Value;

/// The keys of a change that add to a list of the step, with the key of that list. `artifacts` is in `done_when`.
const ADDS: &[(&str, &str)] = &[
    ("add_checks", "checks"),
    ("add_watch", "watch"),
    ("add_watch_checks", "watch_checks"),
    ("add_approve_if", "approve_if"),
    ("add_resources", "resources"),
    ("add_artifacts", "artifacts"),
];

/// Keys of a step that a change cannot set: setting a list would take away what the base has in it. Every other key of
/// [`KNOWN_KEYS`] has a value that is not a list, so a change can set it. A new key that holds a list belongs here, and
/// into [`ADDS`].
const NOT_SET: &[&str] = &[
    "name",
    "type",
    "done_when",
    "checks",
    "watch",
    "watch_checks",
    "approve_if",
    "resources",
];

/// The key that says where added checks go
const CHECKS_BEFORE: &str = "checks_before";

/// The keys at the top of a difference
const TOP: &[&str] = &["base", "change", "insert"];

/// A pipeline put together with its base
#[derive(Debug, Clone, PartialEq)]
pub struct Composed {
    /// The list of steps, as a goal gets it
    pub steps: Value,
    /// One for each step of the result, in its order
    pub parts: Vec<Part>,
    /// What the difference adds that the base has already, such as `impl: checks: review/ran`. It is left out
    pub left_out: Vec<String>,
}

/// Where a step of the result comes from
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub step: String,
    pub from: From,
}

#[derive(Debug, Clone, PartialEq)]
pub enum From {
    /// The base, unchanged
    Base,
    /// The base, with these changes, such as `checks + deny before review/ran` or `timeout_min 240`
    Changed(Vec<String>),
    /// Written whole in the difference, after this step
    Inserted { after: String },
}

/// Is this the content of a pipeline file that has a base, and not a list of steps? Any object counts, so that one
/// without `base` is refused with a reason, and never taken for no steps.
pub fn has_base(file: &Value) -> bool {
    file.is_object()
}

/// The name of the base. Its form is for the caller to judge, because it finds the file.
pub fn base_name(file: &Value) -> Result<&str, String> {
    match get(file, "base") {
        Value::String(name) if !name.is_empty() => Ok(name),
        Value::Null => Err("it names no base, as in \"base\": \"quick-pr\"".into()),
        other => Err(format!(
            "base has to be the name of a pipeline that comes with pefleet, not {}",
            visible(&other.to_string())
        )),
    }
}

/// Put the difference in `file` together with the steps of the base. `base_name` is only for the messages. Each line
/// of an error is one thing that does not fit.
pub fn compose(base_name: &str, base: &Value, file: &Value) -> Result<Composed, Vec<String>> {
    let theirs = format!("pefleet's {}", visible(base_name));
    let Some(base) = base.as_array().filter(|steps| !steps.is_empty()) else {
        return Err(vec![format!("{theirs} is not a list of steps")]);
    };
    let Some(top) = file.as_object() else {
        return Err(vec!["it is not an object".into()]);
    };
    let mut wrong = Vec::new();
    for key in top.keys().filter(|key| !TOP.contains(&key.as_str())) {
        wrong.push(format!("unknown key {}", quoted(key)));
    }
    let names: Vec<String> = base.iter().map(|step| text(get(step, "name"))).collect();
    let mut steps: Vec<Value> = base.clone();
    // An existing overlay may have different rules for repeating steps.
    // Only an explicit change can opt it into automatic rewinds.
    for step in &mut steps {
        if let Some(fields) = step.as_object_mut() {
            fields.shift_remove("repair_to");
        }
    }
    let mut parts: Vec<Part> = names
        .iter()
        .map(|name| Part {
            step: name.clone(),
            from: From::Base,
        })
        .collect();
    let mut left_out = Vec::new();

    let change = get(file, "change");
    let changes = match change {
        Value::Null => Map::new(),
        Value::Object(changes) => changes.clone(),
        _ => {
            wrong.push("change has to be an object with the names of steps as keys".into());
            Map::new()
        }
    };
    let inserted = |name: &str| {
        let mut steps = items(get(file, "insert")).iter();
        steps.any(|entry| get(get(entry, "step"), "name").as_str() == Some(name))
    };
    for (name, change) in &changes {
        if inserted(name) && !names.contains(name) {
            wrong.push(format!(
                "change of {}: it is a step of your own, so write it whole under insert",
                visible(name)
            ));
            continue;
        }
        let Some(at) = names.iter().position(|known| known == name) else {
            wrong.push(format!(
                "{theirs} has no step {} (it has: {})",
                visible(name),
                visible(&names.join(", "))
            ));
            continue;
        };
        let Some(change) = change.as_object() else {
            wrong.push(format!(
                "change of {}: it has to be an object",
                visible(name)
            ));
            continue;
        };
        match changed(&mut steps[at], change, &mut left_out, name) {
            Ok(said) if said.is_empty() => {}
            Ok(said) => parts[at].from = From::Changed(said),
            Err(lines) => wrong.extend(
                lines
                    .iter()
                    .map(|line| format!("change of {}: {line}", visible(name))),
            ),
        }
    }

    let insert = get(file, "insert");
    if !insert.is_null() && !insert.is_array() {
        wrong.push("insert has to be a list".into());
    }
    for (i, entry) in items(insert).iter().enumerate() {
        let place = format!("insert {}", i + 1);
        let Some(entry) = entry.as_object() else {
            wrong.push(format!(
                "{place}: it has to be an object with after and step"
            ));
            continue;
        };
        for key in entry
            .keys()
            .filter(|key| !["after", "step"].contains(&key.as_str()))
        {
            wrong.push(format!("{place}: unknown key {}", quoted(key)));
        }
        let Some(after) = entry.get("after").and_then(Value::as_str).map(String::from) else {
            wrong.push(format!("{place}: after has to name a step"));
            continue;
        };
        let step = entry.get("step").cloned().unwrap_or(Value::Null);
        let Some(name) = get(&step, "name").as_str().map(String::from) else {
            wrong.push(format!("{place}: step has to be a step with a name"));
            continue;
        };
        if parts.iter().any(|part| part.step == name) {
            wrong.push(format!(
                "{place}: the pipeline has a step {} already. If {theirs} has it now, rename yours",
                visible(&name)
            ));
            continue;
        }
        let Some(at) = parts.iter().position(|part| part.step == after) else {
            let known: Vec<&str> = parts.iter().map(|part| part.step.as_str()).collect();
            wrong.push(format!(
                "{place}: there is no step {} to insert it after (there are: {})",
                visible(&after),
                visible(&known.join(", "))
            ));
            continue;
        };
        // After the step and after all that was inserted after it before, directly or after one of those, so that
        // several keep their order and a step stays right after the one it names
        let mut below = vec![after.clone()];
        let mut at = at + 1;
        while let Some(Part {
            step,
            from: From::Inserted { after },
        }) = parts.get(at)
        {
            if !below.contains(after) {
                break;
            }
            below.push(step.clone());
            at += 1;
        }
        steps.insert(at, step);
        parts.insert(
            at,
            Part {
                step: name,
                from: From::Inserted { after },
            },
        );
    }

    if wrong.is_empty() {
        Ok(Composed {
            steps: Value::Array(steps),
            parts,
            left_out,
        })
    } else {
        Err(wrong.iter().map(|line| visible(line)).collect())
    }
}

/// Change one step of the base. Returns what was changed, as a person reads it.
fn changed(
    step: &mut Value,
    change: &Map,
    left_out: &mut Vec<String>,
    name: &str,
) -> Result<Vec<String>, Vec<String>> {
    let mut wrong = Vec::new();
    let mut said = Vec::new();
    let Some(keys) = step.as_object_mut() else {
        return Err(vec!["the step of the base is not an object".into()]);
    };
    let before = change.get(CHECKS_BEFORE);
    if before.is_some() && !change.contains_key("add_checks") {
        wrong.push(format!("{CHECKS_BEFORE} is only for add_checks"));
    }
    for (key, value) in change {
        if key == CHECKS_BEFORE {
            continue;
        }
        if value.is_null() {
            wrong.push(format!(
                "{} is null. Nothing can be taken away from the base: copy the whole pipeline for that",
                quoted(key)
            ));
            continue;
        }
        if let Some((_, list)) = ADDS.iter().find(|(add, _)| add == key) {
            let Some(added) = value.as_array() else {
                wrong.push(format!("{} has to be a list", quoted(key)));
                continue;
            };
            if added.is_empty() {
                continue;
            }
            let mut at_end = Vec::new();
            let target = if *list == "artifacts" {
                let done_when = keys
                    .entry("done_when")
                    .or_insert_with(|| Value::Object(Map::new()));
                let Some(done_when) = done_when.as_object_mut() else {
                    wrong.push("done_when of the base is not an object".into());
                    continue;
                };
                done_when
                    .entry("artifacts")
                    .or_insert_with(|| Value::Array(Vec::new()))
            } else {
                keys.entry(*list)
                    .or_insert_with(|| Value::Array(Vec::new()))
            };
            let Some(entries) = target.as_array_mut() else {
                wrong.push(format!("{list} of the base is not a list"));
                continue;
            };
            for entry in added {
                let known = entries
                    .iter()
                    .chain(&at_end)
                    .find(|known| run(known) == run(entry));
                match known {
                    None => at_end.push(entry.clone()),
                    // The base has it now, which is what was wanted.
                    Some(known) if known == entry && !at_end.contains(entry) => {
                        left_out.push(format!("{}: {list}: {}", visible(name), run(entry)));
                    }
                    Some(known) if known == entry => {
                        wrong.push(format!("{} has {} twice", quoted(key), run(entry)));
                    }
                    Some(_) => wrong.push(format!(
                        "{list} has {} already, but not as in {}. Take it out of {}, or copy the whole pipeline",
                        run(entry),
                        quoted(key),
                        quoted(key)
                    )),
                }
            }
            let place = match (key.as_str(), before) {
                ("add_checks", Some(before)) => {
                    let wanted = before.as_str().unwrap_or_default();
                    let found = entries.iter().position(|known| run(known) == wanted);
                    match found {
                        Some(at) if !wanted.is_empty() => Some(at),
                        _ => {
                            let known: Vec<String> = entries.iter().map(run).collect();
                            wrong.push(format!(
                                "{CHECKS_BEFORE}: the step has no check {} (it has: {})",
                                text(before),
                                known.join(", ")
                            ));
                            continue;
                        }
                    }
                }
                _ => None,
            };
            if at_end.is_empty() {
                continue;
            }
            let shown: Vec<String> = at_end.iter().map(run).collect();
            let mut line = format!("{list} + {}", shown.join(", "));
            if let (Some(_), Some(before)) = (place, before) {
                line += &format!(" before {}", text(before));
            }
            let place = place.unwrap_or(entries.len());
            entries.splice(place..place, at_end);
            said.push(line);
            continue;
        }
        if NOT_SET.contains(&key.as_str()) {
            let hint = match ADDS.iter().find(|(_, list)| list == key) {
                Some((add, _)) => format!("Use {add} to add to it. "),
                None => String::new(),
            };
            wrong.push(format!(
                "{} cannot be changed. {hint}To take something away, copy the whole pipeline",
                quoted(key)
            ));
            continue;
        }
        if !KNOWN_KEYS.contains(&key.as_str()) {
            wrong.push(format!("unknown key {}", quoted(key)));
            continue;
        }
        // A step has one of the two.
        let other = match key.as_str() {
            "prompt" => Some("prompt_file"),
            "prompt_file" => Some("prompt"),
            _ => None,
        };
        if let Some(other) = other {
            keys.shift_remove(other);
        }
        keys.insert(key.clone(), value.clone());
        said.push(match value {
            Value::String(_) => format!("{key} set"),
            value => format!("{key} {value}"),
        });
    }
    if wrong.is_empty() {
        Ok(said)
    } else {
        Err(wrong)
    }
}

/// The name of a check, a watcher or another entry of a list
fn run(entry: &Value) -> String {
    match entry {
        Value::String(name) => name.clone(),
        other => text(get(other, "run")),
    }
}

fn quoted(key: &str) -> String {
    Value::String(key.into()).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every key of a step is either set by a change or refused, and every list that can be added to is refused as a
    /// whole.
    #[test]
    fn every_key_of_a_step_has_a_place() {
        for (_, list) in ADDS {
            assert!(*list == "artifacts" || NOT_SET.contains(list), "{list}");
        }
        for key in NOT_SET {
            assert!(KNOWN_KEYS.contains(key), "{key}");
        }
    }
}
