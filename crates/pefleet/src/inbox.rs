//! What `pefleet inbox` shows: everything that a person has to do or to decide, as one object for each queue, and one for
//! the cards that belong to none of them. The queues say what there is, and cards only say what it is about. So nothing is
//! missing because nobody has written a card.
//!
//! A gate at which somebody else has the next move is there too, but has a rank of its own, so that the view can leave it
//! out and count it.
//!
//! What the person has answered stays in the list until an agent has said what came of it, and for a while after that.
//!
//! Only `inbox_view` consumes these objects. No command prints them, so none of their keys are promised.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use pefleet_kernel::cards::{self, Answer, Card, Fit, Kind, Stop};
use pefleet_kernel::follow::Turn;
use pefleet_kernel::json::text;
use pefleet_kernel::text::fmt_secs;
use pefleet_kernel::{Goal, OnErrand, Queue, Status, Time};
use serde_json::{Value, json};

use crate::cards::{Cards, counts, id, unresolved};
use crate::engine::now;
use crate::facts::At;
use crate::reviews::{self, How, Outlook, Review};
use crate::settings::Settings;
use crate::state::{QueueFile, commands, diff, in_words, next_move};
use crate::verdicts::{Does, Fate, Files, Own};
use crate::{daemon, facts, files, monitor, stop};

/// How long the answer of git about a branch is good enough, in seconds. The view is open all day.
const LOOK_AGAIN: i64 = 30;
/// How long a look waits for that answer. Without it, the list says that nobody knows.
const PATIENCE: Duration = Duration::from_secs(1);
/// The same for the first look, which is the only one without a terminal. It has to be over before the view gives up on it.
const FIRST_PATIENCE: Duration = Duration::from_millis(2500);

/// For how many seconds the person sees what came of an answer
const DONE: i64 = 86400;
/// The places in the list of what was answered, and of what came of it. The ranks of the kernel are before these.
const ANSWERED: u8 = 3;
const CLOSED: u8 = 4;
/// Those of gates at which the person has nothing to do now. The view leaves out what has one of these.
const FOR_OTHERS: u8 = 5;
const FOR_WORKER: u8 = 6;
const PAUSED: u8 = 7;

/// How the work of a goal is, as far as anybody can tell
struct Work {
    at: Time,
    tip: Option<String>,
    files: String,
    /// What there is to review, and whether the reviews that are open are about that
    outlook: Outlook,
}

/// The goal, what its work was looked up for, and how the work is
type Found = (String, About, Work);

#[derive(Clone, PartialEq)]
struct About {
    stop: String,
    reviews: Vec<(std::path::PathBuf, bool)>,
    watching: bool,
}

/// What is known about the work of the goals at a gate or with a card. Another thread finds it out, because git can take long, and the
/// list must not wait for that: a goal needs the person whether or not its card is still right.
#[derive(Default)]
struct Works {
    /// For each goal, what somebody has looked for, as [`about`] says it, and what was found
    known: BTreeMap<String, (About, Work)>,
    /// As long as a thread is at it
    answers: Option<Receiver<Found>>,
    has_asked: bool,
}

/// What somebody wants to know the work of a goal for: its card, or else its stop. An answer changes the card, but not its
/// `id`.
fn about(settings: &Settings, goal: &Goal, card: Option<&Card>) -> About {
    let stop = match card {
        Some(card) => id(card),
        None => format!("{} {}", goal.id(), json!(Stop::of(goal))),
    };
    let mut reviews = Vec::new();
    let mut watching = false;
    if !settings.review_tool().is_empty() || goal.needs_review(&settings.kernel) {
        for review in reviews::of_goal(settings, goal.id()) {
            if facts::is_stopped_at(goal, review.record.at()) {
                watching |= review.is_open && review.record.subject.is_change();
                reviews.push((review.dir, review.is_open));
            }
        }
    }
    About {
        stop,
        reviews,
        watching,
    }
}

impl Works {
    /// Bring this up to date for these goals, as far as it goes within a moment.
    fn learn(&mut self, settings: &Arc<Settings>, wanted: &[(&Goal, Option<&Card>)], now: Time) {
        let wanted: Vec<(&Goal, About)> = wanted
            .iter()
            .map(|(goal, card)| (*goal, about(settings, goal, *card)))
            .collect();
        let is_wanted = |card: &About| wanted.iter().any(|(_, other)| other == card);
        self.known.retain(|_, (card, _)| is_wanted(card));
        let mut patience = Duration::ZERO;
        if self.answers.is_none() {
            let is_old = |goal: &Goal| {
                let known = self.known.get(goal.id());
                known.is_none_or(|(key, work)| {
                    let interval = if key.watching { 5 } else { LOOK_AGAIN };
                    !(work.at..work.at + interval).contains(&now)
                })
            };
            let due = wanted.iter().filter(|(goal, _)| is_old(goal));
            let due: Vec<(Goal, About)> = due
                .map(|(goal, card)| ((*goal).clone(), card.clone()))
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
                Ok((goal, card, work)) if is_wanted(&card) => {
                    self.known.insert(goal, (card, work));
                }
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => self.answers = None,
            }
        }
    }
}

