//! Terminal review of a Git range using tuicr 0.31.0. Only an explicit
//! confirmation can turn its saved drafts into a request for the worker.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::answer::{Answer, End};
use crate::run;
use crate::world::World;

pub fn run(world: &World) -> Result<Answer, End> {
    let stopped = run::listen();
    if !world.show("FILES")?.is_empty() {
        return Err(End::Broken(
            "tuicr needs two commits, not a file review".into(),
        ));
    }
    let commit = |name| {
        let id = world.show(name)?;
        id.into_string()
            .ok()
            .filter(|s| matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(|| End::Broken("tuicr needs two full commit IDs".into()))
    };
    let (from, to) = (commit("FROM")?, commit("TO")?);
    if from.len() != to.len()
        || !Path::new(".git").exists()
        || Path::new(".jj").try_exists().unwrap_or(true)
    {
        return Err(End::Broken(
            "tuicr needs a Git worktree and matching commit IDs".into(),
        ));
    }
    let range = format!("{from}..{to}");
    let terminal = |_: io::Error| End::Broken("tuicr needs an interactive terminal".into());
    let mut tty = OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")
        .map_err(terminal)?;
    writeln!(tty,"Use :wq to export in tuicr. This can include earlier drafts. Cancelling here leaves saved drafts in place.").map_err(terminal)?;
    let saved = settings(&tty).map_err(terminal)?;
    let result = run::foreground(
        "tuicr",
        &["--no-update-check", "--stdout", "-r", &range],
        stopped,
    );
    // A killed TUI may have left the terminal in raw mode.
    // SAFETY: the descriptor and settings are from this same open terminal.
    if unsafe { libc::tcsetattr(tty.as_raw_fd(), libc::TCSAFLUSH, &saved) } != 0 {
        return Err(End::Broken(
            "cannot restore the terminal after tuicr".into(),
        ));
    }
    let cancelled = || End::Broken("tuicr review cancelled".into());
    if stopped.load(Ordering::Relaxed) {
        return Err(cancelled());
    }
    let output = result.map_err(|e| End::Broken(format!("cannot run tuicr: {e}")))?;
    if !output.status.success() {
        return Err(End::Broken(format!("tuicr failed ({})", output.status)));
    }
    let invalid = || {
        End::Broken(
            "incomplete tuicr review: export with :wq using the default local Markdown format"
                .into(),
        )
    };
    let count = std::str::from_utf8(&output.stderr)
        .ok()
        .and_then(summary)
        .ok_or_else(invalid)?;
    let text = String::from_utf8(output.stdout).map_err(|_| invalid())?;
    if !valid_export(&text, count) {
        return Err(invalid());
    }

    writeln!(tty, "Review of {range}").map_err(terminal)?;
    let (word, answer) = if count == 0 {
        writeln!(tty, "No comments.").map_err(terminal)?;
        ("finish", Answer::Fine)
    } else {
        let text = text.strip_suffix('\n').unwrap_or(&text);
        writeln!(tty, "The worker will receive:\n{text}").map_err(terminal)?;
        ("send", Answer::Fix(text.to_owned()))
    };
    if !confirm(&mut tty, word, stopped).map_err(terminal)? || stopped.load(Ordering::Relaxed) {
        return Err(cancelled());
    }
    Ok(answer)
}

fn settings(tty: &File) -> io::Result<libc::termios> {
    let mut saved = std::mem::MaybeUninit::uninit();
    // SAFETY: tcgetattr initializes the entire structure on success.
    unsafe {
        if libc::tcgetattr(tty.as_raw_fd(), saved.as_mut_ptr()) != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(saved.assume_init())
    }
}

fn confirm(tty: &mut File, word: &str, stopped: &AtomicBool) -> io::Result<bool> {
    let fd = tty.as_raw_fd();
    // SAFETY: discard only pending input on the open terminal.
    if unsafe { libc::tcflush(fd, libc::TCIFLUSH) } != 0 {
        return Err(io::Error::last_os_error());
    }
    writeln!(tty, "Type {word} to confirm, or press Enter to cancel.").and_then(|_| tty.flush())?;
    let mut poll = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    while !stopped.load(Ordering::Relaxed) {
        // SAFETY: exactly one pollfd is available for the call.
        match unsafe { libc::poll(&mut poll, 1, 100) } {
            0 => continue,
            -1 => return Err(io::Error::last_os_error()),
            _ if poll.revents != libc::POLLIN => return Ok(false),
            _ => {
                let mut line = [0; 64];
                let n = tty.read(&mut line)?;
                return Ok(line[..n] == *format!("{word}\n").as_bytes());
            }
        }
    }
    Ok(false)
}

/// The summary counts saved drafts too. A successful quit alone says nothing
/// about whether those comments were exported.
fn summary(stderr: &str) -> Option<usize> {
    let line = stderr.lines().last()?;
    if stderr
        .lines()
        .filter(|l| l.starts_with("tuicr-summary:"))
        .count()
        != 1
    {
        return None;
    }
    let (files, comments) = line
        .strip_prefix("tuicr-summary: reviewed ")?
        .split_once(" files, ")?;
    let (reviewed, total) = files.split_once('/')?;
    let total = total.parse::<usize>().ok()?;
    if total == 0 || reviewed.parse::<usize>().ok()? > total {
        return None;
    }
    let (n, words) = comments.split_once(' ')?;
    let n = n.parse().ok()?;
    let expected = if n == 1 {
        "comment added"
    } else {
        "comments added"
    };
    (words == expected).then_some(n)
}

fn location(text: &str) -> bool {
    if text == "Review Comment (scope: selected commit range)" {
        return true;
    }
    let Some((path, lines)) = text.rsplit_once(':') else {
        return !text.trim().is_empty();
    };
    let (first, last) = lines.split_once('-').unwrap_or((lines, lines));
    let number = |s: &str| s.strip_prefix('~').unwrap_or(s).parse::<u32>().ok();
    !path.trim().is_empty()
        && first.starts_with('~') == last.starts_with('~')
        && matches!((number(first), number(last)), (Some(a),Some(b)) if a>0 && a<=b)
}

/// tuicr indents subsequent lines of each comment under the numbered item.
fn entry(line: &str, n: usize) -> Option<bool> {
    let mut item = line.strip_prefix(&format!("{n}. "))?;
    if let Some(typed) = item.strip_prefix("**[") {
        item = typed.split_once("]** ")?.1;
    }
    let (place, mut rest) = item.strip_prefix('`')?.split_once('`')?;
    if !location(place) {
        return None;
    }
    if let Some(commit) = rest.strip_prefix(" (commit ") {
        let (id, tail) = commit.split_once(')')?;
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        rest = tail;
    }
    Some(!rest.strip_prefix(" - ")?.trim().is_empty())
}

fn valid_export(text: &str, count: usize) -> bool {
    if count == 0 {
        return text.is_empty();
    }
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return false;
    }
    let mut lines = text.lines();
    if !lines.any(|l| l == "## Local tuicr Comments") {
        return false;
    }
    let mut seen = 0;
    let mut has_body = true;
    for line in lines.filter(|l| !l.trim().is_empty()) {
        if seen > 0 && line.starts_with("   ") {
            has_body = true;
            continue;
        }
        if !has_body {
            return false;
        }
        seen += 1;
        let Some(body) = entry(line, seen) else {
            return false;
        };
        has_body = body;
    }
    seen == count && has_body
}
