//! `pefleet wait`: end as soon as there is something that a person or their agent has to know.
//!
//! Most events come from the log. Crashes, warnings, refused verdicts and the end of `run` are nowhere
//! else, and a goal that has left its gate again is not at it any more in the queue. Only the kind,
//! the goal and a few fixed words after them count. The rest is passed on as it is. docs/PATTERN.md has more on this.
//!
//! The log can identify commands of the caller to omit. Applied inbox results come from the queue
//! independently of those lines, so a follow receipt covers every linked decision.
//!
//! Answers of the person to cards are not in the log. They are looked up in the cards themselves, where each one knows
//! whether an agent has taken it. This never prints what an answer says: only `card --take` does, and uses it up.
//!
//! If nobody has called this for long, most of what is in the log since then is over. The queue says then what still
//! matters, as at the first call, and of the log only that is told which the queue does not have.
//!
//! It changes neither the queue nor the log, and only takes the queue lock for subscription checkpoints. Its own file says how far it has
//! read. While it waits, it holds another file, so that a command can tell an agent that nobody does: after its context
//! was compacted, an agent may not know that it has to call this again.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant};

use pefleet_kernel::cards::Card;
use pefleet_kernel::follow::{Next, Turn};
use pefleet_kernel::text::{
    AT_DIALOG, FOLLOWER_BROKEN, NO_ANSWER, NO_CARD, QUICK_DECISION, SHORT_OF_SPACE, fmt_secs,
    one_line,
};
use pefleet_kernel::{Config, ForWhat, Goal, Queue, Status, Time};
use serde_json::{Value, json};

use crate::cards::{self, Cards, Place};
use crate::daemon;
use crate::engine::{ASKED_BY, Engine, Failure, complain, local_time, now, seconds};
use crate::files;
use crate::flock;
use crate::monitor::{
    self, WAITING,
    delivery::{self, Delivery, Offer, Position},
};
use pefleet_kernel::monitor::State;

mod subscription;

const OURS: &str = env!("CARGO_PKG_VERSION");
/// Without this, the first call looks as if `wait` always printed all of that and ended.
const FIRST: &str = "This was the first call, so it shows what waits already. From now on, wait ends only when something new happens.";
/// What an entry says about a goal that somebody has taken over at such a gate
const ADOPTED_QUICK: &str = " (gate, quick decision)";
const PAUSE: Duration = Duration::from_secs(1);
/// So many rounds without a daemon are more than a restart, but at most this long
const ROUNDS_GONE: u32 = 3;
const GONE_AT_MOST: Duration = Duration::from_secs(60);
/// How long an answer is left to the session that has asked, in seconds. If that one is gone, somebody else has to hear of
/// it.
const FOR_AUTHOR: Time = 120;
/// After how many seconds an answer is told again that nobody has taken. Without a pause, each call would end at once.
const TELL_AGAIN: Time = 600;
/// Are there more events than this, and is the oldest older than this many seconds? Then nobody has called this for long,
/// and most of it is over. Each alone would be wrong: a busy hour can have many, and a few cost nothing after a week.
const MANY: usize = 20;
const LONG_AGO: Time = 24 * 60 * 60;

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Text,
    Json,
    Follow,
    Foreground(u128),
    Watch,
    Bound(u128),
    Continuous(u128),
}

impl Mode {
    fn follows(self) -> bool {
        matches!(
            self,
            Self::Follow | Self::Foreground(_) | Self::Watch | Self::Bound(_) | Self::Continuous(_)
        )
    }
}

/// Wait for something new and print it. With a limit, say after that time that there was nothing.
pub fn wait(engine: &Engine, limit: Option<Duration>, mode: Mode) -> Result<(), Failure> {
    let follow = mode.follows();
    let home = &engine.settings.home;
    let _waiting =
        flock::reader(&home.join(WAITING), follow).map_err(|e| format!("cannot listen: {e}"))?;
    let mode = if let Some(epoch) = monitor::wake::recovery::foreground(engine)? {
        if mode != Mode::Follow || limit.is_none() {
            return Err("Use a bounded wait --follow --json in the original chat"
                .to_string()
                .into());
        }
        Mode::Foreground(u128::from_str_radix(&epoch, 16).map_err(|e| e.to_string())?)
    } else {
        mode
    };
    if monitor::wake::exclusive(engine)? {
        return Err("Continuous watch owns collection. Check monitor inspect"
            .to_string()
            .into());
    }
    listen(engine, limit, mode)
}

pub fn bound(engine: &Engine, args: &[&str]) -> Result<(), Failure> {
    let _waiting = flock::reader(&engine.settings.home.join(WAITING), true)
        .map_err(|e| format!("cannot listen: {e}"))?;
    let (run, _guard, ready, continuous) = monitor::wake::begin(engine, args)?;
    if ready {
        writeln!(std::io::stdout(), "pefleet ready {run:032x}").map_err(|e| e.to_string())?;
    }
    let result = listen(
        engine,
        None,
        if continuous {
            Mode::Continuous(run)
        } else {
            Mode::Bound(run)
        },
    );
    if continuous && result.is_err() {
        monitor::wake::overdue(engine)?;
    }
    result
}

fn listen(engine: &Engine, limit: Option<Duration>, mode: Mode) -> Result<(), Failure> {
    let home = &engine.settings.home;
    let follow = mode.follows();
    loop {
        if let Mode::Bound(run) | Mode::Continuous(run) = mode {
            monitor::wake::check(engine, run)?;
        }
        let (known, delivery) = delivery::load(home)?;
        if delivery.pending.is_some() && !follow {
            return Err("Uncollected batch. Check monitor status and recover with wait --follow --json --timeout-min 0".to_string().into());
        }
        if follow
            && monitor::read(home)? == State::Off
            && !(limit.is_some() && delivery.pending.is_some())
        {
            return Err("Continuous delivery needs monitor on".to_string().into());
        }
        if let Some(offer) = delivery.pending {
            subscription::send(engine, &offer, limit.is_some(), mode)?;
        } else {
            scan(engine, limit, mode, known, delivery)?;
        }
        if !follow || limit.is_some() || monitor::read(home)? == State::Off {
            return Ok(());
        }
    }
}

