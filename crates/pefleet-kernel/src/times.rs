//! Where the time of a goal goes: whole seconds for each step, divided by what the goal was doing.
//!
//! The record is the key `times` of a goal. It is brought up to date at one place, after every decision, by
//! comparing the goals before and after. So whatever changes a status does not have to know about it. It holds
//! sums and no list of changes, so it does not grow with rejections and errands.
//!
//! The record is only for people who look at it. No rule depends on it, and one that is damaged is read as far
//! as possible. It is never a reason to refuse anything.
//!
//! [`moves`] tells about the same changes one by one, for a history outside of the queue.

use crate::config::Config;
use crate::event::Event;
use crate::follow::Next;
use crate::json::{Map, get, int, items};
use crate::queue::{Goal, Queue, object_at};
use crate::status::{Status, Time};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// What a goal does with its time
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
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

    /// A step and a state as one text. See [`Move::was`].
    pub fn at(self, step: &str) -> String {
        format!("{step}/{}", self.key())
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
            Status::Running { .. } => State::Working,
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

/// Has the goal come to another place, or once more to the same one? It can be parked again at once.
fn has_moved(was: Option<&Goal>, goal: &Goal) -> bool {
    let to = Place::of(goal);
    let again = || to.is_some() && last_move(goal) > was.and_then(last_move);
    was.and_then(Place::of) != to || again()
}

/// Record what a decision has changed. `sent_back` says that the event was a rejection, which can lead to the same step
/// again.
pub(crate) fn record(before: &Queue, after: &mut Queue, sent_back: bool, now: Time) {
    let old = after.pairs(before);
    for (goal, was) in after.goals.iter_mut().zip(old) {
        // Without a new time, a goal that is parked again would look like the work of an older pefleet.
        if !has_moved(was, goal) {
            continue;
        }
        let (from, to) = (was.and_then(Place::of), Place::of(goal));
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

/// Stable history vocabulary. Only the final bucket includes unrecognized input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParkReason {
    AdoptedPark,
    ApprovalUnknown,
    ChangesAfterApproval,
    CheckBroken,
    CheckFailed,
    CheckLost,
    CheckPerson,
    CheckStuck,
    CheckWaitLimit,
    CheckWorkChanged,
    ConflictResolutionUnproven,
    DeliveryFailed,
    Dialog,
    ForeignCommits,
    LaunchFailed,
    LaunchInterrupted,
    RejectedWork,
    UnmetConditions,
    WorkerGone,
    WorkerRequest,
    WorkerStalled,
    WorkerTimeout,
    WorktreeMissing,
    Unknown,
}

impl ParkReason {
    /// Only these observations can refine a check asking for a person.
    pub const CHECK_OBSERVATIONS: &[Self] = &[
        Self::ApprovalUnknown,
        Self::ChangesAfterApproval,
        Self::ConflictResolutionUnproven,
        Self::ForeignCommits,
        Self::RejectedWork,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Self::AdoptedPark => "adopted_park",
            Self::ApprovalUnknown => "approval_unknown",
            Self::ChangesAfterApproval => "changes_after_approval",
            Self::CheckBroken => "check_broken",
            Self::CheckFailed => "check_failed",
            Self::CheckLost => "check_lost",
            Self::CheckPerson => "check_person",
            Self::CheckStuck => "check_stuck",
            Self::CheckWaitLimit => "check_wait_limit",
            Self::CheckWorkChanged => "check_work_changed",
            Self::ConflictResolutionUnproven => "conflict_resolution_unproven",
            Self::DeliveryFailed => "delivery_failed",
            Self::Dialog => "dialog",
            Self::ForeignCommits => "foreign_commits",
            Self::LaunchFailed => "launch_failed",
            Self::LaunchInterrupted => "launch_interrupted",
            Self::RejectedWork => "rejected_work",
            Self::UnmetConditions => "unmet_conditions",
            Self::WorkerGone => "worker_gone",
            Self::WorkerRequest => "worker_request",
            Self::WorkerStalled => "worker_stalled",
            Self::WorkerTimeout => "worker_timeout",
            Self::WorktreeMissing => "worktree_missing",
            Self::Unknown => "unknown",
        }
    }
}

fn continues<'de, D: Deserializer<'de>>(from: D) -> Result<bool, D::Error> {
    Ok(Value::deserialize(from)? == true)
}

fn park_code<'de, D: Deserializer<'de>>(from: D) -> Result<Option<ParkReason>, D::Error> {
    let value = Value::deserialize(from)?;
    Ok(if value.is_string() {
        ParkReason::deserialize(value).ok()
    } else {
        None
    })
}

/// What has happened to a goal: it has come to another step or state, or a check has asked for a fix. This is a line of
/// `history.jsonl`. Such a file outlasts many versions, so a key or an event keeps its meaning.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Move {
    #[serde(
        default,
        deserialize_with = "park_code",
        skip_serializing_if = "Option::is_none"
    )]
    pub park_reason_code: Option<ParkReason>,
    /// Beginning or ending an errand can advance last_move during the same park.
    #[serde(
        default,
        deserialize_with = "continues",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub park_continues: bool,
    /// Optional timing only. A malformed observation must not discard the move.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer_v1: Option<serde_json::Value>,
    /// A fresh first-step launch can follow a continuation through pending.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_since: Option<serde_json::Value>,
    /// No card text or result links in the shared history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_pr: Option<serde_json::Value>,
    pub at: Time,
    /// What has happened:
    ///
    /// - `launch`: the goal got its slot. `start`: the worker has its request. `wait`: for a slot or a resource.
    ///   `arrive`: at a gate.
    /// - `park`, `done`: whoever did it. So an approval of the last gate is `done`.
    /// - `approve`, `reject`, `continue`, `accept`: a person did this, or a verdict from outside, or the conditions of
    ///   a gate. `state` says what it led to.
    /// - `errand`: an errand begins. `return`: it is over, and the goal is where it was.
    /// - `reset`: the goal has to start anew. `remove`: it is gone from the queue.
    /// - `fix`: a check has asked for a fix. The goal stays where it is.
    pub event: String,
    pub goal: String,
    /// The theme that the goal has now. An older pefleet did not say it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    /// The step and the state until now, as in `land/waiting`. None if the goal was not under way
    pub was: Option<String>,
    /// Since when it was there. None if it was not under way, or if nobody knows. If `was` and this are not what the
    /// line before says, something in between is missing.
    pub since: Option<Time>,
    /// The step, its position and the number of steps. The goal may be gone when somebody reads this.
    pub step: String,
    pub index: usize,
    pub of: usize,
    pub gate: bool,
    /// Does the goal wait there for a quick decision? An older pefleet did not say so.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub quick_decision: bool,
    /// What the goal needs for this step or for its errand, or keeps at a gate with `hold`. Whether a goal that is
    /// parked or waits has it is not said here.
    pub resources: Vec<String>,
    /// None if the goal is not under way any more
    pub state: Option<State>,
    /// If the goal has come to another step, the commit at which it did, as in its key `reached`. That forgets: a
    /// second visit to the step replaces it.
    pub commit: Option<String>,
    /// How many goals have not started although their `after` is met. None if nobody knows
    pub ready: Option<usize>,
    /// The check that has asked for a fix
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<String>,
    /// At a gate: who has the next move, as the follower has said it at this stop. None without a follower, before its
    /// first answer, and for a goal that is not followed. An older pefleet did not say it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "word"
    )]
    pub next: Option<Next>,
}

