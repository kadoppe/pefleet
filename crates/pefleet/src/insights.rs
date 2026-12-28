//! What `pefleet insights` prints: the findings of the kernel about a period, in words.

use std::path::Path;

use pefleet_kernel::Time;
use pefleet_kernel::card_times::Spread;
use pefleet_kernel::compare::{Comparison, DONE_MIN, Number, Side, Unit, What, Why};
use pefleet_kernel::follow::Next;
use pefleet_kernel::insights::{
    AGAIN, CAUSE_SECS, GOALS_MIN, Holder, Insights, Kind, Period, Suggestion, WhyNot,
};
use pefleet_kernel::text::fmt_secs;
use pefleet_kernel::times::State;

use crate::cards::KEPT;
use crate::engine::{local_time, seconds};
use crate::list::{align, escape};
use crate::state::span;

/// So many of the places where a person was waited for have a line.
const LONGEST: usize = 3;

/// The period that a person means. It ends now at the latest. None if a time cannot be read
pub fn period(since: &str, until: Option<&str>, now: Time) -> Option<Period> {
    let to = until.map_or(Some(now), |until| moment(until, now))?;
    Some(Period {
        from: moment(since, now)?,
        to: to.min(now),
    })
}

/// A time such as `3h` or `7d` ago, or a local one with or without seconds
fn moment(typed: &str, now: Time) -> Option<Time> {
    if let Some(span) = span(typed) {
        return Some(now - span);
    }
    let whole = [typed.to_string(), format!("{typed}:00")];
    let read = |text: &String| {
        // The system makes another day of February 30.
        seconds(text).filter(|time| local_time(*time) == *text)
    };
    whole.iter().find_map(read)
}

/// `asked` is the period as it was typed. The history can begin later.
pub fn in_words(found: &Insights, asked: Period, history: &Path) -> String {
    let length = fmt_secs(found.to - found.from);
    if found.why_not == Some(WhyNot::NoHistory) && found.cards.is_none() {
        return format!(
            "Cannot tell: nothing is recorded for this time. What goals do is written to {}\n",
            history.display()
        );
    }
    let mut lines = Vec::new();
    let unknown = unknown(found);
    let gap = format!("for {unknown} of the time of goals under way, nobody knows where they were");
    match found.why_not {
        Some(WhyNot::FewGoals) => lines.push(format!(
            "Cannot tell what to change: {} of at least {GOALS_MIN} goals came to another step or state. Try a longer time with --since",
            found.moved
        )),
        Some(WhyNot::Holes) => lines.push(format!("Cannot tell what to change: {gap}")),
        Some(WhyNot::NoHistory) | None => {}
    }
    lines.push(format!("{length}, {}", done(found)));
    if found.from > asked.from {
        let begin = local_time(found.from);
        lines.push(format!("The history begins at {begin}"));
    }
    if found.why_not != Some(WhyNot::Holes) && found.unknown_secs > 0 {
        lines.push(format!("Incomplete: {gap}"));
    }
    lines.push(String::new());
    lines.extend(waiting(found));
    lines.push(String::new());
    lines.push(slots(found));
    lines.extend(not_started(found));
    lines.push(person(found));
    lines.extend(quick(found));
    lines.extend(longest(found));
    lines.extend(elsewhere(found));
    if !found.park_reasons.is_empty() {
        lines.push("PARKS".into());
        for row in &found.park_reasons {
            lines.push(format!(
                "  {}  {} on {}",
                row.reason.code(),
                plural(row.stops, "stop"),
                plural(row.goals, "goal")
            ));
        }
    }
    lines.extend(cards(found));
    lines.extend(again(found));
    lines.extend(themes(found));
    let (not_now, to_try): (Vec<&Suggestion>, Vec<&Suggestion>) = found
        .suggestions
        .iter()
        .partition(|one| matches!(one, Suggestion::KeepLimit { .. }));
    for (head, all) in [("TRY", to_try), ("NOT NOW", not_now)] {
        if !all.is_empty() {
            lines.push(String::new());
            lines.push(head.into());
            lines.extend(all.into_iter().flat_map(|one| suggestion(found, one)));
        }
    }
    let lines = lines.iter().map(|line| escape(line) + "\n");
    lines.collect()
}

