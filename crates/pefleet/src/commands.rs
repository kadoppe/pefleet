//! The commands, except for `adopt`.

mod planned;

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use pefleet_kernel::card_times::Record;
use pefleet_kernel::compare::compare;
use pefleet_kernel::event::{Again, Spot};
use pefleet_kernel::insights::{Period, find};
use pefleet_kernel::json::{Map, alt, get, items, text, truthy};
use pefleet_kernel::past::Past;
use pefleet_kernel::text::agent_name;
use pefleet_kernel::{Event, Goal, Origin, Queue, Status};
use serde_json::{Value, json};

use crate::chain::Halt;
use crate::daemon::{Started, Stopped};
use crate::drivers::git::Repo;
use crate::drivers::program::quoted;
use crate::drivers::{self, NoAnswer, Obstacle, Presence};
use crate::engine::{Engine, Failure, Refused, complain, local_time, now, say};
use crate::options::{
    CANNOT_PARSE, Done, Options, PROMPT_FILE, change, explained, failure, finish, keep_fit,
    need_fit, need_named_terminal, need_one_text, need_queue, no_queue, read_pipeline, read_steps,
    separated, text_and_options, text_from, told, until_option, unused, with_terminals, with_text,
};
use crate::sandbox::Sandbox;
use crate::screen;
use crate::settings::Settings;
use crate::{
    adopt, allow, answer, ask, author, card, cards, change, conf, daemon, doctor, facts, files,
    focus, history, inbox, insights, issues, launch, list, opened, orchestrate, place, policy,
    queue_check, queues, review, reviews, rounds, sent, state, stop, tidy, times, tokens, top,
    wait,
};

/// The help
pub fn usage() -> String {
    with_terminals(include_str!("usage.txt"))
}

const ADD_USAGE: &str = "usage: add <id> <prompt>|--prompt-file FILE [--after a,b@STEP]... [--resources r,s]... [--timeout-min N] [--cwd DIR] [--base REF] [--branch NAME] [--agent-kind KIND] [--agent-args ARGS] [--artifact PATH]... [--copy PATH]... [--setup CMD] [--backend {{terminals}}] [--ask-person] [--theme NAME] [--first | --ahead-of ID] [--steps-file JSON | --pipeline NAME] [--from URL [--again [--after-plan]]] [--pr URL] [--fits REASON]";
const APPROVE_USAGE: &str =
    "usage: approve <id> [--tell TEXT | --prompt-file FILE] [--without-review | --whole-issue]";
const ASK_PERSON_USAGE: &str = "usage: ask-person <id>... | --all";
const OPENED_USAGE: &str = "usage: opened [--since 12h|2d|\"YYYY-MM-DD HH:MM\"] [--json]";
const CLEAN_USAGE: &str = "usage: clean [id...]";
const CONTINUE_USAGE: &str = "usage: continue <id> [extra instructions | --prompt-file FILE]";
const INSIGHTS_USAGE: &str = "usage: insights [--since 24h|7d|\"YYYY-MM-DD HH:MM\"] [--until TIME] [--compare-since TIME [--compare-until TIME]] [--json]";
const REJECT_USAGE: &str =
    "usage: reject <id> <feedback, or - to read standard input>|--prompt-file FILE [--to STEP]";
const URGENT_USAGE: &str = "usage: urgent <id> [--off]";
const PAUSE_USAGE: &str = "usage: pause <id>... [--off]";
const WAIT_USAGE: &str = "usage: wait [--follow --json | --json] [--timeout-min N] | wait --card NAME [--card NAME]... [--timeout-min N]";

/// The commands that take no arguments. `help` and `--version` do not either, and `main` looks at those.
const ALONE: &[&str] = &[
    "init", "list", "ls", "check", "doctor", "next", "gates", "start", "stop", "tick", "run",
];

/// The commands after which something is going to happen that somebody has to hear of. `ask` is one of them only with a
/// question.
const MOVES_GOALS: &[&str] = &["add", "approve", "ask", "reject", "continue", "accept"];

/// Refuse whatever follows a command that takes no arguments. Somebody who adds an ID means one goal, and the command
/// is about all of them.
pub fn need_nothing(command: &str, words: usize) -> Done {
    if words == 0 {
        return Ok(());
    }
    told(format!(
        "{command} takes no arguments, so nothing was done\nusage: {command}"
    ))
}

/// The same for a command of [`ALONE`]. `stop` says what to use for a goal.
fn need_alone(settings: &Settings, words: &[String]) -> Done {
    match words {
        [command, words @ ..] if ALONE.contains(&command.as_str()) => {
            if command == "stop"
                && let [id] = words
                && !id.is_empty()
                && !id.starts_with('-')
            {
                return told(not_one_goal(settings, id));
            }
            need_nothing(command, words.len())
        }
        _ => Ok(()),
    }
}

/// The answer to `stop ID`. It does not look at the queue: `stop` also works where nothing in there may be used.
fn not_one_goal(settings: &Settings, id: &str) -> String {
    let id = quoted(Path::new(id));
    let done = settings.command(&format!("done {id}"));
    let rm = settings.command(&format!("rm {id}"));
    let clean = settings.command(&format!("clean {id}"));
    format!(
        "stop is for the daemon and not for a single goal, so nothing was done. To end only this goal: {done}. Goals that wait for it go on then. To remove it, if it has not started: {rm}. If it is done already, this ends what still goes on for it: {clean}. pefleet cannot interrupt a worker, so stop that in its terminal\nusage: stop"
    )
}

/// Run a command. `words` are its name and its arguments. The help is in `main`, because it needs no settings.
pub fn run(mut settings: Settings, words: &[String]) -> Done {
    need_alone(&settings, words)?;
    // These run programs with a time limit, which do not get the signals for pefleet.
    let waits = [
        "monitor",
        "tick",
        "run",
        "accept",
        "doctor",
        "extension",
        "tidy",
        "issues",
        "inbox",
        "rm",
        "preview",
        "review",
    ];
    let asks_tracker = |word: &str| {
        (word == "card" && words.get(1).is_some_and(|w| w == "--planned"))
            || word == "add" && words.iter().any(|word| word == "--from")
    };
    let waits = |word: &String| waits.contains(&word.as_str()) || asks_tracker(word);
    // Who brings a flag, such as a test, listens to signals without our help.
    if settings.stop.is_none() && words.first().is_some_and(waits) {
        settings.stop = Some(stop::listen());
    }
    if files::go_with_daemon(words.first().map(String::as_str))
        && let Some(kept) = daemon::kept(&settings.home)
    {
        settings.use_shipped(kept);
    }
    allow::before(&settings, words)?;
    let mut engine = Engine::new(settings);
    engine.settings.check_home()?;
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let (command, rest) = words.split_first().ok_or(Failure::Usage)?;
    if *command == "top" {
        // A thread that nobody waits for at the end takes the settings along.
        return show_top(engine, rest);
    }
    if *command == "inbox" {
        return show_inbox(engine, rest);
    }
    let done = run_command(&mut engine, command, rest);
    // Whatever came of it ends for this reason, and the person has to hear it.
    let done = match engine.settings.refusal.get() {
        Some(why) => return told(why),
        None => done,
    };
    // Without a text, the failure came after the decision, such as a request that did not arrive. A signal is another matter.
    let has_moved = match &done {
        Ok(()) => true,
        Err(Failure::Exit(_)) => !engine.settings.stopped(),
        Err(_) => false,
    };
    let moves_goals =
        MOVES_GOALS.contains(command) && !(*command == "ask" && ask::only_shows(rest));
    if has_moved
        && moves_goals
        && let Some(hint) = wait::hint(&engine)
    {
        complain(&hint);
    }
    done
}

