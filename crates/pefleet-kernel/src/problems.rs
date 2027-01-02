//! What is wrong with a queue. This looks at the JSON and not at [`crate::Queue`], because it has to report
//! values of a wrong type too.

use crate::json::{alt, get, items, order, same, text, truthy};
use crate::queue::{check_version, minutes};
use crate::review::NEEDS_REVIEW;
use crate::rules::dependency;
use crate::text::visible;
use serde_json::{Value, json};

/// How the line about goals that wait for each other begins. It names all goals that cannot be resolved, so it changes
/// with each repair.
pub(crate) const CYCLE: &str = "dependencies form a cycle or cannot be resolved";

/// Adds the problems of one goal. Gets the goal and its ID.
type PerGoal<'a> = dyn Fn(&Value, &str, &mut Vec<String>) -> Result<(), String> + 'a;

/// The problems of a queue, one per line. Fails on values that are too far from what is expected to say
/// anything about them.
pub fn problems(queue: &Value) -> Result<Vec<String>, String> {
    // Names and other values can come from a pipeline that nobody has looked at.
    match found(queue) {
        Ok(lines) => Ok(lines.iter().map(|line| visible(line)).collect()),
        Err(why) => Err(visible(&why)),
    }
}

fn found(queue: &Value) -> Result<Vec<String>, String> {
    check_version(queue)?;
    let goals = each(field(queue, "goals")?)?;
    let ids = goals
        .iter()
        .map(|g| field(g, "id"))
        .collect::<Result<Vec<_>, _>>()?;
    let mut out = duplicates(&ids, "duplicate ID");
    for (goal, id) in goals.iter().zip(&ids) {
        if !is_id(string(id)?, 29) {
            out.push(format!("malformed ID: {}", text(id)));
        }
        // What follows reads the goal as an object
        goal.as_object().ok_or("a goal is not an object")?;
    }

    let all = |check: &PerGoal<'_>| {
        let mut found = Vec::new();
        for goal in &goals {
            check(goal, &text(get(goal, "id")), &mut found)?;
        }
        Ok::<_, String>(found)
    };
    let has = |goal: &Value, key: &str| goal.get(key).is_some();

    // A goal with a repository has a branch that git accepted.
    out.extend(all(&|goal, id, out| {
        let branch = get(goal, "branch");
        let good = branch.is_null() || branch.as_str().is_some_and(is_branch);
        if get(goal, "repo").is_null() && !good {
            out.push(format!("{id}: malformed branch: {}", text(branch)));
        }
        Ok(())
    })?);
    // A goal that names the pull request it works on works on that pull request's branch, and on no other.
    out.extend(all(&|goal, id, out| {
        if !has(goal, "pull_request") {
            return Ok(());
        }
        let address = get(goal, "pull_request").as_str().unwrap_or_default();
        if address.is_empty() || address.chars().any(char::is_whitespace) {
            out.push(format!("{id}: pull_request must be one address on one line"));
        }
        if get(goal, "branch").is_null() {
            out.push(format!(
                "{id}: pull_request needs branch, the branch of that pull request"
            ));
        }
        for step in get(goal, "steps").as_array().into_iter().flatten() {
            if get(step, "any_branch") == &Value::Bool(true) {
                let name = text(get(step, "name"));
                out.push(format!(
                    "{id}: a goal with pull_request works on that branch only, so step {name} cannot have any_branch"
                ));
            }
        }
        Ok(())
    })?);
    out.extend(all(&|goal, id, out| {
        if has(goal, "agent_args") && !get(goal, "agent_args").is_string() {
            out.push(format!("{id}: agent_args must be a string"));
        }
        let kind = get(goal, "agent_kind");
        if has(goal, "agent_kind") && kind.as_str().is_none_or(|kind| kind.trim().is_empty()) {
            out.push(format!("{id}: agent_kind must be the name of an agent"));
        }
        Ok(())
    })?);
    out.extend(all(&|goal, id, out| {
        let theme = get(goal, "theme");
        if !theme.is_null() && !theme.as_str().is_some_and(is_theme) {
            out.push(format!("{id}: malformed theme: {}", text(theme)));
        }
        Ok(())
    })?);
    out.extend(all(&|goal, id, out| {
        for path in list(goal, "copy")? {
            let p = string(path)?;
            if p.is_empty() || p.starts_with('/') || has_parent(p) || is_in_git(p) {
                out.push(format!(
                    "{id}: copy accepts only relative paths inside the repository: {p}"
                ));
            }
        }
        Ok(())
    })?);
    out.extend(all(&|goal, id, out| {
        let backend = get(goal, "backend");
        // Whether there is such a terminal is for the caller to find out.
        if has(goal, "backend") && backend.as_str().is_none_or(str::is_empty) {
            out.push(format!("{id}: invalid backend: {}", text(backend)));
        }
        Ok(())
    })?);
    out.extend(all(&|goal, id, out| {
        if has(goal, "setup") && !get(goal, "setup").is_string() {
            out.push(format!("{id}: setup must be a string (a shell command)"));
        }
        Ok(())
    })?);
    out.extend(all(&|goal, id, out| {
        for dep in list(goal, "after")? {
            if !is_dependency(string(dep)?) {
                out.push(format!("{id}: malformed entry in after: {}", text(dep)));
            }
        }
        Ok(())
    })?);
    out.extend(all(&|goal, id, out| {
        for dep in list(goal, "after")? {
            let (target, _) = dependency(string(dep)?);
            if !ids.iter().any(|i| *i == target) {
                out.push(format!("{id}: unknown goal in after: {}", text(dep)));
            }
        }
        Ok(())
    })?);
    out.extend(all(&|goal, id, out| {
        for dep in list(goal, "after")? {
            let (target, Some(step)) = dependency(string(dep)?) else {
                continue;
            };
            let Some(target) = goals.iter().find(|g| get(g, "id") == target) else {
                continue;
            };
            let steps = alt(get(target, "steps"), &json!([])).clone();
            let position = each(&steps)?
                .iter()
                .map(|s| Ok(same(field(s, "name")?, &step.into())))
                .collect::<Result<Vec<_>, String>>()?
                .iter()
                .position(|found| *found);
            match position {
                None => out.push(format!("{id}: unknown step in after: {}", text(dep))),
                Some(0) => out.push(format!(
                    "{id}: after cannot name the first step (it counts as reached before the goal starts): {}",
                    text(dep)
                )),
                Some(_) => {}
            }
        }
        Ok(())
    })?);
    out.extend(all(&step_problems)?);
    out.extend(cycle(&goals)?);
    Ok(out)
}

