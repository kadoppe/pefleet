//! Asking whether an issue says what a worker needs to know. The program in `PEFLEET_ISSUE_CHECK` knows what belongs in
//! an issue here. Whose text counts is another question, which the kernel answers before.

use std::path::PathBuf;
use std::time::Duration;

use pefleet_kernel::event::Answer;
use pefleet_kernel::issues::Issue;
use serde_json::json;

use crate::drivers::program::End;
use crate::engine::Failure;
use crate::settings::{ISSUE_CHECK, Settings};
use crate::{extension, files, stop};

/// A person waits for the answer.
const LIMIT: Duration = Duration::from_secs(20);

/// The program, or why it cannot run
pub fn program(settings: &Settings, name: &str) -> Result<PathBuf, String> {
    extension::named(settings, "PEFLEET_ISSUE_CHECK", name)
}

/// What the check says about this issue: whether something is missing (`Fix`), whether no goal may be made from it
/// (`Person`), or why nobody knows. Fails only if pefleet is told to end.
pub fn look(settings: &Settings, issue: &Issue) -> Result<(Answer, String), Failure> {
    let fine = Ok((Answer::Fine, String::new()));
    let Some(name) = &settings.issue_check else {
        return fine;
    };
    // A daemon from before an update keeps the files of its version, which has no such check. `doctor` says so.
    if name == ISSUE_CHECK && files::find(settings, "extensions", name).is_none() {
        return fine;
    }
    let question = json!({"issue": {"url": issue.url, "title": issue.title, "text": issue.text}});
    let said = program(settings, name).and_then(|path| {
        extension::ask_once(settings, &path, "look", &question.to_string(), LIMIT)
    });
    let said = match said {
        Ok(said) => said,
        Err(why) => return Ok((Answer::Broken, why)),
    };
    let message = extension::message(&String::from_utf8_lossy(&said.out));
    let (name, err) = (&said.name, &said.err);
    Ok(match said.end {
        End::Exited(0) => (Answer::Fine, message),
        End::Exited(10) if message.is_empty() => {
            let why =
                format!("{name} is broken: it has ended with 10 without saying what is missing");
            (Answer::Broken, why)
        }
        End::Exited(10) => (Answer::Fix, message),
        End::Exited(20) if message.is_empty() => (Answer::Person, "it does not say why".into()),
        End::Exited(20) => (Answer::Person, message),
        End::Exited(30) => (Answer::Later, format!("{name} cannot tell now: {err}")),
        End::TimedOut => {
            let why = format!("{name} has not answered within {} seconds", LIMIT.as_secs());
            (Answer::Later, why)
        }
        End::Stopped => return Err(Failure::Exit(stop::exit_code())),
        other => {
            let why = format!("{name} is broken (exit code {}): {err}", other.code());
            (Answer::Broken, why)
        }
    })
}