fn scan(
    engine: &Engine,
    limit: Option<Duration>,
    mode: Mode,
    known: Option<Position>,
    mut delivery: Delivery,
) -> Result<(), Failure> {
    let json = mode != Mode::Text;
    let follow = mode.follows();
    let start = Instant::now();
    let (home, log) = (&engine.settings.home, &engine.settings.log);
    let is_first = known.is_none();
    let before = known.as_ref().map(|position| position.version.as_deref());
    let mut updated = before
        .filter(|before| *before != Some(OURS))
        .and_then(|before| updated(engine, before));
    // The end of the log comes before the look at the queue. What happens in between is then told twice and not
    // missed.
    let mut position = match known {
        Some(position) => position,
        None => Position::at_the_end(log)?,
    };
    let mut committed = position.clone();
    let mut scanned = None;
    let queue = engine.store.read()?;
    // A program can have inherited the session of an agent and tell somebody else, so it gets everything.
    let me = if json { None } else { engine.asker() };
    // Without a directory for cards, there are none.
    let author = if follow { engine.asker() } else { me.clone() };
    let cards = Cards::of(engine.settings.given.as_ref()).ok();
    let place = Place::of(&engine.settings).ok();
    let seen = if matches!(mode, Mode::Continuous(_)) {
        if cards.is_none() || place.is_none() {
            return Err("Cannot read operator cards".to_string().into());
        }
        monitor::wake::revisions(engine)?
    } else {
        BTreeSet::new()
    };
    let answers = |position: &mut Position| match (&cards, &place) {
        (Some(cards), Some(place)) => position.answers(
            engine,
            cards,
            place,
            author.as_deref(),
            matches!(
                mode,
                Mode::Bound(_) | Mode::Continuous(_) | Mode::Foreground(_)
            ),
            &seen,
        ),
        _ => Vec::new(),
    };
    if is_first {
        let (mut events, elsewhere) = as_at_first(&queue, &engine.settings.kernel, now());
        events.extend(answers(&mut position));
        position.conditions(engine, &queue, &mut events, true);
        position.results(&queue, follow, &mut events)?;
        if !events.is_empty() {
            if follow {
                return Ok(subscription::offer(
                    engine,
                    &committed,
                    position,
                    delivery,
                    &events,
                    limit.is_some(),
                    mode,
                )?);
            }
            print(&events, json)?;
            position.version = Some(OURS.into());
            delivery::save(engine, &position, &delivery)?;
            // Only now is it true. It is for whoever looks at the output, so it is not among the events.
            complain(FIRST);
            left_elsewhere(engine, &elsewhere);
            name_notes(engine, json);
            return Ok(());
        }
        // If this process is stopped before anything happens, the next one goes on from here.
        position.version = Some(OURS.into());
        if follow {
            subscription::checkpoint(engine, &position, &mut delivery, mode)?;
            committed = position.clone();
            scanned = delivery.scan;
        } else {
            delivery::save(engine, &position, &delivery)?;
        }
        left_elsewhere(engine, &elsewhere);
    }
    // What comes while this waits is told as it comes.
    let mut may_be_late = !is_first && !follow;
    let patience = engine.settings.tick.saturating_mul(ROUNDS_GONE);
    let patience = patience.min(GONE_AT_MOST).as_secs() as Time;
    loop {
        if follow {
            if let Mode::Bound(run) | Mode::Continuous(run) = mode {
                monitor::wake::check(engine, run)?;
            }
            if monitor::read(home)? == State::Off {
                return Ok(());
            }
            subscription::connected(engine)?;
        }
        let mut events: Vec<Event> = updated.take().into_iter().collect();
        let me = me.as_deref();
        let entries = entries(&position.lines(log)?);
        let (news, last_start) = position.news(&entries, me);
        if std::mem::take(&mut may_be_late) && is_late(&news, now()) {
            // Only a look after the log knows about everything that is skipped there.
            let queue = engine.store.read()?;
            events.extend(position.catch_up(engine, &queue, &entries, me));
        } else {
            // Count all events for a long gap, but never announce the end of an earlier run.
            events.extend(news.into_iter().enumerate().filter_map(|(i, event)| {
                (follow || i >= last_start || event.event != "run_finished").then_some(event)
            }));
        }
        events = events
            .into_iter()
            .map(|event| with_answer(engine, event))
            .collect();
        events.extend(answers(&mut position));
        let queue = engine.store.read()?;
        position.conditions(engine, &queue, &mut events, false);
        position.results(&queue, follow, &mut events)?;
        let daemon = daemon::running(home).is_some();
        if daemon {
            position.gone_since = None;
        } else {
            let now = now();
            // After the clock was set back, the count begins again.
            let since = position.gone_since.filter(|since| *since <= now);
            let since = *position.gone_since.insert(since.unwrap_or(now));
            if events.is_empty() && !position.told_gone && now - since >= patience {
                position.told_gone = true;
                let start = engine.settings.queue_command("start");
                let text = format!("no daemon is running (start it with: {start})");
                events.push(Event::new("no_daemon", None, now, text));
            }
        }
        if events.is_empty() && limit.is_some_and(|limit| start.elapsed() >= limit) {
            let config = &engine.settings.kernel;
            let queue = engine.store.read()?;
            let mut deferred = Vec::new();
            let mut operator = Vec::new();
            for (card, view) in crate::reviews::waits(&engine.settings, &queue, now()) {
                if let Some(id) = &card.goal {
                    if view.disposition == pefleet_kernel::cards::until::Move::Deferred {
                        deferred.push(id.clone());
                    } else if card.park_report().is_some() {
                        operator.push(id.clone());
                    }
                }
            }
            let text = nothing_new(&queue, config, daemon, now(), &deferred, &operator);
            let timeout = Event::new("timeout", None, now(), text);
            if follow {
                subscription::checkpoint(engine, &position, &mut delivery, mode)?;
                return Ok(subscription::timeout(engine, &timeout)?);
            }
            events.push(timeout);
        }
        if !events.is_empty() {
            // In this order: if this process is stopped in between, the next one tells it again.
            if follow {
                return Ok(subscription::offer(
                    engine,
                    &committed,
                    position,
                    delivery,
                    &events,
                    limit.is_some(),
                    mode,
                )?);
            }
            print(&events, json)?;
            position.version = Some(OURS.into());
            delivery::save(engine, &position, &delivery)?;
            name_notes(engine, json);
            return Ok(());
        }
        let changed = position.conditions != committed.conditions;
        if !follow && changed {
            delivery::save(engine, &position, &delivery)?;
            committed = position.clone();
        }
        if follow
            && (changed || scanned.is_none_or(|at| !(at..at.saturating_add(15)).contains(&now())))
        {
            subscription::checkpoint(engine, &position, &mut delivery, mode)?;
            committed = position.clone();
            scanned = delivery.scan;
        }
        sleep(PAUSE);
    }
}

/// Look beyond an immutable offer without advancing either position.
fn preview(engine: &Engine, p: &Offer) -> Result<(Value, Vec<String>), String> {
    let mut cursor = p.next.clone();
    let entries = entries(&cursor.lines(&engine.settings.log)?);
    let (mut news, _) = cursor.news(&entries, None);
    let queue = engine.store.read()?;
    queue.check_usable()?;
    let mut keys = Vec::new();
    let mut unresolved = vec![];
    let cards = Cards::of(engine.settings.given.as_ref())?;
    let place = Place::of(&engine.settings)?;
    let me = engine.asker();
    for card in cards
        .all()
        .into_iter()
        .filter(|c| place.has(c) && cards::unresolved(c, Some(&queue)))
    {
        unresolved.push(json!({"name":card.name,"goal":card.goal,"answers":card.answers.len(),"taken":card.waiting_answer().is_none()}));
    }
    news.extend(cursor.answers(
        engine,
        &cards,
        &place,
        me.as_deref(),
        true,
        &BTreeSet::new(),
    ));
    keys.extend(
        cursor
            .answers
            .keys()
            .filter(|k| !p.next.answers.contains_key(*k))
            .map(monitor::wake::digest),
    );
    if cursor.planned != p.next.planned {
        keys.push(monitor::wake::digest(json!(cursor.planned).to_string()));
    }
    cursor.conditions(engine, &queue, &mut news, false);
    cursor.results(&queue, true, &mut news)?;
    // Count identical visible entries separately. Ignored log traffic,
    // deferred parks and a wait_changed event's scan time are not news.
    let mut occurrences = BTreeMap::new();
    for event in &news {
        let key = match event.event {
            "wait_changed" => format!("{} {:?}", event.text, cursor.conditions),
            "answer" | "planned_follow_up" => continue,
            _ => event.json().to_string(),
        };
        let n = occurrences.entry(key.clone()).or_insert(0usize);
        *n += 1;
        keys.push(monitor::wake::digest(format!("{n} {key}")));
    }
    Ok((
        json!({"later":news.iter().map(Event::json).collect::<Vec<_>>(),"unresolved":unresolved}),
        keys,
    ))
}

