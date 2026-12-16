//! Texts that workers and people get

pub const STALL_IDLE: &str = "Your work seems to have stopped. Carry on, and declare completion in the agreed format when you are done. If you cannot continue, ask for a human decision in the agreed format.";
pub const STALL_WORKING: &str = "Nothing has been recorded from you for a while. If you are only waiting for something slow to finish, keep waiting. If you are stuck, ask for a human decision in the agreed format.";
pub const CARRY_ON: &str = "Carry on from where you stopped.";
/// After a usage limit has stopped the worker in the middle of its work
pub const AFTER_LIMIT: &str = "The usage limit that stopped you should be over. Carry on from where you stopped, and declare completion in the agreed format when you are done.";

/// How entries of the log begin that `wait` compares with the queue, after their kind and their goal
pub const NO_CARD: &str = "failed: no card: ";
pub const NO_ANSWER: &str = "failed: no answer: ";
pub const SHORT_OF_SPACE: &str = "little disk space is left: ";
pub const FOLLOWER_BROKEN: &str = "the follower is broken: ";

/// Why a worker cannot go on that sits at a dialog
pub const AT_DIALOG: &str = "the agent is waiting for an approval or an answer";

/// What a goal waits for at a gate that its pipeline calls one
pub const QUICK_DECISION: &str = "a quick decision";

/// What `command_wait` says if the worker waits for its model. No tool has a name with a blank.
pub const MODEL: &str = "the model";

/// What a silent worker waits for, in words. `wait` is its `command_wait`.
pub fn waiting_for(wait: &str) -> String {
    match wait {
        MODEL => format!("waiting for {MODEL}"),
        command => format!("waiting for a command ({command})"),
    }
}

/// The name of the worker of a goal in its terminal
pub fn agent_name(id: &str) -> String {
    format!("pf-{id}")
}

pub fn fmt_secs(secs: i64) -> String {
    match secs {
        ..60 => format!("{secs}s"),
        60..3600 => format!("{}m{:02}s", secs / 60, secs % 60),
        _ => format!("{}h{:02}m", secs / 3600, secs % 3600 / 60),
    }
}

/// A message on one line, short enough for a notification and for `list`
pub fn brief(message: &str) -> String {
    one_line(message).chars().take(300).collect()
}

/// A text on one line. The end of the last line counts as a line break too, and becomes a blank.
pub fn one_line(message: &str) -> String {
    format!("{message}\n").replace('\n', " ")
}

/// Text in which nothing is hidden, on one line. Characters that a terminal does not show, or that change how it shows
/// others, are written like `\u{1b}`.
pub fn visible(text: &str) -> String {
    let mut shown = String::new();
    for c in text.chars() {
        match c {
            '\t' | '\\' | '"' | '\'' => shown.push(c),
            // These count as letters, but are empty.
            '\u{115f}' | '\u{1160}' | '\u{2800}' | '\u{3164}' | '\u{ffa0}' => {
                shown.extend(c.escape_unicode());
            }
            c => shown.extend(c.escape_debug()),
        }
    }
    shown
}

/// A path or a name as a word for the shell
pub fn quoted(text: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+@%:,".contains(c);
    if !text.is_empty() && text.chars().all(plain) {
        return text.into();
    }
    format!("'{}'", text.replace('\'', r"'\''"))
}

pub(crate) fn first_line(message: &str) -> &str {
    message.split('\n').next().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_those_of_pefleet_sh() {
        assert_eq!(brief("one\ntwo"), "one two ");
        assert_eq!(brief(&"é".repeat(400)), "é".repeat(300));
        let times = [59, 60, 3599, 3600, 7260].map(fmt_secs);
        assert_eq!(times, ["59s", "1m00s", "59m59s", "1h00m", "2h01m"]);
    }
}
