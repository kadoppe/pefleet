//! What goals under way waited for in a period, who had it, and what may be worth a change. This is about the past,
//! from [`crate::past`]. `waits.rs` says who waits for whom at this moment.
//!
//! Nothing here decides anything. A cause of waiting is a fact about what happened. It does not say how much time a
//! change would save, because whoever no longer waits for one thing may wait for the next.

pub mod recap;

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::Serialize;
use serde_json::Value;

use crate::card_times::{self, CardInsights, Halt, Record};
use crate::config::Config;
use crate::follow::Next;
use crate::json::{get, items, text};
use crate::past::{Hole, Past, Run, Stay};
use crate::queue::{Goal, Queue, Step};
use crate::status::{Status, Time};
use crate::times::{Move, ParkReason, State, present};

// These come from looking at one day, so the documentation does not promise them.

/// So many goals have to come to another place in a period, or it suggests nothing.
pub const GOALS_MIN: usize = 5;
/// From so many goals and seconds on, a cause of waiting is worth a line, and time without a worker a sentence.
const CAUSE_GOALS: usize = 3;
pub const CAUSE_SECS: i64 = 600;
/// If nobody knows where goals were for more than this part of their time, the numbers support no suggestion.
const HOLES_PART: i64 = 10;
/// So many visits to a step say whether it changes anything, if so many of ten leave the commit as it was.
const VISITS_MIN: usize = 10;
const SAME_OF_TEN: usize = 9;
/// The slots count as full if all were taken for so many tenths of the time.
const FULL_TENTHS: i64 = 8;
/// More goals at once only make a line longer if goals under way wait for more than this part of the time of the work.
const WAITED_PART: i64 = 10;
/// So many rejections, or fixes that the same check asked for, are worth a word.
pub const AGAIN: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Period {
    pub from: Time,
    pub to: Time,
}

/// A stop is a move, even if the goal resumes in the same second.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ParkCount {
    pub reason: ParkReason,
    pub stops: usize,
    pub goals: usize,
}