/// For which part of the time of goals under way nobody knows where they were
fn unknown(found: &Insights) -> String {
    percent(found.unknown_secs, found.known_secs + found.unknown_secs)
}

fn percent(part: i64, whole: i64) -> String {
    format!("{}%", (part * 100 + whole / 2) / whole.max(1))
}

fn plural(count: usize, what: &str) -> String {
    format!("{count} {what}{}", if count == 1 { "" } else { "s" })
}

fn done(found: &Insights) -> String {
    let mut steps: Vec<(usize, &str)> = Vec::new();
    for done in &found.done {
        match steps.iter_mut().find(|(_, step)| *step == done.last_step) {
            Some((count, _)) => *count += 1,
            None => steps.push((1, &done.last_step)),
        }
    }
    steps.sort_by_key(|(count, _)| std::cmp::Reverse(*count));
    let steps = steps.iter().enumerate().map(|(i, (count, step))| {
        let count = match i {
            0 => format!("{} done", plural(*count, "goal")),
            _ => count.to_string(),
        };
        format!("{count} after `{step}`")
    });
    let steps: Vec<String> = steps.collect();
    match steps[..] {
        [] => "no goal done".into(),
        _ => steps.join(", "),
    }
}

/// The table of the causes
fn waiting(found: &Insights) -> Vec<String> {
    if found.waiting.is_empty() {
        return vec!["No goal under way waited for anything".into()];
    }
    let (causes, other) = found.named_causes();
    let row = |what: &str, secs: i64, goals: String| vec![what.into(), fmt_secs(secs), goals];
    let mut rows = vec![vec![
        "GOALS UNDER WAY WAITED FOR".into(),
        "TIME".into(),
        "GOALS".into(),
    ]];
    for cause in &causes {
        let what = what(cause.kind, &cause.name, &cause.used_by, cause.holder);
        rows.push(row(&what, cause.secs, cause.goals.len().to_string()));
    }
    if other > 0 {
        rows.push(row("other", other, "-".into()));
    }
    let mut goals: Vec<&String> = found.waiting.iter().flat_map(|part| &part.goals).collect();
    goals.sort_unstable();
    goals.dedup();
    let mut total = row("total", found.waited(), goals.len().to_string());
    let (start, end) = (found.in_line.start, found.in_line.end);
    total.push(format!(
        "under way in line: {start} at the start, {end} at the end"
    ));
    rows.push(total);
    align(&rows).lines().map(String::from).collect()
}

/// A cause of waiting in words
fn what(
    kind: Kind,
    name: &Option<String>,
    used_by: &Option<String>,
    holder: Option<Holder>,
) -> String {
    let name = name.as_deref().unwrap_or_default();
    let step = used_by.as_deref().unwrap_or_default();
    match (kind, holder) {
        (Kind::Slot, _) => "a slot".into(),
        (Kind::Other, _) => "other".into(),
        (Kind::Resource, Some(Holder::Parked)) => {
            format!("{name}, which a goal parked at {step} held")
        }
        (Kind::Resource, Some(Holder::Errand)) => {
            format!("{name}, while an errand at {step} used it")
        }
        (Kind::Resource, _) => format!("{name}, while step {step} used it"),
    }
}

/// Each limit of goals at once in the period, in the order in which they came
fn limits(found: &Insights) -> String {
    let mut limits: Vec<String> = Vec::new();
    for limit in found.limits.iter().map(|limit| limit.limit.to_string()) {
        if !limits.contains(&limit) {
            limits.push(limit);
        }
    }
    limits.join(", ")
}

