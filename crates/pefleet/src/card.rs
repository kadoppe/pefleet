//! `card`: write down what a person has to decide, so that it stays until they have, read what they have answered, and say
//! what came of it. It changes nothing in the queue.

use std::io::Write;

use pefleet_kernel::cards::{Card, Fit, Kind, Stop, Text, from_lines, is_name};
use pefleet_kernel::follow::Turn;
use pefleet_kernel::json::text;
use pefleet_kernel::text::fmt_secs;
use pefleet_kernel::{Goal, Queue};
use serde_json::{Value, json};

use crate::cards::{Cards, Locked, Place, id};
use crate::drivers::Harness;
use crate::engine::{Engine, Failure, complain, now, say};
use crate::facts;
use crate::options::{Done, Options, need_queue, read_text, told};
use crate::screen::harmless;
use crate::stop;

const USAGE: &str = "usage: card --goal ID [--commit SHA] [--from TEXT] FILE | card NAME [--from TEXT] FILE | card --take NAME [--again] | card --take --goal ID [--again] | card --close NAME [--say TEXT] | card --close --goal ID [--say TEXT] | card --language";
/// The most characters of a report. It is for a glance.
const REPORT: usize = 500;

#[derive(Default)]
struct Wish<'a> {
    goal: Option<&'a str>,
    commit: Option<&'a str>,
    from: Option<&'a str>,
    close: bool,
    report: Option<&'a str>,
    take: bool,
    again: bool,
    language: bool,
    /// A name, a file or both
    words: Vec<&'a str>,
}

fn wish<'a>(words: &[&'a str]) -> Result<Wish<'a>, Failure> {
    let mut wish = Wish::default();
    let mut options = Options::of(words, USAGE);
    while let Some(word) = options.pop() {
        match word {
            "--goal" => wish.goal = Some(options.value_of(word)?),
            "--commit" => wish.commit = Some(options.value_of(word)?),
            "--from" => wish.from = Some(options.value_of(word)?),
            "--close" => wish.close = options.flag(word)?,
            "--say" => wish.report = Some(options.value_of(word)?),
            "--take" => wish.take = options.flag(word)?,
            "--again" => wish.again = options.flag(word)?,
            "--language" => wish.language = options.flag(word)?,
            "-" => wish.words.push(word),
            _ if word.starts_with('-') => return options.unknown(word),
            _ => wish.words.push(word),
        }
    }
    Ok(wish)
}