fn run_command(engine: &mut Engine, command: &str, rest: &[&str]) -> Done {
    match command {
        "init" => init(engine),
        "add" => add(engine, rest),
        "list" | "ls" => show_list(engine),
        "check" => check(engine),
        "doctor" => doctor::run(engine),
        "next" => next(engine),
        "gates" => gates(engine),
        "opened" => show_opened(engine, rest),
        "state" => show_state(engine, rest),
        "times" => show_times(engine, rest),
        "recap" => crate::recap::run(engine, rest),
        "retro" => insights::retro::run(engine, rest),
        "insights" => show_insights(engine, rest),
        "issues" => {
            if rest.contains(&"--project-sync") {
                planned::sync::preview(engine, rest)
            } else if rest.contains(&"--planned") {
                planned::preview(engine, rest)
            } else {
                issues::run(engine, rest)
            }
        }
        "preview" => sent::run(engine, rest),
        "monitor" => monitoring(engine, rest),
        "wait" => wait_for_news(engine, rest),
        "approve" => approve(engine, rest),
        "reject" => reject(engine, rest),
        "ask" => ask::run(engine, rest, by_cli()),
        "ask-person" => ask_person(engine, rest),
        "done" => mark(engine, command, rest, "usage: done <id>", |goal| {
            Event::Finish { goal }
        }),
        "reset" => mark(engine, command, rest, "usage: reset <id>", |goal| {
            let commit = tip_if_known(engine, &goal);
            Event::Reset { goal, commit }
        }),
        "urgent" => urgent(engine, rest),
        "pause" => pause(engine, rest),
        "focus" => focus::run(engine, rest),
        "change" => change::run(engine, rest),
        "rm" => remove(engine, rest),
        "start" => {
            need_named_terminal(&engine.settings)?;
            start_daemon(engine)
        }
        "stop" => stop_daemon(engine),
        "tick" => {
            need_named_terminal(&engine.settings)?;
            tick(engine)
        }
        "run" => {
            need_named_terminal(&engine.settings)?;
            need_sound_queue(engine)?;
            let settings = &engine.settings;
            rounds::note_panics(settings.home.clone(), settings.log.clone());
            engine.run_with_intake(planned::job(settings))
        }
        "continue" => resume(engine, rest),
        "accept" => accept(engine, rest),
        "adopt" => {
            need_named_terminal(&engine.settings)?;
            adopt::run(engine, rest)
        }
        "card" => {
            if rest.first() == Some(&"--planned") {
                planned::next::review(engine, rest)
            } else {
                card::run(engine, rest)
            }
        }
        "review" => review::run(engine, rest),
        "allow" => allow::run(engine, rest),
        "clean" => clean(engine, rest),
        "tidy" => clean_up(engine, rest),
        "orchestrate" => orchestrate::run(engine, rest),
        "extension" => author::run(engine, rest),
        _ => Err(Failure::Usage),
    }
}

fn show_top(engine: Engine, rest: &[&str]) -> Done {
    const USAGE: &str =
        "usage: top [--all | --from FILE] [--no-text] [--still] [--ascii] [--terminal-colors]";
    let mut options = Options::of(rest, USAGE);
    let (mut from, mut all, mut texts) = (None, false, true);
    let mut wishes = top::Wishes {
        sandbox: engine.settings.sandbox().is_some(),
        ..top::Wishes::default()
    };
    while let Some(option) = options.pop() {
        match option {
            "--still" => wishes.still = true,
            "--ascii" => wishes.ascii = true,
            "--terminal-colors" => wishes.scheme = true,
            "--all" => all = true,
            "--no-text" => texts = false,
            "--from" => from = Some(options.value_of(option)?),
            _ => return told(USAGE),
        }
    }
    let git = engine.settings.git();
    let show_diff = |dir: &Path, between: &str| Repo { git: &git, dir }.show_diff(between);
    let from = match from {
        Some(_) if all => return told("use either --all or --from"),
        Some(file) => top::From::File {
            path: engine.settings.here.join(file),
            texts,
        },
        None => {
            let own = need_queue(&engine);
            if !all {
                own?;
            }
            let state = engine
                .settings
                .command(if all { "state --all" } else { "state" });
            if !top::has_terminal() {
                return told(format!(
                    "top needs a terminal to show something in. For programs, this prints the same as JSON: {state}"
                ));
            }
            match all {
                true => top::From::Looks(eyes_for_all(engine, texts)?),
                false => {
                    let mut watcher = state::Watcher::new(engine.settings, texts);
                    top::From::Look(Box::new(move |span| watcher.look(span)))
                }
            }
        }
    };
    ended(top::run(from, &wishes, local_time, &show_diff))
}

fn ended(view: Result<top::End, String>) -> Done {
    match view {
        Ok(top::End::Left) => Ok(()),
        Ok(top::End::Signal) => Err(Failure::Exit(stop::exit_code())),
        Err(why) => told(why),
    }
}

/// One for each queue, that of this place first. All that can ask or say something happens before there is a view.
fn eyes_for_all(engine: Engine, texts: bool) -> Result<Vec<top::Eye>, Failure> {
    let others = other_queues(&engine);
    let own = need_queue(&engine).is_ok().then_some(engine.settings);
    let mut eyes = Vec::new();
    let is_own = own.is_some();
    for (settings, n) in own.into_iter().chain(others).zip(0..) {
        let name = settings.project_name().into();
        // As `inbox` has it, because the path tells queues of the same name apart
        let home = queues::home_of(&settings).unwrap_or_else(|_| settings.home.clone());
        let home = home.to_string_lossy().into_owned();
        let mut watcher = state::Watcher::new(settings, texts);
        let resolved = home.clone();
        let look = move |span| match watcher.look(span) {
            mut found if is_own && n == 0 || state::is_alive(&found) => {
                found["queue"]["home"] = resolved.as_str().into();
                found
            }
            _ => Value::Null,
        };
        eyes.push(top::Eye {
            name,
            home,
            look: Box::new(look),
        });
    }
    if eyes.is_empty() {
        return told(
            "no queue is known. There is none here, and one elsewhere is known once its daemon has started",
        );
    }
    Ok(eyes)
}

/// Everything that needs the person, from all queues or just this one. Without a terminal, it is printed once.
fn show_inbox(engine: Engine, rest: &[&str]) -> Done {
    let here = match rest {
        [] => false,
        ["--here"] => true,
        _ => return told("usage: inbox [--here]"),
    };
    // Nothing gives an answer in the name of the person by accident, such as an agent that looks at a terminal.
    let is_of_agent = engine.is_of_agent();
    let sandbox = engine.settings.sandbox().cloned();
    let given = engine.settings.given.clone();
    let cards = || cards::Cards::of(given.as_ref());
    let git = engine.settings.git();
    // Discovery runs the configuration of every queue it finds.
    let (own, others) = if here {
        need_queue(&engine)?;
        (Some(engine.settings), Vec::new())
    } else {
        let others = other_queues(&engine);
        (
            need_queue(&engine).is_ok().then_some(engine.settings),
            others,
        )
    };
    let (mut eyes, mut queues_here) = (Vec::new(), Vec::new());
    for mut settings in own.into_iter().chain(others) {
        // So that a signal also ends what is asked about another queue
        settings.stop = Some(stop::listen());
        let home = match queues::home_of(&settings) {
            Ok(home) => {
                if here {
                    settings.keep_home(&home)?;
                }
                home.to_string_lossy().into_owned()
            }
            Err(error) if here => {
                return told(format!("cannot find {}: {error}", settings.home.display()));
            }
            Err(error) => {
                complain(&format!(
                    "pefleet: cannot find {}: {error}",
                    settings.home.display()
                ));
                continue;
            }
        };
        let settings = Arc::new(settings);
        queues_here.push((home.clone(), settings.clone()));
        let name = settings.project_name().into();
        let mut watcher = inbox::Watcher::new(settings, home.clone(), cards()?);
        eyes.push(top::Eye {
            name,
            home,
            look: Box::new(move |_| watcher.look()),
        });
    }
    // The extra watcher includes every card outside the known homes.
    if !here {
        let all = cards()?;
        let homes: Vec<String> = queues_here.iter().map(|(home, _)| home.clone()).collect();
        eyes.push(top::Eye {
            name: String::new(),
            home: String::new(),
            look: Box::new(move |_| inbox::others(&all, &homes)),
        });
    }
    if top::has_terminal() {
        let places = answer::Places {
            cards: cards()?,
            queues: queues_here,
        };
        let selected = here.then(|| &places.queues[0]);
        let check = || selected.map_or(Ok(()), |(_, settings)| settings.check_home());
        let show_diff = |dir: &Path, between: &str| {
            if let Err(why) = check() {
                return Some(why);
            }
            Repo { git: &git, dir }.show_diff(between)
        };
        let terminal = screen::name_of(libc::STDIN_FILENO).unwrap_or_default();
        let via = format!("inbox {terminal} (pid {})", std::process::id());
        let give = |entry: &Value, say: top::inbox::Say| {
            use top::inbox::Say;
            check()?;
            // Answers to ordinary questions go straight to the shared card store.
            if let Some((home, _)) = selected {
                for part in [&entry["card"], &entry["verdict"]] {
                    if !part.is_null() && part["home"].as_str() != Some(home.as_str()) {
                        return Err("This entry does not belong to this queue.".into());
                    }
                }
            }
            let say = match say {
                Say::Yes => answer::Say::Yes,
                Say::No => answer::Say::No,
                Say::Reject(text) => answer::Say::Reject(text),
                Say::Option(number) => answer::Say::Option(number),
                Say::Text(text) => answer::Say::Text(text),
                Say::Ask(text) => answer::Say::Ask(text),
                Say::Back => answer::Say::Back,
            };
            answer::give(&places, entry, say, &via)
        };
        let edit = |entry: &Value, text: &str| {
            check()?;
            let set = |name| std::env::var(name).ok().filter(|editor| !editor.is_empty());
            let editor = set("VISUAL").or_else(|| set("EDITOR"));
            answer::edit(editor.as_deref().unwrap_or("vi"), entry, text)
        };
        let open = |entry: &Value, order: &top::inbox::Order, on_terminal: bool| {
            check()?;
            let which = review::Which {
                part: order.part.as_deref(),
                again: order.again,
                ..review::Which::default()
            };
            let opened = review::open(&places, entry, &which, !order.is_chosen, on_terminal)?;
            Ok(match opened {
                review::Opened::Said(text) => top::inbox::Opened::Said(text),
                review::Opened::Parts(parts, why) => top::inbox::Opened::Parts(parts, why),
                review::Opened::Older(question) => top::inbox::Opened::Older(question),
                review::Opened::NeedsTerminal => top::inbox::Opened::NeedsTerminal,
            })
        };
        let pause = |entry: &Value, on: bool| {
            check()?;
            answer::pause(&places, entry, on)
        };
        let choices = |entry: &Value| {
            check()?;
            answer::selection::list(&places, entry)
        };
        let submit = |shown: &Value| {
            check()?;
            answer::selection::submit(&places, shown, &via)
        };
        let answering = (!is_of_agent).then_some(top::inbox::Answering {
            choices: &choices,
            submit: &submit,
            give: &give,
            open: &open,
            edit: &edit,
            pause: &pause,
        });
        let _open = answering.and_then(|_| {
            places
                .cards
                .hold_open(selected.map(|(home, _)| home.as_str()))
        });
        return ended(top::inbox::run(
            eyes,
            sandbox.is_some(),
            here,
            local_time,
            &show_diff,
            answering,
        ));
    }
    let text = top::inbox::text(eyes)?;
    if let Some(sandbox) = sandbox {
        say(&format!(
            "SANDBOX {}: queues outside of it are not shown",
            sandbox.dir().display()
        ));
    }
    if here {
        say("inbox --here");
    }
    say(text.trim_end());
    Ok(())
}