fn ask(settings: Arc<Settings>, due: Vec<(Goal, About)>) -> Receiver<Found> {
    let (to, answers) = mpsc::channel();
    let work = move || {
        for (goal, card) in due {
            let work = Work {
                // Before the look, so that a review that ends during it counts as a later one
                at: now(),
                tip: facts::hear_branch_tip(&settings, &goal).ok(),
                files: facts::artifacts(&settings, &goal),
                outlook: Outlook::of(&settings, &goal),
            };
            if to.send((goal.id().into(), card, work)).is_err() {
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
    pages: facts::login::Samples,
}

/// What this queue can verify without hearing from the operator.
fn recovery(
    settings: &Settings,
    queue: &Queue,
    own: &[Card],
    state: pefleet_kernel::monitor::State,
) -> Option<&'static str> {
    use monitor::AnswerPosition;
    use pefleet_kernel::monitor::{GRACE, State};

    let home = &settings.home;
    let Ok(cursor) = monitor::delivery::load(home) else {
        return Some("cursor");
    };
    let at_read = now();
    let overdue = |at: Time| queue.sleeps().awake(at.max(0), at_read) >= GRACE;
    // A daemon holding its lock may have stopped between observations.
    let gap = matches!(state, State::Alerted { .. })
        || matches!(state, State::Missing { since } if queue.has_unfinished_goals() && overdue(since));
    if let Some(offer) = &cursor.1.pending {
        if offer.at > at_read {
            return Some("cursor");
        }
        if overdue(offer.at) {
            return Some("overdue");
        }
        if gap {
            return Some("pending");
        }
    } else if gap && queue.has_unfinished_goals() {
        return Some("gap");
    }
    // A reply notice sent without a daemon does not establish collection.
    let mut warning = None;
    for card in own {
        if let Some(answer) = card.waiting_answer()
            && overdue(answer.at)
            && unresolved(card, Some(queue))
        {
            match monitor::answer_position(&cursor, &crate::cards::answer_key(card, answer)) {
                AnswerPosition::Committed => (),
                AnswerPosition::Offered => return Some("pending"),
                AnswerPosition::Neither => warning = Some("reply"),
            }
        }
    }
    warning
}

impl Watcher {
    pub fn new(settings: Arc<Settings>, home: String, cards: Cards) -> Watcher {
        Watcher {
            queue: QueueFile::of(&settings),
            settings,
            home,
            cards,
            works: Works::default(),
            pages: facts::login::Samples::default(),
        }
    }

    /// How things are now. If the queue cannot be read, all of its cards stay, because nobody knows which are over.
    pub fn look(&mut self) -> Value {
        let result = self.settings.check_home().and_then(|()| {
            let view = self.read();
            self.settings.check_home()?;
            Ok(view)
        });
        result.unwrap_or_else(|why| {
            json!({
                "as_of": now(),
                "queue": {"name": self.settings.project_name(), "home": self.home, "problem": why},
                "entries": [],
            })
        })
    }

    fn read(&mut self) -> Value {
        let (settings, now) = (&self.settings, now());
        let moment = crate::asleep::moment(now);
        let mut own = self.cards.all();
        own.retain(|card| card.home.as_ref() == Some(&self.home));
        let has_daemon = daemon::running(&settings.home).is_some();
        // Before the queue, so that a goal whose answer was applied meanwhile does not look as if it had none.
        let gates = Gates {
            home: &self.home,
            has_daemon,
            files: Files::of(&settings.verdicts),
            cards: &self.cards,
        };
        // The questions whose goal is over, and whether it has left the queue. Without the queue, nobody knows.
        let mut ended: BTreeMap<&str, bool> = BTreeMap::new();
        let read = self.queue.read();
        let mut warning = None;
        let mut monitored = false;
        let (problem, is_open, follower, mut entries) = match read {
            Err(why) => {
                let about_goals = own.iter().filter(|card| card.goal.is_some());
                (
                    Some(why.clone()),
                    true,
                    None,
                    about_goals.map(|card| alone(card, now)).collect(),
                )
            }
            Ok(queue) => {
                let queue = &facts::to_show(settings, queue);
                let cards = own.iter().filter_map(|card| {
                    let goal = card.goal.as_deref()?;
                    Some((goal, card))
                });
                let cards: BTreeMap<&str, &Card> = cards.collect();
                let mut entries =
                    of_queue(settings, queue, &cards, &mut self.works, &gates, moment);
                let pages = self
                    .pages
                    .scan(settings, queue, &self.cards, &own, |goal, card| {
                        self.works.known.get(goal.id()).is_some_and(|(key, work)| {
                            key.stop == id(card)
                                && work.tip.as_ref().is_some_and(|tip| {
                                    card.fit(Some(goal), Some(tip), Some(&work.files)) == Fit::Now
                                })
                        })
                    });
                for entry in &mut entries {
                    let name = entry["name"].as_str().unwrap_or_default();
                    if let Some(&page) = pages.get(name)
                        && let Some(card) = cards.get(name)
                        && entry["card"].is_object()
                    {
                        if page.failed() {
                            entry["prepare_login"] = settings
                                .command(&format!(
                                    "continue --prepare-login {} {name}",
                                    crate::cards::id(card)
                                ))
                                .into();
                        }
                        entry["login_status"] = page.message().into();
                        if page != facts::login::ResultOfCheck::Unchecked {
                            entry["login_url"] =
                                card.rest[pefleet_kernel::cards::login::KEY].clone();
                        }
                        entry["login_pending"] =
                            (page != facts::login::ResultOfCheck::Answered).into();
                    }
                }
                let left = cards.into_values().filter(|card| {
                    (card.answers.last().is_some_and(|last| counts(last, now))
                        || unresolved(card, Some(queue)))
                        && !entries
                            .iter()
                            .any(|entry| entry["card"]["name"] == *card.name)
                });
                let left = left.map(|card| {
                    let mut entry = alone(card, now);
                    entry["operator_reply"] = unresolved(card, Some(queue)).into();
                    // An older reply kept for recovery must not reopen
                    // an earlier stop for new decisions.
                    if card.answers.last().is_some_and(|last| !counts(last, now)) {
                        entry["rank"] = ANSWERED.into();
                        entry["keys"] = Value::Null;
                    }
                    let goal = queue.goal(&card.name);
                    // Also if this is false, the key says that it is not the entry of the goal itself.
                    entry["moved_on"] = (card.fit(goal, None, None) == Fit::Over).into();
                    entry["fit"] = json!(Fit::Now);
                    entry
                });
                let left: Vec<Value> = left.collect();
                entries.extend(left);
                let questions = own.iter().filter(|card| card.goal.is_none());
                let over = questions.filter_map(|card| {
                    let goal = card.about().and_then(|id| queue.goal(id));
                    let is_over = card.fit(goal, None, None) == Fit::Over;
                    is_over.then_some((&*card.name, goal.is_none()))
                });
                ended = over.collect();
                let done = |goal: &Goal| matches!(goal.status(), Status::Done { .. });
                let is_open = !queue.goals().iter().all(done);
                let follower = why_doubtful(settings, queue, &entries, moment);
                let problem = queue.check_usable().err();
                if problem.is_none() {
                    warning = match monitor::read(&settings.home) {
                        Ok(pefleet_kernel::monitor::State::Off) => None,
                        Err(_) => Some("state"),
                        Ok(state) => {
                            monitored = true;
                            recovery(settings, queue, &own, state)
                        }
                    };
                }
                (problem, is_open, follower, entries)
            }
        };
        let questions = own.iter().filter(|card| card.goal.is_none());
        entries.extend(questions.filter_map(|card| {
            let is_over = ended.contains_key(&*card.name);
            // Such a card goes with the next one that somebody writes. Until then, it must not ask for anything.
            if is_over && !card.answers.last().is_some_and(|last| counts(last, now)) {
                return None;
            }
            let mut entry = alone(card, now);
            if !is_over && selectable(card) {
                entry["selectable"] = true.into();
            }
            entry["with_is_over"] = is_over.into();
            // A goal that is done is still watched, until it is cleaned up.
            entry["with_is_gone"] = ended.get(&*card.name).copied().into();
            if let Some(to) = card.to.as_deref() {
                entry["reader"] = reader(settings, to, has_daemon);
            }
            Some(entry)
        }));
        let recovery = monitor::wake::recovery::description(&settings.home).unwrap_or_else(|_| {
            "Recovery unknown. Check queue access in the original chat.".into()
        });
        for entry in &mut entries {
            if entry["operator_reply"] == true {
                entry["reply_recovery"] = json!(recovery);
            }
            if monitored && entry["operator_reply"] == true {
                entry["monitored"] = true.into();
            }
            if let Some(card) = own.iter().find(|c| {
                (c.until().is_some() || c.park_report().is_some())
                    && entry["name"] == c.name
                    && entry["goal"] == json!(c.goal)
                    && entry["card"].is_object()
            }) && entry["fit"] != "changed"
                && card.goal.as_deref().is_none_or(|id| {
                    read.ok().and_then(|q| q.goal(id)).is_some_and(|g| {
                        (card.park_report().is_none()
                            || (crate::cards::answer_ref(card, settings).is_some()
                                && !reviews::park_review(settings, g)))
                            && matches!(
                                facts::fit_of(settings, g, Some(card.clone())),
                                Ok(facts::FoundCard::Fits)
                            )
                    })
                })
                && let Some(view) = card.view(
                    read.ok(),
                    &own,
                    now,
                    &settings.follow,
                    settings.kernel.watch_secs,
                )
            {
                if card.park_report().is_some() {
                    entry["rank"] = ANSWERED.into();
                    entry["answered"]["state"] = "taken".into();
                    entry["keys"] = json!({"text":true});
                    entry["park_follow_up"] = true.into();
                }
                show_wait(entry, view);
            }
        }
        let closed = self.cards.closed_since(now - DONE).into_iter();
        let closed = closed.filter(|(_, card)| card.home.as_ref() == Some(&self.home));
        entries.extend(closed.map(|(at, card)| over(&card, at)));
        entries.extend(
            crate::actions::reports(settings, now - DONE)
                .into_iter()
                .map(|(at, card)| over(&card, at)),
        );
        json!({
            "as_of": now,
            "queue": {"name": settings.project_name(), "home": self.home, "problem": problem},
            // Without open goals, nobody needs one.
            "no_daemon": is_open && !has_daemon,
            "follower": follower,
            "recovery": warning,
            "entries": entries,
        })
    }
}

/// What is known about a program that reads an answer itself: after how many seconds at most it looks again, and the command
/// that starts what it needs. Only the daemon calls extensions, and when any other program looks, only its owner knows.
fn reader(settings: &Settings, program: &str, has_daemon: bool) -> Value {
    let is_extension = files::find(settings, "extensions", program).is_some();
    let every = (settings.kernel.watch_secs).max(settings.tick.as_secs() as i64);
    json!({
        "every": is_extension.then_some(every),
        "start": (is_extension && !has_daemon).then(|| settings.command("start")),
    })
}

/// What is the same for all gates of a queue
struct Gates<'a> {
    home: &'a str,
    has_daemon: bool,
    files: Files<'a>,
    cards: &'a Cards,
}

impl Gates<'_> {
    /// What `needs_person` says about a goal at a gate, for one that needs nobody now, but has an answer to be applied
    fn still_answered(&self, goal: &Goal) -> Option<Value> {
        let Stop { gate, since, .. } = Stop::of(goal).filter(|stop| stop.gate.is_some())?;
        let (gate, since) = (gate?, since?);
        let at = At {
            goal: goal.id(),
            gate: &gate,
            since,
        };
        self.files.waiting(at)?;
        Some(
            json!({"why": "gate", "since": since, "text": null, "gate": gate, "commit": null,
            "quick_decision": goal.needs_quick_decision()}),
        )
    }
}

