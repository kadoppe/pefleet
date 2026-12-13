//! The worker of a goal, as the queue describes it, in the words of the drivers.

use std::path::{Path, PathBuf};

use pefleet_kernel::json::alt;
use pefleet_kernel::text::agent_name;
use pefleet_kernel::{Goal, Time};

use crate::drivers::{Harness, Place, Presence, Worker};
use crate::settings::Settings;

/// Is there a worker? Not if its terminal does not answer.
pub fn is_there(settings: &Settings, goal: &Goal) -> bool {
    let backend = goal.text("backend").unwrap_or(&settings.backend);
    let name = agent_name(goal.id());
    let text = |key| goal.text(key).map(String::from);
    let place = Place {
        pane: text("pane"),
        workspace: text("workspace"),
    };
    let worker = Worker {
        name: &name,
        place: &place,
    };
    let terminal = settings.terminal(backend);
    terminal.is_some_and(|terminal| terminal.state(&worker) != Presence::Gone)
}

/// The record of the session that got the current request
pub fn session(harness: &dyn Harness, goal: &Goal) -> Option<PathBuf> {
    let token = goal.text("token")?;
    let dir = alt(goal.get("workdir"), goal.get("cwd")).as_str()?;
    let known = goal.text("transcript");
    let known = known.filter(|_| goal.get("transcript_token") == token);
    harness.session(Path::new(dir), token, known.map(Path::new))
}

/// For how long the worker has been silent, in seconds. `None` if nobody knows.
pub fn silence(harness: &dyn Harness, goal: &Goal, now: Time) -> Option<i64> {
    let last = harness.last_record(&session(harness, goal)?)?;
    Some(goal.silence(last, now))
}