/// A reminder needs positive evidence that every offered answer is still
/// waiting at the same revision. Other events remain available on return.
pub fn unread(engine: &Engine) -> Result<Option<String>, String> {
    let Some(p) = delivery::load(&engine.settings.home)?.1.pending else {
        return Ok(None);
    };
    let cards = Cards::of(engine.settings.given.as_ref())?;
    let place = Place::of(&engine.settings)?;
    let open = cards.all();
    let unchanged = p.events.iter().all(|event| {
        open.iter().any(|card| {
            let Some(answer) = card.waiting_answer() else {
                return false;
            };
            place.has(card)
                && answered(engine, card).is_some_and(|a| a.json() == *event)
                && p.next.answers.contains_key(&format!(
                    "{} revision {} {}",
                    cards::answer_key(card, answer),
                    card.asked_at,
                    card.answers.len()
                ))
        })
    });
    Ok(unchanged.then_some(p.id))
}

pub fn collect(engine: &Engine, run: &str, notice: &str) -> Result<Value, String> {
    let p = delivery::load(&engine.settings.home)?
        .1
        .pending
        .ok_or("No pending offer")?;
    let (preview, _) = preview(engine, &p)?;
    let mut result = monitor::wake::collect(engine, run, notice, &p.id)?;
    result["later"] = preview["later"].clone();
    result["unresolved"] = preview["unresolved"].clone();
    Ok(result)
}

/// An answer can be long, so the event says how to read it.
fn with_answer(engine: &Engine, mut event: Event) -> Event {
    if let ("reply", Some(goal)) = (event.event, &event.goal) {
        let read = engine.settings.command(&format!("ask {goal}"));
        event.text += &format!(". To read that: {read}");
    }
    event
}

/// Remind an agent of the notes of the person. It goes on working here after its context was compacted, and may have
/// forgotten them. It is no event, because nothing has happened.
fn name_notes(engine: &Engine, json: bool) {
    if json || engine.asker().is_none() {
        return;
    }
    // They may have come with a pull while this waited, and then they are not the person's.
    let notes = files::notes(&engine.settings).filter(|_| engine.has_own_home());
    if let Some(notes) = notes {
        complain(&format!(
            "Notes for whoever looks after this queue are in {}. If you look after it and your context was compacted since you read them, read them again.",
            notes.display()
        ));
    }
}

/// That this is the first call since an update, from this version if it is known. The agent that reads it may have the
/// skills of the older one, which do not know this event. So it says all that there is to do.
fn updated(engine: &Engine, before: Option<&str>) -> Option<Event> {
    let settings = &engine.settings;
    let how = settings.skills_update();
    let card = format!("update-{}", OURS.replace('.', "-"));
    let before = before.unwrap_or("an older version");
    let mut text = format!(
        "pefleet is {OURS} now, and was {before} at the last call. On an upgrade, review this queue once before reloading. \
         Follow operate/update.md if it covers queue reviews. Check pefleet card --state {card} and never repeat another operator's proposal. \
         Compare the changelog after the previous version through {OURS} and matching docs with local pipelines, rules, prompts, extensions, scripts, settings and operator notes. \
         If the range is unknown, do not guess. Propose what to remove, shorten or keep and why on one card named {card}, or no card if nothing fits. \
         Name goals still using files and offer cleanup separately when use ends. Only after a yes to the specific edits, recheck uses, make a backup and show pefleet preview and pefleet doctor before and after. \
         If this session uses its skills, they may be older, because they are updated separately. Then ask the person whether to update them. After a yes, {how}. Then call the skill again, because its text in this conversation is the old one"
    );
    if daemon::running(&settings.home).is_some() {
        let (stop, start) = (
            settings.queue_command("stop"),
            settings.queue_command("start"),
        );
        text += &format!(
            ". If the daemon that runs was started before the update, it goes on with the old version until: {stop}, then {start}"
        );
    }
    Some(Event::new("updated", None, now(), text))
}

/// What an agent has to know after a command of its own: goals are not done, and nobody would hear of them. It may have
/// forgotten that it looks after the queue, or only be somebody who adds a goal, so the line fits both. Whoever types
/// commands by hand sees the goals without this, and gets nothing.
pub fn hint(engine: &Engine) -> Option<String> {
    engine.asker()?;
    if delivery::load(&engine.settings.home)
        .ok()?
        .1
        .pending
        .is_some()
    {
        return Some("Queue events await collection. Check monitor status with the owner. Do not start a competing wait.".into());
    }
    if flock::is_held(&engine.settings.home.join(WAITING)) {
        return None;
    }
    // The command has done its work, so a queue that cannot be read now is no failure of it.
    let queue = engine.store.read().ok()?;
    if !queue.has_unfinished_goals() {
        return None;
    }
    let wait = engine.settings.command("wait");
    Some(format!(
        "Nobody waits for news of this queue, and not all goals are done. If you look after it, run this in the background, and again each time it has ended: {wait}"
    ))
}

/// Wait until the person has answered one of these cards, or until one of them is closed. This needs no queue, and takes no
/// news away from whoever looks after one.
pub fn wait_for_cards(
    engine: &Engine,
    limit: Option<Duration>,
    names: &[&str],
) -> Result<(), Failure> {
    let start = Instant::now();
    let cards = Cards::of(engine.settings.given.as_ref())?;
    let place = Place::of(&engine.settings)?;
    let mut open = Vec::new();
    for name in names {
        // A question can have the name of a goal.
        let question = place.find(&cards, name, false);
        let question = question.and_then(|card| match &card.to {
            Some(to) => Err(cards::reads_itself(to, name)),
            None => Ok(card),
        });
        match (question, place.find(&cards, name, true)) {
            (Err(why), Err(_)) => return Err(Failure::Told(why)),
            (question, goal) => open.extend(question.into_iter().chain(goal)),
        }
    }
    let mut last = std::collections::BTreeMap::new();
    loop {
        let mut events = Vec::new();
        let mut recorded = Vec::new();
        for card in &open {
            match cards.look(card)? {
                Some(card) if card.waiting_answer().is_some() => {
                    events.extend(answered(engine, &card));
                }
                Some(c) => {
                    let queue = engine.store.read().ok();
                    let kept = c.park_report().is_some();
                    if kept {
                        recorded.push(c.name.clone());
                    }
                    let fits = c.goal.as_deref().is_none_or(|id| {
                        queue.as_ref().and_then(|q| q.goal(id)).is_some_and(|g| {
                            (!kept
                                || (cards::answer_ref(&c, &engine.settings).is_some()
                                    && !crate::reviews::park_review(&engine.settings, g)))
                                && matches!(
                                    crate::facts::fit_of(&engine.settings, g, Some(c.clone())),
                                    Ok(crate::facts::FoundCard::Fits)
                                )
                        })
                    });
                    if fits
                        && let Some(view) = c.view(
                            queue.as_ref(),
                            &cards.all(),
                            now(),
                            &engine.settings.follow,
                            engine.settings.kernel.watch_secs,
                        )
                    {
                        let revision = (cards::id(&c), view.disposition);
                        if last
                            .insert(cards::key(&c), revision.clone())
                            .map_or(kept, |old| old != revision)
                            && view.disposition != pefleet_kernel::cards::until::Move::Deferred
                        {
                            events.push(Event::new(
                                "wait_changed",
                                c.goal.as_deref(),
                                now(),
                                format!("{}: {}", c.name, view.reason),
                            ));
                        }
                    } else if last
                        .remove(&cards::key(&c))
                        .is_some_and(|(_, m)| m == pefleet_kernel::cards::until::Move::Deferred)
                    {
                        events.push(Event::new(
                            "wait_changed",
                            c.goal.as_deref(),
                            now(),
                            format!("check {} again", c.name),
                        ));
                    }
                }
                None => {
                    let text = format!("the card {} is not open any more", card.name);
                    events.push(Event::new("closed", card.goal.as_deref(), now(), text));
                }
            }
        }
        if events.is_empty() && limit.is_some_and(|limit| start.elapsed() >= limit) {
            let text = if recorded.is_empty() {
                format!("nobody has answered {} yet", names.join(", "))
            } else {
                format!(
                    "no new replies. Check the recorded park replies in inbox: {}",
                    recorded.join(", ")
                )
            };
            events.push(Event::new("timeout", None, now(), text));
        }
        if !events.is_empty() {
            return Ok(print(&events, false)?);
        }
        sleep(PAUSE);
    }
}

