//! Stories: what pefleet looks up, decides, sends and writes while goals get on, and what happens if two act at once.
//! They are like the tests in `outside/`, but the commands and rounds run inside of the test, and the terminal is
//! [`Plain`](crate::plain::Plain). That costs a quarter of the CPU time.
//!
//! What such a test cannot have: the terminal as its subject, what a command prints, its exit code, a signal, the daemon,
//! or two processes that both launch or send. pefleet tells its own launches and errands from those of others by the PID,
//! and here all have the same. Whether a check runs is told by a lock on its file, so a thread can stand in for a second
//! process there, until the check is overdue: then its owner is looked up by the PID too. All that belongs in `outside/`.
//!
//! Each file here has the stories about one subject.

mod adopt;
mod checks;
mod errands;
mod gates;
mod goals;
mod landing;
mod setup;
mod tidy;
mod worktrees;

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use pefleet::commands;
use pefleet::engine::Failure;
use pefleet::settings::Settings;
use serde_json::Value;

use crate::common::{
    Session, Stage, executable, now, read, repository, run_git, script, utc, within, words, write,
};
use crate::plain::plain;

static NEVER: AtomicBool = AtomicBool::new(false);

/// The beginning of an extension that waits until [`Scene::during_check`] lets it go
const WAITS: &str = r#"touch "$PEFLEET_HOME/started"
until [ -e "$PEFLEET_HOME/go" ]; do sleep 0.05; done"#;

/// A queue of its own, with the helpers of `outside/scene.rs` that stories need. Those that are there too have the same names.
struct Scene {
    stage: Stage,
    /// What the story has set. In a lock, because commands also run in other threads.
    set: Mutex<BTreeMap<String, String>>,
}

fn story(play: impl Fn(&Scene)) {
    let scene = Scene {
        stage: Stage::new(),
        set: Mutex::default(),
    };
    scene.run("init");
    play(&scene);
    // A round survives a crash while it handles one goal, and only the log tells.
    assert!(!scene.log().contains("crashed"), "{}", scene.log());
}

impl Scene {
    fn settings(&self) -> Settings {
        // Goals get worktrees once there is a repository.
        let worktree = match self.repo().exists() {
            true => "1",
            false => "0",
        };
        let usual = [
            ("PEFLEET_WORKTREE", worktree),
            ("PEFLEET_MAX_PARALLEL", "2"),
            // `Plain` shows them.
            ("PEFLEET_NOTIFY", ""),
        ];
        let set = self.set.lock().unwrap_or_else(PoisonError::into_inner);
        let set = set.iter().map(|(name, value)| (&**name, &**value));
        let all: Vec<_> = usual.into_iter().chain(set).collect();
        let mut settings = self.stage.settings_for_rounds(&all);
        settings.terminals = plain;
        // The shipped checks in Rust start the program beside it, which `cargo build` makes. A request then names
        // pefleet by this path wherever `PATH` has another one or none, as for an installed pefleet.
        settings.executable = executable();
        // Otherwise `accept` and `tick` would take over Ctrl-C from the program of the tests.
        settings.stop = Some(&NEVER);
        settings
    }

    /// Set a variable for all commands from now on.
    fn set(&self, name: &str, value: &str) {
        let mut set = self.set.lock().unwrap_or_else(PoisonError::into_inner);
        set.insert(name.into(), value.into());
    }

    fn try_run(&self, line: &str) -> Result<(), Failure> {
        commands::run(self.settings(), &words(line))
    }

    /// Run a command that has to succeed. Paths start at the directory of the stage.
    #[track_caller]
    fn run(&self, line: &str) {
        let done = self.try_run(line);
        assert!(done.is_ok(), "pefleet {line}: {done:?}\n{}", self.log());
    }

    /// Run a command that pefleet has to refuse, and give back why.
    #[track_caller]
    fn refused(&self, line: &str) -> String {
        match self.try_run(line) {
            Err(Failure::Told(why) | Failure::Lines(why)) => why,
            other => panic!("pefleet {line}: {other:?}"),
        }
    }

    /// Add a goal with these steps.
    #[track_caller]
    fn add(&self, id: &str, steps: &Value, more: &str) {
        write(&self.stage.dir.join("steps.json"), &steps.to_string());
        self.run(&format!("add {id} A --steps-file steps.json {more}"));
    }

    /// Add a goal with three steps: a design, a gate, and the work
    #[track_caller]
    fn add_gated(&self, id: &str, more: &str) {
        let steps = serde_json::json!([
            {"name": "design", "prompt": "write a design note"},
            {"name": "review", "type": "gate", "note": "check the design"},
            {"name": "impl", "prompt": "implement it"},
        ]);
        write(&self.stage.dir.join("steps.json"), &steps.to_string());
        self.run(&format!(
            "add {id} 'build the search feature' --steps-file steps.json {more}"
        ));
    }

