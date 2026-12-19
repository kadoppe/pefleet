//! What pefleet reads in the records of Codex CLI. The records are written here as Codex 0.177.3 writes them.

use crate::common;

use std::path::{Path, PathBuf};

use common::{Temp, write};
use pefleet::drivers::codex::Codex;
use pefleet::drivers::{Act, Arrival, Call, Found, Harness, Mark, Permit, Request, Said, Tokens};
use serde_json::{Value, json};

fn codex(sessions: &Path) -> Codex {
    Codex {
        kind: "codex".into(),
        args: "--approve-for-me".into(),
        sessions: Some(sessions.into()),
        tail: 50,
    }
}

fn line(time: &str, kind: &str, payload: Value) -> String {
    json!({"timestamp": format!("2026-12-18T{time}.000Z"), "type": kind, "payload": payload})
        .to_string()
        + "\n"
}

fn meta(time: &str, id: &str, cwd: &Path, parent: Option<&str>) -> String {
    let mut payload = json!({"id": id, "session_id": id, "timestamp": time, "cwd": cwd, "originator": "codex_cli_rs"});
    if let Some(parent) = parent {
        payload["parent_thread_id"] = json!(parent);
    }
    line(time, "session_meta", payload)
}

fn user(time: &str, text: &str) -> String {
    let content = json!([{"type": "input_text", "text": text}]);
    line(
        time,
        "response_item",
        json!({"type": "message", "role": "user", "content": content}),
    )
}

fn answer(time: &str, text: &str) -> String {
    let content = json!([{"type": "output_text", "text": text}]);
    line(
        time,
        "response_item",
        json!({"type": "message", "role": "assistant", "content": content}),
    )
}

fn call(time: &str, id: &str, command: &str) -> String {
    let arguments = json!({"cmd": command}).to_string();
    let payload = json!({"type": "function_call", "name": "exec_command", "arguments": arguments, "call_id": id});
    line(time, "response_item", payload)
}

fn output(time: &str, id: &str) -> String {
    let payload = json!({"type": "function_call_output", "call_id": id, "output": "done"});
    line(time, "response_item", payload)
}

fn tokens(time: &str, model: &str, input: u64, cached: u64, output: u64) -> String {
    let usage = json!({"input_tokens": input, "cached_input_tokens": cached, "output_tokens": output,
        "reasoning_output_tokens": 0, "total_tokens": input + output});
    let payload = json!({"thread_id": "t", "turn_id": "u", "session_id": "t", "root_turn_id": "u",
        "response_id": "r", "model": model, "usage": usage, "turn_token_usage": usage, "thread_token_usage": usage});
    line(time, "token_usage_record", payload)
}

/// Where Codex writes the record of a session that began on this day
fn rollout(sessions: &Path, day: &str, name: &str, lines: &[String]) -> PathBuf {
    let file = sessions.join(day).join(format!("rollout-{name}.jsonl"));
    write(&file, &lines.concat());
    file
}

#[test]
fn the_session_is_the_newest_in_the_directory_with_the_token() {
    let temp = Temp::new();
    let (sessions, dir) = (temp.join("sessions"), temp.join("work"));
    std::fs::create_dir_all(&dir).unwrap();
    let agent = codex(&sessions);
    let asked = user("10:00:01", "Do it. `goal` and `abc1`");
    let wanted = rollout(
        &sessions,
        "2026/12/17",
        "2026-12-17T10-00-00-one",
        &[meta("10:00:00", "one", &dir, None), asked.clone()],
    );
    // Elsewhere, and without the token
    rollout(
        &sessions,
        "2026/12/18",
        "2026-12-18T10-00-00-two",
        &[
            meta("10:00:00", "two", &temp.join("other"), None),
            asked.clone(),
        ],
    );
    let without = user("10:00:01", "Something else");
    rollout(
        &sessions,
        "2026/12/18",
        "2026-12-18T11-00-00-three",
        &[meta("11:00:00", "three", &dir, None), without],
    );
    // A subagent that was forked later has a copy of the messages of its parent.
    rollout(
        &sessions,
        "2026/12/18",
        "2026-12-18T12-00-00-four",
        &[meta("12:00:00", "four", &dir, Some("one")), asked.clone()],
    );
    assert_eq!(agent.session(&dir, "abc1", None), Some(wanted.clone()));
    assert_eq!(agent.session(&dir, "", None), None);
    assert_eq!(agent.session(&dir, "abc2", None), None);
    assert_eq!(agent.asker_of(&wanted).as_deref(), Some("codex:one"));
    let none = Codex {
        sessions: None,
        ..codex(&sessions)
    };
    assert_eq!(none.session(&dir, "abc1", None), None);
}

