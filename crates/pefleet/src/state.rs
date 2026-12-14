//! What `pefleet state` prints: how things are in a queue, as one JSON object. It is for programs that show a queue, so
//! it has everything that they need, and asks no terminal, starts no program and takes no lock. docs/REPORTS.md says
//! what the keys mean, and promises that this stays so.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use pefleet_kernel::json::{alt, get, items, text};
use pefleet_kernel::text::AT_DIALOG;
use pefleet_kernel::times::{Move, present};
use pefleet_kernel::{Config, Goal, Queue, Status, Time};
use serde_json::{Value, json};

use crate::drivers::{Act, Call, Harness, Mark};
use crate::history::{Past, Stay};
use crate::settings::Settings;
use crate::{facts, list};

/// What a program wants to know besides how things are now
pub struct Ask {
    /// How many seconds of the past
    pub span: i64,
    /// Also for what workers use their tools. These texts can contain secrets.
    pub texts: bool,
}

impl Default for Ask {
    fn default() -> Self {
        Ask {
            span: 3 * HOUR,
            texts: false,
        }
    }
}

const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;
/// The number of seconds for each number in `pulse` and in `activity`
const PULSE: i64 = 5;
const MINUTE: i64 = 60;
/// How many events `wire` has
const EVENTS: usize = 100;

/// A time such as `30m`, `3h` or `7d`, in seconds
pub fn span(typed: &str) -> Option<i64> {
    let unit = match typed.chars().next_back()? {
        'm' => MINUTE,
        'h' => HOUR,
        'd' => DAY,
        _ => return None,
    };
    let number: u32 = typed[..typed.len() - 1].parse().ok()?;
    (number > 0).then(|| i64::from(number) * unit)
}

/// What the worker of a goal has done in the last hour, and before that if it is still at the same
#[derive(Default)]
struct Work {
    /// The goal waits for this worker now.
    current: bool,
    acts: Vec<Act>,
    last: Option<Time>,
}

/// `queue` is why it cannot be read otherwise, and `daemon` the PID of the one that runs.
pub fn object(
    settings: &Settings,
    queue: Result<&Queue, &String>,
    past: &Past,
    daemon: Option<i32>,
    now: Time,
    ask: &Ask,
) -> Value {
    // What the daemon decides by: the settings may have another limit by now.
    let mut runs = past.runs.iter().rev();
    let run = runs.find(|run| {
        let pid = i32::try_from(run.pid).ok();
        run.to.is_none() && pid.is_some() && pid == daemon
    });
    let mut config = settings.kernel.clone();
    if let Some(limit) = run.and_then(|run| usize::try_from(run.limit).ok()) {
        config.max_parallel = limit;
    }
    let daemon = daemon.map(|pid| {
        json!({"pid": pid, "version": run.and_then(|run| run.version.as_ref()),
            "since": run.map(|run| run.from)})
    });

    let nothing = Queue::from_json(json!({"goals": []})).expect("this is a queue");
    let problem = queue.err();
    let queue = queue.unwrap_or(&nothing);
    let all = queue.goals();
    let work: Vec<Work> = all
        .iter()
        .map(|goal| work_of(settings, goal, now, ask.texts))
        .collect();
    let waits = queue.waits(&config);
    let goals: Vec<Value> = waits
        .all()
        .zip(&work)
        .map(|((goal, on), work)| {
            let mut value = about(settings, queue, goal, work, &config, now);
            value["waits_for"] = json!(on);
            value["holds_up"] = json!(waits.holds_up(goal.id()));
            value
        })
        .collect();
    let order: Vec<&str> = queue.order(&config).into_iter().map(Goal::id).collect();
    let acts = || work.iter().flat_map(|work| &work.acts);
    json!({
        "as_of": now,
        "queue": {"name": settings.project_name(), "home": settings.home.to_string_lossy(), "problem": problem},
        "daemon": daemon,
        "slots": {"limit": config.max_parallel, "taken": problem.is_none().then(|| queue.active())},
        "resources": resources(queue, &config),
        "order": order,
        "bottleneck": waits.bottleneck(now),
        "goals": goals,
        "pulse": {"every": PULSE, "counts": counts(acts(), now, PULSE)},
        "quiet_from": (config.stall_secs > 0).then_some(config.stall_secs / 2),
        "history_since": past.since,
        "span": ask.span,
        "trace": trace(queue, past, now, ask.span),
        "done": done(queue, past, now - ask.span.max(DAY)),
        "wire": wire(all, &work, past, now),
    })
}

