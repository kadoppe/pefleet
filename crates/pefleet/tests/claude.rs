mod common;

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::{DAY, Session, Temp, script, write};
use pefleet::drivers::claude::ClaudeCode;
use pefleet::drivers::program::Program;
use pefleet::drivers::{Act, Background, Call, Harness, LaunchSpec, Mark};
use serde_json::json;

fn claude(projects: &Path) -> ClaudeCode {
    ClaudeCode {
        program: Program::new("no-claude"),
        list_limit: Duration::from_secs(10),
        scratch: projects.into(),
        kind: "claude".into(),
        args: "--verbose".into(),
        projects: Some(projects.into()),
        tail: 10,
    }
}

/// Write a session where Claude Code would for this working directory.
fn record(projects: &Path, dir: &Path, name: &str, text: &str) -> PathBuf {
    let dir: String = dir
        .to_str()
        .unwrap()
        .replace(|c: char| !c.is_ascii_alphanumeric(), "-");
    let file = projects.join(dir).join(format!("{name}.jsonl"));
    write(&file, text);
    file
}

fn names(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|id| id.to_string()).collect()
}

#[test]
fn arguments_of_the_goal_come_last() {
    let spec = claude(Path::new("/")).launch(Some(" --model  opus"));
    let args = ["--verbose", "--model", "opus"].map(String::from).into();
    let kind = "claude".into();
    assert_eq!(spec, LaunchSpec { kind, args });
}

#[test]
fn session_is_found_by_its_token() {
    let t = Temp::new();
    let (claude, dir) = (claude(&t.join("projects")), t.join("work_dir.x"));
    fs::create_dir(&dir).unwrap();
    let projects = t.join("projects");
    let first = record(&projects, &dir, "b", &Session::new(1, "0a1b").text());
    record(&projects, &dir, "c", &Session::new(1, "ffff").text());
    assert_eq!(claude.session(&dir, "0a1b", None), Some(first.clone()));
    assert_eq!(
        claude.session(&dir, "0a1", None),
        None,
        "only a part of a token"
    );
    assert_eq!(claude.session(&dir, "", None), None);

    // The agent sees the path with links resolved
    symlink(&dir, t.join("link")).unwrap();
    assert_eq!(
        claude.session(&t.join("link"), "0a1b", None),
        Some(first.clone())
    );

    // A newer one wins, unless the caller knows which one it is
    let newer = record(&projects, &dir, "a", &Session::new(1, "0a1b").text());
    let past = fs::File::options().append(true).open(&first).unwrap();
    past.set_modified(std::time::UNIX_EPOCH).unwrap();
    assert_eq!(claude.session(&dir, "0a1b", None), Some(newer.clone()));
    assert_eq!(claude.session(&dir, "0a1b", Some(&first)), Some(first));
    let gone = t.join("gone.jsonl");
    assert_eq!(claude.session(&dir, "0a1b", Some(&gone)), Some(newer));

    let off = ClaudeCode {
        projects: None,
        ..claude
    };
    assert_eq!(off.session(&dir, "0a1b", None), None);
}

#[test]
fn last_record_is_the_newest_time() {
    let t = Temp::new();
    let claude = claude(&t);
    let session = Session::new(100, "0a1b")
        .says(300, "late")
        .says(200, "early");
    let file = t.join("s.jsonl");
    write(&file, &session.text());
    assert_eq!(claude.last_record(&file), Some(DAY + 300));

    // Nothing but records without a time at the end
    write(&file, &session.keeps_books(20).text());
    assert_eq!(claude.last_record(&file), Some(DAY + 300));

    let subagent = Session::new(400, "0a1b").text();
    write(&t.join("s/subagents/agent-1.jsonl"), &subagent);
    assert_eq!(claude.last_record(&file), Some(DAY + 400));
    assert_eq!(claude.last_record(&t.join("gone.jsonl")), None);
}

