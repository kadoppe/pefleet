//! `change`: what a goal in the queue waits for, its prompt, its theme, its steps and its place

use pefleet_kernel::json::{items, text};
use pefleet_kernel::{Event, Goal, Queue};

use crate::drivers::{Probe, StartsFrom};
use crate::engine::{Engine, Failure, Refused, say};
use crate::files;
use crate::launch;
use crate::options::{
    Done, Options, PROMPT_FILE, explained, failure, finish, need_one_text, need_queue,
    open_pipeline, separated, text_from, told, until_option,
};
use crate::place::logical;
use crate::scratch;
use crate::settings::Settings;

const USAGE: &str = "usage: change <id> [--after a,b@STEP]... [--not-after a,b]... [--first | --ahead-of ID] [--theme NAME | --no-theme] [--prompt TEXT | --prompt-file FILE] [--pipeline NAME]";

pub fn run(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let settings = &engine.settings;
    let Wish {
        id,
        event,
        pipeline,
    } = wish(settings, words)?;
    // Under the lock, so this is still the queue before the change.
    let mut files_exist = |queue: &Queue| {
        if pipeline.is_none() {
            return Ok(());
        }
        let missing = |queue: &Queue| -> Vec<String> {
            let missing = files::missing(settings, queue.goal(&id)).into_iter();
            missing.map(|flaw| flaw.to_string()).collect()
        };
        let known = missing(&engine.store.read()?);
        let mut missing = missing(queue);
        missing.retain(|line| !known.contains(line));
        if missing.is_empty() {
            return Ok(());
        }
        Err(Failure::Lines(missing.join("\n")))
    };
    let settled = engine.settle(&event, &mut files_exist);
    let settled = settled.map_err(|refused| match refused {
        Refused::Failure(failure) => failure,
        refused => match &event {
            Event::Change { after, .. } => explained(settings, failure(refused), after),
            _ => failure(refused),
        },
    })?;
    // While a daemon runs, the shipped ones come from its copy. After an update, that is not what a person expects.
    if let Some((_, read)) = pipeline {
        say(&read);
    }
    let after = |queue: &Queue| queue.goal(&id).map(|goal| goal.get("after").clone());
    let is_other = after(&settled.before) != after(&settled.queue);
    finish(engine, engine.follow(settled))?;
    if is_other && let Some(line) = start(engine, &id)? {
        say(&line);
    }
    Ok(())
}

struct Wish {
    id: String,
    event: Event,
    /// The name of a pipeline, and which files it was read from, as a person reads it
    pipeline: Option<(String, String)>,
}

/// The goal, and what is to be different
fn wish(settings: &Settings, words: &[&str]) -> Result<Wish, Failure> {
    let Some((id, options)) = words.split_first() else {
        return told(USAGE);
    };
    if id.is_empty() || id.starts_with('-') {
        return told(USAGE);
    }
    let (mut after, mut not_after) = (Vec::new(), Vec::new());
    let (mut prompt, mut place, mut steps, mut pipeline) = (None, None, None, None);
    let (mut from_file, mut theme) = (None, None);
    let mut options = Options::of(options, USAGE);
    while let Some(option) = options.pop() {
        match option {
            "--after" => after.extend(names(options.value_of(option)?)),
            "--not-after" => not_after.extend(names(options.value_of(option)?)),
            "--prompt" => {
                let text = options.value_of(option)?;
                prompt = Some(text);
                let (before, rest) = words.split_at(words.len() - options.left() - 1);
                let (text, rest) = until_option(rest);
                let before = [&["change"], before].concat();
                need_one_text(settings, &before, text, rest, "prompt")?;
            }
            PROMPT_FILE => from_file = Some(options.value_of(option)?),
            "--theme" | "--no-theme" if theme.is_some() => return told(USAGE),
            "--theme" => match options.value_of(option)? {
                // An empty variable is no wish to take it away.
                "" => return told(USAGE),
                name => theme = Some(name.to_string()),
            },
            "--no-theme" => theme = options.flag(option)?.then(String::new),
            "--first" | "--ahead-of" if place.is_some() => return told(USAGE),
            "--first" | "--ahead-of" => place = Some(options.spot(option)?),
            "--pipeline" => {
                let name = options.value_of(option)?;
                let (file, read) = open_pipeline(settings, name)?;
                let base = match &read.base {
                    Some(base) => format!(
                        ", on top of pefleet's {} ({})",
                        base.name,
                        base.file.display()
                    ),
                    None => String::new(),
                };
                steps = Some(read.steps);
                pipeline = Some((
                    name.to_string(),
                    format!("{name} is {}{base}", file.display()),
                ));
            }
            _ => return options.unknown(option),
        }
    }
    let prompt = text_from(settings, prompt, from_file, "prompt")?;
    let nothing = after.is_empty()
        && not_after.is_empty()
        && prompt.is_none()
        && theme.is_none()
        && place.is_none()
        && steps.is_none();
    if nothing || prompt.as_deref() == Some("") {
        return told(USAGE);
    }
    let goal = id.to_string();
    let name = pipeline.as_ref().map(|(name, _)| name.clone());
    let event = Event::Change {
        goal: goal.clone(),
        after,
        not_after,
        prompt,
        theme,
        place,
        steps,
        pipeline: name.unwrap_or_default(),
    };
    Ok(Wish {
        id: goal,
        event,
        pipeline,
    })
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
    let probe = Probe {
        scratch: &scratch::temp_dir(),
        limit: settings.git_limit,
        stop: None,
    };
    let from = settings.workspace().foresee(&spec, &probe).from;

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
