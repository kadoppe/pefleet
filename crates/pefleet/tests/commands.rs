//! The commands do the same as those of `pefleet.sh`: each case runs with both on stages that are alike. This
//! goes away together with that. What differs on purpose is at the end.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use common::{Stage, Version, read, repository, run_git, write};
use serde_json::{Value, json};

const BACKENDS: [&str; 2] = ["herdr", "rex"];

fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    since.as_secs() as i64
}

/// Write the directory of the stage as DIR, times of the last minutes as NOW, and commits as COMMIT.
fn plain(stage: &Stage, text: &str) -> String {
    let text = text.replace(&*stage.dir.to_string_lossy(), "DIR");
    let mut plain = String::new();
    for word in text.split_inclusive(|c: char| !c.is_ascii_alphanumeric()) {
        let end = word.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
        let recent = |time: i64| (now() - 300..=now()).contains(&time);
        if end.len() == 40 && end.bytes().all(|b| b.is_ascii_hexdigit()) {
            plain += &word.replace(end, "COMMIT");
        } else if end.parse().is_ok_and(recent) {
            plain += &word.replace(end, "NOW");
        } else {
            plain += word;
        }
    }
    let lines = plain.split_inclusive('\n').map(|line| {
        let shape: String = line.chars().take(20).map(digit_as_0).collect();
        if shape == "0000-00-00 00:00:00 " {
            format!("TIME {}", &line[20..])
        } else {
            line.into()
        }
    });
    lines.collect()
}

fn digit_as_0(c: char) -> char {
    if c.is_ascii_digit() { '0' } else { c }
}

/// Every file below a directory, with its content
fn files(stage: &Stage, dir: &Path, found: &mut BTreeMap<String, String>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.insert(plain(stage, &format!("{}/", path.display())), String::new());
            files(stage, &path, found);
        } else {
            found.insert(
                plain(stage, &path.to_string_lossy()),
                plain(stage, &read(&path)),
            );
        }
    }
}

#[derive(Debug, PartialEq)]
struct Outcome {
    code: Option<i32>,
    out: String,
    err: String,
    files: BTreeMap<String, String>,
    notes: String,
}

/// Run a command in `repo`, or in the top of the stage without one.
fn run(stage: &Stage, version: Version, backend: &str, words: &[&str], input: &str) -> Outcome {
    let mut command = stage.command(version.path(), backend);
    let repo = stage.dir.join("repo");
    if repo.exists() {
        command.current_dir(&repo).env("PWD", &repo);
    }
    let words: Vec<String> = words
        .iter()
        .map(|word| word.replace("DIR", &stage.dir.to_string_lossy()))
        .collect();
    command.args(&words);
    outcome(stage, command, input)
}

fn outcome(stage: &Stage, mut command: Command, input: &str) -> Outcome {
    let command = command.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = command.stderr(Stdio::piped()).spawn().unwrap();
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    let output = child.wait_with_output().unwrap();
    let mut found = BTreeMap::new();
    files(stage, &stage.home(), &mut found);
    Outcome {
        code: output.status.code(),
        out: plain(stage, &String::from_utf8(output.stdout).unwrap()),
        err: plain(stage, &String::from_utf8(output.stderr).unwrap()),
        files: found,
        notes: plain(stage, &read(&stage.stub.join("notify.log"))),
    }
}

/// Prepare two stages alike, and run the commands on both, one after the other. Returns what the last one
/// printed, so that a test can make sure that it compares the right thing.
fn same(backend: &str, prepare: impl Fn(&Stage), commands: &[&[&str]]) -> String {
    same_except(backend, prepare, commands, None)
}

/// As `same`, but the standard output of the command `except` may differ.
fn same_except(
    backend: &str,
    prepare: impl Fn(&Stage),
    commands: &[&[&str]],
    except: Option<&str>,
) -> String {
    let stages = [Version::Bash, Version::Rust].map(|version| {
        let stage = Stage::new();
        prepare(&stage);
        (version, stage)
    });
    let mut last = String::new();
    for words in commands {
        let [mut bash, rust] = [0, 1].map(|i| {
            let (version, stage) = &stages[i];
            run(stage, *version, backend, words, "Fix it\n- and this\n\n")
        });
        if except.is_some_and(|except| words[0] == except) {
            bash.out.clone_from(&rust.out);
        }
        assert_eq!(rust, bash, "{backend}: {words:?}");
        last = rust.out + &rust.err;
    }
    last
}