fn step_problems(goal: &Value, id: &str, out: &mut Vec<String>) -> Result<(), String> {
    let steps = get(goal, "steps");
    if steps.is_null() {
        return Ok(());
    }
    let steps = match steps {
        Value::Array(steps) if !steps.is_empty() => steps,
        _ => {
            out.push(format!(
                "{id}: steps must be an array with at least one element"
            ));
            return Ok(());
        }
    };
    let none = json!([]);
    let name = |step: &Value| text(get(step, "name"));
    let work = |step: &Value| {
        let kind = get(step, "type");
        !truthy(kind) || kind == "agent"
    };
    let names = steps
        .iter()
        .map(|s| field(s, "name"))
        .collect::<Result<Vec<_>, _>>()?;
    out.extend(duplicates(&names, &format!("{id}: duplicate step name")));
    for step in steps {
        let name = get(step, "name");
        if !is_id(string(alt(name, &"".into()))?, 24) {
            out.push(format!("{id}: malformed step name: {}", text(name)));
        }
    }
    for step in steps {
        if !work(step) && get(step, "type") != "gate" {
            let kind = text(get(step, "type"));
            out.push(format!(
                "{id}: step {} has an invalid type: {kind}",
                name(step)
            ));
        }
    }
    for step in steps {
        let flag = |key| matches!(get(step, key), Value::Null | Value::Bool(_));
        if !flag("push") || !flag("any_branch") {
            let name = name(step);
            out.push(format!(
                "{id}: step {name}: push and any_branch must be true or false"
            ));
        }
    }
    for (i, step) in steps.iter().enumerate() {
        let wrong = match get(step, "past_limit") {
            Value::Null | Value::Bool(false) => continue,
            Value::Bool(true) if !work(step) || i + 1 < steps.len() => {
                "past_limit is only for a work step that is the last step"
            }
            Value::Bool(true) if items(get(step, "resources")).is_empty() => {
                "past_limit needs resources of the step, which keep such steps apart"
            }
            Value::Bool(true) => continue,
            _ => "past_limit must be true or false",
        };
        out.push(format!("{id}: step {}: {wrong}", name(step)));
    }
    for step in steps {
        let wrong = match get(step, "quick_decision") {
            Value::Bool(true) if work(step) => "quick_decision is only for a gate",
            Value::Null | Value::Bool(_) => continue,
            _ => "quick_decision must be true or false",
        };
        out.push(format!("{id}: step {}: {wrong}", name(step)));
    }
    for (i, step) in steps.iter().enumerate() {
        let after_work = i > 0 && work(&steps[i - 1]);
        let wrong = match get(step, "only_if_asked") {
            Value::Null | Value::Bool(false) => continue,
            // Only a worker can say whether it asks something.
            Value::Bool(true) if work(step) || !after_work => {
                "only_if_asked is only for a gate right after a work step"
            }
            Value::Bool(true) if !get(step, "approve_if").is_null() => {
                "only_if_asked and approve_if cannot be together, because no program can answer a question"
            }
            Value::Bool(true) => continue,
            _ => "only_if_asked must be true or false",
        };
        out.push(format!("{id}: step {}: {wrong}", name(step)));
    }
    for step in steps {
        let wrong = match get(step, NEEDS_REVIEW) {
            Value::Null | Value::Bool(false) => continue,
            Value::Bool(true) if work(step) => "needs_review is only for a gate",
            Value::Bool(true) if truthy(get(step, "only_if_asked")) => {
                "needs_review and only_if_asked cannot be together, because a review does not answer a question"
            }
            Value::Bool(true) if truthy(get(step, "quick_decision")) => {
                "needs_review and quick_decision cannot be together, because a review takes longer than a minute"
            }
            Value::Bool(true) if !get(step, "approve_if").is_null() => {
                "needs_review and approve_if cannot be together, because no program can review for a person"
            }
            Value::Bool(true) => continue,
            _ => "needs_review must be true or false",
        };
        out.push(format!("{id}: step {}: {wrong}", name(step)));
    }
    for (i, step) in steps.iter().enumerate() {
        if !get(step, "repair_to").is_null() && repair_route(steps, i).is_none() {
            out.push(format!("{id}: step {}: repair_to requires a final local step, an earlier work step, a safe evidence filename and blocking checks on both sides of mandatory review without watchers", name(step)));
        }
        let value = get(step, "gate_again_min");
        let after_gate = i > 0 && get(&steps[i - 1], "type") == "gate";
        let for_questions = i > 0 && truthy(get(&steps[i - 1], "only_if_asked"));
        let wrong = match value {
            Value::Null => continue,
            _ if !work(step) || !after_gate => {
                "gate_again_min is only for a work step right after a gate"
            }
            // The goal may never have been there, and a person there answers questions.
            _ if for_questions => "gate_again_min cannot come after a gate with only_if_asked",
            _ if items(get(step, "resources")).is_empty() => {
                "gate_again_min needs resources of the step, which the goal gives up at the gate"
            }
            _ if minutes(value).is_some_and(|min| min > 0.0) => continue,
            _ => "gate_again_min must be a number of minutes above 0",
        };
        out.push(format!("{id}: step {}: {wrong}", name(step)));
    }
    for step in steps.iter().filter(|s| !get(s, "checks").is_null()) {
        let name = name(step);
        if !work(step) {
            out.push(format!("{id}: {name} is a gate and cannot have checks"));
        } else if !get(step, "checks").is_array() {
            out.push(format!("{id}: step {name}: checks must be an array"));
        } else {
            for bad in bad_checks(get(step, "checks"))? {
                out.push(format!("{id}: step {name} has an invalid check: {bad}"));
            }
        }
    }
    for step in steps {
        let (watch, checks) = (get(step, "watch"), get(step, "watch_checks"));
        if watch.is_null() && checks.is_null() {
            continue;
        }
        let name = name(step);
        let (watch, given) = (alt(watch, &none), !checks.is_null());
        let checks = alt(checks, &none);
        if get(step, "type") != "gate" {
            out.push(format!(
                "{id}: {name} is not a gate and cannot have watch or watch_checks"
            ));
        } else if !watch.is_array() || !checks.is_array() {
            out.push(format!(
                "{id}: step {name}: watch and watch_checks must be arrays"
            ));
        } else if items(watch).is_empty() {
            if given {
                out.push(format!("{id}: step {name} has watch_checks but no watch"));
            }
        } else {
            for watcher in items(watch).iter().filter(|w| !is_extension(w)) {
                out.push(format!(
                    "{id}: step {name} has an invalid watcher: {watcher}"
                ));
            }
            for bad in bad_checks(checks)? {
                out.push(format!("{id}: step {name} has an invalid check: {bad}"));
            }
        }
    }
    for step in steps.iter().filter(|s| !get(s, "approve_if").is_null()) {
        let (name, conditions) = (name(step), get(step, "approve_if"));
        if get(step, "type") != "gate" {
            out.push(format!(
                "{id}: {name} is not a gate and cannot have approve_if"
            ));
        } else if !conditions.is_array() {
            out.push(format!(
                "{id}: step {name}: approve_if must be an array of names"
            ));
        } else if items(conditions).is_empty() {
            // Nobody would have to agree.
            out.push(format!("{id}: step {name}: approve_if names no condition"));
        }
        for bad in items(conditions) {
            if !bad.as_str().is_some_and(is_condition) {
                out.push(format!(
                    "{id}: step {name} has an invalid condition: {bad} (its name has to begin with {CONDITION}/)"
                ));
            }
        }
    }
    if !work(&steps[0]) {
        out.push(format!("{id}: the first step must be a work step"));
    }
    let given = |step: &Value, key| {
        let value = get(step, key);
        truthy(value) && value != ""
    };
    for step in steps {
        if work(step) && !given(step, "prompt") && !given(step, "prompt_file") {
            out.push(format!("{id}: step {} has no prompt", name(step)));
        }
    }
    for step in steps {
        if given(step, "prompt") && given(step, "prompt_file") {
            out.push(format!(
                "{id}: step {} has both prompt and prompt_file",
                name(step)
            ));
        }
    }
    for step in steps {
        let file = get(step, "prompt_file");
        if !file.is_null() && file.as_str().is_none_or(has_parent) {
            let (name, file) = (name(step), text(file));
            out.push(format!("{id}: step {name}: malformed prompt_file: {file}"));
        }
    }
    Ok(())
}