/// Why it may be wrong that somebody else has the next move: the follower is broken, or has not said it for long. What it
/// has said last stays, because it often cannot tell for a while.
fn why_doubtful(
    settings: &Settings,
    queue: &Queue,
    entries: &[Value],
    moment: pefleet_kernel::follow::Moment,
) -> Option<String> {
    let others = entries.iter().filter(|entry| {
        let rank = entry["rank"].as_u64().unwrap_or_default();
        rank >= FOR_OTHERS.into() || entry["next"]["next"] == "others"
    });
    // An errand is no word of the follower, and has no time here.
    let oldest = others.filter_map(|entry| {
        entry["next"]["at"].as_i64()?;
        let known = queue
            .goal(entry["goal"].as_str()?)?
            .next_move(&settings.kernel)?;
        (known.age(moment) > settings.kernel.watch_secs.saturating_mul(3)).then_some(known.at)
    });
    if let Some(why) = queue.follow_record().1 {
        return Some(format!("the follower is broken: {why}"));
    }
    let age = moment.wall.saturating_sub(oldest.min()?);
    Some(format!(
        "who has the next move is as of {} ago",
        fmt_secs(age)
    ))
}

/// Who has the next move at the gate, for the view. `null` if nobody has said it
fn next(settings: &Settings, goal: &Goal, is_elsewhere: bool) -> Value {
    let turn = goal.turn(&settings.kernel);
    if turn.is_some() && goal.has_repair() {
        return json!({"who": turn, "text": "Its worker is on an errand."});
    }
    let mut next = next_move(goal, &settings.kernel);
    if next.is_object() {
        next["who"] = json!(turn);
        if turn == Some(Turn::Worker) && !is_elsewhere {
            let said = text(&next["text"]);
            next["text"] = format!("{said}. Its worker could repair it, but is not at it").into();
        }
    }
    next
}

