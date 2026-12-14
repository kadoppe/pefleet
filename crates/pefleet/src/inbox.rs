//! What `pefleet inbox` shows: everything that a person has to do or to decide, as one object for each queue, and one for
//! the cards that belong to none of them. The queues say what there is, and cards only say what it is about. So nothing is
//! missing because nobody has written a card.
//!
//! The objects are only for the view in `top/`. No command prints them, so none of their keys are promised.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use pefleet_kernel::cards::{self, Card, Fit, Stop};
use pefleet_kernel::json::text;
use pefleet_kernel::{Goal, Queue, Status, Time};
use serde_json::{Value, json};

use crate::cards::Cards;
use crate::engine::now;
use crate::settings::Settings;
use crate::state::{QueueFile, commands, diff, needs_person};
use crate::{daemon, facts, stop};

/// How long the answer of git about a branch is good enough, in seconds. The view is open all day.
const LOOK_AGAIN: i64 = 30;
/// How long a look waits for that answer. Without it, the list says that nobody knows.
const PATIENCE: Duration = Duration::from_secs(1);
/// The same for the first look, which is the only one without a terminal. It has to be over before the view gives up on it.
const FIRST_PATIENCE: Duration = Duration::from_millis(2500);
/// The most characters of the first line of a prompt. Some prompts are a single line.
const FIRST_LINE: usize = 200;

/// How the work of a goal is, as far as anybody can tell
struct Work {
    at: Time,
    tip: Option<String>,
    files: String,
}

/// What is known about the work of the goals with a card. Another thread finds it out, because git can take long, and the
/// list must not wait for that: a goal needs the person whether or not its card is still right.
#[derive(Default)]
struct Works {
    /// For each goal, the card for which somebody has looked, and what was found
    known: BTreeMap<String, (Card, Work)>,
    /// As long as a thread is at it
    answers: Option<Receiver<(Card, Work)>>,
    has_asked: bool,
}

impl Works {
    /// Bring this up to date for these goals, as far as it goes within a moment.
    fn learn(&mut self, settings: &Arc<Settings>, wanted: &[(&Goal, &Card)], now: Time) {
        let is_wanted = |card: &Card| wanted.iter().any(|(_, other)| *other == card);
        self.known.retain(|_, (card, _)| is_wanted(card));
        let mut patience = Duration::ZERO;
        if self.answers.is_none() {
            let is_old = |goal: &Goal| {
                let known = self.known.get(goal.id());
                known.is_none_or(|(_, work)| !(work.at..work.at + LOOK_AGAIN).contains(&now))
            };
            let due = wanted.iter().filter(|(goal, _)| is_old(goal));
            let due: Vec<(Goal, Card)> = due
                .map(|(goal, card)| ((*goal).clone(), (*card).clone()))
                .collect();
            if !due.is_empty() {
                self.answers = Some(ask(settings.clone(), due));
                patience = match self.has_asked {
                    true => PATIENCE,
                    false => FIRST_PATIENCE,
                };
                self.has_asked = true;
            }
        }
        let begun = Instant::now();
        while let Some(answers) = &self.answers {
            match answers.recv_timeout(patience.saturating_sub(begun.elapsed())) {
                Ok((card, work)) if is_wanted(&card) => {
                    self.known.insert(card.name.clone(), (card, work));
                }
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => self.answers = None,
            }
        }
    }
}

fn ask(settings: Arc<Settings>, due: Vec<(Goal, Card)>) -> Receiver<(Card, Work)> {
    let (to, answers) = mpsc::channel();
    let work = move || {
        for (goal, card) in due {
            let work = Work {
                tip: facts::hear_branch_tip(&settings, &goal).ok(),
                files: facts::artifacts(&settings, &goal),
                at: now(),
            };
            if to.send((card, work)).is_err() {
                return;
            }
        }
    };
    // Signals are for the thread that has the terminal.
    stop::without_signals(|| thread::spawn(work));
    answers
}

/// Looks at one queue again and again. The settings are those from the start, as for a daemon.
pub struct Watcher {
    settings: Arc<Settings>,
    /// The directory with its state, as the cards have it
    home: String,
    cards: Cards,
    queue: QueueFile,
    works: Works,
}

impl Watcher {
    pub fn new(settings: Settings, home: String, cards: Cards) -> Watcher {
        Watcher {
            queue: QueueFile::of(&settings),
            settings: Arc::new(settings),
            home,
            cards,
            works: Works::default(),
        }
    }