/// That there is an answer, and how to read it. What it says is not here, so that nobody acts on this line.
/// `None` also if a program reads it itself.
fn answered(engine: &Engine, card: &Card) -> Option<Event> {
    if card.to.is_some() {
        return None;
    }
    let at = card.waiting_answer()?.at;
    let goal = card.goal.as_deref();
    let name = &card.name;
    let about = if goal.is_some() { "--goal " } else { "" };
    let take = engine
        .settings
        .command(&format!("card --take {about}{name}"));
    let text = format!("{name} has an answer. Read it with: {take}");
    Some(Event::new("answer", goal, at, text))
}

impl Position {
    /// Offer a bounded prefix. Only the receipt installs the proposed follow position.
    fn results(
        &mut self,
        queue: &Queue,
        follow: bool,
        events: &mut Vec<Event>,
    ) -> Result<(), String> {
        let mut seen = if follow {
            self.confirmed_results
        } else {
            self.printed_results.max(self.confirmed_results)
        };
        const PAGE: usize = 64;
        // Continuous delivery can gather twice for the same offer.
        let remaining = PAGE.saturating_sub(events.iter().filter(|e| e.decision.is_some()).count());
        for result in queue.results_after(seen, remaining)? {
            seen += 1;
            let next = result
                .next_step
                .as_deref()
                .map(|step| format!(" at {step}"))
                .unwrap_or_default();
            let text = format!(
                "decision {seen}: {} {} {} via {}, {}{next}",
                result.kind, result.step, result.action, result.route, result.state
            );
            let mut event = Event::new("decision_applied", Some(&result.goal), result.at, text);
            event.decision = Some(
                json!({"decision_id":seen.to_string(),"step":result.step,"kind":result.kind,
                "since":result.since,"route":result.route,"action":result.action,"state":result.state,"next_step":result.next_step}),
            );
            events.push(event);
        }
        if follow {
            self.confirmed_results = seen;
        } else {
            self.printed_results = seen;
        }
        Ok(())
    }

    fn conditions(&mut self, engine: &Engine, queue: &Queue, events: &mut Vec<Event>, first: bool) {
        use pefleet_kernel::cards::until::Move;
        let at = now();
        let moment = crate::asleep::moment(at);
        let before = std::mem::take(&mut self.conditions);
        for (card, view) in crate::reviews::waits(&engine.settings, queue, at) {
            let key = cards::key(&card);
            let mut identity = cards::id(&card);
            if card.park_report().is_some() {
                identity.push_str(&cards::answer_ref(&card, &engine.settings).unwrap_or_default());
                if let Some(event) = events
                    .iter_mut()
                    .find(|e| e.event == "park" && e.goal == card.goal)
                {
                    event.text = view.reason.clone();
                }
            }
            let revision = format!("{identity}:{:?}", view.disposition);
            let changed = before.get(&key) != Some(&revision);
            self.conditions.insert(key, revision);
            let goal = card.goal.as_deref();
            if view.disposition == Move::Deferred {
                if goal.is_some() {
                    events.retain(|e| !(e.event == "park" && e.goal.as_deref() == goal));
                }
            } else if changed
                && !events
                    .iter()
                    .any(|e| goal.is_some() && e.goal.as_deref() == goal && e.event == "park")
            {
                events.push(Event::new(
                    "wait_changed",
                    goal,
                    at,
                    format!("{}: {}", card.name, view.reason),
                ));
            }
        }
        if let Ok(place) = Place::of(&engine.settings) {
            for goal in queue.goals().iter().filter(|g| {
                matches!(g.status(), Status::Park { .. })
                    && g.for_person().is_some_and(|p| p.is_now())
            }) {
                let key = cards::key(&place.card(goal.id(), true, 0));
                if before.get(&key).is_some_and(|v| v.ends_with(":Deferred"))
                    && !self.conditions.contains_key(&key)
                    && !events.iter().any(|e| {
                        e.goal.as_deref() == Some(goal.id())
                            && matches!(e.event, "park" | "answer" | "answered")
                    })
                {
                    events.push(Event::new(
                        "wait_changed",
                        Some(goal.id()),
                        at,
                        "check the park again",
                    ));
                }
            }
        }
        let config = &engine.settings.kernel;
        for goal in queue.followed() {
            let key = format!("gate:{}:{}", goal.id(), goal.get("gate_since"));
            use pefleet_kernel::follow::Gate;
            let gate = goal.gate_wait(config, moment);
            let deferred = matches!(gate, Gate::Deferred(_));
            self.conditions.insert(key.clone(), deferred.to_string());
            let same = |e: &Event| {
                e.goal.as_deref() == Some(goal.id()) && matches!(e.event, "gate" | "next")
            };
            if deferred {
                events.retain(|e| !same(e));
            } else if !first
                && before.get(&key).is_some_and(|v| v == "true")
                && !events.iter().any(same)
                && goal.for_person().is_some_and(|p| p.is_now())
            {
                events.push(Event::new(
                    "wait_changed",
                    Some(goal.id()),
                    at,
                    match gate {
                        Gate::Expired => "The last follower answer expired. Check pefleet list and whether the daemon is running.",
                        Gate::Failed { retried: true } => "The follower could not determine the next move after retrying. Check the gate with pefleet list.",
                        Gate::Failed { retried: false } => "The follower could not determine the next move. Check the gate with pefleet list.",
                        _ => "check the gate again",
                    },
                ));
            }
        }
    }

    fn at_the_end(log: &Path) -> Result<Position, String> {
        let mut position = Position::default();
        position.lines(log)?;
        Ok(position)
    }