/// The only argument, the ID of a goal. Whatever else a person says would be ignored, and it can be a condition. The
/// answer names the command that takes such words, if the goal is where one does.
fn only_id(engine: &Engine, command: &str, words: &[&str], usage: &str) -> Result<String, Failure> {
    let id = first(words, usage)?;
    let more = words[1..].iter().copied();
    let more: Vec<&str> = more.filter(|word| !word.is_empty()).collect();
    let is_odd = id.starts_with('-');
    if more.is_empty() && !is_odd {
        return Ok(id);
    }
    let queue = engine.store.read()?;
    // No ID begins like this, unless somebody has written it into the queue. Then these commands have to repair that.
    if is_odd && queue.goal(&id).is_none() {
        return told(usage);
    }
    if more.is_empty() {
        return Ok(id);
    }
    let goal = queue.goal(&id);
    let instead = match goal.map(Goal::status) {
        _ if command == "rm" => None,
        Some(Status::Gate { .. }) => Some(("To have something changed first", "reject")),
        Some(Status::Park { .. }) => Some(("To tell its worker something", "continue")),
        _ => None,
    };
    let mut instead = instead.map_or(String::new(), |(purpose, other)| {
        let right = with_text(&engine.settings, &[other, &id], &more);
        format!(". {purpose}: {right}")
    });
    let at_gate = |goal: &&Goal| matches!(goal.status(), Status::Gate { .. });
    let reader = goal.filter(at_gate).and_then(Goal::next_work);
    if command == "approve" && reader.is_some() {
        let right = with_text(&engine.settings, &["approve", &id, TELL], &more);
        instead += &format!(". To approve, and tell the worker this for its next step: {right}");
    }
    let only = match command {
        "approve" | "rm" => "nothing else but its options",
        _ => "nothing else",
    };
    told(format!(
        "{command} takes the ID of one goal and {only}, so nothing was done. Several goals need a command each{instead}\n{usage}"
    ))
}

/// The first argument, which must not be empty
fn first(words: &[&str], why: &str) -> Result<String, Failure> {
    match words.first() {
        Some(word) if !word.is_empty() => Ok(word.to_string()),
        _ => told(why),
    }
}

fn init(engine: &Engine) -> Done {
    let (home, path) = (&engine.settings.home, &engine.store.path);
    let cannot =
        |path: &Path, error| Failure::Told(format!("cannot create {}: {error}", path.display()));
    fs::create_dir_all(home).map_err(|error| cannot(home, error))?;
    if engine.settings.sandbox().is_some() {
        // First, because a queue without it is refused
        let mark = Sandbox::mark(home);
        fs::write(&mark, "").map_err(|error| cannot(&mark, error))?;
    }
    let file = OpenOptions::new().write(true).create_new(true).open(path);
    let mut file = file.map_err(|error| match error.kind() {
        ErrorKind::AlreadyExists => Failure::Told(format!("already exists: {}", path.display())),
        _ => cannot(path, error),
    })?;
    let empty = "{\n  \"version\": 1,\n  \"goals\": []\n}\n";
    file.write_all(empty.as_bytes())
        .map_err(|error| cannot(path, error))?;
    say(&format!("Created {}", path.display()));
    if let Some(Obstacle { why, repair }) = place::not_ignored(&engine.settings, &[]) {
        say(&format!("{why}. Repair: {repair}"));
    }
    say(&format!(
        "To see whether anything is missing for the first goal: {}",
        engine.settings.command("doctor")
    ));
    Ok(())
}

/// A check may have lost its pefleet. If its program has ended since, do not refuse a command because of it, also
/// when no round runs.
fn recover_check(engine: &Engine, id: &str) {
    // If this fails, the kernel still knows of the check, and the command says so.
    let _ = engine.recover_check(id);
}

// --- Adding -----------------------------------------------------------------------

/// What a person has typed behind `add`
struct NewGoal {
    goal: Map,
    place: Option<Spot>,
    /// The address of the issue that it is made from
    from: Option<String>,
    again: Again,
    /// Why it fits the policy, as given
    fits: Option<String>,
}

fn new_goal(settings: &Settings, words: &[&str]) -> Result<NewGoal, Failure> {
    let (id, (written, options)) = match words {
        [id, rest @ ..] if !id.is_empty() && !id.starts_with('-') => (id, text_and_options(rest)),
        _ => return told(with_terminals(ADD_USAGE)),
    };
    if written == Some("") {
        return told(with_terminals(ADD_USAGE));
    }
    let (text, rest) = until_option(&words[1..]);
    need_one_text(settings, &["add", id], text, rest, "prompt")?;
    let mut from_file = None;
    let (mut after, mut resources, mut timeout) = (Vec::new(), Vec::new(), "null");
    let (mut cwd, mut base, mut backend) = ("", "", "");
    let (mut branch, mut agent_args, mut theme) = ("", "", "");
    let mut agent_kind = None;
    let (mut steps, mut setup) = (Value::Null, None);
    let (mut artifacts, mut copy) = (Vec::new(), Vec::new());
    let (mut ask_person, mut place) = (false, None);
    let (mut from, mut again, mut fits) = (None, Again::default(), None);
    let mut pull_request = None;
    let mut options = Options::of(options, ADD_USAGE);
    while let Some(option) = options.pop() {
        let simple = match option {
            PROMPT_FILE => {
                from_file = Some(options.value_of(option)?);
                continue;
            }
            "--timeout-min" => &mut timeout,
            "--cwd" => &mut cwd,
            "--base" => &mut base,
            "--backend" => &mut backend,
            "--branch" => &mut branch,
            "--agent-args" => &mut agent_args,
            "--theme" => &mut theme,
            "--agent-kind" => {
                agent_kind = Some(options.value_of(option)?);
                continue;
            }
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
            "--ask-person" => {
                ask_person = options.flag(option)?;
                continue;
            }
            "--first" | "--ahead-of" if place.is_some() => return told(with_terminals(ADD_USAGE)),
            "--first" | "--ahead-of" => {
                place = Some(options.spot(option)?);
                continue;
            }
            "--from" => {
                from = Some(options.value_of(option)?.to_string());
                continue;
            }
            "--again" => {
                again.again = options.flag(option)?;
                continue;
            }
            "--after-plan" => {
                again.after_plan = options.flag(option)?;
                continue;
            }
            "--pr" => {
                pull_request = Some(options.value_of(option)?);
                continue;
            }
            "--fits" => {
                fits = Some(options.value_of(option)?.to_string());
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
                    read_steps(
                        settings,
                        &settings.here.join(name),
                        "step definitions",
                        name,
                    )?
                };
                continue;
            }
            _ => return options.unknown(option),
        };
        *simple = options.value_of(option)?;
    }
    if again.again && from.is_none() {
        return told("--again is for another goal from an issue, so it needs --from");
    }
    if agent_kind.is_some_and(|kind: &str| kind.trim().is_empty()) {
        return told("--agent-kind needs the name of an agent");
    }
    if again.after_plan && !again.again {
        return told(
            "--after-plan is for another goal after one that only planned the work, so it needs --again",
        );
    }
    if let Some(address) = pull_request {
        pull_request_here(settings, cwd, branch, address)?;
    }
    let Some(prompt) = text_from(settings, written, from_file, "prompt")? else {
        return told(with_terminals(ADD_USAGE));
    };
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
        ("agent_kind", agent_kind.unwrap_or_default()),
        ("agent_args", agent_args),
        ("theme", theme),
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
    if ask_person {
        set("ask_person", json!(true));
    }
    if let Some(address) = pull_request {
        set("pull_request", json!(address));
    }
    Ok(NewGoal {
        goal,
        place,
        from,
        again,
        fits,
    })
}