fn put(stage: &Stage, goals: &Value) {
    let queue = json!({"version": 1, "goals": goals});
    let text = serde_json::to_string_pretty(&queue).unwrap() + "\n";
    write(&stage.queue(), &text);
}

/// An agent that the terminal knows, whatever the terminal is
fn worker(stage: &Stage, name: &str, pane: &str) {
    stage.agent(name, "idle 1");
    write(&stage.stub.join("blocks").join(pane), name);
    write(&stage.stub.join("pane").join(name), pane);
}

// --- Looking at queues ------------------------------------------------------------

/// The commands that only look
const LOOKING: &[&[&str]] = &[&["gates"], &["check"], &["next"], &["list"]];

/// Compare the commands that only look. Returns the output of `list`.
fn look(backend: &str, goals: &Value, prepare: impl Fn(&Stage)) -> String {
    let prepare = |stage: &Stage| {
        put(stage, goals);
        prepare(stage);
    };
    same(backend, prepare, LOOKING)
}

fn nothing(_: &Stage) {}

#[test]
fn an_empty_queue() {
    look("herdr", &json!([]), nothing);
}

#[test]
fn dependencies_and_resources() {
    let goals = json!([
        {"id": "a", "prompt": "x", "status": "done"},
        {"id": "b", "prompt": "x", "status": "launching", "resources": ["\u{ff24}\u{ff22}"], "done_when": {"artifacts": ["x"]}},
        {"id": "c", "prompt": "x", "status": "pending", "after": ["a", "b"], "resources": ["\u{ff24}\u{ff22}", "x"]},
        {"id": "d", "prompt": "x", "status": "pending", "after": ["a"]},
        {"id": "e", "status": "waiting", "prompt": "x", "step": 1, "reserved": true, "steps": [
            {"name": "one", "prompt": "x"}, {"name": "two", "prompt": "x", "resources": ["y"]}]},
        {"id": "f", "prompt": "x", "status": "pending", "after": ["e@two", "e@one"], "resources": ["y"]},
        {"id": "g", "prompt": "x", "status": "waiting", "feedback": [
            {"step": "main", "from": "gate", "text": "no"}]}
    ]);
    let list = look("herdr", &goals, nothing);
    assert!(list.contains("after:b,res:\u{ff24}\u{ff22}"), "{list}");
}

fn gate(id: &str, more: Value) -> Value {
    let mut goal = json!({
        "id": id, "prompt": "x", "status": "gate", "step": 1, "gate_since": 1_700_000_000, "workdir": "/w",
        "pane": format!("block:{id}"), "branch": format!("pefleet/{id}"),
        "steps": [{"name": "work", "prompt": "x", "resources": ["r"]}, {"name": "review", "type": "gate"}]
    });
    for (key, value) in more.as_object().unwrap() {
        if key == "gate" {
            for (key, value) in value.as_object().unwrap() {
                goal["steps"][1][key] = value.clone();
            }
        } else {
            goal[key] = value.clone();
        }
    }
    goal
}

#[test]
fn gates_with_everything_that_they_can_show() {
    let goals = json!([
        gate("plain", json!({})),
        gate("held", json!({
            "gate": {"hold": true, "note": "look at\tthe \\ and\nthe rest"},
            "reached": {"review": {"at": 1, "commit": "abc"}}, "worktree": "/w",
            "warnings": [{"step": "work", "check": "b"}, {"step": "work", "check": "a/b"}, {"step": "x", "check": "b"}]
        })),
        {"id": "later", "prompt": "x", "status": "pending", "resources": ["r"]}
    ]);
    let list = look("herdr", &goals, nothing);
    assert!(list.contains("(holding resources)"), "{list}");
}

