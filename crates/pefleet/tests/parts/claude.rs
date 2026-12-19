use crate::common;

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::{DAY, Session, Temp, script, time, usage, write};
use pefleet::drivers::claude::ClaudeCode;
use pefleet::drivers::program::Program;
use pefleet::drivers::unknown::UnknownAgent;
use pefleet::drivers::{
    Act, Background, Call, Found, Harness, LaunchSpec, Mark, Permit, Request, Said, Tokens,
};
use serde_json::{Value, json};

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
    let spec = claude(Path::new("/")).launch(Some(" --model  opus"), &[]);
    let args = ["--verbose", "--model", "opus"].map(String::from).into();
    let kind = "claude".into();
    let settings = spec.settings.clone();
    let expected = LaunchSpec {
        kind,
        args,
        settings,
        reports: true,
    };
    assert_eq!(spec, expected);
}

/// The variable goes before the setting, also if the person has it in the shell. Nobody knows what a second `--settings`
/// does to theirs.
#[test]
fn claude_code_proposes_no_request_to_a_worker() {
    let mut agent = claude(Path::new("/"));
    let off = json!({"env": {"CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION": "false"}});
    assert_eq!(agent.launch(Some("--model opus"), &[]).settings, Some(off));
    for own in ["--settings mine.json", "--settings=mine.json"] {
        assert_eq!(agent.launch(Some(own), &[]).settings, None, "{own}");
    }
    agent.args = "--settings mine.json".into();
    assert_eq!(agent.launch(None, &[]).settings, None);
}

#[test]
fn a_worker_may_run_the_commands_of_pefleet_and_only_claude_code_is_told_so() {
    let agent = claude(Path::new("/"));
    let allowed = [
        Permit::Command("pefleet card".into()),
        Permit::File("/a/notes.md".into()),
    ];
    let spec = agent.launch(Some("--allowedTools Edit"), &allowed);
    let args = [
        "--verbose",
        "--allowedTools",
        "Edit",
        "--allowedTools=Bash(pefleet card:*)",
        "--allowedTools=Edit(//a/notes.md)",
    ];
    assert_eq!(spec.args, args);
    let unknown = UnknownAgent {
        kind: "other".into(),
        args: "--verbose".into(),
    };
    let spec = unknown.launch(None, &allowed);
    assert_eq!(
        (spec.args, spec.settings, spec.reports),
        (vec!["--verbose".to_string()], None, false)
    );
}

/// The path in a rule is a pattern, and the rules are a list. A path that would mean more than its file is left out.
#[test]
fn a_worker_may_write_one_file_and_no_rule_means_more_than_that() {
    let agent = claude(Path::new("/"));
    let args = |path: &str| agent.launch(None, &[Permit::File(path.into())]).args;
    for path in ["/a/notes.md", "/a b/c, d/notes.md", "/Box (me)/notes.md"] {
        let rule = format!("--allowedTools=Edit(/{path})");
        assert_eq!(args(path), ["--verbose", &*rule]);
    }
    for path in [
        "/a*/notes.md",
        "/a?/notes.md",
        "/[ab]/notes.md",
        "/{a,b}/notes.md",
        "/!a/notes.md",
        r"/a\b/notes.md",
        "/a\nb/notes.md",
        "/a) Bash (b/notes.md",
        "/a),Bash,(b/notes.md",
    ] {
        assert_eq!(args(path), ["--verbose"], "{path}");
    }
}

