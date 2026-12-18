//! Finding out how many tokens a goal uses. The kernel knows its requests, and the agent what was used for them.

use std::path::Path;

use pefleet_kernel::usage::{Answers, Found, GoalUsage, Tokens};
use pefleet_kernel::{Event, Goal};

use crate::chain::{Chain, goal_in};
use crate::drivers::{self, Harness, Request};
use crate::engine::Engine;
use crate::settings::Settings;

/// Ask the agent about the requests of a goal without stored numbers. This reads its records from the beginning,
/// which is too much for something that happens in every round.
fn look_up(harness: &dyn Harness, goal: &Goal) -> Answers {
    let asked = goal.asked();
    if asked.iter().all(|request| request.counted) {
        return Answers::new();
    }
    let requests = asked.iter().map(|request| Request {
        dir: Path::new(&request.dir),
        token: &request.token,
    });
    let found = harness.usage(&requests.collect::<Vec<_>>());
    let new = asked.into_iter().zip(found);
    let new = new.filter(|(request, _)| !request.counted);
    new.map(|(request, found)| (request.token, known(found)))
        .collect()
}

/// What each goal has used, from the queue and from the agent
pub fn of_goals(settings: &Settings, goals: &[Goal]) -> Vec<GoalUsage> {
    let goals = goals.iter();
    goals
        .map(|goal| goal.usage(&look_up(&*settings.harness_for(goal), goal)))
        .collect()
}

fn known(found: drivers::Found) -> Found {
    let used = match found {
        drivers::Found::Used(used) => used,
        drivers::Found::NotThere => return Found::NotThere,
        drivers::Found::Unknown => return Found::Unknown,
    };
    let used = used.into_iter().map(|(model, tokens)| {
        let drivers::Tokens {
            input,
            cache_write,
            cache_read,
            output,
        } = tokens;
        let tokens = Tokens {
            input,
            cache_write,
            cache_read,
            output,
        };
        (model, tokens)
    });
    Found::Used(used.collect())
}

impl Engine {
    /// Store what a done goal has used.
    pub fn count(&self, id: &str) -> Chain<()> {
        let queue = self.read()?;
        let goal = goal_in(&queue, id)?;
        // With a damaged queue, the numbers could not be stored, and each round would read everything again. Others
        // complain about the damage.
        if !goal.wants_count() || queue.check_usable().is_err() {
            return Ok(());
        }
        let answers = look_up(&*self.settings.harness_for(goal), goal);
        self.ask(None, &|_| Event::Counted {
            goal: id.into(),
            answers: answers.clone(),
        })?;
        Ok(())
    }
}

/// A number of tokens, short enough for a column: `999`, `1.2k`, `405k`, `7.0M`. It is rounded down.
pub fn fmt_tokens(count: u64) -> String {
    let (unit, name) = match count {
        ..1000 => return count.to_string(),
        1000..1_000_000 => (1000, "k"),
        1_000_000..1_000_000_000 => (1_000_000, "M"),
        _ => (1_000_000_000, "G"),
    };
    match count / unit {
        whole @ 100.. => format!("{whole}{name}"),
        whole => format!("{whole}.{}{name}", count % unit / (unit / 10)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_short_and_never_too_high() {
        for (count, text) in [
            (0, "0"),
            (999, "999"),
            (1000, "1.0k"),
            (84_299, "84.2k"),
            (99_999, "99.9k"),
            (405_999, "405k"),
            (999_999, "999k"),
            (7_000_000, "7.0M"),
            (12_300_000_000, "12.3G"),
        ] {
            assert_eq!(fmt_tokens(count), text);
        }
    }
}
