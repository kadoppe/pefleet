//! `ask`: ask the worker of a goal at a gate something about its work, and read what it has answered there. The goal stays
//! at its gate, and nothing is changed by it. A round sends the question, because the worker can take a while.

use pefleet_kernel::json::int;
use pefleet_kernel::talks::Said;
use pefleet_kernel::text::fmt_secs;
use pefleet_kernel::{Event, Goal, Origin, Status};

use crate::card::{out_of_reach, worker};
use crate::cards::{Cards, Place};
use crate::daemon;
use crate::engine::{Engine, now, say};
use crate::options::{
    Done, Options, PROMPT_FILE, change, need_one_text, need_queue, text_and_options, text_from,
    told, until_option,
};
use crate::screen::harmless;

const USAGE: &str = "usage: ask <id> <question>|--prompt-file FILE | ask <id>";

/// Whether these arguments only show what was asked and answered. Nothing happens after that.
pub fn only_shows(words: &[&str]) -> bool {
    words.len() == 1
}

pub fn run(engine: &Engine, words: &[&str], by: Origin) -> Done {
    let (id, rest) = match words {
        [id, rest @ ..] if !id.is_empty() && !id.starts_with('-') => (*id, rest),
        _ => return told(USAGE),
    };
    need_queue(engine)?;
    if only_shows(words) {
        return show(engine, id);
    }
    let settings = &engine.settings;
    let (written, options) = text_and_options(rest);
    let (text, others) = until_option(rest);
    need_one_text(settings, &["ask", id], text, others, "question")?;
    let mut from_file = None;
    let mut options = Options::of(options, USAGE);
    while let Some(option) = options.pop() {
        match option {
            PROMPT_FILE => from_file = Some(options.value_of(option)?),
            _ => return options.unknown(option),
        }
    }
    let question = text_from(settings, written, from_file, "question")?.unwrap_or_default();
    let queue = engine.store.read()?;
    let Some(goal) = queue.goal(id) else {
        return told(format!("no such goal: {id}"));
    };
    if let Some(own) = engine.asker().and_then(|me| worker(engine, &me)) {
        // With this, a worker would give work to others.
        return told(format!(
            "this is the session of the worker of {own}, and only whoever looks after the queue asks workers something"
        ));
    }
    let is_free = matches!(goal.status(), Status::Gate { .. }) && !goal.has_errand();
    if let Some(why) = is_free
        .then(|| out_of_reach(engine, goal, "the answer"))
        .flatten()
    {
        return told(format!("{id}: {why}"));
    }
    change(
        engine,
        &Event::AskWorker {
            goal: id.into(),
            seen: Some(goal.stamp()),
            text: question,
            by,
            stop: None,
        },
    )?;
    say(&format!(
        "asked the worker of {id}. The goal stays at its gate. To read the answer: {}",
        settings.command(&format!("ask {id}"))
    ));
    if daemon::running(&settings.home).is_none() {
        say(&format!(
            "no daemon is running, so the worker does not hear of it yet. Start one: {}",
            settings.command("start")
        ));
    }
    Ok(())
}

/// Print what was asked and answered at the gate where the goal is, the latest at the end.
fn show(engine: &Engine, id: &str) -> Done {
    let queue = engine.store.read()?;
    let Some(goal) = queue.goal(id) else {
        return told(format!("no such goal: {id}"));
    };
    if !matches!(goal.status(), Status::Gate { .. }) {
        return told(format!(
            "{id} is not waiting at a gate, and only there its worker can be asked something"
        ));
    }
    let home = Place::of(&engine.settings)?.home.unwrap_or_default();
    let talk = Cards::of(engine.settings.given.as_ref())?.talk(&home, goal)?;
    let mut said: Vec<Said> = talk.map(|talk| talk.said).unwrap_or_default();
    let current = open_question(goal);
    // The worker has written it, but it can still change it.
    if goal.answers_question() {
        let key = &goal.get("errand")["key"];
        said.retain(|said| *key != said.errand);
    }
    if said.is_empty() && current.is_none() {
        say(&format!(
            "nobody has asked the worker of {id} anything at the gate {}",
            goal.step_name()
        ));
        return Ok(());
    }
    let parts = said.iter().map(answered).chain(current);
    let parts: Vec<String> = parts.collect();
    say(&parts.join("\n\n"));
    Ok(())
}

fn answered(said: &Said) -> String {
    let commit = said.commit.as_deref().unwrap_or_default();
    let commit = match commit.get(..7) {
        Some(commit) => format!(", at {commit}"),
        None => String::new(),
    };
    format!(
        "question: {}\nits worker said, {} ago{commit}:\n{}",
        lines(&said.question),
        before(said.answered_at),
        lines(&said.answer)
    )
}

/// The question without an answer, and how far it is
fn open_question(goal: &Goal) -> Option<String> {
    let question = lines(goal.question()?);
    let state = if goal.answers_question() {
        let since = before(int(&goal.get("errand")["at"]));
        match goal.errand_launching() {
            true => "a new worker starts to answer it".into(),
            false => format!("its worker has been at it for {since}"),
        }
    } else if let Some(at) = goal.question_wished() {
        format!(
            "asked {} ago, and sent as soon as the worker and an errand are free",
            before(at)
        )
    } else {
        let (at, why) = goal.question_failure()?;
        format!("no answer, as of {} ago: {why}", before(at))
    };
    Some(format!("question: {question}\n{state}"))
}

fn before(at: i64) -> String {
    fmt_secs((now() - at).max(0))
}

/// As it can be printed, with its line breaks. It comes from an agent or from a file.
fn lines(text: &str) -> String {
    let lines = text.lines().map(|line| harmless(line).collect::<String>());
    lines.collect::<Vec<_>>().join("\n")
}