pub fn run(engine: &mut Engine, words: &[&str]) -> Done {
    let wish = wish(words)?;
    if wish.language {
        if words.len() > 1 {
            return told(USAGE);
        }
        say(&language(&engine.settings.card_language()));
        return Ok(());
    }
    let cards = Cards::of(engine.settings.given.as_ref())?;
    let is_old = wish.close != wish.take;
    let is_new = !wish.close && !wish.take;
    let (name, file) = match (wish.goal, &wish.words[..]) {
        (Some(goal), []) if is_old => (goal, None),
        (None, [name]) if is_old => (*name, None),
        (Some(goal), [file]) if is_new && !file.is_empty() => (goal, Some(*file)),
        (None, [name, file]) if is_new && !file.is_empty() => (*name, Some(*file)),
        _ => return told(USAGE),
    };
    if (wish.report.is_some() && !wish.close)
        || (wish.again && !wish.take)
        || (wish.from.is_some() && is_old)
    {
        return told(USAGE);
    }
    if !is_name(name) {
        return told(format!(
            "malformed name: {name}. It begins with a small letter, has only small letters, digits and -, and at most 29 characters"
        ));
    }
    if wish.goal.is_some() {
        need_queue(engine)?;
    }
    if wish.commit.is_some() && (is_old || wish.goal.is_none()) {
        return told("--commit says what you have read of a goal, so it needs --goal and a text");
    }
    let place = Place::of(&engine.settings)?;
    let Some(file) = file else {
        engine.settings.stop.get_or_insert_with(stop::listen);
        return match wish.take {
            true => take(engine, &cards, &place, &wish, name),
            false => close(engine, &cards, &place, &wish, name),
        };
    };
    let written = read_text(&engine.settings, file, "card")?;
    // Not before the text is there: a signal would not end what waits for a person at the standard input. From here on,
    // git is asked, which does not get the signals for pefleet.
    engine.settings.stop.get_or_insert_with(stop::listen);
    let written = match from_lines(&written) {
        Some(read) => read?,
        None => serde_json::from_str::<Value>(&written).map_err(|error| {
            format!("the card is not JSON, and does not begin with a line such as \"title: ...\": {error}")
        })?,
    };
    let text = Text::read(&written, wish.goal.is_some()).map_err(Failure::Lines)?;
    let about = match wish.goal {
        Some(goal) => about_goal(engine, goal, wish.commit)?,
        None => About::default(),
    };
    if let Some(stop) = &about.stop {
        text.may_stand_at(stop)?;
    }
    let engine = &*engine;
    let from = wish.from.map(str::trim).filter(|from| !from.is_empty());
    let me = engine.asker();
    let is_ahead = about.stop.as_ref().is_some_and(|stop| stop.after.is_some());
    let worker = me.as_deref().and_then(|me| worker(engine, me));
    // Nobody else can have looked at work that is not finished. Not every agent has a session that tells who it is.
    let worker = worker.or_else(|| wish.goal.filter(|_| is_ahead).map(String::from));
    let mut card = Card {
        from: from.unwrap_or(&place.called).into(),
        text,
        stop: about.stop,
        commit: about.commit,
        files: about.files,
        worker,
        by: me,
        ..place.card(name, wish.goal.is_some(), now())
    };

    let locked = lock(engine, &cards)?;
    // Read again, so that nobody closes a newer card because of what was true before.
    let queue = queue(engine);
    if place.is_over(&card, queue.as_ref()) {
        return told(format!("{name} has moved on in the meantime"));
    }
    let before = locked.same(&card);
    // After an answer, the same name is for another question.
    let is_first = before
        .as_ref()
        .is_none_or(|before| !before.answers.is_empty());
    if let Some(before) = before {
        // The answer is not for the worker, and it would use it up.
        if is_ahead && before.waiting_answer().is_some() {
            return told(format!(
                "the person has answered the last card of {name}, and that is for whoever looks after the queue. Leave it alone, and go on without a card"
            ));
        }
        need_no_answer(engine, &before)?;
        if !before.answers.is_empty() {
            // What was answered is over, and this is another question, perhaps with the same words.
            locked.close(&before, None, now())?;
        } else if before.stop == card.stop || is_at_stop_of(&before, queue.as_ref()) {
            // With a better text, a question does not look new. At another stop, it is another one.
            card.asked_at = before.asked_at;
        }
    }
    locked.tidy(|card| place.is_over(card, queue.as_ref()), now());
    locked.write(&card)?;
    let all = cards.all();
    let count = all.iter().filter(|card| place.has(card)).count();
    drop(locked);
    if let Some(gate) = card.stop.as_ref().filter(|_| is_ahead) {
        let gate: String = harmless(gate.gate.as_deref().unwrap_or_default()).collect();
        say(&format!(
            "card \"{}\" is ready for the gate {gate}",
            title(&card)
        ));
        return Ok(());
    }
    let goal = queue.as_ref().and_then(|queue| queue.goal(name));
    let goal = goal.filter(|_| card.goal.is_some());
    // An agent would wait for an answer to what nobody sees.
    let whom = match goal.and_then(|goal| goal.waits_elsewhere(&engine.settings.kernel, now())) {
        None => None,
        Some(Turn::Worker) => Some("its worker"),
        Some(_) => Some("others"),
    };
    let mut more = Vec::new();
    if !cards.is_one_open() {
        more.push("No inbox is open, so say it in the chat as well.".to_string());
    }
    if let Some(whom) = whom {
        more.push(format!(
            "The inbox hides it while the goal waits for {whom}. If the person has to decide something now, ask with a card about no goal."
        ));
    }
    let more = more.into_iter().map(|more| format!(" {more}"));
    let more: String = more.collect();
    let are = if count == 1 { "card is" } else { "cards are" };
    let end = if more.is_empty() { "" } else { "." };
    say(&format!(
        "card \"{}\" ({count} {are} open {}){end}{more}",
        title(&card),
        place.in_words(),
    ));
    // The daemon has told about a goal when it stopped.
    if is_first && card.goal.is_none() {
        let from: String = harmless(&card.from).collect();
        engine.notify(&format!("pefleet: a question from {from}"), &title(&card));
    }
    Ok(())
}

