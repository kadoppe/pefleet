//! Where the time of a goal goes: whole seconds for each step, divided by what the goal was doing.
//!
//! The record is the key `times` of a goal. It is brought up to date at one place, after every decision, by
//! comparing the goals before and after. So whatever changes a status does not have to know about it. It holds
//! sums and no list of changes, so it does not grow with rejections and errands.
//!
//! The record is only for people who look at it. No rule depends on it, and one that is damaged is read as far
//! as possible. It is never a reason to refuse anything.

use crate::json::{Map, get, int, items};
use crate::queue::{Goal, Queue, object_at};
use crate::status::{Status, Time};
use serde::Serialize;
use serde_json::Value;

/// What a goal does with its time
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// From the moment a goal gets its slot until the request has arrived, with the setup
    Starting,
    Working,
    /// For a slot or a resource, before a step begins or goes on
    Waiting,
    Parked,
    Gate,
    Errand,
}

impl State {
    fn key(self) -> &'static str {
        match self {
            State::Starting => "starting",
            State::Working => "working",
            State::Waiting => "waiting",
            State::Parked => "parked",
            State::Gate => "gate",
            State::Errand => "errand",
        }
    }
}

/// What counts at the moment. Nothing does for a goal that has not started, or is done.
#[derive(Clone, Debug, PartialEq)]
struct Place {
    step: String,
    state: State,
}

impl Place {
    fn of(goal: &Goal) -> Option<Place> {
        let status = goal.status();
        let stopped = matches!(status, Status::Gate { .. } | Status::Done { .. });
        if stopped && goal.has_errand() {
            let gate = goal.watch_gate().map(|gate| gate.name());
            return Some(Place {
                step: gate.unwrap_or_else(|| goal.step_name()),
                state: State::Errand,
            });
        }
        let state = match status {
            Status::Waiting { .. } => State::Waiting,
            Status::Launching => State::Starting,
            Status::Running { .. } | Status::Verifying { .. } => State::Working,
            Status::Park { .. } => State::Parked,
            Status::Gate { .. } => State::Gate,
            Status::Pending | Status::Done { .. } | Status::Other(_) => return None,
        };
        Some(Place {
            step: goal.step_name(),
            state,
        })
    }

    /// What the record has been counting
    fn recorded(record: &Map) -> Option<(&str, &str)> {
        Some((
            record.get("step")?.as_str()?,
            record.get("state")?.as_str()?,
        ))
    }
}

fn number(value: &Value) -> Option<Time> {
    value.is_number().then(|| int(value))
}

/// The newest of the times that are set when a goal comes to another place. All versions of pefleet set these.
/// An errand that has ended shows only in the list of errands.
fn last_move(goal: &Goal) -> Option<Time> {
    let keys = ["claimed_at", "step_started_at", "parked_at", "gate_since"];
    let times = keys.iter().filter_map(|key| number(goal.get(key)));
    let errands = items(goal.get("errands")).iter();
    let errands = errands.chain([goal.get("errand")]);
    let errands = errands.flat_map(|errand| ["at", "ended_at"].map(|key| get(errand, key)));
    times.chain(errands.filter_map(number)).max()
}

/// Since when the goal has been in its present state, as far as it shows without a record
fn known_start(goal: &Goal, state: State) -> Option<Time> {
    let time = |key| number(goal.get(key));
    match state {
        State::Gate => {
            let errands = items(goal.get("errands")).iter();
            let ended = errands.filter_map(|errand| number(get(errand, "ended_at")));
            time("gate_since").map(|since| ended.fold(since, Time::max))
        }
        State::Parked => time("parked_at"),
        State::Errand => number(get(goal.get("errand"), "at")),
        // A park since the step began was followed by a new request, the one that `started_at` is about.
        State::Working => match (time("step_started_at"), time("parked_at")) {
            (Some(began), parked) if parked.is_none_or(|parked| parked < began) => Some(began),
            _ => time("started_at"),
        },
        State::Starting | State::Waiting => None,
    }
}

/// The numbers of a step in a record
fn step_of<'a>(record: &'a mut Map, step: &str) -> &'a mut Map {
    object_at(object_at(record, "steps"), step)
}

fn add(record: &mut Map, step: &str, key: &str, more: i64) {
    if more > 0 {
        let step = step_of(record, step);
        let sum = step.get(key).map_or(0, int).saturating_add(more);
        step.insert(key.into(), sum.into());
    }
}

/// A record with everything in it up to now
struct Counted {
    record: Map,
    /// When what is counted at the moment began
    start: Option<Time>,
}

