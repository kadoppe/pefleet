//! The commands that need no worker. The texts are those of `pefleet.sh`, and so name it.

use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::Path;

use pefleet_kernel::json::{Map, alt, get, text, truthy};
use pefleet_kernel::problems::{branch_clashes, problems};
use pefleet_kernel::text::agent_name;
use pefleet_kernel::{Effect, Event, Goal, Kind, Origin, Queue, Status};
use serde_json::{Value, json};

use crate::drivers::git::Repo;
use crate::engine::{Engine, Failure, Refused, now, say};
use crate::settings::Settings;
use crate::{files, list, store, worker};

pub const USAGE: &str = include_str!("usage.txt");

const ADD_USAGE: &str = "usage: add <id> <prompt> [--after a,b@STEP] [--resources r,s] [--timeout-min N] [--cwd DIR] [--base REF] [--branch NAME] [--agent-args ARGS] [--artifact PATH]... [--copy PATH]... [--setup CMD] [--backend herdr|rex] [--steps-file JSON | --pipeline NAME]";
const REJECT_USAGE: &str = "usage: reject <id> <feedback, or - to read standard input> [--to STEP]";

type Done = Result<(), Failure>;

/// Run a command. `words` are its name and its arguments.
pub fn run(settings: Settings, words: &[String]) -> Done {
    let engine = Engine::new(settings);
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let (command, rest) = words.split_first().unwrap_or((&"help", &[]));
    // Like no command at all
    let command = if command.is_empty() { &"help" } else { command };
    match *command {
        "init" => init(&engine),
        "add" => add(&engine, rest),
        "list" | "ls" => show_list(&engine),
        "check" => check(&engine),
        "next" => next(&engine),
        "gates" => gates(&engine),
        "approve" => approve(&engine, rest),
        "reject" => reject(&engine, rest),
        "done" => mark(&engine, rest, |goal| Event::Finish { goal }),
        "reset" => mark(&engine, rest, |goal| Event::Reset { goal }),
        "rm" => remove(&engine, rest),
        "stop" => stop(&engine),
        "help" | "-h" | "--help" => {
            say(USAGE.trim_end());
            Ok(())
        }
        "tick" | "run" | "continue" | "accept" | "adopt" | "clean" => {
            told(format!("this version cannot do that yet: {command}"))
        }
        _ => Err(Failure::Usage),
    }
}

fn told<T>(why: impl Into<String>) -> Result<T, Failure> {
    Err(Failure::Told(why.into()))
}

fn need_queue(engine: &Engine) -> Done {
    if engine.store.path.is_file() {
        return Ok(());
    }
    let path = engine.store.path.display();
    told(format!(
        "no queue at {path} (create it with: pefleet.sh init)"
    ))
}

/// The first argument, which must not be empty
fn first(words: &[&str], why: &str) -> Result<String, Failure> {
    match words.first() {
        Some(word) if !word.is_empty() => Ok(word.to_string()),
        _ => told(why),
    }
}

/// The value after an option
fn value_of<'a>(option: &str, words: &mut VecDeque<&'a str>) -> Result<&'a str, Failure> {
    let why = || format!("unknown option, or one without a value: {option}");
    words.pop_front().ok_or_else(|| Failure::Told(why()))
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

/// Change the queue, and do what follows from it.
fn change(engine: &Engine, event: &Event) -> Done {
    let effects = engine.settle(event, &mut |_| Ok(())).map_err(failure)?;
    engine.act(effects);
    Ok(())
}

fn failure(refused: Refused) -> Failure {
    match refused {
        Refused::Failure(failure) => failure,
        Refused::Kernel(refusal) if refusal.kind == Kind::Problems => Failure::Lines(refusal.text),
        Refused::Kernel(refusal) => Failure::Told(refusal.text),
    }
}

// --- Adding -----------------------------------------------------------------------

const CANNOT_PARSE: &str = "cannot parse the arguments";

/// The documents in a file. `None` if it cannot be read.
fn documents(file: &Path) -> Option<Vec<Value>> {
    let bytes = fs::read(file).ok()?;
    let documents = serde_json::Deserializer::from_slice(store::without_mark(&bytes)).into_iter();
    documents.collect::<Result<_, _>>().ok()
}

/// The steps in a file. `shown` is what the user calls it.
fn read_steps(file: &Path, what: &str, shown: &str) -> Result<Value, Failure> {
    let Some(mut documents) = documents(file) else {
        return told(format!("cannot read the {what}: {shown}"));
    };
    match (documents.pop(), documents.is_empty()) {
        (Some(steps), true) => Ok(steps),
        _ => told(CANNOT_PARSE),
    }
}

fn read_pipeline(settings: &Settings, name: &str) -> Result<Value, Failure> {
    let good = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    if name.is_empty() || !name.bytes().all(good) {
        return told(format!("malformed pipeline name: {name}"));
    }
    match files::find(settings, "pipelines", &format!("{name}.json")) {
        Some(file) => read_steps(&file, "pipeline", &file.to_string_lossy()),
        None => told(format!("no such pipeline: {name}")),
    }
}

fn separated(names: &str) -> Vec<&str> {
    names.split(',').filter(|name| !name.is_empty()).collect()
}