#[test]
fn watched_goals() {
    let watch = json!({"watch": ["github/ci"], "watch_checks": ["github/pr"]});
    let goals = json!([
        gate(
            "there",
            json!({"gate": watch, "watching": {
            "github/ci": {"note": "cannot tell ", "told": ["person"]}, "other": {"told": []}}})
        ),
        gate(
            "gone",
            json!({"gate": watch, "status": "done", "done_at": 5, "warnings": [{"step": "work", "check": "a"}]})
        ),
        gate(
            "errand",
            json!({"gate": watch, "token": "0a1b", "started_at": now() - 5430, "errand": {
            "key": "k", "watcher": "github/ci", "text": format!("\n  \n{}\nmore", "long ".repeat(30)),
            "at": 5, "sent_at": 6}})
        ),
        gate(
            "other",
            json!({"gate": watch, "errand": {
            "key": "k", "watcher": "github/ci", "text": "fix", "at": 5, "sent_at": null}})
        ),
        gate("queued", json!({"gate": watch, "errand_wait": true})),
        gate(
            "cleaned",
            json!({"gate": watch, "status": "done", "workdir": null})
        )
    ]);
    for backend in BACKENDS {
        let list = look(backend, &goals, |stage| {
            worker(stage, "pf-there", "block:there");
            worker(stage, "pf-queued", "block:queued");
        });
        assert!(list.contains("an errand waits for limit,res:r"), "{list}");
        assert_eq!(list.matches("not watched").count(), 1, "{list}");
    }
}

#[test]
fn running_goals_and_their_silence() {
    let running = |id: &str, more: Value| {
        let mut goal = json!({"id": id, "prompt": "x", "status": "running", "token": format!("{id}0a"),
            "cwd": "/somewhere", "started_at": now() - 9030});
        goal.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        goal
    };
    let goals = json!([
        running("a", json!({})),
        running("b", json!({"command_wait": "Bash"})),
        running(
            "c",
            json!({"command_wait": "Bash", "nudged_at": now() - 5430})
        ),
        running(
            "d",
            json!({"command_wait": "in the background", "nudged_at": now() - 5430})
        ),
        running("none", json!({"cwd": "/elsewhere"})),
        running(
            "e",
            json!({"cwd": null, "workdir": "/somewhere", "token": null})
        ),
        running("f", json!({"cwd": null, "token": "f0a"}))
    ]);
    let list = look("herdr", &goals, |stage| {
        // So long that the list shows no seconds: the two versions run one after the other.
        let limits = "PEFLEET_STALL_SECS=7200 PEFLEET_IDLE_GRACE_SECS=3600\n";
        write(&stage.home().join("pefleet.conf"), limits);
        for id in ["a", "b", "c", "d"] {
            let record =
                json!({"timestamp": "2020-01-01T00:00:00.000Z", "text": format!("`{id}0a`")});
            let file = stage.dir.join(format!("projects/-somewhere/{id}.jsonl"));
            write(&file, &format!("{record}\n"));
        }
    });
    let waits = list.matches("waiting for a command").count();
    assert_eq!((waits, list.matches("1h30m").count()), (2, 2), "{list}");
}

#[test]
fn parked_goals() {
    let goals = json!([
        {"id": "a", "prompt": "x", "status": "park", "park_reason": "why\nnot", "resources": ["r"]},
        {"id": "b", "prompt": "x", "status": "park", "park_reason": "why", "done_ready_at": 5},
        {"id": "c", "prompt": "x", "status": "park"},
        {"id": "d", "prompt": "x", "status": "pending", "resources": ["r"]}
    ]);
    look("herdr", &goals, nothing);
}

