//! The commands, except for `adopt`.

use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use pefleet_kernel::json::{Map, alt, get, items, text, truthy};
use pefleet_kernel::problems::{branch_clashes, problems};
use pefleet_kernel::text::agent_name;
use pefleet_kernel::{Effect, Event, Goal, Kind, Origin, Queue, Refusal, Status};
use serde_json::{Value, json};

use crate::chain::{Chain, Halt};
use crate::drivers::{self, Presence};
use crate::engine::{Engine, Failure, Refused, complain, now, say};
use crate::settings::Settings;
use crate::{adopt, facts, files, list, rounds, stop, store, tidy, times, wait};

pub const USAGE: &str = include_str!("usage.txt");

const ADD_USAGE: &str = "usage: add <id> <prompt> [--after a,b@STEP]... [--resources r,s]... [--timeout-min N] [--cwd DIR] [--base REF] [--branch NAME] [--agent-args ARGS] [--artifact PATH]... [--copy PATH]... [--setup CMD] [--backend herdr|rex] [--steps-file JSON | --pipeline NAME]";
const REJECT_USAGE: &str = "usage: reject <id> <feedback, or - to read standard input> [--to STEP]";

pub type Done = Result<(), Failure>;

/// Run a command. `words` are its name and its arguments. The help is in `main`, because it needs no settings.
pub fn run(mut settings: Settings, words: &[String]) -> Done {
    // These run programs with a time limit, which do not get the signals for pefleet.
    let waits = ["tick", "run", "accept", "tidy"];
    if words
        .first()
        .is_some_and(|word| waits.contains(&word.as_str()))
    {
        settings.stop = Some(stop::listen());
    }
    // A daemon may be older than this executable. What a command does for a goal has to fit what the daemon does
    // with it, so both use the same files.
    if words.first().is_none_or(|word| word != "run") {
        let pid = rounds::daemon(&settings.home);
        let kept = pid.map(|pid| files::kept(&settings.home, pid));
        if let Some(kept) = kept.filter(|kept| kept.is_dir()) {
            settings.use_shipped(kept);
        }
    }
    let mut engine = Engine::new(settings);
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let (command, rest) = words.split_first().ok_or(Failure::Usage)?;
    match *command {
        "init" => init(&engine),
        "add" => add(&engine, rest),
        "list" | "ls" => show_list(&engine),
        "check" => check(&engine),
        "next" => next(&engine),
        "gates" => gates(&engine),
        "times" => show_times(&engine, rest),
        "wait" => wait_for_news(&engine, rest),
        "approve" => approve(&engine, rest),
        "reject" => reject(&engine, rest),
        "done" => mark(&engine, rest, |goal| Event::Finish { goal }),
        "reset" => mark(&engine, rest, |goal| Event::Reset { goal }),
        "rm" => remove(&engine, rest),
        "stop" => stop_daemon(&engine),
        "tick" => tick(&engine),
        "run" => {
            need_sound_queue(&engine)?;
            engine.run()
        }
        "continue" => resume(&engine, rest),
        "accept" => accept(&engine, rest),
        "adopt" => adopt::run(&engine, rest),
        "clean" => clean(&engine, rest),
        "tidy" => clean_up(&engine, rest),
        _ => Err(Failure::Usage),
    }
}

pub fn told<T>(why: impl Into<String>) -> Result<T, Failure> {
    Err(Failure::Told(why.into()))
}

pub fn need_queue(engine: &Engine) -> Done {
    if engine.store.path.is_file() {
        return Ok(());
    }
    let path = engine.store.path.display();
    let init = engine.settings.command("init");
    told(format!("no queue at {path} (create it with: {init})"))
}

/// The first argument, which must not be empty
fn first(words: &[&str], why: &str) -> Result<String, Failure> {
    match words.first() {
        Some(word) if !word.is_empty() => Ok(word.to_string()),
        _ => told(why),
    }
}