/// Everything that a step can have. A new key has to be added here, or nobody can use it.
pub const KNOWN_KEYS: &[&str] = &[
    "name",
    "type",
    "prompt",
    "prompt_file",
    "done_when",
    "resources",
    "past_limit",
    "gate_again_min",
    "repair_to",
    "checks",
    "timeout_min",
    "push",
    "any_branch",
    "hold",
    "note",
    "quick_decision",
    "only_if_asked",
    "no_pr",
    "approve_if",
    NEEDS_REVIEW,
    "watch",
    "watch_checks",
];

/// The keys of steps that nothing here reads, one line for each. Such a key is misspelled, belongs to a newer version,
/// or is somebody's own. `problems` does not look for them, because it stops the rounds, and the queue may have been
/// written by a newer version. What is no step or no check is for `problems` to report.
pub fn unknown_keys(steps: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for (i, step) in items(steps).iter().enumerate() {
        let name = get(step, "name").as_str().map(String::from);
        let name = name.unwrap_or_else(|| (i + 1).to_string());
        let mut look = |value: &Value, known: &[&str], place: &str| {
            let keys = value.as_object().into_iter().flat_map(|map| map.keys());
            for key in keys.filter(|key| !known.contains(&key.as_str())) {
                let line = format!("step {name}: unknown key {}{place}", json!(key));
                out.push(visible(&line));
            }
        };
        look(step, KNOWN_KEYS, "");
        look(get(step, "done_when"), &["artifacts"], " in done_when");
        for key in ["checks", "watch_checks"] {
            for check in items(get(step, key)) {
                look(
                    check,
                    &["run", "on_fail", "exclusive"],
                    &format!(" in {key}"),
                );
            }
        }
    }
    out
}