#[test]
fn queues_with_problems() {
    let goals = json!([
        {"id": "a", "prompt": "x", "after": ["b", "a"], "backend": "tmux"},
        {"id": "A b", "prompt": "x", "status": "odd", "copy": ["/x", "../y"]},
        {"id": "a", "prompt": "x", "status": "pending", "setup": 5}
    ]);
    // The first goal has no status, so `list` has an empty cell. `pefleet.sh` lines up the table with `column`:
    // that of macOS drops an empty cell and moves the rest of the row to the left, that of Linux keeps its
    // place. The Rust version does it as on macOS on every system, so only there the tables are the same.
    let except = (!cfg!(target_os = "macos")).then_some("list");
    let list = same_except("herdr", |stage| put(stage, &goals), LOOKING, except);
    assert!(list.contains("\na    -        -     -      -\n"), "{list}");
    let goals = json!([
        {"id": "a", "prompt": "x", "status": "pending", "cwd": "/r", "branch": "same"},
        {"id": "b", "prompt": "x", "status": "pending", "cwd": "/r", "branch": "same", "steps": [
            {"name": "one", "prompt_file": "none.md", "checks": ["no/check", {"run": "github/pr"}]},
            {"name": "two", "type": "gate", "watch": ["mine"], "watch_checks": [{"run": "/no/such"}]},
            {"name": "three", "prompt_file": "own.md"}]}
    ]);
    let files = |stage: &Stage| write(&stage.home().join("prompts/own.md"), "x");
    look("herdr", &goals, files);
}

// --- Changing the queue -----------------------------------------------------------

#[test]
fn init_creates_a_queue_once() {
    same("herdr", nothing, &[&["list"], &["init"], &["init"]]);
}

#[test]
fn add_takes_the_same_options() {
    let prepare = |stage: &Stage| {
        put(stage, &json!([]));
        write(
            &stage.dir.join("steps.json"),
            r#"[{"name": "one", "prompt": "x"}]"#,
        );
        write(&stage.dir.join("broken.json"), "[");
        write(&stage.dir.join("null.json"), "null");
        write(
            &stage.home().join("pipelines/lost.json"),
            r#"[{"name": "one", "prompt_file": "lost.md"}]"#,
        );
    };
    let steps = "DIR/steps.json";
    let words: &[&[&str]] = &[
        &["add", "a", "Do it\nwell & \"fully\" é\n"],
        &[
            "add",
            "b",
            "x",
            "--resources",
            "db,,x",
            "--after",
            "a,",
            "--timeout-min",
            "45",
            "--cwd",
            "sub",
            "--base",
            "main",
            "--backend",
            "rex",
            "--branch",
            "topic/b",
            "--agent-args",
            "--model opus",
            "--artifact",
            "{{state}}/x",
            "--artifact",
            "y",
            "--copy",
            ".env",
            "--setup",
            "make",
            "--steps-file",
            steps,
        ],
        &[
            "add",
            "c",
            "x",
            "--pipeline",
            "overnight",
            "--setup",
            "",
            "--after",
            "b",
        ],
        &[
            "add",
            "d",
            "x",
            "--steps-file",
            "DIR/null.json",
            "--timeout-min",
            "null",
            "--base",
            "",
        ],
        &["add", "a", "x"],
        &["add", "e", "x", "--after", "nobody", "--backend", "tmux"],
        &["add", "f", "x", "--branch", "topic/b", "--cwd", "sub"],
        &["add", "g", "x", "--pipeline", "lost"],
        &["add", "g", "x", "--pipeline", "nothing"],
        &["add", "g", "x", "--pipeline", "../x"],
        &["add", "g", "x", "--steps-file", "DIR/broken.json"],
        &[
            "add",
            "g",
            "x",
            "--steps-file",
            steps,
            "--pipeline",
            "quick",
        ],
        &["add", "g", "x", "--nope"],
        &["add", "g", ""],
        &["add", "-x", "x"],
        &["add"],
    ];
    same("herdr", prepare, words);
}

#[test]
fn a_goal_gets_the_directory_under_the_name_of_the_shell() {
    let [bash, rust] = [Version::Bash, Version::Rust].map(|version| {
        let stage = Stage::new();
        put(&stage, &json!([]));
        fs::create_dir(stage.dir.join("real")).unwrap();
        symlink("real", stage.dir.join("link")).unwrap();
        let link = stage.dir.join("link");
        let mut command = stage.command(version.path(), "herdr");
        command
            .args(["add", "a", "x"])
            .current_dir(&link)
            .env("PWD", &link);
        outcome(&stage, command, "")
    });
    assert_eq!(rust, bash);
    assert!(rust.files["DIR/home/queue.json"].contains("DIR/link"));
}

