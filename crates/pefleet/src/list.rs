//! The table of `pefleet list`.

use std::collections::BTreeMap;

use pefleet_kernel::json::{get, text, truthy};
use pefleet_kernel::text::{fmt_secs, waiting_for};
use pefleet_kernel::waits::in_words;
use pefleet_kernel::{Goal, Queue, Status, Time};

use crate::drivers::Presence;
use crate::facts;
use crate::settings::Settings;
use crate::tidy;

const HEAD: [&str; 6] = ["ID", "STATUS", "STEP", "QUIET", "WAITING-ON", "NOTE"];

/// How long a worker has been silent
struct Quiet {
    text: String,
    /// So long that a command or the model has to explain it. Rounds set and clear the mark for
    /// that, and a mark that is older than the last record is not shown.
    long: bool,
}

pub fn table(settings: &Settings, queue: &Queue, now: Time) -> String {
    let head = HEAD.map(String::from);
    // Asked for all goals at once, because git is
    let over = match settings.tidy {
        true => tidy::notes(settings, queue, now),
        false => BTreeMap::new(),
    };
    let goals = queue.goals().iter();
    let next_round = queue.next_round(&settings.kernel);
    let rows = goals.map(|goal| {
        let mut row = row(settings, queue, goal, &next_round, now);
        if let Some(over) = over.get(goal.id()) {
            let note = &mut row[5];
            *note = match note.as_str() {
                "-" => over.clone(),
                _ => format!("{note}; {over}"),
            };
        }
        row
    });
    let rows = std::iter::once(head).chain(rows);
    let rows: Vec<Vec<String>> = rows
        .map(|row| row.iter().map(|cell| escape(cell)).collect())
        .collect();
    align(&rows)
}

fn row(
    settings: &Settings,
    queue: &Queue,
    goal: &Goal,
    next_round: &[String],
    now: Time,
) -> [String; 6] {
    let quiet = quiet(settings, queue, goal, now);
    let status = goal.get("status");
    let waiting = if matches!(goal.status(), Status::Pending | Status::Waiting { .. }) {
        let on = in_words(&queue.waits_for(goal, next_round, &settings.kernel));
        if on.is_empty() { "(ready)".into() } else { on }
    } else {
        "-".into()
    };
    let opened = goal.opened().into_iter();
    let opened = opened.map(|(gate, by)| format!("{gate} opened without a person ({by})"));
    let notes = note(settings, queue, goal, quiet.long, now).into_iter();
    let urgent = goal.is_urgent().then(|| "urgent".to_string()).into_iter();
    // Once is what happens to everybody.
    let passed = Some(goal.passed()).filter(|times| *times > 1);
    let passed = passed.map(|times| format!("passed {times} times"));
    let from = get(goal.get("from"), "url").as_str();
    let from = from.map(|url| format!("from {url}"));
    let notes = urgent.chain(passed).chain(notes).chain(opened).chain(from);
    let notes: Vec<String> = notes.collect();
    [
        goal.id().into(),
        if status.is_null() {
            String::new()
        } else {
            text(status)
        },
        goal.step_label(),
        quiet.text,
        waiting,
        if notes.is_empty() {
            "-".into()
        } else {
            notes.join("; ")
        },
    ]
}

fn quiet(settings: &Settings, queue: &Queue, goal: &Goal, now: Time) -> Quiet {
    if !matches!(goal.status(), Status::Running { .. }) && !goal.has_errand() {
        return Quiet {
            text: "-".into(),
            long: false,
        };
    }
    let Some(secs) = facts::silence(&settings.harness(), queue, goal, now) else {
        return Quiet {
            text: "?".into(),
            long: false,
        };
    };
    // An idle worker that waits for a command in the background gets its mark earlier than a busy one.
    let background = goal.text("command_wait").unwrap_or_default();
    let limit = if background.ends_with("in the background") {
        settings.kernel.idle_grace_secs
    } else {
        settings.kernel.stall_secs
    };
    Quiet {
        text: fmt_secs(secs),
        long: secs > limit,
    }
}