    /// How things are now. If the queue cannot be read, all of its cards stay, because nobody knows which are over.
    pub fn look(&mut self) -> Value {
        let (settings, now) = (&self.settings, now());
        let mut own = self.cards.all();
        own.retain(|card| card.home.as_ref() == Some(&self.home));
        let (problem, is_open, mut entries) = match self.queue.read() {
            Err(why) => {
                let about_goals = own.iter().filter(|card| card.goal.is_some());
                (Some(why.clone()), true, about_goals.map(alone).collect())
            }
            Ok(queue) => {
                let cards = own.iter().filter_map(|card| {
                    let goal = card.goal.as_deref()?;
                    Some((goal, card))
                });
                let cards: BTreeMap<&str, &Card> = cards.collect();
                let entries = of_queue(settings, queue, &cards, &mut self.works, now);
                let done = |goal: &Goal| matches!(goal.status(), Status::Done { .. });
                let is_open = !queue.goals().iter().all(done);
                (queue.check_usable().err(), is_open, entries)
            }
        };
        let questions = own.iter().filter(|card| card.goal.is_none());
        entries.extend(questions.map(alone));
        json!({
            "as_of": now,
            "queue": {"name": settings.project_name(), "home": self.home, "problem": problem},
            // Without open goals, nobody needs one.
            "no_daemon": is_open && daemon::running(&settings.home).is_none(),
            "entries": entries,
        })
    }
}

/// The goals of a queue that need a person, with their cards
fn of_queue(
    settings: &Arc<Settings>,
    queue: &Queue,
    cards: &BTreeMap<&str, &Card>,
    works: &mut Works,
    now: Time,
) -> Vec<Value> {
    let waits = queue.waits(&settings.kernel);
    // A card for an earlier stop says nothing about this one, and then nobody has to ask git.
    let wanted = queue.goals().iter().filter_map(|goal| {
        let card = cards.get(goal.id()).copied()?;
        (card.fit(Some(goal), None, None) != Fit::Over).then_some((goal, card))
    });
    let wanted: Vec<(&Goal, &Card)> = wanted.collect();
    works.learn(settings, &wanted, now);
    let mut entries = Vec::new();
    for goal in queue.goals() {
        let id = goal.id();
        let Some(needs) = needs_person(settings, queue, goal) else {
            continue;
        };
        // The worker asks something itself then, and gets its answer where it asks.
        let card = wanted.iter().find(|(other, _)| other.id() == id);
        let card = card.map(|(_, card)| *card);
        let card = card.filter(|_| needs["why"] != "dialog");
        let work = works.known.get(id).map(|(_, work)| work);
        let holds_up = waits.holds_up(id);
        let prompt = text(goal.get("prompt"));
        let mut lines = prompt
            .lines()
            .map(|line| line.trim_start_matches('#').trim());
        let first_line = lines.find(|line| !line.is_empty()).unwrap_or_default();
        let first_line: String = first_line.chars().take(FIRST_LINE).collect();
        let has_place = goal.text("pane").is_some() || goal.text("workspace").is_some();
        entries.push(json!({
            "name": id,
            "goal": id,
            "first_line": first_line,
            "can_have_card": Stop::of(goal).is_some() && needs["why"] != "dialog",
            "rank": cards::rank(goal, !holds_up.is_empty()),
            "since": needs["since"],
            "needs_person": needs,
            "holds_up": holds_up,
            "commands": commands(settings, queue, goal, &settings.kernel),
            "look": if has_place { facts::how_to_look(settings, goal) } else { None },
            "diff": diff(goal),
            "card": card,
            "fit": card.map(|card| {
                let tip = work.and_then(|work| work.tip.as_deref());
                card.fit(Some(goal), tip, work.map(|work| work.files.as_str()))
            }),
            // Has git said nothing about it?
            "unchecked": card.is_some() && work.is_none_or(|work| work.tip.is_none()),
        }));
    }
    entries
}

/// An entry that is known only from its card: a question that is about no goal, or a goal of which nobody knows how it is
fn alone(card: &Card) -> Value {
    let since = card.stop.as_ref().and_then(|stop| stop.since);
    json!({
        "name": card.name,
        "goal": card.goal,
        "place": card.home.as_ref().or(card.dir.as_ref()),
        "rank": cards::rank_of_question(card),
        "since": since.unwrap_or(card.asked_at),
        "needs_person": card.stop,
        "card": card,
        "fit": card.goal.is_none().then_some(Fit::Now),
    })
}

/// The cards that belong to none of the queues with these homes: those of directories without a queue, and of queues that
/// this view does not know
pub fn others(cards: &Cards, homes: &[String]) -> Value {
    let mut all = cards.all();
    all.retain(|card| card.home.as_ref().is_none_or(|home| !homes.contains(home)));
    let entries: Vec<Value> = all.iter().map(alone).collect();
    json!({"as_of": now(), "queue": null, "no_daemon": false, "entries": entries})
}
