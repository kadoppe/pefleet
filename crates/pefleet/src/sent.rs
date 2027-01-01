//! The command `preview`: it shows the request that a worker would get for a step, and whose words each part of it is.
//! The text comes from [`Requests::parts`], as for a real request, and is about a copy of the goal. Nothing is sent or
//! written. The module [`crate::preview`] is about something else, the answers of checks.

use std::io::{self, IsTerminal};
use std::path::Path;

use pefleet_kernel::json::{Map, get, items, same, text};
use pefleet_kernel::problems::problems;
use pefleet_kernel::queue::Step;
use pefleet_kernel::text::visible;
use pefleet_kernel::{Goal, Queue, Status, What};
use serde_json::{Value, json};

use crate::drivers::git::Repo;
use crate::drivers::program::Program;
use crate::engine::{Engine, Failure, say};
use crate::options::{Done, Options, need_queue, open_pipeline, told};
use crate::place::logical;
use crate::request::{Layer, Part, Requests};
use crate::scratch::Scratch;
use crate::settings::Settings;
use crate::shown::{folded, width};
use crate::{files, launch, pipelines, stop};

const USAGE: &str = "usage: preview <id> [--step STEP]
       preview --pipeline NAME [--step STEP]";

/// The ID and the prompt of a goal that is made up
const TRY: &str = "try";
const PROMPT: &str = "(the prompt of the goal)";
const FOUND: &str = "(what the watcher found)";
/// Never the real one. Whoever prints that could be taken for the worker, because its session is found by it.
const TOKEN: &str = "TOKEN";
/// Stands for a worktree that does not exist yet. No request names it, and there is no such directory.
const WORKTREE: &str = "(its worktree)";

/// What the person has typed
#[derive(Default)]
struct Wish<'a> {
    id: Option<&'a str>,
    pipeline: Option<&'a str>,
    step: Option<&'a str>,
}

