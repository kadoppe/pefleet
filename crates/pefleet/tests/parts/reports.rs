//! What the hooks of Claude Code report, and what follows for the state of a worker.

use crate::common;

use std::path::Path;
use std::process::{Command, Stdio};

use common::{Temp, executable, read, write};
use pefleet::drivers::Status;
use pefleet::drivers::reports::{Launch, Listed, Look, contains, record};
use serde_json::{Value, json};

/// The events that are written for these inputs of hooks
fn events(dir: &Path, inputs: &[Value]) -> Launch {
    let launch = Launch { dir: dir.into() };
    write(&launch.events_file(), "");
    for input in inputs {
        record(
            launch.events_file().as_os_str(),
            input.to_string().as_bytes(),
        );
    }
    launch
}

fn named(name: &str) -> Value {
    json!({"hook_event_name": name, "session_id": "s"})
}

#[test]
fn state_follows_from_both_sources() {
    use Listed::{Busy, Idle, Missing, Waiting};
    let begin = named("SessionStart");
    let stop = |tasks: Value| json!({"hook_event_name": "Stop", "background_tasks": tasks});
    let in_background = stop(json!([{"type": "shell", "status": "running"}]));
    let unclear = || Listed::Unclear("sleeping".into());
    for (last, listed, expected) in [
        (None, Idle, Status::Blocked),
        (None, Busy, Status::Blocked),
        (Some(&begin), Missing, Status::Blocked),
        (Some(&begin), unclear(), Status::Blocked),
        (Some(&begin), Waiting, Status::Blocked),
        (Some(&begin), Idle, Status::Idle),
        (Some(&begin), Busy, Status::Working),
        (Some(&named("UserPromptSubmit")), Busy, Status::Working),
        (Some(&stop(json!([]))), Busy, Status::Working),
        (Some(&in_background), Busy, Status::Done),
        (Some(&in_background), Idle, Status::Idle),
        (Some(&named("StopFailure")), Busy, Status::Done),
        (Some(&named("Interrupt")), Busy, Status::Done),
    ] {
        let dir = Temp::new();
        let all: Vec<Value> = last
            .iter()
            .flat_map(|last| [begin.clone(), (*last).clone()])
            .collect();
        let events = events(&dir, &all).events();
        let look = Look { events, listed };
        assert_eq!(look.status(), expected, "{last:?} {look:?}");
    }
}

#[test]
fn only_events_of_the_worker_itself_are_written() {
    let dir = Temp::new();
    let mut of_subagent = named("Stop");
    of_subagent["agent_id"] = json!("x");
    let stop = json!({"hook_event_name": "Stop", "session_id": "s", "cwd": "/secret",
        "last_assistant_message": "one\ntwo", "background_tasks": [{"type": "shell", "command": "x"}]});
    let launch = events(&dir, &[of_subagent, stop]);
    record(launch.events_file().as_os_str(), b"{broken");
    let written = read(&launch.events_file());
    let mut line: Value = serde_json::from_str(&written).unwrap();
    assert!(line["at"].is_u64());
    line["at"] = json!(1);
    let expected = json!({"at": 1, "event": "Stop", "session": "s", "message": "one\ntwo", "background": ["shell"]});
    assert_eq!(line, expected);

    // A line that is not complete yet, and one that nobody understands
    write(
        &launch.events_file(),
        &format!("{written}nonsense\n{}", written.trim_end()),
    );
    assert_eq!(launch.events().len(), 1);
}

#[test]
fn hook_says_nothing_and_brings_nothing_back() {
    let dir = Temp::new();
    let call = |file: &Path, input: Stdio| {
        let mut command = Command::new(executable());
        command.arg("worker-event").arg(file).current_dir(&*dir);
        // A broken setting is nothing to tell the agent about.
        command
            .env("PEFLEET_STALL_SECS", "nonsense")
            .env("XDG_STATE_HOME", dir.join("state-home"))
            .stdin(input)
            .output()
            .unwrap()
    };
    let input = || {
        write(&dir.join("input"), &named("Interrupt").to_string());
        std::fs::File::open(dir.join("input")).unwrap().into()
    };
    let (there, gone) = (dir.join("events.jsonl"), dir.join("gone.jsonl"));
    write(&there, "");
    for file in [&there, &gone] {
        let output = call(file, input());
        assert!(output.status.success());
        assert!(output.stdout.is_empty() && output.stderr.is_empty());
    }
    assert!(call(&there, Stdio::null()).status.success());
    assert_eq!(read(&there).lines().count(), 1);
    assert!(!gone.exists());

    // The worktree of the worker has been removed.
    let script = r#"mkdir away && cd away && rmdir ../away && "$0" worker-event "$1" < "$2""#;
    input();
    let mut command = Command::new("bash");
    let files = [executable(), there.clone(), dir.join("input")];
    let output = command
        .args(["-c", script])
        .args(files)
        .current_dir(&*dir)
        .output()
        .unwrap();
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
    assert_eq!(read(&there).lines().count(), 2);
}

#[test]
fn events_at_the_same_time_stay_whole() {
    let dir = Temp::new();
    let launch = events(&dir, &[]);
    let long = "x".repeat(100_000);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                let input = json!({"hook_event_name": "Stop", "last_assistant_message": long});
                record(
                    launch.events_file().as_os_str(),
                    input.to_string().as_bytes(),
                );
            });
        }
    });
    let events = launch.events();
    assert_eq!(events.len(), 8);
    assert!(
        events
            .iter()
            .all(|event| event.message.as_ref() == Some(&long))
    );
}

#[test]
fn request_is_recognized_in_what_the_agent_got() {
    let text = "Do it:\n\n  one  <b> & two\n";
    let alone = Some(true);
    assert_eq!(contains("Do it: one <b> & two", text), alone);
    let tagged =
        "<pasted_content id=\"f\">\nDo it:\n\n  one  <b> & two\n</pasted_content id=\"f\">";
    assert_eq!(contains(tagged, text), alone);
    assert_eq!(contains("draft Do it: one <b> & two", text), Some(false));
    assert_eq!(contains(&format!("{tagged} and more"), text), Some(false));
    assert_eq!(
        contains("<task-notification>done</task-notification>", text),
        None
    );
}
