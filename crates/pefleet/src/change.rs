//! `change`: what a goal in the queue waits for, its prompt and its place

use pefleet_kernel::json::{items, text};
use pefleet_kernel::{Event, Goal, Queue};

use crate::drivers::StartsFrom;
use crate::engine::{Engine, Failure, say};
use crate::launch;
use crate::options::{Done, Options, failure, finish, need_queue, separated, told};
use crate::place::logical;

const USAGE: &str = "usage: change <id> [--after a,b@STEP]... [--not-after a,b]... [--first | --ahead-of ID] [--prompt TEXT]";

pub fn run(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let (id, event) = wish(words)?;
    let settled = engine.settle(&event, &mut |_| Ok(())).map_err(failure)?;
    let after = |queue: &Queue| queue.goal(&id).map(|goal| goal.get("after").clone());
    let is_other = after(&settled.before) != after(&settled.queue);
    finish(engine, engine.follow(settled))?;
    if is_other && let Some(line) = start(engine, &id)? {
        say(&line);
    }
    Ok(())
}

/// The goal, and what is to be different
fn wish(words: &[&str]) -> Result<(String, Event), Failure> {
    let Some((id, options)) = words.split_first() else {
        return told(USAGE);
    };
    if id.is_empty() || id.starts_with('-') {
        return told(USAGE);
    }
    let (mut after, mut not_after) = (Vec::new(), Vec::new());
    let (mut prompt, mut place) = (None, None);
    let mut options = Options::of(options);
    while let Some(option) = options.pop() {
        match option {
            "--after" => after.extend(names(options.value_of(option)?)),
            "--not-after" => not_after.extend(names(options.value_of(option)?)),
            "--prompt" => prompt = Some(options.value_of(option)?.to_string()),
            "--first" | "--ahead-of" if place.is_some() => return told(USAGE),
            "--first" | "--ahead-of" => place = Some(options.spot(option)?),
            _ => return told(format!("unknown option: {option}")),
        }
    }
    let nothing = after.is_empty() && not_after.is_empty() && prompt.is_none() && place.is_none();
    if nothing || prompt.as_deref() == Some("") {
        return told(USAGE);
    }
    let goal = id.to_string();
    let event = Event::Change {
        goal: goal.clone(),
        after,
        not_after,
        prompt,
        place,
    };
    Ok((goal, event))
}

fn names(list: &str) -> impl Iterator<Item = String> {
    separated(list).into_iter().map(String::from)
}

/// What the branch of a goal will start from. `None` if it has started, or if that is not certain.
fn start(engine: &Engine, id: &str) -> Result<Option<String>, Failure> {
    let settings = &engine.settings;
    let queue = engine.store.read()?;
    let Some(goal) = queue.goal(id).filter(|goal| goal.not_started()) else {
        return Ok(None);
    };
    let cwd = logical(&settings.cwd.join(goal.text("cwd").unwrap_or(".")));
    let spec = launch::spec(settings, &queue, goal, cwd);
    // This asks git, so nobody has to wait for it: the change is made, and the lock is gone.
    let from = settings.workspace().foresee(&spec).from;

    // A round can have launched the goal by now. Then git may have seen its new branch.
    let later = engine.store.read()?;
    let is_same = |now: &Goal| now.stamp() == goal.stamp() && now.get("after") == goal.get("after");
    if !later.goal(id).is_some_and(is_same) {
        return Ok(None);
    }
    Ok(from.and_then(|from| foreseen(&queue, goal, from)))
}

fn foreseen(queue: &Queue, goal: &Goal, from: StartsFrom) -> Option<String> {
    let after: Vec<String> = items(goal.get("after")).iter().map(text).collect();
    let there = match from {
        StartsFrom::Own => return Some("Its branch is there already and stays as it is".into()),
        StartsFrom::Base { base, .. } if goal.text("base").is_some_and(|own| !own.is_empty()) => {
            let whatever = match after.is_empty() {
                true => "",
                false => ", whatever it waits for",
            };
            return Some(format!("Its branch will start from {base}{whatever}"));
        }
        StartsFrom::Base {
            base,
            merging_off: true,
        } => {
            return Some(format!(
                "Its branch will start from {base}, without the work of any of them, because PEFLEET_MERGE_AFTER is 0"
            ));
        }
        StartsFrom::Base { base, .. } if after.is_empty() => {
            return Some(format!("Its branch will start from {base}"));
        }
        StartsFrom::Base { base, .. } => Err(base),
        StartsFrom::Results(there) => Ok(there),
    };
    // Those that are not done yet can still get a branch. In the same directory, they do.
    let unmet = queue.unmet_after(goal);
    let mut counted = Vec::new();
    for (at, dependency) in after.iter().enumerate() {
        let is_there = there.as_ref().is_ok_and(|there| there.contains(&at));
        if !is_there && unmet.contains(dependency) {
            let id = dependency.split('@').next().unwrap_or_default();
            let other = queue.goal(id)?;
            if other.get("cwd") != goal.get("cwd") {
                return None;
            }
        } else if !is_there {
            continue;
        }
        counted.push(dependency.as_str());
    }
    Some(match (counted.len(), there) {
        (0, Err(base)) => format!("Its branch will start from {base}"),
        (0, Ok(_)) => return None,
        (several @ 2.., _) if several == after.len() => {
            "Its branch will start from their work, in this order".into()
        }
        _ => format!(
            "Its branch will start from the work of {}",
            counted.join(", ")
        ),
    })
}