/// The records of a worker that is at work. Of any other one, only those of the last hour, if there are any.
fn work_of(settings: &Settings, goal: &Goal, now: Time, texts: bool) -> Work {
    let harness = settings.harness();
    let current = matches!(goal.status(), Status::Running { .. }) || goal.has_errand();
    let session = if current {
        facts::session(&harness, goal)
    } else {
        // Where the daemon has found it. To look for it would take long, and for nearly all of them nothing is new.
        let known = goal.text("transcript").map(PathBuf::from);
        known.filter(|file| changed_since(file, now - HOUR))
    };
    let Some(session) = session else {
        return Work {
            current,
            ..Work::default()
        };
    };
    let (acts, _) = harness.activity(&session, Mark::default(), texts);
    Work {
        current,
        acts,
        last: harness.last_record(&session),
    }
}

fn changed_since(file: &Path, time: Time) -> bool {
    let time = UNIX_EPOCH + Duration::from_secs(u64::try_from(time).unwrap_or(0));
    let changed = file.metadata().and_then(|about| about.modified());
    changed.is_ok_and(|changed: SystemTime| changed >= time)
}

/// The number of records in each such part of the last hour. The last number is for the time until now.
fn counts<'a>(acts: impl Iterator<Item = &'a Act>, now: Time, every: i64) -> Vec<u32> {
    let mut counts = vec![0; (HOUR / every) as usize];
    for act in acts {
        // Something may have been recorded since the clock was read.
        let back = (now - act.at).max(0) / every;
        if let Some(count) = counts.iter_mut().rev().nth(back as usize) {
            *count += 1;
        }
    }
    counts
}

/// Everything about a goal but what depends on the others
fn about(
    settings: &Settings,
    queue: &Queue,
    goal: &Goal,
    work: &Work,
    config: &Config,
    now: Time,
) -> Value {
    let step = goal.cur_step();
    let steps = (0..goal.step_count()).filter_map(|i| goal.step(i));
    let steps = steps.map(|step| {
        let resources: Vec<String> = items(step.get("resources")).iter().map(text).collect();
        json!({"name": step.name(), "gate": step.is_gate(), "resources": resources})
    });
    let times = goal.times(now);
    let under_way = times.now.is_some();
    let known = |key| alt(goal.get(key), &Value::Null);
    let has_place = goal.text("pane").is_some() || goal.text("workspace").is_some();
    let worker = (under_way && has_place).then(|| {
        json!({"name": facts::Handle::of(goal).name, "terminal": facts::backend(settings, goal), "look": null})
    });
    let last = work.last.filter(|_| work.current);
    json!({
        "goal": goal.id(),
        "status": goal.get("status"),
        "step": step.map(|step| step.name()),
        "steps": steps.collect::<Vec<_>>(),
        "since": times.now.as_ref().and_then(|now| now.since),
        "done_at": match goal.status() {
            Status::Done { at, .. } => at,
            _ => None,
        },
        "needs_person": needs_person(settings, queue, goal),
        "waits_for": null,
        "passed": goal.passed(),
        "holds": goal.holds(config.park_holds),
        "holds_up": null,
        "quiet": last.map(|last| goal.silence(last, now)),
        "record_at": last,
        "doing": doing(goal, work),
        "busy_with": busy_with(goal),
        "activity": last.map(|_| counts(work.acts.iter(), now, MINUTE)),
        "times": times,
        "branch": known("branch"),
        "worktree": known("worktree"),
        "target": known("target"),
        "worker": worker,
        "commands": [],
        "diff": null,
    })
}

