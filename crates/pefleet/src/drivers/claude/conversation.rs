//! Sessions in which a person talks to Claude Code: which ones run, and how to start one.

use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::process;
use std::time::Duration;

use serde_json::Value;

use crate::drivers::program::{End, Program, Run};
use crate::drivers::{Running, json, raw};

/// A session in which a person talks to the agent.
pub(super) struct Arguments<'a> {
    pub name: &'a str,
    /// What the agent has to know from the beginning
    pub briefing: &'a str,
    /// The id of a session to go on with, unless the words choose one
    pub resume: Option<&'a str>,
    /// Arguments from the person
    pub words: &'a [&'a str],
}

/// It lists every session with a live process, of all directories.
pub fn running(program: &Program, limit: Duration, scratch: &Path) -> Result<Vec<Running>, String> {
    let out = scratch.join(format!("claude.{}.out", process::id()));
    // What another process with the same number has left behind
    let _ = fs::remove_file(&out);
    let end = Run {
        limit,
        err: Path::new("/dev/null"),
        ..Run::new(program, &["agents", "--json"].map(OsString::from), &out)
    }
    .run();
    let answer = fs::read(&out).unwrap_or_default();
    let _ = fs::remove_file(&out);
    match json(&String::from_utf8_lossy(&answer), "") {
        Value::Array(sessions) if end == End::Exited(0) => {
            Ok(sessions.iter().map(session).collect())
        }
        _ => Err("Claude Code does not say which sessions are running".into()),
    }
}

fn session(entry: &Value) -> Running {
    let text = |key: &str| entry[key].as_str().unwrap_or_default().to_string();
    // Only a session in the background has an `id`, which is not the one of the conversation.
    let how = match text("id") {
        id if id.is_empty() => format!("process {}", raw(&entry["pid"])),
        id => format!("in the background, open it with: claude attach {id}"),
    };
    Running {
        id: text("sessionId"),
        name: text("name"),
        dir: text("cwd").into(),
        how,
    }
}

/// The briefing goes into the system prompt: a first message would cost a turn at every start, and would be gone
/// after `/clear`.
pub(super) fn arguments(conversation: &Arguments) -> Vec<String> {
    let mut args = vec!["--name", conversation.name];
    args.extend(["--append-system-prompt", conversation.briefing]);
    let chosen = conversation.words.iter().any(|word| chooses(word));
    if let Some(id) = conversation.resume.filter(|_| !chosen) {
        args.extend(["--resume", id]);
    }
    args.extend(conversation.words);
    args.into_iter().map(String::from).collect()
}

/// Does this argument say which conversation to go on with, or to begin one?
fn chooses(word: &str) -> bool {
    let long = word.split_once('=').map_or(word, |(option, _)| option);
    let options = ["--continue", "--resume", "--from-pr", "--session-id"];
    // The short ones can have more letters or a value behind them.
    options.contains(&long) || word.starts_with("-c") || word.starts_with("-r")
}