/// A word of the follower in the history. One that is not known here is none, so that the line still counts.
fn word<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Next>, D::Error> {
    let value = Value::deserialize(from)?;
    Ok(value.as_str().and_then(Next::of))
}

/// The follower has said something else about a goal at a gate, which has not moved. This is a line of `history.jsonl`
/// with the event `turn`. It has no `step` on purpose: an older pefleet then cannot read it as a [`Move`], and passes
/// over it instead of ending the stay of the goal there.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Turn {
    pub at: Time,
    /// Always `turn`
    pub event: &'static str,
    pub goal: String,
    /// None if the follower no longer says anything about the goal
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<Next>,
}

impl Move {
    fn new(
        event: &str,
        was: Option<&Goal>,
        goal: &Goal,
        to: Option<Place>,
        config: &Config,
        now: Time,
    ) -> Move {
        let place = was.and_then(Place::of);
        let at_gate = to.as_ref().is_some_and(|to| to.state == State::Gate);
        let on_errand = to.as_ref().is_some_and(|to| to.state == State::Errand);
        // The errand of a done goal counts for its last gate.
        let gate = to.as_ref().filter(|_| on_errand);
        let gate = gate.and_then(|to| goal.step_pos(&to.step));
        let index = gate.unwrap_or_else(|| goal.step_idx());
        Move {
            at: now,
            event: event.into(),
            goal: goal.id().into(),
            theme: goal.theme().map(String::from),
            since: place.as_ref().and_then(|_| up_to(was, now).start),
            was: place.map(|was| was.state.at(&was.step)),
            step: to
                .as_ref()
                .map_or_else(|| goal.step_name(), |to| to.step.clone()),
            index,
            of: goal.step_count(),
            gate: goal.at_no_pr() || goal.step(index).is_some_and(|step| step.is_gate()),
            park_reason_code: None,
            park_continues: false,
            answer_v1: None,
            pending_since: was
                .filter(|g| event == "launch" && matches!(g.status(), Status::Pending))
                .and_then(|g| g.time("marked_by_human_at"))
                .map(Into::into),
            no_pr: None,
            quick_decision: at_gate && goal.needs_quick_decision(),
            resources: match on_errand {
                // It takes none if it only reads, so it has only what its gate keeps.
                true if goal.only_reads() && !goal.keeps_at_gate() => Vec::new(),
                false if !goal.keeps_at_gate() => goal.needs(),
                _ => goal.needs_after_work(),
            },
            state: to.map(|to| to.state),
            commit: arrival(was, goal, now),
            ready: None,
            check: None,
            next: at_gate.then(|| goal.next_word(config)).flatten(),
        }
    }
}

