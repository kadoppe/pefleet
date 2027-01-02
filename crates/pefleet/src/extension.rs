//! Running an extension: a program of the user that checks or watches the work of a goal, or opens a gate. It answers with
//! its exit code, and what it prints is the message.
//!
//! An ordinary failure such as 1 must not mean "fix this", because the output of a crashed script would then
//! reach the worker as an instruction.

use std::ffi::OsString;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use pefleet_kernel::json::{alt, get, text, truthy};
use pefleet_kernel::times::ParkReason;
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
    /// What a message calls the program
    name: String,
    home: PathBuf,
    dir: PathBuf,
    out: PathBuf,
    err: PathBuf,
    limit: Duration,
    lock: Option<Share>,
}

/// Where an extension keeps its files, and where its two outputs go
#[derive(Clone, Debug)]
pub struct Places {
    pub state: PathBuf,
    pub out: PathBuf,
    pub err: PathBuf,
}

impl Places {
    /// Those of a goal in the queue. This creates nothing.
    pub fn of(settings: &Settings, id: &str, name: &str) -> Result<Places, String> {
        let dir = settings.home.join("extension-logs");
        let file = |ending| dir.join(format!("{id}.{}.{ending}", name.replace('/', ".")));
        Ok(Places {
            state: files::goal_state_path(settings, id)?,
            out: file("out"),
            err: file("err"),
        })
    }

    /// Create them, with both outputs empty.
    fn create(&self) -> Result<(), String> {
        files::create_dir(&self.state)?;
        let empty = |path: &Path| {
            path.parent().map_or(Ok(()), fs::create_dir_all)?;
            File::create(path)
        };
        for path in [&self.out, &self.err] {
            empty(path).map_err(|error| format!("cannot write its output: {error}"))?;
        }
        Ok(())
    }
}

/// Look up what the extension needs, and empty its logs. `lock` is for a check, which inherits it.
pub fn prepare(settings: &Settings, goal: &Goal, name: &str, lock: Option<Share>) -> Job {
    let path = files::find(settings, "extensions", name).ok_or("there is no such extension");
    let work = path.map_err(String::from).and_then(|path| {
        let places = Places::of(settings, goal.id(), name)?;
        work(settings, goal, path, places, lock)
    });
    Job { work }
}

/// The same for a file and for places that the caller has chosen. Nothing else is written.
pub fn prepare_in(settings: &Settings, goal: &Goal, path: PathBuf, places: Places) -> Job {
    Job {
        work: work(settings, goal, path, places, None),
    }
}

fn work(
    settings: &Settings,
    goal: &Goal,
    path: PathBuf,
    places: Places,
    lock: Option<Share>,
) -> Result<Work, String> {
    places.create()?;
    let name = files::called(settings, &path);
    if !files::is_executable(&path) {
        // What starting it would give. `add` and `check` refuse this, but it can happen later.
        let repair = files::make_executable(settings, &path);
        return Err(format!(
            "it is broken (exit code 126) [{name}]: not executable. Repair: {repair}"
        ));
    }
    if let Some(needs) = lacks(settings, &path) {
        return Err(needs);
    }
    let dir = facts::dir(settings, goal);
    Ok(Work {
        name,
        home: settings.home.clone(),
        program: Program {
            path: path.into(),
            env: environment(settings, goal, places.state, &dir),
            patience: None,
        },
        dir,
        out: places.out,
        err: places.err,
        limit: settings.extension_limit,
        lock,
    })
}

/// What an extension says it needs and does not find here. It is not started then, because it could go on without the
/// program and answer that all is fine. `doctor` reads the same line.
pub fn lacks(settings: &Settings, extension: &Path) -> Option<String> {
    let needs = files::needs(extension);
    let missing = needs
        .iter()
        .filter_map(|need| settings.tool(need).missing());
    let missing: Vec<String> = missing.collect();
    (!missing.is_empty()).then(|| format!("it needs {}", missing.join("; ")))
}