/// What `add` can tell about a pull request that a goal is to work on without asking GitHub: one address, and its
/// branch here, where it was when it was last fetched. The check `github/pr` finds out the rest.
fn pull_request_here(settings: &Settings, cwd: &str, branch: &str, address: &str) -> Done {
    if branch.is_empty() {
        return told("--pr needs --branch with the branch of that pull request");
    }
    if address.is_empty() || address.chars().any(char::is_whitespace) {
        return told("--pr takes one address on one line");
    }
    let git = settings.git();
    let dir = settings.goal_dir(cwd)?;
    let repo = Repo {
        git: &git,
        dir: &dir,
    };
    let fetch = format!("git fetch origin {branch}:{branch}");
    if !repo.has_branch(branch) {
        return told(format!(
            "the branch {branch} is not here. Fetch it first, for example: {fetch}"
        ));
    }
    let local = format!("refs/heads/{branch}");
    let Some(refs) = repo.refs(&[&local]) else {
        return told(format!("git does not answer about the branch {branch}"));
    };
    let Some(here) = refs.iter().find(|r| r.name == local) else {
        return Ok(());
    };
    // Only a remote-tracking branch says where the pull request was. Another local branch says nothing about it.
    let Some(remote) = here.upstream.strip_prefix("refs/remotes/") else {
        return Ok(());
    };
    let there = repo.commit(&here.upstream);
    if there.is_some_and(|there| there != here.commit) {
        return told(format!(
            "the branch {branch} is not where {remote} is. Bring it up to date first, for example: {fetch}"
        ));
    }
    Ok(())
}

fn add(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    if let ["--planned-next", rest @ ..] = words {
        return planned::next::add(engine, rest);
    }
    let NewGoal {
        mut goal,
        place,
        from,
        again,
        fits,
    } = new_goal(&engine.settings, words)?;
    let id = text(get(&Value::Object(goal.clone()), "id"));
    // Before the tracker is asked, because a goal that does not fit needs no issue
    let fits = need_fit(
        &engine.settings,
        fits.as_deref(),
        &format!("add {id} ..."),
        "Not added.",
    )?;
    if let Some(fit) = &fits {
        goal.insert("fits".into(), json!(fit.reason));
    }
    let mut remark = None;
    // The item is known only after find. A concurrent repeat may already
    // have left the queue by the time the issue check returns.
    let observed = if again.again {
        Some(engine.store.read()?.to_json()["taken"].take())
    } else {
        None
    };
    // Before the lock, because the tracker and the check can take their time
    if let Some(url) = from {
        let issue = issues::admitted(&engine.settings, &url, &id)?;
        goal.insert("from".into(), issue.from);
        remark = issue.remark;
    }
    let added = settle_add(engine, &id, goal, place, again, |before, after| {
        if let Some(observed) = &observed {
            let item = text(&after.goal(&id).expect("new goal").get("from")["item"]);
            if observed[&item] != before.to_json()["taken"][&item] {
                return told("issue history changed during add, check its goals first");
            }
        }
        Ok(())
    })?;
    // As soon as the goal is in the queue
    if let Some(fit) = fits {
        keep_fit(&engine.settings, &id, &fit, "add");
    }
    let first = first_in_repository(&engine.settings, &added.queue, &id);
    let followed = engine.follow(added);
    // The goal is in the queue now, whatever came after that. Programs read the other output.
    if let Some(remark) = remark {
        complain(&remark);
    }
    if let Some(first) = first {
        complain(&first);
    }
    finish(engine, followed).map(drop)
}

fn settle_add(
    engine: &Engine,
    id: &str,
    goal: Map,
    place: Option<Spot>,
    again: Again,
    mut before_write: impl FnMut(&Queue, &Queue) -> Done,
) -> Result<crate::engine::Settled, Failure> {
    // The goal is added and checked under one lock. Nothing is written if there is a problem.
    let mut files_exist = |before: &Queue, queue: &Queue| {
        unused(&engine.settings, id)?;
        let goal = queue.goal(id);
        let missing = files::missing(&engine.settings, goal).into_iter();
        let mut missing: Vec<String> = missing.map(|flaw| flaw.to_string()).collect();
        missing.extend(goal.and_then(|goal| launch::refusal(&engine.settings, goal)));
        if missing.is_empty() {
            return before_write(before, queue);
        }
        Err(Failure::Lines(missing.join("\n")))
    };
    let after: Vec<String> = items(goal.get("after").unwrap_or(&Value::Null))
        .iter()
        .map(text)
        .collect();
    let event = Event::Add {
        goal,
        place,
        again: again.again,
        after_plan: again.after_plan,
    };
    let added = engine.settle_checked(&event, &mut files_exist);
    let added = added.map_err(|refused| match refused {
        Refused::Failure(failure) => failure,
        refused => explained(&engine.settings, failure(refused), &after),
    })?;
    Ok(added)
}

/// What a person has to know if a goal works in a repository that neither the queue nor any other goal in it is in. Its
/// agent may not trust that folder yet. Goals that have left the queue are not known, so this is only a warning.
fn first_in_repository(settings: &Settings, queue: &Queue, id: &str) -> Option<String> {
    let repository = |dir: &Path| {
        let dir = settings.cwd.join(dir);
        let dir = dir.canonicalize().unwrap_or(dir);
        dir.ancestors()
            .find(|dir| dir.join(".git").exists())
            .map(PathBuf::from)
    };
    let here = repository(Path::new(queue.goal(id)?.text("cwd")?))?;
    let others = queue.goals().iter().filter(|other| other.id() != id);
    let mut dirs = others.filter_map(|other| other.text("cwd"));
    // The queue's own repository is where its home is. A home outside of one belongs to where pefleet works.
    let own = repository(&settings.home).or_else(|| repository(&settings.cwd));
    let known = own.as_ref() == Some(&here)
        || dirs.any(|dir| repository(Path::new(dir)).as_ref() == Some(&here));
    (!known).then(|| {
        format!(
            "{id} is the first goal of this queue in {}. If its agent does not trust that folder yet, it stops at that question as it starts, and {id} is parked. Trust it there once in the worker's terminal if you do, and use continue, or start the agent there once by hand before",
            here.display()
        )
    })
}

// --- Looking ----------------------------------------------------------------------

fn show_list(engine: &Engine) -> Done {
    need_queue(engine)?;
    let queue = engine.store.read()?;
    say(list::table(&engine.settings, &queue, now()).trim_end_matches('\n'));
    // Programs read the table, so none of this goes with it.
    if let Some(quick) = list::quick(&engine.settings, &queue, now()) {
        complain(&quick);
    }
    if let Some(sums) = list::sums(&engine.settings, &queue, now()) {
        complain(&sums);
    }
    if let Some(focus) = list::focus(&queue) {
        complain(&focus);
    }
    if let Some(why) = focus::unreadable(engine, &queue) {
        complain(&why);
    }
    if let Err(why) = queue.check_usable() {
        // A daemon would not start either.
        complain(&format!(
            "{why}. No goal goes on until that is repaired in {}",
            engine.store.path.display()
        ));
        return Ok(());
    }
    // Programs read the table, so this does not go with it.
    if daemon::running(&engine.settings.home).is_none()
        && (engine.needs_daemon(&queue) || planned::job(&engine.settings).is_some())
    {
        let start = engine.settings.command("start");
        complain(&format!(
            "No daemon is running, so nothing goes on here. Start it with: {start}"
        ));
    }
    Ok(())
}

fn check(engine: &Engine) -> Done {
    need_queue(engine)?;
    let (queue, found) = queue_check::inspect(engine)?;
    let mut lines: Vec<String> = found.iter().map(files::Flaw::to_string).collect();
    lines.extend(queue.check_taken().err());
    lines.extend(queue.check_focus().err());
    if !lines.is_empty() {
        return told(lines.join("\n"));
    }
    // With the place, because it does not depend on the directory that the person is in
    say(&format!("OK: {}", engine.settings.home.display()));
    if let Some(sandbox) = engine.settings.sandbox() {
        say(&format!("SANDBOX {}", sandbox.dir().display()));
    }
    if let Some(notes) = files::notes(&engine.settings) {
        say(&format!(
            "Notes for whoever looks after this queue: {}",
            notes.display()
        ));
    }
    match policy::read(&engine.settings) {
        Ok(Some(policy)) => say(&format!(
            "Policy for new goals: {}. add and adopt need --fits",
            policy.path.display()
        )),
        Ok(None) => {}
        // The queue is fine, but no goal can be added until this is repaired.
        Err(why) => say(&format!(
            "{why}. add and adopt refuse every goal until it can be read"
        )),
    }
    for line in files::own_beside_project(&engine.settings) {
        say(&line);
    }
    // The queue is fine all the same, and nobody can be quite sure what a script means.
    let hints = conf::slips(&engine.settings).into_iter();
    for hint in hints.chain(queue_check::ignored(engine, &queue)) {
        say(&hint.to_string());
    }
    Ok(())
}