/// Is the goal still where this card is about? A worker writes one before its goal gets there, so the stops can differ.
fn is_at_stop_of(card: &Card, queue: Option<&Queue>) -> bool {
    let goal = queue.and_then(|queue| queue.goal(card.goal.as_deref()?));
    goal.is_some() && card.fit(goal, None, None) != Fit::Over
}

/// The command that reads the answer of a card
fn take_command(engine: &Engine, card: &Card) -> String {
    let goal = if card.goal.is_some() { "--goal " } else { "" };
    engine
        .settings
        .command(&format!("card --take {goal}{}", card.name))
}

/// An answer that nobody has read must not go away with its card.
fn need_no_answer(engine: &Engine, card: &Card) -> Done {
    match card.waiting_answer() {
        None => Ok(()),
        Some(_) => told(format!(
            "{} has been answered. Read that first: {}",
            card.name,
            take_command(engine, card)
        )),
    }
}

/// For the agent that writes a card. Nobody can check whether it does so.
fn language(wanted: &str) -> String {
    let wanted: String = harmless(wanted).collect();
    match wanted.trim() {
        "" => {
            "Write cards in the language of the person. PEFLEET_CARD_LANGUAGE can name another one."
                .into()
        }
        wanted => format!("Write cards in {wanted}."),
    }
}

fn close(engine: &Engine, cards: &Cards, place: &Place, wish: &Wish, name: &str) -> Done {
    let report = wish.report.map(str::trim);
    if report.is_some_and(|report| report.is_empty() || report.chars().count() > REPORT) {
        return told(format!(
            "--say is what you have done, in one to three sentences with at most {REPORT} characters"
        ));
    }
    let locked = lock(engine, cards)?;
    let queue = queue(engine);
    let card = place.find(cards, name, wish.goal.is_some())?;
    need_no_answer(engine, &card)?;
    locked.close(&card, report, now())?;
    locked.tidy(|card| place.is_over(card, queue.as_ref()), now());
    say(&format!("closed \"{}\"", title(&card)));
    Ok(())
}

/// Print the last answer. From then on, it is used: the person cannot take it back any more, and no other session gets it
/// by accident.
fn take(engine: &Engine, cards: &Cards, place: &Place, wish: &Wish, name: &str) -> Done {
    let found = place.find(cards, name, wish.goal.is_some())?;
    // git can take long, so this comes before the lock. If it does not answer, nobody has read anything.
    let fit = fit(engine, place, &found)?;
    let me = engine.asker();
    let locked = lock(engine, cards)?;
    let card = locked.same(&found).filter(|card| id(card) == id(&found));
    let Some(mut card) = card else {
        return told(format!("the card {name} has changed just now. Try again"));
    };
    let Some(last) = card.answers.last_mut() else {
        return told(format!("nobody has answered {name} yet"));
    };
    if let Kind::Other(kind) = &last.answer {
        return told(format!(
            "this pefleet does not know the answer \"{}\". A later version has written it, so use that one",
            harmless(kind).collect::<String>()
        ));
    }
    let is_mine = me.is_some() && last.taken_by == me;
    if let Some(at) = last.taken_at.filter(|_| !is_mine && !wish.again) {
        let who = match last.taken_by {
            Some(_) => "another session",
            None => "somebody without a session",
        };
        return told(format!(
            "the answer to {name} was taken {} ago by {who}. If that one is gone, find out what it has done, and then use --again",
            fmt_secs((now() - at).max(0))
        ));
    }
    let answer = last.clone();
    let is_new = last.taken_at.is_none();
    (last.taken_at, last.taken_by) = (Some(now()), me.clone());
    let text = &card.text;
    let shown = json!({
        "name": card.name, "goal": card.goal, "answer": answer.answer, "option": answer.option,
        "text": answer.text, "own": me.is_some() && card.by == me, "worker": card.worker,
        "at": answer.at, "taken_at": answer.taken_at, "via": answer.via, "fit": fit,
        "card": {"title": text.title, "about": text.about, "decide": text.decide,
            "recommend": text.recommend, "unsure": text.unsure, "options": text.options},
    });
    // In this order: if this ends in between, the answer is printed again, and not lost.
    let mut out = std::io::stdout();
    writeln!(out, "{shown:#}")
        .and_then(|()| out.flush())
        .map_err(|error| format!("cannot print the answer, so it still waits: {error}"))?;
    if is_new || !is_mine {
        locked.write(&card).map_err(|error| {
            format!(
                "{error}. So the answer above still counts as unread, and somebody else can get it or the person can take it back. Do not act on it, and try again"
            )
        })?;
    }
    if let Some(Fit::Changed | Fit::Over) = fit {
        complain(
            "The goal or its work is not as it was when the card was written, so the answer is about something else. Ask again before you act",
        );
    }
    Ok(())
}