fn slots(found: &Insights) -> String {
    let worked = found.worked();
    let mut steps: Vec<(i64, &str)> = Vec::new();
    for step in found.steps.iter().filter(|step| step.working > 0) {
        steps.push((step.working, &step.step));
    }
    steps.sort_by_key(|(secs, _)| std::cmp::Reverse(*secs));
    let steps = steps.iter();
    let steps: Vec<String> = steps
        .map(|(secs, step)| format!("{step} {}", percent(*secs, worked)))
        .collect();
    let steps = match steps[..] {
        [] => "nobody worked".into(),
        _ => steps.join(", "),
    };
    format!(
        "SLOTS   all taken {} of the time (limit {}): {steps}",
        percent(found.slots.full_secs, found.to - found.from),
        limits(found)
    )
}

/// Goals that had not started although nothing that they come after was left. The table above is not about them.
fn not_started(found: &Insights) -> Option<String> {
    let (waited, end) = (found.not_started.waited_secs, found.not_started.end);
    if (waited, end) == (Some(0), Some(0)) {
        return None;
    }
    let count = match end {
        Some(1) => "1 goal was ready to start at the end".into(),
        Some(end) => format!("{end} goals were ready to start at the end"),
        None => "How many goals were ready to start is not recorded".into(),
    };
    let waited = match waited {
        Some(0) => "No wait of such goals for a slot is recorded".into(),
        // Adding a goal or changing its `after` leaves no line in the history.
        Some(secs) => format!(
            "Such goals waited about {} in total with all slots taken",
            fmt_secs(secs)
        ),
        None => "How long such goals waited is not recorded".into(),
    };
    Some(format!("READY   {count}. {waited}"))
}

fn person(found: &Insights) -> String {
    let person = &found.person;
    let held = found.held_by_parked();
    let because = match held {
        0 => "No goal under way waited for what parked goals held".into(),
        _ => format!(
            "Goals under way waited {} for what parked goals held",
            fmt_secs(held)
        ),
    };
    let mut line = format!(
        "PERSON  {} at gates, {} parked. {because}",
        fmt_secs(person.own_gate_secs()),
        fmt_secs(person.parked_secs - person.parked_condition_secs)
    );
    if person.parked_condition_secs > 0 {
        line += &format!(
            ". Parked waiting for a condition: {}",
            fmt_secs(person.parked_condition_secs)
        );
    }
    if person.alone_secs >= CAUSE_SECS {
        line += &format!(
            ". For {}, nobody worked while goals were there",
            fmt_secs(person.alone_secs)
        );
    }
    line
}

/// The part of the time at gates that a person could have ended in a minute
fn quick(found: &Insights) -> Option<String> {
    let person = &found.person;
    (person.quick_secs > 0).then(|| {
        format!(
            "        {} of the time at gates was for quick decisions ({})",
            fmt_secs(person.quick_secs),
            plural(person.quick_goals, "goal")
        )
    })
}

/// Where a person was waited for longest
fn longest(found: &Insights) -> Vec<String> {
    let waits = found.person.waits.iter().take(LONGEST);
    let rows: Vec<Vec<String>> = waits
        .map(|wait| {
            let place = match wait.state {
                State::Parked => "parked at",
                _ => "at the gate",
            };
            let still = if wait.still { ", still there" } else { "" };
            let quick = match wait.quick_decision {
                true => ", a quick decision",
                false => "",
            };
            let place = format!("{} {place} {}{quick}{still}", wait.goal, wait.step);
            vec![fmt_secs(wait.secs), place]
        })
        .collect();
    let lines = align(&rows);
    lines
        .lines()
        .map(|line| format!("        {line}"))
        .collect()
}

/// The time at gates where somebody else had the next move, as the follower said, and where goals waited longest for
/// that. Nothing if there was none, as without a follower
fn elsewhere(found: &Insights) -> Vec<String> {
    let person = &found.person;
    let mut parts = Vec::new();
    if person.others_secs > 0 {
        let secs = fmt_secs(person.others_secs);
        parts.push(format!("{secs} at gates where others had the next move"));
    }
    if person.worker_secs > 0 {
        let secs = fmt_secs(person.worker_secs);
        parts.push(match parts.is_empty() {
            true => format!("{secs} at gates where their worker had the next move"),
            false => format!("{secs} where their worker had it"),
        });
    }
    if parts.is_empty() {
        return Vec::new();
    }
    let waits = person.elsewhere.iter().take(LONGEST);
    let rows: Vec<Vec<String>> = waits
        .map(|wait| {
            let still = if wait.still { ", still there" } else { "" };
            let who = match wait.next {
                Next::Worker => "its worker",
                _ => "others",
            };
            let place = format!("{} at the gate {}, {who}{still}", wait.goal, wait.step);
            vec![fmt_secs(wait.secs), place]
        })
        .collect();
    let mut lines = vec![format!("OTHERS  {}", parts.join(", "))];
    let table = align(&rows);
    lines.extend(table.lines().map(|line| format!("        {line}")));
    lines
}