/// The extension that a setting names for the whole queue, such as a tracker, or why it cannot run
pub fn named(settings: &Settings, setting: &str, name: &str) -> Result<PathBuf, String> {
    let Some(path) = files::find(settings, "extensions", name) else {
        return Err(format!(
            "{setting} is {name}, but there is no such extension"
        ));
    };
    if !files::is_executable(&path) {
        let (name, repair) = (
            files::called(settings, &path),
            files::make_executable(settings, &path),
        );
        return Err(format!("{name} is not executable. Repair: {repair}"));
    }
    Ok(path)
}

/// How an extension for the whole queue has ended
pub struct Said {
    pub end: End,
    /// Its standard output, whatever its exit code. Empty if it did not end by itself
    pub out: Vec<u8>,
    /// The last lines of its standard error, or that there is nothing
    pub err: String,
    /// What a message calls it
    pub name: String,
}

/// Run an extension for the whole queue once, in the main checkout, with all settings and none about a goal, and with
/// the question on its standard input. Fails if it cannot start.
pub fn ask_once(
    settings: &Settings,
    path: &Path,
    what: &str,
    question: &str,
    limit: Duration,
) -> Result<Said, String> {
    let name = files::called(settings, path);
    if let Some(needs) = lacks(settings, path) {
        return Err(format!("{name} cannot run: {needs}"));
    }
    let scratch = crate::scratch::Scratch::new(what)?;
    let (out, err) = (scratch.path().join("out"), scratch.path().join("err"));
    let program = Program {
        env: environment_without_goal(settings),
        ..Program::new(path.to_path_buf())
    };
    let args = [OsString::from(what)];
    let end = Run {
        dir: Some(&settings.cwd),
        err: &err,
        limit,
        stop: settings.stop,
        input: Some(question.as_bytes()),
        may_leave_input: true,
        ..Run::new(&program, &args, &out)
    }
    .run();
    let said = match last_words(&read(&err)) {
        none if none.is_empty() => "it has written nothing to the standard error".into(),
        words => words,
    };
    let out = match end {
        End::Exited(_) => fs::read(&out).map_err(|error| error.to_string())?,
        _ => Vec::new(),
    };
    Ok(Said {
        end,
        out,
        err: said,
        name,
    })
}

/// What has become of a run
pub struct Outcome {
    pub answer: Answer,
    pub message: String,
    pub end: End,
    pub took: Duration,
}

pub type CheckAnswer = (Answer, String, Option<ParkReason>);

impl Job {
    /// Diagnostics are private to one invocation. Losing them cannot change an answer.
    pub fn run_check(mut self, run: &str, stop: &AtomicBool) -> CheckAnswer {
        // Include the run so a late child cannot report into the next check's directory.
        let scratch = crate::scratch::Scratch::new(&format!("check-{run}")).ok();
        if let Ok(work) = &mut self.work {
            work.program.env.push((
                "PEFLEET_CHECK_OBSERVATION_DIR".into(),
                scratch.as_ref().map(|dir| dir.path().into()),
            ));
        }
        let (answer, message) = self.run(stop);
        let observation = scratch
            .filter(|_| answer == Answer::Person)
            .and_then(|dir| {
                let mut found = None;
                for &code in ParkReason::CHECK_OBSERVATIONS {
                    match dir.path().join(code.code()).symlink_metadata() {
                        Ok(meta) if meta.is_dir() && found.is_none() => found = Some(code),
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
                        _ => return None,
                    }
                }
                found
            });
        (answer, message, observation)
    }

    /// With another limit, and with these variables too. Zero means no limit.
    pub fn with(mut self, limit: Duration, more: Vec<(OsString, OsString)>) -> Job {
        if let Ok(work) = &mut self.work {
            work.limit = limit;
            let more = more.into_iter().map(|(name, value)| (name, Some(value)));
            work.program.env.extend(more);
        }
        self
    }

