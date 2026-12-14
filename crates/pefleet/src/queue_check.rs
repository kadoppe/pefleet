//! Is the queue valid? `check` says so, `run` and `tick` refuse to work with one that is not, and `doctor` looks at
//! this too.

use pefleet_kernel::problems::{branch_clashes, problems, unknown_keys};
use pefleet_kernel::{Queue, Status};
use serde_json::Value;

use crate::engine::{Engine, Failure};
use crate::files::{self, Flaw};

/// The queue, without anything that stops the rounds
pub fn sound(engine: &Engine) -> Result<(Value, Queue), Failure> {
    let json = engine.store.json()?;
    let found = problems(&json).map_err(cannot)?;
    if !found.is_empty() {
        return Err(Failure::Lines(found.join("\n")));
    }
    let queue = Queue::from_json(json.clone()).map_err(cannot)?;
    // Values of a wrong type stop them too, whichever goal has them.
    queue.check_types()?;
    Ok((json, queue))
}

/// The same, and what is wrong with single goals. This does not stop the rounds.
pub fn inspect(engine: &Engine) -> Result<(Queue, Vec<Flaw>), Failure> {
    let (json, queue) = sound(engine)?;
    let clashes = branch_clashes(&json, &engine.settings.kernel.branch_prefix);
    let clashes = clashes.into_iter().map(|why| Flaw { why, repair: None });
    let mut found: Vec<Flaw> = clashes.collect();
    found.extend(files::missing(&engine.settings, queue.goals()));
    Ok((queue, found))
}

/// A hint for each goal with keys in its steps that pefleet does not know. `add` refuses them, so they come from an
/// older or a newer version, or from a person who has edited the queue. The goal goes on as if they were not there.
pub fn ignored(engine: &Engine, queue: &Queue) -> Vec<Flaw> {
    let goals = queue.goals().iter();
    let unfinished = goals.filter(|goal| !matches!(goal.status(), Status::Done { .. }));
    let found = unfinished.filter_map(|goal| {
        let unknown = unknown_keys(goal.get("steps"));
        (!unknown.is_empty()).then(|| Flaw {
            why: format!(
                "{}: {}. pefleet ignores such a key. It is misspelled, or needs a newer pefleet",
                goal.id(),
                unknown.join("; ")
            ),
            repair: Some(format!(
                "if it is misspelled, stop the daemon, correct it in {}, and start the daemon again. If it needs a newer pefleet, update. A key of your own can stay",
                engine.store.path.display()
            )),
        })
    });
    found.collect()
}

fn cannot(why: String) -> Failure {
    Failure::Told(format!("cannot read queue.json: {why}"))
}