    /// Two rounds, after which a goal whose first step is work and whose second is a gate is at that gate, such as one that
    /// was added with [`Scene::add_gated`]
    #[track_caller]
    fn to_gate(&self, id: &str) {
        self.run("tick");
        self.run("tick");
        assert_eq!(self.status(id), "gate", "{}", self.log());
    }

    /// The token of the last request that the worker of a goal got
    fn token(&self, id: &str) -> String {
        read(&self.stage.stub.join(format!("token.pf-{id}")))
    }

    /// A check of the person's own, in bash
    fn extension(&self, name: &str, text: &str) {
        let path = self.home().join("extensions").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        script(&path, &format!("#!/usr/bin/env bash\n{text}"));
    }

    /// What the worker of a goal does with its next request. See [`crate::plain::Plain`].
    fn behave(&self, id: &str, behavior: &str) {
        self.stage.behave(&format!("pf-{id}"), behavior);
    }

    /// A worker that was left `working` declares its step done.
    #[track_caller]
    fn finish(&self, id: &str) {
        let token = self.token(id);
        assert!(!token.is_empty(), "the worker of {id} has no request");
        let screen = self.stage.stub.join(format!("out/pf-{id}"));
        let screen = OpenOptions::new().append(true).open(screen);
        writeln!(screen.unwrap(), "⏺ PEFLEET_DONE: {id} {token}").unwrap();
        self.stage.agent(&format!("pf-{id}"), "idle 99");
    }

    /// Write a transcript for the worker of a goal, which begins with its request. `go_on` adds what follows. The last
    /// record is so many seconds old, and the others are older by a second each, whatever times they have been given.
    #[track_caller]
    fn transcript(&self, id: &str, age: i64, go_on: impl FnOnce(Session) -> Session) {
        let goal = self.goal(id);
        let (dir, token) = (&goal["workdir"], &goal["token"]);
        let mut session = go_on(Session::new(0, token.as_str().unwrap()));
        for (n, record) in session.0.iter_mut().rev().enumerate() {
            record["timestamp"] = utc(now() - age - n as i64).into();
        }
        let dir = dir.as_str().unwrap();
        let dir = dir.replace(|c: char| !c.is_ascii_alphanumeric(), "-");
        let file = format!("projects/{dir}/{id}.jsonl");
        write(&self.stage.dir.join(file), &session.text());
    }

    /// The last thing that the worker of a goal was asked to do
    #[track_caller]
    fn last_request(&self, id: &str) -> String {
        let screen = read(&self.stage.stub.join(format!("out/pf-{id}")));
        screen.rsplit_once("❯ ").expect("a request").1.into()
    }

    /// How often a text was sent to the worker of a goal
    fn prompts(&self, id: &str) -> usize {
        let call = format!("agent prompt pf-{id} ");
        self.stage.count("calls.log", &call)
    }

    fn home(&self) -> PathBuf {
        self.stage.home()
    }

    /// Where a test can put a repository
    fn repo(&self) -> PathBuf {
        self.stage.dir.join("repo")
    }

    /// Make the repository there. pefleet runs inside of the test, so its own git does not get
    /// [`git_env`](crate::common::git_env), and a machine can have no name for whoever commits. The repository says it.
    #[track_caller]
    fn repository(&self) -> PathBuf {
        let repo = self.repo();
        repository(&repo);
        run_git(&repo, &["config", "user.name", "pefleet-test"]);
        run_git(&repo, &["config", "user.email", "test@example.invalid"]);
        repo
    }

    /// Run git in the repository, and give back what it prints.
    #[track_caller]
    fn git(&self, words: &[&str]) -> String {
        run_git(&self.repo(), words)
    }

    /// The commit that a name stands for in the repository
    #[track_caller]
    fn tip(&self, name: &str) -> String {
        self.git(&["rev-parse", name])
    }

    /// The worktree of a goal
    #[track_caller]
    fn worktree(&self, id: &str) -> PathBuf {
        let goal = self.goal(id);
        let worktree = goal["worktree"].as_str();
        PathBuf::from(worktree.unwrap_or_else(|| panic!("{id} has no worktree\n{}", self.log())))
    }

    /// The directory in which the worker of a goal was started
    #[track_caller]
    fn started_in(&self, id: &str) -> PathBuf {
        let pane = self.goal(id)["pane"].as_str().unwrap().to_owned();
        PathBuf::from(read(&self.stage.stub.join("panes").join(pane)))
    }