    /// Run it, for whoever reads its outputs themselves. Fails if it could not be prepared.
    pub fn end(&self, stop: &AtomicBool) -> Result<End, String> {
        self.outcome(stop).map(|outcome| outcome.end)
    }

    /// The same, and it has the terminal until it ends.
    pub fn end_on_terminal(&self) -> Result<End, String> {
        let work = self.work.as_ref().map_err(String::clone)?;
        let (dir, out, err) = (&work.dir, &work.out, &work.err);
        Ok(work.program.on_terminal_into(dir, out, err))
    }

    /// Run it and wait for its answer. If `stop` is set, it is cut off, and what this returns is no answer.
    pub fn run(&self, stop: &AtomicBool) -> (Answer, String) {
        match self.outcome(stop) {
            Ok(outcome) => (outcome.answer, outcome.message),
            Err(why) => (Answer::Broken, why),
        }
    }

    /// The same, with how it ended. Fails if it could not be prepared.
    pub fn outcome(&self, stop: &AtomicBool) -> Result<Outcome, String> {
        self.work
            .as_ref()
            .map(|work| work.run(stop))
            .map_err(String::clone)
    }
}

impl Work {
    fn run(&self, stop: &AtomicBool) -> Outcome {
        let started = |group| {
            if let Some(lock) = &self.lock {
                lock.note_group(group);
            }
        };
        let since = Instant::now();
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
        let took = since.elapsed();
        let (answer, message) = self.answer(end);
        Outcome {
            answer,
            message,
            end,
            took,
        }
    }

    fn answer(&self, end: End) -> (Answer, String) {
        let broken = |why: String| (Answer::Broken, why);
        let message = message(&read(&self.out));
        match end {
            End::TimedOut => (
                Answer::Later,
                format!(
                    "it took longer than {}s (PEFLEET_EXTENSION_TIMEOUT_SECS)",
                    self.limit.as_secs()
                ),
            ),
            End::Exited(0) => (Answer::Fine, message),
            End::Exited(10) if message.is_empty() => {
                broken("it asked for a fix without saying what".into())
            }
            End::Exited(10) => (Answer::Fix, message),
            End::Exited(20) => (Answer::Person, message),
            End::Exited(30) => (Answer::Later, message),
            other => broken(self.why_broken(other)),
        }
    }

    /// For its author: the exit code, the file, and the end of what it wrote. The kernel cuts this, so the paths are
    /// short and come first.
    fn why_broken(&self, end: End) -> String {
        let [errors, output] = [&self.err, &self.out].map(|path| last_words(&read(path)));
        // A trial writes to files that do not last, and they are not below this directory.
        let log = |path: &Path, more| match path.strip_prefix(&self.home) {
            Ok(path) => format!(", output in {}{more}", path.display()),
            Err(_) => String::new(),
        };
        let (log, why) = match (errors.is_empty(), output.is_empty()) {
            _ if end == End::NoDirectory => {
                let dir = self.dir.display();
                let why = format!("there is no directory {dir} to run it in");
                (String::new(), why)
            }
            (true, true) => (String::new(), "it has written nothing".into()),
            (true, false) => (log(&self.out, ""), output),
            (false, true) => (log(&self.err, ""), errors),
            // The errors can be a mere warning, and the output what matters.
            (false, false) => (log(&self.err, " and .out"), errors),
        };
        format!(
            "it is broken (exit code {}) [{}{}]: {why}",
            end.code(),
            self.name,
            log
        )
    }
}

pub fn read(path: &Path) -> String {
    String::from_utf8_lossy(&fs::read(path).unwrap_or_default()).into_owned()
}

/// What an extension has written to one of its outputs, for a person to read
pub fn written(path: &Path) -> String {
    plain(&read(path)).trim_end().into()
}