/// The screen of 2.1.352 in an untrusted repository, as a narrow terminal breaks it, and the question of older versions
#[test]
fn the_question_whether_to_trust_the_folder_is_recognized() {
    let agent = claude(Path::new("/"));
    let now = "Accessing workspace:\n\n /work/web\n\n Quick safety check: Is this a project you created or one\n you trust? (Like your own code, a well-known open source project, or work from your team).\n\n ❯ 1. Yes, I trust this folder and its repository\n   2. No, exit\n";
    let before = "Do you trust the files in this folder?\n\n/work/web\n";
    for screen in [now, before] {
        let said = agent.question_at_start(screen).expect(screen);
        assert!(said.contains("whether to trust the folder"), "{said}");
    }
    let other = "Choose the text style that looks best with your terminal\n ❯ 1. Dark mode\n";
    assert_eq!(agent.question_at_start(other), None);
    let unknown = UnknownAgent {
        kind: "other".into(),
        args: String::new(),
    };
    assert_eq!(unknown.question_at_start(now), None);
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

    // When the file was written says nothing.
    let written = fs::File::options().append(true).open(&file).unwrap();
    written.set_modified(std::time::UNIX_EPOCH).unwrap();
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
fn text_with_the_first_half_of_an_emoji_alone_is_read() {
    let t = Temp::new();
    let claude = claude(&t);
    let file = t.join("s.jsonl");
    let session = Session::new(1, "0a1b")
        .calls(2, "t1", "Bash", json!({}))
        .answers(3, "t1", json!({"stdout": "CUT"}));
    // At the end, in the middle, before a whole pair, and before an escaped backslash
    for cut in [
        r"a \ud83d",
        r"\ud83d a",
        r"\ud83d\ud83d\ude00",
        r"\ud83d\\ude00",
    ] {
        write(&file, &session.text().replace("CUT", cut));
        assert_eq!(claude.last_record(&file), Some(DAY + 3), "{cut}");
        assert_eq!(claude.open_calls(&file), [""; 0], "{cut}");
    }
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
fn a_request_without_an_answer_waits_for_the_model() {
    let t = Temp::new();
    let claude = claude(&t);
    let file = t.join("s.jsonl");
    let waits = |session: &Session| {
        write(&file, &session.text());
        claude.awaits_model(&file)
    };
    let before = || {
        Session::new(1, "0a1b")
            .calls(2, "t1", "Read", json!({}))
            .answers(3, "t1", json!({}))
    };
    assert!(!waits(&before()), "a version that records no requests");
    let asked = || before().asks(4);
    assert!(waits(&asked()));

    // What comes while the model works, also a nudge
    let meanwhile = asked()
        .has(json!({"type": "data-flow-records"}))
        .has(json!({"type": "attachment", "timestamp": "2026-12-13T00:00:05.000Z"}))
        .has(json!({"type": "pr-link", "timestamp": "2026-12-13T00:00:05.000Z"}))
        .notifies(400, "b1");
    assert!(waits(&meanwhile));
    // The answer is written late, with the time at which it came.
    assert!(!waits(&meanwhile.says(5, "done")));
    // Bookkeeping after an answer has similar names.
    let books = json!({"type": "api-request-blob"});
    assert!(!waits(&asked().says(5, "done").has(books)));

    let message = |time: &str, text: &str| {
        json!({"type": "user", "timestamp": time, "message": {"role": "user", "content": [
            {"type": "text", "text": text}]}})
    };
    let interrupted = message("2026-12-13T00:00:04.500Z", "[Request interrupted by user]");
    assert!(!waits(&asked().has(interrupted.clone())));
    // Older versions write the prompt after its request.
    let prompt = message("2026-12-13T00:00:03.990Z", "go on");
    assert!(waits(&asked().has(prompt.clone())));
    assert!(!waits(&asked().has(interrupted).has(prompt)));
    let without_a_time = json!({"type": "user", "message": {"role": "user", "content": "?"}});
    assert!(!waits(&asked().has(without_a_time)));
    let over = json!({"type": "system", "subtype": "turn_duration"});
    assert!(!waits(&asked().has(over)));
    assert!(!waits(&asked().keeps_books(10)), "only the end is read");
    assert!(!claude.awaits_model(&t.join("gone.jsonl")));
}

#[test]
fn a_request_of_a_subagent_is_not_one_of_the_worker() {
    let t = Temp::new();
    let claude = claude(&t);
    let file = t.join("s.jsonl");
    let session = || Session::new(1, "0a1b").says(2, "done");
    write(&file, &session().text());
    let subagent = Session::new(3, "0a1b").asks(4).text();
    write(&t.join("s/subagents/agent-1.jsonl"), &subagent);
    assert!(!claude.awaits_model(&file));

    for mark in [json!({"isSidechain": true}), json!({"agentId": "g1"})] {
        let of_subagent = |kind: &str| {
            let mut record = mark.clone();
            record["type"] = json!(kind);
            record
        };
        write(&file, &session().has(of_subagent("api-request")).text());
        assert!(!claude.awaits_model(&file), "{mark}");
        let asked = session().asks(5).has(of_subagent("assistant"));
        write(&file, &asked.text());
        assert!(claude.awaits_model(&file), "{mark}");
    }
}

#[test]
fn what_the_model_has_said_last() {
    let t = Temp::new();
    let claude = claude(&t);
    let file = t.join("s.jsonl");
    let said = |session: &Session| {
        write(&file, &session.text());
        claude.said(&file)
    };
    let before = || Session::new(1, "0a1b").says(2, "working");
    let limit = |until: Option<i64>| {
        let until = until.map(|until| DAY + until);
        Some(Said::Limit { at: DAY + 4, until })
    };
    let met = || before().asks(3).meets_limit(4, Some(900));
    // One of its signs is enough, and the rest can be missing.
    let without = |keys: &[&str]| {
        let mut session = met();
        let record = session.0.last_mut().unwrap().as_object_mut().unwrap();
        keys.iter().for_each(|key| drop(record.remove(*key)));
        session
    };
    let with = |key: &str, value: Value| {
        let mut session = met();
        session.0.last_mut().unwrap()[key] = value;
        session
    };

    assert_eq!(said(&Session::new(1, "0a1b")), None);
    let answer = Some(Said::Answer { at: DAY + 2 });
    assert_eq!(said(&before()), answer);
    assert_eq!(said(&before().asks(3)), answer);
    assert_eq!(
        said(
            &before()
                .calls(3, "t1", "Read", json!({}))
                .answers(5, "t1", json!({}))
        ),
        Some(Said::Answer { at: DAY + 3 })
    );

    assert_eq!(said(&met()), limit(Some(900)));
    assert_eq!(said(&without(&["error"])), limit(Some(900)));
    assert_eq!(said(&without(&["apiErrorStatus"])), limit(Some(900)));
    assert_eq!(said(&without(&["quotaLimits"])), limit(None));
    let allowed = json!({"status": "allowed", "resetsAt": DAY + 900});
    assert_eq!(said(&with("quotaLimits", allowed)), limit(None));
    let words = json!({"status": "rejected", "resetsAt": "tomorrow"});
    assert_eq!(said(&with("quotaLimits", words)), limit(None));

    // Not a limit, or not one that can be told from others
    assert_eq!(said(&without(&["error", "apiErrorStatus"])), None);
    assert_eq!(said(&without(&["timestamp"])), None);
    let mut broken = with("apiErrorStatus", json!(529));
    broken.0.last_mut().unwrap()["error"] = json!("server_error");
    assert_eq!(said(&broken), None);

    // What follows and asks for nothing
    let books = met()
        .has(json!({"type": "file-history-snapshot"}))
        .has(json!({"type": "system", "subtype": "local_command", "timestamp": "2026-12-13T00:00:06.000Z"}))
        .notifies(7, "b1");
    assert_eq!(said(&books), limit(Some(900)));
    let again = json!({"type": "user", "timestamp": "2026-12-13T00:00:08.000Z",
        "message": {"role": "user", "content": "go on"}});
    let asked = || met().has(again.clone());
    assert_eq!(said(&asked()), None);
    assert_eq!(
        said(&asked().says(9, "yes")),
        Some(Said::Answer { at: DAY + 9 })
    );
    // Claude Code has written this one, and no model.
    let own = json!({"type": "assistant", "timestamp": "2026-12-13T00:00:09.000Z",
        "message": {"role": "assistant", "model": "<synthetic>", "content": "No response requested."}});
    assert_eq!(said(&asked().has(own)), None);

    for mark in [json!({"isSidechain": true}), json!({"agentId": "g1"})] {
        let mut of_subagent = met();
        let record = of_subagent.0.last_mut().unwrap().as_object_mut().unwrap();
        record.extend(mark.as_object().unwrap().clone());
        assert_eq!(said(&of_subagent), answer, "{mark}");
    }
    let cut = met().text() + r#"{"type": "user", "mess"#;
    write(&file, &cut);
    assert_eq!(claude.said(&file), limit(Some(900)));
    assert_eq!(claude.said(&t.join("gone.jsonl")), None);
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
        let Background {
            commands, agents, ..
        } = claude.background(&file);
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
fn a_finished_reply_requires_the_end_of_the_latest_turn() {
    let t = Temp::new();
    let claude = claude(&t);
    let file = t.join("s.jsonl");
    let reply = |session: Session| {
        write(&file, &session.text());
        claude.background(&file).finished
    };
    let start = || Session::new(1, "0a1b").answers(2, "t", json!({"backgroundTaskId": "b"}));
    let over = json!({"type": "system", "subtype": "turn_duration"});
    let end = || start().says(3, "done").has(over.clone());
    let text = json!({"type":"text", "text":"done"});
    let message = json!({"type":"assistant", "message":{"role":"assistant", "content":[text]}});
    for extra in [
        json!({"isSidechain":true}),
        json!({"isApiErrorMessage":true}),
        json!({"message":{"role":"assistant","model":"<synthetic>","content":"done"}}),
        json!({"message":{"role":"assistant","content":[text, {"type":"tool_use"}]}}),
    ] {
        let mut bad = message.clone();
        bad.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert_eq!(reply(start().has(bad).has(over.clone())), None);
    }
    assert_eq!(reply(start().says(3, "done")), None);
    assert_eq!(reply(end().asks(4)), None);
    assert_eq!(reply(end().says(4, "wait")), None);
    assert_eq!(reply(end().calls(4, "t2", "Read", json!({}))), None);
    assert_eq!(reply(end().has(json!({"type":"user"}))), None);
    assert_eq!(reply(end().has(json!({"type":"unknown"}))), None);
    assert_eq!(reply(end()).as_deref(), Some("done"));
    assert_eq!(
        reply(start().has(message).has(over)).as_deref(),
        Some("done")
    );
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

// --- Tokens -----------------------------------------------------------------------

/// Sessions in the directory `work`, by name, and what was used for the requests with these tokens
fn used(t: &Temp, sessions: &[(&str, String)], tokens: &[&str]) -> Vec<Found> {
    let (projects, dir) = (t.join("projects"), t.join("work"));
    fs::create_dir_all(&dir).unwrap();
    for (name, text) in sessions {
        record(&projects, &dir, name, text);
    }
    let requests = tokens.iter().map(|token| Request { dir: &dir, token });
    claude(&projects).usage(&requests.collect::<Vec<_>>())
}

fn by(models: &[(&str, [u64; 4])]) -> Found {
    let models = models.iter().map(|(model, numbers)| {
        let [input, cache_write, cache_read, output] = *numbers;
        let tokens = Tokens {
            input,
            cache_write,
            cache_read,
            output,
        };
        (model.to_string(), tokens)
    });
    Found::Used(models.collect())
}

#[test]
fn an_answer_in_several_records_counts_once_with_all_its_calls() {
    let mut twice = usage([4, 30, 300, 7]);
    let mut call = |model: Option<&str>, kind: &str, numbers| {
        let mut call = usage(numbers);
        call["type"] = kind.into();
        if let Some(model) = model {
            call["model"] = model.into();
        }
        let calls = twice["iterations"].as_array().cloned().unwrap_or_default();
        twice["iterations"] = [calls, vec![call]].concat().into();
    };
    call(None, "message", [2, 10, 100, 3]);
    call(Some("model-b"), "advisor_message", [5000, 0, 0, 60]);
    call(None, "message", [2, 20, 200, 4]);
    let message = json!({"id": "m2", "model": "model-a", "content": [], "usage": twice});
    let advised = json!({"type": "assistant", "timestamp": time(30), "message": message});
    let session = Session::new(10, "0a1b")
        .uses(20, "m1", "model-a", [1, 2, 3, 4])
        .uses(21, "m1", "model-a", [1, 2, 3, 4])
        .record(advised.clone())
        .record(advised)
        // Claude Code itself speaks like this.
        .uses(40, "m3", "<synthetic>", [0, 0, 0, 0]);
    let expected = by(&[("model-a", [5, 32, 303, 11]), ("model-b", [5000, 0, 0, 60])]);
    let found = used(&Temp::new(), &[("s", session.text())], &["0a1b"]);
    assert_eq!(found, [expected]);
}

#[test]
fn answers_belong_to_the_request_before_them_in_their_session() {
    let t = Temp::new();
    let queued = json!({"type": "queued_command", "prompt": "errand `cccc`"});
    let session = Session(Vec::new())
        .uses(5, "before", "model-a", [1000, 0, 0, 0])
        .record(Session::new(10, "aaaa").0.remove(0))
        .uses(20, "m1", "model-a", [1, 0, 0, 0])
        // The second record of this answer is from after the next request.
        .uses(30, "m2", "model-a", [10, 0, 0, 0])
        .record(Session::new(40, "bbbb").0.remove(0))
        .uses(41, "m2", "model-a", [10, 0, 0, 0])
        // As after a compaction: an old request again, with its own time or a new one
        .record(Session::new(10, "aaaa").0.remove(0))
        .record(Session::new(45, "aaaa").0.remove(0))
        .uses(50, "m3", "model-a", [100, 0, 0, 0])
        .record(json!({"type": "attachment", "timestamp": time(60), "attachment": queued}))
        .uses(60, "m4", "model-a", [200, 0, 0, 0])
        .answers(61, "t1", json!({"agentId": "1"}));
    // It goes on while the worker has its next request.
    let subagent = Session(Vec::new())
        .uses(35, "s1", "model-b", [7, 0, 0, 0])
        .uses(45, "s2", "model-b", [8, 0, 0, 0]);
    let deeper = Session(Vec::new()).uses(45, "s3", "model-b", [80, 0, 0, 0]);
    let copied = session.text() + &Session::new(70, "dddd").text();
    let copied = copied
        + &Session(Vec::new())
            .uses(80, "m5", "model-a", [3, 0, 0, 0])
            .text();
    let print = json!([{"type": "tool_result", "content": "`aaaa`"}]);
    let other = Session(Vec::new())
        .record(json!({"type": "user", "timestamp": time(1), "message": {"content": print}}))
        .uses(90, "other", "model-a", [5000, 0, 0, 0]);
    let sessions = [
        ("s", session.text()),
        ("s/subagents/agent-1", subagent.text()),
        ("s/subagents/workflows/w/agent-2", deeper.text()),
        // The session was continued under another name, and somebody else has looked at the requests.
        ("t", copied),
        ("u", other.text()),
    ];
    let found = used(&t, &sessions, &["aaaa", "bbbb", "cccc", "dddd", "eeee"]);
    let expected = [
        by(&[("model-a", [11, 0, 0, 0]), ("model-b", [7, 0, 0, 0])]),
        by(&[("model-a", [100, 0, 0, 0]), ("model-b", [88, 0, 0, 0])]),
        by(&[("model-a", [200, 0, 0, 0])]),
        by(&[("model-a", [3, 0, 0, 0])]),
        Found::NotThere,
    ];
    assert_eq!(found, expected);
}

#[test]
fn what_is_not_understood_is_unknown() {
    let asked = || Session::new(10, "aaaa");
    let sound = asked().uses(20, "m1", "model-a", [1, 2, 3, 4]);
    let cut = sound.text() + "{\"type\": \"assistant\", \"mess";
    let fine = by(&[("model-a", [1, 2, 3, 4])]);
    let found = |text: String| used(&Temp::new(), &[("s", text)], &["aaaa"]).remove(0);
    assert_eq!(
        found(cut.clone()),
        fine,
        "the last line may still be written"
    );

    let without = |key: &str| {
        let mut session = asked().uses(20, "m1", "model-a", [1, 2, 3, 4]);
        let (parent, key) = key.rsplit_once('/').unwrap();
        let parent = session.0[1].pointer_mut(parent).unwrap();
        parent.as_object_mut().unwrap().remove(key).unwrap();
        session.text()
    };
    for (what, text) in [
        ("a broken line", cut + "\n" + &sound.text()),
        ("no answer", asked().says(20, "x").text()),
        ("no record of an answer", asked().text()),
        ("no model", without("/message/model")),
        ("no ID", without("/message/id")),
        ("no time", without("/timestamp")),
        ("no kind", without("/message/usage/cache_read_input_tokens")),
        (
            "another request",
            Session::new(1, "bbbb")
                .uses(2, "m", "model-a", [1; 4])
                .text(),
        ),
    ] {
        assert_eq!(found(text), Found::Unknown, "{what}");
    }
    let broken = [
        ("s", sound.text()),
        ("s/subagents/agent-1", asked().says(20, "x").text()),
    ];
    let t = Temp::new();
    assert_eq!(used(&t, &broken, &["aaaa"]), [Found::Unknown]);
    assert_eq!(used(&Temp::new(), &[], &["aaaa"]), [Found::Unknown]);
    let gone =
        asked()
            .uses(20, "m1", "model-a", [1, 2, 3, 4])
            .answers(30, "t1", json!({"agentId": "1"}));
    assert_eq!(
        found(gone.text()),
        Found::Unknown,
        "a subagent without a file"
    );
    // One session of two
    let both = [("s", sound.text()), ("t", asked().text())];
    assert_eq!(used(&Temp::new(), &both, &["aaaa"]), [Found::Unknown]);

    let off = ClaudeCode {
        projects: None,
        ..claude(&t)
    };
    let request = Request {
        dir: &t,
        token: "aaaa",
    };
    assert_eq!(off.usage(&[request]), [Found::Unknown]);
}

#[test]
fn a_command_of_a_session_says_which_one_it_was() {
    let claude = claude(Path::new("/"));
    let asker = |id: Option<&str>| {
        let variable = |name: &str| {
            id.filter(|_| name == "CLAUDE_CODE_SESSION_ID")
                .map(Into::into)
        };
        claude.asker(&variable)
    };
    let id = "0b6c1f52-3d8e-4a17-9c40-5e2f7a1d8b93";
    assert_eq!(asker(Some(id)), Some(format!("claude:{id}")));
    // It gets into the log, so it must not look like something else there.
    for other in [
        None,
        Some(""),
        Some("a b"),
        Some("a\nb"),
        Some(&*"a".repeat(65)),
    ] {
        assert_eq!(asker(other), None, "{other:?}");
    }
}