impl Goal {
    /// What the follower says at this stop, for the history
    fn next_word(&self, config: &Config) -> Option<Next> {
        self.next_move(config).and_then(|known| known.next)
    }
}

/// Where a goal is, in the form of a line of the history. `since` is about this place. None if it is not under way
pub fn present(goal: &Goal, config: &Config, now: Time) -> Option<Move> {
    let place = Place::of(goal)?;
    Some(Move::new(
        "present",
        Some(goal),
        goal,
        Some(place),
        config,
        now,
    ))
}

/// The commit at which a goal has come to another step just now. A rejection leaves the record of an earlier arrival.
fn arrival(was: Option<&Goal>, goal: &Goal, now: Time) -> Option<String> {
    // With another pipeline, another step can have the same position.
    let place = |goal: &Goal| (goal.step_idx(), goal.step_name());
    if was.is_some_and(|was| place(was) == place(goal)) {
        return None;
    }
    let reached = get(goal.get("reached"), &goal.step_name());
    let commit = get(reached, "commit").as_str();
    let commit = commit.filter(|_| number(get(reached, "at")) == Some(now));
    commit.map(String::from)
}

/// The check that has asked the worker of a goal for a fix with this event. The worker then has a new request for the
/// same step.
fn asked_for_fix(was: Option<&Goal>, goal: &Goal, event: &Event) -> Option<String> {
    let Event::CheckAnswered { goal: id, .. } = event else {
        return None;
    };
    let was = was.filter(|was| was.id() == id)?;
    let same = was.step_idx() == goal.step_idx();
    let check = was.running_check().map(|check| check.name);
    check.filter(|_| same && was.get("token") != goal.get("token"))
}