/// Codex writes the file of a session only when the first message is submitted, so a message after the time of typing is
/// the sign that the text arrived, and no message at all that nothing was submitted.
#[test]
fn a_typed_text_has_arrived_once_a_message_with_it_is_recorded() {
    let temp = Temp::new();
    let (sessions, dir) = (temp.join("sessions"), temp.join("work"));
    std::fs::create_dir_all(&dir).unwrap();
    let agent = codex(&sessions);
    // 2026-12-18T10:00:05Z
    let typed = 1_797_588_005;
    let mark = Some("`abc1`");
    assert_eq!(agent.arrival(&dir, mark, typed), Some(Arrival::Nothing));
    // Before the time of typing, elsewhere, and in a subagent, which has a copy of the messages of its parent
    let old = user("10:00:01", "Do it. `goal` and `abc1`");
    let mut lines = vec![meta("10:00:00", "one", &dir, None), old];
    let file = rollout(&sessions, "2026/12/18", "2026-12-18T10-00-00-one", &lines);
    let asked = user("10:00:06", "Do it. `goal` and `abc1`");
    let other = meta("10:00:00", "two", &temp.join("other"), None);
    rollout(
        &sessions,
        "2026/12/18",
        "2026-12-18T10-00-00-two",
        &[other, asked.clone()],
    );
    let forked = meta("10:00:00", "three", &dir, Some("one"));
    rollout(
        &sessions,
        "2026/12/18",
        "2026-12-18T10-00-00-three",
        &[forked, asked.clone()],
    );
    assert_eq!(agent.arrival(&dir, mark, typed), Some(Arrival::Nothing));
    // The text of AGENTS.md comes first, as another message of the person.
    lines.push(user("10:00:06", "# AGENTS.md instructions"));
    write(&file, &lines.concat());
    assert_eq!(agent.arrival(&dir, mark, typed), Some(Arrival::Other));
    // A nudge has no mark, so any message counts.
    assert_eq!(agent.arrival(&dir, None, typed), Some(Arrival::Arrived));
    lines.push(asked);
    write(&file, &lines.concat());
    assert_eq!(agent.arrival(&dir, mark, typed), Some(Arrival::Arrived));
    let none = Codex {
        sessions: None,
        ..codex(&sessions)
    };
    assert_eq!(none.arrival(&dir, mark, typed), None);
}

/// From a sandbox, pefleet looks for the records in a home of Codex that is not there, while the agent writes into its
/// usual one. Then nobody can tell from the records, as in the first real run with this check, which typed the request
/// twice and parked a goal whose worker had it.
#[test]
fn a_home_of_codex_that_is_not_there_tells_nothing() {
    let temp = Temp::new();
    let dir = temp.join("work");
    std::fs::create_dir_all(&dir).unwrap();
    let agent = codex(&temp.join("sandbox/codex/sessions"));
    assert_eq!(agent.arrival(&dir, Some("`abc1`"), 0), None);
    std::fs::create_dir_all(temp.join("sandbox/codex")).unwrap();
    assert_eq!(
        agent.arrival(&dir, Some("`abc1`"), 0),
        Some(Arrival::Nothing)
    );
}