/// Who has the goal while its worker does not do its step
fn busy_with(goal: &Goal) -> Option<&'static str> {
    if goal.has_errand() {
        return Some("errand");
    }
    let check = goal.check_run();
    check.filter(|check| !check.cancelled).map(|_| "check")
}

/// The call that has no result yet, or else the last one. What came before the present request does not count.
fn doing(goal: &Goal, work: &Work) -> Option<Value> {
    if !work.current {
        return None;
    }
    let asked = goal.int("started_at");
    let calls = work.acts.iter().filter(|act| act.at >= asked);
    let calls = calls.flat_map(|act| act.calls.iter().map(|call| (act.at, call)));
    let calls: Vec<(Time, &Call)> = calls.collect();
    let ended: HashSet<&String> = work.acts.iter().flat_map(|act| &act.results).collect();
    let mut latest = calls.iter().rev();
    let open = latest.find(|(_, call)| !ended.contains(&call.id));
    let (at, call) = open.or(calls.last())?;
    Some(json!({"tool": call.tool, "at": at, "open": open.is_some(), "text": call.text}))
}

/// What only a person can do for a goal. During an errand, that is at most to answer its worker.
fn needs_person(settings: &Settings, queue: &Queue, goal: &Goal) -> Option<Value> {
    let dialog = goal.at_dialog();
    if goal.has_errand() && dialog.is_none() {
        return None;
    }
    let (why, since) = match goal.status() {
        _ if dialog.is_some() => ("dialog", dialog),
        Status::Gate { .. } if goal.asks_conditions() => return None,
        Status::Gate { since, .. } => ("gate", since),
        Status::Park { ready_at, .. } => {
            let since = goal.get("parked_at").as_i64();
            (if ready_at.is_some() { "ready" } else { "park" }, since)
        }
        // A note of a watcher stays until it finds nothing wrong any more.
        Status::Done { .. }
            if !goal.watchers().is_empty()
                && goal
                    .get("watching")
                    .as_object()
                    .is_some_and(|w| !w.is_empty()) =>
        {
            ("watch", None)
        }
        _ => ("check", None),
    };
    let text = match why {
        "check" => Some(stuck_check(goal)?),
        "dialog" => Some(AT_DIALOG.into()),
        _ => list::for_a_person(settings, queue, goal),
    };
    let gate = goal.cur_step().filter(|_| why == "gate");
    let gate = gate.map(|gate| gate.name());
    let commit = gate.as_ref().map(|gate| {
        let reached = get(goal.get("reached"), gate);
        alt(get(reached, "commit"), &Value::Null)
    });
    Some(json!({"why": why, "since": since, "text": text,
        "gate": gate, "commit": commit}))
}

/// A check that does not end, although nobody waits for its answer any more. It keeps its resources. A goal that still
/// needs the answer is parked for that.
fn stuck_check(goal: &Goal) -> Option<String> {
    let check = goal.check_run().filter(|check| check.stuck)?;
    Some(format!(
        "the check {} has lost its pefleet and does not end. End by hand whatever still uses check-runs/{}.lock",
        check.name, check.run
    ))
}

/// Everything that somebody holds, or that an open goal names
fn resources(queue: &Queue, config: &Config) -> Vec<Value> {
    let all = queue.goals();
    let holds: Vec<(&str, Vec<String>)> = all
        .iter()
        .map(|goal| (goal.id(), goal.holds(config.park_holds)))
        .collect();
    let open = all
        .iter()
        .filter(|goal| !matches!(goal.status(), Status::Done { .. }));
    let named = open.flat_map(|goal| {
        let steps = (0..goal.step_count()).filter_map(|i| goal.step(i));
        let mut names: Vec<String> = items(goal.get("resources")).iter().map(text).collect();
        names.extend(steps.flat_map(|step| {
            let names = items(step.get("resources")).iter().map(text);
            names.collect::<Vec<_>>()
        }));
        names
    });
    let mut names: Vec<String> = named.collect();
    names.extend(holds.iter().flat_map(|(_, names)| names.clone()));
    names.sort();
    names.dedup();
    let held_by = |name: &String| {
        let holders = holds.iter().filter(|(_, names)| names.contains(name));
        holders.map(|(id, _)| *id).collect::<Vec<_>>()
    };
    let resources = names.iter();
    resources
        .map(|name| json!({"name": name, "held_by": held_by(name)}))
        .collect()
}

