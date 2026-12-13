//! What `pefleet times` prints.

use pefleet_kernel::text::fmt_secs;
use pefleet_kernel::times::{State, StepTimes, Times};
use pefleet_kernel::{Goal, Status, Time};
use serde_json::{Value, json};

use crate::engine::local_time;
use crate::list::{align, escape};

/// One goal for outside programs. The README says what the keys mean, and promises that this stays so.
pub fn json(goal: &Goal, now: Time) -> Value {
    let mut line = json!({"goal": goal.id(), "status": goal.get("status"), "as_of": now});
    let times = json!(goal.times(now));
    if let (Value::Object(line), Value::Object(times)) = (&mut line, times) {
        line.extend(times);
    }
    line
}

/// A row for each goal
pub fn of_goals(goals: &[Goal], now: Time) -> String {
    let head = ["GOAL"].into_iter().chain(STATES).chain(["NOTE"]);
    let rows = goals.iter().map(|goal| {
        let times = goal.times(now);
        let place = times.now.as_ref();
        let place = place.map(|at| format!("now at {}: {}", at.step, in_words(at.state)));
        let notes: Vec<String> = place.into_iter().chain(gap(goal, &times)).collect();
        let mut row = vec![goal.id().into()];
        row.extend(durations(&total(&times)));
        row.push(or_dash(notes.join("; ")));
        row
    });
    table(head, rows)
}

/// A row for each step of a goal, and their sum
pub fn of_steps(goal: &Goal, now: Time) -> String {
    let head = ["STEP", "VISITS"].into_iter().chain(STATES).chain(["NOTE"]);
    let times = goal.times(now);
    let steps = times.steps.iter().map(|step| {
        let here = times.now.as_ref().filter(|at| at.step == step.step);
        let note = here.map(|at| format!("now: {}", in_words(at.state)));
        let mut row = vec![step.step.clone(), step.visits.to_string()];
        row.extend(durations(step));
        row.push(or_dash(note.unwrap_or_default()));
        row
    });
    let mut sum = vec!["total".to_string(), "-".into()];
    sum.extend(durations(&total(&times)));
    sum.push(or_dash(gap(goal, &times).unwrap_or_default()));
    table(head, steps.chain([sum]))
}

const STATES: [&str; 5] = ["WORKING", "WAITING", "PARKED", "GATE", "ERRANDS"];

fn durations(step: &StepTimes) -> [String; 5] {
    let all = [
        step.working,
        step.waiting,
        step.parked,
        step.gate,
        step.errand,
    ];
    all.map(|secs| match secs {
        0 => "-".into(),
        _ => fmt_secs(secs),
    })
}

fn total(times: &Times) -> StepTimes {
    let mut total = StepTimes::default();
    for step in &times.steps {
        for (sum, secs) in [
            (&mut total.working, step.working),
            (&mut total.waiting, step.waiting),
            (&mut total.parked, step.parked),
            (&mut total.gate, step.gate),
            (&mut total.errand, step.errand),
        ] {
            *sum = sum.saturating_add(secs);
        }
    }
    total
}

/// What there is to say if the numbers are not everything
fn gap(goal: &Goal, times: &Times) -> Option<String> {
    match (times.complete, times.since) {
        (true, Some(_)) => None,
        (true, None) if goal.status() == Status::Pending => Some("not started".into()),
        (true, None) => Some("never started".into()),
        (false, None) => Some("not recorded".into()),
        (false, Some(since)) => Some(format!("incomplete, recorded since {}", local_time(since))),
    }
}

fn in_words(state: State) -> &'static str {
    match state {
        State::Starting => "starting",
        State::Working => "working",
        State::Waiting => "waiting",
        State::Parked => "parked",
        State::Gate => "at the gate",
        State::Errand => "on an errand",
    }
}

fn or_dash(text: String) -> String {
    if text.is_empty() { "-".into() } else { text }
}

fn table(
    head: impl Iterator<Item = &'static str>,
    rows: impl Iterator<Item = Vec<String>>,
) -> String {
    let head = head.map(String::from).collect();
    let rows = std::iter::once(head).chain(rows);
    let rows: Vec<Vec<String>> = rows
        .map(|row: Vec<String>| row.iter().map(|cell| escape(cell)).collect())
        .collect();
    align(&rows)
}