/// A compressed record is left alone, and so is a directory of a day that is too old.
#[test]
fn only_the_plain_records_of_the_last_days_are_read() {
    let temp = Temp::new();
    let (sessions, dir) = (temp.join("sessions"), temp.join("work"));
    std::fs::create_dir_all(&dir).unwrap();
    let asked = [
        meta("10:00:00", "old", &dir, None),
        user("10:00:01", "`abc1`"),
    ];
    rollout(&sessions, "2026/11/01", "2026-11-01T10-00-00-old", &asked);
    for day in 2..=9 {
        rollout(&sessions, &format!("2026/12/{day:02}"), "x", &[]);
    }
    assert_eq!(codex(&sessions).session(&dir, "abc1", None), None);
    let packed = sessions.join("2026/12/09/rollout-packed.jsonl.zst");
    write(&packed, &asked.concat());
    assert_eq!(codex(&sessions).session(&dir, "abc1", None), None);
}

#[test]
fn subagents_count_for_the_last_record() {
    let temp = Temp::new();
    let (sessions, dir) = (temp.join("sessions"), temp.join("work"));
    let agent = codex(&sessions);
    let main = rollout(
        &sessions,
        "2026/12/18",
        "a-main",
        &[
            meta("10:00:00", "main", &dir, None),
            user("10:00:01", "`abc1`"),
        ],
    );
    assert_eq!(agent.last_record(&main), Some(1_797_588_001));
    rollout(
        &sessions,
        "2026/12/18",
        "b-sub",
        &[
            meta("10:05:00", "sub", &dir, Some("main")),
            answer("10:09:00", "found"),
        ],
    );
    rollout(
        &sessions,
        "2026/12/18",
        "c-other",
        &[
            meta("10:06:00", "other", &dir, None),
            answer("11:00:00", "no"),
        ],
    );
    assert_eq!(agent.last_record(&main), Some(1_797_588_540));
}

#[test]
fn a_call_without_its_output_is_open() {
    let temp = Temp::new();
    let sessions = temp.join("sessions");
    let agent = codex(&sessions);
    let lines = [
        meta("10:00:00", "s", &temp, None),
        call("10:00:02", "c1", "cargo build"),
        output("10:00:03", "c1"),
        call("10:00:04", "c2", "cargo test"),
    ];
    let session = rollout(&sessions, "2026/12/18", "s", &lines);
    assert_eq!(agent.open_calls(&session), ["exec_command"]);
    let (acts, mark) = agent.activity(&session, Mark::default(), true);
    let at = |second: i64| 1_797_588_000 + second;
    let calls = |id: &str, text: &str| Call {
        id: id.into(),
        tool: "exec_command".into(),
        text: Some(text.into()),
    };
    assert_eq!(
        acts,
        [
            Act {
                at: at(2),
                calls: vec![calls("c1", "cargo build")],
                results: vec![]
            },
            Act {
                at: at(3),
                calls: vec![],
                results: vec!["c1".into()]
            },
            Act {
                at: at(4),
                calls: vec![calls("c2", "cargo test")],
                results: vec![]
            },
        ]
    );
    // Without texts, and nothing new after the mark
    let (again, _) = agent.activity(&session, mark, false);
    assert!(again.is_empty());
    let (hidden, _) = agent.activity(&session, Mark::default(), false);
    assert_eq!(hidden[0].calls[0].text, None);
    assert!(!agent.awaits_model(&session));
}

