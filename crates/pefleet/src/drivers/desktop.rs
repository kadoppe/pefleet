//! Notifications of the desktop, for terminals that have none of their own.

use super::program::Program;
use super::{Obstacle, Probe, not_found, tell};

/// Show a notification with `osascript`, and with `notify-send` where that does not exist. An error says in a few
/// words why it may not have been seen.
pub fn show(
    osascript: &Program,
    notify_send: &Program,
    probe: &Probe,
    title: &str,
    body: &str,
) -> Result<(), String> {
    if osascript.find().is_none() {
        return tell(notify_send, &[title, body], probe);
    }
    let script = [
        "-e",
        "on run a",
        "-e",
        "display notification (item 2 of a) with title (item 1 of a)",
        "-e",
        "end run",
        title,
        body,
    ];
    tell(osascript, &script, probe)
}

/// What is missing for that, if anything is
pub fn obstacle(osascript: &Program, notify_send: &Program) -> Option<Obstacle> {
    if osascript.find().is_some() || notify_send.find().is_some() {
        return None;
    }
    let name = notify_send.path.to_string_lossy();
    Some(Obstacle {
        why: not_found(&name),
        repair: format!("install {name} if this machine has a desktop"),
    })
}
