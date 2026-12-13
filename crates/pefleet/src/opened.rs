//! What `pefleet opened` prints: the gates that have opened without a person, for whoever looks at them afterwards.

use pefleet_kernel::json::{alt, get, text};
use pefleet_kernel::{Opening, Time};
use serde_json::{Value, json};

use crate::engine::{local_time, seconds};
use crate::shown::visible;

/// How much of what the conditions have said is shown
const LONG: usize = 120;

const REMOVED: &str = "removed";

/// The time that a person means with `12h`, `2d` or `2026-12-14 03:12`
pub fn since(given: &str, now: Time) -> Option<Time> {
    for (unit, secs) in [("h", 3600), ("d", 86_400)] {
        if let Some(count) = given.strip_suffix(unit) {
            // `parse` would also take a sign.
            let digits = count.bytes().all(|byte| byte.is_ascii_digit());
            let count = count.parse::<u32>().ok().filter(|_| digits)?;
            return Some(now - Time::from(count) * secs);
        }
    }
    let whole = format!("{given}:00");
    // The system makes another day of February 30.
    seconds(&whole).filter(|time| local_time(*time) == whole)
}

/// A time without its seconds, as [`since`] takes it
pub fn minute(time: Time) -> String {
    local_time(time).chars().take(16).collect()
}

/// One opening for outside programs
pub fn json(opening: &Opening) -> Value {
    let of = |key| alt(get(opening.record, key), &Value::Null);
    json!({
        "goal": opening.goal,
        "status": status(opening),
        "gate": of("gate"),
        "at": of("at"),
        "source": of("source"),
        "commit": of("commit"),
        "base": of("base"),
        "said": of("said"),
        "repo": alt(opening.repo, &Value::Null),
    })
}

/// A few short lines for each opening and no table, because somebody may read this on a phone. The last one is a
/// command that shows what nobody has seen.
pub fn in_words(openings: &[Opening]) -> String {
    let all: Vec<String> = openings.iter().map(one).collect();
    all.join("\n")
}

fn one(opening: &Opening) -> String {
    let of = |key| get(opening.record, key).as_str().unwrap_or_default();
    let time = minute(opening.at());
    let said = [of("said"), of("source")];
    let said = said.into_iter().find(|text| !text.is_empty());
    let mut lines = vec![
        format!("{time}  {} ({})", opening.goal, status(opening)),
        format!(
            "  {} ({})",
            text(get(opening.record, "gate")),
            cut(said.unwrap_or("?"))
        ),
    ];
    let (base, commit) = (short(of("base")), short(of("commit")));
    lines.push(match (base.is_empty(), commit.is_empty()) {
        (_, true) => "  at an unknown commit".into(),
        (true, false) => format!("  at {commit}"),
        (false, false) => format!("  git diff {base}...{commit}"),
    });
    // A condition can repeat what is in the work, such as the name of a file.
    let lines = lines.iter().map(|line| visible(line.as_bytes()) + "\n");
    lines.collect()
}

fn status<'a>(opening: &'a Opening) -> &'a str {
    opening.status.as_deref().unwrap_or(REMOVED)
}

/// What conditions say can fill the screen of a phone. `--json` has all of it.
fn cut(said: &str) -> String {
    match said.char_indices().nth(LONG) {
        Some((end, _)) => format!("{}...", &said[..end]),
        None => said.into(),
    }
}

/// Long enough to be the only one in a large repository
fn short(commit: &str) -> String {
    commit.chars().take(10).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_person_can_say_since_when_in_three_ways() {
        let now = seconds("2026-12-14 07:30:00").unwrap();
        assert_eq!(since("12h", now), Some(now - 43_200));
        assert_eq!(since("2d", now), Some(now - 172_800));
        assert_eq!(since("2026-12-14 07:00", now), Some(now - 1800));
        for wrong in [
            "",
            "h",
            "12",
            "-1h",
            "+1h",
            "1.5h",
            "12 h",
            "30m",
            "99999999999d",
            "2026-12-14",
            "2026-02-30 07:00",
            "2026-12-14 24:00",
            "2026-12-14 07:00:00",
        ] {
            assert_eq!(since(wrong, now), None, "{wrong}");
        }
    }
}
