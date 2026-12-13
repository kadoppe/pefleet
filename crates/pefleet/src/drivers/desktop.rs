//! Notifications of the desktop, for terminals that have none of their own.

use std::io::ErrorKind;

use super::program::Program;

/// Show a notification with `osascript`, and with `notify-send` where that does not exist.
pub fn show(osascript: &Program, notify_send: &Program, title: &str, body: &str) {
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
    let shown = osascript.status(&script);
    if shown.is_err_and(|error| error.kind() == ErrorKind::NotFound) {
        notify_send.succeeds(&[title, body]);
    }
}