fn next(engine: &Engine) -> Done {
    need_queue(engine)?;
    let queue = engine.store.read()?;
    for goal in queue.claimable(&engine.settings.kernel) {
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
            "from": get(goal.get("from"), "url"),
            "fits": goal.get("fits"),
            "gate": name,
            "since": goal.get("gate_since"),
            "note": match goal.gate_note(&engine.settings.kernel) {
                Some(note) => json!(note),
                None => or_null(of_step("note")),
            },
            "hold": *of_step("hold") == true,
            "quick_decision": goal.needs_quick_decision(),
            "paused_since": goal.paused_since(),
            "needs_review": goal.needs_review(&engine.settings.kernel),
            "branch": or_null(goal.get("branch")),
            "worktree": or_null(goal.get("worktree")),
            "commit": or_null(get(reached, "commit")),
            "errand": goal.has_errand(),
            "next_move": state::next_move(goal, &engine.settings.kernel),
            // Also why the gate is up to a person. A record of another stop says nothing about this one.
            "conditions": goal.conditions().map_or(&Value::Null, |_| goal.get("conditions")),
            "ask_person": goal.asks_person(),
            // What a check of a later step has asked about, if the goal is back here because nobody has looked
            "look": match goal.get("look") {
                Value::Null => Value::Null,
                look => json!({"check": get(look, "check"), "text": get(look, "text")}),
            },
        });
        say(&line.to_string());
    }
    Ok(())
}

/// Print which gates have opened without a person, the newest last: that is what a terminal shows after a long
/// output. With --json, one object per line, for outside
/// programs.
fn show_opened(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let (mut json, mut since) = (false, None);
    let mut words = Options::of(words, OPENED_USAGE);
    while let Some(word) = words.pop() {
        match word {
            "--json" => json = words.flag(word)?,
            "--since" => {
                let time = opened::since(words.value_of(word)?, now());
                since = Some(time.ok_or(Failure::Told(OPENED_USAGE.into()))?);
            }
            _ => return told(OPENED_USAGE),
        }
    }
    let queue = engine.store.read()?;
    let mut openings = queue.openings()?;
    openings.retain(|opening| since.is_none_or(|since| opening.at() >= since));
    if json {
        for opening in &openings {
            say(&opened::json(opening).to_string());
        }
    } else if openings.is_empty() {
        let since = since.map(|since| format!(" since {}", opened::minute(since)));
        say(&format!(
            "No gate has opened without a person{}",
            since.unwrap_or_default()
        ));
    } else {
        say(opened::in_words(&openings).trim_end_matches('\n'));
    }
    Ok(())
}

/// Print how long goals have spent where: a row for each goal, or for each step of one goal. With --tokens, what
/// they have used next to the time of their work. With --json, one object per line, for outside programs.
fn show_times(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let (json, with_tokens) = (words.contains(&"--json"), words.contains(&"--tokens"));
    let options = ["--json", "--tokens"];
    let ids = words.iter().copied().filter(|word| !options.contains(word));
    let ids: Vec<&str> = ids.collect();
    let id = match ids[..] {
        [] => None,
        [id] if !id.is_empty() && !id.starts_with('-') => Some(id),
        _ => return told("usage: times [id] [--tokens] [--json]"),
    };
    let queue = engine.store.read()?;
    let one = match id.map(|id| queue.goal(id).ok_or(id)).transpose() {
        Ok(one) => one,
        Err(id) => return told(format!("no such goal: {id}")),
    };
    let goals = one.map_or(queue.goals(), std::slice::from_ref);
    let usage = with_tokens.then(|| tokens::of_goals(&engine.settings, goals));
    // Looking takes a moment, and the numbers of both kinds should be from the same one.
    let now = now();
    if json {
        for (i, goal) in goals.iter().enumerate() {
            let usage = usage.as_ref().map(|usage| &usage[i]);
            say(&times::json(goal, usage, now).to_string());
        }
        return Ok(());
    }
    let table = match (one, usage) {
        (None, None) => times::of_goals(goals, now),
        (None, Some(usage)) => times::tokens_of_goals(goals, &usage, now),
        (Some(goal), None) => times::of_steps(goal, now),
        (Some(goal), Some(usage)) => times::tokens_of_steps(goal, &usage[0], now),
    };
    say(table.trim_end_matches('\n'));
    Ok(())
}

/// Print how things are in the queue, as one JSON object for programs. If the queue cannot be read, the object says so
/// too, because a program that asks again and again has nothing else to show.
fn show_state(engine: &Engine, words: &[&str]) -> Done {
    const USAGE: &str = "usage: state [--span 3h] [--work] [--all]";
    let mut ask = state::Ask::default();
    let mut all = false;
    let mut words = Options::of(words, USAGE);
    while let Some(word) = words.pop() {
        match word {
            "--work" => ask.texts = true,
            "--all" => all = true,
            "--span" => match state::span(words.value_of(word)?) {
                Some(span) => ask.span = span,
                None => return told("--span has to be a time such as 30m, 3h or 7d"),
            },
            _ => return told(USAGE),
        }
    }
    if !all {
        let (found, problem) = state_of(&engine.settings, &ask);
        say(&found.to_string());
        return problem.map_or(Ok(()), told);
    }
    let own = need_queue(engine).is_ok().then_some(&engine.settings);
    // In one piece, so that whoever reads it from a file finds all queues or the old file.
    let mut lines = Vec::new();
    for (settings, is_own) in own
        .map(|own| (own, true))
        .into_iter()
        .chain(other_queues(engine).iter().map(|other| (other, false)))
    {
        // An object that says why it is empty is an answer too.
        let (found, _) = state_of(settings, &ask);
        if is_own || state::is_alive(&found) {
            lines.push(found.to_string());
        }
    }
    if !lines.is_empty() {
        say(&lines.join("\n"));
    }
    Ok(())
}

/// Everything about a queue, and why that cannot be read, if so
fn state_of(settings: &Settings, ask: &state::Ask) -> (Value, Option<String>) {
    let past = history::since(&settings.home, 0).unwrap_or_else(|why| {
        complain(&format!("pefleet: {why}. The past is missing"));
        Past::default()
    });
    // After the history, so that a goal that moves meanwhile shows where it is, and not where it was.
    let queue = match settings.queue.is_file() {
        true => settings.store().read(),
        false => Err(no_queue(settings)),
    };
    let daemon = daemon::running(&settings.home);
    let sessions = &mut state::Sessions::default();
    let found = state::object(
        settings,
        queue.as_ref(),
        &past,
        daemon,
        sessions,
        now(),
        ask,
    );
    (found, queue.err())
}

/// The queues of this user that a daemon has noted, without the one of this place
fn other_queues(engine: &Engine) -> Vec<Settings> {
    let (others, refused) = queues::others(&engine.settings, daemon::kept);
    for why in refused {
        complain(&format!("pefleet: {why}"));
    }
    others
}

/// Print what goals under way waited for in a period, and what may be worth a change. Or the numbers of two periods side
/// by side.
fn show_insights(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let (mut json, mut since, mut until) = (false, "24h", None);
    let (mut compare_since, mut compare_until) = (None, None);
    let mut words = Options::of(words, INSIGHTS_USAGE);
    while let Some(word) = words.pop() {
        match word {
            "--json" => json = words.flag(word)?,
            "--since" => since = words.value_of(word)?,
            "--until" => until = Some(words.value_of(word)?),
            "--compare-since" => compare_since = Some(words.value_of(word)?),
            "--compare-until" => compare_until = Some(words.value_of(word)?),
            _ => return told(INSIGHTS_USAGE),
        }
    }
    if compare_since.is_none() && compare_until.is_some() {
        return told(INSIGHTS_USAGE);
    }
    // The queue first: what moves after that is in the history, with its time.
    let now = now();
    let queue = engine.store.read()?;
    let Some(period) = insights::period(since, until, now) else {
        return told(INSIGHTS_USAGE);
    };
    if period.from >= period.to {
        return told("the time of --since has to be before that of --until, and not in the future");
    }
    let earlier = match compare_since {
        Some(begin) => Some(earlier_period(
            begin,
            compare_until.unwrap_or(since),
            period,
            now,
        )?),
        None => None,
    };
    let settings = &engine.settings;
    let past = history::since(&settings.home, 0)?;
    // After the queue too, for the same reason
    let cards = card_record(engine, now);
    let cards = cards.inspect_err(|why| complain(&format!("pefleet: {why}")));
    let cards = cards.ok();
    let look = |period| find(&past, &queue, cards.as_ref(), &settings.kernel, period, now);
    let path = history::path(&settings.home);
    let text = match earlier {
        Some(earlier) => {
            let found = compare(look(earlier), look(period));
            match json {
                true => json!(found).to_string(),
                false => insights::compared_in_words(&found, [earlier, period], &path),
            }
        }
        None => {
            let found = look(period);
            match json {
                true => json!(found).to_string(),
                false => insights::in_words(&found, period, &path),
            }
        }
    };
    say(text.trim_end_matches('\n'));
    Ok(())
}