fn at_gates(stage: &Stage) {
    let repo = stage.dir.join("repo");
    repository(&repo);
    run_git(&repo, &["branch", "pefleet/a"]);
    let steps = json!([
        {"name": "one", "prompt": "x"}, {"name": "two", "prompt": "x"}, {"name": "first", "type": "gate", "note": "look"},
        {"name": "second", "type": "gate"}, {"name": "three", "prompt": "x"}, {"name": "last", "type": "gate"}
    ]);
    let goal = |id: &str, step: i64, more: Value| {
        let mut goal = json!({"id": id, "prompt": "x", "status": "gate", "step": step, "steps": steps,
            "gate_since": 5, "branch": "pefleet/a", "repo": repo, "watching": {"w": {"note": "n"}}});
        goal.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        goal
    };
    let errand = json!({"key": "k", "watcher": "w", "text": "t", "at": 5, "sent_at": 6});
    put(
        stage,
        &json!([
            goal("a", 2, json!({"warnings": [{"step": "two", "check": "c"}]})),
            goal("b", 5, json!({"branch": "pefleet/none"})),
            goal("c", 2, json!({"errand": errand, "errands": [{"key": "k"}]})),
            goal("d", 4, json!({"status": "park", "park_reason": "why"})),
            goal("e", 0, json!({"status": "park"})),
            goal(
                "f",
                4,
                json!({"status": "running", "attempts": {"three": 2}})
            ),
            goal("g", 3, json!({"worktree": "/w"}))
        ]),
    );
}

#[test]
fn approving_and_rejecting() {
    let words: &[&[&str]] = &[
        &["approve", "a"],
        &["approve", "a"],
        &["approve", "a"],
        &["approve", "b"],
        &["approve", "c"],
        &["approve", "nobody"],
        &["reject", "c", "Not yet\n", "--to", "one"],
        &["reject", "d", "-"],
        &["reject", "g", "x", "--to", "three"],
        &["reject", "g", "x", "--to", "first"],
        &["reject", "g", "x", "--to", ""],
        &["reject", "e", "x"],
        &["reject", "f", "x"],
        &["reject", "nobody", "x"],
        &["reject", "g", "x", "--nope"],
        &["reject", "g"],
    ];
    for backend in BACKENDS {
        same(backend, at_gates, words);
    }
}

#[test]
fn setting_and_removing() {
    let prepare = |stage: &Stage| {
        at_gates(stage);
        write(&stage.home().join("goals/g/design.md"), "x");
        write(&stage.home().join("goals/f/design.md"), "x");
    };
    let words: &[&[&str]] = &[
        &["rm", "f"],
        &["rm", "c"],
        &["rm", "g"],
        &["rm", "nobody"],
        &["done", "f"],
        &["done", "c"],
        &["reset", "f"],
        &["reset", "nobody"],
        &["rm", "f"],
    ];
    same("herdr", prepare, words);
}

#[test]
fn an_agent_that_was_taken_over_stays() {
    let prepare = |stage: &Stage| {
        let goal = |id: &str, agent: Value| {
            worker(stage, &format!("pf-{id}"), &format!("block:{id}"));
            json!({"id": id, "prompt": "x", "status": "done", "pane": format!("block:{id}"), "adopted": {"agent": agent}})
        };
        let mut moved = goal("moved", json!({"name": "old"}));
        moved["workspace"] = "w1".into();
        let goals = json!([
            goal("named", json!({"name": "old"})),
            goal("other", json!({"name": null})),
            goal("gone", json!({"name": "old"})),
            moved
        ]);
        stage.end_agent("pf-gone");
        put(stage, &goals);
    };
    for backend in BACKENDS {
        let words: &[&[&str]] = &[
            &["rm", "gone"],
            &["rm", "moved"],
            &["rm", "other"],
            &["rm", "named"],
        ];
        let last = same(backend, prepare, words);
        assert!(
            last.ends_with("herdr agent rename pf-named old\n"),
            "{last}"
        );
    }
}