fn new_goal(settings: &Settings, words: &[&str]) -> Result<Map, Failure> {
    let (id, prompt, options) = match words {
        [id, prompt, options @ ..] if !id.is_empty() && !prompt.is_empty() => (id, prompt, options),
        _ => return told(ADD_USAGE),
    };
    let own_cwd = settings.cwd.to_string_lossy();
    let (mut after, mut resources, mut timeout) = ("", "", "null");
    let (mut cwd, mut base, mut backend) = (&*own_cwd, "", "");
    let (mut branch, mut agent_args) = ("", "");
    let (mut steps, mut setup) = (Value::Null, None);
    let (mut artifacts, mut copy) = (Vec::new(), Vec::new());
    let mut options: VecDeque<&str> = options.iter().copied().collect();
    while let Some(option) = options.pop_front() {
        let simple = match option {
            "--after" => &mut after,
            "--resources" => &mut resources,
            "--timeout-min" => &mut timeout,
            "--cwd" => &mut cwd,
            "--base" => &mut base,
            "--backend" => &mut backend,
            "--branch" => &mut branch,
            "--agent-args" => &mut agent_args,
            "--artifact" => {
                artifacts.push(value_of(option, &mut options)?);
                continue;
            }
            "--copy" => {
                copy.push(value_of(option, &mut options)?);
                continue;
            }
            "--setup" => {
                setup = Some(value_of(option, &mut options)?);
                continue;
            }
            "--pipeline" | "--steps-file" => {
                if !steps.is_null() {
                    return told("use either --pipeline or --steps-file");
                }
                let name = value_of(option, &mut options)?;
                steps = if option == "--pipeline" {
                    read_pipeline(settings, name)?
                } else {
                    read_steps(&settings.cwd.join(name), "step definitions", name)?
                };
                continue;
            }
            _ => return told(format!("unknown option: {option}")),
        };
        *simple = value_of(option, &mut options)?;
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
    set("cwd", json!(cwd));
    set("after", json!(separated(after)));
    set("resources", json!(separated(resources)));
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

fn add(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let goal = new_goal(&engine.settings, words)?;
    // The goal is added and checked under one lock. Nothing is written if there is a problem.
    let mut files_exist = |queue: &Queue| {
        let missing = files::missing(&engine.settings, queue.goals().last());
        if missing.is_empty() {
            return Ok(());
        }
        Err(Failure::Lines(missing.join("\n")))
    };
    let effects = engine
        .settle(&Event::Add { goal }, &mut files_exist)
        .map_err(failure)?;
    engine.act(effects);
    Ok(())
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
    say("OK");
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

// --- Deciding ---------------------------------------------------------------------

/// The record of a decision made with a command
fn by_cli() -> Origin {
    Origin {
        source: "human".into(),
        via: "cli".into(),
    }
}

/// The commit of the branch of a goal, or nothing. The worktree may be on another branch.
fn branch_tip(settings: &Settings, goal: &Goal) -> String {
    let repo = alt(goal.get("repo"), goal.get("worktree")).as_str();
    let (Some(repo), Some(branch)) = (repo, goal.text("branch")) else {
        return String::new();
    };
    let repo = Repo {
        git: &settings.git(),
        dir: Path::new(repo),
    };
    repo.branch_tip(branch).unwrap_or_default()
}

fn approve(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let id = first(words, "usage: approve <id>")?;
    let queue = engine.store.read()?;
    let commit = match queue.goal(&id) {
        Some(goal) if matches!(goal.status(), Status::Gate { .. }) => {
            branch_tip(&engine.settings, goal)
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
    let mut options: VecDeque<&str> = options.iter().copied().collect();
    while let Some(option) = options.pop_front() {
        match option {
            "--to" => to = Some(value_of(option, &mut options)?),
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
    change(
        engine,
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
    change(engine, &event(first(words, "an ID is required")?))
}

fn remove(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let id = first(words, "usage: rm <id>")?;
    let queue = engine.store.read()?;
    let goal = queue.goal(&id);
    let note = goal.and_then(|goal| adopted_note(&engine.settings, goal));
    let event = Event::Remove {
        seen: goal.map(Goal::stamp),
        goal: id,
    };
    let mut effects = engine.settle(&event, &mut |_| Ok(())).map_err(failure)?;
    effects.extend(note.map(Effect::Reply));
    engine.act(effects);
    Ok(())
}

/// What a person has to know about an agent that was taken over: pefleet did not open its terminal, so it
/// does not close it. A goal with a workspace has another worker by now, one that pefleet started.
fn adopted_note(settings: &Settings, goal: &Goal) -> Option<String> {
    let agent = get(goal.get("adopted"), "agent");
    if agent.is_null() || !goal.get("workspace").is_null() || !worker::is_there(settings, goal) {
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

fn stop(engine: &Engine) -> Done {
    let pid = fs::read_to_string(engine.settings.home.join("daemon.pid"));
    let pid = pid.ok().and_then(|pid| pid.trim().parse().ok());
    // 0 and negative numbers stand for groups of processes.
    let Some(pid) = pid.filter(|pid| *pid > 0 && store::is_alive(*pid)) else {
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