/// The cards about this queue, for looking back
fn card_record(engine: &Engine, now: pefleet_kernel::Time) -> Result<Record, String> {
    let settings = &engine.settings;
    let home = queues::home_of(settings);
    let home = home.map_err(|error| format!("cannot find {}: {error}", settings.home.display()))?;
    cards::Cards::of(settings.given.as_ref())?.record(&home, now)
}

/// The period to compare `later` with. The two may touch, but not overlap, or the same time would be on both sides.
fn earlier_period(
    since: &str,
    until: &str,
    later: Period,
    now: pefleet_kernel::Time,
) -> Result<Period, Failure> {
    let Some(period) = insights::period(since, Some(until), now) else {
        return told(INSIGHTS_USAGE);
    };
    if period.from >= period.to {
        return told(
            "the time of --compare-since has to be before that of --compare-until, which is the time of --since if it is missing",
        );
    }
    if period.to > later.from {
        return told("the period of --compare-since has to end before that of --since begins");
    }
    Ok(period)
}

fn wait_for_news(engine: &Engine, words: &[&str]) -> Done {
    let (mut json, mut limit, mut cards) = (false, None, Vec::new());
    let mut follow = false;
    let mut words = Options::of(words, WAIT_USAGE);

    while let Some(word) = words.pop() {
        match word {
            "--json" => json = true,
            "--follow" => follow = true,
            "--card" => cards.push(words.value_of(word)?),
            "--timeout-min" => {
                let Ok(minutes) = words.value_of(word)?.parse::<u32>() else {
                    return told("--timeout-min has to be a whole number of minutes");
                };
                limit = Some(Duration::from_secs(u64::from(minutes) * 60));
            }
            _ => return told(WAIT_USAGE),
        }
    }
    if !cards.is_empty() {
        return match json || follow {
            true => told(WAIT_USAGE),
            false => wait::wait_for_cards(engine, limit, &cards),
        };
    }
    need_queue(engine)?;
    if follow {
        if !json {
            return told(WAIT_USAGE);
        }
        engine.need_own_home().map_err(failure)?;
    }
    let mode = if follow {
        wait::Mode::Follow
    } else if json {
        wait::Mode::Json
    } else {
        wait::Mode::Text
    };
    wait::wait(engine, limit, mode)
}

// --- Deciding ---------------------------------------------------------------------

/// The record of a decision made with a command
fn by_cli() -> Origin {
    Origin {
        source: "human".into(),
        via: "cli".into(),
    }
}

/// The option for what the worker gets with its next step. Without an option, nobody could tell such a text from the ID of
/// a second goal.
const TELL: &str = "--tell";

/// The way around a gate that needs a finished review. The approval says that it was used.
const WITHOUT_REVIEW: &str = "--without-review";

/// What comes with an approval
struct Told<'a> {
    here: Option<&'a str>,
    from_file: Option<&'a str>,
    whole: bool,
    without_review: bool,
}

/// The text for the next step of a goal whose gate is approved, and the file to read one from, as far as they are given.
/// `words` are all of the command, from the ID on.
fn more_to_tell<'a>(settings: &Settings, words: &[&'a str]) -> Result<Told<'a>, Failure> {
    let (_, options) = until_option(&words[1..]);
    let mut options = Options::of(options, APPROVE_USAGE);
    let mut whole = false;
    let (mut told_here, mut from_file, mut without_review) = (None, None, false);
    while let Some(option) = options.pop() {
        match option {
            TELL => {
                let text = options.value_of(option)?;
                // As from `"$REMARK"`: there was something to say, and it is missing.
                if text.trim().is_empty() {
                    return told("the text is empty, so nothing was approved");
                }
                told_here = Some(text);
                let (before, rest) = words.split_at(words.len() - options.left() - 1);
                let (text, rest) = until_option(rest);
                let before = [&["approve"], before].concat();
                need_one_text(settings, &before, text, rest, "text")?;
            }
            PROMPT_FILE => from_file = Some(options.value_of(option)?),
            "--whole-issue" => whole = options.flag(option)?,
            WITHOUT_REVIEW => without_review = options.flag(option)?,
            _ => return options.unknown(option),
        }
    }
    Ok(Told {
        whole,
        here: told_here,
        from_file,
        without_review,
    })
}

fn approve(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let (more, options) = until_option(words.get(1..).unwrap_or_default());
    // With words that belong to no option, the answer repeats all of them.
    let alone = match more.iter().all(|word| word.is_empty()) {
        true => &words[..words.len() - options.len()],
        false => words,
    };
    let id = only_id(engine, "approve", alone, APPROVE_USAGE)?;
    let told = more_to_tell(&engine.settings, words)?;
    let queue = engine.store.read()?;
    let goal = queue.goal(&id);
    let at_commit = || match goal {
        Some(goal) if matches!(goal.status(), Status::Gate { .. }) => {
            facts::hear_branch_tip(&engine.settings, goal)
        }
        _ => Ok(String::new()),
    };
    let mut commit = at_commit()?;
    // Somebody may type the text for minutes. The approval is for the stop and the commit from before that.
    let text = text_from(&engine.settings, told.here, told.from_file, "text")?.unwrap_or_default();
    if goal.is_some_and(|goal| goal.needs_review(&engine.settings.kernel)) {
        // Here, a commit that came meanwhile has to be reviewed too.
        commit = at_commit()?;
    }
    let reviews = goal.and_then(|goal| reviews::needed(&engine.settings, goal));
    let left = comments_left(engine, &id);
    change(
        engine,
        &Event::Approve {
            seen: queue.stamp(&id),
            goal: id.clone(),
            by: by_cli(),
            text,
            stop: None,
            commit,
            reviews,
            whole_issue: if told.whole {
                if card::worker(engine).is_some() {
                    return Err(Failure::Told(
                        "only the owner can confirm the whole issue".into(),
                    ));
                }
                Some(
                    queue
                        .issue_group(&id)
                        .ok_or_else(|| String::from("--whole-issue needs --from"))?,
                )
            } else {
                None
            },
            without_review: told.without_review,
        },
    )?;
    say_left(left);
    Ok(())
}

/// What a person has written in a review that waits at this gate. A decision by command does not have it.
fn comments_left(engine: &Engine, id: &str) -> Option<String> {
    let queue = engine.store.read().ok()?;
    let goal = queue.goal(id)?;
    let mut all = reviews::of_goal(&engine.settings, id);
    all.retain(|review| facts::is_stopped_at(goal, review.record.at()));
    let wait = reviews::with_comments(&all);
    let files = wait.iter().map(|it| it.said().display().to_string());
    let files = files.collect::<Vec<_>>().join(" and ");
    let how_much = || reviews::how_much(&wait);
    (!wait.is_empty()).then(|| format!("nobody gets the {}: {files}", how_much()))
}

fn say_left(left: Option<String>) {
    if let Some(left) = left {
        complain(&format!("pefleet: {left}"));
    }
}

/// The working tree is left alone. The worker addresses the feedback on top of its earlier results.
fn reject(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let (id, (written, options)) = match words {
        [id, rest @ ..] if !id.is_empty() && !id.starts_with('-') => (id, text_and_options(rest)),
        _ => return told(REJECT_USAGE),
    };
    if written == Some("") {
        return told(REJECT_USAGE);
    }
    let settings = &engine.settings;
    let (text, rest) = until_option(&words[1..]);
    need_one_text(settings, &["reject", id], text, rest, "feedback")?;
    let (mut to, mut from_file) = (None, None);
    let mut options = Options::of(options, REJECT_USAGE);
    while let Some(option) = options.pop() {
        match option {
            "--to" => to = Some(options.value_of(option)?),
            PROMPT_FILE => from_file = Some(options.value_of(option)?),
            _ => return options.unknown(option),
        }
    }
    // This command has read the standard input in this way before there was an option for it.
    let (written, from_file) = match (written, from_file) {
        (Some("-"), None) => (None, Some("-")),
        both => both,
    };
    let Some(feedback) = text_from(settings, written, from_file, "feedback")? else {
        return told(REJECT_USAGE);
    };
    let left = comments_left(engine, id);
    change_and_warn(
        engine,
        id,
        &Event::Reject {
            goal: id.to_string(),
            text: feedback,
            to: to.filter(|to| !to.is_empty()).map(String::from),
            by: by_cli(),
            stop: None,
            commit: tip_if_known(engine, id),
        },
    )?;
    say_left(left);
    Ok(())
}

/// Where the branch of a goal is, or nothing. These commands also have to work if git or the goal is broken.
fn tip_if_known(engine: &Engine, id: &str) -> String {
    let queue = engine.store.read().ok();
    let goal = queue.as_ref().and_then(|queue| queue.goal(id));
    goal.map_or(String::new(), |goal| {
        facts::branch_tip(&engine.settings, goal)
    })
}