/// What a decision has done to the goals: first those that are gone, then the others, each in the order of their queue.
/// Another place in the queue is no move, so whoever is looked for is found by the ID.
pub fn moves(
    before: &Queue,
    after: &Queue,
    event: &Event,
    config: &Config,
    now: Time,
    parks: &std::collections::BTreeMap<String, ParkReason>,
) -> Vec<Move> {
    let old = after.pairs(before);
    let stays = |was: &Goal| old.iter().flatten().any(|old| std::ptr::eq(*old, was));
    let gone = before.goals().iter().filter(|was| !stays(was));
    let gone = gone.map(|was| Move::new("remove", Some(was), was, None, config, now));
    let mut moves: Vec<Move> = gone.collect();
    for (goal, &was) in after.goals().iter().zip(&old) {
        // `reset` of a done goal, and `done` of one that has not started
        let marked = was.is_some_and(|was| was.get("status") != goal.get("status"));
        if marked || has_moved(was, goal) {
            let to = Place::of(goal);
            let name = name_of(was, goal, to.as_ref(), event);
            let mut line = Move::new(name, was, goal, to, config, now);
            if name == "park" {
                line.park_reason_code = parks.get(goal.id()).copied();
                line.park_continues = line.park_reason_code.is_none()
                    && was.is_some_and(|old| {
                        matches!(old.status(), Status::Park { .. })
                            && old.get("parked_at") == goal.get("parked_at")
                    });
            }
            if goal.at_no_pr() && name == "arrive" {
                line.no_pr = Some(
                    serde_json::json!({"revision":goal.get("no_pr_request")["revision"],"decision":"pending"}),
                );
            } else if matches!(event,Event::AnswerNoPr{goal:id,..} if id==goal.id())
                && let Some(record) = goal
                    .get("no_pr_decisions")
                    .as_array()
                    .and_then(|all| all.last())
            {
                line.no_pr = Some(
                    serde_json::json!({"revision":record["revision"],"decision":record["decision"]}),
                );
            }
            moves.push(line);
        } else if let Some(check) = asked_for_fix(was, goal, event) {
            moves.push(Move {
                check: Some(check),
                ..Move::new("fix", was, goal, Place::of(goal), config, now)
            });
        }
    }
    let ready = (!moves.is_empty()).then(|| after.ready_to_start(config));
    for line in &mut moves {
        line.ready = ready;
    }
    moves
}

/// The goals at a gate for which a decision has changed only what the follower says. Those that have moved are in
/// [`moves`], whose lines say it.
pub fn turns(before: &Queue, after: &Queue, config: &Config, now: Time) -> Vec<Turn> {
    let old = after.pairs(before);
    let at_gate = |goal: &Goal| Place::of(goal).is_some_and(|place| place.state == State::Gate);
    let pairs = after.goals().iter().zip(&old);
    let pairs = pairs.filter_map(|(goal, was)| Some((goal, (*was)?)));
    let turned = pairs.filter(|(goal, was)| {
        let marked = was.get("status") != goal.get("status");
        at_gate(goal)
            && at_gate(was)
            && !marked
            && !has_moved(Some(was), goal)
            && was.next_word(config) != goal.next_word(config)
    });
    let turns = turned.map(|(goal, _)| Turn {
        at: now,
        event: "turn",
        goal: goal.id().into(),
        next: goal.next_word(config),
    });
    turns.collect()
}

/// What the follower says now about each goal at a gate, as lines `turn`. A daemon that starts with a follower writes
/// these, because one without a follower before it has ended every word in the history, and [`turns`] only tells a
/// change.
pub fn words(queue: &Queue, config: &Config, now: Time) -> Vec<Turn> {
    let at_gate = |goal: &&Goal| Place::of(goal).is_some_and(|place| place.state == State::Gate);
    let said = queue.goals().iter().filter(at_gate);
    let said = said.filter_map(|goal| Some((goal, goal.next_word(config)?)));
    let turns = said.map(|(goal, next)| Turn {
        at: now,
        event: "turn",
        goal: goal.id().into(),
        next: Some(next),
    });
    turns.collect()
}

