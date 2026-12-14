//! What `pefleet inbox` shows: everything that a person has to do or to decide, as one object for each queue, and one for
//! the cards that belong to none of them. The queues say what there is, and cards only say what it is about. So nothing is
//! missing because nobody has written a card.
//!
//! The objects are only for the view in `top/`. No command prints them, so none of their keys are promised.

use std::collections::BTreeMap;

use pefleet_kernel::cards::{self, Card, Fit, Stop};
use pefleet_kernel::json::text;
use pefleet_kernel::{Goal, Queue, Status, Time};
use serde_json::{Value, json};

use crate::cards::Cards;
use crate::engine::now;
use crate::settings::Settings;
use crate::state::{QueueFile, commands, diff, needs_person};
use crate::{daemon, facts};

/// How long the answer of git about a branch is good enough, in seconds. The view is open all day.
const LOOK_AGAIN: i64 = 30;

/// How the work of a goal is, as far as anybody can tell
struct Work {
    at: Time,
    tip: Option<String>,
    files: String,
}

/// Looks at one queue again and again. The settings are those from the start, as for a daemon.
pub struct Watcher {
    settings: Settings,
    /// The directory with its state, as the cards have it
    home: String,
    cards: Cards,
    queue: QueueFile,
    /// For each goal with a card, the card for which somebody has looked, and what was found
    work: BTreeMap<String, (Card, Work)>,
}

impl Watcher {
    pub fn new(settings: Settings, home: String, cards: Cards) -> Watcher {
        Watcher {
            queue: QueueFile::of(&settings),
            settings,
            home,
            cards,
            work: BTreeMap::new(),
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
                let entries = of_queue(settings, queue, &cards, &mut self.work, now);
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
    settings: &Settings,
    queue: &Queue,
    cards: &BTreeMap<&str, &Card>,
    known: &mut BTreeMap<String, (Card, Work)>,
    now: Time,
) -> Vec<Value> {
    let waits = queue.waits(&settings.kernel);
    let mut before = std::mem::take(known);
    let mut entries = Vec::new();
    for goal in queue.goals() {
        let id = goal.id();
        // A card for an earlier stop says nothing about this one, and then nobody has to ask git.
        let card = cards.get(id).copied();
        let card = card.filter(|card| card.fit(Some(goal), None, None) != Fit::Over);
        let fit = card.map(|card| {
            let recent = before.remove(id).filter(|(then, work)| {
                then == card && (work.at..work.at + LOOK_AGAIN).contains(&now)
            });
            let work = recent.map_or_else(
                || Work {
                    at: now,
                    tip: facts::hear_branch_tip(settings, goal).ok(),
                    files: facts::artifacts(settings, goal),
                },
                |(_, work)| work,
            );
            let fit = card.fit(Some(goal), work.tip.as_deref(), Some(&work.files));
            known.insert(id.into(), (card.clone(), work));
            fit
        });
        let Some(needs) = needs_person(settings, queue, goal) else {
            continue;
        };
        // The worker asks something itself then, and gets its answer where it asks.
        let card = card.filter(|_| needs["why"] != "dialog");
        let holds_up = waits.holds_up(id);
        let prompt = text(goal.get("prompt"));
        let mut lines = prompt
            .lines()
            .map(|line| line.trim_start_matches('#').trim());
        let has_place = goal.text("pane").is_some() || goal.text("workspace").is_some();
        entries.push(json!({
            "name": id,
            "goal": id,
            "first_line": lines.find(|line| !line.is_empty()),
            "can_have_card": Stop::of(goal).is_some() && needs["why"] != "dialog",
            "rank": cards::rank(goal, !holds_up.is_empty()),
            "since": needs["since"],
            "needs_person": needs,
            "holds_up": holds_up,
            "commands": commands(settings, queue, goal, &settings.kernel),
            "look": if has_place { facts::how_to_look(settings, goal) } else { None },
            "diff": diff(goal),
            "card": card,
            "fit": fit,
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