/// All settings, and what an extension may want to know about the goal
pub(crate) fn environment(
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
    let rejected = goal.rejected_bases();
    let rejected: Vec<String> = rejected
        .map(|(id, commit)| format!("{id} {commit}"))
        .collect();
    let session = facts::session(&*settings.harness_for(goal), goal);
    let about = [
        ("ID", goal.id().into()),
        ("STATE", state.into()),
        ("BRANCH", own(goal.get("branch"))),
        ("PULL_REQUEST", own(goal.get("pull_request"))),
        ("REPO", own(goal.get("repo"))),
        ("WORKTREE", own(goal.get("worktree"))),
        ("WORKDIR", own(goal.get("workdir"))),
        ("BASE", own(goal.get("base_commit"))),
        ("TARGET", own(goal.get("target"))),
        ("REJECTED_BASES", rejected.join("\n").into()),
        ("STATUS", own(goal.get("status"))),
        ("TRANSCRIPT", session.unwrap_or_default().into()),
    ]
    .map(|(name, value)| (format!("PEFLEET_GOAL_{name}"), value));
    let started = alt(get(errand, "at"), goal.get("step_started_at"));
    let approved_by = match goal.approved_by() {
        Some(By::Person) => "person",
        Some(By::Verdict(_)) => "verdict",
        Some(By::Conditions) => "conditions",
        Some(By::Follower) => "follower",
        None => "",
    };
    let request = [
        ("PEFLEET_STEP", text(&duty.name).into()),
        (
            "PEFLEET_STEP_REPAIR",
            if goal.checking_repair() { "1" } else { "" }.into(),
        ),
        ("PEFLEET_STEP_STARTED_AT", own(started)),
        ("PEFLEET_STEP_ATTEMPT", own(alt(attempts, &Value::from(1)))),
        ("PEFLEET_STEP_COMMIT", own(get(arrival, "commit"))),
        ("PEFLEET_STEP_APPROVED_BY", approved_by.into()),
        ("PEFLEET_ERRAND_KEY", own(get(errand, "key"))),
        // A shell sets this with `cd`.
        ("PWD", dir.into()),
    ]
    .map(|(name, value)| (name.to_string(), value));
    let values = settings.values().clone().into_iter();
    let all = values.chain(about).chain(request);
    let mut all: Vec<_> = all
        .map(|(name, value)| (name.into(), Some(value)))
        .collect();
    all.extend(not_set(settings));
    all
}

/// What is no setting, and so comes after them
fn not_set(settings: &Settings) -> [(OsString, Option<OsString>); 3] {
    [
        // This pefleet, for an extension that calls it. `PATH` may have another one.
        (
            "PEFLEET_PROGRAM".into(),
            Some(settings.executable.clone().into()),
        ),
        // `pefleet.sh` marks its daemon with this.
        ("PEFLEET_SNAPSHOT".into(), None),
        // Never reuse a calling check's observation directory.
        ("PEFLEET_CHECK_OBSERVATION_DIR".into(), None),
    ]
}

/// All settings, for a program that is about no goal. A worker or another extension can have called pefleet, and what
/// its environment says about a goal is none of the settings.
pub fn environment_without_goal(settings: &Settings) -> Vec<(OsString, Option<OsString>)> {
    let about = [
        "PEFLEET_GOAL_",
        "PEFLEET_STEP_",
        "PEFLEET_ERRAND_",
        // What a review tool has to show
        "PEFLEET_SHOW_",
    ];
    let about_goal =
        |name: &str| name == "PEFLEET_STEP" || about.iter().any(|part| name.starts_with(part));
    let all = settings.values().iter();
    let all = all.map(|(name, value)| {
        let value = (!about_goal(name)).then(|| value.clone());
        (name.into(), value)
    });
    all.chain(not_set(settings)).collect()
}

/// What the output says, short enough for a request
pub fn message(output: &str) -> String {
    let message: String = plain(output).chars().take(4000).collect();
    message.trim_end().into()
}

/// The last lines of an output, on one line
pub fn last_words(output: &str) -> String {
    let output = plain(output);
    let lines: Vec<&str> = output.trim().lines().collect();
    let last = lines[lines.len().saturating_sub(3)..].join(" ");
    last.chars().take(200).collect()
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
