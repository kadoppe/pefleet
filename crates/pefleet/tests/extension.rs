//! Extensions get the same environment as from `pefleet.sh`, and their answers mean the same.

mod common;

use std::time::{Duration, Instant};

use common::{Stage, read, script, write};
use pefleet::extension;
use pefleet_kernel::{Answer, Queue};
use serde_json::{Value, json};

/// Run an extension with both versions. What it leaves behind has to be the same too.
fn same(stage: &Stage, goal: &Value, name: &str, limit: &str) -> (Answer, String) {
    let queue = json!({"version": 1, "goals": [goal]});
    write(&stage.queue(), &queue.to_string());
    let queue = Queue::from_json(queue).unwrap();
    let file = format!("a.{}", name.replace('/', "."));
    let logs = stage.home().join("extension-logs");
    let left = || {
        let state = stage.home().join("goals/a");
        let there = state.is_dir();
        let _ = std::fs::remove_dir_all(state);
        ["out", "err"]
            .map(|ending| read(&logs.join(format!("{file}.{ending}"))))
            .to_vec()
            .into_iter()
            .chain([there.to_string()])
            .collect::<Vec<_>>()
    };

    let settings = stage.settings(&[
        ("PEFLEET_EXTENSION_TIMEOUT_SECS", limit),
        ("PEFLEET_MINE", "my own"),
    ]);
    let (answer, message) = extension::run(&settings, &queue.goals()[0], name, None);
    let rust = (message.clone(), left());
    let mut bash = stage.with_functions("run_extension a \"$1\"; echo \" $?\"", &[name]);
    bash.env("PEFLEET_EXTENSION_TIMEOUT_SECS", limit);
    bash.env("PEFLEET_MINE", "my own");
    let output = bash.output().unwrap();
    let said = String::from_utf8(output.stdout).unwrap();
    let (text, code) = said.trim_end().rsplit_once(' ').unwrap();
    let expected = match code {
        "0" => Answer::Fine,
        "10" => Answer::Fix,
        "20" => Answer::Person,
        "30" => Answer::Later,
        _ => Answer::Broken,
    };
    assert_eq!((answer, rust), (expected, (text.into(), left())), "{name}");
    (answer, message)
}

fn stage(extensions: &[(&str, &str)]) -> Stage {
    let stage = Stage::new();
    for (name, text) in extensions {
        let path = stage.home().join("extensions").join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        script(&path, &format!("#!/bin/bash\n{text}"));
    }
    stage
}

#[test]
fn the_exit_code_is_the_answer() {
    let stage = stage(&[
        ("fine", "echo fine; echo >&2 noise"),
        (
            "fix/it",
            r"printf '\033[31mred\033[0m\r\nline\a\n\n  '; exit 10",
        ),
        ("mute", "echo ' '; exit 10"),
        ("person", "echo 'a  question'; exit 20"),
        ("later", "exit 30"),
        ("broken", "echo 'rm -rf x'; seq 5 >&2; exit 1"),
        ("own-124", "exit 124"),
        ("long", "printf '%05000d' 5"),
    ]);
    let goal = json!({"id": "a", "cwd": *stage.dir, "prompt": "x"});
    for (name, answer, message) in [
        ("fine", Answer::Fine, "fine"),
        ("fix/it", Answer::Fix, "red\nline"),
        (
            "mute",
            Answer::Broken,
            "it asked for a fix without saying what",
        ),
        ("person", Answer::Person, "a  question"),
        ("later", Answer::Later, ""),
        (
            "broken",
            Answer::Broken,
            "it is broken (exit code 1): 3 4 5  ",
        ),
        ("own-124", Answer::Broken, "it is broken (exit code 1):  "),
        ("none", Answer::Broken, "there is no such extension"),
    ] {
        let found = same(&stage, &goal, name, "60");
        assert_eq!(found, (answer, message.into()), "{name}");
    }
    assert_eq!(same(&stage, &goal, "long", "0").1.len(), 4000);

    let nowhere = json!({"goals": [{"id": "a", "workdir": "/no/such/directory"}]});
    let nowhere = Queue::from_json(nowhere).unwrap();
    let found = extension::run(&stage.settings(&[]), &nowhere.goals()[0], "fine", None);
    assert_eq!(found.0, Answer::Broken);
}

#[test]
fn an_extension_has_a_time_limit() {
    let stage = stage(&[("slow", "sleep 30 & echo begun; wait")]);
    let goal = json!({"id": "a", "cwd": *stage.dir, "prompt": "x"});
    let begin = Instant::now();
    let found = same(&stage, &goal, "slow", "1");
    assert_eq!(found, (Answer::Later, "it took longer than 1s".into()));
    assert!(begin.elapsed() < Duration::from_secs(8));
}

#[test]
fn an_extension_learns_about_its_goal() {
    let show = "env | grep -E '^(PEFLEET_|PWD=)' | grep -v '^PEFLEET_SNAPSHOT=' | LC_ALL=C sort";
    let stage = stage(&[("show", show)]);
    write(&stage.dir.join("projects/-w/s.jsonl"), "`0a1b`\n");
    let steps =
        json!([{"name": "one", "prompt": "x"}, {"name": "look", "type": "gate", "watch": ["w"]}]);
    let work = json!({"id": "a", "prompt": "x", "status": "running", "cwd": *stage.dir, "steps": steps,
        "worktree": *stage.dir, "branch": "b", "repo": "/r", "base_commit": "abc", "token": "0a1b",
        "transcript": stage.dir.join("projects/-w/s.jsonl"), "transcript_token": "0a1b",
        "workdir": stage.dir.join("sub"), "attempts": {"one": 3}, "step_started_at": 77});
    let (_, text) = same(&stage, &work, "show", "60");
    for line in [
        "PEFLEET_STEP=one",
        "PEFLEET_STEP_ATTEMPT=3",
        "PEFLEET_MINE=my own",
        "PEFLEET_BASE=HEAD",
    ] {
        assert!(text.lines().any(|found| found == line), "{line}: {text}");
    }
    assert!(text.contains("projects/-w/s.jsonl"), "{text}");
    let errand = json!({"id": "a", "prompt": "x", "status": "gate", "cwd": *stage.dir, "steps": steps, "step": 1,
        "errand": {"key": "conflict:1 2", "watcher": "w", "at": 88}, "step_started_at": 77});
    let (_, text) = same(&stage, &errand, "show", "60");
    assert!(text.contains("PEFLEET_ERRAND_KEY=conflict:1 2\n"), "{text}");
    assert!(text.contains("PEFLEET_STEP_STARTED_AT=88\n"), "{text}");
}
