//! Notifications of the desktop, for terminals that have none of their own.

use super::Probe;
use super::program::Program;

/// Show a notification with `osascript`, and with `notify-send` where that does not exist.
pub fn show(osascript: &Program, notify_send: &Program, probe: &Probe, title: &str, body: &str) {
    if osascript.find().is_none() {
        notify_send.finish(&[title, body], probe);
        return;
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
    osascript.finish(&script, probe);
}
