//! The table of `pefleet list`.

use std::collections::BTreeMap;

use pefleet_kernel::follow::{self, Next, NextMove};
use pefleet_kernel::json::{get, text, truthy};
use pefleet_kernel::text::{QUICK_DECISION, fmt_secs, one_line, waiting_for};
use pefleet_kernel::waits::{Wait, in_words};
use pefleet_kernel::{AtGate, ForPerson, ForWhat, Goal, Queue, Reading, Status, Time};

use crate::drivers::Presence;
use crate::facts;
use crate::settings::Settings;
use crate::tidy;

/// How many goals the line about quick decisions names
const NAMED: usize = 5;
const HEAD: [&str; 6] = ["ID", "STATUS", "STEP", "QUIET", "WAITING-ON", "NOTE"];
/// The position of the last one
const NOTE: usize = 5;

/// How long a worker has been silent
struct Quiet {
    text: String,
    /// So long that a command or the model has to explain it. Rounds set and clear the mark for
    /// that, and a mark that is older than the last record is not shown.
    long: bool,
}

pub fn table(settings: &Settings, queue: &Queue, now: Time) -> String {
    let moment = crate::asleep::moment(now);
    // Nobody who uses no themes needs a column for them.
    let has_themes = queue.goals().iter().any(|goal| goal.theme().is_some());
    let with_theme = |row: [String; 6], theme: &str| {
        let mut row = Vec::from(row);
        if has_themes {
            row.insert(NOTE, theme.into());
        }
        row
    };
    let head = with_theme(HEAD.map(String::from), "THEME");
    let shown = &facts::to_show(settings, queue);
    let mut over = match settings.tidy {
        true => tidy::notes(settings, shown, now),
        false => BTreeMap::new(),
    };
    if queue.shortage().is_some() {
        over.extend(tidy::disk_notes(settings, queue));
    }
    let queue = shown;
    let waits = queue.waits(&settings.kernel);
    let conditions = crate::reviews::waits(settings, queue, now);
    let pages = crate::cards::Cards::of(settings.given.as_ref())
        .map(|cards| {
            facts::login::Samples::default().scan(
                settings,
                queue,
                &cards,
                &cards.all(),
                |goal, card| facts::login::verified(settings, goal, card),
            )
        })
        .unwrap_or_default();
    let rows = waits.all().map(|(goal, on)| {
        let mut row = row(settings, queue, goal, on, moment);
        if let Some((card, view)) = conditions
            .iter()
            .find(|(c, _)| c.goal.as_deref() == Some(goal.id()))
        {
            row[4] = if view.disposition == pefleet_kernel::cards::until::Move::Deferred {
                "others"
            } else if card.park_report().is_some() {
                "operator"
            } else {
                "you"
            }
            .into();
            row[NOTE] = format!("{} · {}", view.reason, row[NOTE]);
        }
        let direct = waits.directly_blocked(goal.id());
        if (direct > 0 || goal.permission_timeout())
            && let Some(needs) = goal.for_person()
        {
            let age = needs
                .since
                .map(|at| format!("{} · ", fmt_secs(now.saturating_sub(at).max(0))))
                .unwrap_or_default();
            let held = goal.holds(settings.kernel.park_holds).join(",");
            let note = &row[NOTE];
            row[NOTE] = format!("{direct} directly waiting on [{held}] · {age}{note}");
        }
        if let Some(over) = over.get(goal.id()) {
            let note = &mut row[NOTE];
            *note = match note.as_str() {
                "-" => over.clone(),
                _ => format!("{note}; {over}"),
            };
        }
        if let Some(page) = pages.get(goal.id()) {
            row[NOTE] = format!("{} · {}", page.message(), row[NOTE]);
        }
        with_theme(row, goal.theme().unwrap_or("-"))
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
    on: &[Wait],
    moment: follow::Moment,
) -> [String; 6] {
    let now = moment.wall;
    let quiet = quiet(settings, queue, goal, now);
    let status = goal.get("status");
    let turn = turn(settings, goal, moment);
    let waiting = if matches!(goal.status(), Status::Pending | Status::Waiting { .. }) {
        let on = in_words(on);
        if on.is_empty() { "(ready)".into() } else { on }
    } else if goal.waits_for_reset().is_some() {
        Wait::UsageLimit.to_string()
    } else if let Some(turn) = &turn {
        turn.who.into()
    } else {
        "-".into()
    };
    let opened = goal.opened().into_iter();
    let opened = opened.map(|(gate, by)| format!("{gate} opened without a person ({by})"));
    let notes = note(settings, queue, goal, quiet.long, turn.as_ref(), now).into_iter();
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
    let Some(secs) = facts::silence(&*settings.harness_for(goal), queue, goal, now) else {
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
    turn: Option<&Turn>,
    now: Time,
) -> Option<String> {
    let needs = goal.for_person();
    let why = needs.as_ref().map(|needs| needs.why);
    if let Some(mut why) = why_parked(goal, why) {
        for note in reading_notes(goal, now) {
            why += &format!("; {note}");
        }
        return Some(why);
    }
    let limit = goal.usage_limit().map(|limit| limit.in_words(now));
    match goal.status() {
        Status::Launching | Status::Running { .. } if limit.is_some() => limit,
        Status::Gate { .. } => {
            let Some(AtGate {
                since,
                quick,
                paused,
                ..
            }) = needs.and_then(|needs| needs.gate)
            else {
                return Some("asking its conditions".into());
            };
            let step = goal.cur_step();
            let lead = turn.and_then(|turn| turn.lead.clone());
            let what = match quick {
                true => QUICK_DECISION,
                false => "review",
            };
            let mut note = lead
                .clone()
                .unwrap_or_else(|| format!("waiting for {what}"));
            // Here and not under QUIET, which is the silence of a worker, also during an errand
            if let Some(since) = since.filter(|_| lead.is_none()) {
                note += &format!(" for {}", fmt_secs(now.saturating_sub(since).max(0)));
            }
            // First, because it says why nothing happens: a person has decided so.
            if let Some(at) = paused {
                note = format!(
                    "paused for {} ({note})",
                    fmt_secs(now.saturating_sub(at).max(0))
                );
            }
            if step.as_ref().is_some_and(|step| step.flag("hold")) {
                // An errand holds them in any case.
                note += match goal.keeps_at_gate() || goal.has_repair() {
                    true => " (holding resources)",
                    false if goal.look_again().is_some() => " (without its resources)",
                    false if goal.released_by_pause() => {
                        " (without its resources: given up for the pause)"
                    }
                    false => " (without its resources: another goal had them)",
                };
            }
            let look = goal.look_again();
            if let Some(look) = &look {
                note += &format!(": {look}");
            }
            // It says what the person has to review, which is not the next move of others.
            let own = goal.gate_note(&settings.kernel);
            if let Some(own) = own.filter(|_| turn.is_none_or(|turn| turn.gate_note)) {
                let mark = if look.is_some() || lead.is_some() {
                    ";"
                } else {
                    ":"
                };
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
            for note_of_errand in reading_notes(goal, now) {
                note += &format!("; {note_of_errand}");
            }
            for watch in watch_notes(settings, queue, goal, now) {
                note += &format!("; {watch}");
            }
            if let Some(old) = turn.and_then(|turn| turn.old.as_ref()) {
                note += &format!(" ({old})");
            }
            Some(note)
        }
        Status::Launching => {
            let held = goal
                .waits_to_start_again()
                .then(|| held_by_limit(settings, queue, goal, now));
            held.flatten().or_else(|| starts_again(goal, now))
        }
        Status::Waiting { .. } if !goal.pending_feedback().is_empty() => {
            Some("has feedback to address".into())
        }
        Status::Running { .. } if why == Some(ForWhat::Dialog) => dialog(goal, now),
        Status::Running { .. } if long_quiet && !goal.get("command_wait").is_null() => {
            Some(waiting_for(&text(goal.get("command_wait"))))
        }
        Status::Done { .. } => {
            let mut notes = vec![goal.warned()];
            notes.retain(|warned| !warned.is_empty());
            notes.extend(watch_notes(settings, queue, goal, now));
            (!notes.is_empty()).then(|| notes.join("; "))
        }
        // WAITING-ON says `disk` or `usage-limit`.
        Status::Pending if queue.unmet_after(goal).is_empty() => {
            let shortage = queue.shortage().map(|shortage| shortage.in_words());
            shortage.or_else(|| held_by_limit(settings, queue, goal, now))
        }
        Status::Waiting { .. } => held_by_limit(settings, queue, goal, now),
        _ => None,
    }
}

/// The limit that keeps a goal from starting or going on
fn held_by_limit(settings: &Settings, queue: &Queue, goal: &Goal, now: Time) -> Option<String> {
    let limit = queue.limit_for(goal, &settings.kernel)?;
    Some(limit.in_words(now))
}

/// Why the worker of a goal is not there yet, if its start has failed and there is another attempt
fn starts_again(goal: &Goal, now: Time) -> Option<String> {
    let failed = goal.failed_start()?;
    let when = match failed.again_at {
        Some(at) if at > now => format!("in {}", fmt_secs(at - now)),
        Some(_) => "in the next round".into(),
        None => "now".into(),
    };
    Some(format!(
        "the agent did not start, another attempt {when}: {}",
        one_line(&failed.why).trim_end()
    ))
}

/// Who has the next move at a gate, as the follower has said
struct Turn {
    /// For WAITING-ON
    who: &'static str,
    /// What NOTE begins with, in place of how long the goal has been waiting
    lead: Option<String>,
    /// Does NOTE have the note of the gate? It says what the person has to review.
    gate_note: bool,
    /// How old the answer is, if it is old
    old: Option<String>,
}

/// `None` without a follower, and for a goal that is not at a gate whose conditions have answered. Others or the worker
/// have the next move only where `inbox` says so too: pefleet itself can have something for the person.
fn turn(settings: &Settings, goal: &Goal, moment: follow::Moment) -> Option<Turn> {
    let now = moment.wall;
    let turn = goal.turn(&settings.kernel)?;
    let elsewhere = goal.waits_elsewhere(&settings.kernel, moment);
    let who = match turn {
        follow::Turn::Person => "you",
        follow::Turn::Merge => "the merge",
        follow::Turn::Others | follow::Turn::Worker if elsewhere.is_none() => "you",
        follow::Turn::Others => "others",
        follow::Turn::Worker => "its worker",
        follow::Turn::Unknown => "?",
    };
    if goal.has_repair() {
        // What was merged stays so. Any other move can be another one after the errand.
        let known = goal.next_move(&settings.kernel);
        let merged = known.filter(|known| known.next == Some(Next::Over));
        return Some(Turn {
            who,
            lead: merged.map(|known| lead(&known, now)),
            gate_note: true,
            old: None,
        });
    }
    let known = goal.next_move(&settings.kernel);
    let Some((next, known)) = known.and_then(|known| Some((known.next?, known))) else {
        return Some(Turn {
            who,
            lead: None,
            gate_note: true,
            old: None,
        });
    };
    let mut lead = lead(&known, now);
    // Not if a watcher or a later step has something for the person: the note says that.
    let noted = goal.watchers_with_word().next().is_some() || goal.look_again().is_some();
    if turn == follow::Turn::Worker && elsewhere.is_none() && !noted {
        lead += ". Its worker could repair it, but is not at it";
    }
    if next == Next::Over {
        let approve = settings.command(&format!("approve {}", goal.id()));
        lead += &format!("; approve it: {approve}");
        if let Some(why) = &known.held {
            lead += &format!(" (does not open by itself: {why})");
        }
    }
    let age = now - known.at;
    let old = (known.age(moment) > settings.kernel.watch_secs.saturating_mul(3))
        .then(|| format!("as of {} ago", fmt_secs(age)));
    Some(Turn {
        who,
        lead: Some(lead),
        gate_note: who == "you" || !matches!(next, Next::Others | Next::Merge),
        old,
    })
}

/// What the follower has said, since when, and where
fn lead(known: &NextMove, now: Time) -> String {
    let lasts = fmt_secs((now - known.since).max(0));
    let url = known.url.as_ref().map(|url| format!(": {url}"));
    format!("{}, for {lasts}{}", known.text, url.unwrap_or_default())
}

/// One line with the sums of WAITING-ON at the gates, and why the follower is broken. `None` without a follower.
pub fn sums(settings: &Settings, queue: &Queue, now: Time) -> Option<String> {
    if settings.follow.is_empty() {
        return None;
    }
    let moment = crate::asleep::moment(now);
    let turns: Vec<Turn> = queue
        .goals()
        .iter()
        .filter_map(|goal| turn(settings, goal, moment))
        .collect();
    let words = [
        ("you", "you"),
        ("others", "others"),
        ("the merge", "the merge"),
        ("its worker", "their worker"),
    ];
    let counts = words.iter().map(|(who, said)| {
        let count = turns.iter().filter(|turn| turn.who == *who).count();
        (count, *said)
    });
    let counts: Vec<(usize, &str)> = counts.filter(|(count, _)| *count > 0).collect();
    let mut line = counts
        .iter()
        .enumerate()
        .map(|(i, (count, said))| match (i, count) {
            (0, 1) => format!("1 goal waits for {said}"),
            (0, _) => format!("{count} goals wait for {said}"),
            _ => format!("{count} for {said}"),
        })
        .collect::<Vec<_>>()
        .join(", ");
    // An old record says nothing once no goal is asked about.
    let asked = queue.followed().next().is_some();
    if let (true, (_, Some(why))) = (asked, queue.follow_record()) {
        let broken = format!("the follower is broken: {why}");
        line = match line.is_empty() {
            true => broken,
            false => format!("{line}. The follower is broken: {why}"),
        };
    }
    (!line.is_empty()).then_some(line)
}

/// One line with the themes that go first. `None` if there are none
pub fn focus(queue: &Queue) -> Option<String> {
    let focus = queue.focus();
    (!focus.is_empty()).then(|| format!("In focus: {}", focus.join(", ")))
}

/// One line with the goals that a person can decide about in a minute. They can be far down in the table, which has the
/// order of the queue. `None` if there are none
pub fn quick(settings: &Settings, queue: &Queue, now: Time) -> Option<String> {
    let moment = crate::asleep::moment(now);
    let mut goals: Vec<(Option<Time>, &str)> = Vec::new();
    for goal in queue.goals() {
        let needs = goal.for_person();
        let needs = needs.filter(|needs| needs.why == ForWhat::Gate && needs.is_now());
        let Some(gate) = needs.and_then(|needs| needs.gate) else {
            continue;
        };
        // Without a follower, or before its first answer, nobody else can have the next move.
        let is_yours =
            turn(settings, goal, moment).is_none_or(|turn| ["you", "?"].contains(&turn.who));
        if gate.quick && is_yours {
            goals.push((gate.since, goal.id()));
        }
    }
    goals.sort_by_key(|(since, _)| *since);
    let names = goals.iter().take(NAMED).map(|(_, id)| *id);
    let names = names.collect::<Vec<_>>().join(", ");
    let more = match goals.len().saturating_sub(NAMED) {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    match goals.len() {
        0 => None,
        1 => Some(format!("1 goal waits for {QUICK_DECISION}: {names}")),
        count => Some(format!(
            "{count} goals wait for {QUICK_DECISION}: {names}{more}"
        )),
    }
}

/// A worker that asks something. Its goal is not parked yet.
fn dialog(goal: &Goal, now: Time) -> Option<String> {
    let lasts = fmt_secs(now.saturating_sub(goal.at_dialog()?).max(0));
    Some(format!("at a dialog for {lasts}"))
}

/// What a person has to know to decide about a goal at a gate, a parked one, or one whose watcher asks for them. It is
/// NOTE without what the status of the goal says, and without the request to its worker. Asks no terminal.
pub fn for_a_person(
    settings: &Settings,
    queue: &Queue,
    goal: &Goal,
    needs: &ForPerson,
) -> Option<String> {
    let mut notes: Vec<String> = match why_parked(goal, Some(needs.why)) {
        Some(why) => return Some(why),
        None => [
            goal.look_again(),
            goal.gate_note(&settings.kernel),
            queue.rejected_base_note(goal),
        ]
        .into_iter()
        .flatten()
        .filter(|_| needs.why == ForWhat::Gate)
        .collect(),
    };
    notes.extend(Some(goal.warned()).filter(|warned| !warned.is_empty()));
    notes.extend(why_not_opened(goal));
    if !goal.watchers().is_empty() || at_gate(goal) {
        notes.extend(found_by_watchers(settings, queue, goal));
    }
    (!notes.is_empty()).then(|| notes.join("; "))
}

fn why_parked(goal: &Goal, needs: Option<ForWhat>) -> Option<String> {
    let reason = goal.get("park_reason");
    if needs == Some(ForWhat::Ready) && !reason.is_null() {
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

/// What there is to say about the card and the answer that somebody has asked the worker for
fn reading_notes(goal: &Goal, now: Time) -> Vec<String> {
    let current = match (goal.reading(), goal.errand_launching()) {
        (None, _) => None,
        (Some(Reading::Card), true) => Some("a new worker starts to write the card"),
        (Some(Reading::Card), false) => Some("its worker writes the card"),
        (Some(Reading::Question), true) => Some("a new worker starts to answer a question"),
        (Some(Reading::Question), false) => Some("its worker answers a question"),
    };
    let mut notes: Vec<String> = current.into_iter().map(String::from).collect();
    if current.is_some() {
        notes.extend(starts_again(goal, now));
        notes.extend(dialog(goal, now));
        notes.extend(goal.usage_limit().map(|limit| limit.in_words(now)));
    }
    if goal.question_wished().is_some() {
        notes.push("its worker was asked a question".into());
    } else if let Some((_, why)) = goal.question_failure() {
        notes.push(format!("its worker gave no answer: {why}"));
    }
    if goal.card_wished().is_some() {
        notes.push("a card was asked for".into());
    } else if let Some((_, why)) = goal.card_failure().filter(|_| !goal.writes_card()) {
        notes.push(format!("its worker wrote no card: {why}"));
    }
    notes
}

/// What there is to say about a goal that watchers look after
fn watch_notes(settings: &Settings, queue: &Queue, goal: &Goal, now: Time) -> Vec<String> {
    if goal.watchers().is_empty() {
        return match at_gate(goal) {
            true => found_by_watchers(settings, queue, goal),
            false => Vec::new(),
        };
    }
    let mut notes = Vec::new();
    if goal.has_repair() {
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
        notes.extend(starts_again(goal, now));
        notes.extend(dialog(goal, now));
        notes.extend(goal.usage_limit().map(|limit| limit.in_words(now)));
    }
    notes.extend(found_by_watchers(settings, queue, goal));
    let is_done = matches!(goal.status(), Status::Done { .. });
    if is_done && !goal.has_errand() && !facts::has_dir(settings, goal) {
        notes.push("not watched, because its directory is gone".into());
    } else if !goal.has_errand() {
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

/// There, a goal without watchers can have a note too: that its directory is gone.
fn at_gate(goal: &Goal) -> bool {
    matches!(goal.status(), Status::Gate { .. })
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
