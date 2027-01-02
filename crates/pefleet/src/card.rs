//! `card`: write down what a person has to decide, so that it stays until they have, read what they have answered, and say
//! what came of it. It changes nothing in the queue, unless somebody asks for the card that a goal at a gate does not have:
//! then its worker writes one. With `--answer`, a worker says what it was asked about its work, which is no card.

pub(crate) mod clarification;
mod reconcile;
use std::io::{IsTerminal, Write};

use pefleet_kernel::cards::login::{KEY, Page};
use pefleet_kernel::cards::{
    ANSWER, Card, Fit, Kind, Nothing, Stop, Text, from_lines, is_name, is_program,
};
use pefleet_kernel::follow::Turn;
use pefleet_kernel::json::text;
use pefleet_kernel::talks::Said;
use pefleet_kernel::text::fmt_secs;
use pefleet_kernel::{Event, Goal, Queue, Status};
use serde_json::{Value, json};

use crate::card_check::{self, Checked};
use crate::cards::{Cards, Locked, Place, id, reads_itself};
use crate::drivers::{self, Presence};
use crate::engine::{Engine, Failure, complain, now, say};
use crate::facts::{self, FoundCard};
use crate::options::{Done, Options, change, need_queue, read_text, told};
use crate::screen::harmless;
use crate::{daemon, stop};

const USAGE: &str = "usage: card --goal ID [--park TOKEN [--login-page URL]] [--commit SHA] [--from TEXT] [--as-is] FILE | card --goal ID --no-pr TOKEN --commit SHA FILE | card --goal ID --nothing-open | card NAME [--from TEXT] [--as-is] FILE | card NAME --to PROGRAM [--with GOAL] [--from TEXT] FILE | card --take NAME [--again] | card --take NAME --to PROGRAM | card --state NAME | card --take --goal ID [--again] | card --close NAME [--say TEXT] | card --close --goal ID [--from-answer REF] [--say TEXT] | card --keep --goal ID --from-answer REF [--say TEXT] [--until VALUE] | card --ask ID | card --ask --all | card --goal ID --answer FILE | card --language";
/// The most characters of a report. It is for a glance.
const REPORT: usize = 500;

#[derive(Default)]
struct Wish<'a> {
    used: Option<&'a str>,
    revision: Option<&'a str>,
    goal: Option<&'a str>,
    park: Option<&'a str>,
    login_page: Option<&'a str>,
    no_pr: Option<&'a str>,
    commit: Option<&'a str>,
    from: Option<&'a str>,
    keep: bool,
    reference: Option<&'a str>,
    close: bool,
    report: Option<&'a str>,
    take: bool,
    again: bool,
    /// Without the checker
    as_is: bool,
    state: bool,
    /// The program that reads the answer
    to: Option<&'a str>,
    /// The goal with which a question ends
    with: Option<&'a str>,
    until: Option<&'a str>,
    language: bool,
    /// Have the worker write it
    ask: bool,
    all: bool,
    /// The worker of the goal asks nothing
    nothing_open: bool,
    /// The file with what the worker answers to a question
    answer: Option<&'a str>,
    /// A name, a file or both
    words: Vec<&'a str>,
}

fn wish<'a>(words: &[&'a str]) -> Result<Wish<'a>, Failure> {
    let mut wish = Wish::default();
    let mut options = Options::of(words, USAGE);
    while let Some(word) = options.pop() {
        match word {
            "--guidance-used" => wish.used = Some(options.value_of(word)?),
            "--revision" => wish.revision = Some(options.value_of(word)?),
            "--until" => wish.until = Some(options.value_of(word)?),
            "--goal" => wish.goal = Some(options.value_of(word)?),
            "--login-page" => {
                if wish.login_page.replace(options.value_of(word)?).is_some() {
                    return told("give --login-page only once");
                }
            }
            "--park" => wish.park = Some(options.value_of(word)?),
            "--no-pr" => wish.no_pr = Some(options.value_of(word)?),
            "--commit" => wish.commit = Some(options.value_of(word)?),
            "--from" => wish.from = Some(options.value_of(word)?),
            "--keep" => wish.keep = options.flag(word)?,
            "--from-answer" => wish.reference = Some(options.value_of(word)?),
            "--close" => wish.close = options.flag(word)?,
            "--say" => wish.report = Some(options.value_of(word)?),
            "--take" => wish.take = options.flag(word)?,
            "--again" => wish.again = options.flag(word)?,
            "--as-is" => wish.as_is = options.flag(word)?,
            "--state" => wish.state = options.flag(word)?,
            "--to" => wish.to = Some(options.value_of(word)?),
            "--with" => wish.with = Some(options.value_of(word)?),
            "--language" => wish.language = options.flag(word)?,
            "--ask" => wish.ask = options.flag(word)?,
            "--all" => wish.all = options.flag(word)?,
            "--answer" => wish.answer = Some(options.value_of(word)?),
            "--nothing-open" => wish.nothing_open = options.flag(word)?,
            "-" => wish.words.push(word),
            _ if word.starts_with('-') => return options.unknown(word),
            _ => wish.words.push(word),
        }
    }
    Ok(wish)
}