fn mark(
    engine: &Engine,
    command: &str,
    words: &[&str],
    usage: &str,
    event: impl Fn(String) -> Event,
) -> Done {
    need_queue(engine)?;
    let id = only_id(engine, command, words, usage)?;
    change_and_warn(engine, &id, &event(id.clone()))
}

/// Put a goal first, or no longer. Nothing but this command leads to the event: it is up to a person.
fn urgent(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let (id, on) = match words {
        [id] => (id, true),
        [id, "--off"] | ["--off", id] => (id, false),
        _ => return told(URGENT_USAGE),
    };
    if id.is_empty() || id.starts_with('-') {
        return told(URGENT_USAGE);
    }
    let goal = id.to_string();
    change(engine, &Event::Urgent { goal, on })
}

/// Pause goals at their gates, or end that. Nothing but this command and `inbox` leads to the event: it is up to a person.
fn pause(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let on = !words.contains(&"--off");
    let ids: Vec<&str> = words
        .iter()
        .copied()
        .filter(|word| *word != "--off")
        .collect();
    if ids.is_empty() || ids.iter().any(|id| id.is_empty() || id.starts_with('-')) {
        return told(PAUSE_USAGE);
    }
    // One goal that is gone or not at a gate does not keep the others from resting.
    let mut failed = false;
    for id in ids {
        let event = Event::Pause {
            goal: id.into(),
            on,
            stop: None,
        };
        match change_and_warn(engine, id, &event) {
            Ok(()) => {}
            Err(Failure::Told(why) | Failure::Lines(why)) => {
                complain(&why);
                failed = true;
            }
            Err(failure) => return Err(failure),
        }
    }
    if failed {
        Err(Failure::Exit(1))
    } else {
        Ok(())
    }
}

/// From now on, no gate of these goals opens by itself.
fn ask_person(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let ids: Vec<String> = match words {
        ["--all"] => {
            let queue = engine.store.read()?;
            queue.goals().iter().map(|goal| goal.id().into()).collect()
        }
        [] => return told(ASK_PERSON_USAGE),
        ids if ids.iter().any(|id| id.is_empty() || id.starts_with('-')) => {
            return told(ASK_PERSON_USAGE);
        }
        ids => ids.iter().map(|id| id.to_string()).collect(),
    };
    // Whoever wants to stop all of it needs the rest to be stopped, even if one goal is gone.
    let mut failed = false;
    for goal in ids {
        match change(engine, &Event::AskPerson { goal }) {
            Ok(()) => {}
            Err(Failure::Told(why) | Failure::Lines(why)) => {
                complain(&why);
                failed = true;
            }
            Err(failure) => return Err(failure),
        }
    }
    if failed {
        Err(Failure::Exit(1))
    } else {
        Ok(())
    }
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
        Ok(Presence::Gone | Presence::NoAnswer) | Err(_) => None,
    }
}

/// Delete the files of a goal that is not in the queue any more. False if there is nothing to delete.
fn remove_left_behind(engine: &Engine, id: &str) -> Result<bool, Failure> {
    // Nobody can add a goal with this ID meanwhile.
    let lock = engine.lock()?;
    let gone = lock.read()?.goal(id).is_none();
    if !gone || files::left_behind(&engine.settings, id).is_none() {
        return Ok(false);
    }
    files::remove_goal_state(&engine.settings, id);
    files::remove_reports(&engine.settings, id);
    files::remove_reviews(&engine.settings, id);
    drop(lock);
    if let Some(notes) = files::left_behind(&engine.settings, id) {
        return told(format!("cannot delete {}", notes.display()));
    }
    say(&format!(
        "Deleted the notes of {id}, which had left the queue"
    ));
    Ok(true)
}

const KEEP: &str = "--keep";
const RM_USAGE: &str = "usage: rm <id> [--keep]";

/// Take a goal out of the queue, and end what pefleet has begun for it. The queue comes first: from then on, no round
/// and no other command does anything with the goal, so its worker cannot get another request while its place goes away.
fn remove(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let keep = words.contains(&KEEP);
    let words: Vec<&str> = words.iter().copied().filter(|word| *word != KEEP).collect();
    let id = only_id(engine, "rm", &words, RM_USAGE)?;
    if remove_left_behind(engine, &id)? {
        return Ok(());
    }
    recover_check(engine, &id);
    let queue = engine.store.read()?;
    let goal = queue.goal(&id);
    let note = goal.and_then(|goal| adopted_note(&engine.settings, goal));
    // From before the queue changes: whoever cleans up at this moment would leave everything as soon as the goal is gone.
    let held = match goal.filter(|goal| !keep && tidy::leaves_something(goal)) {
        Some(_) => match engine.hold_removal(&id) {
            Ok(None) => {
                let keep = engine.settings.command(&format!("rm {id} {KEEP}"));
                return told(format!(
                    "another pefleet is cleaning up after {id} at this moment, so nothing was done. Try again when it has ended. To take the goal out of the queue without waiting, and leave the rest as it is: {keep}"
                ));
            }
            held => held,
        },
        None => Ok(None),
    };
    let event = Event::Remove {
        seen: goal.map(Goal::stamp),
        goal: id.clone(),
    };
    let stopped = || engine.settings.stopped();
    let interrupted = || Failure::Exit(stop::exit_code());
    // The lock can take a while. Whoever has interrupted this meanwhile wants that nothing changes.
    let settled = engine.settle(&event, &mut |_| match stopped() {
        true => Err(interrupted()),
        false => Ok(()),
    });
    let settled = match settled {
        Err(_) if stopped() => return Err(interrupted()),
        settled => settled.map_err(failure)?,
    };
    // If two goals had this ID, both are gone.
    let mut gone = settled.before.goals().to_vec();
    gone.retain(|goal| goal.id() == id);
    // This comes first. What follows can take long, and by then the directory can be that of a new goal.
    finish(engine, engine.follow(settled))?;
    for goal in &gone {
        match keep {
            true => tidy::left_alone(goal).iter().for_each(|line| say(line)),
            false => engine.leave(goal, &held),
        }
    }
    if let Some(note) = note {
        say(&note);
    }
    // The worker of a new goal with this ID reports there too. If nobody can tell, they stay, which does no harm.
    if let Ok(lock) = engine.lock()
        && lock.read().is_ok_and(|queue| queue.goal(&id).is_none())
    {
        files::remove_reports(&engine.settings, &id);
        files::remove_reviews(&engine.settings, &id);
    }
    match stopped() {
        true => Err(interrupted()),
        false => Ok(()),
    }
}

/// The text for a goal that is resumed, or an empty one
fn more_to_say(settings: &Settings, id: &str, words: &[&str]) -> Result<String, Failure> {
    let (written, options) = text_and_options(words);
    // The only option is the one for a file. Without it, all words are meant for the worker.
    let has_options = written.is_none() || options.contains(&PROMPT_FILE);
    if !has_options {
        need_one_text(settings, &["continue", id], words, &[], "text")?;
    }
    let mut options = Options::of(if has_options { options } else { &[] }, CONTINUE_USAGE);
    let mut from_file = None;
    while let Some(option) = options.pop() {
        match option {
            PROMPT_FILE => from_file = Some(options.value_of(option)?),
            _ => return options.unknown(option),
        }
    }
    Ok(text_from(settings, written, from_file, "text")?.unwrap_or_default())
}