/// The goals of a queue that need a person, with their cards. Also the gates at which somebody else has the next move
fn of_queue(
    settings: &Arc<Settings>,
    queue: &Queue,
    cards: &BTreeMap<&str, &Card>,
    works: &mut Works,
    gates: &Gates,
    moment: pefleet_kernel::follow::Moment,
) -> Vec<Value> {
    let now = moment.wall;
    let waits = queue.waits(&settings.kernel);
    let wanted = queue.goals().iter().filter_map(|goal| {
        // A card for an earlier stop says nothing about this one, and neither does one for a gate to which the goal is
        // still on its way. Then nobody has to ask git.
        let card = cards.get(goal.id()).copied().filter(|card| {
            Stop::of(goal).is_some() && card.fit(Some(goal), None, None) != Fit::Over
        });
        // Whoever says yes at a gate has to know to what, and whoever can review a parked goal what there is.
        let is_gate = matches!(goal.status(), Status::Gate { .. });
        let can_review =
            matches!(goal.status(), Status::Park { .. }) && !settings.review_tool().is_empty();
        (card.is_some() || is_gate || can_review).then_some((goal, card))
    });
    let wanted: Vec<(&Goal, Option<&Card>)> = wanted.collect();
    works.learn(settings, &wanted, now);
    let mut entries = Vec::new();
    for goal in queue.goals() {
        let id = goal.id();
        let elsewhere = goal.waits_elsewhere(&settings.kernel, moment);
        let needs = goal.for_person().filter(|needs| {
            // If somebody else has the next move, also during an errand, so that nothing is missing in the count. During one
            // that only reads, the person still has to decide, and sees that something is on its way.
            needs.is_now()
                || elsewhere.is_some()
                || matches!(needs.errand, Some(OnErrand::Card | OnErrand::Question))
                || needs.errand == Some(OnErrand::Repair)
                    && !settings.review_tool().is_empty()
                    && reviews::of_goal(settings, id)
                        .iter()
                        .any(|r| r.is_open && facts::is_stopped_at(goal, r.record.at()))
        });
        let needs = needs.map(|needs| in_words(settings, queue, goal, &needs));
        // Also while a yes or no waits to be applied, so that the person can take it back
        let needs = needs.or_else(|| gates.still_answered(goal));
        let Some(needs) = needs else {
            continue;
        };
        let elsewhere = elsewhere.filter(|_| needs["why"] == "gate");
        // The worker asks something itself then, and gets its answer where it asks.
        let card = wanted.iter().find(|(other, _)| other.id() == id);
        let card = card.and_then(|(_, card)| *card);
        let card = card.filter(|_| needs["why"] != "dialog");
        let work = works.known.get(id).map(|(_, work)| work);
        let holds_up = waits.holds_up(id);
        // The prompt can contain private instructions even on the first line.
        let first_line = goal.text("purpose").unwrap_or_default();
        let has_place = goal.text("pane").is_some() || goal.text("workspace").is_some();
        let mut entry = json!({
            "name": id,
            "goal": id,
            "theme": goal.theme(),
            "first_line": first_line,
            "can_have_card": Stop::of(goal).is_some() && needs["why"] != "dialog" && elsewhere.is_none(),
            "rank": match elsewhere {
                _ if needs["paused_since"].is_number() => PAUSED,
                Some(Turn::Worker) => FOR_WORKER,
                Some(_) => FOR_OTHERS,
                None => cards::rank(goal, !holds_up.is_empty()),
            },
            "next": if needs["why"] == "gate" { next(settings, goal, elsewhere.is_some()) } else { Value::Null },
            "since": needs["since"],
            "needs_person": needs,
            "holds_up": holds_up,
            "direct": waits.directly_blocked(id),
            "held": goal.holds(settings.kernel.park_holds),
            "permission_timeout": goal.permission_timeout(),
            "can_return": goal.permission_approval().is_some(),
            "commands": commands(settings, queue, goal, &settings.kernel),
            "look": if has_place { facts::how_to_look(settings, goal) } else { None },
            "diff": diff(goal),
            "card": card,
            "card_errand": card_errand(settings, goal, gates.has_daemon),
            "fit": card.map(|card| {
                let tip = work.and_then(|work| work.tip.as_deref());
                card.fit(Some(goal), tip, work.map(|work| work.files.as_str()))
            }),
            // Has git said nothing about it?
            "unchecked": card.is_some() && work.is_none_or(|work| work.tip.is_none()),
        });
        // Where it is as long as nothing was answered. That can be among those that wait for somebody else.
        let rank = entry["rank"].clone();
        if goal.at_no_pr() {
            let request = goal.get("no_pr_request");
            let plan = &request["plan"];
            let work = plan["work"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|pair| {
                    let checks = pair[1]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|c| c.as_str().or_else(|| c["run"].as_str()).unwrap_or("?"))
                        .collect::<Vec<_>>();
                    format!("{} ({})", text(&pair[0]), checks.join(", "))
                })
                .collect::<Vec<_>>()
                .join(", ");
            let mut card = Value::Object(request["card"].as_object().cloned().unwrap_or_default());
            card["home"] = json!(gates.home);
            card["name"] = json!(id);
            card["goal"] = json!(id);
            card["from"] = json!(format!("worker of {id}"));
            let branch = text(&request["context"]["branch"]);
            let back = goal.step(goal.step_idx()).map(|step| step.name());
            card["title"] = json!("Finish without a PR?");
            card["decide"] = json!(format!(
                "Yes ends {id} on {branch} without a PR. Skip remaining work: {work}, {}. No sends it back. Check remote results yourself.\n{}",
                text(&plan["gate"]),
                text(&card["decide"])
            ));
            entry["card"] = card;
            entry["unchecked"] = false.into();
            entry["no_pr"] = request.clone();
            entry["files"] = request["revision"].clone();
            entry["fit"] = Value::Null;
            entry["can_have_card"] = false.into();
            entry["commit"] = request["evidence"]["commit"].clone();
            entry["keys"] = json!({"yes":true,"no":true});
            entry["verdict"] = json!({"home":gates.home,"gate":goal.step_name(),"since":goal.get("gate_since"),"back_to":back});
            entries.push(entry);
            continue;
        }
        if let Some(card) = card {
            add_answer(&mut entry, card, now);
            if card.park_report().is_some() {
                // Only a verified follow-up may lower the original priority.
                entry["rank"] = rank.clone();
            }
        }
        if entry["needs_person"]["why"] == "gate" {
            entry["question"] = question(settings, goal, gates.has_daemon);
            let talk = gates.cards.talk(gates.home, goal).ok().flatten();
            entry["talk"] = json!(talk.map(|talk| talk.said).unwrap_or_default());
            add_verdict(&mut entry, settings, goal, work, gates, rank);
            if entry["keys"]["yes"] == true
                && entry["rank"] != ANSWERED
                && elsewhere.is_none()
                && let Some(tip) = entry["commit"].as_str()
                && queue.can_review_whole_issue(id, tip)
            {
                entry["issue_scope"] = json!({
                    "url": goal.get("from")["url"],
                    "command": settings.command(&format!("approve {id} --whole-issue")),
                });
            }
        } else if entry["needs_person"]["why"] == "park" && !settings.review_tool().is_empty() {
            add_parked(&mut entry, settings, goal, work, gates.home);
        }
        if let Some(card) = card {
            if let Some(work) = work
                && let Some(tip) = work.tip.as_deref()
            {
                crate::actions::show(settings, goal, card, tip, &work.files, &mut entry);
            } else {
                entry["land_unavailable"] = "Cannot verify the current commit.".into();
            }
            if !gates.has_daemon && entry["keys"]["land"] == true {
                entry["keys"]["land"] = false.into();
                entry["land"] = Value::Null;
                entry["land_unavailable"] = "Start the daemon for local landing.".into();
            }
        }
        entries.push(entry);
    }
    entries
}

