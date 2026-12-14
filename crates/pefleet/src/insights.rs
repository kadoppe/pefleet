//! What `pefleet insights` prints: the findings of the kernel about a period, in words.

use std::path::Path;

use pefleet_kernel::Time;
use pefleet_kernel::insights::{
    CAUSE_SECS, Cause, GOALS_MIN, Holder, Insights, Kind, Period, Suggestion, WhyNot,
};
use pefleet_kernel::text::fmt_secs;
use pefleet_kernel::times::State;

use crate::engine::{local_time, seconds};
use crate::list::{align, escape};
use crate::state::span;

/// So many rejections, or fixes that the same check asked for, are worth a word.
const AGAIN: usize = 3;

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
    if found.why_not == Some(WhyNot::NoHistory) {
        return format!(
            "Cannot tell: nothing is recorded for this time. What goals do is written to {}\n",
            history.display()
        );
    }
    let mut lines = Vec::new();
    let unknown = percent(found.unknown_secs, found.known_secs + found.unknown_secs);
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
    lines.extend(longest(found));
    lines.extend(again(found));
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
    let (causes, other) = match found.why_not {
        Some(WhyNot::FewGoals) => found.all_causes(),
        _ => found.causes(),
    };
    let row = |what: &str, secs: i64, goals: String| vec![what.into(), fmt_secs(secs), goals];
    let mut rows = vec![vec![
        "GOALS UNDER WAY WAITED FOR".into(),
        "TIME".into(),
        "GOALS".into(),
    ]];
    for cause in &causes {
        rows.push(row(&what(cause), cause.secs, cause.goals.len().to_string()));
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

fn what(cause: &Cause) -> String {
    let name = cause.name.as_deref().unwrap_or_default();
    let step = cause.used_by.as_deref().unwrap_or_default();
    match (cause.kind, cause.holder) {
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

fn slots(found: &Insights) -> String {
    let mut limits: Vec<String> = Vec::new();
    for limit in found.limits.iter().map(|limit| limit.limit.to_string()) {
        if !limits.contains(&limit) {
            limits.push(limit);
        }
    }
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
        limits.join(", ")
    )
}

/// Goals that had not started although nothing that they come after was left. The table above is not about them.
fn not_started(found: &Insights) -> Option<String> {
    let (waited, end) = (found.not_started.waited_secs, found.not_started.end);
    if (waited, end) == (Some(0), Some(0)) {
        return None;
    }
    let count = match end {
        Some(1) => "1 goal was ready to start at the end of this time".into(),
        Some(end) => format!("{end} goals were ready to start at the end of this time"),
        None => "How many goals were ready to start is not recorded".into(),
    };
    let waited = match waited {
        Some(0) => "No wait of such goals for a slot is recorded".into(),
        // Adding a goal or changing its `after` leaves no line in the history.
        Some(secs) => format!(
            "Such goals waited about {} with all slots taken",
            fmt_secs(secs)
        ),
        None => "How long such goals waited is not recorded".into(),
    };
    Some(format!("READY   {count}. {waited}"))
}

fn person(found: &Insights) -> String {
    let person = &found.person;
    let held = found.waiting.iter();
    let held = held.filter(|part| part.holder == Some(Holder::Parked));
    let held: i64 = held.map(|part| part.secs).sum();
    let because = match held {
        0 => "No goal under way waited for what parked goals held".into(),
        _ => format!(
            "Goals under way waited {} for what parked goals held",
            fmt_secs(held)
        ),
    };
    let mut line = format!(
        "PERSON  {} at gates, {} parked. {because}",
        fmt_secs(person.gate_secs),
        fmt_secs(person.parked_secs)
    );
    if person.alone_secs >= CAUSE_SECS {
        line += &format!(
            ". For {}, nobody worked while goals were there",
            fmt_secs(person.alone_secs)
        );
    }
    line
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
            let place = format!("{} {place} {}{still}", wait.goal, wait.step);
            vec![fmt_secs(wait.secs), place]
        })
        .collect();
    let lines = align(&rows);
    lines
        .lines()
        .map(|line| format!("        {line}"))
        .collect()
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
