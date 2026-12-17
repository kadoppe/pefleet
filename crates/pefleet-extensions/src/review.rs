//! Check: the worker has started another agent during this step, to review its work.
//!
//! The transcript of the worker shows that. Its records are read as they come and not into types, because only a few of their
//! fields matter, and the form of the others can change at any time.

use std::fs;

use serde_json::Value;

use crate::answer::{Answer, End};
use crate::json;
use crate::time;
use crate::world::{Setting, World};

const AGENT: &str = "PEFLEET_REVIEW_AGENT";
pub const SETTINGS: &[Setting] = &[(AGENT, "")];

/// A review from before the step, for example before a rejection, does not count.
pub fn ran(world: &World) -> Result<Answer, End> {
    let transcript = world.transcript().filter(|path| path.is_file());
    let Some(transcript) = transcript else {
        let why = "cannot tell whether a review ran, because there is no transcript";
        return Err(End::Person(why.into()));
    };
    let agent = world.setting(AGENT);
    let agent = agent.to_string_lossy();
    let since = world.step_started()?;
    let text = fs::read(&transcript).map_err(|error| {
        let path = transcript.display();
        End::Broken(format!("cannot read {path}: {error}"))
    })?;
    if has_review(&text, &agent, since) {
        return Ok(Answer::Fine);
    }
    let (kind, start) = match &*agent {
        "" => (String::new(), "a fresh agent"),
        agent => (format!("{agent} "), agent),
    };
    Ok(Answer::Fix(format!(
        "No {kind}agent has reviewed your changes in this step. Start {start} with the Agent tool to review them, address its findings, and commit."
    )))
}

/// Has the worker started an agent since then, without an error? An empty type stands for any agent.
fn has_review(transcript: &[u8], agent: &str, since: i64) -> bool {
    let lines = transcript.split(|byte| *byte == b'\n');
    let records: Vec<Value> = lines.filter_map(record).collect();
    let failed: Vec<&Value> = records
        .iter()
        .flat_map(|record| parts(record, "tool_result"))
        .filter(|part| part["is_error"] == true)
        .map(|part| &part["tool_use_id"])
        .collect();

    let in_time = |record: &&Value| {
        let at = record["timestamp"].as_str().and_then(time::seconds);
        record["type"] == "assistant" && at.unwrap_or(0) >= since
    };
    let mut calls = records
        .iter()
        .filter(in_time)
        .flat_map(|record| parts(record, "tool_use"));
    calls.any(|call| {
        (call["name"] == "Agent" || call["name"] == "Task")
            && (agent.is_empty() || call["input"]["subagent_type"] == *agent)
            && !failed.contains(&&call["id"])
    })
}

/// What a line says, if it can be about an agent. Most lines cannot, and reading them all would take long.
fn record(line: &[u8]) -> Option<Value> {
    let text = String::from_utf8_lossy(line);
    let matters = text.contains(r#""tool_use""#) || text.contains(r#""is_error":true"#);
    matters.then(|| json::read(line)).flatten()
}

/// The parts of one kind in the message of a record
fn parts<'a>(record: &'a Value, kind: &'a str) -> impl Iterator<Item = &'a Value> {
    let content = record["message"]["content"].as_array();
    let parts = content.into_iter().flatten();
    parts.filter(move |part| part["type"] == *kind)
}