/// What has become of the card that somebody has asked the worker for. `null` if nobody has
fn card_errand(settings: &Settings, goal: &Goal, has_daemon: bool) -> Value {
    if goal.writes_card() {
        let state = match goal.errand_launching() {
            true => "starting",
            false => "writing",
        };
        return json!({"state": state, "since": goal.get("errand")["at"]});
    }
    if let Some(at) = goal.card_wished() {
        let start = (!has_daemon).then(|| settings.command("start"));
        return json!({"state": "asked", "since": at, "start": start});
    }
    match goal.card_failure() {
        Some((at, why)) => json!({"state": "failed", "since": at, "why": why}),
        None => Value::Null,
    }
}

/// How it is with the question that has no answer yet, or that has got none. `null` without one
fn question(settings: &Settings, goal: &Goal, has_daemon: bool) -> Value {
    let Some(text) = goal.question() else {
        return Value::Null;
    };
    if goal.answers_question() {
        let state = match goal.errand_launching() {
            true => "starting",
            false => "answering",
        };
        return json!({"state": state, "text": text, "since": goal.get("errand")["at"], "errand": goal.get("errand")["key"]});
    }
    if let Some(at) = goal.question_wished() {
        let start = (!has_daemon).then(|| settings.command("start"));
        return json!({"state": "asked", "text": text, "since": at, "start": start});
    }
    match goal.question_failure() {
        Some((at, why)) => json!({"state": "failed", "text": text, "since": at, "why": why}),
        None => Value::Null,
    }
}