/// The table of the themes, if there are any
fn themes(found: &Insights) -> Vec<String> {
    if found.themes.is_empty() {
        return Vec::new();
    }
    // Only with a follower that has said that others had the next move
    let others = found.themes.iter().any(|sums| sums.others_secs > 0);
    let mut head = vec!["THEME", "GOALS", "DONE", "WORK", "WAITED", "PERSON"];
    head.extend(others.then_some("OTHERS"));
    let rows = found.themes.iter().map(|sums| {
        let secs = [sums.working_secs, sums.waited_secs, sums.person_secs];
        let [work, waited, person] = secs.map(fmt_secs);
        let theme = sums.theme.as_deref().unwrap_or("no theme");
        let (goals, done) = (sums.goals.to_string(), sums.done.to_string());
        let mut row = vec![theme.into(), goals, done, work, waited, person];
        row.extend(others.then(|| fmt_secs(sums.others_secs)));
        row
    });
    let rows: Vec<Vec<String>> = [head.into_iter().map(String::from).collect()]
        .into_iter()
        .chain(rows)
        .collect();
    let table = align(&rows);
    let lines = table.lines().map(String::from);
    [String::new()].into_iter().chain(lines).collect()
}

/// How long decisions waited, as far as the cards say. Nothing if there was nothing to write a card about
fn cards(found: &Insights) -> Vec<String> {
    let Some(cards) = &found.cards else {
        return vec![format!("CARDS   {}", unknown_cards("this time"))];
    };
    let after = |count: usize, spread: Option<Spread>| {
        let spread = spread.map(|spread| {
            let median = fmt_secs(spread.median_secs);
            match count {
                1 => format!(" after {median}"),
                _ => format!(
                    " after {median} (median), {} at most",
                    fmt_secs(spread.longest_secs)
                ),
            }
        });
        spread.unwrap_or_default()
    };
    let without = &cards.without_card;
    let mut lines = Vec::new();
    if cards.condition_secs + cards.person_secs + cards.proposal_secs + cards.unknown_secs > 0 {
        lines.push(format!("CARDS   Named waits: {} for a condition, {} for a person, {} proposed for closure, {} unknown",fmt_secs(cards.condition_secs),fmt_secs(cards.person_secs),fmt_secs(cards.proposal_secs),fmt_secs(cards.unknown_secs)));
    }
    if cards.written + cards.answered > 0 {
        let (written, answered) = (cards.written, cards.answered);
        let after = after(answered, cards.to_answer);
        lines.push(format!("{written} written, {answered} answered{after}"));
    }
    if cards.decided > 0 {
        lines.push(format!(
            "{} of these answers: a decision about the goal, such as an approval",
            cards.decided
        ));
    }
    if cards.unanswered > 0 {
        lines.push(format!(
            "{} ended without a recorded answer, perhaps after one in the chat",
            cards.unanswered
        ));
    }
    if let Some(oldest) = cards.waiting.first() {
        let count = cards.waiting.len();
        let secs = fmt_secs(oldest.secs);
        let name = &oldest.name;
        let mut line = match count {
            1 => format!("1 had no answer at the end: {name}, for {secs}"),
            _ => format!("{count} had no answer at the end, the oldest for {secs}: {name}"),
        };
        line += &match (count, cards.unanswered_elsewhere) {
            (_, 0) => String::new(),
            (1, _) => ". It was at a gate where others or its worker had the next move".into(),
            (_, elsewhere) => format!(
                ". {elsewhere} of them at gates where others or their worker had the next move"
            ),
        };
        lines.push(line);
    }
    if cards.taken > 0 {
        let answers = plural(cards.taken, "answer");
        let after = after(cards.taken, cards.to_take);
        lines.push(format!("{answers} read by an agent{after}"));
    }
    if cards.not_taken > 0 {
        let answers = plural(cards.not_taken, "answer");
        lines.push(format!("{answers} not read by an agent at the end"));
    }
    lines.extend(action_lines(&cards.action));
    if without.gates > 0 {
        let gates = plural(without.gates, "gate");
        let (secs, longest) = (fmt_secs(without.secs), fmt_secs(without.longest_secs));
        lines.push(match without.gates {
            1 => format!("1 gate waited {secs} without a card"),
            _ => format!("{gates} waited {secs} without a card, {longest} at most"),
        });
    }
    if without.before_card_secs > 0 {
        lines.push(format!(
            "Gates with a card waited {} until it was written",
            fmt_secs(without.before_card_secs)
        ));
    }
    let heads = ["CARDS"].into_iter().chain(std::iter::repeat(""));
    let lines = heads.zip(lines);
    lines
        .map(|(head, line)| format!("{head:<8}{line}"))
        .collect()
}

