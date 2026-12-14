//! What `pefleet times` prints.

use pefleet_kernel::text::fmt_secs;
use pefleet_kernel::times::{State, StepTimes, Times};
use pefleet_kernel::usage::{GoalUsage, Tokens, Usage};
use pefleet_kernel::{Goal, Status, Time};
use serde_json::{Value, json};

use crate::engine::local_time;
use crate::list::{align, escape};
use crate::tokens::fmt_tokens;

/// One goal for outside programs, with its tokens if they are given. docs/REPORTS.md says what the keys mean, and
/// docs/STABILITY.md promises that this stays so, except for the tokens.
pub fn json(goal: &Goal, usage: Option<&GoalUsage>, now: Time) -> Value {
    let mut line = json!({"goal": goal.id(), "status": goal.get("status"), "as_of": now});
    let mut times = goal.times(now);
    if let Some(usage) = usage {
        add_steps(goal, &mut times, usage);
    }
    let mut times = json!(times);
    if let Some(usage) = usage {
        line["tokens_complete"] = usage.complete.into();
        for step in times["steps"].as_array_mut().into_iter().flatten() {
            step["tokens"] = match step["step"].as_str().and_then(|name| used_by(usage, name)) {
                Some(used) => json!(used),
                None => json!({}),
            };
        }
    }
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

/// A row for each goal, with the time of its work and the tokens that this took
pub fn tokens_of_goals(goals: &[Goal], usage: &[GoalUsage], now: Time) -> String {
    let head = ["GOAL"].into_iter().chain(KINDS).chain(["NOTE"]);
    let rows = goals.iter().zip(usage).map(|(goal, usage)| {
        let times = goal.times(now);
        let total_used = usage.total();
        let mut row = vec![goal.id().into()];
        row.extend(work_and_tokens(&total(&times), Some(&total_used)));
        let place = times.now.as_ref();
        let place = place.map(|at| format!("now at {}: {}", at.step, in_words(at.state)));
        let notes = place.into_iter().chain(models(total_used.as_ref()));
        row.push(note(notes.chain(gaps(goal, &times, usage))));
        row
    });
    table(head, rows)
}

/// The same for the steps of a goal, and their sum
pub fn tokens_of_steps(goal: &Goal, usage: &GoalUsage, now: Time) -> String {
    let head = ["STEP"].into_iter().chain(KINDS).chain(["NOTE"]);
    let mut times = goal.times(now);
    add_steps(goal, &mut times, usage);
    let steps = times.steps.iter().map(|step| {
        let used = used_by(usage, &step.step);
        let mut row = vec![step.step.clone()];
        row.extend(work_and_tokens(step, used));
        let here = times.now.as_ref().filter(|at| at.step == step.step);
        let here = here.map(|at| format!("now: {}", in_words(at.state)));
        let unknown = used.filter(|used| used.is_none());
        let unknown = unknown.map(|_| "tokens unknown".to_string());
        let notes = here
            .into_iter()
            .chain(models(used.and_then(Option::as_ref)));
        row.push(note(notes.chain(unknown)));
        row
    });
    let total_used = usage.total();
    let mut sum = vec!["total".to_string()];
    sum.extend(work_and_tokens(&total(&times), Some(&total_used)));
    let several = total_used.filter(|used| used.len() > 1);
    let several = several.map(|_| "models added up, see --json".to_string());
    let notes = several.into_iter().chain(gaps(goal, &times, usage));
    sum.push(note(notes));
    table(head, steps.chain([sum]))
}

const KINDS: [&str; 6] = [
    "WORKING",
    "ERRANDS",
    "INPUT",
    "CACHE-WRITE",
    "CACHE-READ",
    "OUTPUT",
];

/// `used` is `None` if there was no request, and has `None` in it if nobody can tell.
fn work_and_tokens(step: &StepTimes, used: Option<&Option<Usage>>) -> Vec<String> {
    let [working, _, _, _, errands] = durations(step);
    let mut cells = vec![working, errands];
    let used = match used {
        Some(None) => {
            cells.extend(["?"; 4].map(String::from));
            return cells;
        }
        Some(Some(used)) => used.values().copied().collect(),
        None => Vec::new(),
    };
    let sum = |kind: fn(&Tokens) -> u64| used.iter().map(kind).fold(0, u64::saturating_add);
    let kinds = [
        sum(|tokens| tokens.input),
        sum(|tokens| tokens.cache_write),
        sum(|tokens| tokens.cache_read),
        sum(|tokens| tokens.output),
    ];
    cells.extend(kinds.map(|count| match count {
        0 => "-".into(),
        _ => fmt_tokens(count),
    }));
    cells
}

/// The models whose tokens a row adds up. Their prices differ, so the sum must not hide them.
fn models(used: Option<&Usage>) -> Option<String> {
    let names: Vec<&str> = used?.keys().map(String::as_str).collect();
    (!names.is_empty()).then(|| names.join(", "))
}

fn used_by<'a>(usage: &'a GoalUsage, step: &str) -> Option<&'a Option<Usage>> {
    let mut steps = usage.steps.iter();
    steps.find(|(name, _)| name == step).map(|(_, used)| used)
}

/// A step that has used tokens is in the times as well, unless somebody has edited the queue.
fn add_steps(goal: &Goal, times: &mut Times, usage: &GoalUsage) {
    for (name, _) in &usage.steps {
        if !times.steps.iter().any(|step| step.step == *name) {
            times.steps.push(StepTimes {
                step: name.clone(),
                ..Default::default()
            });
        }
    }
    let place = |step: &StepTimes| goal.step_pos(&step.step).unwrap_or(usize::MAX);
    times.steps.sort_by_key(place);
}

/// What there is to say if the tokens or the times are not everything
fn gaps(goal: &Goal, times: &Times, usage: &GoalUsage) -> Vec<String> {
    let tokens = match usage.total() {
        None => Some("tokens unknown"),
        Some(_) if usage.complete => None,
        Some(_) if usage.steps.is_empty() => Some("tokens not recorded"),
        Some(_) => Some("tokens incomplete"),
    };
    let time = gap(goal, times).map(|gap| match times.complete {
        true => gap,
        false => format!("time {gap}"),
    });
    tokens.map(String::from).into_iter().chain(time).collect()
}

fn note(parts: impl Iterator<Item = String>) -> String {
    or_dash(parts.collect::<Vec<_>>().join("; "))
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