impl Queue {
    /// How many goals have not started although their `after` is met. See [`Move::ready`].
    pub(crate) fn ready_to_start(&self, config: &Config) -> usize {
        // More slots would not help those that wait for room on a disk or for the end of a usage limit.
        let is_short = self.shortage().is_some();
        let ready = |goal: &&Goal| {
            let is_new = goal.status() == Status::Pending && self.unmet_after(goal).is_empty();
            is_new && !is_short && !self.waits_behind_limit(goal, &config.agent_kind)
        };
        self.goals().iter().filter(ready).count()
    }
}

/// What has happened to a goal that has moved. See [`Move::event`].
fn name_of(was: Option<&Goal>, goal: &Goal, to: Option<&Place>, event: &Event) -> &'static str {
    let stays = was.is_some_and(|was| was.get("status") == goal.get("status"));
    let state = match to {
        Some(Place { state, .. }) => state,
        None if stays => return "return",
        None if matches!(goal.status(), Status::Done { .. }) => return "done",
        None => return "reset",
    };
    let (id, by_person) = match event {
        Event::Approve { goal, .. } => (goal.as_str(), "approve"),
        Event::ConditionsAnswered { goal, .. } => (goal.as_str(), "approve"),
        Event::AnswerNoPr { goal, .. } | Event::Reject { goal, .. } => (goal.as_str(), "reject"),
        Event::Continue { goal, .. } => (goal.as_str(), "continue"),
        Event::Accept { goal, .. } => (goal.as_str(), "accept"),
        _ => ("", ""),
    };
    match state {
        State::Errand => "errand",
        State::Parked => "park",
        _ if id == goal.id() => by_person,
        State::Gate if stays => "return",
        State::Gate => "arrive",
        State::Starting => "launch",
        State::Working => "start",
        State::Waiting => "wait",
    }
}

