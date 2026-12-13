//! Running an extension: a program of the user that checks or watches the work of a goal, or opens a gate. It answers with
//! its exit code, and what it prints is the message.
//!
//! An ordinary failure such as 1 must not mean "fix this", because the output of a crashed script would then
//! reach the worker as an instruction.

use std::ffi::OsString;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use pefleet_kernel::json::{alt, get, text, truthy};
use pefleet_kernel::{Answer, By, Goal};
use serde_json::Value;

use crate::checks::Share;
use crate::drivers::program::{End, Program, Run};
use crate::settings::Settings;
use crate::{facts, files};

/// A run of an extension that has been prepared. It owns all that it needs, so another thread can do it.
pub struct Job {
    /// Or why it cannot run
    work: Result<Work, String>,
}

struct Work {
    program: Program,
    dir: PathBuf,
    out: PathBuf,
    err: PathBuf,
    limit: Duration,
    lock: Option<Share>,
}

/// Look up what the extension needs, and empty its logs. `lock` is for a check, which inherits it.
pub fn prepare(settings: &Settings, goal: &Goal, name: &str, lock: Option<Share>) -> Job {
    Job {
        work: work(settings, goal, name, lock),
    }
}

fn work(settings: &Settings, goal: &Goal, name: &str, lock: Option<Share>) -> Result<Work, String> {
    let path = files::find(settings, "extensions", name).ok_or("there is no such extension")?;
    let state = files::goal_state(settings, goal.id())?;
    let (out, err) = logs(settings, goal.id(), name)
        .map_err(|error| format!("cannot write its output: {error}"))?;
    let here = Value::from(".");
    let dir = alt(goal.get("worktree"), goal.get("workdir"));
    let dir = settings
        .cwd
        .join(text(alt(alt(dir, goal.get("cwd")), &here)));
    Ok(Work {
        program: Program {
            path: path.into(),
            env: environment(settings, goal, state, &dir),
        },
        dir,
        out,
        err,
        limit: settings.extension_limit,
        lock,
    })
}

impl Job {
    /// Run it and wait for its answer. If `stop` is set, it is cut off, and what this returns is no answer.
    pub fn run(&self, stop: &AtomicBool) -> (Answer, String) {
        match &self.work {
            Ok(work) => work.run(stop),
            Err(why) => (Answer::Broken, why.clone()),
        }
    }
}

impl Work {
    fn run(&self, stop: &AtomicBool) -> (Answer, String) {
        let started = |group| {
            if let Some(lock) = &self.lock {
                lock.note_group(group);
            }
        };
        let end = Run {
            dir: Some(&self.dir),
            err: &self.err,
            limit: self.limit,
            stop: Some(stop),
            pass: self.lock.as_ref().map(Share::fd),
            started: Some(&started),
            ..Run::new(&self.program, &[], &self.out)
        }
        .run();

        let broken = |why: String| (Answer::Broken, why);
        let message = message(&read(&self.out));
        match end {
            End::TimedOut => (
                Answer::Later,
                format!("it took longer than {}s", self.limit.as_secs()),
            ),
            End::Exited(0) => (Answer::Fine, message),
            End::Exited(10) if message.is_empty() => {
                broken("it asked for a fix without saying what".into())
            }
            End::Exited(10) => (Answer::Fix, message),
            End::Exited(20) => (Answer::Person, message),
            End::Exited(30) => (Answer::Later, message),
            other => broken(format!(
                "it is broken (exit code {}): {}",
                other.code(),
                last_words(&read(&self.err))
            )),
        }
    }
}

/// The files for its two outputs, both empty
fn logs(settings: &Settings, id: &str, name: &str) -> std::io::Result<(PathBuf, PathBuf)> {
    let dir = settings.home.join("extension-logs");
    fs::create_dir_all(&dir)?;
    let file = |ending| dir.join(format!("{id}.{}.{ending}", name.replace('/', ".")));
    let logs = (file("out"), file("err"));
    File::create(&logs.0)?;
    File::create(&logs.1)?;
    Ok(logs)
}

fn read(path: &Path) -> String {
    String::from_utf8_lossy(&fs::read(path).unwrap_or_default()).into_owned()
}