// --- The past ---------------------------------------------------------------------

/// Where goals were in this time. The queue is right about the present: if it says something else than the history, an
/// older pefleet or a person has moved the goal, and nobody knows when. Then the time in between is missing.
fn trace(queue: &Queue, past: &Past, now: Time, span: i64) -> Vec<Value> {
    let here: Vec<Stay> = queue
        .goals()
        .iter()
        .filter_map(|goal| stay_of(present(goal, now)?))
        .collect();
    let ended = past.stays.iter().filter(|stay| stay.to.is_some());
    let mut stays: Vec<&Stay> = ended.chain(&here).collect();
    stays.retain(|stay| stay.to.is_none_or(|to| to > now - span));
    stays.sort_by_key(|stay| (stay.from, &stay.goal));
    let stays = stays.into_iter().map(|stay| {
        json!({"goal": stay.goal, "step": stay.step, "index": stay.index, "of": stay.of, "gate": stay.gate,
            "resources": stay.resources, "state": stay.state, "from": stay.from, "to": stay.to})
    });
    stays.collect()
}

/// None if nobody knows since when the goal has been there
fn stay_of(place: Move) -> Option<Stay> {
    Some(Stay {
        goal: place.goal,
        step: place.step,
        index: place.index,
        of: place.of,
        gate: place.gate,
        resources: place.resources,
        state: place.state?,
        from: place.since?,
        to: None,
    })
}

/// What got done since then. A goal that had to start anew is not done.
fn done(queue: &Queue, past: &Past, start: Time) -> Vec<Value> {
    let mut done: Vec<(Time, &str)> = Vec::new();
    for line in &past.moves {
        match line.event.as_str() {
            "done" => done.push((line.at, &line.goal)),
            "reset" => done.retain(|(_, goal)| *goal != line.goal),
            _ => {}
        }
    }
    // From before the history, or by an older pefleet
    for goal in queue.goals() {
        if let Status::Done { at: Some(at), .. } = goal.status() {
            done.push((at, goal.id()));
        }
    }
    done.retain(|(at, _)| *at >= start);
    done.sort_unstable();
    done.dedup();
    let done = done.into_iter();
    done.map(|(at, goal)| json!({"goal": goal, "at": at}))
        .collect()
}

/// The last things that happened: moves of goals, and calls of workers in the last hour
fn wire(goals: &[Goal], work: &[Work], past: &Past, now: Time) -> Vec<Value> {
    let mut events: Vec<(Time, Value)> = Vec::new();
    // `start` follows on `launch` and says the same to somebody who looks at the queue.
    let moves = past.moves.iter().filter(|line| line.event != "launch");
    let moves: Vec<&Move> = moves.collect();
    for line in &moves[moves.len().saturating_sub(EVENTS)..] {
        let event = json!({"at": line.at, "goal": line.goal, "event": line.event, "step": line.step, "tool": null, "text": null});
        events.push((line.at, event));
    }
    for (goal, work) in goals.iter().zip(work) {
        for act in work.acts.iter().filter(|act| act.at >= now - HOUR) {
            for call in &act.calls {
                let event = json!({"at": act.at, "goal": goal.id(), "event": "tool", "step": null, "tool": call.tool, "text": call.text});
                events.push((act.at, event));
            }
        }
    }
    events.sort_by_key(|(at, _)| *at);
    let first = events.len().saturating_sub(EVENTS);
    events.drain(first..).map(|(_, event)| event).collect()
}