pub fn run(engine: &mut Engine, words: &[&str]) -> Done {
    if let ["--external", args @ ..] = words {
        return external(engine, args);
    }
    if let ["--reconcile", args @ ..] = words {
        return reconcile::run(engine, args);
    }
    if let ["--guidance", role] = words {
        return clarification::guidance(engine, role);
    }
    let wish = wish(words)?;
    if wish.keep {
        let (Some(name), Some(reference)) = (wish.goal, wish.reference) else {
            return told(USAGE);
        };
        if !is_name(name)
            || words.len()
                != 5 + 2 * usize::from(wish.report.is_some())
                    + 2 * usize::from(wish.until.is_some())
            || (wish.report.is_none() && wish.until.is_none())
        {
            return told(USAGE);
        }
        need_queue(engine)?;
        engine.settings.stop.get_or_insert_with(stop::listen);
        return keep(engine, name, reference, &wish);
    }
    if wish.reference.is_some()
        && (wish.goal.is_none()
            || wish.park.is_some()
            || wish.take
            || wish.until.is_some()
            || wish.no_pr.is_some()
            || (!wish.close && wish.words.len() != 1))
    {
        return told(USAGE);
    }
    if wish.login_page.is_some()
        && (wish.park.is_none() || wish.no_pr.is_some() || wish.goal.is_none())
    {
        return told("--login-page needs a worker's --goal ID --park TOKEN");
    }
    if wish.no_pr.is_some()
        && (words.len() != 7
            || wish.goal.is_none()
            || wish.commit.is_none()
            || wish.words.len() != 1)
    {
        return told(USAGE);
    }
    if wish.language {
        if words.len() > 1 {
            return told(USAGE);
        }
        say(&language(&engine.settings.card_language()));
        return Ok(());
    }
    if wish.ask || wish.all {
        engine.settings.stop.get_or_insert_with(stop::listen);
        return match (wish.all, &wish.words[..]) {
            _ if !wish.ask || words.len() != 2 => told(USAGE),
            (true, []) => ask(engine, None),
            (false, [id]) => ask(engine, Some(id)),
            _ => told(USAGE),
        };
    }
    let cards = Cards::of(engine.settings.given.as_ref())?;
    if wish.nothing_open {
        return match wish.goal {
            Some(goal) if words.len() == 3 => nothing_open(engine, &cards, goal),
            _ => told(USAGE),
        };
    }
    if let Some(file) = wish.answer {
        return match wish.goal {
            Some(goal) if words.len() == 4 => answer(engine, &cards, goal, file),
            _ => told(USAGE),
        };
    }
    let about_old = [wish.close, wish.take, wish.state, wish.until.is_some()];
    let about_old = about_old.iter().filter(|is_so| **is_so).count();
    let (is_old, is_new) = (about_old == 1, about_old == 0);
    let (name, file) = match (wish.goal, &wish.words[..]) {
        (Some(goal), []) if is_old => (goal, None),
        (None, [name]) if is_old => (*name, None),
        (Some(goal), [file]) if is_new && !file.is_empty() => (goal, Some(*file)),
        (None, [name, file]) if is_new && !file.is_empty() => (*name, Some(*file)),
        _ => return told(USAGE),
    };
    if (wish.report.is_some() && !wish.close)
        || ((wish.used.is_some() || wish.revision.is_some()) && (is_old || wish.to.is_some()))
        || (wish.again && !wish.take)
        || ((wish.from.is_some() || wish.as_is) && is_old)
        || (wish.to.is_some() && (wish.goal.is_some() || wish.close || wish.state || wish.again))
        || (wish.with.is_some() && (wish.to.is_none() || is_old))
        || (wish.state && words.len() > 2)
    {
        return told(USAGE);
    }
    if !is_name(name) {
        return told(format!(
            "malformed name: {name}. It begins with a small letter, has only small letters, digits and -, and at most 29 characters"
        ));
    }
    if let Some(to) = wish.to.filter(|to| !is_program(to)) {
        let to: String = harmless(to).collect();
        return told(format!(
            "malformed name of a program: {to}. It is like that of an extension: letters, digits, _ . / and -, and at most 60 characters"
        ));
    }
    if wish.goal.is_some() || wish.with.is_some() {
        need_queue(engine)?;
    }
    if wish.park.is_some() && (is_old || wish.goal.is_none()) {
        return told(USAGE);
    }
    if wish.commit.is_some() && (is_old || wish.goal.is_none()) {
        return told("--commit says what you have read of a goal, so it needs --goal and a text");
    }
    let place = Place::of(&engine.settings)?;
    if let Some(value) = wish.until {
        if words.len() != 3 + usize::from(wish.goal.is_some()) || wish.to.is_some() {
            return told(USAGE);
        }
        let locked = lock(engine, &cards)?;
        let mut card = place.find(&cards, name, wish.goal.is_some())?;
        let queue = queue(engine);
        if card.to.is_some()
            || !card.answers.is_empty()
            || place.is_over(&card, queue.as_ref())
            || card.by.is_some() && engine.asker().is_some() && card.by != engine.asker()
        {
            return told("only edit your own current unanswered question");
        }
        if card.rest.contains_key(KEY) && value != "only the person can end this" {
            return told("a login request cannot be deferred");
        }
        set_until(engine, &mut card, Some(value), queue.as_ref(), &cards)?;
        locked.write(&card)?;
        return Ok(());
    }
    if wish.state {
        return state(&cards, &place, name);
    }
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
    let mut written = match from_lines(&written) {
        Some(read) => read?,
        None => serde_json::from_str::<Value>(&written).map_err(|error| {
            format!("the card is not JSON, and does not begin with a line such as \"title: ...\": {error}")
        })?,
    };
    let until = written
        .as_object_mut()
        .and_then(|w| w.shift_remove("until"));
    let until = until
        .as_ref()
        .map(|v| v.as_str().ok_or("until must be a single line"))
        .transpose()
        .map_err(String::from)?;
    if let Some(token) = wish.no_pr {
        return propose_no_pr(engine, name, token, wish.commit, written);
    }
    // Read the safe default from the same snapshot as the stop. Diagnose missing
    // fields before asking git for a commit or inspecting any artifacts.
    let snapshot = wish.goal.map(|_| engine.store.read()).transpose()?;
    let goal = snapshot.as_ref().and_then(|q| q.goal(name));
    let text = if wish.to.is_some() {
        Text::read(&written, false)
    } else {
        Text::author(
            written,
            wish.goal.is_some(),
            goal.and_then(|g| g.text("purpose")),
        )
    }
    .map_err(Failure::Lines)?;
    if text.wait_only == Some(true)
        && (goal.is_none() || until.is_none() || wish.login_page.is_some())
    {
        return told("wait_only needs a park with an external until condition and no login");
    }
    let about = match (wish.goal, goal) {
        (Some(id), None) => return told(format!("no such goal: {id}")),
        (_, Some(goal)) => about_goal(engine, goal, wish.commit, wish.park, &text)?,
        _ => About::default(),
    };
    if let Some(goal) = wish.with {
        need_open_goal(engine, goal)?;
    }
    // This can take long, so it comes before the lock, and after everything that is refused at once. Nobody is there to
    // write the text of a program anew, so that one is not checked.
    let is_checked = !wish.as_is && wish.to.is_none() && !engine.settings.card_check().is_empty();
    let seen = cards.same(&place.card(name, wish.goal.is_some(), 0));
    let unchecked = match is_checked {
        true => unchecked(engine, &text)?,
        false => None,
    };
    let engine = &*engine;
    let from = wish.from.map(str::trim).filter(|from| !from.is_empty());
    let me = engine.asker();
    let is_ahead = (wish.park.is_some() && !about.is_asked)
        || about.stop.as_ref().is_some_and(|stop| stop.after.is_some());
    let worker = worker(engine);
    // Nobody else can have looked at work that is not finished. Not every agent has a session that tells who it is.
    // At its gate, the goal has such an errand only as long as its worker writes the card.
    let worker = worker.or_else(|| {
        // Somebody at a terminal is a person.
        let is_nobody = me.is_none() && !std::io::stderr().is_terminal();
        let is_worker = wish.park.is_some() || is_ahead || (about.is_asked && is_nobody);
        wish.goal.filter(|_| is_worker).map(String::from)
    });
    let is_errand = about.is_asked && worker.as_deref() == wish.goal;
    let mut card = Card {
        from: from.unwrap_or(&place.called).into(),
        text,
        stop: about.stop,
        commit: about.commit,
        files: about.files,
        worker,
        by: me,
        to: wish.to.map(String::from),
        with: wish.with.map(String::from),
        ..place.card(name, wish.goal.is_some(), now())
    };

    if let Some(id) = about.park_identity {
        card.rest.insert("park_identity".into(), id);
    }
    if let Some(url) = wish.login_page {
        if about.is_asked
            || card.worker != card.goal
            || !matches!(until, None | Some("only the person can end this"))
        {
            return told("only a running worker can ask for a login, without deferral");
        }
        let page = Page::parse(url).ok_or_else(|| {
            "use a literal loopback HTTP URL with a port and a safe path for --login-page"
                .to_string()
        })?;
        if facts::login::check(&page) != facts::login::ResultOfCheck::Answered {
            return told(
                "The local page did not answer with HTTP 200. Retry after preparation or park for the blocker without asking for login.",
            );
        }
        card.rest.insert(KEY.into(), url.into());
    }
    let exposure = clarification::exposure(&cards, &card, &wish);
    let queue_guard = (wish.goal.is_some()
        && (wish.reference.is_some() || seen.as_ref().is_some_and(park_answer)))
    .then(|| engine.lock())
    .transpose()?;
    let locked = if queue_guard.is_some() {
        cards.lock(|| true)?
    } else {
        lock(engine, &cards)?
    };
    // Read again, so that nobody closes a newer card because of what was true before.
    let queue = queue(engine);
    if let Some(id) = wish.goal {
        let current = queue
            .as_ref()
            .and_then(|q| q.goal(id))
            .ok_or_else(|| format!("{id} is no longer available"))?;
        if goal.is_none_or(|before| {
            current.get("purpose") != before.get("purpose")
                || current.get("wait_id") != before.get("wait_id")
        }) {
            return told("The goal changed while writing its card. Check its purpose again.");
        }
    }
    if let Some(token) = wish.park {
        let current = queue.as_ref().and_then(|q| q.goal(name));
        if current.and_then(|goal| Stop::for_park(goal, token)) != card.stop {
            return told(format!("{name} is no longer running this request"));
        }
        if is_errand && current.is_some_and(|goal| facts::keeps_questions(&engine.settings, goal)) {
            return told("leave the statement for the gate for questions in place");
        }
    }
    if place.is_over(&card, queue.as_ref()) {
        let goal = card.about().unwrap_or(name);
        return told(format!("{goal} has moved on in the meantime"));
    }
    // Refuse invalid bindings before any previous question can be archived.
    if let Some(value) = until {
        card.bind(value, queue.as_ref(), &cards.all())?;
    }
    let mut before = locked.same(&card);
    if let Some(reference) = wish.reference {
        let Some(old) = &before else {
            return told(STALE);
        };
        if card.worker.is_some()
            || !park_answer(old)
            || !same_reply(engine, old, reference)
            || !queue
                .as_ref()
                .and_then(|q| q.goal(name))
                .is_some_and(|g| old.taken_here(g))
        {
            return told(STALE);
        }
    } else if let Some(old) = before.as_ref().filter(|c| park_answer(c)) {
        let q = queue.as_ref().ok_or_else(|| STALE.to_string())?;
        q.check_usable()?;
        if is_at_stop_of(old, Some(q))
            && old.has_park_report()
            && q.goal(name)
                .is_some_and(|g| old.taken_here(g) || old.waiting_answer().is_some())
        {
            return told(
                "check the latest park reply and use --from-answer REF for a new question",
            );
        }
    }
    // An answer that nobody has read is refused below.
    let is_answered = before
        .as_ref()
        .is_some_and(|before| before.waiting_answer().is_some());
    let writing = |mut card: Card| {
        for key in [
            "wait_history",
            "observation",
            "wait_scan",
            "wait_park",
            "clarification_v1",
        ] {
            card.rest.shift_remove(key);
        }
        card
    };
    if (is_checked
        || wish.login_page.is_some()
        || before.as_ref().is_some_and(park_answer)
        || seen.as_ref().is_some_and(park_answer)
        || wish.reference.is_some())
        && !is_answered
        && before.clone().map(writing) != seen.map(writing)
    {
        // Another session was faster. This text would undo what it has done.
        return told(format!(
            "the card {name} has changed while its new text was checked, so nothing was stored. See what is open with `pefleet inbox`, and then try again if this is still needed"
        ));
    }
    if wish.revision.is_some()
        && before
            .as_ref()
            .is_some_and(|b| b.to.is_some() || b.with.is_some())
    {
        return told("a managed card cannot be revised this way");
    }
    if let Some(other) =
        before.take_if(|before| (&before.to, &before.with) != (&card.to, &card.with))
    {
        need_no_use(engine, &place, &other, queue.as_ref())?;
        locked.close(&other, None, now())?;
    }
    // After an answer, the same name is for another question.
    let is_first = before
        .as_ref()
        .is_none_or(|before| !before.answers.is_empty());
    let archived = if before.is_none()
        && (card.goal.is_some() || wish.revision.is_some())
        && card.to.is_none()
    {
        cards
            .last_closed(&card)
            .ok()
            .flatten()
            .filter(|c| c.to.is_none() && c.home == card.home)
    } else {
        None
    };
    let previous = before.as_ref().or(archived.as_ref()).filter(|b| {
        if b.goal.is_some() {
            b.stop == card.stop || is_at_stop_of(b, queue.as_ref())
        } else {
            b.answers.is_empty() || wish.revision.is_some()
        }
    });
    clarification::issue(engine, exposure, &mut card, previous, &wish)?;
    let mut replace = None;
    if let Some(before) = before {
        // Whoever has written that one has looked at the work for the person. This one is only the word of its author.
        let is_of_other = before.worker != card.worker || before.by != card.by;
        if is_errand && is_of_other && is_still_right(&before, &card, &queue) {
            return told(format!(
                "somebody who has looked at the work has written a card for {name} in the meantime. Leave that one, and declare completion"
            ));
        }
        // The answer is not for the worker, and it would use it up.
        if is_ahead && before.waiting_answer().is_some() {
            let goal = queue.as_ref().and_then(|queue| queue.goal(name));
            let is_needed = goal.is_some_and(|goal| goal.next_question().is_some());
            return told(match is_needed {
                true => is_unread(name),
                false => format!(
                    "the person has answered the last card of {name}, and that is for whoever looks after the queue. Leave it alone, and go on without a card"
                ),
            });
        }
        if is_errand && before.waiting_answer().is_some() {
            return told(format!(
                "the person has answered the last card of {name}, and that is for whoever looks after the queue. Leave it alone, and declare completion"
            ));
        }
        need_no_answer(engine, &before)?;
        if !before.answers.is_empty() {
            // What was answered is over, and this is another question, perhaps with the same words.
            if park_answer(&before) {
                replace = Some(before);
            } else {
                locked.close(&before, None, now())?;
            }
        } else if before.stop == card.stop || is_at_stop_of(&before, queue.as_ref()) {
            // With a better text, a question does not look new. At another stop, it is another one.
            card.asked_at = before.asked_at;
            if before.text == card.text
                && before.until() == until
                && before.rest.get(KEY) == card.rest.get(KEY)
                && let Some(id) = before.rest.get("wait_id")
            {
                card.rest.insert("wait_id".into(), id.clone());
            }
            if let Some(history) = before.rest.get("wait_history") {
                card.rest.insert("wait_history".into(), history.clone());
            }
        }
    }
    set_until(engine, &mut card, until, queue.as_ref(), &cards)?;
    if let Some(old) = replace {
        locked.replace_park(&old, serde_json::to_string_pretty(&card), now())?;
    } else {
        locked.tidy(&place, queue.as_ref(), now());
        locked.write(&card)?;
    }
    drop(queue_guard);
    if card.to.is_some() {
        // What an extension prints is its answer, and the title can be from anybody. It also knows best when it is done
        // asking, so it tells the person itself.
        return Ok(());
    }
    let all = cards.all();
    let count = all.iter().filter(|card| place.has(card)).count();
    drop(locked);
    if let Some(why) = unchecked {
        complain(&format!(
            "the card is stored, but its text was not checked: {why}. Go on, and do not stop or ask because of this. If you talk to the person, mention it once"
        ));
    }
    if (is_ahead || is_errand) && card.stop.as_ref().is_some_and(|stop| stop.why == "park") {
        say(&format!("card \"{}\" is ready for the park", title(&card)));
        return Ok(());
    }
    if let Some(gate) = card.stop.as_ref().filter(|_| is_ahead || is_errand) {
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
    let whom = match goal.and_then(|goal| {
        goal.waits_elsewhere(&engine.settings.kernel, crate::asleep::moment(now()))
    }) {
        None => None,
        Some(Turn::Worker) => Some("its worker"),
        Some(_) => Some("others"),
    };
    let mut more = Vec::new();
    if !cards.is_one_open(card.home.as_deref()) {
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

/// Why a goal cannot go on without its worker getting heard: without a card and without the statement that nothing is open,
/// it would be parked.
fn is_unread(id: &str) -> String {
    format!(
        "the person has answered the last card of {id}, and nobody has read that yet. It is for whoever looks after the queue, so leave it alone, ask for a human decision, and give this as the reason"
    )
}

/// Write down that the worker of a goal asks nothing at the gate after its step. A person can say it too, for a goal that was
/// parked for want of it.
fn nothing_open(engine: &mut Engine, cards: &Cards, id: &str) -> Done {
    need_queue(engine)?;
    engine.settings.stop.get_or_insert_with(stop::listen);
    let place = Place::of(&engine.settings)?;
    let me = engine.asker();
    let _queue_lock = engine.lock()?;
    let locked = cards.lock(|| true)?;
    let queue = engine.store.read()?;
    let Some(goal) = queue.goal(id) else {
        return told(format!("no such goal: {id}"));
    };
    let status = goal.status();
    if let Status::Gate { .. } = status {
        let gate = goal.step_name();
        return told(format!(
            "{id} is at the gate {gate} already, so a person decides there"
        ));
    }
    let Some(gate) = goal.next_question().map(|gate| gate.name()) else {
        return told(format!(
            "no gate with only_if_asked comes after the current step of {id}, so it makes no difference whether something is open"
        ));
    };
    let home = place.home.clone().unwrap_or_default();
    let Some(said) = Nothing::of(goal, home, me, now()) else {
        return told(format!(
            "{id} is {}, and no worker has begun the step before the gate {gate} yet. If this is its worker, pefleet notes that at any moment, so try again",
            text(goal.get("status"))
        ));
    };
    if let Some(before) = locked.same(&place.card(id, true, 0)) {
        if before.waiting_answer().is_some() {
            return told(is_unread(id));
        }
        // A worker can have changed its mind. But nobody has seen the card of a parked goal, and whoever looks at that may
        // not know that there is one.
        if matches!(status, Status::Park { .. }) && before.asks_ahead(goal) {
            let accept = engine.settings.command(&format!("accept {id}"));
            let close = engine
                .settings
                .command(&format!("card --close --goal {id}"));
            return told(format!(
                "the worker of {id} has asked something: \"{}\". To see it in inbox, let the goal go on to its gate: {accept}. If nothing of it is open any more, close the card first: {close}",
                title(&before)
            ));
        }
        if park_answer(&before) {
            if before.fit(Some(goal), None, None) == Fit::Now && before.has_park_report() {
                return told(
                    "a decision is recorded for this park. Check inbox before leaving this stop",
                );
            }
            locked.replace_park(&before, serde_json::to_string_pretty(&said), now())?;
        } else {
            locked.close(&before, None, now())?;
            locked.write_nothing(&said)?;
        }
    } else {
        locked.write_nothing(&said)?;
    }
    locked.tidy(&place, Some(&queue), now());
    let mut words = match goal.asks_person() {
        true => format!(
            "noted that nothing is open. {id} stops at the gate {gate} all the same, because a person wants to decide at each of its gates"
        ),
        false => format!("nothing is open, so {id} will go past the gate {gate} without a stop"),
    };
    if let Status::Park { .. } = status {
        let accept = engine.settings.command(&format!("accept {id}"));
        words += &format!(". It is parked. If its worker has declared completion: {accept}");
    }
    say(&words);
    Ok(())
}

/// Keep what the worker of a goal answers to the question that it is at. Saying it again takes the place of what it has said
/// before to the same one.
fn answer(engine: &mut Engine, cards: &Cards, id: &str, file: &str) -> Done {
    need_queue(engine)?;
    let text = read_text(&engine.settings, file, "answer")?;
    // As for a card, not before the text is there.
    engine.settings.stop.get_or_insert_with(stop::listen);
    let text = text.trim();
    let length = text.chars().count();
    if length > ANSWER {
        return told(format!(
            "the answer has {length} characters, at most {ANSWER}, so nothing was stored. Make it shorter, and run the command again"
        ));
    }
    let home = Place::of(&engine.settings)?.home.unwrap_or_default();
    let key = |goal: &Goal| pefleet_kernel::json::text(&goal.get("errand")["key"]);
    let queue = engine.store.read()?;
    let before = asked_goal(&queue, id)?;
    // git can take long, so this comes before the lock. The answer is worth something without it.
    let commit = facts::branch_tip(&engine.settings, before);
    let me = engine.asker();
    let locked = lock(engine, cards)?;
    let queue = engine.store.read()?;
    let goal = asked_goal(&queue, id)?;
    if key(goal) != key(before) {
        return told(format!("{id} has another question by now"));
    }
    let said = Said {
        errand: key(goal),
        question: goal.question().unwrap_or_default().into(),
        asked_at: goal.get("errand")["at"].as_i64().unwrap_or_default(),
        answer: text.into(),
        answered_at: now(),
        commit: Some(commit).filter(|commit| !commit.is_empty()),
        by: me,
        rest: Default::default(),
    };
    locked.add_answer(&home, goal, said, now())?;
    say("the answer is stored, and the person sees it when you have declared completion");
    Ok(())
}

/// A goal whose worker is to answer a question
fn asked_goal<'a>(queue: &'a Queue, id: &str) -> Result<&'a Goal, Failure> {
    match queue.goal(id) {
        None => told(format!("no such goal: {id}")),
        Some(goal) if goal.answers_question() => Ok(goal),
        Some(_) => told(format!(
            "nobody waits for an answer of the worker of {id}, so nothing was stored"
        )),
    }
}

/// Stage a proposal in the queue so a later edit of a card cannot change it.
fn propose_no_pr(
    engine: &Engine,
    id: &str,
    token: &str,
    read: Option<&str>,
    written: Value,
) -> Done {
    let queue = engine.store.read()?;
    let goal = queue.goal(id).ok_or("No such goal".to_string())?;
    if !matches!(goal.status(), Status::Running { .. })
        || goal.text("token") != Some(token)
        || worker(engine).is_some_and(|w| w != id)
    {
        return told("This is not the current request.");
    }
    let plan = goal
        .no_pr_plan(&engine.settings.kernel)
        .ok_or("This step cannot finish without a PR.".to_string())?;
    let text = Text::author(written, true, goal.text("purpose")).map_err(Failure::Lines)?;
    if !text.valid_for_no_pr() {
        return told("Use a yes or no card with one HTTPS result link per line in more.");
    }
    if !engine.settings.card_check().is_empty()
        && let Some(why) = unchecked(engine, &text)?
    {
        return told(why);
    }
    let evidence = facts::no_pr_evidence(&engine.settings, goal, &plan)?;
    let tip = commit(engine, goal, read)?;
    if evidence["clean"] != true || evidence["commit"].as_str() != tip.as_deref() {
        return told("Check the branch and commit all changes first.");
    }
    let revision = format!(
        "{}{}{}",
        crate::chain::random_digits()?,
        crate::chain::random_digits()?,
        crate::chain::random_digits()?
    );
    change(
        engine,
        &Event::ProposeNoPr {
            goal: id.into(),
            seen: goal.stamp(),
            previous: goal.get("no_pr_request").clone(),
            request: json!({"revision":revision,"plan":plan,"card":text,"context":goal.no_pr_context(),"evidence":evidence}),
        },
    )
}

/// Refuse a text in which the person's checker finds something. If nobody can tell, this says why.
fn unchecked(engine: &Engine, text: &Text) -> Result<Option<String>, Failure> {
    match card_check::check(&engine.settings, text)? {
        Checked::Fine => Ok(None),
        Checked::Unknown(why) => Ok(Some(why)),
        // Not every author has read the skill, so this says all that they need.
        Checked::Findings(findings) => Err(Failure::Lines(format!(
            "the card was not stored. {findings}\nChange the texts, and run the same command again. If a finding is wrong, or if the text would become less exact, for example in a command or a name, add --as-is. Then the card is stored without this check"
        ))),
    }
}

/// Is an earlier card about the same work as a new one?
fn is_still_right(before: &Card, card: &Card, queue: &Option<Queue>) -> bool {
    let goal = queue.as_ref().and_then(|queue| queue.goal(&card.name));
    let text = |text: &Option<String>| text.clone().unwrap_or_default();
    let (commit, files) = (text(&card.commit), text(&card.files));
    goal.is_some() && before.fit(goal, Some(&commit), Some(&files)) == Fit::Now
}

/// Is the goal still where this card is about? A worker writes one before its goal gets there, so the stops can differ.
fn is_at_stop_of(card: &Card, queue: Option<&Queue>) -> bool {
    let goal = queue.and_then(|queue| queue.goal(card.goal.as_deref()?));
    goal.is_some() && card.fit(goal, None, None) != Fit::Over
}

/// The command that reads the answer of a card
fn take_command(engine: &Engine, card: &Card) -> String {
    let goal = if card.goal.is_some() { "--goal " } else { "" };
    let to = card.to.as_deref().map(|to| format!(" --to {to}"));
    let to: String = harmless(&to.unwrap_or_default()).collect();
    engine
        .settings
        .command(&format!("card --take {goal}{}{to}", card.name))
}

/// A card for somebody else, or with another goal, must not lose its place to another one, unless nobody can need it any more.
fn need_no_use(engine: &Engine, place: &Place, card: &Card, queue: Option<&Queue>) -> Done {
    if place.is_over(card, queue) && card.waiting_answer().is_none() {
        return Ok(());
    }
    let whose = card.to.as_deref().map(|to| format!(" for {to}"));
    let with = card.with.as_deref().map(|goal| format!(" with {goal}"));
    let whose = whose.unwrap_or_default() + &with.unwrap_or_default();
    let whose: String = harmless(&whose).collect();
    let (name, close) = (&card.name, format!("card --close {}", card.name));
    told(format!(
        "{name} is the name of another card{whose} already. Take another name, or close that one first: {}",
        engine.settings.command(&close)
    ))
}

/// A question that ends with a goal needs one that has not ended.
fn need_open_goal(engine: &Engine, id: &str) -> Done {
    let queue = engine.store.read()?;
    match queue.goal(id).map(Goal::status) {
        None => told(format!("no such goal: {id}")),
        Some(Status::Done { .. }) => told(format!(
            "{id} is done, so a card with it would be over at once"
        )),
        Some(_) => Ok(()),
    }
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
    let report = check_report(wish)?;
    let queue_guard = wish.goal.map(|_| engine.lock()).transpose()?;
    let locked = if queue_guard.is_some() {
        cards.lock(|| true)?
    } else {
        lock(engine, cards)?
    };
    let queue = queue(engine);
    let card = place.find(cards, name, wish.goal.is_some())?;
    need_no_answer(engine, &card)?;
    if wish
        .reference
        .is_some_and(|r| !same_reply(engine, &card, r))
    {
        return told(STALE);
    }
    if park_answer(&card) {
        let q = queue.as_ref().ok_or_else(|| STALE.to_string())?;
        q.check_usable()?;
        if is_at_stop_of(&card, Some(q)) {
            return told(
                "the goal is still parked. Leave the reply open or record the decision with card --keep --goal ID --from-answer REF --say TEXT",
            );
        }
    }
    locked.close(&card, report, now())?;
    locked.tidy(place, queue.as_ref(), now());
    if card.to.is_none() {
        say(&format!("closed \"{}\"", title(&card)));
    }
    Ok(())
}

fn check_report<'a>(wish: &Wish<'a>) -> Result<Option<&'a str>, Failure> {
    let report = wish.report.map(str::trim);
    if report.is_some_and(|report| report.is_empty() || report.chars().count() > REPORT) {
        return told(format!(
            "--say is what you have done, in one to three sentences with at most {REPORT} characters"
        ));
    }
    Ok(report)
}

