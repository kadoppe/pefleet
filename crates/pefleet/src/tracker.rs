//! Asking the tracker about issues. The program in `PEFLEET_TRACKER` knows one tracker and reports facts. What they mean
//! is up to the kernel.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use pefleet_kernel::issues::{Issue, Looked};
use serde_json::{Value, json};

use crate::drivers::program::{End, Program, Run};
use crate::engine::Failure;
use crate::scratch::Scratch;
use crate::settings::Settings;
use crate::{extension, files, stop};

/// A person waits for the answer.
const LIMIT: Duration = Duration::from_secs(20);

/// The issue at an address that a person has given
pub fn find(settings: &Settings, url: &str) -> Result<Issue, Failure> {
    let answer = ask(settings, "find", &json!({"url": url}))?;
    let issue = serde_json::from_value(answer);
    let issue: Issue = issue.map_err(|why| broken(settings, "find", &why))?;
    sound(settings, &issue)?;
    Ok(issue)
}

/// These issues as they are now, and all open ones that count as accepted
pub fn look(settings: &Settings, items: &[&str]) -> Result<Looked, Failure> {
    let answer = ask(settings, "look", &json!({"items": items, "accepted": true}))?;
    let looked = serde_json::from_value(answer);
    let looked: Looked = looked.map_err(|why| broken(settings, "look", &why))?;
    for issue in &looked.issues {
        sound(settings, issue)?;
    }
    Ok(looked)
}

/// The program, or why it cannot run
pub fn program(settings: &Settings) -> Result<PathBuf, String> {
    let name = &settings.tracker;
    let Some(path) = files::find(settings, "extensions", name) else {
        return Err(format!(
            "PEFLEET_TRACKER is {name}, but there is no such extension"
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

/// An answer that is not complete counts as none.
fn broken(settings: &Settings, what: &str, why: &serde_json::Error) -> Failure {
    let name = &settings.tracker;
    let why = format!("{name} is broken: its answer to {what} is not what it has to be: {why}");
    Failure::Told(why)
}

/// Run the program once.
fn ask(settings: &Settings, what: &str, question: &Value) -> Result<Value, Failure> {
    let path = program(settings)?;
    let name = files::called(settings, &path);
    if let Some(needs) = extension::lacks(settings, &path) {
        return told(format!("{name} cannot run: {needs}"));
    }
    let scratch = Scratch::new("tracker")?;
    let (out, err) = (scratch.path().join("out"), scratch.path().join("err"));
    let program = Program {
        env: extension::environment_without_goal(settings),
        ..Program::new(path)
    };
    let (args, input) = ([OsString::from(what)], question.to_string());
    let end = Run {
        dir: Some(&settings.cwd),
        err: &err,
        limit: LIMIT,
        stop: settings.stop,
        input: Some(input.as_bytes()),
        may_leave_input: true,
        ..Run::new(&program, &args, &out)
    }
    .run();
    let said = || match extension::last_words(&extension::read(&err)) {
        none if none.is_empty() => "it has written nothing to the standard error".into(),
        words => words,
    };
    match end {
        End::Exited(0) => {
            let answer = std::fs::read(&out).map_err(|error| error.to_string())?;
            serde_json::from_slice(&answer).map_err(|why| broken(settings, what, &why))
        }
        End::Exited(30) => told(format!(
            "the tracker cannot be asked now. Try again later: {}",
            said()
        )),
        End::TimedOut => told(format!(
            "the tracker has not answered within {} seconds. Try again later",
            LIMIT.as_secs()
        )),
        End::Stopped => Err(Failure::Exit(stop::exit_code())),
        other => told(format!(
            "{name} has no answer (exit code {}): {}",
            other.code(),
            said()
        )),
    }
}

/// The name goes into the queue, and the address to a worker and to people who copy it. So neither may be empty, and the
/// address may have nothing in it that an address does not have.
fn sound(settings: &Settings, issue: &Issue) -> Result<(), Failure> {
    let url = &issue.url;
    let is_address = ["https://", "http://"].iter().any(|s| url.starts_with(s))
        && url.chars().all(|c| c.is_ascii_graphic());
    if issue.item.is_empty() || !is_address {
        let name = &settings.tracker;
        return told(format!(
            "{name} is broken: an issue has no item, or its url is no address: {url:?}"
        ));
    }
    Ok(())
}

fn told<T>(why: String) -> Result<T, Failure> {
    Err(Failure::Told(why))
}