/// All settings, and what an extension may want to know about the goal
fn environment(
    settings: &Settings,
    goal: &Goal,
    state: PathBuf,
    dir: &Path,
) -> Vec<(OsString, Option<OsString>)> {
    let duty = goal.duty();
    let errand = goal.get("errand");
    let own = |value: &Value| match value {
        value if truthy(value) => text(value).into(),
        _ => OsString::new(),
    };
    let attempts = get(goal.get("attempts"), &text(&duty.name));
    let arrival = get(goal.get("reached"), &text(&duty.name));
    let session = facts::session(&settings.harness(), goal);
    let about = [
        ("ID", goal.id().into()),
        ("STATE", state.into()),
        ("BRANCH", own(goal.get("branch"))),
        ("REPO", own(goal.get("repo"))),
        ("WORKTREE", own(goal.get("worktree"))),
        ("WORKDIR", own(goal.get("workdir"))),
        ("BASE", own(goal.get("base_commit"))),
        ("TARGET", own(goal.get("target"))),
        ("STATUS", own(goal.get("status"))),
        ("TRANSCRIPT", session.unwrap_or_default().into()),
    ]
    .map(|(name, value)| (format!("PEFLEET_GOAL_{name}"), value));
    let started = alt(get(errand, "at"), goal.get("step_started_at"));
    let approved_by = match goal.approved_by() {
        Some(By::Person) => "person",
        Some(By::Verdict(_)) => "verdict",
        Some(By::Conditions) => "conditions",
        None => "",
    };
    let request = [
        ("PEFLEET_STEP", text(&duty.name).into()),
        ("PEFLEET_STEP_STARTED_AT", own(started)),
        ("PEFLEET_STEP_ATTEMPT", own(alt(attempts, &Value::from(1)))),
        ("PEFLEET_STEP_COMMIT", own(get(arrival, "commit"))),
        ("PEFLEET_STEP_APPROVED_BY", approved_by.into()),
        ("PEFLEET_ERRAND_KEY", own(get(errand, "key"))),
        // A shell sets this with `cd`.
        ("PWD", dir.into()),
    ]
    .map(|(name, value)| (name.to_string(), value));
    let settings = settings.values().clone().into_iter();
    let all = settings.chain(about).chain(request);
    let mut all: Vec<_> = all
        .map(|(name, value)| (name.into(), Some(value)))
        .collect();
    // Not a setting: `pefleet.sh` marks its daemon with this.
    all.push(("PEFLEET_SNAPSHOT".into(), None));
    all
}

/// What the output says, short enough for a request
fn message(output: &str) -> String {
    let message: String = plain(output).chars().take(4000).collect();
    message.trim_end().into()
}

/// The last lines of the errors on one line. The end of each, and of the whole, becomes a blank.
fn last_words(errors: &str) -> String {
    let lines: Vec<&str> = errors.split_inclusive('\n').collect();
    let last = lines[lines.len().saturating_sub(3)..].concat();
    let line = format!("{}\n", plain(&last)).replace('\n', " ");
    line.chars().take(200).collect()
}

/// Drop terminal control sequences and other control characters. The text may go to the worker's terminal,
/// where they could act as keys. Line breaks and tabs stay.
fn plain(text: &str) -> String {
    let mut plain = String::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if let Some(after) = after_sequence(rest) {
            rest = after;
            continue;
        }
        rest = &rest[c.len_utf8()..];
        match c {
            '\r' => {
                plain.push('\n');
                rest = rest.strip_prefix('\n').unwrap_or(rest);
            }
            '\t' | '\n' => plain.push(c),
            _ if !c.is_control() => plain.push(c),
            _ => {}
        }
    }
    plain
}

/// What follows a control sequence at the beginning of the text: `ESC [`, parameters, and a last character
fn after_sequence(text: &str) -> Option<&str> {
    let rest = text.strip_prefix("\u{1b}[")?;
    let rest = rest.trim_start_matches(|c: char| c.is_ascii_digit() || c == ';' || c == '?');
    let rest = rest.trim_start_matches(|c| (' '..='/').contains(&c));
    rest.strip_prefix(|c| ('@'..='~').contains(&c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_characters_are_dropped() {
        let text = "\u{1b}[1;31mred\u{1b}[0m\r\nnext\rlast\u{7}\u{9b}\t\u{1b}[é\u{1b}";
        assert_eq!(plain(text), "red\nnext\nlast\t[é");
    }

    #[test]
    fn a_message_is_cut_before_blanks_are_dropped() {
        let long = format!("{}  x", "é".repeat(3998));
        assert_eq!(message(&long), "é".repeat(3998));
    }
}
