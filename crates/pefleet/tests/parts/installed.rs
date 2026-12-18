//! What an installed pefleet has to do: say its version, and go on when an upgrade removes its files.

use crate::common;

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::thread::sleep;
use std::time::{Duration, Instant};

use common::{Stage, executable, read, root, script, write};
use serde_json::{Value, json};

#[test]
fn the_version_and_the_help_do_not_need_the_settings() {
    let stage = Stage::new();
    write(&stage.home().join("pefleet.conf"), "exit 3");
    let mut command = stage.command(executable(), "herdr");
    let output = command.arg("--version").output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let expected = format!("pefleet {}\n", env!("CARGO_PKG_VERSION"));
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
    let mut command = stage.command(executable(), "herdr");
    let output = command.arg("help").output().unwrap();
    assert!(output.status.success(), "{output:?}");
}

/// A stage with versions of pefleet, installed as Homebrew does it
struct Cellar(Stage);

impl Cellar {
    fn new() -> Self {
        let cellar = Cellar(Stage::new());
        cellar.install("1");
        cellar.run(&["init"]);
        cellar
    }

    fn keg(&self, version: &str) -> PathBuf {
        self.0.dir.join("cellar").join(version)
    }

    /// Put the executable and its files into a directory of their own, and let the link lead there. The pipeline
    /// `trial` has one step, and that and its request name the version. Its check is one of those that are written in Rust:
    /// a small file, the shipped `start`, and something that stands for the program.
    fn install(&self, version: &str) {
        let files = self.keg(version).join("libexec");
        fs::create_dir_all(files.join("extensions")).unwrap();
        // Another process copies it, for the same reason as in `script`.
        let mut copy = Command::new("cp");
        let copied = copy.arg(executable()).arg(&files).status();
        assert!(copied.unwrap().success());
        let name = format!("of-{version}");
        let step = json!([{"name": name, "prompt_file": "trial.md", "checks": ["trial"]}]);
        write(&files.join("pipelines/trial.json"), &step.to_string());
        let request = format!("the request of version {version}");
        write(&files.join("prompts/trial.md"), &request);
        let checked = self.0.dir.join("checked").display().to_string();
        let shipped = root().join("extensions");
        let text = read(&shipped.join("github/conflicts"));
        let small = text.replace("github/conflicts", "trial");
        script(&files.join("extensions/trial"), &small);
        let start = read(&shipped.join("start"));
        script(&files.join("extensions/start"), &start);
        let program = files.join("extensions/pefleet-extensions");
        script(
            &program,
            &format!(
                "#!/bin/bash\necho \"$1 $PEFLEET_GOAL_ID {version} $PEFLEET_DIR\" >> '{checked}'"
            ),
        );
        for path in [
            "pipelines/trial.json",
            "prompts/trial.md",
            "extensions/trial",
            "extensions/start",
            "extensions/pefleet-extensions",
        ] {
            let mut mode = fs::metadata(files.join(path)).unwrap().permissions();
            mode.set_readonly(true);
            fs::set_permissions(files.join(path), mode).unwrap();
        }
        let _ = fs::remove_file(self.link());
        symlink(files.join("pefleet"), self.link()).unwrap();
    }

    fn link(&self) -> PathBuf {
        self.0.dir.join("pefleet")
    }

    fn command(&self, words: &[&str]) -> Command {
        let mut command = self.0.command(self.link(), "herdr");
        command.args(words).envs([
            ("PEFLEET_WORKTREE", "0"),
            ("PEFLEET_TICK_SECS", "0.2"),
            ("PEFLEET_VERIFY_SECS", "1"),
            ("PEFLEET_IDLE_GRACE_SECS", "0"),
        ]);
        command
    }

    fn run(&self, words: &[&str]) {
        let output = self.command(words).output().unwrap();
        assert!(output.status.success(), "{words:?}: {output:?}");
    }

    fn daemon(&self) -> Daemon {
        Daemon(self.command(&["run"]).spawn().unwrap())
    }

    /// Add a goal with the pipeline, and give back the name of its step.
    fn add(&self, id: &str, more: &[&str]) -> String {
        self.run(&[&["add", id, "do it", "--pipeline", "trial"], more].concat());
        self.goal(id)["steps"][0]["name"].as_str().unwrap().into()
    }

    fn goal(&self, id: &str) -> Value {
        let queue: Value = serde_json::from_str(&read(&self.0.queue())).unwrap();
        let goals = queue["goals"].as_array().unwrap();
        goals.iter().find(|goal| goal["id"] == id).unwrap().clone()
    }

    fn screen(&self, id: &str) -> PathBuf {
        self.0.stub.join(format!("out/pf-{id}"))
    }

    fn log(&self) -> String {
        read(&self.0.home().join("pefleet.log"))
    }

    fn wait_until(&self, what: &str, mut holds: impl FnMut() -> bool) {
        let start = Instant::now();
        while !holds() {
            let late = start.elapsed() > Duration::from_secs(30);
            assert!(!late, "{what}: {}", self.log());
            sleep(Duration::from_millis(20));
        }
    }
}