    /// The complete lines after this position, which moves to their end. If the log is not the one that was read,
    /// because it was shortened or replaced, all of it is new.
    fn lines(&mut self, log: &Path) -> Result<String, String> {
        let mut bytes = bytes_from(log, self.before)?;
        let mut from = 0;
        if !self.last.is_empty() {
            from = line_ends(&bytes).next().unwrap_or(0);
            if String::from_utf8_lossy(&bytes[..from]) != self.last {
                // What is known about the daemon may be out of date too, because its start may be in the old log.
                *self = Position {
                    answers: std::mem::take(&mut self.answers),
                    confirmed_results: self.confirmed_results,
                    printed_results: self.printed_results,
                    ..Position::default()
                };
                bytes = bytes_from(log, 0)?;
                from = 0;
            }
        }
        // Somebody may be writing what comes after the last end.
        let end = line_ends(&bytes).next_back().unwrap_or(0);
        if end <= from {
            return Ok(String::new());
        }
        let start = line_ends(&bytes[..end - 1]).next_back().unwrap_or(0);
        self.before += start as u64;
        self.last = String::from_utf8_lossy(&bytes[start..end]).into_owned();
        Ok(String::from_utf8_lossy(&bytes[from..end]).into_owned())
    }

    /// The answers to the cards of this queue that are due. Whoever has written a card hears at once.
    fn answers(
        &mut self,
        engine: &Engine,
        cards: &Cards,
        place: &Place,
        me: Option<&str>,
        bound: bool,
        seen: &BTreeSet<String>,
    ) -> Vec<Event> {
        let now = now();
        let mut open = cards.all();
        open.retain(|card| place.has(card) && card.to.is_none());
        let mut told = BTreeMap::new();
        let mut events = Vec::new();
        for card in &open {
            if card.answers.is_empty()
                && card.goal.is_none()
                && card.from == "pefleet Planned follow-up"
                && let Some(revision) = card.rest.get("planned_notice").and_then(Value::as_u64)
                && self.planned.insert(card.name.clone(), revision) != Some(revision)
            {
                events.push(Event::new(
                    "planned_follow_up",
                    None,
                    card.asked_at,
                    format!(
                        "Check remaining work in {} with inbox --here and issues --planned",
                        card.name
                    ),
                ));
            }
            let Some(answer) = card.waiting_answer() else {
                continue;
            };
            let key = cards::answer_key(card, answer);
            // If the clock was set back, nobody waits for it to catch up.
            let passed = |since: Time, secs| !(since..since + secs).contains(&now);
            // That others know it already tells the author nothing.
            let own_key = format!("{key} author");
            let is_mine = me.is_some() && card.by.as_deref() == me;
            // A worker that has written the card for its gate has declared completion since, and waits for nothing.
            // The same holds for one that was asked for it at the gate.
            let is_left = card.stop.as_ref().is_some_and(|stop| stop.after.is_some())
                || (card.worker.is_some() && card.worker == card.goal);
            let before = |key: &String| self.answers.get(key).copied();
            // Keep ordinary cursor keys for older readers. During a bound
            // subscription a correction in the same second still counts,
            // but elapsed time alone must not buy another turn.
            let revision = format!("{key} revision {} {}", card.asked_at, card.answers.len());
            let is_due = match before(if is_mine { &own_key } else { &key }) {
                Some(_) if bound => before(&revision).is_none(),
                Some(before) => passed(before, TELL_AGAIN),
                None => is_mine || is_left || passed(answer.at, FOR_AUTHOR),
            };
            if is_due && !seen.contains(&monitor::wake::digest(&revision)) {
                events.extend(answered(engine, card));
            }
            if is_due || before(&revision).is_some() {
                told.insert(revision, now);
            }
            for (key, is_told) in [(key, is_due), (own_key, is_due && is_mine)] {
                if let Some(at) = is_told.then_some(now).or(before(&key)) {
                    told.insert(key, at);
                }
            }
        }
        // What is not waiting any more is forgotten.
        self.answers = told;
        events
    }

    /// What is new to the caller, and where the last run begins among those events.
    fn news(&mut self, entries: &[Entry], me: Option<&str>) -> (Vec<Event>, usize) {
        let mut news = Vec::new();
        let mut last_start = 0;
        for entry in entries.iter().filter(|entry| !entry.is_by(me)) {
            if entry.text.starts_with("RUN started") {
                last_start = news.len();
                self.gone_since = None;
                self.told_gone = false;
            }
            // The daemon ends right after this, which is no more news.
            if entry.text.starts_with("RUN finished") {
                self.told_gone = true;
            }
            news.extend(Event::of_entry(entry));
        }
        (news, last_start)
    }

    /// What still matters after a long time without a call, instead of all `entries`: what waits now, as at the first
    /// call, and the entries about something else that may still be true. Of those that say the same, the last one counts.
    fn catch_up(
        &mut self,
        engine: &Engine,
        queue: &Queue,
        entries: &[Entry],
        me: Option<&str>,
    ) -> Vec<Event> {
        let (mut seen, mut ended) = (BTreeSet::new(), BTreeSet::new());
        let (mut kept, mut left_out, mut since) = (Vec::new(), 0, 0);
        for entry in entries.iter().rev() {
            let Some(event) = Event::of_entry(entry) else {
                continue;
            };
            if event.event == "done" {
                ended.extend(event.goal.clone());
            }
            if entry.is_by(me) {
                continue;
            }
            let has_ended = event.goal.as_ref().is_some_and(|id| ended.contains(id));
            let matters = match event.event {
                "run_finished" => self.told_gone,
                // The queue knows about a usage limit.
                "warning" if entry.text.starts_with("LIMIT ") => false,
                _ => still_matters(&event, has_ended, queue, &engine.settings.kernel),
            };
            if matters && seen.insert(event.subject()) {
                kept.push(event);
            } else {
                (left_out, since) = (left_out + 1, event.at);
            }
        }
        // Whoever calls now may not know that there is no daemon, even if somebody was told long ago.
        self.told_gone = kept.iter().any(|event| event.event == "run_finished");
        kept.reverse();
        if left_out == 0 {
            return kept;
        }
        let text = format!(
            "{left_out} events since {} are left out, because they are over or told as they are now. All of them are in {}",
            local_time(since),
            engine.settings.log.display()
        );
        let mut events = vec![Event::new("left_out", None, since, text)];
        let (waiting, elsewhere) = as_at_first(queue, &engine.settings.kernel, now());
        left_elsewhere(engine, &elsewhere);
        events.extend(waiting);
        events.extend(kept);
        events
    }
}

/// Has nobody heard of these events for so long that most of them are over?
fn is_late(news: &[Event], now: Time) -> bool {
    news.len() > MANY && news.first().is_some_and(|first| now - first.at > LONG_AGO)
}

/// May this event still be true, without being among what waits now? The queue decides as far as it can. What it knows
/// nothing about counts as true, because an event that is told in vain costs little. `has_ended` says whether the goal was
/// done after it. No times are compared: those of the log are local, and the person may have travelled.
fn still_matters(event: &Event, has_ended: bool, queue: &Queue, config: &Config) -> bool {
    let text = event.text.as_str();
    // An entry about no goal that has no colon looks as if all of it were one.
    let Some(id) = event.goal.as_ref().filter(|id| !id.contains(' ')) else {
        return match event.event {
            "warning" if text.starts_with(SHORT_OF_SPACE) => false,
            "warning" if text.starts_with(FOLLOWER_BROKEN) => queue.follow_record().1.is_some(),
            _ => true,
        };
    };
    let Some(goal) = queue.goal(id) else {
        return false;
    };
    match event.event {
        // Either it is among what waits now, or it is over.
        "gate" | "opened" | "dialog" | "ready" | "done" | "paused" | "unpaused" => false,
        // So is this, unless the goal was parked for a check that does not end, and has gone on without it.
        "park" => goal.has_stuck_check() && !matches!(goal.status(), Status::Park { .. }),
        "watch" => goal.watchers_with_word().any(|name| is_from(name, text)),
        "errand_failed" => {
            // The entry has the reason on one line.
            let is_now = |failure: Option<(Time, &str)>, why: &str| {
                failure.is_some_and(|(_, now)| now.split_whitespace().eq(why.split_whitespace()))
            };
            if let Some(why) = text.strip_prefix(NO_CARD) {
                is_now(goal.card_failure(), why)
            } else if let Some(why) = text.strip_prefix(NO_ANSWER) {
                is_now(goal.question_failure(), why)
            } else {
                goal.watchers_with_word().next().is_some()
            }
        }
        // Whoever decides at the gate may not have read the answer.
        "reply" => matches!(goal.status(), Status::Gate { .. }),
        "next" => goal
            .next_move(config)
            .is_some_and(|now| now.next.map(Next::word) == text.split(':').next()),
        "kept" => goal.kept().is_some(),
        // Errors and warnings. A check that does not end keeps its resources, whatever has become of its goal.
        _ => !has_ended || goal.has_stuck_check(),
    }
}