fn up_to(goal: Option<&Goal>, now: Time) -> Counted {
    let place = goal.and_then(Place::of);
    let known = goal.and_then(|goal| goal.get("times").as_object());
    let mut record = known.cloned().unwrap_or_default();
    let recorded = Place::recorded(&record);
    let same = recorded == place.as_ref().map(|p| (p.step.as_str(), p.state.key()));
    let stood_here = recorded.map(|(step, _)| step) == place.as_ref().map(|p| p.step.as_str());

    // An older pefleet moves goals without a record of it, for example a daemon from before an update. Then the
    // record counts something else, or a move is newer than it.
    let at = record.get("at").and_then(number);
    let moved = goal.and_then(last_move);
    if let Some(at) = at.filter(|at| same && moved.is_none_or(|moved| moved <= *at)) {
        if let Some(place) = &place {
            let passed = now.saturating_sub(at);
            add(&mut record, &place.step, place.state.key(), passed);
        }
        let start = place.is_some().then_some(at);
        return Counted { record, start };
    }

    // Never started, not even if a person has set it to done
    let untouched = |goal: &Goal| {
        let keys = ["claimed_at", "adopted", "times"];
        let status = goal.status();
        matches!(status, Status::Pending | Status::Done { .. })
            && keys.iter().all(|key| goal.get(key).is_null())
            && !goal.has_errand()
    };
    if !goal.is_some_and(untouched) {
        record.insert("partial".into(), true.into());
    }
    let mut start = None;
    if let (Some(goal), Some(place)) = (goal, &place) {
        let done = matches!(goal.status(), Status::Done { .. });
        if !done && !stood_here {
            add(&mut record, &place.step, "visits", 1);
        }
        // A start from before the last change of the record is about an earlier time in this state.
        let newer = |start: &Time| at.is_none_or(|at| *start >= at);
        start = known_start(goal, place.state).filter(newer);
        if let Some(start) = start {
            let passed = now.saturating_sub(start);
            add(&mut record, &place.step, place.state.key(), passed);
            if record.get("since").and_then(number).is_none() {
                record.insert("since".into(), start.into());
            }
        }
    }
    Counted { record, start }
}

/// Record what a decision has changed. Goals keep their order, and new ones are at the end. `sent_back` says that
/// the event was a rejection, which can lead to the same step again.
pub(crate) fn record(before: &Queue, after: &mut Queue, sent_back: bool, now: Time) {
    let mut old = before.goals().iter();
    for goal in &mut after.goals {
        let was = old.find(|was| was.id() == goal.id());
        let (from, to) = (was.and_then(Place::of), Place::of(goal));
        // A goal can be parked again at once. Its new time must not look like the work of an older pefleet.
        let moved = last_move(goal) > was.and_then(last_move);
        if from == to && (to.is_none() || !moved) {
            continue;
        }
        let mut record = up_to(was, now).record;
        if record.get("since").and_then(number).is_none() {
            record.insert("since".into(), now.into());
        }
        record.insert("at".into(), now.into());
        match to {
            Some(Place { step, state }) => {
                let arrived = sent_back || from.is_none_or(|from| from.step != step);
                if arrived && state != State::Errand {
                    add(&mut record, &step, "visits", 1);
                }
                record.insert("step".into(), step.into());
                record.insert("state".into(), state.key().into());
            }
            None => {
                record.shift_remove("step");
                record.shift_remove("state");
            }
        }
        goal.set("times", record);
    }
}

/// How long a goal has spent where, up to a moment. In JSON, this is what `pefleet times --json` prints, so
/// keys must keep their meaning.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Times {
    /// When the record begins. None if nothing is known
    pub since: Option<Time>,
    /// False if a part of the time is missing
    pub complete: bool,
    pub now: Option<Now>,
    /// The steps that the goal has come to, in its order
    pub steps: Vec<StepTimes>,
}

/// What is counted at the moment
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Now {
    pub step: String,
    pub state: State,
    pub since: Option<Time>,
}

/// Seconds. All but `starting`, which is a part of `working`, add up to the whole time of the step.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct StepTimes {
    pub step: String,
    /// How often the goal came to the step
    pub visits: i64,
    pub working: i64,
    pub starting: i64,
    pub waiting: i64,
    pub parked: i64,
    pub gate: i64,
    pub errand: i64,
}

impl Goal {
    pub fn times(&self, now: Time) -> Times {
        let Counted { record, start } = up_to(Some(self), now);
        let place = Place::of(self);
        let recorded = record.get("steps").and_then(Value::as_object);
        let mut steps = recorded.cloned().unwrap_or_default();
        if let Some(place) = &place {
            object_at(&mut steps, &place.step);
        }
        let names = (0..self.step_count()).filter_map(|i| self.step(i));
        let mut names: Vec<String> = names.map(|step| step.name()).collect();
        // Each once, also in a damaged goal that has a name twice
        let mut seen = Vec::new();
        names.retain(|name| {
            let new = steps.contains_key(name) && !seen.contains(name);
            seen.push(name.clone());
            new
        });
        // Steps that the goal no longer has, because a person has edited it
        let gone = steps.keys().filter(|name| !names.contains(name));
        let gone: Vec<String> = gone.cloned().collect();
        names.extend(gone);
        Times {
            since: record.get("since").and_then(number),
            complete: record.get("partial").is_none_or(|partial| *partial != true),
            now: place.map(|Place { step, state }| Now {
                step,
                state,
                since: start,
            }),
            steps: names
                .iter()
                .map(|n| StepTimes::read(n, &steps[n]))
                .collect(),
        }
    }
}

impl StepTimes {
    fn read(step: &str, numbers: &Value) -> StepTimes {
        let number = |key| int(get(numbers, key));
        StepTimes {
            step: step.into(),
            visits: number("visits"),
            working: number("working").saturating_add(number("starting")),
            starting: number("starting"),
            waiting: number("waiting"),
            parked: number("parked"),
            gate: number("gate"),
            errand: number("errand"),
        }
    }
}
