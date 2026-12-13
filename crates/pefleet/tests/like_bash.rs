//! The drivers make the same calls as `pefleet.sh`. This goes away together with that.

mod common;

use std::process::{Command, Stdio};
use std::time::Duration;

use common::{Stage, git, git_env, pace, read, repository, root};
use pefleet::drivers::delivery::{Checkout, Delivery, deliver, launch};
use pefleet::drivers::worktree::Worktrees;
use pefleet::drivers::{
    LaunchSpec, Opening, Place, Presence, Terminal, Worker, Workspace, WorkspaceSpec,
};

/// Run pefleet.sh on a stage. These tests can themselves run inside a check or a worker of pefleet,
/// whose environment names the real queue. Nothing of that may get through.
fn pefleet(stage: &Stage, backend: &str, words: &[&str]) {
    let tests = root().join("tests");
    let mut command = Command::new(root().join("pefleet.sh"));
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("PEFLEET_") {
            command.env_remove(name);
        }
    }
    for (name, value) in git_env() {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    let status = command
        .args(words)
        .current_dir(stage.dir.join("repo"))
        .env("STUB", &stage.stub)
        .env("PEFLEET_HOME", stage.dir.join("home"))
        .env("PEFLEET_BACKEND", backend)
        .env("PEFLEET_HERDR", tests.join("fake-herdr"))
        .env("PEFLEET_REX", tests.join("fake-rex"))
        .env("PEFLEET_PS", tests.join("fake-ps"))
        .env("PEFLEET_NOTIFY", tests.join("fake-notify"))
        .env("PEFLEET_TRANSCRIPT_ROOT", stage.dir.join("projects"))
        .env("PEFLEET_REX_ENTER_DELAY", "0")
        .env("PEFLEET_AGENT_ARGS", "--model opus")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let log = read(&stage.dir.join("home/pefleet.log"));
    assert!(status.unwrap().success(), "pefleet.sh {words:?}: {log}");
}

fn same_calls(backend: &str, terminal: fn(&Stage) -> Box<dyn Terminal>) {
    let bash = Stage::new();
    repository(&bash.dir.join("repo"));
    pefleet(&bash, backend, &["init"]);
    pefleet(&bash, backend, &["add", "a", "Do it"]);
    pefleet(&bash, backend, &["tick"]);

    let rust = Stage::new();
    let repo = rust.dir.join("repo");
    repository(&repo);
    let terminal = terminal(&rust);
    let nowhere = Place::default();
    let old = Worker {
        name: "pf-a",
        place: &nowhere,
    };
    assert_eq!(terminal.state(&old), Presence::Gone);
    let worktrees = Worktrees {
        git: git(),
        root: None,
        copy: String::new(),
        merge_after: true,
        base: "HEAD".into(),
        fetch_log: rust.dir.join("fetch.log"),
        fetch_limit: Duration::from_secs(60),
        stop: None,
    };
    let spec = WorkspaceSpec {
        id: "a".into(),
        cwd: repo.clone(),
        branch: "pefleet/a".into(),
        ..WorkspaceSpec::default()
    };
    let prepared = worktrees.prepare(&spec, &mut |_| {}).unwrap();
    let made = prepared.worktree.unwrap();
    let opening = Opening {
        label: "pefleet:a",
        dir: &prepared.dir,
        old,
        launch: &LaunchSpec {
            kind: "claude".into(),
            args: vec!["--model".into(), "opus".into()],
        },
    };
    let checkout = Checkout {
        repo: &made.repo,
        worktree: &made.path,
    };
    let place = launch(&*terminal, &opening, Some(&checkout), &pace(), &mut |_| {}).unwrap();
    let worker = Worker {
        name: "pf-a",
        place: &place,
    };
    // The stand-ins log the first line of a call.
    let text = "Do it\n\nwith `a` and `0a1b`";
    let go_on = &mut || true;
    let delivery = deliver(&*terminal, &worker, text, &pace(), go_on, &mut |_| {});
    assert_eq!(delivery, Delivery::Arrived { sends: 1 });

    for log in ["calls.log", "rex-calls.log"] {
        assert_eq!(rust.calls(log), bash.calls(log), "{log}");
    }
    assert!(bash.count("calls.log", "agent prompt pf-a Do it") == 1);
}

#[test]
fn herdr_gets_the_same_calls() {
    same_calls("herdr", |stage| Box::new(stage.herdr()));
}

#[test]
fn rex_gets_the_same_calls() {
    same_calls("rex", |stage| Box::new(stage.rex()));
}