/// Resume a parked goal at the step where it stopped, with a new token.
fn resume(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let id = first(words, CONTINUE_USAGE)?;
    if id.starts_with('-') {
        return told(CONTINUE_USAGE);
    }
    let text = more_to_say(&engine.settings, &id, &words[1..])?;
    recover_check(engine, &id);
    let queue = engine.store.read()?;
    let parked = |goal: &&Goal| matches!(goal.status(), Status::Park { .. });
    // One that waits for the end of a usage limit has its worker too.
    let resumable = |goal: &&Goal| parked(goal) || goal.waits_for_reset().is_some();
    let goal = queue.goal(&id).filter(resumable);
    let stays = match goal.is_some_and(|goal| parked(&goal)) {
        true => "The goal stays parked",
        false => "The goal goes on waiting for the end of the usage limit",
    };
    if let Some(why) = goal.and_then(|goal| facts::without_terminal(&engine.settings, goal)) {
        return told(format!(
            "{id}: {why}. {stays}. Repair its backend in queue.json first. If it had a worker, name the terminal of that one"
        ));
    }
    // If it is there, the goal must not get a second one.
    let no_answer = || {
        told(format!(
            "{id}: {}, so nobody knows whether its worker is still there. {stays}. Try again when the terminal answers",
            facts::NO_ANSWER
        ))
    };
    // If it can be resumed only by now, nobody has looked for its worker. A request to one that is gone does no harm, and a
    // second worker would.
    let mut alive = goal.is_none();
    if let Some(goal) = goal {
        match facts::presence(&engine.settings, goal) {
            Presence::Alive { .. } => match facts::intruder(&engine.settings, goal) {
                Ok(None) => alive = true,
                Ok(Some(why)) => {
                    let why = facts::then_continue(&engine.settings, goal, &why);
                    let stays = stays.replacen('T', "t", 1);
                    return told(format!("{id}: {stays}, because {why}"));
                }
                Err(NoAnswer) => return no_answer(),
            },
            Presence::Gone => {}
            Presence::NoAnswer => return no_answer(),
        }
    }
    let asked = engine.ask(Some(&id), &|known| Event::Continue {
        goal: id.clone(),
        text: text.clone(),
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
    let id = only_id(engine, "accept", words, "usage: accept <id>")?;
    recover_check(engine, &id);
    let left = comments_left(engine, &id);
    let seen = engine.store.read()?.stamp(&id);
    let asked = engine.ask(Some(&id), &|known| Event::Accept {
        goal: id.clone(),
        seen: seen.clone(),
        facts: known.facts.clone(),
        checks: known.checks.clone(),
    });
    let done = match asked.map_err(failure)? {
        Some(settled) => finish(engine, engine.follow(settled)).map(drop),
        None => Ok(()),
    };
    if done.is_ok() {
        say_left(left);
    }
    done
}

/// Remove the worktrees of finished goals. Branches stay, and so do the results on them. Cleaning up takes these goals
/// out of the queue later.
fn clean(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let done = |goal: &&Goal| matches!(goal.status(), Status::Done { .. });
    // An ID never has a blank.
    let named = words.iter().flat_map(|word| word.split_whitespace());
    let named: Vec<String> = named.map(String::from).collect();
    if named.iter().any(|id| id.starts_with('-')) {
        return told(CLEAN_USAGE);
    }
    let queue = engine.store.read()?;
    let ids: Vec<String> = if words.is_empty() {
        let goals = queue.goals().iter().filter(done);
        let goals = goals.filter(|goal| !goal.get("worktree").is_null());
        goals.map(|goal| goal.id().into()).collect()
    } else {
        named
    };
    let (mut kept, mut gone) = (false, false);
    for id in ids {
        recover_check(engine, &id);
        let queue = engine.store.read()?;
        let goal = queue.goal(&id);
        if goal
            .filter(done)
            .is_some_and(|goal| goal.text("worktree").is_none() && !goal.tidied())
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
    engine.count_done();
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
    match queue_check::sound(engine) {
        Ok(_) => Ok(()),
        Err(Failure::Lines(lines)) => {
            complain(&lines);
            told("queue.json has problems")
        }
        Err(failure) => Err(failure),
    }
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
    if agent.is_null() || !goal.get("workspace").is_null() {
        return None;
    }
    let presence = facts::presence(settings, goal);
    if presence == Presence::Gone {
        return None;
    }
    let name = agent_name(goal.id());
    let terminal = settings.terminal(facts::backend(settings, goal))?;
    let handover = terminal.handover()?;
    let how = tidy::taken_over(goal);
    let found = match presence {
        Presence::Alive { .. } => handover.find(&name).ok().and_then(|agent| agent.pane),
        _ => None,
    };
    let Some(pane) = found else {
        // It may be there, and then the person has to know this.
        return Some(format!(
            "The agent {name} was {how}, so pefleet does not end it. {} does not say whether it still runs. If it does and nobody needs it, close its pane",
            handover.title()
        ));
    };
    // A person can have moved it. But the agent of another queue can have this name by now, and nobody must end that one.
    if get(agent, "pane") != pane.as_str() {
        return Some(format!(
            "This goal was {how}. An agent called {name} is in the pane {pane} now, where it was not then. It can be the same one or that of another queue, so look at it before you close its pane or rename it"
        ));
    }
    let old = Some(get(agent, "name")).filter(|old| truthy(old)).map(text);
    let what = match old {
        Some(_) => "To give it its old name back",
        None => "To take its name away",
    };
    let (end, undo) = (handover.end(&pane), handover.undo(&name, old.as_deref()));
    Some(format!(
        "The agent {name} was {how}, so it keeps running\n  To end it if nobody needs it: {end}\n  {what}: {undo}"
    ))
}

fn start_daemon(engine: &Engine) -> Done {
    need_sound_queue(engine)?;
    let settings = &engine.settings;
    let given = settings.given.as_ref();
    let given = given.ok_or("cannot tell how this process was started".to_string())?;
    say(
        &match daemon::start(given, &settings.home, &settings.log)? {
            Started::Runs(pid) => format!(
                "Started the daemon (PID {pid}). It writes to {}\nStop it with: {}",
                settings.log.display(),
                settings.command("stop")
            ),
            Started::HasEnded => {
                "The daemon has ended again, because nothing is left to do without a person, or because somebody has stopped it".into()
            }
        },
    );
    Ok(())
}

/// How long `stop` waits for the end
const STOP_LIMIT: Duration = Duration::from_secs(10);

fn stop_daemon(engine: &Engine) -> Done {
    say(&match daemon::stop(&engine.settings.home, STOP_LIMIT)? {
        Stopped::NoneRuns => "No daemon is running".into(),
        Stopped::Ended(pid) => {
            format!("Stopped the daemon (PID {pid}). Workers and the queue are left as they are")
        }
        Stopped::CutOff(pid) => format!(
            "The daemon (PID {pid}) has ended in the middle of something. The next one deals with what it left, but a goal can end up parked"
        ),
        Stopped::StillEnding(pid) => format!(
            "Told the daemon (PID {pid}) to stop. It is still finishing something, such as a prompt that it is sending. If it never ends, another stop ends it at once"
        ),
    });
    Ok(())
}

fn monitoring(engine: &Engine, words: &[&str]) -> Done {
    use crate::monitor;
    use pefleet_kernel::monitor::{Listener, State};

    let home = &engine.settings.home;
    need_queue(engine)?;
    let state = match words {
        ["on" | "off"] => {
            engine.need_own_home().map_err(failure)?;
            monitor::set(engine, words[0] == "on")?
        }
        ["status"] => monitor::read(home)?,
        ["watch"] => {
            engine.need_own_home().map_err(failure)?;
            return wait::wait(engine, None, wait::Mode::Watch);
        }
        ["pending", id] => {
            engine.need_own_home().map_err(failure)?;
            if monitor::read(home)? == State::Off {
                return told("Monitoring is off");
            }
            let (_, delivery) = monitor::delivery::load(home)?;
            let Some(offer) = delivery.pending.filter(|offer| offer.id == *id) else {
                return told("No matching pending batch. Check monitor status");
            };
            say(&serde_json::json!({"batch": offer.id, "events": offer.events}).to_string());
            return Ok(());
        }
        ["ack", id] => {
            engine.need_own_home().map_err(failure)?;
            say(monitor::delivery::ack(engine, id)?);
            return Ok(());
        }
        _ => return told("usage: monitor on|off|status|watch|pending ID|ack ID"),
    };
    let phase = match state {
        State::Off => "off".to_string(),
        State::Ready => "on, ready".to_string(),
        State::Missing { since } => format!("on, missing since {}", local_time(since)),
        State::Alerted { since } => format!("on, alerted for the gap since {}", local_time(since)),
    };
    say(&format!("Monitoring (last recorded): {phase}"));
    let listener = match monitor::listener(home) {
        Ok(Listener::Present) => {
            if crate::flock::exclusive(&home.join(monitor::WAITING)).map_err(|e| e.to_string())? {
                "present (follow)"
            } else {
                "present (ordinary, collection unknown)"
            }
            .to_string()
        }
        Ok(Listener::Absent) => "absent".to_string(),
        Ok(_) => "unknown".to_string(),
        Err(why) => format!("unknown ({why})"),
    };
    say(&format!("Queue listener now: {listener}"));
    if daemon::running(home).is_some() {
        say("Daemon: running");
    } else {
        say(&format!(
            "Daemon: stopped. Checks need a running daemon. Start it with: {}",
            engine.settings.command("start")
        ));
    }
    let (_, delivery) = monitor::delivery::load(home)?;
    if let Some(at) = delivery.scan {
        let fresh = pefleet_kernel::monitor::fresh(&engine.store.read()?, at, crate::engine::now());
        say(&format!(
            "Last follow scan: {} ({})",
            local_time(at),
            if fresh { "recent" } else { "stale" }
        ));
    }
    if let Some(receipt) = delivery.collected {
        say(&format!(
            "Last collected: {} at {}",
            receipt.id,
            local_time(receipt.at)
        ));
    } else {
        say("Last collected: none confirmed");
    }
    if let Some(offer) = delivery.pending {
        say(&format!(
            "Pending: {} events since {}. Collect in the owning host. If disconnected replay with {}",
            offer.events.len(),
            local_time(offer.at),
            engine
                .settings
                .command("wait --follow --json --timeout-min 0")
        ));
    } else {
        say(
            "Pending: no offered batch. Unread events may remain. Presence does not prove collection.",
        );
    }
    Ok(())
}