/// The name at the beginning of what a watcher says
fn watcher(text: &str) -> &str {
    text.split([':', ' ']).next().unwrap_or_default()
}

/// Does what a watcher says begin with this name? `its directory` has a space in it.
fn is_from(name: &str, text: &str) -> bool {
    text.strip_prefix(name)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with([':', ' ']))
}

/// A log that is not there yet is empty.
fn bytes_from(log: &Path, from: u64) -> Result<Vec<u8>, String> {
    let read = || {
        let mut file = File::open(log)?;
        file.seek(SeekFrom::Start(from))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    read().or_else(|error: std::io::Error| match error.kind() {
        ErrorKind::NotFound => Ok(Vec::new()),
        _ => Err(format!("cannot read {}: {error}", log.display())),
    })
}

/// Where the lines end that are complete
fn line_ends(bytes: &[u8]) -> impl DoubleEndedIterator<Item = usize> {
    let bytes = bytes.iter().enumerate();
    bytes
        .filter(|(_, byte)| **byte == b'\n')
        .map(|(at, _)| at + 1)
}

struct Entry {
    at: Time,
    text: String,
    /// Who gave the command that led to it, if it was one and that is known
    asker: Option<String>,
}

impl Entry {
    /// Did a command of `me` lead to it?
    fn is_by(&self, me: Option<&str>) -> bool {
        me.is_some() && self.asker.as_deref() == me
    }
}

/// The entries of the log. A text with line breaks takes several lines, of which only the first one begins with the
/// time.
fn entries(lines: &str) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    for line in lines
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.is_empty())
    {
        let timed = line.split_at_checked(19);
        let timed = timed.and_then(|(time, rest)| Some((seconds(time)?, rest.strip_prefix(' ')?)));
        let asker = timed.and_then(|(_, text)| text.strip_prefix(ASKED_BY));
        match (timed, entries.last_mut()) {
            // The entry before it may have been read by an earlier call, which has told it then.
            (Some(_), before) if asker.is_some() => {
                if let Some(before) = before {
                    before.asker = asker.map(String::from);
                }
            }
            (Some((at, text)), _) => entries.push(Entry {
                at,
                text: text.into(),
                asker: None,
            }),
            (None, Some(entry)) => entry.text += &format!(" {line}"),
            (None, None) => {}
        }
    }
    entries
}

#[derive(Clone)]
struct Event {
    event: &'static str,
    goal: Option<String>,
    at: Time,
    text: String,
    /// Does the goal wait at a gate that its pipeline calls a quick decision?
    quick: bool,
    decision: Option<Value>,
}

impl Event {
    fn new(event: &'static str, goal: Option<&str>, at: Time, text: impl Into<String>) -> Event {
        Event {
            event,
            goal: goal.map(String::from),
            at,
            text: text.into(),
            quick: false,
            decision: None,
        }
    }

    fn of_entry(entry: &Entry) -> Option<Event> {
        Event::of(entry.at, &entry.text)
    }

    /// Of two events with the same, the later one says how it is now.
    fn subject(&self) -> (&'static str, Option<String>, String) {
        let about = match self.event {
            "run_finished" | "next" | "kept" => "",
            // That it asks again says nothing about what it has found before.
            "watch" if self.text[watcher(&self.text).len()..].starts_with(':') => {
                watcher(&self.text)
            }
            _ => &self.text,
        };
        (self.event, self.goal.clone(), about.into())
    }

    /// An entry of the log, if it matters here: whatever leads to a notification, and what went wrong or came to
    /// its end. Not what pefleet deals with by itself, such as a nudge.
    fn of(at: Time, entry: &str) -> Option<Event> {
        let (kind, rest) = entry.split_once(' ')?;
        let about_run = |event, rest| Some(Event::new(event, None, at, rest));
        match kind {
            "RUN" => return about_run("run_finished", rest.strip_prefix("finished: ")?),
            "VERDICT" => return about_run("verdict_ignored", rest.strip_prefix("ignored: ")?),
            _ => {}
        }
        // Some errors are about no goal. An ID has no blanks.
        let (goal, text) = match rest.split_once(": ") {
            Some((goal, text)) if !goal.contains(' ') => (Some(goal), text),
            Some(_) => (None, rest),
            None => (Some(rest), ""),
        };
        let adopted = |status| {
            text.split(", branch ")
                .next()
                .unwrap_or("")
                .ends_with(status)
        };
        let event = match kind {
            "GATE" => "gate",
            "OPEN" => "opened",
            "PARK" => "park",
            "KEEP" => "kept",
            "DIALOG" => "dialog",
            "READY" => "ready",
            // The worker has answered a question. Not yet promised
            "REPLY" => "reply",
            "DONE" => "done",
            // Who has the next move at a gate, if it is that of a person. Not yet promised
            "NEXT" => "next",
            // A person has paused a goal at its gate, or ended that. Not yet promised
            "PAUSE" if text.starts_with("no longer paused") => "unpaused",
            "PAUSE" => "paused",
            // A person has taken it over in this state.
            "ADOPT" if adopted(" (gate)") || adopted(ADOPTED_QUICK) => "gate",
            "ADOPT" if adopted(" (park)") => "park",
            "MARK" if text.starts_with("set to done ") => "done",
            "WATCH" => "watch",
            "ERRAND" if text.starts_with("failed: ") => "errand_failed",
            "ERROR" => "error",
            // Only the ones that a person hears of
            "WARN" | "LIMIT" => "warning",
            _ => return None,
        };
        let goal = goal.filter(|goal| !goal.is_empty());
        let waits_for = text.strip_prefix("waiting for ");
        let quick = match kind {
            "GATE" => waits_for.is_some_and(|what| what.starts_with(QUICK_DECISION)),
            "ADOPT" => adopted(ADOPTED_QUICK),
            _ => false,
        };
        Some(Event {
            quick,
            ..Event::new(event, goal, at, text)
        })
    }

    /// What outside programs get. docs/OPERATING.md says what the keys mean, and docs/STABILITY.md promises
    /// that this stays so.
    fn json(&self) -> Value {
        let mut value = json!({"event": self.event, "goal": self.goal, "at": self.at, "text": self.text,
            "quick_decision": self.quick});
        if let Some(decision) = &self.decision {
            value["decision"] = decision.clone();
        }
        value
    }

