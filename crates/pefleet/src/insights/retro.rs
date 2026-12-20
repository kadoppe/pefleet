//! Private review of finished work. Only numbers and fixed text leave the process.
use std::collections::VecDeque;
use std::io::{self, Write};
use std::time::Duration;

use pefleet_kernel::insights::retro::{Finding, Signal, findings};

use crate::engine::{Engine, Failure, complain};
use crate::history::Cursor;
use crate::options::{Done, told};

pub(crate) fn run(engine: &Engine, words: &[&str]) -> Done {
    let follow = match words {
        [] => false,
        ["--follow"] => true,
        _ => return told("usage: retro [--follow]"),
    };
    let mut cursor = Cursor::default();
    let mut seen = VecDeque::new();
    let mut starting = true;
    let mut warned = false;
    loop {
        if engine.has_lost_its_home() {
            return told("review stopped because the queue moved");
        }
        let batch = cursor
            .recent(&engine.settings.home, starting && follow)
            .map_err(|_| Failure::Told("cannot review history".into()))?;
        if starting || batch.is_some() {
            let queue = engine
                .store
                .read()
                .map_err(|_| Failure::Told("cannot read queue for review".into()))?;
            if queue.check_usable().is_err() || engine.has_lost_its_home() {
                return told("cannot use queue for review");
            }
            if let Some(batch) = batch {
                if batch.incomplete && !warned {
                    complain("retro: history is incomplete, some findings may be missing");
                    warned = true;
                }
                let mut printed = 0;
                for finding in findings(&batch.moves, &queue, batch.first) {
                    if seen.contains(&finding.key) {
                        continue;
                    }
                    writeln!(io::stdout(), "{}", report(&finding))
                        .map_err(|_| Failure::Told("cannot print review".into()))?;
                    seen.push_back(finding.key);
                    if seen.len() > 256 {
                        seen.pop_front();
                    }
                    printed += 1;
                    if printed == 3 {
                        break;
                    }
                }
            }
        }
        if !follow {
            return Ok(());
        }
        if starting {
            complain("retro: following new endings until interrupted");
            starting = false;
        }
        if !engine.pause(Duration::from_secs(5)) {
            return Ok(());
        }
    }
}

fn report(item: &Finding) -> String {
    let (title, action) = match item.key.signal {
        Signal::Fix(_) => (
            "Project prerequisite to check (same check requested fixes)",
            "Validate the prerequisite before launch. Test with a bad input and its correction. Only the first should fail early, and the corrected run should need no fix.",
        ),
        Signal::Reject => (
            "Cause unknown (sent back from the same gate)",
            "Confirm whether both revisions missed the same requirement. Add a test before the gate that rejects the old case and accepts the revision. If it cannot be tested, propose an example for human review.",
        ),
        Signal::Park => (
            "Possible pefleet recovery fault (parked after resuming)",
            "Rule out external outages. Simulate a lost worker with a stand-in. If recovery repeats, make it safe to retry and test for one recovery per loss and completion after resume.",
        ),
    };
    let ending = if item.removed { "removed" } else { "done" };
    let goals = if item.goals == 1 { "goal" } else { "goals" };
    format!(
        "{title} at step {}. {} occurrences across {} {goals}. Latest goal {ending} at Unix time {}.\n{action}",
        item.key.index + 1,
        item.count,
        item.goals,
        item.at
    )
}