/// An entry that is known only from its card: a question that is about no goal, or a goal of which nobody knows how it is
fn alone(card: &Card, now: Time) -> Value {
    let since = card.stop.as_ref().and_then(|stop| stop.since);
    let mut entry = json!({
        "name": card.name,
        "goal": card.goal,
        "place": card.home.as_ref().or(card.dir.as_ref()),
        "rank": cards::rank_of_question(card),
        "since": since.unwrap_or(card.asked_at),
        "needs_person": card.stop,
        "card": card,
        "fit": card.goal.is_none().then_some(Fit::Now),
    });
    add_answer(&mut entry, card, now);
    entry
}

/// What the person can answer to a card, and what they have answered
fn add_answer(entry: &mut Value, card: &Card, now: Time) {
    entry["id"] = id(card).into();
    let last = card.answers.last();
    let is_waiting = card.waiting_answer().is_some();
    let is_open = last.is_none_or(|last| !counts(last, now));
    let fits = |answer, option| {
        let answer = Answer {
            answer,
            option,
            text: "any".into(),
            at: now,
            via: String::new(),
            taken_at: None,
            taken_by: None,
            rest: Default::default(),
        };
        card.may_answer(&answer).is_ok()
    };
    let options = match is_open && fits(Kind::Option, Some(1)) {
        true => &card.text.options[..],
        false => &[],
    };
    entry["keys"] = json!({
        "yes": is_open && fits(Kind::Yes, None),
        "no": is_open && fits(Kind::No, None),
        "options": options,
        // The number of the option that a yes stands for
        "yes_is": card.text.yes.filter(|yes| (1..=options.len()).contains(yes)),
        "text": fits(Kind::Text, None),
        "back": is_waiting,
    });
    let Some(last) = last else { return };
    entry["operator_reply"] = unresolved(card, None).into();
    let state = match last.taken_at {
        None => "waiting",
        Some(_) if is_open => "forgotten",
        Some(_) => "taken",
    };
    entry["answered"] = json!({"state": state, "given": given(last), "taken_at": last.taken_at});
    entry["answered"]["report"] = reports(card);
    if !is_open
        || (entry["operator_reply"] == true
            && entry["rank"]
                .as_u64()
                .is_some_and(|rank| rank >= FOR_OTHERS.into()))
    {
        entry["rank"] = ANSWERED.into();
        entry["since"] = last.at.into();
    }
}

/// Whether the person can say yes or no to a goal at a gate, for which work, and what has become of that. This goes to
/// pefleet and not to an agent, so it has nothing to do with what is in the card. `rank` is where it is without an answer.
fn add_verdict(
    entry: &mut Value,
    settings: &Settings,
    goal: &Goal,
    work: Option<&Work>,
    gates: &Gates,
    rank: Value,
) {
    let gate = goal.step_name();
    let since = Stop::of(goal).and_then(|stop| stop.since);
    let tip = work.and_then(|work| work.tip.as_deref());
    let approve = settings.command(&format!("approve {}", goal.id()));
    let missing = match (work, tip) {
        (Some(work), Some(tip)) => work.outlook.missing(settings, goal, tip),
        _ => None,
    };
    let mut review_first = None;
    let retry = missing
        .as_ref()
        .is_some_and(|(m, can)| *can && matches!(m.state, pefleet_kernel::review::State::Again));
    let not_yes = match tip {
        _ if goal.writes_card() => Some(
            "Its worker is on the errand for the card. You can say yes when that has ended.".into(),
        ),
        _ if goal.answers_question() => {
            Some("Its worker is answering a question. You can say yes when that has ended.".into())
        }
        _ if since.is_none() => Some(format!(
            "Nobody knows since when it waits, so this works only with: {approve}"
        )),
        _ if goal.has_errand() => Some("Wait for the errand to end before approving.".into()),
        None => Some("git has not answered, so nobody knows which work this is about.".into()),
        Some("") if goal.text("branch").is_some() => Some(format!(
            "git does not find its branch, so there is no commit to approve. If that is right: {approve}"
        )),
        _ if let Some((missing, can_open)) = missing => {
            review_first = Some(can_open);
            Some(format!("{}.", missing.text))
        }
        _ if entry["fit"] == json!(Fit::Changed) => Some(format!(
            "The work has changed since the card was written. Ask for a new card, or read the work and use: {approve}"
        )),
        _ => None,
    };
    let back_to = goal.agent_idxs_before(goal.step_idx()).pop();
    let back_to = back_to.and_then(|at| goal.step(at)).map(|step| step.name());
    let not_no = match (since, &back_to) {
        (None, _) => Some("Nobody knows since when it waits, so this works only with a command."),
        (_, None) => Some("There is no step before this gate that could do it again."),
        _ => None,
    };
    let not_ask = match since {
        None => Some("Nobody knows since when it waits, so this works only with a command."),
        _ if settings.kernel.max_errands == 0 => {
            Some("PEFLEET_MAX_ERRANDS is 0, so no worker gets an errand.")
        }
        _ if goal.answers_question() || goal.question_wished().is_some() => {
            Some("Its worker has another question to answer first.")
        }
        _ => None,
    };
    if !entry["keys"].is_object() {
        entry["keys"] =
            json!({"yes": false, "no": false, "options": [], "text": false, "back": false});
    }
    let at = since.map(|since| At {
        goal: goal.id(),
        gate: &gate,
        since,
    });
    let waiting = at.and_then(|at| gates.files.waiting(at));
    entry["keys"]["yes"] = (waiting.is_none() && not_yes.is_none()).into();
    entry["keys"]["no"] = (waiting.is_none() && not_no.is_none()).into();
    entry["keys"]["ask"] = (waiting.is_none() && not_ask.is_none()).into();
    let asks = goal
        .cur_step()
        .is_some_and(|gate| goal.stops_for_questions(&gate));
    if asks {
        // A text is the answer to what the worker asks, so it goes there, and not to an agent.
        entry["keys"]["text"] = entry["keys"]["no"].clone();
    }
    entry["commit"] = tip.into();
    entry["files"] = work.map(|work| work.files.as_str()).into();
    entry["verdict"] = json!({
        "home": gates.home,
        "gate": gate,
        // The key stays available to explain a refusal. Only recommend
        // it when a daemon can receive the verdict and no errand blocks it.
        "can_receive": gates.has_daemon && !goal.has_errand(),
        "asks": asks,
        "since": since,
        "next": goal.step(goal.step_idx() + 1).map(|step| step.name()),
        "back_to": back_to,
        "not_yes": not_yes,
        // Not `null` if only a finished review is missing. `true` if a yes opens it
        "review_first": review_first,
        "not_no": not_no,
        "not_ask": not_ask,
    });
    if let Some(at) = at
        && !settings.review_tool().is_empty()
    {
        // After a question, the person still has to decide, and can review for that.
        let answer = waiting.as_ref().map(|(own, _)| own);
        let answer = answer.filter(|own| own.does != Does::Asks);
        entry["review"] = review(settings, at, work.map(|work| &work.outlook), answer);
        if retry
            && waiting.is_none()
            && let Some(tip) = tip
            && let Some(source) =
                reviews::comparison::candidate(&reviews::of_stop(settings, at), goal, tip)
        {
            entry["comparison"] = source;
        }
        entry["review"]["stop"] = json!({"home": gates.home, "gate": at.gate, "since": at.since});
    }
    if let Some((own, fate)) = waiting {
        let can_go_back = fate == Fate::Waiting;
        let start = (!gates.has_daemon).then(|| settings.command("start"));
        entry["keys"]["back"] = can_go_back.into();
        // After a question, the person still has to decide.
        if own.does != Does::Asks {
            entry["rank"] = ANSWERED.into();
            entry["since"] = own.at.into();
        }
        entry["answered"] = json!({
            "state": if can_go_back { "to_apply" } else { "applying" },
            "given": given_at_gate(&own),
            "start": start,
        });
    } else if let Some((own, Fate::Ignored(why))) = at.and_then(|at| gates.files.ignored(at))
        && !(own.does == Does::Asks && was_asked(entry, &own.text))
    {
        // It needs the person again, also if an agent has an answer for later.
        let answered = entry["answered"]["given"]["at"].as_i64();
        if answered.is_none_or(|at| at <= own.at) {
            entry["rank"] = rank;
            entry["since"] = since.into();
        }
        entry["refused"] = json!({"given": given_at_gate(&own), "why": why});
    }
}