#[test]
fn a_usage_limit_ends_a_turn_until_somebody_asks_again() {
    let temp = Temp::new();
    let sessions = temp.join("sessions");
    let agent = codex(&sessions);
    let limits = json!({"type": "token_count", "info": null, "rate_limits": {
        "primary": {"used_percent": 100.0, "window_minutes": 300, "resets_at": 1_797_600_000},
        "secondary": {"used_percent": 40.0, "window_minutes": 10080, "resets_at": 1_798_000_000}}});
    let error = json!({"message": "You've hit your usage limit.", "codex_error_info": "usage_limit_exceeded"});
    let complete = json!({"type": "task_complete", "turn_id": "u", "last_agent_message": null, "error": error});
    let mut lines = vec![
        meta("10:00:00", "s", &temp, None),
        user("10:00:01", "`abc1`"),
        answer("10:00:05", "On it"),
        line("10:00:06", "event_msg", limits),
        line("10:00:07", "event_msg", complete),
    ];
    let session = rollout(&sessions, "2026/12/18", "s", &lines);
    let at = 1_797_588_007;
    assert_eq!(
        agent.said(&session),
        Some(Said::Limit {
            at,
            until: Some(1_797_600_000)
        })
    );
    lines.push(user("10:30:00", "go on"));
    let session = rollout(&sessions, "2026/12/18", "s", &lines);
    assert_eq!(agent.said(&session), None);
    lines.push(answer("10:30:05", "Done"));
    let session = rollout(&sessions, "2026/12/18", "s", &lines);
    assert_eq!(
        agent.said(&session),
        Some(Said::Answer { at: 1_797_589_805 })
    );
}

#[test]
fn the_tokens_of_a_request_end_where_the_next_one_begins() {
    let temp = Temp::new();
    let (sessions, dir) = (temp.join("sessions"), temp.join("work"));
    let agent = codex(&sessions);
    let lines = [
        meta("10:00:00", "main", &dir, None),
        user("10:00:01", "`abc1`"),
        tokens("10:00:02", "gpt-5.5", 1000, 600, 50),
        tokens("10:00:03", "gpt-5.5", 2000, 1500, 70),
        user("11:00:00", "`abc2`"),
        tokens("11:00:02", "gpt-5.5", 3000, 0, 10),
    ];
    rollout(&sessions, "2026/12/18", "a-main", &lines);
    // Forked, so with a copy of the message of its parent, but not of its tokens
    let sub = [
        meta("10:10:00", "sub", &dir, Some("main")),
        user("10:00:01", "`abc1`"),
        tokens("10:10:05", "gpt-5.5-mini", 100, 0, 5),
    ];
    rollout(&sessions, "2026/12/18", "b-sub", &sub);
    let request = |token| Request { dir: &dir, token };
    let found = agent.usage(&[request("abc1"), request("abc2"), request("abc3")]);
    let used = |pairs: &[(&str, Tokens)]| {
        Found::Used(
            pairs
                .iter()
                .map(|(model, tokens)| (model.to_string(), *tokens))
                .collect(),
        )
    };
    let first = Tokens {
        input: 900,
        cache_write: 0,
        cache_read: 2100,
        output: 120,
    };
    let small = Tokens {
        input: 100,
        cache_write: 0,
        cache_read: 0,
        output: 5,
    };
    let second = Tokens {
        input: 3000,
        cache_write: 0,
        cache_read: 0,
        output: 10,
    };
    assert_eq!(
        found,
        [
            used(&[("gpt-5.5", first), ("gpt-5.5-mini", small)]),
            used(&[("gpt-5.5", second)]),
            Found::NotThere
        ]
    );
    let elsewhere = temp.join("elsewhere");
    assert_eq!(
        agent.usage(&[Request {
            dir: &elsewhere,
            token: "abc1"
        }]),
        [Found::Unknown]
    );
}

/// Codex takes no permission on its command line, and no settings.
#[test]
fn codex_gets_its_arguments_and_nothing_else() {
    let agent = codex(Path::new("/"));
    let allowed = [
        Permit::Command("pefleet card".into()),
        Permit::File("/a/notes.md".into()),
    ];
    let spec = agent.launch(Some("--model gpt-5.5"), &allowed);
    assert_eq!(spec.args, ["--approve-for-me", "--model", "gpt-5.5"]);
    assert_eq!((spec.settings, spec.reports), (None, false));
    assert_eq!(agent.session_variable(), Some("CODEX_THREAD_ID"));
    let variable = |name: &str| (name == "CODEX_THREAD_ID").then(|| "019b-1".to_string());
    assert_eq!(agent.asker(&variable).as_deref(), Some("codex:019b-1"));
    assert!(Codex::is_kind("/opt/bin/codex") && !Codex::is_kind("codex-beta"));
}