/// Is the card still about its goal? `None` if nobody can tell from here.
fn fit(engine: &Engine, place: &Place, card: &Card) -> Result<Option<Fit>, Failure> {
    if card.goal.is_none() {
        return Ok(Some(Fit::Now));
    }
    let Some(queue) = queue(engine).filter(|_| place.has(card)) else {
        return Ok(None);
    };
    let goal = queue.goal(&card.name);
    if card.fit(goal, None, None) == Fit::Over {
        return Ok(Some(Fit::Over));
    }
    let Some(goal) = goal else {
        return Ok(None);
    };
    let tip = facts::hear_branch_tip(&engine.settings, goal)?;
    let files = facts::artifacts(&engine.settings, goal);
    Ok(Some(card.fit(Some(goal), Some(&tip), Some(&files))))
}

/// The goal whose worker has this session. What a worker asks is no question of whoever looks after the queue.
fn worker(engine: &Engine, me: &str) -> Option<String> {
    let queue = queue(engine)?;
    let harness = engine.settings.harness();
    let is_me = |goal: &&Goal| {
        let session = facts::session(&harness, goal);
        let session = session.and_then(|session| harness.asker_of(&session));
        session.as_deref() == Some(me)
    };
    let goal = queue.goals().iter().find(is_me)?;
    Some(goal.id().into())
}

/// Whoever was told to end writes nothing any more.
fn lock<'a>(engine: &Engine, cards: &'a Cards) -> Result<Locked<'a>, Failure> {
    let stopped = || engine.settings.stopped();
    let locked = cards.lock(stopped);
    match stopped() {
        true => Err(Failure::Exit(stop::exit_code())),
        false => Ok(locked?),
    }
}

/// As it can be printed. The file may be from somebody else.
fn title(card: &Card) -> String {
    harmless(card.text.title.trim()).collect()
}

/// `None` if there is none here, or if it cannot be read. Then its cards count as open.
fn queue(engine: &Engine) -> Option<Queue> {
    engine.store.read().ok()
}

/// What pefleet adds to a card about a goal
#[derive(Default)]
struct About {
    stop: Option<Stop>,
    commit: Option<String>,
    files: Option<String>,
}

fn about_goal(engine: &Engine, id: &str, read: Option<&str>) -> Result<About, Failure> {
    let queue = engine.store.read()?;
    let Some(goal) = queue.goal(id) else {
        return told(format!("no such goal: {id}"));
    };
    let Some(stop) = Stop::of(goal).or_else(|| Stop::ahead(goal)) else {
        return told(format!(
            "{id} is {}, so there is nothing to decide about it now. A card is about a goal that is at a gate or parked, or whose worker is at the step before a gate. For a question of your own: pefleet card NAME FILE",
            text(goal.get("status"))
        ));
    };
    let some = |text: String| Some(text).filter(|text| !text.is_empty());
    Ok(About {
        stop: Some(stop),
        commit: commit(engine, goal, read)?,
        files: some(facts::artifacts(&engine.settings, goal)),
    })
}

/// The commit of the branch, if it is the one that the author has read. Otherwise the card would stand for work that
/// nobody has looked at.
fn commit(engine: &Engine, goal: &Goal, read: Option<&str>) -> Result<Option<String>, Failure> {
    let id = goal.id();
    let tip = facts::hear_branch_tip(&engine.settings, goal)?;
    let branch = goal.text("branch").unwrap_or_default();
    match read {
        None if tip.is_empty() => Ok(None),
        None => told(format!(
            "{id} has the branch {branch}. Say with --commit which commit of it you have read"
        )),
        Some(_) if tip.is_empty() => told(format!("{id} has no branch, so leave out --commit")),
        Some(read) if is_short_for(read, &tip) => Ok(Some(tip)),
        Some(read) => told(format!(
            "you have read {read}, but the branch {branch} is at {tip} by now. Read what has changed since, and then write the card for that"
        )),
    }
}

/// As short as git shows a commit, or longer
fn is_short_for(short: &str, commit: &str) -> bool {
    short.len() >= 7 && commit.starts_with(&short.to_ascii_lowercase())
}