const STALE: &str = "Check the current park, work and latest taken reply in inbox before acting.";

fn park_answer(card: &Card) -> bool {
    card.goal.is_some()
        && card.to.is_none()
        && !card.answers.is_empty()
        && card.stop.as_ref().is_some_and(|s| s.why == "park")
}

fn same_reply(engine: &Engine, card: &Card, reference: &str) -> bool {
    crate::cards::answer_ref(card, &engine.settings).as_deref() == Some(reference)
        && card
            .answers
            .last()
            .is_some_and(|a| a.taken_by.is_none() || a.taken_by == engine.asker())
}

/// Keep the original question and its replies through both phases of a wait.
fn keep(engine: &Engine, name: &str, reference: &str, wish: &Wish) -> Done {
    let report = check_report(wish)?;
    let cards = Cards::of(engine.settings.given.as_ref())?;
    let place = Place::of(&engine.settings)?;
    let mut card = place.find(&cards, name, true)?;
    let snapshot = engine.store.read()?;
    let goal = snapshot.goal(name).ok_or_else(|| STALE.to_string())?;
    if !park_answer(&card)
        || !place.has(&card)
        || card.goal.as_deref() != Some(name)
        || worker(engine).is_some()
        || card.blocks()
        || card.rest.contains_key(KEY)
        || !card.taken_here(goal)
        || !same_reply(engine, &card, reference)
        || fit(engine, &place, &card)? != Some(Fit::Now)
    {
        return told(STALE);
    }
    let _queue_lock = engine.lock()?;
    let locked = cards.lock(|| true)?;
    let q = engine.store.read()?;
    q.check_usable()?;
    if q.goal(name) != Some(goal)
        || locked.same(&card).as_ref() != Some(&card)
        || !same_reply(engine, &card, reference)
    {
        return told(STALE);
    }
    if let Some(previous) = card.park_report() {
        if report.is_some_and(|r| r != previous) {
            return told("a different report is already recorded");
        }
        let Some(value) = wish.until else {
            return Ok(());
        };
        if let Some(bound) = card.until() {
            if bound != value {
                return told("a different wait is already recorded");
            }
            let mut check = card.clone();
            check.bind(value, Some(&q), &cards.all())?;
            if check.rest.get("wait_target") != card.rest.get("wait_target") {
                return told(STALE);
            }
            return Ok(());
        }
    } else {
        let Some(report) = report else {
            return told("record what was decided with --say TEXT first");
        };
        let last = card.answers.last_mut().expect("checked taken answer");
        if last.follow_up().is_some() {
            return told(STALE);
        }
        last.rest.insert(
            pefleet_kernel::cards::Answer::FOLLOW_UP.into(),
            json!({"answer_ref":reference,"report":report,"at":now(),"park":goal.park_identity()}),
        );
        for key in ["until", "wait_target", "observation", "wait_scan"] {
            card.rest.shift_remove(key);
        }
    }
    if let Some(value) = wish.until {
        if value == "only the person can end this" {
            return told("give a dependency or omit --until");
        }
        set_until(engine, &mut card, Some(value), Some(&q), &cards)?;
    } else if let Some(view) = card.view(
        Some(&q),
        &[],
        now(),
        &engine.settings.follow,
        engine.settings.kernel.watch_secs,
    ) {
        card.sample(now(), &view, Some(&q));
    }
    locked.write(&card)?;
    Ok(())
}

