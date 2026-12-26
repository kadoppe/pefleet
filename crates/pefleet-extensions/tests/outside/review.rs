//! `review/ran`

use std::fs;

use serde_json::{Value, json};

use crate::scene::Goal;

const RAN: &str = "review/ran";
/// The time of the reviews here, in both forms
const AT: &str = "2026-03-01T12:30:15.250Z";
const SECONDS: i64 = 1_772_368_215;

/// The record in which a worker starts an agent
fn started(id: &str, agent: &str) -> Value {
    let input = json!({"subagent_type": agent, "prompt": "look"});
    let call = json!({"type": "tool_use", "id": id, "name": "Agent", "input": input});
    json!({"type": "assistant", "timestamp": AT, "message": {"role": "assistant", "content": [call]}})
}

/// The record with the answer to that
fn answered(id: &str, is_error: bool) -> Value {
    let answer = json!({"type": "tool_result", "tool_use_id": id, "is_error": is_error, "content": "launched"});
    json!({"type": "user", "timestamp": AT, "message": {"role": "user", "content": [answer]}})
}

fn goal(transcript: &[Value]) -> Goal {
    let mut goal = Goal::new();
    write(&goal, transcript);
    let file = goal.state("session.jsonl").display().to_string();
    goal.set = vec![("PEFLEET_GOAL_TRANSCRIPT", file)];
    goal
}

fn write(goal: &Goal, transcript: &[Value]) {
    let lines: String = transcript.iter().map(|one| format!("{one}\n")).collect();
    fs::write(goal.state("session.jsonl"), lines).unwrap();
}

fn retry(who: &str, tool: &str) -> String {
    format!(
        "Only if delegation is allowed, start {who} with {tool} in a fresh context. Ask for independent findings only. Give the purpose, diff range and applicable limits from the original request and repository on sandbox use, protected resources, approvals and tests. Tell it to stop only a process it started by its recorded PID and never use broad kills. Grant no new permissions. Share no private history, credentials or raw queue records. Where relevant, ask about concurrent edits, interruption and dependencies that are unavailable, time out or never answer. If you cannot get this review safely, ask for a human decision. Address the findings yourself and commit.\n"
    )
}

#[track_caller]
fn none(goal: &Goal) {
    let said = goal.run(RAN).answers(10, "");
    assert_eq!(
        said.out,
        format!(
            "No agent has reviewed your changes in this step. {}",
            retry("a fresh agent", "the Agent tool")
        )
    );
}

#[track_caller]
fn one(goal: &Goal) {
    assert_eq!(goal.run(RAN).answers(0, "").out, "");
}

#[test]
fn review_ran_check() {
    let request =
        json!({"type": "user", "timestamp": AT, "message": {"role": "user", "content": "request"}});
    let review = [request, started("1", "reviewer"), answered("1", false)];
    let mut goal = goal(&review);
    one(&goal);
    for (since, counts) in [(SECONDS - 1, true), (SECONDS, true), (SECONDS + 1, false)] {
        goal.set
            .push(("PEFLEET_STEP_STARTED_AT", since.to_string()));
        match counts {
            true => one(&goal),
            false => none(&goal),
        }
    }
    goal.set.push(("PEFLEET_STEP_STARTED_AT", "soon".into()));
    assert_eq!(goal.run(RAN).code, Some(1));
    // At a gate without a step before it, nobody knows since when.
    goal.set.push(("PEFLEET_STEP_STARTED_AT", String::new()));
    one(&goal);

    goal.set.push(("PEFLEET_REVIEW_AGENT", "reviewer".into()));
    one(&goal);
    goal.set.push(("PEFLEET_REVIEW_AGENT", "other".into()));
    let said = goal.run(RAN).answers(10, "");
    assert_eq!(
        said.out,
        format!(
            "No other agent has reviewed your changes in this step. {}",
            retry("other", "the Agent tool")
        )
    );
    goal.set.push(("PEFLEET_REVIEW_AGENT", String::new()));

    // It could not be started. Another one could.
    let [request, start, _] = review;
    let failed = answered("1", true);
    write(&goal, &[request.clone(), start.clone(), failed.clone()]);
    none(&goal);
    let again = started("2", "reviewer");
    write(&goal, &[request, start, failed, again]);
    one(&goal);

    for nowhere in ["", "/nowhere", goal.worktree().to_str().unwrap()] {
        let mut goal = Goal::new();
        goal.set = vec![("PEFLEET_GOAL_TRANSCRIPT", nowhere.into())];
        let said = goal.run(RAN).answers(20, "");
        let expected = "cannot tell whether a review ran, because there is no transcript\n";
        assert_eq!(said.out, expected);
    }
}

#[test]
fn review_ran_counts_only_agents_that_the_worker_has_started() {
    let goal = goal(&[]);
    none(&goal);
    let of = |content: Value| json!({"type": "assistant", "timestamp": AT, "message": {"role": "assistant", "content": content}});
    write(&goal, &[of(json!("working on it, \"tool_use\""))]);
    none(&goal);
    let call = |name: &str| json!({"type": "tool_use", "id": "1", "name": name, "input": {}});
    write(&goal, &[of(json!(["a", call("Bash")]))]);
    none(&goal);
    write(&goal, &[of(json!(["a", call("Bash"), call("Task")]))]);
    one(&goal);
    let mut text = call("Agent");
    text["type"] = json!("text");
    write(&goal, &[of(json!([text, {"type": "tool_use"}]))]);
    none(&goal);
    let mut of_somebody_else = started("1", "reviewer");
    of_somebody_else["type"] = json!("user");
    write(&goal, &[of_somebody_else]);
    none(&goal);
}