#[test]
fn stop_ends_the_daemon() {
    let [bash, rust] = [Version::Bash, Version::Rust].map(|version| {
        let stage = Stage::new();
        let none = run(&stage, version, "herdr", &["stop"], "");
        let mut daemon = Command::new("sleep").arg("60").spawn().unwrap();
        let pid = daemon.id().to_string();
        write(&stage.home().join("daemon.pid"), &format!("{pid}\n"));
        let mut stopped = run(&stage, version, "herdr", &["stop"], "");
        assert!(!daemon.wait().unwrap().success());
        stopped.out = stopped.out.replace(&pid, "PID");
        stopped.files.clear();
        let after = run(&stage, version, "herdr", &["stop"], "");
        (none, stopped, (after.code, after.out))
    });
    assert_eq!(rust, bash);
    assert!(rust.1.out.starts_with("Stopped the daemon (PID PID)"));
}

#[test]
fn the_help_and_unknown_commands() {
    let words: &[&[&str]] = &[
        &[],
        &["help"],
        &[""],
        &["-h"],
        &["nonsense"],
        &["ls"],
        &["add", "a", "x"],
    ];
    same("herdr", nothing, words);
}

#[test]
fn the_file_with_settings_counts_for_every_command() {
    let prepare = |stage: &Stage| {
        write(
            &stage.home().join("pefleet.conf"),
            "PEFLEET_QUEUE=\"$PEFLEET_HOME/mine.json\"\nPEFLEET_LOG=$PEFLEET_HOME/a/b.log\n",
        );
    };
    same(
        "rex",
        prepare,
        &[&["init"], &["add", "a", "x"], &["done", "a"], &["list"]],
    );
    let prepare =
        |stage: &Stage| write(&stage.home().join("pefleet.conf"), "PEFLEET_BACKEND=tmux\n");
    same("herdr", prepare, &[&["help"]]);
    let prepare =
        |stage: &Stage| write(&stage.home().join("pefleet.conf"), "echo no >&2\nexit 3\n");
    same("herdr", prepare, &[&["help"]]);
}

#[test]
fn clean_goes_on_after_a_worktree_that_has_to_stay() {
    let done = |id: &str, worktree: &str| {
        json!({"id": id, "prompt": "x", "status": "done", "branch": format!("pefleet/{id}"), "repo": "REPO",
            "worktree": worktree, "workspace": "w9", "workdir": worktree})
    };
    let prepare = |stage: &Stage| {
        let repo = stage.dir.join("repo");
        repository(&repo);
        for id in ["a", "b", "c"] {
            let (branch, place) = (format!("pefleet/{id}"), stage.dir.join(id));
            let place = place.to_str().unwrap();
            run_git(&repo, &["worktree", "add", "-q", "-b", &branch, place]);
        }
        write(&stage.dir.join("a/draft"), "");
        let mut goals = json!([
            done("a", "DIR/a"), done("b", "DIR/b"), done("c", "DIR/c"),
            {"id": "none", "prompt": "x", "status": "done"},
            {"id": "busy", "prompt": "x", "status": "running", "token": "0a", "worktree": "/w"}
        ]);
        goals[2]["adopted"] = json!({"at": 5, "old_name": "mine"});
        let dir = stage.dir.to_str().unwrap();
        let goals = goals.to_string().replace("REPO", "DIR/repo");
        put(
            stage,
            &serde_json::from_str(&goals.replace("DIR", dir)).unwrap(),
        );
    };
    let commands: &[&[&str]] = &[
        &["clean", "busy", "none", "nobody", "b"],
        &["clean"],
        &["clean"],
    ];
    let last = same("herdr", prepare, commands);
    assert!(last.contains("a: worktree kept ("), "{last}");
}

#[test]
fn continue_and_accept_are_refused() {
    let goals = json!([
        {"id": "a", "prompt": "x", "status": "pending"},
        {"id": "b", "prompt": "x", "status": "park", "park_reason": "why", "token": "0a", "prompted_step": 0},
        {"id": "c", "prompt": "x", "status": "park", "park_reason": "why"}
    ]);
    let commands: &[&[&str]] = &[
        &["continue", "nobody"],
        &["continue", "a", "go on"],
        &["accept", "nobody"],
        &["accept", "a"],
        &["accept", "b"],
        &["accept", "c"],
    ];
    let last = same("herdr", |stage| put(stage, &goals), commands);
    assert!(
        last.contains("the worker has not been given this step"),
        "{last}"
    );
}

// --- What differs from pefleet.sh on purpose --------------------------------------