/// Whichever step a dependency names, the other goal has to have started. A cycle between steps therefore
/// always shows up as a cycle between goals.
fn cycle(goals: &[&Value]) -> Result<Option<String>, String> {
    let mut left = Vec::new();
    for goal in goals {
        let after = list(goal, "after")?;
        let after = after
            .iter()
            .map(|dep| Ok(dependency(string(dep)?).0))
            .collect::<Result<Vec<_>, String>>()?;
        left.push((string(get(goal, "id"))?, after));
    }
    let mut ok: Vec<&str> = Vec::new();
    loop {
        let ready = |after: &[&str]| after.iter().all(|a| ok.contains(a));
        let (free, rest): (Vec<_>, Vec<_>) = left.into_iter().partition(|(_, after)| ready(after));
        if free.is_empty() {
            let ids: Vec<&str> = rest.iter().map(|(id, _)| *id).collect();
            return Ok((!ids.is_empty()).then(|| {
                let ids = ids.join(", ");
                format!("{CYCLE}: {ids}")
            }));
        }
        let free: Vec<&str> = free.into_iter().map(|(id, _)| id).collect();
        // Of several goals with one ID, all count as resolved with the first.
        left = rest
            .into_iter()
            .filter(|(id, _)| !free.contains(id))
            .collect();
        ok.extend(free);
    }
}