/// Say how a question is, without what the person has answered. This changes nothing, so anybody can look.
fn state(cards: &Cards, place: &Place, name: &str) -> Done {
    let wanted = place.card(name, false, 0);
    let (card, is_open) = match cards.look(&wanted)? {
        Some(card) => (Some(card), true),
        None => (cards.last_closed(&wanted)?, false),
    };
    let last = card.as_ref().and_then(|card| card.answers.last());
    let state = match (&card, last) {
        (None, _) => "none",
        (Some(_), _) if !is_open => "closed",
        (_, None) => "open",
        (_, Some(last)) if last.taken_at.is_none() => "answered",
        _ => "taken",
    };
    let shown = json!({
        "state": state, "with": card.as_ref().and_then(|card| card.with.as_deref()), "asked_at": card.as_ref().map(|card| card.asked_at),
        "answered_at": last.map(|last| last.at), "taken_at": last.and_then(|last| last.taken_at),
    });
    say(&shown.to_string());
    Ok(())
}

/// Print the last answer. From then on, it is used: the person cannot take it back any more, and no other session gets it
/// by accident. A program gets its answer again, because what it wanted to do can have to wait.
fn take(engine: &Engine, cards: &Cards, place: &Place, wish: &Wish, name: &str) -> Done {
    let found = match wish.to {
        None => place.find(cards, name, wish.goal.is_some())?,
        // Not one of a place that is gone: a program would act on what was said about another queue.
        Some(_) => {
            let card = cards.look(&place.card(name, false, 0))?;
            card.ok_or_else(|| place.nothing(cards, name, false))?
        }
    };
    match (found.to.as_deref(), wish.to) {
        (to, wanted) if to == wanted => {}
        (Some(to), _) => return told(reads_itself(to, name)),
        (None, wanted) => {
            return told(format!(
                "{name} is not for {}, but for whoever looks after the queue",
                wanted.unwrap_or_default()
            ));
        }
    }
    // git can take long, so this comes before the lock. If it does not answer, nobody has read anything.
    if (found.rest.contains_key("planned_notice") || found.rest.contains_key("planned_proposal"))
        && worker(engine).is_some()
    {
        return told("only the personal operator can take a Planned answer");
    }
    let fit = fit(engine, place, &found)?;
    let stop = found.goal.as_deref().and_then(|id| {
        let queue = queue(engine)?;
        let goal = queue.goal(id)?;
        (fit == Some(Fit::Now) && found.fit(Some(goal), None, None) == Fit::Now)
            .then(|| Stop::of(goal))
            .flatten()
    });
    let me = engine.asker();
    let locked = lock(engine, cards)?;
    let card = locked.same(&found).filter(|card| id(card) == id(&found));
    let Some(mut card) = card else {
        return told(format!("the card {name} has changed just now. Try again"));
    };
    if card.rest.contains_key("planned_proposal")
        && (wish.again || card.answers.last().is_some_and(|a| a.taken_at.is_some()))
    {
        return told("a Planned proposal answer can be taken only once, reconcile with the queue");
    }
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
    let is_for_one = !is_mine && !wish.again && wish.to.is_none();
    if let Some(at) = last.taken_at.filter(|_| is_for_one) {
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
    // Of a program, the first time stays. Otherwise an answer that it never gets done with would look new for ever.
    let is_first = is_new || (wish.to.is_none() && !is_mine);
    if is_first {
        (last.taken_at, last.taken_by) = (Some(now()), me.clone());
    }
    if is_first
        && !last.rest.contains_key("taken_stop")
        && let Some(stop) = stop
    {
        last.rest.insert("taken_stop".into(), json!(stop));
    }
    let text = &card.text;
    let mut shown = json!({
        "name": card.name, "goal": card.goal, "with": card.with, "answer": answer.answer, "option": answer.option,
        "text": answer.text, "own": me.is_some() && card.by == me, "worker": card.worker,
        "at": answer.at, "taken_at": answer.taken_at, "via": answer.via, "fit": fit,
        "card": {"title": text.title, "about": text.about, "decide": text.decide,
            "recommend": text.recommend, "unsure": text.unsure, "options": text.options, "yes": text.yes},
    });
    if text.purpose.is_some() {
        let fields = json!(text);
        for key in [
            "purpose",
            "progress",
            "obstacle",
            "waits",
            "reason",
            "pick",
            "wait_only",
            "more",
        ] {
            if let Some(value) = fields.get(key) {
                shown["card"][key] = value.clone();
            }
        }
        if let Some(condition) = card.until() {
            shown["card"]["until"] = condition.into();
        }
    }
    if fit == Some(Fit::Now)
        && let Some(reference) = crate::cards::answer_ref(&card, &engine.settings)
    {
        shown["answer_ref"] = reference.into();
        if let Some(report) = card.park_report() {
            shown["park_follow_up"] = json!({"report":report,"until":card.until()});
        }
    }
    if wish.to.is_some()
        && let Some(selection) = answer.rest.get("selection_v1")
    {
        shown["selection_v1"] = selection.clone();
    }
    // In this order: if this ends in between, the answer is printed again, and not lost.
    let mut out = std::io::stdout();
    writeln!(out, "{shown:#}")
        .and_then(|()| out.flush())
        .map_err(|error| format!("cannot print the answer, so it still waits: {error}"))?;
    if is_first {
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
    let Some(about) = card.about() else {
        return Ok(Some(Fit::Now));
    };
    let Some(queue) = queue(engine).filter(|_| place.has(card)) else {
        return Ok(None);
    };
    let goal = queue.goal(about);
    let fit = card.fit(goal, None, None);
    if fit == Fit::Over || card.goal.is_none() {
        return Ok(Some(fit));
    }
    let Some(goal) = goal else {
        return Ok(None);
    };
    let tip = facts::hear_branch_tip(&engine.settings, goal)?;
    let files = facts::artifacts(&engine.settings, goal);
    Ok(Some(card.fit(Some(goal), Some(&tip), Some(&files))))
}

/// The goal of the worker that has run this command, if it is one. What a worker asks is no question of whoever looks after
/// the queue. Any of the sessions around can be that of the worker.
pub fn worker(engine: &Engine) -> Option<String> {
    let askers = engine.askers();
    if askers.is_empty() {
        return None;
    }
    let queue = queue(engine)?;
    let is_me = |goal: &&Goal| {
        let harness = engine.settings.harness_for(goal);
        let session = facts::session(&*harness, goal);
        let session = session.and_then(|session| harness.asker_of(&session));
        session.is_some_and(|session| askers.contains(&session))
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

// --- Asking for a card -------------------------------------------------------------

/// Have the workers of parked goals or goals at a gate write the cards that are missing there, or that of one goal. The rounds do that, one
/// after the other, because a worker can take a while.
fn ask(engine: &Engine, id: Option<&str>) -> Done {
    need_queue(engine)?;
    let queue = engine.store.read()?;
    let stopped = |goal: &&Goal| Stop::of(goal).is_some();
    let goals: Vec<&Goal> = match id {
        None => queue.goals().iter().filter(stopped).collect(),
        Some(id) => match queue.goal(id) {
            None => return told(format!("no such goal: {id}")),
            Some(goal) if !stopped(&goal) => {
                return told(format!(
                    "{id} is not waiting at a gate or parked, so it needs no card now"
                ));
            }
            Some(goal) => vec![goal],
        },
    };
    let includes_park = goals
        .iter()
        .any(|g| matches!(g.status(), Status::Park { .. }));
    let limit = engine.settings.kernel.max_errands;
    if limit == 0 {
        return told("PEFLEET_MAX_ERRANDS is 0, so no worker gets an errand");
    }
    if let Some(own) = worker(engine) {
        // A worker may use this command for its own card. With this, it would give work to others.
        return told(format!(
            "this is the session of the worker of {own}, and only whoever looks after the queue asks for cards"
        ));
    }
    let (mut asked, mut under_way, mut failed, mut paused) = (0, 0, 0, 0);
    let mut old = Vec::new();
    for goal in goals {
        if engine.settings.stopped() {
            return Err(Failure::Exit(stop::exit_code()));
        }
        // A person has decided to leave it for now. Asking one goal by its ID is deciding otherwise.
        if id.is_none() && goal.paused_since().is_some() {
            paused += 1;
            continue;
        }
        let is_enough = id.is_none() || goal.wants_new_card();
        if goal.writes_card() || (goal.card_wished().is_some() && is_enough) {
            under_way += 1;
            continue;
        }
        let why_not = match facts::card_of(&engine.settings, goal) {
            Ok(FoundCard::Missing) => out_of_reach(engine, goal, "the card"),
            Ok(FoundCard::Changed) if id.is_some() => out_of_reach(engine, goal, "the card"),
            Ok(FoundCard::Changed) => {
                old.push(goal.id());
                continue;
            }
            Ok(FoundCard::Fits | FoundCard::Answered | FoundCard::Questions) if id.is_none() => {
                continue;
            }
            Ok(FoundCard::Questions) => Some(
                "the worker has already said whether it has questions for the next gate for questions. A park card would replace that answer".into(),
            ),
            Ok(FoundCard::Fits) => Some("there is a card already".into()),
            Ok(FoundCard::Answered) => {
                let take = format!("card --take --goal {}", goal.id());
                let take = engine.settings.command(&take);
                Some(format!(
                    "its card has been answered. Read that first: {take}"
                ))
            }
            Err(why) => Some(why),
        };
        let event = Event::AskCard {
            goal: goal.id().into(),
            seen: Some(goal.stamp()),
            again: id.is_some(),
        };
        if engine.settings.stopped() {
            // git or the terminal has ended with the same signal, so nobody knows anything about this goal.
            return Err(Failure::Exit(stop::exit_code()));
        }
        let done = match why_not {
            Some(why) => told(format!("{}: {why}", goal.id())),
            None => change(engine, &event),
        };
        match done {
            Ok(()) => asked += 1,
            // One goal that has moved on keeps no other from its card.
            Err(Failure::Told(why) | Failure::Lines(why)) => {
                complain(&why);
                failed += 1;
            }
            Err(failure) => return Err(failure),
        }
    }
    let cards = |count| match count {
        1 => "1 card".to_string(),
        count => format!("{count} cards"),
    };
    if asked > 0 {
        let errands = match limit {
            1 => "1 errand runs".to_string(),
            limit => format!("{limit} errands run"),
        };
        say(&format!(
            "asked for {}. At most {errands} at the same time",
            cards(asked)
        ));
    }
    if under_way > 0 {
        say(&format!("{} asked for before", cards(under_way)));
    }
    if paused > 0 {
        let goals = if paused == 1 {
            "1 goal"
        } else {
            &format!("{paused} goals")
        };
        say(&format!("left out {goals} that a person has paused"));
    }
    if !old.is_empty() {
        let ask = engine.settings.command("card --ask ID");
        say(&format!(
            "about older work: {}. For a new card: {ask}",
            old.join(", ")
        ));
    }
    if asked + under_way > 0 && daemon::running(&engine.settings.home).is_none() {
        let start = engine.settings.command("start");
        say(&format!(
            "no daemon is running, so no worker hears of it yet. Start one: {start}"
        ));
    }
    if failed > 0 && asked == 0 {
        return Err(Failure::Exit(1));
    }
    if asked + under_way + failed == 0 && old.is_empty() {
        say(if includes_park {
            "no more cards to request at gates or parked goals"
        } else {
            "every goal at a gate has a card"
        });
    }
    Ok(())
}

/// Why the worker of this goal cannot get an errand that only reads now. `what` is what that is for. If the terminal does not
/// answer, a round finds out.
pub fn out_of_reach(engine: &Engine, goal: &Goal, what: &str) -> Option<String> {
    let config = &engine.settings.kernel;
    match facts::presence(&engine.settings, goal) {
        Presence::Gone if goal.may_get_new_worker(config) => None,
        Presence::Gone
            if config.errand_new_worker && matches!(goal.status(), Status::Park { .. }) =>
        {
            Some("its worker is gone, and a new one has failed during this park".into())
        }
        Presence::Gone if config.errand_new_worker => {
            Some("its worker is gone, and a new one has failed at this gate".into())
        }
        Presence::Gone => Some(format!(
            "its worker is gone. With PEFLEET_ERRAND_NEW_WORKER=1, a new one starts for {what}"
        )),
        Presence::Alive {
            status: drivers::Status::Blocked,
            ..
        } => Some("its worker is at a dialog. Answer that first, and then ask again".into()),
        Presence::Alive { .. } | Presence::NoAnswer => None,
    }
}

/// What pefleet adds to a card about a goal
#[derive(Default)]
struct About {
    stop: Option<Stop>,
    park_identity: Option<Value>,
    commit: Option<String>,
    files: Option<String>,
    /// Is its worker on the errand to write it?
    is_asked: bool,
}

fn about_goal(
    engine: &Engine,
    goal: &Goal,
    read: Option<&str>,
    park: Option<&str>,
    message: &Text,
) -> Result<About, Failure> {
    let id = goal.id();
    let stop = match park {
        Some(token) => Stop::for_park(goal, token)
            .ok_or_else(|| format!("{id} is no longer running this request"))?,
        None => {
            let Some(stop) = Stop::of(goal).or_else(|| Stop::ahead(goal)) else {
                return told(format!(
                    "{id} is {}, so there is nothing to decide about it now. A card is about a goal that is at a gate or parked, or whose worker is at the step before a gate. For a question of your own: pefleet card NAME FILE",
                    text(goal.get("status"))
                ));
            };
            stop
        }
    };
    message.may_stand_at(&stop)?;
    let some = |text: String| Some(text).filter(|text| !text.is_empty());
    Ok(About {
        park_identity: (stop.why == "park" && stop.request.is_none()).then(|| goal.park_identity()),
        stop: Some(stop),
        commit: commit(engine, goal, read)?,
        files: some(facts::artifacts(&engine.settings, goal)),
        is_asked: goal.writes_card(),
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

fn set_until(
    engine: &Engine,
    card: &mut Card,
    value: Option<&str>,
    queue: Option<&Queue>,
    cards: &Cards,
) -> Done {
    let generation = format!(
        "{}{}",
        crate::chain::random_digits()?,
        crate::chain::random_digits()?
    );
    card.rest
        .entry("wait_id".to_string())
        .or_insert(generation.into());
    if let Some(value) = value {
        let all = cards.all();
        card.bind(value, queue, &all)?;
        let at = now();
        if let Some(view) = card.view(
            queue,
            &all,
            at,
            &engine.settings.follow,
            engine.settings.kernel.watch_secs,
        ) {
            card.sample(at, &view, queue);
        }
    } else {
        if card.rest.contains_key("wait_history") {
            use pefleet_kernel::cards::until::{Move, View};
            card.sample(
                now(),
                &View {
                    disposition: Move::Person,
                    reason: String::new(),
                    expires: None,
                },
                queue,
            );
        }
        if card.to.is_none() && card.stop.as_ref().is_none_or(|s| s.why == "park") {
            complain(
                "Please say what ends this wait in until, or write 'until: only the person can end this'. The question stays visible.",
            );
        }
    }
    Ok(())
}

/// External IDs live in a separate namespace. Never fall back to a local card.
pub(crate) fn external(e: &Engine, args: &[&str]) -> Done {
    need_queue(e)?;
    if worker(e).is_some() {
        return told("Only the original operator can collect external answers");
    }
    let init = match args {
        ["init", producer] | ["init", producer, "--timeline", _, _] => Some(*producer),
        _ => None,
    };
    let timeline = match args {
        ["init", _, "--timeline", recipient, audience] => Some((*recipient, *audience)),
        _ => None,
    };
    let mut exchange = crate::external::Exchange::open(e, init, timeline)?;
    let revision = |s: &str| {
        s.parse::<u64>()
            .map_err(|_| "Expected a revision".to_string())
    };
    let result = match args {
        [
            "migrate",
            op @ ("preflight" | "freeze" | "resume"),
            file,
            tail @ ..,
        ] => exchange.migrate(
            op,
            tail,
            &read_text(&e.settings, file, "migration manifest")?,
        )?,
        ["migrate", op, tail @ ..] => exchange.migrate(op, tail, "")?,
        ["init", _] | ["init", _, "--timeline", _, _] | ["status"] => exchange.status(),
        ["timeline", "sync"] => exchange.publish()?,
        ["timeline", "status"] => exchange.timeline_status()?,
        ["timeline", "bind", file, "--goal", goal] => exchange.register(
            &read_text(&e.settings, file, "timeline card")?,
            Some(goal),
            true,
        )?,
        ["drain"] => {
            exchange.drain()?;
            exchange.status()
        }
        ["register", file] | ["register", file, "--goal", _] => exchange.register(
            &read_text(&e.settings, file, "external card")?,
            args.get(3).copied(),
            false,
        )?,
        ["sync"] => exchange.sync()?,
        ["take", id, rev] | ["take", id, rev, "--again"] => {
            exchange.take(
                id,
                revision(rev)?,
                args.len() == 4,
                std::io::stdout().lock(),
            )?;
            return Ok(());
        }
        ["reconcile", id, rev, file] => exchange.reconcile(
            id,
            revision(rev)?,
            &read_text(&e.settings, file, "chat comparison")?,
        )?,
        _ => {
            return told(
                "Use card --external init PRODUCER | register FILE [--goal ID] | sync | status | take ID REV [--again] | reconcile ID REV FILE | drain",
            );
        }
    };
    say(&result.to_string());
    Ok(())
}