    #[track_caller]
    fn goal(&self, id: &str) -> Value {
        let queue: Value = serde_json::from_str(&read(&self.stage.queue())).unwrap();
        let mut goals = queue["goals"].as_array().unwrap().iter();
        goals.find(|goal| goal["id"] == id).unwrap().clone()
    }

    #[track_caller]
    fn status(&self, id: &str) -> String {
        self.goal(id)["status"].as_str().unwrap().into()
    }

    /// The position of the step at which a goal is. It is missing before the first one has ended.
    #[track_caller]
    fn step(&self, id: &str) -> i64 {
        self.goal(id)["step"].as_i64().unwrap_or(0)
    }

    /// How many notifications there were
    fn notices(&self) -> usize {
        read(&self.stage.stub.join("notify.log")).lines().count()
    }

    /// Why a goal is parked
    #[track_caller]
    fn reason(&self, id: &str) -> String {
        assert_eq!(self.status(id), "park", "{}", self.log());
        self.goal(id)["park_reason"].as_str().unwrap().into()
    }

    /// Change the queue as a person could with an editor.
    #[track_caller]
    fn edit_queue(&self, change: impl FnOnce(&mut Value)) {
        let mut queue: Value = serde_json::from_str(&read(&self.stage.queue())).unwrap();
        change(&mut queue);
        write(&self.stage.queue(), &queue.to_string());
    }

    /// Change a goal as a person could with an editor.
    #[track_caller]
    fn edit_goal(&self, id: &str, change: impl FnOnce(&mut Value)) {
        self.edit_queue(|queue| {
            let mut goals = queue["goals"].as_array_mut().unwrap().iter_mut();
            change(goals.find(|goal| goal["id"] == id).unwrap());
        });
    }

    /// Let a time in a goal be so many seconds earlier.
    #[track_caller]
    fn age(&self, id: &str, key: &str, secs: i64) {
        self.edit_goal(id, |goal| {
            let time = &mut goal[key];
            *time = (time.as_i64().unwrap() - secs).into();
        });
    }

    /// Put a verdict into the directory for verdicts, under another name first, as a program has to.
    fn verdict(&self, name: &str, text: &str) {
        let dir = self.home().join("verdicts");
        fs::create_dir_all(&dir).unwrap();
        let writing = dir.join(format!("{name}.tmp"));
        write(&writing, text);
        fs::rename(writing, dir.join(format!("{name}.json"))).unwrap();
    }

    /// A verdict of the program `example-review` for the gate at which a goal is now, with these keys on top
    #[track_caller]
    fn verdict_for(&self, id: &str, verdict: &str, more: Value) -> Value {
        let goal = self.goal(id);
        let gate = &goal["steps"][self.step(id) as usize]["name"];
        let mut verdict = serde_json::json!({"goal": id, "gate": gate, "since": goal["gate_since"],
            "verdict": verdict, "source": "example-review"});
        let more = more.as_object().into_iter().flatten();
        verdict
            .as_object_mut()
            .unwrap()
            .extend(more.map(|(key, value)| (key.clone(), value.clone())));
        verdict
    }

    /// How many verdicts were moved to `applied` or `ignored`
    fn verdicts(&self, place: &str) -> usize {
        let dir = fs::read_dir(self.home().join("verdicts").join(place));
        let names = dir
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.file_name());
        names
            .filter(|name| name.to_string_lossy().ends_with(".json"))
            .count()
    }

    fn log(&self) -> String {
        read(&self.home().join("pefleet.log"))
    }

    /// A check `slow` that waits until [`Scene::during_check`] lets it go, and then ends like this
    fn slow_check(&self, end: &str) {
        self.extension("slow", &format!("{WAITS}\n{end}"));
    }

    /// Run a command, do something else while its check `slow` runs, or another extension that begins with [`WAITS`],
    /// and let it end. Gives what came of the command.
    #[track_caller]
    fn during_check(&self, line: &str, act: impl FnOnce()) -> Result<(), Failure> {
        /// The check also has to end if the test fails meanwhile, or that would wait for ever.
        struct Go(PathBuf);
        impl Drop for Go {
            fn drop(&mut self) {
                write(&self.0, "");
            }
        }
        let (started, go) = (self.home().join("started"), self.home().join("go"));
        for file in [&started, &go] {
            let _ = fs::remove_file(file);
        }
        thread::scope(|scope| {
            let command = scope.spawn(|| self.try_run(line));
            let go = Go(go);
            let runs = within(Duration::from_secs(30), || started.exists());
            assert!(runs, "the check did not start\n{}", self.log());
            act();
            drop(go);
            command.join().unwrap()
        })
    }
}
