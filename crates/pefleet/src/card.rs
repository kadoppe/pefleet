//! `card`: write down what a person has to decide, so that it stays until they have. It changes nothing in the queue.

use std::path::Path;

use pefleet_kernel::cards::{Card, Fit, Stop, Text, is_name};
use pefleet_kernel::json::text;
use pefleet_kernel::{Goal, Queue};
use serde_json::Value;

use crate::cards::{Cards, Locked, place_is_gone};
use crate::engine::{Engine, Failure, now, say};
use crate::facts;
use crate::options::{Done, Options, need_queue, read_text, told};
use crate::queues;
use crate::screen::harmless;
use crate::stop;

const USAGE: &str = "usage: card --goal ID [--commit SHA] [--from TEXT] FILE | card NAME [--from TEXT] FILE | card --close NAME | card --close --goal ID | card --language";

#[derive(Default)]
struct Wish<'a> {
    goal: Option<&'a str>,
    commit: Option<&'a str>,
    from: Option<&'a str>,
    close: bool,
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
    let (name, file) = match (wish.goal, &wish.words[..]) {
        (Some(goal), []) if wish.close => (goal, None),
        (None, [name]) if wish.close => (*name, None),
        (Some(goal), [file]) if !wish.close && !file.is_empty() => (goal, Some(*file)),
        (None, [name, file]) if !wish.close && !file.is_empty() => (*name, Some(*file)),
        _ => return told(USAGE),
    };
    if !is_name(name) {
        return told(format!(
            "malformed name: {name}. It begins with a small letter, has only small letters, digits and -, and at most 29 characters"
        ));
    }
    if wish.goal.is_some() {
        need_queue(engine)?;
    }
    if wish.commit.is_some() && (wish.close || wish.goal.is_none()) {
        return told("--commit says what you have read of a goal, so it needs --goal and a text");
    }
    let place = Place::of(engine)?;
    let Some(file) = file else {
        engine.settings.stop.get_or_insert_with(stop::listen);
        return close(engine, &cards, &place, &wish, name);
    };
    let written = read_text(&engine.settings, file, "card")?;
    // Not before the text is there: a signal would not end what waits for a person at the standard input. From here on,
    // git is asked, which does not get the signals for pefleet.
    engine.settings.stop.get_or_insert_with(stop::listen);
    let written = serde_json::from_str::<Value>(&written);
    let written = written.map_err(|error| format!("the card is not JSON: {error}"))?;
    let text = Text::read(&written, wish.goal.is_some()).map_err(Failure::Lines)?;
    let about = match wish.goal {
        Some(goal) => about_goal(engine, goal, wish.commit)?,
        None => About::default(),
    };
    let engine = &*engine;
    let from = wish.from.map(str::trim).filter(|from| !from.is_empty());
    let mut card = Card {
        from: from.unwrap_or(&place.called).into(),
        text,
        stop: about.stop,
        commit: about.commit,
        files: about.files,
        by: engine.asker(),
        ..place.card(name, wish.goal.is_some())
    };

    let locked = lock(engine, &cards)?;
    // Read again, so that nobody closes a newer card because of what was true before.
    let queue = queue(engine);
    if place.is_over(&card, queue.as_ref()) {
        return told(format!("{name} has moved on in the meantime"));
    }
    // With a better text, a question does not look new. At another stop, it is another one.
    let before = locked.same(&card).filter(|before| before.stop == card.stop);
    if let Some(before) = before {
        card.asked_at = before.asked_at;
    }
    locked.tidy(|card| place.is_over(card, queue.as_ref()), now());
    locked.write(&card)?;
    let all = cards.all();
    let count = all.iter().filter(|card| place.has(card)).count();
    drop(locked);
    let cards = if count == 1 { "card is" } else { "cards are" };
    say(&format!(
        "card \"{}\" ({count} {cards} open {})",
        title(&card),
        place.in_words()
    ));
    Ok(())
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
    if wish.from.is_some() {
        return told(USAGE);
    }
    let locked = lock(engine, cards)?;
    let queue = queue(engine);
    let same = |other: &Card| other.name == name && other.goal.as_deref() == wish.goal;
    let others = || cards.all().into_iter().filter(same);
    // A question can be from before there was a queue here, or from a place to which nobody can go any more.
    let is_here = |other: &Card| other.dir.is_some() && other.dir == place.here;
    let card = locked.same(&place.card(name, wish.goal.is_some()));
    let card = card.or_else(|| others().find(|other| is_here(other) || place_is_gone(other)));
    let Some(card) = card else {
        let what = if wish.goal.is_some() { "about " } else { "" };
        let other = others().next().and_then(|other| other.home.or(other.dir));
        let other = other.map(|place| format!(". There is one in {place}"));
        return told(format!(
            "there is no open card {what}{name} {}{}",
            place.in_words(),
            other.unwrap_or_default()
        ));
    };
    locked.close(&card, now())?;
    locked.tidy(|card| place.is_over(card, queue.as_ref()), now());
    say(&format!("closed \"{}\"", title(&card)));
    Ok(())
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

/// Where a card belongs: to the queue that is found from here, or else to this directory
struct Place {
    home: Option<String>,
    dir: Option<String>,
    /// This directory, whether or not there is a queue
    here: Option<String>,
    called: String,
}

impl Place {
    fn of(engine: &Engine) -> Result<Place, Failure> {
        let settings = &engine.settings;
        let utf8 = |path: &Path| {
            let text = path.to_str().map(String::from);
            text.ok_or_else(|| format!("{} is not UTF-8", path.display()))
        };
        let here = settings.here.canonicalize();
        if engine.store.path.is_file() {
            let home = queues::home_of(settings);
            let home =
                home.map_err(|error| format!("cannot find {}: {error}", settings.home.display()))?;
            return Ok(Place {
                home: Some(utf8(&home)?),
                dir: None,
                here: here.ok().and_then(|here| utf8(&here).ok()),
                called: settings.project_name().into(),
            });
        }
        let here = here.map_err(|error| format!("cannot find the current directory: {error}"))?;
        let called = here.file_name().unwrap_or(here.as_os_str());
        let dir = Some(utf8(&here)?);
        Ok(Place {
            home: None,
            called: called.to_string_lossy().into_owned(),
            here: dir.clone(),
            dir,
        })
    }

    /// A card of this place without anything in it
    fn card(&self, name: &str, about_goal: bool) -> Card {
        let nothing = String::new;
        Card {
            name: name.into(),
            text: Text {
                title: nothing(),
                about: nothing(),
                decide: nothing(),
                recommend: nothing(),
                unsure: nothing(),
                blocks: None,
                more: Vec::new(),
            },
            goal: about_goal.then(|| name.into()),
            stop: None,
            commit: None,
            files: None,
            home: self.home.clone(),
            dir: self.dir.clone(),
            from: nothing(),
            by: None,
            asked_at: now(),
        }
    }

    fn has(&self, card: &Card) -> bool {
        card.home == self.home && card.dir == self.dir
    }

    /// Nobody knows this of another queue without its settings.
    fn is_over(&self, card: &Card, queue: Option<&Queue>) -> bool {
        let Some(queue) = queue.filter(|_| self.has(card)) else {
            return false;
        };
        card.fit(queue.goal(&card.name), None, None) == Fit::Over
    }

    fn in_words(&self) -> &'static str {
        match self.home {
            Some(_) => "in this queue",
            None => "in this directory",
        }
    }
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
    let Some(stop) = Stop::of(goal) else {
        return told(format!(
            "{id} is {}, so there is nothing to decide about it now. A card is about a goal that is at a gate or parked. For a question of your own: pefleet card NAME FILE",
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