fn rust(stage: &Stage, words: &[&str]) -> (Option<i32>, String) {
    let outcome = run(stage, Version::Rust, "herdr", words, "");
    (outcome.code, outcome.out + &outcome.err)
}

#[test]
fn mistakes_in_the_arguments_are_explained() {
    let stage = Stage::new();
    put(
        &stage,
        &json!([{"id": "a", "prompt": "x", "status": "gate"}]),
    );
    let before = read(&stage.queue());
    for (words, why) in [
        (&["approve"][..], "usage: approve <id>"),
        (&["rm", ""], "usage: rm <id>"),
        (&["done"], "an ID is required"),
        (
            &["add", "b", "x", "--after"],
            "unknown option, or one without a value: --after",
        ),
        (
            &["reject", "a", "x", "--to"],
            "unknown option, or one without a value: --to",
        ),
        (
            &["add", "b", "x", "--timeout-min", "soon"],
            "cannot parse the arguments",
        ),
        // Decided with the kernel: a limit that nobody can calculate with does not get into the queue.
        (
            &["add", "b", "x", "--timeout-min", "\"soon\""],
            "cannot read queue.json: b: timeout_min: not a number",
        ),
        (&["reject", "a", "-"], "the feedback is empty"),
    ] {
        assert_eq!(rust(&stage, words), (Some(1), format!("pefleet: {why}\n")));
    }
    assert_eq!(read(&stage.queue()), before);
}

#[test]
fn a_queue_that_cannot_be_read_stops_every_command() {
    let stage = Stage::new();
    for text in ["{", "", r#"{"goals": 5}"#] {
        write(&stage.queue(), text);
        for words in [
            &["list"][..],
            &["check"],
            &["next"],
            &["gates"],
            &["add", "a", "x"],
            &["approve", "a"],
            &["reject", "a", "x"],
            &["done", "a"],
            &["rm", "a"],
            &["continue", "a"],
            &["accept", "a"],
            &["clean"],
            &["tick"],
            &["run"],
        ] {
            let (code, said) = rust(&stage, words);
            assert_eq!(code, Some(1), "{words:?}");
            assert!(
                said.starts_with("pefleet: cannot read queue.json: "),
                "{words:?}: {said}"
            );
        }
        assert_eq!(read(&stage.queue()), text);
    }
    assert!(!stage.home().join("queue.json.lock").exists());
}

#[test]
fn a_reader_that_goes_away_does_no_harm() {
    let stage = Stage::new();
    put(&stage, &json!([]));
    let mut command = stage.command("bash", "herdr");
    command.args(["-c", "\"$0\" help | true; echo ${PIPESTATUS[0]}"]);
    command.arg(Version::Rust.path());
    let outcome = outcome(&stage, command, "");
    assert_eq!((outcome.out, outcome.err), ("0\n".into(), String::new()));
}

#[test]
fn a_goal_with_an_odd_id_does_not_lead_out_of_its_directory() {
    let stage = Stage::new();
    put(
        &stage,
        &json!([{"id": "..", "prompt": "x", "status": "done"}]),
    );
    write(&stage.home().join("goals/a/design.md"), "x");
    assert_eq!(rust(&stage, &["rm", ".."]).0, Some(0));
    assert!(stage.home().join("goals/a/design.md").exists());
    assert!(stage.queue().exists());
}

#[test]
fn check_reports_what_stops_the_other_commands() {
    let stage = Stage::new();
    let goals = json!([
        {"id": "a", "prompt": "x", "status": "gate"}, {"id": "b", "prompt": "x", "timeout_min": "1h"}
    ]);
    put(&stage, &goals);
    let why = "pefleet: cannot read queue.json: b: timeout_min: not a number\n";
    assert_eq!(rust(&stage, &["check"]), (Some(1), why.into()));
    assert_eq!(rust(&stage, &["approve", "a"]), (Some(1), why.into()));
}

#[test]
fn a_byte_order_mark_is_ignored() {
    let stage = Stage::new();
    write(&stage.queue(), "\u{feff}{\"goals\": []}");
    assert_eq!(rust(&stage, &["check"]), (Some(0), "OK\n".into()));
}