fn unknown_cards(time: &str) -> String {
    format!(
        "not known for {time}: some cannot be read, or were deleted {} days after they were closed",
        KEPT / 86400
    )
}

/// What was done more than once
fn again(found: &Insights) -> Option<String> {
    let mut parts: Vec<(usize, String)> = Vec::new();
    for step in &found.steps {
        for fixes in step.fixes.iter().filter(|fixes| fixes.times >= AGAIN) {
            let text = format!(
                "{} asked for a fix {} times in {}",
                fixes.check, fixes.times, step.step
            );
            parts.push((fixes.times, text));
        }
        if step.sent_back >= AGAIN {
            let text = format!(
                "goals were sent back {} times from {}",
                step.sent_back, step.step
            );
            parts.push((step.sent_back, text));
        }
    }
    parts.sort_by_key(|(times, _)| std::cmp::Reverse(*times));
    let parts: Vec<String> = parts.into_iter().map(|(_, text)| text).collect();
    (!parts.is_empty()).then(|| format!("AGAIN   {}", parts.join(", ")))
}

/// The lines about a suggestion, also what can be wrong with it
fn suggestion(found: &Insights, one: &Suggestion) -> Vec<String> {
    let (what, but) = match one {
        Suggestion::DropStep { step, repeated_by } => {
            let numbers = found.step(step);
            let (same, all) = numbers.map_or((0, 0), |step| (step.same_commit, step.passed));
            (
                format!(
                    "Drop the step {step}. {repeated_by} has all of its resources and checks, and {step} has changed no commit in {same} of {all} runs."
                ),
                format!(
                    "Then an error shows only in {repeated_by}, after the steps in between. Look whether a later request needs what {step} writes."
                ),
            )
        }
        Suggestion::PastLimit { step } => {
            let (secs, _) = found.for_a_slot(step);
            (
                format!(
                    "Set \"past_limit\": true for the step {step}. Goals waited {} before it for nothing but a slot.",
                    fmt_secs(secs)
                ),
                "Then one more goal can work at a time.".into(),
            )
        }
        Suggestion::RaiseLimit { limit } => (
            format!(
                "A higher PEFLEET_MAX_PARALLEL than {limit}. Others waited for a slot to start, and goals under way hardly waited."
            ),
            "Look whether the resources of these goals are free. The numbers also do not show what the limit protects, such as your tokens, this machine and your own time.".into(),
        ),
        Suggestion::KeepLimit { .. } => (
            "A higher PEFLEET_MAX_PARALLEL: goals under way already wait, and more of them would join the line.".into(),
            String::new(),
        ),
    };
    let mut lines = vec![format!("- {what}")];
    if !but.is_empty() {
        lines.push(format!("  {but}"));
    }
    lines
}

// --- Two periods ------------------------------------------------------------------