/// A line that nobody can read is no reason to miss the others. The last one can still be on its way.
#[test]
fn review_ran_reads_past_what_is_no_record() {
    let goal = goal(&[]);
    let review = started("1", "reviewer").to_string();
    let text = format!("\"tool_use\"\n[\"tool_use\"]\n{review}\n{}", &review[..80]);
    fs::write(goal.state("session.jsonl"), text).unwrap();
    one(&goal);
    fs::write(goal.state("session.jsonl"), &review[..80]).unwrap();
    none(&goal);
    let bytes = review.replace("look", "lo\u{1}k").into_bytes();
    let bytes: Vec<u8> = bytes
        .into_iter()
        .map(|byte| if byte == 1 { 0xff } else { byte })
        .collect();
    fs::write(goal.state("session.jsonl"), bytes).unwrap();
    one(&goal);
}

/// Text that was cut in the middle of an emoji begins with its second half.
#[test]
fn review_ran_reads_a_record_with_the_second_half_of_an_emoji() {
    reads_a_record_with(r"\ude00 look");
}

/// And one that was cut there ends with its first half.
#[test]
fn review_ran_reads_a_record_with_the_first_half_of_an_emoji() {
    reads_a_record_with(r"look \ud83d");
}

#[track_caller]
fn reads_a_record_with(half: &str) {
    let goal = goal(&[]);
    let with_half = |record: Value| record.to_string().replace("look", half);
    let review = with_half(started("1", "reviewer"));
    assert!(review.contains(half));
    fs::write(goal.state("session.jsonl"), &review).unwrap();
    one(&goal);
    // Nor does it hide that the agent has failed.
    let failed = answered("1", true).to_string().replace("launched", half);
    let text = format!("{review}\n{failed}\n");
    fs::write(goal.state("session.jsonl"), text).unwrap();
    none(&goal);
}

/// A line of a transcript of Codex CLI
fn codex(kind: &str, payload: Value) -> Value {
    json!({"timestamp": AT, "type": kind, "payload": payload})
}

/// The calls with which a worker of Codex starts a subagent, and the result of that
fn spawned(agent: Option<&str>, output: &str) -> [Value; 2] {
    let arguments = match agent {
        Some(agent) => json!({"message": "look", "agent_type": agent}),
        None => json!({"message": "look"}),
    };
    let call = json!({"type": "function_call", "name": "spawn_agent", "call_id": "c1", "arguments": arguments.to_string()});
    let result = json!({"type": "function_call_output", "call_id": "c1", "output": output});
    [codex("response_item", call), codex("response_item", result)]
}

#[test]
fn review_ran_reads_the_transcript_of_codex() {
    let meta = codex("session_meta", json!({"id": "t", "cwd": "/w"}));
    let [call, started] = spawned(None, r#"{"agent_id":"a1","nickname":"Ada"}"#);
    let mut goal = goal(&[meta.clone(), call.clone(), started]);
    one(&goal);
    goal.set
        .push(("PEFLEET_STEP_STARTED_AT", (SECONDS + 1).to_string()));
    let said = goal.run(RAN).answers(10, "");
    assert_eq!(
        said.out,
        format!(
            "No agent has reviewed your changes in this step. {}",
            retry("a fresh agent", "spawn_agent")
        )
    );
    goal.set.pop();
    // It could not be started.
    let [_, failed] = spawned(None, "collab spawn failed: agent limit reached");
    write(&goal, &[meta.clone(), call.clone(), failed]);
    none_of_codex(&goal);
    let [_, failed] = spawned(None, "missing field `task_name` and no agent_id");
    write(&goal, &[meta.clone(), call.clone(), failed]);
    none_of_codex(&goal);
    write(&goal, &[meta.clone(), call]);
    none_of_codex(&goal);
    // The second version of subagents names them by their task.
    let named = spawned(None, r#"{"task_name":"/root/review","nickname":null}"#);
    write(&goal, &[vec![meta.clone()], named.to_vec()].concat());
    one(&goal);
    // Of the kind that the settings want
    let typed = spawned(Some("reviewer"), r#"{"agent_id":"a2"}"#);
    write(&goal, &[vec![meta], typed.to_vec()].concat());
    goal.set.push(("PEFLEET_REVIEW_AGENT", "reviewer".into()));
    one(&goal);
    goal.set.push(("PEFLEET_REVIEW_AGENT", "other".into()));
    let said = goal.run(RAN).answers(10, "").out;
    assert!(said.ends_with(&retry("other", "spawn_agent")), "{said}");
}

#[track_caller]
fn none_of_codex(goal: &Goal) {
    let said = goal.run(RAN).answers(10, "");
    assert!(said.out.contains("with spawn_agent"), "{}", said.out);
}