/// Unfinished goals that would work on the same branch. Only `add` and `check` report this. It does not stop
/// the rounds, because git refuses the second worktree and the goal is then parked.
pub fn branch_clashes(queue: &Value, prefix: &str) -> Vec<String> {
    let goals = items(get(queue, "goals")).iter();
    let mut used: Vec<(Value, &Value)> = goals
        .filter(|g| get(g, "status") != "done")
        .map(|g| {
            let repo = alt(get(g, "repo"), get(g, "cwd")).clone();
            let id = text(get(g, "id"));
            let branch = alt(get(g, "branch"), &format!("{prefix}{id}").into()).clone();
            (json!([repo, branch]), g)
        })
        .collect();
    used.sort_by(|a, b| order(&a.0, &b.0));
    used.chunk_by(|a, b| same(&a.0, &b.0))
        .filter(|group| group.len() > 1)
        .map(|group| {
            let ids: Vec<String> = group.iter().map(|(_, g)| text(get(g, "id"))).collect();
            let branch = text(&group[0].0[1]);
            let line = format!("several goals use the branch {branch}: {}", ids.join(", "));
            visible(&line)
        })
        .collect()
}

// --- Reading values. A missing one is null, and one of the wrong type is an error ---

/// `.key`, which fails for anything but an object or null
fn field<'a>(value: &'a Value, key: &str) -> Result<&'a Value, String> {
    match value {
        Value::Object(_) | Value::Null => Ok(get(value, key)),
        _ => Err(format!("cannot read {key} of {value}")),
    }
}

/// `.[]`, which also gives the values of an object
fn each(value: &Value) -> Result<Vec<&Value>, String> {
    match value {
        Value::Array(list) => Ok(list.iter().collect()),
        Value::Object(map) => Ok(map.values().collect()),
        _ => Err(format!("not a list: {value}")),
    }
}

/// `(.key // [])[]`
fn list<'a>(goal: &'a Value, key: &str) -> Result<Vec<&'a Value>, String> {
    let value = get(goal, key);
    if truthy(value) {
        each(value)
    } else {
        Ok(Vec::new())
    }
}

fn string(value: &Value) -> Result<&str, String> {
    value
        .as_str()
        .ok_or_else(|| format!("not a string: {value}"))
}

/// One line for each value that occurs more than once
fn duplicates(values: &[&Value], what: &str) -> Vec<String> {
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| order(a, b));
    let groups = sorted.chunk_by(|a, b| same(a, b));
    groups
        .filter(|group| group.len() > 1)
        .map(|group| format!("{what}: {}", text(group[0])))
        .collect()
}

fn bad_checks(checks: &Value) -> Result<Vec<String>, String> {
    let bad = |check: &&Value| {
        let name = if check.is_string() {
            check
        } else {
            get(check, "run")
        };
        let on_fail = get(check, "on_fail");
        let exclusive = get(check, "exclusive");
        let exclusive_ok = exclusive.is_null() || exclusive.as_str().is_some_and(|s| !s.is_empty());
        !is_extension(name)
            || !(!truthy(on_fail) || on_fail == "park" || on_fail == "warn")
            || !exclusive_ok
    };
    Ok(each(checks)?
        .into_iter()
        .filter(bad)
        .map(Value::to_string)
        .collect())
}

// --- Patterns. `$` stands for the end, or for a newline at the end ---

fn line(s: &str) -> &str {
    s.strip_suffix('\n').unwrap_or(s)
}

/// `^[a-z][a-z0-9-]{0,MAX-1}$`
pub(crate) fn is_id(s: &str, max: usize) -> bool {
    let s = line(s);
    s.starts_with(|c: char| c.is_ascii_lowercase())
        && s.len() <= max
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The name of a theme has the form of an ID.
pub(crate) fn is_theme(s: &str) -> bool {
    is_id(s, 29) && !s.ends_with('\n')
}

/// `^[A-Za-z0-9_][A-Za-z0-9._/-]*$`
fn is_branch(s: &str) -> bool {
    let s = line(s);
    s.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b))
}

