//! Asking the person's own checker about the text of a card. The program in `PEFLEET_CARD_CHECK` knows the language and
//! the style. pefleet knows neither.

use std::path::{Path, PathBuf};

use pefleet_kernel::cards::Text;
use serde_json::json;

use crate::drivers::program::End;
use crate::engine::Failure;
use crate::settings::Settings;
use crate::{extension, stop};

/// What the checker says about the text of a card
pub enum Checked {
    Fine,
    /// What the author has to change
    Findings(String),
    /// Why nobody knows. A card has to reach the person all the same.
    Unknown(String),
}

/// The program, or why it cannot run
pub fn program(settings: &Settings) -> Result<PathBuf, String> {
    extension::named(settings, "PEFLEET_CARD_CHECK", &settings.card_check())
}

/// Fails only if pefleet has to end. Without a checker, every text is fine.
pub fn check(settings: &Settings, text: &Text) -> Result<Checked, Failure> {
    if settings.card_check().is_empty() {
        return Ok(Checked::Fine);
    }
    match program(settings) {
        Ok(path) => ask(settings, &path, text),
        Err(why) => Ok(Checked::Unknown(why)),
    }
}

fn ask(settings: &Settings, path: &Path, text: &Text) -> Result<Checked, Failure> {
    // Key by key, because a checker can rely on all of them, and what is no text stays out.
    let question = json!({"card": {
        "title": text.title, "about": text.about, "decide": text.decide, "recommend": text.recommend,
        "purpose":text.purpose,"progress":text.progress,"obstacle":text.obstacle,"waits":text.waits,"reason":text.reason,
        "unsure": text.unsure, "blocks": text.blocks, "more": text.more, "options": text.options,
    }});
    let limit = settings.extension_limit;
    let said = match extension::ask_once(settings, path, "check", &question.to_string(), limit) {
        Ok(said) => said,
        Err(why) => return Ok(Checked::Unknown(why)),
    };
    let name = &said.name;
    Ok(match said.end {
        End::Exited(0) => Checked::Fine,
        End::Exited(10) => match extension::message(&String::from_utf8_lossy(&said.out)) {
            none if none.trim().is_empty() => Checked::Unknown(format!(
                "{name} is broken: it asked for a change without saying what"
            )),
            findings => Checked::Findings(format!("{name} wants its text changed:\n{findings}")),
        },
        End::Exited(30) => Checked::Unknown(format!("{name} cannot tell now: {}", said.err)),
        End::Stopped => return Err(Failure::Exit(stop::exit_code())),
        End::TimedOut => Checked::Unknown(format!(
            "{name} took longer than {}s (PEFLEET_EXTENSION_TIMEOUT_SECS)",
            limit.as_secs()
        )),
        other => Checked::Unknown(format!(
            "{name} is broken (exit code {}): {}",
            other.code(),
            said.err
        )),
    })
}
