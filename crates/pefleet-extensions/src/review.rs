//! Check: the worker has started another agent during this step, to review its work.
//!
//! The transcript of the worker shows that. Its records are read as they come and not into types, because only a few of their
//! fields matter, and the form of the others can change at any time. The transcript of Codex CLI, its rollout, begins
//! with a line of the type `session_meta`, and one of the other agent never does.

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
    let rollout = is_rollout(&text);
    let reviewed = match rollout {
        true => has_rollout_review(&text, &agent, since),
        false => has_review(&text, &agent, since),
    };
    if reviewed {
        return Ok(Answer::Fine);
    }
    let (kind, start) = match &*agent {
        "" => (String::new(), "a fresh agent"),
        agent => (format!("{agent} "), agent),
    };
    let tool = match rollout {
        true => "spawn_agent",
        false => "the Agent tool",
    };
    Ok(Answer::Fix(format!(
        "No {kind}agent has reviewed your changes in this step. Only if delegation is allowed, start {start} with {tool} in a fresh context. Ask for independent findings only. Give the purpose, diff range and applicable limits from the original request and repository on sandbox use, protected resources, approvals and tests. Tell it to stop only a process it started by its recorded PID and never use broad kills. Grant no new permissions. Share no private history, credentials or raw queue records. Where relevant, ask about concurrent edits, interruption and dependencies that are unavailable, time out or never answer. If you cannot get this review safely, ask for a human decision. Address the findings yourself and commit."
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

fn is_rollout(transcript: &[u8]) -> bool {
    let first = transcript
        .split(|byte| *byte == b'\n')
        .next()
        .unwrap_or_default();
    json::read(first).is_some_and(|line| line["type"] == "session_meta")
}

/// The same in a rollout: a call of `spawn_agent` whose result names the agent that it has started, by its `agent_id`, or
/// by its `task_name` in the second version of subagents. A rollout does not say whether a call failed, and a failure is
/// a text and no object.
fn has_rollout_review(transcript: &[u8], agent: &str, since: i64) -> bool {
    let lines = transcript.split(|byte| *byte == b'\n');
    let matters = |line: &&[u8]| {
        let text = String::from_utf8_lossy(line);
        text.contains("function_call")
    };
    let items: Vec<(i64, Value)> = lines
        .filter(matters)
        .filter_map(json::read)
        .filter(|line| line["type"] == "response_item")
        .map(|line| {
            let at = line["timestamp"].as_str().and_then(time::seconds);
            (at.unwrap_or(0), line["payload"].clone())
        })
        .collect();
    let started: Vec<&Value> = items
        .iter()
        .filter(|(_, item)| item["type"] == "function_call_output")
        .filter(|(_, item)| names_agent(&item["output"]))
        .map(|(_, item)| &item["call_id"])
        .collect();
    let mut calls = items.iter().filter(|(at, item)| {
        *at >= since && item["type"] == "function_call" && item["name"] == "spawn_agent"
    });
    calls.any(|(_, call)| {
        let arguments = call["arguments"].as_str().unwrap_or_default();
        let arguments: Value = serde_json::from_str(arguments).unwrap_or_default();
        (agent.is_empty() || arguments["agent_type"] == *agent)
            && started.contains(&&call["call_id"])
    })
}

fn names_agent(output: &Value) -> bool {
    let parsed = output
        .as_str()
        .and_then(|text| serde_json::from_str(text).ok());
    let output = parsed.as_ref().unwrap_or(output);
    output["agent_id"].is_string() || output["task_name"].is_string()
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