/// It does not outlive a test that fails.
struct Daemon(Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_daemon_and_new_commands_go_on_with_its_files() {
    let s = Cellar::new();
    s.0.behave("pf-a", "working");
    assert_eq!(s.add("a", &[]), "of-1");
    s.add("b", &["--after", "a"]);
    let mut daemon = s.daemon();
    s.wait_until("a runs", || s.goal("a")["status"] == "running");

    fs::remove_dir_all(s.keg("1")).unwrap();
    s.install("2");
    s.run(&["check"]);
    assert_eq!(s.add("c", &["--after", "b"]), "of-1");

    let token = read(&s.0.stub.join("token.pf-a"));
    let screen = read(&s.screen("a")) + &format!("⏺ PEFLEET_DONE: a {token}");
    write(&s.screen("a"), &screen);
    s.0.agent("pf-a", "idle 99");
    let mut end = None;
    s.wait_until("the daemon ends", || {
        end = daemon.0.try_wait().unwrap();
        end.is_some()
    });
    assert!(end.unwrap().success(), "{}", s.log());
    for id in ["a", "b", "c"] {
        assert_eq!(s.goal(id)["status"], "done", "{id}: {}", s.log());
        let screen = read(&s.screen(id));
        assert!(screen.contains("the request of version 1"), "{screen}");
    }
    let kept = s.0.home().join("shipped").join(daemon.0.id().to_string());
    let kept = kept.display();
    let checked = read(&s.0.dir.join("checked"));
    let expected = format!("trial a 1 {kept}\ntrial b 1 {kept}\ntrial c 1 {kept}\n");
    assert_eq!(checked, expected);

    // The daemon is gone, so nothing holds a command back.
    assert_eq!(s.add("d", &[]), "of-2");
}

#[test]
fn a_copy_without_its_daemon_does_not_count() {
    let s = Cellar::new();
    let mut gone = Command::new("true").spawn().unwrap();
    gone.wait().unwrap();
    let gone = gone.id().to_string();
    let copies = s.0.home().join("shipped");
    let old = json!([{"name": "old", "prompt": "x"}]).to_string();
    write(&copies.join(&gone).join("pipelines/trial.json"), &old);
    let pid = s.0.home().join("daemon.pid");
    write(&pid, &gone);
    assert_eq!(s.add("a", &[]), "of-1");
    // Another daemon runs, one that has no copy.
    write(&pid, &std::process::id().to_string());
    assert_eq!(s.add("b", &[]), "of-1");

    // `run` removes the old copy, but neither what a person keeps there nor the copy of a process that lives.
    let alive = std::process::id().to_string();
    write(&copies.join(&alive).join("x"), "");
    write(&copies.join("note"), "mine");
    // An editor marks a file that it has changed with a link to nowhere.
    let prompts = s.keg("1").join("libexec/prompts");
    symlink("me@here.1", prompts.join(".#trial.md")).unwrap();
    write(&pid, &gone);
    let mut daemon = s.daemon();
    s.wait_until("the daemon ends", || daemon.0.try_wait().unwrap().is_some());
    assert_eq!(s.goal("b")["status"], "done", "{}", s.log());
    let mut expected = [daemon.0.id().to_string(), alive, "note".into()];
    expected.sort();
    assert_eq!(names(&copies), expected);
}

fn names(dir: &Path) -> Vec<String> {
    let entries = fs::read_dir(dir).unwrap();
    let names = entries.map(|entry| entry.unwrap().file_name());
    let mut names: Vec<_> = names.map(|name| name.into_string().unwrap()).collect();
    names.sort();
    names
}

/// A pipeline of the person's own that names a shipped one as its base gets the steps of the version that is installed,
/// and is refused once that version no longer has what it changes.
#[test]
fn a_pipeline_on_top_of_a_shipped_one_gets_the_steps_of_the_new_version() {
    let s = Cellar::new();
    let mine = s.0.home().join("pipelines/mine.json");
    let change = json!({"base": "trial", "change": {"of-1": {"timeout_min": 5}}});
    write(&mine, &change.to_string());
    s.run(&["add", "a", "do it", "--pipeline", "mine"]);
    let steps = &s.goal("a")["steps"];
    assert_eq!(steps[0]["name"], "of-1", "{steps}");
    assert_eq!(steps[0]["timeout_min"], 5, "{steps}");
    assert_eq!(steps[0]["checks"], json!(["trial"]), "{steps}");

    fs::remove_dir_all(s.keg("1")).unwrap();
    s.install("2");
    let output = s
        .command(&["add", "b", "do it", "--pipeline", "mine"])
        .output()
        .unwrap();
    assert!(!output.status.success(), "{output:?}");
    let said = String::from_utf8_lossy(&output.stderr) + String::from_utf8_lossy(&output.stdout);
    assert!(
        said.contains("pefleet's trial has no step of-1 (it has: of-2)"),
        "{said}"
    );
    let queue: Value = serde_json::from_str(&read(&s.0.queue())).unwrap();
    assert_eq!(queue["goals"].as_array().unwrap().len(), 1, "{queue}");

    let change = json!({"base": "trial", "change": {"of-2": {"timeout_min": 5}}});
    write(&mine, &change.to_string());
    s.run(&["add", "c", "do it", "--pipeline", "mine"]);
    assert_eq!(s.goal("c")["steps"][0]["name"], "of-2");
}