#[test]
fn line_that_is_cut_off_is_skipped() {
    let t = Temp::new();
    let claude = claude(&t);
    let file = t.join("s.jsonl");
    let session = Session::new(100, "0a1b").calls(200, "t1", "Bash", json!({}));
    let next = Session::new(300, "0a1b").says(300, "a → b").text();
    // In the middle of a character
    let cut = next.find('→').unwrap() + 1;
    let bytes = [session.text().as_bytes(), &next.as_bytes()[..cut]].concat();
    fs::write(&file, bytes).unwrap();
    assert_eq!(
        claude.last_record(&file),
        Some(DAY + 300),
        "the line before it"
    );
    assert_eq!(claude.open_calls(&file), ["Bash"]);
    assert_eq!(claude.background(&file), Background::default());
}

#[test]
fn text_that_begins_in_the_middle_of_an_emoji_is_read() {
    let t = Temp::new();
    let claude = claude(&t);
    let file = t.join("s.jsonl");
    let session = Session::new(1, "0a1b")
        .calls(2, "t1", "Bash", json!({}))
        .answers(3, "t1", json!({"stdout": "CUT"}));
    write(
        &file,
        &session
            .text()
            .replace("CUT", r"\ude00 \\ude00 \ud83d\ude00"),
    );
    assert_eq!(claude.last_record(&file), Some(DAY + 3));
    assert_eq!(claude.open_calls(&file), [""; 0]);
}

#[test]
fn calls_without_a_result_are_open() {
    let t = Temp::new();
    let claude = claude(&t);
    let file = t.join("s.jsonl");
    let session = Session::new(1, "0a1b")
        .calls(2, "t1", "Read", json!({}))
        .answers(3, "t1", json!({}))
        .calls(4, "t2", "Grep", json!({}))
        .calls(4, "t3", "Bash", json!({}))
        .calls(4, "t4", "Bash", json!({}));
    write(&file, &session.text());
    assert_eq!(claude.open_calls(&file), ["Bash", "Grep"]);
    // Only the end is read
    write(&file, &session.keeps_books(9).text());
    assert_eq!(claude.open_calls(&file), ["Bash"]);
}

#[test]
fn last_lines_of_a_long_session() {
    let t = Temp::new();
    let claude = claude(&t);
    let file = t.join("s.jsonl");
    let long = "x".repeat(100_000);
    let mut session = Session::new(1, "0a1b").calls(2, "t0", "Read", json!({}));
    for n in 1..=10 {
        session = session.calls(n, &format!("t{n}"), &format!("T{n}"), json!({"text": long}));
    }
    write(&file, &session.text());
    let mut tools: Vec<String> = (1..=10).map(|n| format!("T{n}")).collect();
    tools.sort();
    assert_eq!(claude.open_calls(&file), tools);
}

fn said(at: i64) -> Act {
    Act {
        at: DAY + at,
        ..Act::default()
    }
}

fn called(at: i64, id: &str, tool: &str, text: Option<&str>) -> Act {
    let call = Call {
        id: id.into(),
        tool: tool.into(),
        text: text.map(String::from),
    };
    Act {
        calls: vec![call],
        ..said(at)
    }
}

fn answered(at: i64, id: &str) -> Act {
    Act {
        results: vec![id.into()],
        ..said(at)
    }
}

#[test]
fn activity_has_every_message_call_and_result_once() {
    let t = Temp::new();
    let claude = claude(&t);
    let file = t.join("s.jsonl");
    let session = Session::new(1, "0a1b")
        .calls(2, "t1", "Bash", json!({"command": "make"}))
        .answers(4, "t1", json!({}))
        .notifies(5, "b1")
        .keeps_books(1);
    let next = Session(Vec::new()).says(6, "a → b").text();
    // In the middle of a character
    let half = next.find('→').unwrap() + 1;
    let begun = [session.text().as_bytes(), &next.as_bytes()[..half]].concat();
    fs::write(&file, begun).unwrap();
    let subagent = t.join("s/subagents/agent-1.jsonl");
    let of_subagent = Session::new(3, "0a1b");
    write(&subagent, &of_subagent.text());

    let (acts, mark) = claude.activity(&file, Mark::default(), false);
    let expected = [
        said(1),
        called(2, "t1", "bash", None),
        said(3),
        answered(4, "t1"),
    ];
    assert_eq!(acts, expected);

    // Nothing new until the line has its end
    assert_eq!(
        claude.activity(&file, mark.clone(), false),
        (vec![], mark.clone())
    );
    write(&file, &(session.text() + &next));
    write(&subagent, &of_subagent.says(7, "found").text());
    let (acts, mark) = claude.activity(&file, mark, false);
    assert_eq!(acts, [said(6), said(7)]);

    // Another file with the same name
    write(&file, &Session::new(8, "0a1b").text());
    assert_eq!(claude.activity(&file, mark, false).0, [said(8)]);
    let gone = claude.activity(&t.join("gone.jsonl"), Mark::default(), false);
    assert_eq!(gone, (vec![], Mark::default()));
}