/// Whether the person can open the change of a parked goal in their review tool, and what has become of that. Once they have
/// opened one there, a yes accepts the goal and a no sends it back with the comments, at once. Before that, a card has the
/// keys, as for every parked goal.
fn add_parked(
    entry: &mut Value,
    settings: &Settings,
    goal: &Goal,
    work: Option<&Work>,
    home: &str,
) {
    let (gate, since) = (goal.step_name(), Stop::of(goal).and_then(|stop| stop.since));
    let Some(since) = since else { return };
    let at = At {
        goal: goal.id(),
        gate: &gate,
        since,
    };
    entry["review"] = review(settings, at, work.map(|work| &work.outlook), None);
    entry["review"]["stop"] = json!({"home": home, "gate": gate, "since": since});
    // A review can still be read, but a wait is not a request to accept the work.
    if entry["card"]["wait_only"] == true {
        return;
    }
    // Only once the person has finished one. A tool that did not start, or a review that was ended, says nothing.
    let all = reviews::of_stop(settings, at);
    if !all
        .iter()
        .any(|it| it.ended(How::Comments) || it.ended(How::Nothing))
    {
        return;
    }
    let tip = work.and_then(|work| work.tip.as_deref());
    let accept = settings.command(&format!("accept {}", goal.id()));
    let not_yes = match tip {
        None => Some("git has not answered, so nobody knows which work this is about.".into()),
        Some("") => Some(format!(
            "git does not find its branch, so nobody knows which work this is about. If that is right: {accept}"
        )),
        _ => None,
    };
    let back_to = goal
        .sent_back_to()
        .and_then(|at| goal.step(at))
        .map(|step| step.name());
    let not_no = back_to
        .is_none()
        .then_some("There is no work step that could do it again.");
    if !entry["keys"].is_object() {
        entry["keys"] =
            json!({"yes": false, "no": false, "options": [], "text": false, "back": false});
    }
    entry["keys"]["yes"] = not_yes.is_none().into();
    entry["keys"]["no"] = not_no.is_none().into();
    // After review y belongs to accept. Number keys still answer the card.
    entry["keys"]["yes_is"] = Value::Null;
    entry["keys"]["ask"] = false.into();
    entry["commit"] = tip.into();
    entry["files"] = work.map(|work| work.files.as_str()).into();
    entry["verdict"] = json!({
        "home": home,
        "gate": gate,
        "parked": true,
        "asks": false,
        "since": since,
        "next": goal.step(goal.step_idx() + 1).map(|step| step.name()),
        "back_to": back_to,
        "not_yes": not_yes,
        "review_first": null,
        "not_no": not_no,
        "not_ask": "It is parked, so its worker gets no errand.",
    });
}