/// The blocks of the table, in the order in which the kernel has the numbers
const BLOCKS: [&str; 7] = [
    "GOALS",
    "WAITED, PER GOAL DONE",
    "WORKED, PER VISIT TO THE STEP",
    "SLOTS, READY AND PERSON",
    "CARDS",
    "AGAIN, PER 100 VISITS TO THE STEP",
    "PARKS (distinct goals)",
];

/// The position of that about cards
const CARDS: usize = 4;

/// The numbers of two periods side by side. `asked` has them as they were typed.
pub fn compared_in_words(found: &Comparison, asked: [Period; 2], history: &Path) -> String {
    let sides = [
        (Side::Before, "before", &found.before, asked[0]),
        (Side::After, "after", &found.after, asked[1]),
    ];
    let doubts = |side: Side| {
        found
            .doubts
            .iter()
            .filter(move |doubt| doubt.period == side)
    };
    let nothing = |side| doubts(side).any(|doubt| doubt.why == Why::NoHistory);
    let time = match (nothing(Side::Before), nothing(Side::After)) {
        (true, true) => Some("either time"),
        (true, false) => Some("the time before"),
        (false, true) => Some("the time after"),
        (false, false) => None,
    };
    if let Some(time) = time {
        return format!(
            "Cannot compare: nothing is recorded for {time}. What goals do is written to {}\n",
            history.display()
        );
    }
    let gap = |name: &str, found: &Insights| {
        format!(
            "for {} of the time of goals under way {name}, nobody knows where they were",
            unknown(found)
        )
    };
    let mut lines = Vec::new();
    for (side, name, found, _) in sides {
        for doubt in doubts(side) {
            let why = match doubt.why {
                Why::FewDone => {
                    let done = plural(found.done.len(), "goal");
                    format!("{done} done {name}, and it takes at least {DONE_MIN}")
                }
                Why::Holes => gap(name, found),
                Why::NoHistory => continue, // has its own answer above
            };
            lines.push(format!("Cannot tell whether anything is different: {why}"));
        }
    }
    for (_, name, found, _) in sides {
        lines.push(format!(
            "{:<6}  {} to {}, {}, limit {}",
            name.to_uppercase(),
            local_time(found.from),
            local_time(found.to),
            fmt_secs(found.to - found.from),
            limits(found)
        ));
    }
    // Only the earlier one can begin before the history, or nothing would be recorded for it.
    let (_, _, before, asked) = sides[0];
    if before.from > asked.from {
        let begin = local_time(before.from);
        lines.push(format!("The history begins at {begin}"));
    }
    for (_, name, found, _) in sides {
        if found.unknown_secs > 0 && !found.has_holes() {
            lines.push(format!("Incomplete: {}", gap(name, found)));
        }
    }
    for (_, name, found, _) in sides {
        if let Some(cards) = &found.cards {
            lines.extend(
                action_lines(&cards.action)
                    .into_iter()
                    .map(|s| format!("CARDS {name}  {s}")),
            );
        } else {
            let time = format!("the time {name}");
            lines.push(format!("Cards: {}", unknown_cards(&time)));
        }
    }
    let mut rows: Vec<Vec<String>> = Vec::new();
    for (block, head) in BLOCKS.iter().enumerate() {
        let numbers = found.numbers.iter();
        let numbers = numbers.filter(|number| label(&number.what).0 == block && is_shown(number));
        let mut numbers = numbers.map(row).peekable();
        if numbers.peek().is_some() {
            rows.push(Vec::new());
            rows.push(
                [head, "BEFORE", "AFTER", "DIFFERENCE"]
                    .map(String::from)
                    .into(),
            );
            rows.extend(numbers);
        }
    }
    let table = align(&rows);
    lines.extend(table.lines().map(String::from));
    lines.push(String::new());
    lines.push("(N) is the number of goals that waited, of visits that ended, of answers, or of gates without a card. - is not known, or there is nothing to divide by.".into());
    let lines = lines.iter().map(|line| escape(line) + "\n");
    lines.collect()
}