fn note(
    settings: &Settings,
    queue: &Queue,
    goal: &Goal,
    long_quiet: bool,
    now: Time,
) -> Option<String> {
    if let Some(why) = why_parked(goal) {
        return Some(why);
    }
    match goal.status() {
        Status::Gate { .. } if goal.asks_conditions() => Some("asking its conditions".into()),
        Status::Gate { since, .. } => {
            let step = goal.cur_step();
            let mut note = "waiting for review".to_string();
            // Here and not under QUIET, which is the silence of a worker, also during an errand
            if let Some(since) = since {
                note += &format!(" for {}", fmt_secs(now.saturating_sub(since).max(0)));
            }
            if step.as_ref().is_some_and(|step| step.flag("hold")) {
                // An errand holds them in any case.
                note += match goal.keeps_at_gate() || goal.has_errand() {
                    true => " (holding resources)",
                    false if goal.look_again().is_some() => " (without its resources)",
                    false => " (without its resources: another goal had them)",
                };
            }
            let look = goal.look_again();
            if let Some(look) = &look {
                note += &format!(": {look}");
            }
            if let Some(own) = goal.gate_note(&settings.kernel) {
                let mark = if look.is_some() { ";" } else { ":" };
                note += &format!("{mark} {own}");
            }
            if let Some(rejected) = queue.rejected_base_note(goal) {
                note += &format!(" ({rejected})");
            }
            let warned = goal.warned();
            if !warned.is_empty() {
                note += &format!(" ({warned})");
            }
            if let Some(reason) = why_not_opened(goal) {
                note += &format!(" ({reason})");
            }
            for watch in watch_notes(settings, queue, goal, now) {
                note += &format!("; {watch}");
            }
            Some(note)
        }
        Status::Waiting { .. } if !goal.pending_feedback().is_empty() => {
            Some("has feedback to address".into())
        }
        Status::Running { .. } if goal.at_dialog().is_some() => dialog(goal, now),
        Status::Running { .. } if long_quiet && !goal.get("command_wait").is_null() => {
            Some(waiting_for(&text(goal.get("command_wait"))))
        }
        Status::Done { .. } => {
            let mut notes = vec![goal.warned()];
            notes.retain(|warned| !warned.is_empty());
            notes.extend(watch_notes(settings, queue, goal, now));
            (!notes.is_empty()).then(|| notes.join("; "))
        }
        // WAITING-ON says `disk`.
        Status::Pending if queue.unmet_after(goal).is_empty() => {
            queue.shortage().map(|shortage| shortage.in_words())
        }
        _ => None,
    }
}

/// A worker that asks something. Its goal is not parked yet.
fn dialog(goal: &Goal, now: Time) -> Option<String> {
    let lasts = fmt_secs(now.saturating_sub(goal.at_dialog()?).max(0));
    Some(format!("at a dialog for {lasts}"))
}

/// What a person has to know to decide about a goal at a gate, a parked one, or one whose watcher asks for them. It is
/// NOTE without what the status of the goal says, and without the request to its worker. Asks no terminal.
pub fn for_a_person(settings: &Settings, queue: &Queue, goal: &Goal) -> Option<String> {
    let at_gate = matches!(goal.status(), Status::Gate { .. });
    let mut notes: Vec<String> = match why_parked(goal) {
        Some(why) => return Some(why),
        None => [
            goal.look_again(),
            goal.gate_note(&settings.kernel),
            queue.rejected_base_note(goal),
        ]
        .into_iter()
        .flatten()
        .filter(|_| at_gate)
        .collect(),
    };
    notes.extend(Some(goal.warned()).filter(|warned| !warned.is_empty()));
    notes.extend(why_not_opened(goal));
    if !goal.watchers().is_empty() {
        notes.extend(found_by_watchers(settings, queue, goal));
    }
    (!notes.is_empty()).then(|| notes.join("; "))
}

fn why_parked(goal: &Goal) -> Option<String> {
    let reason = goal.get("park_reason");
    if matches!(goal.status(), Status::Park { .. })
        && !goal.get("done_ready_at").is_null()
        && !reason.is_null()
    {
        return Some(format!(
            "meets its completion conditions (check, then accept or done). Parked because: {}",
            text(reason)
        ));
    }
    truthy(reason).then(|| text(reason))
}

/// Why the conditions of a gate have left it to a person, unless the warnings or what there is to look at say so already
fn why_not_opened(goal: &Goal) -> Option<String> {
    let reason = goal.conditions()?.reason()?.to_string();
    (reason != goal.warned() && Some(&reason) != goal.look_again().as_ref()).then_some(reason)
}