/// Whether the person can open the goal in their review tool, and what has become of the reviews that were opened at this stop.
/// Once the stop has an answer, only those matter that are still open, and comments that are not in the answer.
fn review(settings: &Settings, at: At, outlook: Option<&Outlook>, answer: Option<&Own>) -> Value {
    let mut all = reviews::of_stop(settings, at);
    if let Some(own) = answer {
        let is_missing = |review: &Review| {
            let ended = review.record.ended.as_ref();
            ended.is_some_and(|ended| {
                ended.how == How::Comments && (own.reviewed.is_none() || ended.at > own.at)
            })
        };
        all.retain(|review| review.is_open || is_missing(review));
    }
    let wait = reviews::with_comments(&all);
    let one = |review: &&Review| {
        let record = &review.record;
        let state = match record.ended.as_ref().map(|ended| ended.how) {
            _ if review.is_open => "open",
            Some(How::Comments) => "comments",
            Some(How::Nothing) => "nothing",
            _ => "broken",
        };
        let (address, trouble) = match review.address() {
            Ok(address) => (address, None),
            Err(why) => (None, Some(why)),
        };
        let ended = record.ended.as_ref();
        json!({
            "tool": record.tool,
            "terminal": record.terminal,
            "part": record.subject.part,
            "commit": record.subject.short(),
            "state": state,
            "has_moved": outlook.and_then(|outlook| outlook.has_moved_since(review)),
            "address": address,
            "trouble": trouble,
            "errors": review.errors(),
            "since": ended.map_or(record.started_at, |ended| ended.at),
            "why": ended.map(|ended| &ended.why),
            "how_much": (state == "comments").then(|| reviews::how_much(&[*review])),
        })
    };
    let list: Vec<Value> = reviews::to_show(&all).iter().map(one).collect();
    let has_something = outlook.is_some_and(|outlook| outlook.offers);
    json!({
        "offers": answer.is_none() && (has_something || !list.is_empty()),
        "tool": reviews::tool_name(settings),
        "command": settings.command(&format!("review {}", at.goal)),
        "is_answered": answer.is_some(),
        // What goes along with the next no
        "waits": (!wait.is_empty()).then(|| reviews::how_much(&wait)),
        "list": list,
    })
}

/// Was the worker asked the same at this stop all the same? Then nobody has to hear that it did not count. Times would not
/// tell, because another question can have come in between, and the person has to hear of that.
fn was_asked(entry: &Value, text: &str) -> bool {
    let is_it = |asked: &Value| {
        asked
            .as_str()
            .is_some_and(|asked| asked.trim() == text.trim())
    };
    let said = entry["talk"].as_array().into_iter().flatten();
    is_it(&entry["question"]["text"]) || said.into_iter().any(|said| is_it(&said["question"]))
}

/// An answer at a gate as the view has it, like [`given`]. A question is no kind of answer to a card.
pub fn given_at_gate(own: &Own) -> Value {
    let answer = match own.does {
        Does::Approves => json!(Kind::Yes),
        Does::Answers => json!(Kind::Text),
        Does::Rejects => json!(Kind::No),
        Does::Asks => "ask".into(),
    };
    let mut given =
        json!({"answer": answer, "option": null, "text": own.text, "at": own.at, "via": ""});
    if let Some(reviewed) = &own.reviewed {
        given["review"] = reviewed.as_str().into();
        given["tool"] = own.tool.as_deref().into();
    }
    given
}

/// An answer as the view has it. It remembers those that it has taken itself, and compares them with this.
pub fn given(answer: &Answer) -> Value {
    json!({"answer": answer.answer, "option": answer.option, "text": answer.text, "at": answer.at, "via": answer.via})
}

fn reports(card: &Card) -> Value {
    let mut reports = Vec::new();
    for (i, answer) in card.answers.iter().enumerate() {
        if let Some(text) = answer.follow_up().and_then(|r| r["report"].as_str()) {
            if i + 1 < card.answers.len() {
                reports.push(format!("Earlier reply: {text}"))
            } else {
                reports.push(text.to_owned())
            }
        }
    }
    reports.extend(card.report.clone());
    if reports.is_empty() {
        Value::Null
    } else {
        reports.join("\n").into()
    }
}

/// A card that was closed with a report
fn over(card: &Card, at: Time) -> Value {
    let mut entry = alone(card, at);
    entry["operator_reply"] = false.into();
    entry["rank"] = CLOSED.into();
    entry["since"] = at.into();
    entry["closed_at"] = at.into();
    entry["fit"] = json!(Fit::Now);
    entry["keys"] = Value::Null;
    entry["answered"] = json!({"state": "closed", "given": card.answers.last().map(given), "report": reports(card)});
    entry
}

/// The cards that belong to none of the queues with these homes: those of directories without a queue, and of queues that
/// this view does not know
pub fn others(cards: &Cards, homes: &[String]) -> Value {
    let mut all = cards.all();
    all.retain(|card| card.home.as_ref().is_none_or(|home| !homes.contains(home)));
    let now = now();
    let mut entries: Vec<Value> = all.iter().map(|card| alone(card, now)).collect();
    for (entry, card) in entries.iter_mut().zip(&all) {
        if let Some(view) = card.view(None, &all, now, "", 0) {
            show_wait(entry, view);
        }
    }
    let mut closed = cards.closed_since(now - DONE);
    closed.retain(|(_, card)| card.home.as_ref().is_none_or(|home| !homes.contains(home)));
    entries.extend(closed.iter().map(|(at, card)| over(card, *at)));
    json!({"as_of": now, "queue": null, "no_daemon": false, "entries": entries})
}

pub fn selectable(card: &Card) -> bool {
    card.to.as_deref() == Some("github/comments")
        && card.with.is_some()
        && card.home.is_some()
        && card.goal.is_none()
        && card.answers.is_empty()
        && card.report.is_none()
}

fn show_wait(entry: &mut Value, view: pefleet_kernel::cards::until::View) {
    use pefleet_kernel::cards::until::Move;
    if view.disposition == Move::Deferred {
        entry["rank"] = json!(FOR_OTHERS);
        entry["next"] = json!({"text":view.reason,"next":"others"});
    }
    entry["condition"] = json!(view);
}