/// `^[a-z0-9][a-z0-9_.-]*(/[a-z0-9][a-z0-9_.-]*)*$`, for strings only
fn is_extension(name: &Value) -> bool {
    let part = |s: &str| {
        s.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b))
    };
    name.as_str().is_some_and(|s| line(s).split('/').all(part))
}

/// The directory of the extensions that can open a gate
const CONDITION: &str = "gate";

/// An extension that only answers, and whose yes is meant for a gate. A check can say yes because it has nothing to do,
/// and some do more than answer.
pub(crate) fn is_condition(name: &str) -> bool {
    let rest = name.strip_prefix(CONDITION);
    rest.is_some_and(|rest| rest.starts_with('/')) && is_extension(&name.into())
}

/// `^[^@]+(@[^@]+)?$`
fn is_dependency(s: &str) -> bool {
    let parts: Vec<&str> = s.split('@').collect();
    parts.len() <= 2 && parts.iter().all(|p| !p.is_empty())
}

/// `(^|/)\.\.(/|$)`
fn has_parent(s: &str) -> bool {
    line(s).split('/').any(|part| part == "..")
}

/// `^\.git(/|$)`
fn is_in_git(s: &str) -> bool {
    line(s).split('/').next() == Some(".git")
}

/// Resolve the route again from the effective steps on each attempt.
pub(crate) fn repair_route(steps: &[Value], at: usize) -> Option<(usize, &str)> {
    let source = steps.get(at)?;
    let route = source.get("repair_to")?.as_object()?;
    let name = route.get("step")?.as_str()?;
    let file = route.get("evidence")?.as_str()?;
    let work = |s: &Value| get(s, "type").is_null() || get(s, "type") == "agent";
    let blocks = |s: &Value| {
        items(get(s, "checks"))
            .iter()
            .any(|c| c.is_string() || (get(c, "run").is_string() && get(c, "on_fail") != "warn"))
    };
    let gate = at.checked_sub(1)?;
    let mut matches = steps
        .iter()
        .enumerate()
        .filter(|(_, s)| get(s, "name") == name);
    let (to, _) = matches.next()?;
    (route.len() == 2
        && is_id(file, 64)
        && !file.contains('\n')
        && matches.next().is_none()
        && to < gate
        && at + 1 == steps.len()
        && work(source)
        && steps[to..gate].iter().all(work)
        && blocks(&steps[gate - 1])
        && blocks(source)
        && get(&steps[gate], "type") == "gate"
        && !truthy(get(&steps[gate], "only_if_asked"))
        && get(&steps[gate], "approve_if").is_null()
        // An errand can replace the commit after the pre-review checks.
        && items(get(&steps[gate], "watch")).is_empty()
        && steps[to..=at]
            .iter()
            .all(|s| !truthy(get(s, "push")) && !truthy(get(s, "any_branch"))))
    .then_some((to, file))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_no_step_has_no_unknown_keys() {
        for steps in [
            json!(null),
            json!("x"),
            json!({"x": 1}),
            json!([null, 5, "x", ["x"]]),
            json!([{"name": "a", "done_when": ["x"], "checks": {"x": 1}, "watch_checks": [5, null]}]),
        ] {
            assert!(unknown_keys(&steps).is_empty(), "{steps}");
        }
        let nameless = json!([{"prompt": "x"}, {"nmae": "b"}]);
        assert_eq!(unknown_keys(&nameless), ["step 2: unknown key \"nmae\""]);
    }

    #[test]
    fn patterns_allow_one_newline_at_the_end() {
        assert!(is_id("a-1\n", 29) && !is_id("a\n\n", 29) && !is_id("a\nb", 29));
        assert!(is_id(&"a".repeat(29), 29) && !is_id(&"a".repeat(30), 29));
        assert!(is_branch("me/x.y_z") && !is_branch("-x") && !is_branch("two words"));
        assert!(has_parent("a/../b") && has_parent("..\n") && !has_parent("a..b"));
        assert!(is_in_git(".git/x") && !is_in_git(".gitignore"));
        assert!(is_extension(&"a/b-c".into()) && !is_extension(&"a//b".into()));
        assert!(is_dependency("a@b") && !is_dependency("a@") && !is_dependency("a@b@c"));
    }
}