    fn line(&self) -> String {
        let mut line = format!("{} {}", local_time(self.at), self.event);
        if let Some(goal) = &self.goal {
            line += &format!(" {goal}");
        }
        if !self.text.is_empty() {
            line += &format!(": {}", self.text);
        }
        line
    }
}

/// Unlike [`crate::engine::say`], this fails if nobody gets it. It is told again then.
fn print(events: &[Event], json: bool) -> Result<(), String> {
    let mut text = String::new();
    for event in events {
        let line = if json {
            event.json().to_string()
        } else {
            event.line()
        };
        text += &line;
        text.push('\n');
    }
    let mut out = std::io::stdout();
    out.write_all(text.as_bytes())
        .and_then(|()| out.flush())
        .map_err(|error| format!("cannot print what is new: {error}"))
}

/// What the queue says to somebody who does not know the past, and the gates that are left out of it, because somebody
/// else has the next move there
fn as_at_first(queue: &Queue, config: &Config, now: Time) -> (Vec<Event>, Vec<Elsewhere>) {
    let (mut events, elsewhere) = waiting(queue, config, now);
    events.extend(shortage(queue));
    events.extend(usage_limit(queue, now));
    (events, elsewhere)
}

/// A goal at a gate where others or its worker have the next move, as the follower says. It does not wait for a person.
#[derive(Debug, PartialEq)]
struct Elsewhere {
    goal: String,
    worker: bool,
    since: Time,
}

/// Say on the standard error how many gates the first look leaves out, because somebody else has the next move there.
fn left_elsewhere(engine: &Engine, elsewhere: &[Elsewhere]) {
    let list = engine.settings.command("list");
    match elsewhere.len() {
        0 => {}
        1 => complain(&format!(
            "1 goal at a gate waits for others or its worker, and is left out: {list} shows it."
        )),
        count => complain(&format!(
            "{count} goals at gates wait for others or their worker, and are left out: {list} shows them."
        )),
    }
}

/// The goals that wait for a person now, as if they had just begun to. Those for a quick decision come first. Gates where
/// somebody else has the next move come apart.
fn waiting(queue: &Queue, config: &Config, now: Time) -> (Vec<Event>, Vec<Elsewhere>) {
    let moment = crate::asleep::moment(now);
    let mut elsewhere = Vec::new();
    let mut event = |goal: &Goal| {
        let needs = goal.for_person()?;
        let since = needs.since.filter(|at| *at > 0).unwrap_or(now);
        if needs.why == ForWhat::Gate
            && let Some(turn) = goal.waits_elsewhere(config, moment)
        {
            // Since when the follower has said so, and not since when the goal is at the gate
            let said = goal.next_move(config).map(|known| known.since);
            elsewhere.push(Elsewhere {
                goal: goal.id().into(),
                worker: turn == Turn::Worker,
                since: said.filter(|at| *at > 0).unwrap_or(since),
            });
            return None;
        }
        let (event, text) = match needs.why {
            // No event tells the end of an errand, so this has to say what comes after it.
            ForWhat::Dialog if needs.gate.is_some() => {
                let gate = goal.step_label();
                let text = format!(
                    "{AT_DIALOG}. After its errand, the goal still waits for a person at {gate}"
                );
                ("dialog", text)
            }
            ForWhat::Dialog => ("dialog", AT_DIALOG.into()),
            // The person has decided to leave it for now, so it is no gate that waits for them.
            ForWhat::Gate
                if needs
                    .gate
                    .as_ref()
                    .is_some_and(|gate| gate.paused.is_some()) =>
            {
                let paused = needs.gate.as_ref().and_then(|gate| gate.paused);
                let what = goal.gate_waits_for();
                let at = local_time(paused.unwrap_or(now));
                let text = format!(
                    "paused at {} since {at} (waiting for {what})",
                    goal.step_label()
                );
                return Some(Event::new(
                    "paused",
                    Some(goal.id()),
                    paused.unwrap_or(now),
                    text,
                ));
            }
            // Also during an errand, for the same reason
            ForWhat::Gate => {
                let what = goal.gate_waits_for();
                let text = format!("waiting for {what} at {}", goal.step_label());
                ("gate", text)
            }
            ForWhat::Park | ForWhat::Ready => {
                let reason = one_line(goal.text("park_reason").unwrap_or_default());
                ("park", reason.trim_end().into())
            }
            // The first call is about goals at a gate, parked or at a dialog. The log has told of these when they began.
            ForWhat::Watch | ForWhat::Check => return None,
        };
        Some(Event {
            quick: needs.why == ForWhat::Gate && needs.gate.is_some_and(|gate| gate.quick),
            ..Event::new(event, Some(goal.id()), since, text)
        })
    };
    let mut events: Vec<Event> = queue.goals().iter().filter_map(&mut event).collect();
    events.sort_by_key(|event| !event.quick);
    (events, elsewhere)
}

/// The same for what keeps goals from starting until a person makes room
fn shortage(queue: &Queue) -> Option<Event> {
    let shortage = queue.shortage()?;
    let mut text = format!("{SHORT_OF_SPACE}{}", shortage.in_words());
    if let Some(hint) = queue.worktree_hint() {
        text += &format!(". {hint}");
    }
    Some(Event::new("warning", None, shortage.since, text))
}

/// The same for a usage limit. The goals go on by themselves after it.
fn usage_limit(queue: &Queue, now: Time) -> Option<Event> {
    let limit = queue.longest_limit()?;
    Some(Event::new(
        "warning",
        None,
        limit.since,
        limit.in_words(now),
    ))
}