/// The options that add up when they are given more than once
const REPEATABLE: [&str; 5] = ["--after", "--resources", "--artifact", "--copy", "--asked"];

/// The options of a command. Each has a value.
pub struct Options<'a> {
    words: VecDeque<&'a str>,
    given: Vec<&'a str>,
}

impl<'a> Options<'a> {
    pub fn of(words: &[&'a str]) -> Self {
        let words = words.iter().copied().collect();
        let given = Vec::new();
        Self { words, given }
    }

    pub fn pop(&mut self) -> Option<&'a str> {
        self.words.pop_front()
    }

    /// The value after an option. A second one must not silently replace the first.
    pub fn value_of(&mut self, option: &'a str) -> Result<&'a str, Failure> {
        let Some(value) = self.pop() else {
            return told(format!("unknown option, or one without a value: {option}"));
        };
        if self.given.contains(&option) && !REPEATABLE.contains(&option) {
            return told(format!("option given twice: {option}"));
        }
        self.given.push(option);
        Ok(value)
    }
}

fn init(engine: &Engine) -> Done {
    let (home, path) = (&engine.settings.home, &engine.store.path);
    let cannot =
        |path: &Path, error| Failure::Told(format!("cannot create {}: {error}", path.display()));
    fs::create_dir_all(home).map_err(|error| cannot(home, error))?;
    let file = OpenOptions::new().write(true).create_new(true).open(path);
    let mut file = file.map_err(|error| match error.kind() {
        ErrorKind::AlreadyExists => Failure::Told(format!("already exists: {}", path.display())),
        _ => cannot(path, error),
    })?;
    let empty = "{\n  \"version\": 1,\n  \"goals\": []\n}\n";
    file.write_all(empty.as_bytes())
        .map_err(|error| cannot(path, error))?;
    say(&format!("Created {}", path.display()));
    Ok(())
}

/// A check may have lost its pefleet. If its program has ended since, do not refuse a command because of it, also
/// when no round runs.
fn recover_check(engine: &Engine, id: &str) {
    // If this fails, the kernel still knows of the check, and the command says so.
    let _ = engine.recover_check(id);
}

/// Change the queue, and do what follows from it.
fn change(engine: &Engine, event: &Event) -> Done {
    let settled = engine.settle(event, &mut |_| Ok(())).map_err(failure)?;
    finish(engine, engine.follow(settled)).map(drop)
}

/// Why the event of the command itself led to nothing
pub fn failure(halt: impl Into<Halt>) -> Failure {
    match halt.into() {
        Halt::Refused(Refusal {
            kind: Kind::Problems,
            text,
        }) => Failure::Lines(text),
        Halt::Refused(Refusal { text: why, .. }) | Halt::Overtaken(why) | Halt::Crash(why) => {
            Failure::Told(why)
        }
        Halt::Stopped => Failure::Exit(stop::exit_code()),
    }
}

/// The end of what followed from a command. If a person has changed the goal meanwhile, that is no failure.
fn finish(engine: &Engine, result: Chain<Queue>) -> Result<Option<Queue>, Failure> {
    match result {
        Ok(queue) => Ok(Some(queue)),
        Err(Halt::Overtaken(line)) => {
            engine.log(&line);
            Ok(None)
        }
        Err(halt) => Err(failure(halt)),
    }
}

// --- Adding -----------------------------------------------------------------------

pub const CANNOT_PARSE: &str = "cannot parse the arguments";

/// The documents in a file. `None` if it cannot be read.
fn documents(file: &Path) -> Option<Vec<Value>> {
    let bytes = fs::read(file).ok()?;
    let documents = serde_json::Deserializer::from_slice(store::without_mark(&bytes)).into_iter();
    documents.collect::<Result<_, _>>().ok()
}

/// The steps in a file. `shown` is what the user calls it.
pub fn read_steps(file: &Path, what: &str, shown: &str) -> Result<Value, Failure> {
    let Some(mut documents) = documents(file) else {
        return told(format!("cannot read the {what}: {shown}"));
    };
    match (documents.pop(), documents.is_empty()) {
        (Some(steps), true) => Ok(steps),
        _ => told(CANNOT_PARSE),
    }
}

pub fn read_pipeline(settings: &Settings, name: &str) -> Result<Value, Failure> {
    if !files::is_pipeline_name(name) {
        return told(format!("malformed pipeline name: {name}"));
    }
    match files::find(settings, "pipelines", &format!("{name}.json")) {
        Some(file) => read_steps(&file, "pipeline", &file.to_string_lossy()),
        None => {
            let there = files::pipelines(settings).join(", ");
            told(format!("no such pipeline: {name} (there are: {there})"))
        }
    }
}

pub fn separated(names: &str) -> Vec<&str> {
    names.split(',').filter(|name| !name.is_empty()).collect()
}

fn new_goal(settings: &Settings, words: &[&str]) -> Result<Map, Failure> {
    let (id, prompt, options) = match words {
        [id, prompt, options @ ..] if !id.is_empty() && !prompt.is_empty() => (id, prompt, options),
        _ => return told(ADD_USAGE),
    };
    let (mut after, mut resources, mut timeout) = (Vec::new(), Vec::new(), "null");
    let (mut cwd, mut base, mut backend) = ("", "", "");
    let (mut branch, mut agent_args) = ("", "");
    let (mut steps, mut setup) = (Value::Null, None);
    let (mut artifacts, mut copy) = (Vec::new(), Vec::new());
    let mut options = Options::of(options);
    while let Some(option) = options.pop() {
        let simple = match option {
            "--timeout-min" => &mut timeout,
            "--cwd" => &mut cwd,
            "--base" => &mut base,
            "--backend" => &mut backend,
            "--branch" => &mut branch,
            "--agent-args" => &mut agent_args,
            "--after" => {
                after.extend(separated(options.value_of(option)?));
                continue;
            }
            "--resources" => {
                resources.extend(separated(options.value_of(option)?));
                continue;
            }
            "--artifact" => {
                artifacts.push(options.value_of(option)?);
                continue;
            }
            "--copy" => {
                copy.push(options.value_of(option)?);
                continue;
            }
            "--setup" => {
                setup = Some(options.value_of(option)?);
                continue;
            }
            "--pipeline" | "--steps-file" => {
                let name = options.value_of(option)?;
                if !steps.is_null() {
                    return told("use either --pipeline or --steps-file");
                }
                steps = if option == "--pipeline" {
                    read_pipeline(settings, name)?
                } else {
                    read_steps(&settings.here.join(name), "step definitions", name)?
                };
                continue;
            }
            _ => return told(format!("unknown option: {option}")),
        };
        *simple = options.value_of(option)?;
    }
    let Ok(timeout) = serde_json::from_str::<Value>(timeout) else {
        return told(CANNOT_PARSE);
    };

    let mut goal = Map::new();
    let mut set = |key: &str, value: Value| {
        goal.insert(key.into(), value);
    };
    set("id", json!(id));
    set("prompt", json!(prompt));
    set("cwd", json!(settings.goal_dir(cwd)?.to_string_lossy()));
    set("after", json!(after));
    set("resources", json!(resources));
    set("status", json!("pending"));
    if !timeout.is_null() {
        set("timeout_min", timeout);
    }
    for (key, value) in [
        ("base", base),
        ("backend", backend),
        ("branch", branch),
        ("agent_args", agent_args),
    ] {
        if !value.is_empty() {
            set(key, json!(value));
        }
    }
    if !steps.is_null() {
        set("steps", steps);
    }
    if !copy.is_empty() {
        set("copy", json!(copy));
    }
    if let Some(setup) = setup {
        set("setup", json!(setup));
    }
    if !artifacts.is_empty() {
        set("done_when", json!({"artifacts": artifacts}));
    }
    Ok(goal)
}

/// Goals that were over leave their files behind, and prompts of other goals may name those. So a new goal must not
/// take them over.
pub fn unused(settings: &Settings, id: &str) -> Done {
    let Some(notes) = files::left_behind(settings, id) else {
        return Ok(());
    };
    let (notes, rm) = (notes.display(), settings.command(&format!("rm {id}")));
    told(format!(
        "{id} was finished before, and its notes are in {notes}. Use another ID, or delete them with: {rm}"
    ))
}

/// The problems of a new goal. If it builds on a goal that has left the queue by itself, say what to do.
fn explained(settings: &Settings, mut lines: String, after: &[String]) -> String {
    for dependency in after {
        let id = dependency.split('@').next().unwrap_or_default();
        let unknown = lines.contains(&format!("unknown goal in after: {dependency}"));
        if let Some(notes) = files::left_behind(settings, id).filter(|_| unknown) {
            lines += &format!(
                "\n{id} is finished and has left the queue (see {}). Leave it out of --after, and make sure that the new goal starts from a branch with its work (--base)",
                notes.join("goal.json").display()
            );
        }
    }
    lines
}

fn add(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let goal = new_goal(&engine.settings, words)?;
    // The goal is added and checked under one lock. Nothing is written if there is a problem.
    let mut files_exist = |queue: &Queue| {
        let new = queue.goals().last();
        if let Some(goal) = new {
            unused(&engine.settings, goal.id())?;
        }
        let missing = files::missing(&engine.settings, new);
        if missing.is_empty() {
            return Ok(());
        }
        Err(Failure::Lines(missing.join("\n")))
    };
    let after: Vec<String> = items(goal.get("after").unwrap_or(&Value::Null))
        .iter()
        .map(text)
        .collect();
    let added = engine.settle(&Event::Add { goal }, &mut files_exist);
    let added = added.map_err(|refused| match refused {
        Refused::Failure(failure) => failure,
        refused => match failure(refused) {
            Failure::Lines(lines) => Failure::Lines(explained(&engine.settings, lines, &after)),
            failure => failure,
        },
    })?;
    finish(engine, engine.follow(added)).map(drop)
}

// --- Looking ----------------------------------------------------------------------

fn show_list(engine: &Engine) -> Done {
    need_queue(engine)?;
    let queue = engine.store.read()?;
    say(list::table(&engine.settings, &queue, now()).trim_end_matches('\n'));
    Ok(())
}

fn check(engine: &Engine) -> Done {
    need_queue(engine)?;
    let json = engine.store.json()?;
    let cannot = |why| Failure::Told(format!("cannot read queue.json: {why}"));
    let found = problems(&json).map_err(cannot)?;
    if !found.is_empty() {
        return Err(Failure::Lines(found.join("\n")));
    }
    let mut found = branch_clashes(&json, &engine.settings.kernel.branch_prefix);
    let queue = Queue::from_json(json).map_err(cannot)?;
    // Values of a wrong type stop most commands, whichever goal has them.
    queue.check_types()?;
    found.extend(files::missing(&engine.settings, queue.goals()));
    if !found.is_empty() {
        return told(found.join("\n"));
    }
    // With the place, because it does not depend on the directory that the person is in
    say(&format!("OK: {}", engine.settings.home.display()));
    Ok(())
}

fn next(engine: &Engine) -> Done {
    need_queue(engine)?;
    let queue = engine.store.read()?;
    for goal in queue.claimable(engine.settings.kernel.park_holds) {
        say(goal.id());
    }
    Ok(())
}

/// Print the goals waiting at a gate, one JSON object per line. Outside programs learn from this what to
/// review, and copy goal, gate and since into their verdict.
fn gates(engine: &Engine) -> Done {
    need_queue(engine)?;
    let queue = engine.store.read()?;
    let at_gate = |goal: &&Goal| matches!(goal.status(), Status::Gate { .. });
    for goal in queue.goals().iter().filter(at_gate) {
        let step = goal.cur_step();
        let of_step = |key| step.as_ref().map_or(&Value::Null, |step| step.get(key));
        let name = of_step("name");
        let reached = get(goal.get("reached"), &text(name));
        let or_null = |value| alt(value, &Value::Null).clone();
        let line = json!({
            "goal": goal.id(),
            "gate": name,
            "since": goal.get("gate_since"),
            "note": or_null(of_step("note")),
            "hold": *of_step("hold") == true,
            "branch": or_null(goal.get("branch")),
            "worktree": or_null(goal.get("worktree")),
            "commit": or_null(get(reached, "commit")),
            "errand": goal.has_errand(),
        });
        say(&line.to_string());
    }
    Ok(())
}

/// Print how long goals have spent where: a row for each goal, or for each step of one goal. With --json, one
/// object per line, for outside programs.
fn show_times(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let ids: Vec<&str> = words.iter().copied().filter(|w| *w != "--json").collect();
    let json = ids.len() < words.len();
    let id = match ids[..] {
        [] => None,
        [id] if !id.is_empty() && !id.starts_with('-') => Some(id),
        _ => return told("usage: times [id] [--json]"),
    };
    let queue = engine.store.read()?;
    let one = match id.map(|id| queue.goal(id).ok_or(id)).transpose() {
        Ok(one) => one,
        Err(id) => return told(format!("no such goal: {id}")),
    };
    let goals = one.map_or(queue.goals(), std::slice::from_ref);
    let now = now();
    if json {
        for goal in goals {
            say(&times::json(goal, now).to_string());
        }
        return Ok(());
    }
    let table = one.map_or_else(
        || times::of_goals(goals, now),
        |goal| times::of_steps(goal, now),
    );
    say(table.trim_end_matches('\n'));
    Ok(())
}

fn wait_for_news(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let (mut json, mut limit) = (false, None);
    let mut words = Options::of(words);
    while let Some(word) = words.pop() {
        match word {
            "--json" => json = true,
            "--timeout-min" => {
                let Ok(minutes) = words.value_of(word)?.parse::<u32>() else {
                    return told("--timeout-min has to be a whole number of minutes");
                };
                limit = Some(Duration::from_secs(u64::from(minutes) * 60));
            }
            _ => return told("usage: wait [--json] [--timeout-min N]"),
        }
    }
    wait::wait(engine, limit, json)
}

// --- Deciding ---------------------------------------------------------------------

/// The record of a decision made with a command
fn by_cli() -> Origin {
    Origin {
        source: "human".into(),
        via: "cli".into(),
    }
}

fn approve(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let id = first(words, "usage: approve <id>")?;
    let queue = engine.store.read()?;
    let commit = match queue.goal(&id) {
        Some(goal) if matches!(goal.status(), Status::Gate { .. }) => {
            facts::branch_tip(&engine.settings, goal)
        }
        _ => String::new(),
    };
    change(
        engine,
        &Event::Approve {
            seen: queue.stamp(&id),
            goal: id,
            by: by_cli(),
            stop: None,
            commit,
        },
    )
}

/// The working tree is left alone. The worker addresses the feedback on top of its earlier results.
fn reject(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let (id, feedback, options) = match words {
        [id, text, options @ ..] if !id.is_empty() && !text.is_empty() => (id, text, options),
        _ => return told(REJECT_USAGE),
    };
    let mut to = None;
    let mut options = Options::of(options);
    while let Some(option) = options.pop() {
        match option {
            "--to" => to = Some(options.value_of(option)?),
            _ => return told(format!("unknown option: {option}")),
        }
    }
    let mut feedback = feedback.to_string();
    if feedback == "-" {
        let mut bytes = Vec::new();
        let read = std::io::stdin().read_to_end(&mut bytes);
        read.map_err(|error| format!("cannot read the feedback: {error}"))?;
        feedback = String::from_utf8_lossy(&bytes)
            .trim_end_matches('\n')
            .into();
    }
    if feedback.is_empty() {
        return told("the feedback is empty");
    }
    change_and_warn(
        engine,
        id,
        &Event::Reject {
            goal: id.to_string(),
            text: feedback,
            to: to.filter(|to| !to.is_empty()).map(String::from),
            by: by_cli(),
            stop: None,
        },
    )
}

fn mark(engine: &Engine, words: &[&str], event: impl Fn(String) -> Event) -> Done {
    need_queue(engine)?;
    let id = first(words, "an ID is required")?;
    change_and_warn(engine, &id, &event(id.clone()))
}

/// How long to wait for the terminal before a warning is left out
const WARNING_LIMIT: Duration = Duration::from_secs(2);

/// Change the queue, and say so if that frees resources which the worker of the goal may still be using, now or at
/// the end of a check that still runs. A busy worker does not keep them, because one that is stuck would block them
/// for good.
fn change_and_warn(engine: &Engine, id: &str, event: &Event) -> Done {
    let settled = engine.settle(event, &mut |_| Ok(())).map_err(failure)?;
    let park_holds = engine.settings.kernel.park_holds;
    // These commands also repair a goal that is damaged. One beyond its last step holds nothing that counts, and
    // looking for its last work step could take for ever.
    let sound = |goal: &&Goal| goal.step_idx() <= goal.step_count();
    let after = settled.queue.goal(id).filter(sound);
    let kept = after.map(|goal| goal.holds_by_status(park_holds));
    let check = after.and_then(Goal::running_check);
    let when = check.map_or("are free now".into(), |check| {
        format!("will be free when the check {} has ended", check.name)
    });
    let held = settled.before.goal(id).filter(sound);
    let mut freed = held.map_or_else(Vec::new, |goal| goal.holds(park_holds));
    freed.retain(|name| !kept.iter().flatten().any(|kept| kept == name));
    let before = settled.before.goal(id).cloned();
    finish(engine, engine.follow(settled))?;

    // The terminal is asked last, without the lock, so that it cannot delay the change or prevent it.
    let Some(goal) = before.filter(|_| !freed.is_empty()) else {
        return Ok(());
    };
    let doing = match worker_status(&engine.settings, &goal) {
        Some(drivers::Status::Working) => "is still working",
        Some(drivers::Status::Blocked) => "is blocked, maybe at a dialog, and may still go on",
        _ => return Ok(()),
    };
    engine.log(&format!(
        "WARN {id}: its worker {} {doing}, but these resources {when}: {}. Stop the worker, or let it finish before another goal that needs them starts",
        agent_name(id),
        freed.join(",")
    ));
    Ok(())
}

/// What the terminal says about the worker of a goal. `None` if there is no worker, or no answer in time. The
/// thread ends with this process then, but a program of the terminal that hangs stays until it ends by itself.
fn worker_status(settings: &Settings, goal: &Goal) -> Option<drivers::Status> {
    let terminal = settings.terminal(facts::backend(settings, goal))?;
    let handle = facts::Handle::of(goal);
    let (tell, answer) = mpsc::channel();
    thread::spawn(move || tell.send(terminal.state(&handle.worker())));
    match answer.recv_timeout(WARNING_LIMIT) {
        Ok(Presence::Alive { status, .. }) => Some(status),
        Ok(Presence::Gone) | Err(_) => None,
    }
}

/// Delete the files of a goal that is not in the queue any more. False if there is nothing to delete.
fn remove_left_behind(engine: &Engine, id: &str) -> Result<bool, Failure> {
    // Nobody can add a goal with this ID meanwhile.
    let lock = engine.store.lock()?;
    let gone = lock.read()?.goal(id).is_none();
    if !gone || files::left_behind(&engine.settings, id).is_none() {
        return Ok(false);
    }
    files::remove_goal_state(&engine.settings, id);
    drop(lock);
    if let Some(notes) = files::left_behind(&engine.settings, id) {
        return told(format!("cannot delete {}", notes.display()));
    }
    say(&format!(
        "Deleted the notes of {id}, which had left the queue"
    ));
    Ok(true)
}

fn remove(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let id = first(words, "usage: rm <id>")?;
    if remove_left_behind(engine, &id)? {
        return Ok(());
    }
    recover_check(engine, &id);
    let queue = engine.store.read()?;
    let goal = queue.goal(&id);
    let note = goal.and_then(|goal| adopted_note(&engine.settings, goal));
    let event = Event::Remove {
        seen: goal.map(Goal::stamp),
        goal: id,
    };
    let mut settled = engine.settle(&event, &mut |_| Ok(())).map_err(failure)?;
    settled.effects.extend(note.map(Effect::Reply));
    finish(engine, engine.follow(settled)).map(drop)
}

/// Resume a parked goal at the step where it stopped, with a new token.
fn resume(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let id = first(words, "usage: continue <id> [extra instructions]")?;
    let text = words.get(1).copied().unwrap_or_default();
    recover_check(engine, &id);
    let queue = engine.store.read()?;
    let parked = |goal: &&Goal| matches!(goal.status(), Status::Park { .. });
    let goal = queue.goal(&id).filter(parked);
    let alive = goal.is_some_and(|goal| facts::is_there(&engine.settings, goal));
    let asked = engine.ask(Some(&id), &|known| Event::Continue {
        goal: id.clone(),
        text: text.into(),
        alive,
        token: known.token.clone(),
    });
    let Some(settled) = asked.map_err(failure)? else {
        return Ok(());
    };
    let queue = finish(engine, engine.follow(settled))?;
    // The request did not arrive. The log has said why.
    let parked = queue
        .as_ref()
        .and_then(|queue| queue.goal(&id))
        .filter(parked);
    parked.map_or(Ok(()), |_| Err(Failure::Exit(1)))
}

/// Accept the current step of a parked goal as complete. The conditions are checked again, and the goal moves on
/// only if they hold. The command `done` ignores them.
fn accept(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let id = first(words, "usage: accept <id>")?;
    recover_check(engine, &id);
    let seen = engine.store.read()?.stamp(&id);
    let asked = engine.ask(Some(&id), &|known| Event::Accept {
        goal: id.clone(),
        seen: seen.clone(),
        facts: known.facts.clone(),
        checks: known.checks.clone(),
    });
    match asked.map_err(failure)? {
        Some(settled) => finish(engine, engine.follow(settled)).map(drop),
        None => Ok(()),
    }
}

/// Remove the worktrees of finished goals. Branches stay, and so do the results on them. Cleaning up takes these goals
/// out of the queue later.
fn clean(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let done = |goal: &&Goal| matches!(goal.status(), Status::Done { .. });
    let queue = engine.store.read()?;
    let ids: Vec<String> = if words.is_empty() {
        let goals = queue.goals().iter().filter(done);
        let goals = goals.filter(|goal| !goal.get("worktree").is_null());
        goals.map(|goal| goal.id().into()).collect()
    } else {
        // An ID never has a blank.
        let words = words.iter().flat_map(|word| word.split_whitespace());
        words.map(String::from).collect()
    };
    let (mut kept, mut gone) = (false, false);
    for id in ids {
        recover_check(engine, &id);
        let queue = engine.store.read()?;
        let goal = queue.goal(&id);
        if goal
            .filter(done)
            .is_some_and(|goal| goal.text("worktree").is_none())
        {
            say(&format!("{id}: has no worktree"));
            continue;
        }
        let event = Event::Clean {
            goal: id.clone(),
            seen: None,
        };
        let settled = engine.settle(&event, &mut |_| Ok(())).map_err(Halt::from);
        let cleaned = settled.and_then(|settled| {
            let note = settled.queue.goal(&id);
            let note = note.and_then(|goal| adopted_note(&engine.settings, goal));
            engine.follow(settled)?;
            Ok(note)
        });
        match cleaned {
            Ok(note) => {
                gone = true;
                if let Some(note) = note {
                    say(&note);
                }
            }
            Err(Halt::Overtaken(_)) => {} // The goal is gone, but so is the worktree.
            Err(Halt::Refused(refusal)) => {
                complain(&refusal.text);
                kept = true;
            }
            Err(halt) => return Err(failure(halt)),
        }
    }
    if gone && engine.settings.tidy {
        let tidy = engine.settings.command("tidy");
        say(&format!(
            "What was cleaned leaves the queue in the next round (or now: {tidy}). Notes stay, and so do branches that are not merged"
        ));
    }
    if kept { Err(Failure::Exit(1)) } else { Ok(()) }
}

/// Clean up after goals that are over, as a round does it, and say why the others stay.
fn clean_up(engine: &Engine, words: &[&str]) -> Done {
    if !words.is_empty() {
        return told("usage: tidy (for a single goal, use clean)");
    }
    need_sound_queue(engine)?;
    engine.tidy(true, None);
    if engine.settings.stopped() {
        return Err(Failure::Exit(stop::exit_code()));
    }
    let queue = engine.store.read()?;
    let mut kept = false;
    for (id, why, failed) in tidy::left(&engine.settings, &queue, now()) {
        say(&format!("{id}: {why}"));
        kept |= failed;
    }
    if kept { Err(Failure::Exit(1)) } else { Ok(()) }
}

// --- Rounds -----------------------------------------------------------------------

/// For whoever changes goals without a person: a queue with problems has to be repaired first.
fn need_sound_queue(engine: &Engine) -> Done {
    need_queue(engine)?;
    let found = problems(&engine.store.json()?);
    let found = found.map_err(|why| format!("cannot read queue.json: {why}"))?;
    if found.is_empty() {
        return Ok(());
    }
    complain(&found.join("\n"));
    told("queue.json has problems")
}

fn tick(engine: &Engine) -> Done {
    need_sound_queue(engine)?;
    engine.tick();
    if engine.settings.stopped() {
        return Err(Failure::Exit(stop::exit_code()));
    }
    Ok(())
}

/// What a person has to know about an agent that was taken over: pefleet did not open its terminal, so it
/// does not close it. A goal with a workspace has another worker by now, one that pefleet started.
fn adopted_note(settings: &Settings, goal: &Goal) -> Option<String> {
    let agent = get(goal.get("adopted"), "agent");
    if agent.is_null() || !goal.get("workspace").is_null() || !facts::is_there(settings, goal) {
        return None;
    }
    let name = agent_name(goal.id());
    let old = get(agent, "name");
    let how = if truthy(old) {
        let old = text(old);
        format!("To give it its old name back: herdr agent rename {name} {old}")
    } else {
        format!("To take its name away: herdr agent rename {name} --clear")
    };
    Some(format!(
        "The agent {name} was taken over, so it keeps running. {how}"
    ))
}

fn stop_daemon(engine: &Engine) -> Done {
    let Some(pid) = rounds::daemon(&engine.settings.home) else {
        say("No daemon is running");
        return Ok(());
    };
    // SAFETY: kill touches no memory.
    if unsafe { libc::kill(pid, libc::SIGTERM) } != 0 {
        let error = std::io::Error::last_os_error();
        return told(format!("cannot stop the daemon (PID {pid}): {error}"));
    }
    say(&format!(
        "Stopped the daemon (PID {pid}). Workers and the queue are left as they are"
    ));
    Ok(())
}