#[test]
fn a_call_says_what_it_is_for_only_if_asked() {
    let t = Temp::new();
    let claude = claude(&t);
    let file = t.join("s.jsonl");
    let long = "é".repeat(300);
    let inputs = [
        (
            json!({"command": "make test", "description": "Run the tests"}),
            Some("Run the tests"),
        ),
        (
            json!({"command": "make\n  test", "description": ""}),
            Some("make test"),
        ),
        (
            json!({"file_path": "/a/b", "content": "SECRET"}),
            Some("/a/b"),
        ),
        (
            json!({"pattern": "fn main", "path": "src"}),
            Some("fn main"),
        ),
        (json!({"command": long}), Some(&long[..400])),
        // Nobody knows what is in there.
        (json!({"prompt": "SECRET"}), None),
    ];
    let mut session = Session(Vec::new());
    for (input, _) in &inputs {
        session = session.calls(1, "t", "Tool", input.clone());
    }
    write(&file, &session.text());
    let texts = |wanted| {
        let (acts, _) = claude.activity(&file, Mark::default(), wanted);
        let calls = acts.into_iter().flat_map(|act| act.calls);
        calls.map(|call| call.text).collect::<Vec<_>>()
    };
    let expected = inputs.iter().map(|(_, text)| text.map(String::from));
    assert_eq!(texts(true), expected.collect::<Vec<_>>());
    assert_eq!(texts(false), vec![None; inputs.len()]);
}

#[test]
fn background_work_until_it_ends() {
    let t = Temp::new();
    let claude = claude(&t);
    let file = t.join("s.jsonl");
    let background = |session: &Session| {
        write(&file, &session.text());
        let Background { commands, agents } = claude.background(&file);
        (commands, agents)
    };
    let session = Session::new(1, "0a1b")
        .answers(2, "t1", json!({"backgroundTaskId": "b1"}))
        .answers(3, "t2", json!({"backgroundTaskId": "b2"}))
        .answers(4, "t3", json!({"isAsync": true, "agentId": "g1"}))
        // An agent that is waited for, and one that the result only mentions
        .answers(5, "t4", json!({"isAsync": false, "agentId": "g2"}))
        .answers(6, "t5", json!("backgroundTaskId"));
    assert_eq!(background(&session), (names(&["b1", "b2"]), names(&["g1"])));

    let session = session.notifies(7, "b1").notifies(8, "g1").calls(
        9,
        "t6",
        "TaskStop",
        json!({"task_id": "b2"}),
    );
    assert_eq!(background(&session), (names(&[]), names(&[])));

    let session = session.answers(10, "t7", json!({"resumedAgentId": "g1"}));
    assert_eq!(background(&session), (names(&[]), names(&["g1"])));
}

#[test]
fn running_sessions_are_not_waited_for() {
    let t = Temp::new();
    let mut claude = claude(&t);
    claude.program = script(&t.join("hangs"), "#!/usr/bin/env bash\necho '[]'; sleep 60");
    claude.list_limit = Duration::from_millis(300);
    let started = std::time::Instant::now();
    let why = "Claude Code does not say which sessions are running";
    assert_eq!(claude.running(), Err(why.into()));
    assert!(started.elapsed() < Duration::from_secs(30));
}
