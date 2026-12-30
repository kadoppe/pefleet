//! The current decisions and recorded changes for one queue.
use pefleet_kernel::ForWhat;
use pefleet_kernel::follow::Turn;
use pefleet_kernel::insights::recap::{self, Group, Row};
use pefleet_kernel::text::visible;
use pefleet_kernel::times::State;

use crate::engine::{Engine, local_time, now, say};
use crate::facts::{self, At};
use crate::options::{Done, Options, need_queue, told};
use crate::{files, history, insights, verdicts};

const USAGE: &str = "usage: recap --since TIME [--until TIME]";

pub fn run(engine: &Engine, words: &[&str]) -> Done {
    need_queue(engine)?;
    let mut words = Options::of(words, USAGE);
    let (mut since, mut until) = (None, None);
    while let Some(word) = words.pop() {
        match word {
            "--since" => since = Some(words.value_of(word)?),
            "--until" => until = Some(words.value_of(word)?),
            _ => return told(USAGE),
        }
    }
    let now = now();
    let moment = crate::asleep::moment(now);
    let Some(period) = since
        .and_then(|s| insights::period(s, until, now))
        .filter(|p| p.from < p.to)
    else {
        return told(USAGE);
    };
    let settings = &engine.settings;
    let history = history::read(&settings.home);
    let unreadable = history.is_err();
    let (past, broken) = history.unwrap_or_default();
    // Read the queue last. A verdict may have been applied and archived during either read.
    let pending = verdicts::pending(&settings.verdicts);
    let queue = engine.store.read()?;
    queue.check_usable()?;
    let answered = pending
        .iter()
        .filter_map(|(id, stop)| {
            let goal = queue.goal(id)?;
            let at = At {
                goal: id,
                gate: &stop.gate,
                since: stop.since.as_i64()?,
            };
            facts::is_at(goal, at).then_some(goal.id())
        })
        .collect();
    let report = recap::find(&past, &queue, &settings.kernel, period, moment, &answered);
    say(&format!("Now at {}", local_time(now)));
    if !report.rows.iter().any(|r| r.group == Group::Decision) {
        say("No decisions needed now")
    }
    for (group, title) in [
        (Group::Decision, "Needs you"),
        (Group::Paused, "Paused"),
        (Group::Waiting, "Waiting on others or a worker"),
    ] {
        let mut rows = report.rows.iter().filter(|r| r.group == group).peekable();
        if rows.peek().is_some() {
            say(title)
        }
        for row in rows {
            show(engine, row, true);
        }
    }
    say(&format!(
        "Changes from {} through {}",
        local_time(period.from),
        local_time(period.to)
    ));
    let mut complete = false;
    match past.since {
        _ if unreadable => say("History unavailable (cannot read history.jsonl)"),
        None => say("History unavailable (no usable records)"),
        Some(start) if start > period.to => say(&format!(
            "History unavailable for this period (starts {})",
            local_time(start)
        )),
        Some(start) => {
            complete = start <= period.from && !broken && !report.gap;
            if start > period.from {
                say(&format!(
                    "Incomplete history (starts {})",
                    local_time(start)
                ))
            }
            if broken {
                say("Incomplete history (damaged records)")
            }
            if report.gap {
                say("Incomplete history (missing or conflicting moves)")
            }
        }
    }
    if complete && !report.rows.iter().any(Row::changed) {
        say("No changes recorded")
    }
    for row in report.rows.iter().filter(|r| r.group == Group::Changes) {
        show(engine, row, queue.goal(row.id).is_some());
    }
    Ok(())
}

fn show(engine: &Engine, row: &Row<'_>, live: bool) {
    let mut parts = vec![row.id.to_string()];
    if let Some(need) = &row.need {
        let mut what = match need.why {
            ForWhat::Dialog => "dialog in worker terminal".into(),
            ForWhat::Gate => {
                let gate = need
                    .gate
                    .as_ref()
                    .and_then(|g| g.name.as_deref())
                    .unwrap_or("?");
                let note = if row.conflict {
                    " (check current stop)"
                } else if row.answered {
                    " (verdict pending)"
                } else if need.errand.is_some() || row.turn == Some(Turn::Worker) {
                    " (worker)"
                } else if row.turn == Some(Turn::Others) {
                    " (others)"
                } else if need.gate.as_ref().is_some_and(|g| g.quick) {
                    " (quick decision)"
                } else {
                    ""
                };
                format!("gate {gate}{note}")
            }
            ForWhat::Park => "parked".into(),
            ForWhat::Ready => "parked, ready".into(),
            ForWhat::Watch => "watcher needs attention".into(),
            ForWhat::Check => "stuck check".into(),
        };
        if let Some(at) = need.since {
            what += &format!(" since {}", local_time(at))
        }
        parts.push(what);
        if need.why != ForWhat::Dialog {
            parts.push(
                if row.group == Group::Paused {
                    "pefleet inbox (h)"
                } else {
                    "pefleet inbox"
                }
                .into(),
            );
        }
    }
    if row.changed() {
        if let Some(at) = row.previous_done {
            parts.push(format!(
                "previous goal done at {}, removed (history.jsonl done at {at})",
                local_time(at)
            ));
        } else if row.removed && (live || row.last.is_some_and(|m| m.event != "remove")) {
            parts.push("previous goal removed".into());
        }
        if let Some(gate) = row
            .gate
            .filter(|_| row.last.is_none_or(|m| m.state != Some(State::Gate)))
        {
            parts.push(format!("reached {gate}"))
        }
        if let Some(at) = row.done {
            parts.push(format!("{} done", local_time(at)));
        }
        if let Some(line) = row.last.filter(|line| line.event != "done") {
            let action = match line.event.as_str() {
                "remove" => "removed",
                "approve" => "gate opened",
                "reject" => "sent back",
                "continue" => "continued",
                "accept" => "accepted",
                "fix" => "fix requested",
                "reset" => "reset",
                _ => match line.state {
                    Some(State::Gate) => "reached gate",
                    Some(State::Parked) => "parked",
                    Some(State::Waiting) => "waiting",
                    Some(State::Starting) => "launching",
                    _ => "started",
                },
            };
            parts.push(format!("{} {action} ({})", local_time(line.at), line.step));
        }
        let saved = row
            .done
            .filter(|_| !live && row.last.is_some_and(|m| m.event == "remove"))
            .and_then(|at| files::saved_result(&engine.settings, row.id, at));
        if let Some(path) = saved {
            parts.push(path.display().to_string());
        } else if row.from_queue {
            parts.push(engine.store.path.display().to_string());
        } else if let Some(line) = row.last {
            let at = row.done.unwrap_or(line.at);
            let event = if row.done.is_some() {
                "done"
            } else {
                &line.event
            };
            parts.push(format!("history.jsonl {event} at {at}"));
        }
    }
    say(&visible(&format!("  {}", parts.join("  "))));
}