/// What there is to say about a goal that watchers look after
fn watch_notes(settings: &Settings, queue: &Queue, goal: &Goal, now: Time) -> Vec<String> {
    if goal.watchers().is_empty() {
        return Vec::new();
    }
    let mut notes = Vec::new();
    if goal.has_errand() {
        let errand = goal.get("errand");
        let watcher = text(get(errand, "watcher"));
        let request = text(get(errand, "text"));
        let line = request.split('\n').find(|line| !line.trim().is_empty());
        let line: String = line.unwrap_or("null").chars().take(100).collect();
        let doing = match goal.errand_launching() {
            true => "a new worker starts for",
            false => "working on",
        };
        notes.push(format!("{doing} an errand from {watcher}: {line}"));
        notes.extend(dialog(goal, now));
    }
    notes.extend(found_by_watchers(settings, queue, goal));
    if !goal.has_errand() {
        match facts::presence(settings, goal) {
            Presence::Alive { .. } => {}
            Presence::Gone => {
                let at_gate = matches!(goal.status(), Status::Gate { .. });
                let note = match at_gate && settings.kernel.errand_new_worker {
                    true if goal.new_worker_failed() => {
                        "not watched, because its worker is gone, and a new one has failed at this gate"
                    }
                    true => {
                        "its worker is gone. A new one starts if a watcher finds something to fix"
                    }
                    false => "not watched, because its worker is gone",
                };
                notes.push(note.into());
            }
            Presence::NoAnswer => {
                notes.push("not watched, because its terminal does not answer".into());
            }
        }
    }
    notes
}

fn found_by_watchers(settings: &Settings, queue: &Queue, goal: &Goal) -> Vec<String> {
    let mut notes = Vec::new();
    if *goal.get("errand_wait") == true {
        let blockers = queue.errand_blockers(goal, &settings.kernel);
        if !blockers.is_empty() {
            notes.push(format!("an errand waits for {}", blockers.join(",")));
        }
    }
    let watching = goal.get("watching").as_object().into_iter().flatten();
    notes.extend(watching.map(|(name, about)| format!("{name}: {}", text(get(about, "note")))));
    notes
}

/// As `@tsv` of jq does it, so that a row stays on one line
pub(crate) fn escape(cell: &str) -> String {
    cell.replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

/// Line up the columns, as `column -t` does it: two blanks in between, and empty cells left out.
pub(crate) fn align(rows: &[Vec<String>]) -> String {
    let rows: Vec<Vec<&String>> = rows
        .iter()
        .map(|row| row.iter().filter(|cell| !cell.is_empty()).collect())
        .collect();
    let mut widths = vec![0; rows.iter().map(Vec::len).max().unwrap_or(0)];
    for row in &rows {
        for (cell, width) in row.iter().zip(&mut widths) {
            *width = width_of(cell).max(*width);
        }
    }
    let mut out = String::new();
    for row in &rows {
        for (i, cell) in row.iter().enumerate() {
            out += cell;
            if i + 1 < row.len() {
                out += &" ".repeat(widths[i] - width_of(cell) + 2);
            }
        }
        out.push('\n');
    }
    out
}

/// How many columns a text takes in a terminal
fn width_of(text: &str) -> usize {
    text.chars()
        .map(|c| match c as u32 {
            // Combining marks and joiners
            0x300..=0x36F | 0x200B..=0x200F | 0x3099..=0x309A | 0xFE00..=0xFE0F => 0,
            // Chinese, Japanese and Korean, their punctuation, full-width forms, and emoji
            0x1100..=0x115F
            | 0x2E80..=0x303E
            | 0x3041..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE6F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1F64F
            | 0x1F680..=0x1F6FF
            | 0x1F900..=0x1F9FF
            | 0x20000..=0x3FFFD => 2,
            _ => 1,
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_characters_take_two_columns() {
        let rows = [
            ["a", "\u{ff24}\u{ff22}", "x"],
            ["bcdefgh", "y", "z"],
            ["é", "e\u{301}", "z"],
        ];
        let rows = rows.map(|row| row.map(String::from).to_vec());
        let expected = "a        \u{ff24}\u{ff22}  x\nbcdefgh  y     z\né        e\u{301}     z\n";
        assert_eq!(align(&rows), expected);
    }

    #[test]
    fn a_row_stays_on_one_line() {
        assert_eq!(escape("a\tb\\c\nd\r"), "a\\tb\\\\c\\nd\\r");
    }
}