/// Something that happened in neither period needs no row.
fn is_shown(number: &Number) -> bool {
    let nothing = match label(&number.what).0 {
        // No answer, so there is no time until it either
        CARDS => {
            let counts = number.counts.map(|counts| [counts.before, counts.after]);
            let mut counts = counts.into_iter().flatten().flatten();
            let values = [number.before, number.after];
            values.into_iter().flatten().all(|value| value == 0) && counts.all(|count| count == 0)
        }
        _ => (number.before, number.after) == (Some(0), Some(0)),
    };
    !nothing || matches!(number.what, What::Done | What::WaitedTotal)
}

/// The block of a number, and its name there
fn label(number: &What) -> (usize, String) {
    let (block, text) = match number {
        What::Done => (0, "done"),
        What::DoneRate => (0, "done per 24 hours"),
        What::DoneAfter { step } => return (0, format!("done after `{step}`")),
        What::Waited {
            kind,
            name,
            used_by,
            holder,
        } => return (1, what(*kind, name, used_by, *holder)),
        What::WaitedOther => (1, "other"),
        What::WaitedTotal => (1, "total"),
        What::InLineStart => (1, "under way in line at the start"),
        What::InLineEnd => (1, "under way in line at the end"),
        What::Worked { step } => (2, step.as_str()),
        What::SlotsFull => (3, "all slots taken"),
        What::ReadyEnd => (3, "ready to start at the end"),
        What::WaitedToStart => (3, "waited to start, per goal done"),
        What::AtGates => (3, "at gates, per goal done"),
        What::AtQuickGates => (3, "for quick decisions, per goal done"),
        What::ParkStops { reason } => (6, reason.code()),
        What::Parked => (3, "parked, per goal done"),
        What::HeldByParked => (3, "held up by parked goals, per goal done"),
        What::Alone => (3, "nobody worked while goals were there"),
        What::CardsWritten => (CARDS, "written"),
        What::CardsAnswered => (CARDS, "answered"),
        What::AnswerMedian => (CARDS, "from card to answer, median"),
        What::AnswerLongest => (CARDS, "from card to answer, longest"),
        What::CardsWaiting => (CARDS, "without an answer at the end"),
        What::CardsWaitingLongest => (CARDS, "the oldest of these"),
        What::TakeMedian => (CARDS, "from answer to agent, median"),
        What::TakeLongest => (CARDS, "from answer to agent, longest"),
        What::WithoutCard => (CARDS, "gates without a card, per goal done"),
        What::BeforeCard => (CARDS, "gates until their card, per goal done"),
        What::Fixes { step, check } => return (5, format!("{check} asked for a fix in {step}")),
        What::SentBack { step } => return (5, format!("sent back from {step}")),
    };
    (block, text.into())
}

fn row(number: &Number) -> Vec<String> {
    let unit = number.unit;
    let counts = number.counts;
    let cell = |value: Option<i64>, count: Option<usize>| match (value, count) {
        (None, _) => "-".into(),
        (Some(value), None) => amount(unit, value, "%"),
        (Some(value), Some(count)) => format!("{} ({count})", amount(unit, value, "%")),
    };
    let difference = number.difference.map_or("-".into(), |by| {
        let sign = match by {
            ..0 => "-",
            0 => "",
            1.. => "+",
        };
        let points = if by.abs() == 1 { " point" } else { " points" };
        format!("{sign}{}", amount(unit, by.abs(), points))
    });
    vec![
        label(&number.what).1,
        cell(number.before, counts.and_then(|counts| counts.before)),
        cell(number.after, counts.and_then(|counts| counts.after)),
        difference,
    ]
}