/// This is what `pefleet insights --json` prints, whose keys docs/STABILITY.md does not promise yet. Durations are seconds. Those of
/// several goals at once add up.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Insights {
    /// The period, without the time before the history begins
    pub from: Time,
    pub to: Time,
    /// Is it known for every moment where the goals under way were?
    pub complete: bool,
    /// Why there are no suggestions, whatever the numbers are
    pub why_not: Option<WhyNot>,
    /// How many goals came to another step or state
    pub moved: usize,
    /// The time of goals under way for which it is known where they were, and the one for which nobody knows it
    pub known_secs: i64,
    pub unknown_secs: i64,
    /// The limit of goals at once when the period began, and each other one after that
    pub limits: Vec<Limit>,
    pub done: Vec<Done>,
    /// What goals under way waited for, each combination on its own, the largest first
    pub waiting: Vec<Waiting>,
    pub in_line: InLine,
    pub slots: Slots,
    pub not_started: NotStarted,
    pub person: Person,
    pub park_reasons: Vec<ParkCount>,
    /// How long decisions waited, as far as the cards say. None if nobody knows that for all of the period
    pub cards: Option<CardInsights>,
    pub steps: Vec<StepInsights>,
    /// Empty if no goal had a theme. The most work comes first, and goals without a theme are the last entry.
    pub themes: Vec<ThemeInsights>,
    pub suggestions: Vec<Suggestion>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WhyNot {
    NoHistory,
    FewGoals,
    Holes,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Limit {
    pub at: Time,
    pub limit: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Done {
    pub goal: String,
    pub at: Time,
    pub last_step: String,
}

/// What goals had to wait for. The order of these is the one of the causes for one goal at one moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Others had it.
    Resource,
    /// The resources were free, but all slots were taken.
    Slot,
    /// The next round, a goal ahead in line, or no daemon ran
    Other,
}

/// What somebody did with a resource that others waited for
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Holder {
    Working,
    Errand,
    Parked,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Waiting {
    /// The step that the goals waited to begin
    pub before: String,
    pub kind: Kind,
    /// The resource
    pub name: Option<String>,
    /// The step of the goal that had it, and what that did there. If several had it, the one that had been there longest
    pub used_by: Option<String>,
    pub holder: Option<Holder>,
    /// Were all slots taken as well?
    pub slots_full: bool,
    pub secs: i64,
    pub goals: BTreeSet<String>,
}

/// How many goals under way waited
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct InLine {
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Slots {
    /// How long all were taken
    pub full_secs: i64,
    /// The part of that in which other goals were ready to start. None if that is not known for all of it
    pub ready_secs: Option<i64>,
}

/// Goals that had not started although their `after` was met. They are not under way, so [`Insights::waiting`] and
/// [`InLine`] leave them out. The history has only their number, and no names.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct NotStarted {
    /// How long they waited while all slots were taken. Unlike [`Slots::ready_secs`], this adds up over the goals. None if
    /// it is not known for all of that time
    pub waited_secs: Option<i64>,
    /// How many there were at the end. None if nobody knows
    pub end: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Person {
    #[serde(skip_serializing_if = "zero_wait")]
    pub parked_condition_secs: i64,
    /// All of the time at gates, also where somebody else had the next move
    pub gate_secs: i64,
    /// The part of that in which the follower said that others had the next move, and the one in which it said the worker
    pub others_secs: i64,
    pub worker_secs: i64,
    /// The part of that for quick decisions, and how many goals it was. Only where the person had the next move
    pub quick_secs: i64,
    pub quick_goals: usize,
    pub parked_secs: i64,
    /// How long nobody worked although a daemon ran, and a goal waited for the person: parked, or at a gate where the
    /// next move was not somebody else's
    pub alone_secs: i64,
    /// Where goals waited for the person, the longest first. This adds up to `parked_secs` and the part of `gate_secs`
    /// that is not in `others_secs` or `worker_secs`, less `parked_condition_secs`.
    pub waits: Vec<PersonWait>,
    /// Where goals at gates waited for somebody else, the longest first. This adds up to `others_secs` and `worker_secs`.
    pub elsewhere: Vec<ElsewhereWait>,
}

fn zero_wait(n: &i64) -> bool {
    *n == 0
}
impl Person {
    /// The time at gates in which the person had the next move
    pub fn own_gate_secs(&self) -> i64 {
        self.gate_secs - self.others_secs - self.worker_secs
    }
}

/// A goal waited for a person at a step, perhaps more than once.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PersonWait {
    pub goal: String,
    pub step: String,
    /// `gate` or `parked`
    pub state: State,
    pub quick_decision: bool,
    pub secs: i64,
    /// Is it there now, whenever the period ended?
    pub still: bool,
}

/// A goal at a gate waited for others or for its worker, as the follower said, perhaps more than once.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ElsewhereWait {
    pub goal: String,
    pub step: String,
    /// `others` or `worker`
    pub next: Next,
    pub secs: i64,
    /// Is it there now, and still waiting for the same?
    pub still: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct StepInsights {
    pub step: String,
    /// How many visits ended: the goal went on, was sent back, or left the queue. Not if it only waited to begin
    pub ended: usize,
    /// As in [`crate::times::StepTimes`], with the launch
    pub working: i64,
    /// For each resource, how long goals at this step had it
    pub held: BTreeMap<String, i64>,
    /// How many visits led on to the next step, if the commit is known at which the goal came to each of the two
    pub passed: usize,
    /// In how many of these it was the same one
    pub same_commit: usize,
    /// The checks that asked for a fix here
    pub fixes: Vec<Fixes>,
    /// How often a goal was sent back from here
    pub sent_back: usize,
}

/// Where the time of the goals of a theme went. What a goal did before it got the theme counts for the one before.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ThemeInsights {
    /// None for goals without one
    pub theme: Option<String>,
    /// How many were under way or got done
    pub goals: usize,
    pub done: usize,
    /// With launches and errands
    pub working_secs: i64,
    /// For a slot or a resource
    pub waited_secs: i64,
    /// At gates and parked, but not at gates where others or the worker had the next move
    pub person_secs: i64,
    /// At gates where others or the worker had the next move
    pub others_secs: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Fixes {
    pub check: String,
    pub times: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Suggestion {
    /// Drop a step that changes nothing, because a later one does the same again
    DropStep { step: String, repeated_by: String },
    /// Let a step begin although all slots are taken
    PastLimit { step: String },
    /// Let more goals work at once
    RaiseLimit { limit: u64 },
    /// Do not do that now
    KeepLimit { limit: u64 },
}

/// A cause that is worth a line, whatever step the goals waited before
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Cause {
    pub kind: Kind,
    pub name: Option<String>,
    pub used_by: Option<String>,
    pub holder: Option<Holder>,
    pub secs: i64,
    pub goals: BTreeSet<String>,
}

impl Insights {
    /// The causes that are worth a line, the largest first, and the seconds of all others
    pub fn causes(&self) -> (Vec<Cause>, i64) {
        self.causes_if(|cause| counts(cause.secs, &cause.goals))
    }

    /// The same with all that are known, also small ones. Few goals seldom have a cause that is worth a line.
    pub fn all_causes(&self) -> (Vec<Cause>, i64) {
        self.causes_if(|_| true)
    }

    /// Those that have a line: with too few goals for a suggestion, also small ones
    pub fn named_causes(&self) -> (Vec<Cause>, i64) {
        match self.why_not {
            Some(WhyNot::FewGoals) => self.all_causes(),
            _ => self.causes(),
        }
    }

    fn causes_if(&self, fits: impl Fn(&Cause) -> bool) -> (Vec<Cause>, i64) {
        let mut causes: Vec<Cause> = Vec::new();
        for part in &self.waiting {
            let same = |cause: &&mut Cause| {
                (cause.kind, &cause.name, &cause.used_by, cause.holder)
                    == (part.kind, &part.name, &part.used_by, part.holder)
            };
            match causes.iter_mut().find(same) {
                Some(cause) => {
                    cause.secs += part.secs;
                    cause.goals.extend(part.goals.iter().cloned());
                }
                None => causes.push(Cause {
                    kind: part.kind,
                    name: part.name.clone(),
                    used_by: part.used_by.clone(),
                    holder: part.holder,
                    secs: part.secs,
                    goals: part.goals.clone(),
                }),
            }
        }
        causes.retain(|cause| cause.kind != Kind::Other && fits(cause));
        causes.sort_by_key(|cause| Reverse(cause.secs));
        let shown: i64 = causes.iter().map(|cause| cause.secs).sum();
        (causes, self.waited() - shown)
    }

    pub fn waited(&self) -> i64 {
        self.waiting.iter().map(|part| part.secs).sum()
    }

    /// The part of that for what parked goals held
    pub fn held_by_parked(&self) -> i64 {
        let held = self.waiting.iter();
        let held = held.filter(|part| part.holder == Some(Holder::Parked));
        held.map(|part| part.secs).sum()
    }

    /// Is it unknown for too much of the time where goals were?
    pub fn has_holes(&self) -> bool {
        self.unknown_secs * HOLES_PART > self.known_secs + self.unknown_secs
    }

    pub fn worked(&self) -> i64 {
        self.steps.iter().map(|step| step.working).sum()
    }

    /// How long goals waited before a step for nothing but a slot, and which ones
    pub fn for_a_slot(&self, step: &str) -> (i64, BTreeSet<&String>) {
        let parts = self.waiting.iter();
        let parts = parts.filter(|part| part.kind == Kind::Slot && part.before == step);
        parts.fold((0, BTreeSet::new()), |(secs, mut goals), part| {
            goals.extend(&part.goals);
            (secs + part.secs, goals)
        })
    }

    pub fn step(&self, name: &str) -> Option<&StepInsights> {
        self.steps.iter().find(|step| step.step == name)
    }
}

/// Is this much waiting worth a line?
fn counts<T>(secs: i64, goals: &BTreeSet<T>) -> bool {
    goals.len() >= CAUSE_GOALS && secs >= CAUSE_SECS
}

/// Look at a period. `queue` is how things are now, and was read at the time `as_of`. `past` has to be all of the
/// history, because a goal can have waited since before the period. If it has lines from after `as_of`, these are right
/// and not the queue. `cards` is None if they could not be read.
pub fn find(
    past: &Past,
    queue: &Queue,
    cards: Option<&Record>,
    config: &Config,
    asked: Period,
    as_of: Time,
) -> Insights {
    let begin = past.since.map_or(asked.from, |since| since.max(asked.from));
    let known = past.since.is_some() && begin < asked.to;
    let period = match known {
        true => Period {
            from: begin,
            ..asked
        },
        false => asked,
    };
    let Places {
        mut stays,
        halts,
        holes,
        mut now,
    } = places(past, queue, config, period, as_of);
    // Without a history, nobody knows which cards were answered with a decision.
    let independent = cards
        .filter(|_| !known)
        .map(|r| Record {
            since: r.since,
            pending: Vec::new(),
            cards: r
                .cards
                .iter()
                .filter(|k| k.card.goal.is_none())
                .cloned()
                .collect(),
        })
        .filter(|r| {
            r.cards
                .iter()
                .any(|k| k.card.rest.contains_key("wait_history"))
        });
    let cards = cards.filter(|_| known).or(independent.as_ref());
    if let Some(record) = cards {
        for stay in stays
            .iter_mut()
            .chain(&mut now)
            .filter(|s| s.state == State::Parked)
        {
            card_times::park_turns(record, stay, as_of, past);
        }
    }
    let runs = limits(past, config, period);
    let mut found = Insights {
        from: period.from,
        to: period.to,
        complete: false,
        why_not: None,
        moved: 0,
        known_secs: stays.iter().map(|stay| stay.within(period)).sum(),
        unknown_secs: holes.iter().map(|hole| hole.to - hole.from).sum(),
        limits: runs,
        done: Vec::new(),
        waiting: Vec::new(),
        in_line: in_line(&stays, period),
        slots: Slots::default(),
        not_started: NotStarted::default(),
        person: Person::default(),
        park_reasons: Vec::new(),
        cards: cards.and_then(|cards| card_times::find(cards, &halts, past, queue, period)),
        steps: Vec::new(),
        themes: Vec::new(),
        suggestions: Vec::new(),
    };
    if let (Some(record), Some(card_report)) = (cards, found.cards.as_mut()) {
        card_report.action =
            card_times::action::report(record, &halts, past, &now, period, as_of, queue);
    }
    let mut steps = Steps::default();
    walk(past, &stays, config, period, &mut found, &mut steps);
    let at_end = |stay: &Stay| Whose::of(stay.next_at((period.to - 1).max(stay.from)));
    for wait in &mut found.person.waits {
        let same = |stay: &Stay| {
            (&stay.goal, &stay.step, stay.state, stay.quick_decision)
                == (&wait.goal, &wait.step, wait.state, wait.quick_decision)
                && at_end(stay) == Whose::Person
        };
        wait.still = now.iter().any(same);
    }
    for wait in &mut found.person.elsewhere {
        let same = |stay: &Stay| {
            (&stay.goal, &stay.step, stay.state) == (&wait.goal, &wait.step, State::Gate)
                && at_end(stay) == Whose::of(Some(wait.next))
        };
        wait.still = now.iter().any(same);
    }
    if period.to == as_of {
        // A goal that somebody adds is in no line of the history until another one moves.
        found.not_started.end = Some(queue.ready_to_start(config));
    }
    visits(past, period, &mut found, &mut steps);
    found.steps = steps.in_order();
    found.themes = themes(past, &stays, &found.done, period);

    found.complete = known && found.unknown_secs == 0;
    found.why_not = match () {
        _ if !known => Some(WhyNot::NoHistory),
        _ if found.moved < GOALS_MIN => Some(WhyNot::FewGoals),
        _ if found.has_holes() => Some(WhyNot::Holes),
        _ => None,
    };
    if found.why_not.is_none() {
        found.suggestions = suggestions(&found, queue, config);
    }
    found
}

impl Stay {
    /// How much of the period it took
    fn within(&self, period: Period) -> i64 {
        let to = self.to.map_or(period.to, |to| to.min(period.to));
        (to - self.from.max(period.from)).max(0)
    }

    fn lasts(&self, time: Time) -> bool {
        self.to.is_none_or(|to| to > time)
    }

    /// How much of the period it took for the person, for others and for the worker.
    fn split(&self, period: Period) -> [i64; 3] {
        let to = self.to.map_or(period.to, |to| to.min(period.to));
        let from = self.from.max(period.from);
        let mut sums = [0; 3];
        if !matches!(self.state, State::Gate | State::Parked) {
            sums[0] = (to - from).max(0);
            return sums;
        }
        let mut cuts: Vec<Time> = self.turns.iter().map(|(at, _)| *at).collect();
        cuts.extend([from, to]);
        cuts.retain(|at| (from..=to).contains(at));
        cuts.sort_unstable();
        cuts.dedup();
        for part in cuts.windows(2) {
            sums[Whose::of(self.next_at(part[0])) as usize] += part[1] - part[0];
        }
        sums
    }

    fn takes_slot(&self) -> bool {
        matches!(self.state, State::Starting | State::Working)
    }

    /// What the goal did with the resources that it had. A gate counts as keeping none: its line lists those of a gate
    /// with `hold` and those that the gate itself names, and does not say which.
    fn holder(&self, config: &Config) -> Option<Holder> {
        match self.state {
            State::Starting | State::Working => Some(Holder::Working),
            State::Errand => Some(Holder::Errand),
            State::Parked if config.park_holds => Some(Holder::Parked),
            State::Parked | State::Waiting | State::Gate => None,
        }
    }
}

struct Places {
    /// Where goals were in the period, in the order in which they came there
    stays: Vec<Stay>,
    /// When goals were at gates or parked, at any time
    halts: Vec<Halt>,
    /// When nobody knows it
    holes: Vec<Hole>,
    /// Where they are now, also if they came there after the period
    now: Vec<Stay>,
}

/// Whose the time at a gate was, by what the follower said. Anything but `others` or `worker` is the person's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Whose {
    Person = 0,
    Others = 1,
    Worker = 2,
}

impl Whose {
    fn of(next: Option<Next>) -> Whose {
        match next {
            Some(Next::Others) => Whose::Others,
            Some(Next::Worker) => Whose::Worker,
            _ => Whose::Person,
        }
    }
}

/// Where goals were. The end of what the
/// history knows last about a goal depends on the queue.
fn places(past: &Past, queue: &Queue, config: &Config, period: Period, as_of: Time) -> Places {
    let mut last: HashMap<&str, Time> = HashMap::new();
    // The same without fixes, after which a goal stays where it is
    let mut arrived: HashMap<&str, Time> = HashMap::new();
    for line in &past.moves {
        last.insert(&line.goal, line.at);
        if line.event != "fix" {
            arrived.insert(&line.goal, line.at);
        }
    }
    let newer = |id: &str| last.get(id).is_some_and(|at| *at >= as_of);
    let mut stays: Vec<Stay> = Vec::new();
    let mut holes = past.holes.clone();
    let mut hole = |goal: &str, from: Time, to: Time| {
        let goal = goal.into();
        holes.push(Hole { goal, from, to });
    };
    let mut open: HashMap<&str, &Stay> = HashMap::new();
    for stay in &past.stays {
        match stay.to {
            Some(_) => stays.push(stay.clone()),
            None => {
                open.insert(&stay.goal, stay);
            }
        }
    }
    for goal in queue.goals().iter().filter(|goal| !newer(goal.id())) {
        let stay = open.get(goal.id());
        let Some(here) = present(goal, config, as_of) else {
            // An older pefleet has done the last steps, or a person has edited the queue.
            if let (Some(stay), Status::Done { at: Some(at), .. }) = (stay, goal.status()) {
                hole(goal.id(), stay.from, at);
            }
            continue;
        };
        // An older copy of the queue, perhaps one that a person has put back
        let left = arrived.get(goal.id()).copied();
        if here
            .since
            .is_some_and(|since| left.is_some_and(|left| since < left))
        {
            stays.extend(stay.map(|stay| (*stay).clone()));
            continue;
        }
        let begin = stay.map(|stay| stay.from).or_else(|| {
            // It was not under way then, so it has started since. At the latest, that was when its own record began.
            let seen = last.get(goal.id()).copied().or(past.since);
            seen.max(goal.times(as_of).since)
        });
        let since = here.since.unwrap_or(as_of);
        hole(goal.id(), begin.unwrap_or(since), since);
        let said = here.next;
        let mut here = Stay::of(here);
        if let Some(here) = &mut here {
            // The queue knows only the theme that the goal has by now, and what the follower says now.
            match stay {
                Some(stay)
                    if (here.from, &here.step, here.state)
                        == (stay.from, &stay.step, stay.state) =>
                {
                    here.theme.clone_from(&stay.theme);
                    here.turns.clone_from(&stay.turns);
                }
                // Without a line about it, nobody knows what the follower said before.
                _ => here.turns.iter_mut().for_each(|turn| turn.1 = None),
            }
            // A line about it can be missing, such as at a gate that it came to before an update. Since when the
            // follower has said it, the queue knows.
            let since = goal.next_move(config).map_or(as_of, |known| known.since);
            here.turn(since.min(as_of), said);
            if !config.follow_source.is_empty()
                && let Some(known) = goal.next_move(config)
            {
                let expires = known
                    .at
                    .saturating_add(config.watch_secs.saturating_mul(2).max(30));
                if expires <= as_of {
                    here.turn(expires, None);
                }
            }
        }
        stays.extend(here);
    }
    // What the queue does not know yet. If it has forgotten the goal without a line, nobody knows how long it was
    // there, and it may have been gone at once.
    let new = open.into_values().filter(|stay| newer(&stay.goal));
    stays.extend(new.cloned());

    let now = stays.iter().filter(|stay| stay.to.is_none());
    let now = now.cloned().collect();
    stays.sort_by(|a, b| (a.from, &a.goal).cmp(&(b.from, &b.goal)));
    let halts = card_times::halts(&stays);
    stays.retain(|stay| stay.within(period) > 0);
    for hole in &mut holes {
        hole.from = hole.from.max(period.from);
        hole.to = hole.to.min(period.to);
    }
    holes.retain(|hole| hole.from < hole.to);
    Places {
        stays,
        halts,
        holes,
        now,
    }
}

/// The daemon whose settings counted at a time: the one that runs, or the last one
fn run_at(past: &Past, time: Time) -> Option<&Run> {
    let mut runs = past.runs.iter().rev();
    runs.find(|run| run.from <= time)
}

fn limit_at(past: &Past, config: &Config, time: Time) -> u64 {
    let settings = u64::try_from(config.max_parallel).unwrap_or(u64::MAX);
    run_at(past, time).map_or(settings, |run| run.limit)
}

fn limits(past: &Past, config: &Config, period: Period) -> Vec<Limit> {
    let first = Limit {
        at: period.from,
        limit: limit_at(past, config, period.from),
    };
    let mut limits = vec![first];
    let runs = past.runs.iter();
    for run in runs.filter(|run| period.from < run.from && run.from < period.to) {
        if limits.last().is_some_and(|last| last.limit != run.limit) {
            limits.push(Limit {
                at: run.from,
                limit: run.limit,
            });
        }
    }
    limits
}

fn in_line(stays: &[Stay], period: Period) -> InLine {
    let waiting = || stays.iter().filter(|stay| stay.state == State::Waiting);
    InLine {
        start: waiting().filter(|stay| stay.from <= period.from).count(),
        end: waiting().filter(|stay| stay.lasts(period.to - 1)).count(),
    }
}

/// The numbers of the steps, with the first position at which a goal had each of them
#[derive(Default)]
struct Steps(BTreeMap<String, (usize, StepInsights)>);

impl Steps {
    fn at(&mut self, name: &str, index: usize) -> &mut StepInsights {
        let new = || {
            let step = name.to_string();
            let numbers = StepInsights {
                step,
                ..StepInsights::default()
            };
            (index, numbers)
        };
        let (first, step) = self.0.entry(name.into()).or_insert_with(new);
        *first = index.min(*first);
        step
    }

    fn in_order(self) -> Vec<StepInsights> {
        let mut steps: Vec<(usize, StepInsights)> = self.0.into_values().collect();
        steps.sort_by_key(|(index, _)| *index);
        steps.into_iter().map(|(_, step)| step).collect()
    }
}

/// One combination in [`Insights::waiting`]
type Why = (
    String,
    Kind,
    Option<String>,
    Option<String>,
    Option<Holder>,
    bool,
);

/// Go from one change to the next. In between nothing changes, so each stretch counts once.
fn walk(
    past: &Past,
    stays: &[Stay],
    config: &Config,
    period: Period,
    found: &mut Insights,
    steps: &mut Steps,
) {
    let mut cuts = vec![period.from, period.to];
    cuts.extend(stays.iter().flat_map(|s| [Some(s.from), s.to]).flatten());
    let runs = past.runs.iter();
    cuts.extend(runs.flat_map(|run| [Some(run.from), run.to]).flatten());
    cuts.extend(past.moves.iter().map(|line| line.at));
    cuts.extend(stays.iter().flat_map(|s| s.turns.iter().map(|(at, _)| *at)));
    cuts.retain(|at| (period.from..=period.to).contains(at));
    cuts.sort_unstable();
    cuts.dedup();

    let mut coming = stays.iter().peekable();
    // The clock can have been set back.
    let mut lines: Vec<&Move> = past.moves.iter().collect();
    lines.sort_by_key(|line| line.at);
    let mut lines = lines.into_iter().peekable();
    let mut here: Vec<&Stay> = Vec::new();
    let mut ready = None;
    let mut ready_secs = Some(0);
    let mut not_started_secs = Some(0_i64);
    let mut for_person: BTreeMap<(&str, &str, State, bool), (i64, Time)> = BTreeMap::new();
    let mut for_others: BTreeMap<(&str, &str, Next), (i64, Time)> = BTreeMap::new();
    let mut quick_goals: BTreeSet<&str> = BTreeSet::new();
    let mut waiting: BTreeMap<Why, (i64, BTreeSet<String>)> = BTreeMap::new();
    for stretch in cuts.windows(2) {
        let (from, secs) = (stretch[0], stretch[1] - stretch[0]);
        here.retain(|stay| stay.lasts(from));
        while let Some(stay) = coming.next_if(|stay| stay.from <= from) {
            here.extend(Some(stay).filter(|stay| stay.lasts(from)));
        }
        while let Some(line) = lines.next_if(|line| line.at <= from) {
            ready = line.ready;
        }

        let run = run_at(past, from);
        let taken = here.iter().filter(|stay| stay.takes_slot()).count();
        let full = u64::try_from(taken).unwrap_or(u64::MAX) >= limit_at(past, config, from);
        if full {
            found.slots.full_secs += secs;
            let more = ready.map(|ready| if ready > 0 { secs } else { 0 });
            ready_secs = ready_secs.zip(more).map(|(sum, more)| sum + more);
            let each =
                ready.map(|ready| secs.saturating_mul(i64::try_from(ready).unwrap_or(i64::MAX)));
            not_started_secs = not_started_secs
                .zip(each)
                .map(|(sum, each)| sum.saturating_add(each));
        }
        let places = |name: &String| {
            let known = run.and_then(|run| run.places.as_ref());
            let places = known.unwrap_or(&config.places).get(name);
            places.map_or(1, |places| places.get())
        };

        for stay in &here {
            let step = steps.at(&stay.step, stay.index);
            if stay.takes_slot() {
                step.working += secs;
            }
            if stay.holder(config).is_some() {
                for name in &stay.resources {
                    *step.held.entry(name.clone()).or_default() += secs;
                }
            }
            let said = stay.next_at(from);
            let whose = match stay.state {
                State::Gate | State::Parked => Whose::of(said),
                _ => Whose::Person,
            };
            if stay.state == State::Parked && whose == Whose::Others {
                found.person.parked_secs += secs;
                found.person.parked_condition_secs += secs;
                continue;
            }
            if matches!(stay.state, State::Gate | State::Parked) {
                let (goal, step) = (stay.goal.as_str(), stay.step.as_str());
                let (sum, _) = match (whose, said) {
                    (Whose::Person, _) | (_, None) => {
                        let place = (goal, step, stay.state, stay.quick_decision);
                        for_person.entry(place).or_insert((0, stay.from))
                    }
                    (_, Some(next)) => for_others
                        .entry((goal, step, next))
                        .or_insert((0, stay.from)),
                };
                *sum += secs;
            }
            match stay.state {
                State::Gate => {
                    found.person.gate_secs += secs;
                    match whose {
                        Whose::Others => found.person.others_secs += secs,
                        Whose::Worker => found.person.worker_secs += secs,
                        Whose::Person if stay.quick_decision => {
                            found.person.quick_secs += secs;
                            quick_goals.insert(&stay.goal);
                        }
                        Whose::Person => {}
                    }
                }
                State::Parked => found.person.parked_secs += secs,
                State::Waiting => {
                    let why = cause(stay, &here, places, full, config);
                    let (sum, goals) = waiting.entry(why).or_default();
                    *sum += secs;
                    goals.insert(stay.goal.clone());
                }
                State::Starting | State::Working | State::Errand => {}
            }
        }
        let is = |states: &[State]| here.iter().any(|stay| states.contains(&stay.state));
        let waits_for_person = here.iter().any(|stay| match stay.state {
            State::Parked | State::Gate => Whose::of(stay.next_at(from)) == Whose::Person,
            _ => false,
        });
        let alone = !is(&[State::Starting, State::Working, State::Errand])
            && waits_for_person
            && run.is_some_and(|run| run.to.is_none_or(|to| to > from));
        if alone {
            found.person.alone_secs += secs;
        }
    }
    found.slots.ready_secs = ready_secs;
    found.not_started = NotStarted {
        waited_secs: not_started_secs,
        end: ready,
    };
    let mut waits: Vec<_> = for_person.into_iter().collect();
    // Of those that were there for the whole period, the one that came first has waited longest.
    waits.sort_by_key(|(_, (secs, since))| (Reverse(*secs), *since));
    let waits =
        waits.into_iter().map(
            |((goal, step, state, quick_decision), (secs, _))| PersonWait {
                goal: goal.into(),
                step: step.into(),
                state,
                quick_decision,
                secs,
                still: false,
            },
        );
    found.person.waits = waits.collect();
    let mut elsewhere: Vec<_> = for_others.into_iter().collect();
    elsewhere.sort_by_key(|(_, (secs, since))| (Reverse(*secs), *since));
    let elsewhere = elsewhere
        .into_iter()
        .map(|((goal, step, next), (secs, _))| ElsewhereWait {
            goal: goal.into(),
            step: step.into(),
            next,
            secs,
            still: false,
        });
    found.person.elsewhere = elsewhere.collect();
    found.person.quick_goals = quick_goals.len();
    let waiting = waiting.into_iter().map(|(why, (secs, goals))| {
        let (before, kind, name, used_by, holder, slots_full) = why;
        Waiting {
            before,
            kind,
            name,
            used_by,
            holder,
            slots_full,
            secs,
            goals,
        }
    });
    found.waiting = waiting.collect();
    found.waiting.sort_by_key(|part| Reverse(part.secs));
}

/// What a goal waited for at a moment: the first of its resources that others had, or else a slot
fn cause(
    stay: &Stay,
    here: &[&Stay],
    places: impl Fn(&String) -> usize,
    full: bool,
    config: &Config,
) -> Why {
    let before = stay.step.clone();
    for name in &stay.resources {
        let has = |other: &&&Stay| other.goal != stay.goal && other.resources.contains(name);
        let holders = here.iter().filter(has);
        let holders = holders.filter_map(|other| Some((other, other.holder(config)?)));
        let holders: Vec<_> = holders.collect();
        if let Some((other, holder)) = holders.first()
            && holders.len() >= places(name)
        {
            let (name, step) = (name.clone(), other.step.clone());
            let kind = Kind::Resource;
            return (before, kind, Some(name), Some(step), Some(*holder), full);
        }
    }
    let kind = if full { Kind::Slot } else { Kind::Other };
    (before, kind, None, None, None, full)
}

/// Count what happened to goals, and what came of their visits to steps.
fn visits(past: &Past, period: Period, found: &mut Insights, steps: &mut Steps) {
    /// Where a goal is, and the commit at which it came there
    struct Visit<'a> {
        index: usize,
        step: &'a str,
        commit: Option<&'a String>,
    }
    let mut here: HashMap<&str, Visit> = HashMap::new();
    let mut moved: BTreeSet<&str> = BTreeSet::new();
    let mut parks: BTreeMap<ParkReason, (usize, BTreeSet<&str>)> = BTreeMap::new();
    for line in past.moves.iter().filter(|line| line.at < period.to) {
        let counts = line.at >= period.from;
        if line.event == "fix" {
            if let Some(check) = line.check.as_ref().filter(|_| counts) {
                add_fix(steps.at(&line.step, line.index), check);
            }
            continue;
        }
        if counts && (line.was.is_some() || line.state.is_some()) {
            moved.insert(&line.goal);
        }
        match line.event.as_str() {
            "park" if counts && !line.park_continues => {
                let code = line.park_reason_code.unwrap_or(ParkReason::Unknown);
                let (stops, goals) = parks.entry(code).or_default();
                *stops += 1;
                goals.insert(&line.goal);
            }
            "done" if counts && line.was.is_some() => found.done.push(Done {
                goal: line.goal.clone(),
                at: line.at,
                last_step: line.step.clone(),
            }),
            "reset" => found.done.retain(|done| done.goal != line.goal),
            _ => {}
        }
        let was = line.was.as_ref().and_then(|was| was.rsplit_once('/'));
        let visit = here.remove(line.goal.as_str());
        // Otherwise a line is missing in between.
        let visit = visit.filter(|visit| was.is_some_and(|(step, _)| step == visit.step));
        let back = line.event == "reject";
        // Where a line is missing, the work is not known either, so that visit does not count.
        if counts
            && let (Some((_, state)), Some(visit)) = (was, &visit)
            && state != "waiting"
            && (back || line.state.is_none() || visit.step != line.step)
        {
            steps.at(visit.step, visit.index).ended += 1;
        }
        if back
            && counts
            && let Some((step, _)) = was
        {
            let index = visit.as_ref().map_or(line.index, |visit| visit.index);
            steps.at(step, index).sent_back += 1;
        }
        if line.state.is_none() {
            continue;
        }
        let next = match visit {
            Some(visit) if !back && visit.step == line.step => visit,
            visit => {
                let on = visit.filter(|visit| !back && visit.index + 1 == line.index);
                let commits = on
                    .as_ref()
                    .and_then(|on| on.commit.zip(line.commit.as_ref()));
                if let (Some(on), Some((before, after)), true) = (on, commits, counts) {
                    let step = steps.at(on.step, on.index);
                    step.passed += 1;
                    step.same_commit += usize::from(before == after);
                }
                Visit {
                    index: line.index,
                    step: &line.step,
                    commit: line.commit.as_ref(),
                }
            }
        };
        here.insert(&line.goal, next);
    }
    found.moved = moved.len();
    found.park_reasons = parks
        .into_iter()
        .map(|(reason, (stops, goals))| ParkCount {
            reason,
            stops,
            goals: goals.len(),
        })
        .collect();
}

/// Add up for each theme what its goals did.
fn themes(past: &Past, stays: &[Stay], done: &[Done], period: Period) -> Vec<ThemeInsights> {
    let mut all: BTreeMap<Option<&str>, (BTreeSet<&str>, ThemeInsights)> = BTreeMap::new();
    for stay in stays {
        let (goals, sums) = all.entry(stay.theme.as_deref()).or_default();
        goals.insert(&stay.goal);
        let [own, others, worker] = stay.split(period);
        let sum = match stay.state {
            State::Starting | State::Working | State::Errand => &mut sums.working_secs,
            State::Waiting => &mut sums.waited_secs,
            State::Gate | State::Parked => {
                sums.others_secs += others + worker;
                &mut sums.person_secs
            }
        };
        *sum += own;
    }
    for done in done {
        let same =
            |line: &&Move| (line.at, &*line.event, &line.goal) == (done.at, "done", &done.goal);
        let line = past.moves.iter().find(same);
        let theme = line.and_then(|line| line.theme.as_deref());
        let (goals, sums) = all.entry(theme).or_default();
        goals.insert(&done.goal);
        sums.done += 1;
    }
    if all.keys().all(Option::is_none) {
        return Vec::new();
    }
    let themes = all.into_iter().map(|(theme, (goals, sums))| ThemeInsights {
        theme: theme.map(String::from),
        goals: goals.len(),
        ..sums
    });
    let mut themes: Vec<ThemeInsights> = themes.collect();
    themes.sort_by_key(|sums| (sums.theme.is_none(), Reverse(sums.working_secs)));
    themes
}

fn add_fix(step: &mut StepInsights, check: &str) {
    match step.fixes.iter_mut().find(|fixes| fixes.check == check) {
        Some(fixes) => fixes.times += 1,
        None => step.fixes.push(Fixes {
            check: check.into(),
            times: 1,
        }),
    }
}

// --- Suggestions ------------------------------------------------------------------

/// Only what the goals in the queue can still use. So a suggestion goes away once somebody has followed it.
fn suggestions(found: &Insights, queue: &Queue, config: &Config) -> Vec<Suggestion> {
    let mut all: Vec<Suggestion> = Vec::new();
    for goal in queue.goals() {
        let ahead = (0..goal.step_count()).filter(|i| is_ahead(goal, *i));
        for (i, step) in ahead.filter_map(|i| Some((i, goal.step(i)?))) {
            let name = step.name();
            let dropped = repeated_by(goal, i).filter(|_| changes_nothing(found, &name));
            all.extend(dropped.map(|repeated_by| Suggestion::DropStep {
                step: name.clone(),
                repeated_by,
            }));
            if needs_only_a_slot(found, goal, i) {
                all.push(Suggestion::PastLimit { step: name });
            }
        }
    }
    // Each step once, and dropping one comes first
    let key = |one: &Suggestion| match one {
        Suggestion::DropStep { step, .. } => (0, step.clone()),
        Suggestion::PastLimit { step } => (1, step.clone()),
        Suggestion::RaiseLimit { .. } | Suggestion::KeepLimit { .. } => (2, String::new()),
    };
    all.sort_by_key(key);
    all.dedup_by_key(|one| key(one));
    all.extend(about_the_limit(found, config));
    all
}

/// Does the goal still have to begin this step?
fn is_ahead(goal: &Goal, i: usize) -> bool {
    match goal.status() {
        Status::Done { .. } => false,
        Status::Pending | Status::Waiting { .. } => goal.step_idx() <= i,
        _ => goal.step_idx() < i,
    }
}

/// The checks of a step, and whether the goal goes on if they fail
fn checks(step: &Step) -> Vec<(String, bool)> {
    let checks = items(step.get("checks")).iter();
    let read = checks.map(|check| match check {
        Value::Object(_) => (text(get(check, "run")), get(check, "on_fail") == "warn"),
        _ => (text(check), false),
    });
    read.collect()
}

/// The later step that needs all that this one needs, and checks all that this one checks, at least as strictly
fn repeated_by(goal: &Goal, i: usize) -> Option<String> {
    let step = goal.step(i).filter(Step::is_work)?;
    let (resources, wanted) = (items(step.get("resources")), checks(&step));
    if resources.is_empty() || wanted.is_empty() {
        return None;
    }
    let later = (i + 1..goal.step_count()).filter_map(|i| goal.step(i));
    let mut later = later.filter(Step::is_work);
    let again = later.find(|later| {
        let has = items(later.get("resources"));
        let checks = checks(later);
        let covers = |(name, warns): &(String, bool)| {
            let mut same = checks.iter().filter(|(other, _)| other == name);
            same.any(|(_, only_warns)| *warns || !only_warns)
        };
        resources.iter().all(|name| has.contains(name)) && wanted.iter().all(covers)
    });
    again.map(|step| step.name())
}

/// Did goals wait for others at this step, which then left the work as it was?
fn changes_nothing(found: &Insights, name: &str) -> bool {
    let (causes, _) = found.causes();
    let mut causes = causes.iter().filter(|c| c.holder == Some(Holder::Working));
    causes.any(|cause| cause.used_by.as_deref() == Some(name))
        && found.step(name).is_some_and(|step| {
            step.passed >= VISITS_MIN && step.same_commit * 10 >= step.passed * SAME_OF_TEN
        })
}

/// Was the limit 0 for a while? Then goals waited because a person wanted it so.
fn was_closed(found: &Insights) -> bool {
    found.limits.iter().any(|limit| limit.limit == 0)
}

/// Is this the last step, with resources, and did goals wait before it although these were free?
fn needs_only_a_slot(found: &Insights, goal: &Goal, i: usize) -> bool {
    let last = i + 1 == goal.step_count();
    let fits = |step: &Step| {
        step.is_work() && !items(step.get("resources")).is_empty() && !step.flag("past_limit") && {
            let (secs, goals) = found.for_a_slot(&step.name());
            counts(secs, &goals)
        }
    };
    last && !was_closed(found) && goal.step(i).as_ref().is_some_and(fits)
}

fn about_the_limit(found: &Insights, config: &Config) -> Option<Suggestion> {
    if was_closed(found) {
        return None;
    }
    let span = found.to - found.from;
    let limit = found.limits.last()?.limit;
    if found.slots.full_secs * 10 < span * FULL_TENTHS {
        return None;
    }
    if found.waited() * WAITED_PART > found.worked() {
        return Some(Suggestion::KeepLimit { limit });
    }
    let ready = found.slots.ready_secs?;
    // Somebody may have raised it since.
    let raised = u64::try_from(config.max_parallel).is_ok_and(|now| now > limit);
    (ready * 2 > found.slots.full_secs && !raised).then_some(Suggestion::RaiseLimit { limit })
}

pub mod retro;
