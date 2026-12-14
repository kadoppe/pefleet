//! Is the queue valid? `check` says so, `run` and `tick` refuse to work with one that is not, and `doctor` looks at
//! this too.

use pefleet_kernel::Queue;
use pefleet_kernel::problems::{branch_clashes, problems};
use serde_json::Value;

use crate::engine::{Engine, Failure};
use crate::files::{self, Flaw};

/// The queue, without the problems that stop the rounds
pub fn sound(engine: &Engine) -> Result<Value, Failure> {
    let json = engine.store.json()?;
    let found = problems(&json).map_err(cannot)?;
    if found.is_empty() {
        return Ok(json);
    }
    Err(Failure::Lines(found.join("\n")))
}

/// The same, and what is wrong with single goals. This does not stop the rounds.
pub fn inspect(engine: &Engine) -> Result<(Queue, Vec<Flaw>), Failure> {
    let json = sound(engine)?;
    let clashes = branch_clashes(&json, &engine.settings.kernel.branch_prefix);
    let clashes = clashes.into_iter().map(|why| Flaw { why, repair: None });
    let mut found: Vec<Flaw> = clashes.collect();
    let queue = Queue::from_json(json).map_err(cannot)?;
    // Values of a wrong type stop most commands, whichever goal has them.
    queue.check_types()?;
    // Only `add --from` and `issues` need this record, so it stops nothing else.
    let taken = queue.check_taken().err();
    found.extend(taken.map(|why| Flaw { why, repair: None }));
    found.extend(files::missing(&engine.settings, queue.goals()));
    Ok((queue, found))
}

fn cannot(why: String) -> Failure {
    Failure::Told(format!("cannot read queue.json: {why}"))
}