/// A value with its unit. `percent` is what stands behind a percentage.
fn amount(unit: Unit, value: i64, percent: &str) -> String {
    match unit {
        Unit::Stops | Unit::Goals | Unit::Cards | Unit::GoalsPerDay | Unit::Per100Visits => {
            value.to_string()
        }
        Unit::Secs | Unit::SecsPerDone | Unit::SecsPerVisit => fmt_secs(value),
        Unit::PercentOfDone | Unit::PercentOfTime => format!("{value}{percent}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_period_is_typed_as_a_span_or_as_a_local_time() {
        let now = 1_797_200_000;
        let of = |since, until| period(since, until, now).map(|found| (found.from, found.to));
        assert_eq!(of("24h", None), Some((now - 86_400, now)));
        assert_eq!(of("7d", Some("30m")), Some((now - 604_800, now - 1800)));
        let time = local_time(now - 3600);
        assert_eq!(of(&time, None), Some((now - 3600, now)));
        let minute = &time[..time.len() - 3];
        let whole = format!("{minute}:00");
        assert_eq!(of(minute, None), of(&whole, None));
        let later = local_time(now + 3600);
        assert_eq!(of("1h", Some(&later)), Some((now - 3600, now)));
        for wrong in [
            "",
            "h",
            "0h",
            "-1h",
            "3",
            "3w",
            "2026-02-30 10:00",
            "2026-12-13",
        ] {
            assert_eq!(of(wrong, None), None, "{wrong}");
            assert_eq!(of("1h", Some(wrong)), None, "{wrong}");
        }
    }
}

pub(crate) mod retro;

pub fn with_clarifications(mut text: String, r: &serde_json::Value) -> String {
    if r["assessed"] == 0 && r["unknown"] == 0 && r["open"] == 0 {
        return text;
    }
    if r["assessed"] == 0 {
        text.push_str(&format!(
            "CLARIFICATIONS   No assessable decisions. Unknown: {}, open: {}.\n",
            r["unknown"], r["open"]
        ));
        return text;
    }
    text.push_str(&format!("\nCLARIFICATIONS   {} of {} assessed decisions needed explanation. Unknown: {}, open: {}, partial: {}, unknown guidance: {}. Reasons: {}. Counts only, no conclusion from missing or small samples.\n",r["positive"],r["assessed"],r["unknown"],r["open"],r["partial"],r["unknown_exposure"],r["reasons"]));
    for pair in r["comparisons"].as_array().into_iter().flatten() {
        let side = |key: &str| format!("{}/{}", pair[key]["same_reason"], pair[key]["assessed"]);
        text.push_str(&format!(
            "  {} {} {} before {}, after {} ({})\n",
            pair["writer"],
            pair["kind"],
            pair["reason"],
            side("before"),
            side("after"),
            pair["status"]
        ));
    }
    text
}

fn action_lines(a: &pefleet_kernel::card_times::action::Report) -> Vec<String> {
    let mut lines = Vec::new();
    for (label, n) in [("saved", &a.saved), ("applied", &a.applied)] {
        if n.operator + n.inbox > 0 {
            lines.push(format!(
                "Goal replies {label}: {} via operator, {} direct inbox",
                n.operator, n.inbox
            ));
        }
    }
    for (label, v) in [
        ("saved to applied", &a.saved_to_applied),
        ("taken to applied", &a.taken_to_applied),
        ("applied to worker start", &a.applied_to_start),
        ("saved to worker start", &a.saved_to_start),
    ] {
        if let Some(s) = v.spread {
            lines.push(format!(
                "{label}: {}, median {}, longest {}",
                v.count,
                fmt_secs(s.median_secs),
                fmt_secs(s.longest_secs)
            ));
        }
        if v.unknown > 0 {
            lines.push(format!("{label}: {} unknown", v.unknown))
        }
    }
    let w = &a.outstanding;
    for (label, wait) in [
        ("take", &w.take),
        ("operator judgment", &w.disposition),
        ("application", &w.apply),
        ("worker start", &w.start),
    ] {
        if let Some(t) = wait.oldest_secs {
            lines.push(format!(
                "Awaiting {label}: {}, oldest {}",
                wait.count,
                fmt_secs(t)
            ));
        }
    }
    for (label, n) in [
        ("superseded", a.superseded),
        ("without a worker step", a.without_start),
        ("outcome unknown", a.unlinked),
        ("stage unknown", w.unknown),
    ] {
        if n > 0 {
            lines.push(format!("Goal replies: {n} {label}"))
        }
    }
    if a.partial && !lines.is_empty() {
        lines.push("Reply timing is incomplete.".into())
    }
    lines
}