/// What an agent wants to know after a long silence: is anything still going on, and is it up to a person?
fn nothing_new(
    queue: &Queue,
    config: &Config,
    daemon: bool,
    now: Time,
    deferred: &[String],
    operator: &[String],
) -> String {
    let daemon = if daemon { "the" } else { "no" };
    let (waiting, elsewhere) = waiting(queue, config, now);
    let waiting = waiting
        .iter()
        .filter(|e| {
            e.event != "park"
                || !e
                    .goal
                    .as_ref()
                    .is_some_and(|id| deferred.contains(id) || operator.contains(id))
        })
        .map(|event| {
            let goal = event.goal.as_deref().unwrap_or_default();
            let since = fmt_secs((now - event.at).max(0));
            let quick = if event.quick { ", quick decision" } else { "" };
            format!("{goal} ({} for {since}{quick})", event.event)
        });
    let waiting: Vec<String> = waiting.collect();
    let waiting = if waiting.is_empty() {
        "no goal".into()
    } else {
        waiting.join(", ")
    };
    let mut others = if deferred.is_empty() {
        String::new()
    } else {
        format!("; waiting for conditions: {}", deferred.join(", "))
    };
    if !operator.is_empty() {
        others += &format!("; operator to check: {}", operator.join(", "));
    }
    for (worker, said) in [(false, "others"), (true, "their worker")] {
        let goals = elsewhere.iter().filter(|goal| goal.worker == worker);
        let goals = goals.map(|goal| {
            let since = fmt_secs((now - goal.since).max(0));
            format!("{} (for {since})", goal.goal)
        });
        let goals: Vec<String> = goals.collect();
        if !goals.is_empty() {
            others += &format!("; waiting for {said}: {}", goals.join(", "));
        }
    }
    let short = queue.shortage();
    let short = short.map_or(String::new(), |short| format!(", and {}", short.in_words()));
    let limit = queue.longest_limit();
    let limit = limit.map_or(String::new(), |limit| {
        format!(", and {}", limit.in_words(now))
    });
    format!(
        "nothing new, {daemon} daemon is running, waiting for a person: {waiting}{others}{short}{limit}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(log: &str) -> Vec<(&'static str, Option<String>, String)> {
        let events = entries(log);
        let events = events
            .into_iter()
            .filter_map(|entry| Event::of(entry.at, &entry.text));
        events.map(|e| (e.event, e.goal, e.text)).collect()
    }

    /// `tests/outside/wait.rs` has the entries that real goals lead to. These are the ones that are hard to get there.
    #[test]
    fn only_the_start_of_an_entry_says_what_it_is() {
        for (entry, event, goal, text) in [
            ("DONE a", "done", Some("a"), ""),
            (
                "LIMIT a: the agent has reached its usage limit",
                "warning",
                Some("a"),
                "the agent has reached its usage limit",
            ),
            (
                "MARK a: set to done by a person",
                "done",
                Some("a"),
                "set to done by a person",
            ),
            (
                "READY a: completion conditions met",
                "ready",
                Some("a"),
                "completion conditions met",
            ),
            ("WATCH a: ci: why: x", "watch", Some("a"), "ci: why: x"),
            (
                "ERRAND a: failed: gone",
                "errand_failed",
                Some("a"),
                "failed: gone",
            ),
            (
                "ADOPT a: at 2/3 look (gate), branch x",
                "gate",
                Some("a"),
                "at 2/3 look (gate), branch x",
            ),
            (
                "ADOPT a: at 1/3 one (park), branch x, agent p1 is now pf-a",
                "park",
                Some("a"),
                "at 1/3 one (park), branch x, agent p1 is now pf-a",
            ),
            (
                "OPEN a: 2/3 look without a person at 3f2a9c1 (gate/small)",
                "opened",
                Some("a"),
                "2/3 look without a person at 3f2a9c1 (gate/small)",
            ),
            ("DIALOG a: it asks", "dialog", Some("a"), "it asks"),
            ("WARN a: careful", "warning", Some("a"), "careful"),
            (
                "REPLY a: its worker has answered",
                "reply",
                Some("a"),
                "its worker has answered",
            ),
            (
                "ERROR a: watching the goal crashed: x",
                "error",
                Some("a"),
                "watching the goal crashed: x",
            ),
            (
                "ERROR starting goals crashed: x",
                "error",
                None,
                "starting goals crashed: x",
            ),
            (
                "ERROR the queue cannot be used: cannot get the lock x (y)",
                "error",
                None,
                "the queue cannot be used: cannot get the lock x (y)",
            ),
        ] {
            let line = format!("2026-12-13 20:27:29 {entry}\n");
            let expected = (event, goal.map(String::from), text.to_string());
            assert_eq!(found(&line), [expected], "{entry}");
        }
        for entry in [
            "NUDGE a: PARK b: x",
            "INFO a: the dialog is gone after 2m05s",
            "CHECK a: tests: GATE b: x",
            "ERRAND a: from ci (k): failed: x",
            "ERRAND a: done",
            "ADOPT a: at 3/3 two (waiting), branch x",
            "MARK a: set to pending by a person",
            "URGENT a: marked by a person",
            "FOCUS inbox, speed (before: nothing)",
            "COMMAND from claude:x",
            "VERDICT a: approved gate review (by x, y)",
            "RUN started (up to 2 goals, every 20s)",
            "",
        ] {
            let line = format!("2026-12-13 20:27:29 {entry}\n");
            assert_eq!(found(&line), [], "{entry}");
        }
    }

    #[test]
    fn the_log_says_which_gates_need_a_quick_decision() {
        for (entry, quick) in [
            ("GATE a: waiting for a quick decision at 2/2 look", true),
            (
                "GATE a: waiting for a person at 2/2 look (a quick decision)",
                false,
            ),
            (
                "ADOPT a: at 2/3 look (gate, quick decision), branch x",
                true,
            ),
            ("ADOPT a: at 2/3 look (gate), branch x", false),
            ("PARK a: waiting for a quick decision at 2/2 look", false),
        ] {
            let event = Event::of(5, entry).unwrap();
            assert_eq!(event.quick, quick, "{entry}");
            assert_eq!(event.event == "gate", !entry.starts_with("PARK"), "{entry}");
        }
    }

    #[test]
    fn a_text_can_have_several_lines() {
        let log =
            "half a line\n2026-12-13 20:27:29 PARK a: one\nDONE b\n\n2026-12-13 20:27:30 DONE c\n";
        let expected = [
            ("park", Some("a".into()), "one DONE b".into()),
            ("done", Some("c".into()), String::new()),
        ];
        assert_eq!(found(log), expected);
        let at = seconds("2026-12-13 20:27:29").unwrap();
        assert_eq!(local_time(at), "2026-12-13 20:27:29");
        assert_eq!(seconds("2026-12-13 20:27:2x"), None);
    }

    #[test]
    fn an_entry_can_say_who_gave_the_command() {
        let log = "2026-12-13 20:27:29 COMMAND from an:earlier-call
2026-12-13 20:27:29 PARK a: one
DONE b
2026-12-13 20:27:29 COMMAND from claude:x
2026-12-13 20:27:30 DONE c
";
        let found: Vec<_> = entries(log)
            .into_iter()
            .map(|entry| (entry.text, entry.asker))
            .collect();
        let expected = [
            ("PARK a: one DONE b".into(), Some("claude:x".into())),
            ("DONE c".into(), None),
        ];
        assert_eq!(found, expected);
    }

    /// Goals at the gate `review`: one that waits for a person, one where others have the next move, and one where they
    /// have it, but a watcher asks for the person.
    fn at_gates() -> Queue {
        let goal = |id: &str, next: &str| {
            json!({"id": id, "prompt": "do it", "status": "gate", "step": 1, "gate_since": 9000,
                "steps": [{"name": "impl", "prompt": "I", "push": true}, {"name": "review", "type": "gate", "watch": ["w/ci"]}],
                "next_move": {"next": next, "text": "t", "url": null, "since": 9100, "at": 9900, "told": [], "gate_since": 9000}})
        };
        let mut noted = goal("noted", "others");
        noted["watching"] = json!({"w/ci": {"note": "look"}});
        let goals = [goal("yours", "you"), goal("tags", "others"), noted];
        Queue::from_json(json!({ "goals": goals })).unwrap()
    }

    #[test]
    fn the_first_look_leaves_out_gates_where_others_have_the_next_move() {
        let config = Config {
            follows: true,
            ..Config::default()
        };
        let (events, elsewhere) = waiting(&at_gates(), &config, 10000);
        let goals: Vec<_> = events.iter().map(|event| event.goal.as_deref()).collect();
        assert_eq!(goals, [Some("yours"), Some("noted")]);
        let tags = Elsewhere {
            goal: "tags".into(),
            worker: false,
            since: 9100,
        };
        assert_eq!(elsewhere, [tags]);
        let text = nothing_new(&at_gates(), &config, true, 10000, &[], &[]);
        assert!(
            text.ends_with(
                "waiting for a person: yours (gate for 16m40s), noted (gate for 16m40s); waiting for others: tags (for 15m00s)"
            ),
            "{text}"
        );
        // Without a follower, nobody else has the next move.
        let (events, elsewhere) = waiting(&at_gates(), &Config::default(), 10000);
        assert_eq!((events.len(), elsewhere.len()), (3, 0));
    }
}