impl<'a> Wish<'a> {
    fn read(words: &[&'a str]) -> Result<Self, Failure> {
        let mut wish = Wish::default();
        let mut options = Options::of(words, USAGE);
        while let Some(word) = options.pop() {
            match word {
                "--pipeline" => wish.pipeline = Some(options.value_of(word)?),
                "--step" => wish.step = Some(options.value_of(word)?),
                _ if word.starts_with('-') => return options.unknown(word),
                _ if wish.id.is_none() && !word.is_empty() => wish.id = Some(word),
                _ => return told(USAGE),
            }
        }
        match wish.id.is_some() == wish.pipeline.is_some() {
            true => told(USAGE),
            false => Ok(wish),
        }
    }
}

pub fn run(engine: &Engine, words: &[&str]) -> Done {
    let wish = Wish::read(words)?;
    let settings = &engine.settings;
    let (queue, mut composed) = match wish.pipeline {
        Some(name) => made_up(settings, name)?,
        None => {
            need_queue(engine)?;
            let queue = engine.store.read()?;
            queue.check_usable()?;
            (queue, Vec::new())
        }
    };
    let id = wish.id.unwrap_or(TRY);
    let Some(goal) = queue.goal(id) else {
        return told(format!("no such goal: {id}"));
    };
    let at = position(goal, wish.step)?;

    // Not in the directory of the queue, which may not exist and has to stay as it is
    let scratch = Scratch::new("preview")?;
    let git = settings.git().within(settings.git_limit, scratch.path());
    let requests = Requests {
        settings,
        git: &git,
    };
    let stopped = || match settings.stopped() {
        true => Err(Failure::Exit(stop::exit_code())),
        false => Ok(()),
    };
    let mut notes = limits(settings, goal, at);
    let (goal, what) = about(&requests, &queue, goal, at)?;
    stopped()?;
    let text = match what {
        What::Errand => FOUND.into(),
        // As the kernel puts them together
        _ => goal.pending_instructions().join("\n\n"),
    };
    let mut preview = crate::request::overlap::Preview::default();
    let parts = requests.parts_with(&goal, what, &text, Some(&mut preview));
    stopped()?;
    let is_silent = git.was_silent();
    let silence = "git did not answer in time, so the real request can be different.";
    let parts = parts.map_err(|why| match is_silent {
        true => format!("{why}. {silence}"),
        false => why,
    })?;
    let step = goal.cur_step();
    let file = step.as_ref().map(|step| text_of(step, "prompt_file"));
    let file = file.unwrap_or_default();

    let mut lines = composed.split_off(0);
    if !lines.is_empty() {
        lines.push(String::new());
    }
    lines.extend([
        heading(&goal, what),
        "Only the indented lines are sent. Those with # say whose words follow.".into(),
    ]);
    lines.append(&mut notes);
    if what == What::Step {
        lines.extend(preview.lines(settings, &parts));
        stopped()?;
    }
    let is_empty = what == What::Step && !parts.iter().any(|part| part.layer == Layer::Step);
    if let Some(path) = files::find(settings, "prompts", &file).filter(|_| is_empty) {
        let file = prompt(settings, &path, &file);
        lines.push(format!(
            "The step has no text, because this file is empty: {file}."
        ));
    }
    if is_silent {
        lines.push(silence.into());
    } else {
        lines.extend(open_places(&goal, &parts));
        lines.extend(without_repository(&goal, &git));
    }
    let bytes = parts.iter().map(|part| part.text.len()).sum();
    let all = format!(
        "{}\n\n{}\nAbout {} bytes. The agent also reads files of its own, such as the instructions for agents in the repository, which pefleet does not know.\n",
        lines.join("\n"),
        marked(settings, &parts, &file),
        grouped(bytes)
    );
    say(for_terminal(&all).trim_end());
    Ok(())
}

// --- What it is about ----------------------------------------------------------------

/// A queue with one goal that has not started. It is like one that `add` would make here. With it come the lines that
/// say where the steps of the pipeline come from, if it has a base.
fn made_up(settings: &Settings, pipeline: &str) -> Result<(Queue, Vec<String>), Failure> {
    let (file, read) = open_pipeline(settings, pipeline)?;
    let composed = pipelines::told(settings, pipeline, &file, &read);
    let steps = read.steps;
    let cwd = settings.goal_dir("")?;
    let queue = json!({"version": 1, "goals": [{
        "id": TRY, "prompt": PROMPT, "cwd": cwd.to_string_lossy(), "status": "pending", "steps": steps,
    }]});
    let wrong = problems(&queue)?;
    if !wrong.is_empty() {
        return Err(Failure::Lines(wrong.join("\n")));
    }
    Ok((Queue::from_json(queue)?, composed))
}

/// The step that the person names, or the one for which a worker gets a request next
fn position(goal: &Goal, wanted: Option<&str>) -> Result<usize, Failure> {
    let steps = (0..goal.step_count()).filter_map(|i| goal.step(i));
    let names: Vec<String> = steps.map(|step| visible(&step.name())).collect();
    let names = names.join(", ");
    if let Some(wanted) = wanted {
        let Some(at) = goal.step_pos(wanted) else {
            let (id, wanted) = (goal.id(), visible(wanted));
            return told(format!("{id} has no step {wanted} (there are: {names})"));
        };
        return Ok(at);
    }
    let is_done = matches!(goal.status(), Status::Done { .. });
    let next = match goal.cur_step() {
        _ if is_done => None,
        Some(step) if step.is_work() => Some(goal.step_idx()),
        _ => goal.next_work(),
    };
    next.ok_or_else(|| {
        let why = match is_done {
            true => "is done",
            false => "has no step for a worker left",
        };
        let id = goal.id();
        Failure::Told(format!(
            "{id} {why}. Name the step that you want to see with --step (there are: {names})"
        ))
    })
}

/// The goal as it would be when the request for this step is made, and which request that is
fn about(
    requests: &Requests,
    queue: &Queue,
    goal: &Goal,
    at: usize,
) -> Result<(Goal, What), Failure> {
    let Some(step) = goal.step(at) else {
        return told(format!("{} has no such step", goal.id()));
    };
    let mut keys = goal.json().clone();
    for key in ["errand", "check_run"] {
        keys.shift_remove(key);
    }
    keys.insert("token".into(), TOKEN.into());
    let what = if step.is_gate() {
        wait_at(&mut keys, goal, &step, at)?;
        What::Errand
    } else {
        keys.insert("status".into(), "launching".into());
        keys.insert("step".into(), at.into());
        What::Step
    };
    place(&mut keys, requests, queue, goal);
    let queue = Queue::from_json(json!({"goals": [keys]}))?;
    Ok((queue.goals()[0].clone(), what))
}

/// Put the goal at a gate, with an errand of its first watcher.
fn wait_at(keys: &mut Map, goal: &Goal, gate: &Step, at: usize) -> Done {
    let Some(watcher) = items(gate.get("watch")).first() else {
        return told(format!(
            "the gate {} has no `watch`, so no worker is asked to fix something there. Name a step for a worker with --step",
            visible(&gate.name())
        ));
    };
    // After the end, the last gate is still watched, and the request says so.
    let is_done = matches!(goal.status(), Status::Done { .. });
    let watched = goal.watch_gate().map(|gate| gate.name());
    if !is_done || watched != Some(gate.name()) {
        keys.insert("status".into(), "gate".into());
        keys.insert("step".into(), at.into());
    }
    let errand = json!({"key": "", "watcher": text(watcher), "text": FOUND});
    keys.insert("errand".into(), errand);
    // A worker that has had a step before the gate knows the goal by then.
    let mut until_then = goal.step_idx()..at;
    if until_then.any(|i| goal.step(i).is_some_and(|step| step.is_work())) {
        keys.shift_remove("new_worker");
        if goal.get("attempts").is_null() {
            keys.insert("attempts".into(), json!({}));
        }
    }
    Ok(())
}

/// Before its start, a goal has no worktree, and the ground rules would say nothing about the branch. So it gets what is
/// known already. Without worktrees, nothing will be known later either.
fn place(keys: &mut Map, requests: &Requests, queue: &Queue, goal: &Goal) {
    let settings = requests.settings;
    let cwd = logical(&settings.cwd.join(goal.text("cwd").unwrap_or(".")));
    keys.insert("cwd".into(), shown(&cwd));
    let has_place = goal.text("worktree").or(goal.text("workdir")).is_some();
    if has_place || !settings.kernel.worktree {
        return;
    }
    let target = requests.target(goal);
    let branch = launch::spec(settings, queue, goal, cwd).branch;
    keys.insert("worktree".into(), WORKTREE.into());
    keys.insert("branch".into(), branch.into());
    if goal.text("base_commit").is_none() {
        keys.insert("base_commit".into(), BASE.into());
    }
    let target = target.unwrap_or_else(|| TARGET.into());
    keys.insert("target".into(), target.into());
}

/// When a worker gets something else than what is shown
fn limits(settings: &Settings, goal: &Goal, at: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let is_at_it = matches!(goal.status(), Status::Running { .. } | Status::Park { .. });
    let has_step = same(goal.get("prompted_step"), &at.into()) && goal.step_idx() == at;
    if is_at_it && has_step && goal.pending_feedback().is_empty() {
        lines.push("The worker has had this step already. This is what a new worker would get, without feedback that has arrived before. With `continue`, the one that is there gets only your text and the ground rules.".into());
    }
    let is_gate = goal.step(at).is_some_and(|step| step.is_gate());
    if is_gate && settings.kernel.errand_new_worker && *goal.get("new_worker") != true {
        lines.push("If the worker is gone by then, a new one gets more: the goal, and where the work and the notes are.".into());
    }
    lines
}

/// A goal that has not started cannot start outside of a repository, unless it works without a worktree.
fn without_repository(goal: &Goal, git: &Program) -> Option<String> {
    let dir = Path::new(goal.text("cwd")?);
    let is_new = goal.text("worktree") == Some(WORKTREE);
    let is_outside = is_new && Repo { git, dir }.toplevel().is_none();
    is_outside.then(|| {
        format!(
            "Such a goal could not start, because this is no git repository: {}.",
            visible(&dir.to_string_lossy())
        )
    })
}

fn shown(path: &Path) -> Value {
    path.to_string_lossy().into()
}

// --- How it is shown -----------------------------------------------------------------

const BASE: &str = "{{base}}";
const TARGET: &str = "{{target}}";

fn heading(goal: &Goal, what: What) -> String {
    let (id, label) = (goal.id(), visible(&goal.step_label()));
    let request = match what {
        What::Errand => {
            let watcher = visible(&text(get(goal.get("errand"), "watcher")));
            match goal.status() {
                Status::Done { .. } => {
                    format!("an errand of {id}, which is done, if {watcher} finds something")
                }
                _ => format!("an errand at the gate {label} of {id}, if {watcher} finds something"),
            }
        }
        _ if goal.has_steps() => format!("step {label} of {id}"),
        _ => id.into(),
    };
    format!("The request for {request}. {TOKEN} stands for a word that is new in each request.")
}

/// What to say about placeholders without a value. Those in the words of a person stay as they are in a real request too.
fn open_places(goal: &Goal, parts: &[Part]) -> Vec<String> {
    let has = |place: &str| {
        let replaced = |part: &&Part| {
            part.file.is_some() || matches!(part.layer, Layer::Frame | Layer::GroundRules)
        };
        let mut replaced = parts.iter().filter(replaced);
        replaced.any(|part| part.text.contains(place))
    };
    let mut lines = Vec::new();
    if goal.text("base_commit") == Some(BASE) && has(BASE) {
        lines.push(format!("{BASE} gets its value when the goal starts."));
    }
    if goal.text("target") == Some(TARGET) && has(TARGET) {
        lines.push(format!(
            "{TARGET} has no value, because pefleet finds no branch that the work is meant for. If that stays so, a prompt file or a rule with it cannot be sent."
        ));
    }
    lines
}

/// All parts, each with a line that says what it is. Every line of the request is indented, so none can look like such
/// a line.
fn marked(settings: &Settings, parts: &[Part], prompt_file: &str) -> String {
    let (mut all, mut last) = (String::new(), String::new());
    let mut is_open = false;
    for part in parts {
        // The line break that ends the last line of the part before is there already.
        let rest = part.text.strip_prefix('\n').filter(|_| is_open);
        let rest = rest.unwrap_or(&part.text);
        is_open = !part.text.ends_with('\n');
        if rest.is_empty() {
            continue;
        }
        let title = title(settings, part, prompt_file);
        if title != last {
            all += &format!("# {title}\n");
            last = title;
        }
        for line in rest.split_terminator('\n') {
            if !line.is_empty() {
                all += &format!("  {}", visible(line));
            }
            all.push('\n');
        }
    }
    all
}

fn title(settings: &Settings, part: &Part, prompt_file: &str) -> String {
    match (part.layer, &part.file) {
        (Layer::Frame, _) => "pefleet".into(),
        (Layer::Goal, _) => "the goal".into(),
        (Layer::Step, Some(path)) => format!("the step: {}", prompt(settings, path, prompt_file)),
        (Layer::Step, None) => "the step: its `prompt`".into(),
        (Layer::Rules, Some(path)) => {
            let rule = files::described(settings, "rules", path);
            format!("a rule: {}", visible(&rule))
        }
        (Layer::Rules, None) => "a rule".into(),
        (Layer::Feedback, _) => "feedback".into(),
        (Layer::Instructions, _) => {
            "additional instructions, from `continue` or `approve --tell`".into()
        }
        (Layer::Found, _) => "what the watcher found".into(),
        (Layer::Question, _) => "the question, from `ask` or `inbox`".into(),
        (Layer::GroundRules, _) => {
            "ground rules of pefleet, which no project can change. They count above everything else"
                .into()
        }
    }
}

/// A prompt file, with whose it is and whose it takes the place of
fn prompt(settings: &Settings, path: &Path, name: &str) -> String {
    let others = files::places_of(settings, "prompts", name);
    let others = others.iter().skip(1);
    let others: Vec<&str> = others
        .map(|path| files::whose(settings, "prompts", path))
        .collect();
    let instead = match others.is_empty() {
        true => String::new(),
        false => format!(", in place of {}", others.join(" and ")),
    };
    let file = files::described(settings, "prompts", path);
    format!("{}{instead}", visible(&file))
}

fn text_of(step: &Step, key: &str) -> String {
    step.get(key).as_str().unwrap_or_default().into()
}

/// In a terminal, a long line must not look like several either.
fn for_terminal(all: &str) -> String {
    if !io::stdout().is_terminal() {
        return all.into();
    }
    let mut shown = folded(all, width());
    if shown != all {
        shown += "A line that begins with ~ belongs to the one above it.\n";
    }
    shown
}

/// A number with a comma after the thousands
fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut grouped = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}