/// How long a goal has spent where, up to a moment. In JSON, this is what `pefleet times --json` prints, so
/// docs/STABILITY.md promises the keys.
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_card_errand_keeps_the_same_park_at_both_ends() {
        let mut goal = json!({"id":"a","prompt":"x","status":"park","parked_at":5});
        let before = queue(goal.clone());
        goal["errand"] = json!({"at":7,"kind":"card"});
        let during = queue(goal.clone());
        goal["errand"] = Value::Null;
        goal["errands"] = json!([{"at":7,"ended_at":9,"kind":"card"}]);
        let after = queue(goal);
        for (from, to, now) in [(&before, &during, 7), (&during, &after, 9)] {
            let lines = moves(
                from,
                to,
                &Event::Start {},
                &Config::default(),
                now,
                &Default::default(),
            );
            assert_eq!(lines[0].event, "park");
            assert_eq!(json!(lines[0])["park_continues"], true);
        }
    }

    /// No event does both at the moment, so the data in `spec/` cannot say this.
    #[test]
    fn a_goal_that_is_gone_leaves_a_line_and_one_that_only_moves_does_not() {
        let goal = |id: &str| {
            json!({"id": id, "prompt": "x", "status": "running", "started_at": 5, "times":
                {"since": 1, "at": 5, "step": "main", "state": "working", "steps": {}}})
        };
        let queue = |ids: &[&str]| {
            let goals: Vec<Value> = ids.iter().map(|id| goal(id)).collect();
            Queue::from_json(json!({"goals": goals})).unwrap()
        };
        let lines = |before: &[&str], after: &[&str]| -> Vec<(String, String)> {
            let config = Config::default();
            let moves = moves(
                &queue(before),
                &queue(after),
                &Event::Start {},
                &config,
                9,
                &Default::default(),
            );
            let lines = moves.into_iter().map(|line| (line.event, line.goal));
            lines.collect()
        };
        assert_eq!(lines(&["a", "b", "c"], &["c", "a", "b"]), []);
        for gone in ["a", "b", "d"] {
            let mut left = vec!["d", "a", "c", "b"];
            left.retain(|id| *id != gone);
            let found = lines(&["a", "b", "c", "d"], &left);
            assert_eq!(found, [("remove".to_string(), gone.to_string())]);
        }
    }

    /// A goal at the gate `review`, with what the follower has said there last, and when
    fn at_gate(next: Option<&str>, at: Time) -> Value {
        let mut goal = json!({"id": "a", "prompt": "x", "status": "gate", "step": 1, "gate_since": 9000,
            "steps": [{"name": "impl", "prompt": "I"}, {"name": "review", "type": "gate"}],
            "times": {"since": 1, "at": 9000, "step": "review", "state": "gate", "steps": {}}});
        if let Some(next) = next {
            goal["next_move"] = json!({"next": next, "text": "t", "url": null, "since": at, "at": at, "told": [],
                "gate_since": 9000});
        }
        goal
    }

    fn queue(goal: Value) -> Queue {
        Queue::from_json(json!({"goals": [goal]})).unwrap()
    }

    fn follows() -> Config {
        Config {
            follows: true,
            ..Config::default()
        }
    }

    #[test]
    fn only_another_word_of_the_follower_is_a_turn() {
        let turns = |before: Option<&str>, after: Option<&str>, config: &Config| {
            let (before, after) = (queue(at_gate(before, 9100)), queue(at_gate(after, 9200)));
            let turns = turns(&before, &after, config, 9200);
            let turns = turns.into_iter().map(|turn| json!(turn));
            turns.collect::<Vec<Value>>()
        };
        let line = json!({"at": 9200, "event": "turn", "goal": "a", "next": "others"});
        assert_eq!(
            turns(Some("you"), Some("others"), &follows()),
            std::slice::from_ref(&line)
        );
        assert_eq!(turns(None, Some("others"), &follows()), [line]);
        let gone = json!({"at": 9200, "event": "turn", "goal": "a"});
        assert_eq!(turns(Some("others"), None, &follows()), [gone]);
        // Only a new `at`
        assert!(turns(Some("others"), Some("others"), &follows()).is_empty());
        assert!(turns(Some("you"), Some("others"), &Config::default()).is_empty());
    }

    #[test]
    fn a_daemon_with_a_follower_tells_what_it_says_at_each_gate() {
        let said = |next: Option<&str>, config: &Config| {
            let words = words(&queue(at_gate(next, 9100)), config, 9200);
            words
                .into_iter()
                .map(|turn| json!(turn))
                .collect::<Vec<Value>>()
        };
        let line = json!({"at": 9200, "event": "turn", "goal": "a", "next": "others"});
        assert_eq!(said(Some("others"), &follows()), [line]);
        assert!(said(None, &follows()).is_empty());
        assert!(said(Some("others"), &Config::default()).is_empty());
    }

    #[test]
    fn a_line_at_a_gate_says_what_the_follower_says_there() {
        let mut was = at_gate(Some("others"), 9100);
        was["errand"] =
            json!({"key": "k", "watcher": "w/x", "text": "fix", "at": 9300, "sent_at": 9301});
        let goal = at_gate(Some("others"), 9100);
        let (before, after) = (queue(was), queue(goal.clone()));
        let lines = moves(
            &before,
            &after,
            &Event::Start {},
            &follows(),
            9400,
            &Default::default(),
        );
        let lines: Vec<(String, Option<Next>)> = lines
            .into_iter()
            .map(|line| (line.event, line.next))
            .collect();
        assert_eq!(lines, [("return".to_string(), Some(Next::Others))]);
        let goal = &after.goals()[0];
        let here = present(goal, &follows(), 9400).unwrap();
        assert_eq!(here.next, Some(Next::Others));
        assert_eq!(present(goal, &Config::default(), 9400).unwrap().next, None);
    }
}
