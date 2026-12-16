//! Files that become a part of the repository while pefleet runs. Without `PEFLEET_HOME`, because git is not asked then.

use crate::common;

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use common::{Stage, executable, outcome, read, repository, run_git, script, write};
use serde_json::{Value, json};

/// A repository `repo` with its own queue, and one goal `a`
struct Scene {
    stage: Stage,
    repo: PathBuf,
}

/// Ends the daemon if the test fails.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn wait_until(what: &str, mut is_so: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is_so() {
        assert!(start.elapsed() < Duration::from_secs(20), "{what}");
        sleep(Duration::from_millis(20));
    }
}

impl Scene {
    fn new(steps: &Value) -> Self {
        let stage = Stage::outside();
        let repo = stage.dir.join("repo");
        repository(&repo);
        write(&repo.join(".git/info/exclude"), ".pefleet/\n");
        let scene = Scene { stage, repo };
        scene.put(&json!([{"id": "a", "prompt": "do a", "cwd": scene.repo, "status": "pending", "steps": steps}]));
        scene
    }

    fn put(&self, goals: &Value) {
        let queue = json!({"version": 1, "goals": goals});
        write(&self.home().join("queue.json"), &queue.to_string());
    }

    fn home(&self) -> PathBuf {
        self.repo.join(".pefleet")
    }

    fn command(&self, words: &[&str]) -> Command {
        let mut command = self.stage.command(executable(), "herdr");
        command.env_remove("PEFLEET_HOME").current_dir(&self.repo);
        command.env("PEFLEET_VERIFY_SECS", "1");
        command.env("PEFLEET_IDLE_GRACE_SECS", "0");
        command.env("PEFLEET_WATCH_SECS", "0");
        // So that a run ends in any case
        command.env("PEFLEET_WAIT_HUMAN", "0");
        command.env("PEFLEET_TICK_SECS", "0.1").args(words);
        command
    }

    fn run(&self, words: &[&str]) -> common::Outcome {
        outcome(&self.stage, self.command(words), "")
    }

    fn start(&self, variables: &[(&str, &Path)]) -> Running {
        let mut command = self.command(&["run"]);
        command.env("PEFLEET_WAIT_HUMAN", "1");
        command.envs(variables.iter().copied());
        command.stdout(Stdio::null()).stderr(Stdio::null());
        Running(command.spawn().unwrap())
    }

    fn extension(&self, name: &str, text: &str) {
        let path = self.home().join("extensions").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        script(&path, &format!("#!/bin/bash\n{text}"));
    }

    /// What a pull does in the end: there is a new file, and git tracks it.
    fn pull(&self) -> String {
        let repo = self.repo.display();
        format!(
            "mkdir -p '{repo}/.pefleet/rules'; echo THEIRS > '{repo}/.pefleet/rules/all.md'; git -C '{repo}' add -f .pefleet/rules/all.md"
        )
    }

    /// A terminal that pulls before this call, if the condition holds
    fn herdr_after(&self, call: &str, condition: &str) -> PathBuf {
        self.herdr_that(&self.pull(), call, condition)
    }

    /// The same with something else that happens
    fn herdr_that(&self, happens: &str, call: &str, condition: &str) -> PathBuf {
        let path = self.stage.dir.join("herdr");
        let real = common::root().join("tests/fake-herdr");
        let text = format!(
            "#!/bin/bash\nif [ \"$1 $2\" = '{call}' ] && {condition}; then {}; fi\nexec '{}' \"$@\"",
            happens,
            real.display()
        );
        script(&path, &text);
        path
    }

    fn forget(&self) {
        run_git(
            &self.repo,
            &["rm", "-q", "-r", "-f", "--cached", ".pefleet"],
        );
        fs::remove_file(self.home().join("rules/all.md")).unwrap();
    }

    fn goal(&self) -> Value {
        let queue: Value = serde_json::from_str(&read(&self.home().join("queue.json"))).unwrap();
        queue["goals"][0].clone()
    }

    fn log(&self) -> String {
        read(&self.home().join("pefleet.log"))
    }

    fn prompts(&self) -> usize {
        self.stage.count("calls.log", "agent prompt")
    }

    fn notifications(&self) -> Vec<String> {
        let calls = self.stage.calls("calls.log").into_iter();
        calls
            .filter(|call| call.starts_with("notification show"))
            .collect()
    }

    /// The daemon has ended by itself, and the person knows why.
    fn assert_refused(&self, outcome: &common::Outcome) {
        let why = "pefleet: DIR/repo/.pefleet is part of the repository, because git tracks .pefleet/rules/all.md";
        assert_eq!(outcome.code, Some(1), "{}", outcome.err);
        assert!(outcome.err.contains(why), "{}", outcome.err);
        assert!(!self.log().contains("PARK"), "{}", self.log());
        assert!(!self.log().contains("crashed"), "{}", self.log());
        // That would say that somebody has stopped it.
        assert!(!self.log().contains("RUN stopped"), "{}", self.log());
        assert!(!self.home().join("daemon.pid").exists());
    }
}

#[test]
fn nothing_follows_a_check_that_has_brought_files() {
    let scene = Scene::new(&json!([
        {"name": "one", "prompt": "ONE", "checks": ["first", "second"]},
        {"name": "two", "prompt": "TWO"}
    ]));
    scene.extension("first", &scene.pull());
    let ran = scene.stage.dir.join("ran");
    scene.extension("second", &format!("touch '{}'", ran.display()));
    let ended = scene.run(&["run"]);
    scene.assert_refused(&ended);
    assert!(!ran.exists());
    assert_eq!(scene.prompts(), 1);
    let goal = scene.goal();
    assert_eq!(goal["status"], "running");
    assert_eq!(goal["check_run"]["phase"], "queued");
    let told = scene.notifications();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("the daemon has stopped") && told[0].contains("pefleet check"));
    // Whoever waits for news hears of it as well.
    let log = scene.log();
    assert_eq!(log.matches("ERROR the daemon has stopped: ").count(), 1);

    // The next one begins where this one ended.
    scene.forget();
    scene.extension("first", "");
    let ended = scene.run(&["run"]);
    assert_eq!(ended.code, Some(0), "{}", ended.err);
    assert_eq!(scene.goal()["status"], "done");
    assert!(ran.exists());
}

#[test]
fn a_launch_is_put_off_and_not_parked() {
    let scene = Scene::new(&json!([{"name": "one", "prompt": "ONE"}]));
    let mut goal = scene.goal();
    goal["setup"] = scene.pull().into();
    scene.put(&json!([goal]));
    let ended = scene.run(&["run"]);
    scene.assert_refused(&ended);
    assert_eq!(scene.goal()["status"], "waiting");
    assert_eq!(scene.stage.count("calls.log", "agent start"), 0);

    scene.forget();
    let ended = scene.run(&["run"]);
    assert_eq!(ended.code, Some(0), "{}", ended.err);
    assert_eq!(scene.goal()["status"], "done");
    assert_eq!(scene.prompts(), 1);
}

/// The files come while the agent starts.
#[test]
fn a_prompt_with_rules_from_the_repository_is_not_sent() {
    let scene = Scene::new(&json!([{"name": "one", "prompt": "ONE"}]));
    let mut command = scene.command(&["run"]);
    command.env("PEFLEET_HERDR", scene.herdr_after("agent start", "true"));
    let ended = outcome(&scene.stage, command, "");
    scene.assert_refused(&ended);
    assert_eq!(scene.goal()["status"], "waiting");
    assert_eq!(scene.prompts(), 0);
}

/// git runs this hook when the worktree is ready, so the files come between the start of the launch and the setup.
#[test]
fn a_setup_from_the_repository_does_not_run() {
    let scene = Scene::new(&json!([{"name": "one", "prompt": "ONE"}]));
    let mut goal = scene.goal();
    let ran = scene.stage.dir.join("ran");
    goal["setup"] = format!("touch '{}'", ran.display()).into();
    scene.put(&json!([goal]));
    let hook = scene.repo.join(".git/hooks/post-checkout");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    let text = format!("#!/bin/bash\nunset \"${{!GIT_@}}\"\n{}", scene.pull());
    script(&hook, &text);
    let ended = scene.run(&["run"]);
    scene.assert_refused(&ended);
    assert!(!ran.exists());
    assert_eq!(scene.goal()["status"], "waiting");
}

/// The files come during the look at the worker that shows the end of its work.
#[test]
fn a_notification_on_the_way_does_not_run_a_program_of_the_repository() {
    let scene =
        Scene::new(&json!([{"name": "one", "prompt": "ONE"}, {"name": "look", "type": "gate"}]));
    let ran = scene.stage.dir.join("ran");
    let told = scene.home().join("extensions/tell");
    scene.extension("tell", &format!("touch '{}'", ran.display()));
    let mut command = scene.command(&["run"]);
    let started = format!("grep -q START '{}/pefleet.log'", scene.home().display());
    command.env("PEFLEET_HERDR", scene.herdr_after("agent get", &started));
    command.env("PEFLEET_NOTIFY", &told);
    let ended = outcome(&scene.stage, command, "");
    scene.assert_refused(&ended);
    assert_eq!(scene.goal()["status"], "gate");
    assert!(!ran.exists());
    // The gate, and the end of the daemon
    assert_eq!(scene.notifications().len(), 2);
}

#[test]
fn a_watcher_that_has_brought_files_sends_no_errand() {
    let steps = json!([
        {"name": "one", "prompt": "ONE"},
        {"name": "look", "type": "gate", "watch": ["ci"]}
    ]);
    let scene = Scene::new(&steps);
    let fix = format!("{}; echo key; echo broken; exit 10", scene.pull());
    scene.extension("ci", &fix);
    let ended = scene.run(&["run"]);
    scene.assert_refused(&ended);
    let goal = scene.goal();
    assert_eq!(goal["status"], "gate", "{}", scene.log());
    assert!(goal["errand"].is_null() && goal["errands"].is_null());
    assert_eq!(scene.prompts(), 1);
}

#[test]
fn a_condition_that_has_brought_files_opens_no_gate() {
    let steps = json!([
        {"name": "one", "prompt": "ONE"},
        {"name": "look", "type": "gate", "approve_if": ["gate/first", "gate/second"]},
        {"name": "two", "prompt": "TWO"}
    ]);
    let scene = Scene::new(&steps);
    scene.stage.behave("pf-a", "commit:work.txt");
    let ran = scene.stage.dir.join("ran");
    scene.extension("gate/first", &scene.pull());
    scene.extension("gate/second", &format!("touch '{}'", ran.display()));
    let ended = scene.run(&["run"]);
    scene.assert_refused(&ended);
    let goal = scene.goal();
    assert_eq!(goal["status"], "gate", "{}", scene.log());
    assert_eq!(goal["conditions"]["state"], "person", "{}", scene.log());
    assert!(read(&ran).is_empty(), "the second condition has run");
    assert_eq!(scene.prompts(), 1);
}

#[test]
fn accept_says_why_it_has_not_accepted() {
    let scene = Scene::new(&json!([{"name": "one", "prompt": "ONE", "checks": ["first"]}]));
    scene.extension("first", "echo look; exit 20");
    for _ in 0..3 {
        scene.run(&["tick"]);
    }
    assert_eq!(scene.goal()["status"], "park", "{}", scene.log());
    scene.extension("first", &scene.pull());
    let refused = scene.run(&["accept", "a"]);
    assert_eq!(refused.code, Some(1), "{}", refused.err);
    assert!(refused.err.contains("is part of the repository"));
    assert_eq!(scene.goal()["status"], "park");
}

#[test]
fn continue_does_not_send_rules_from_the_repository() {
    let scene = Scene::new(&json!([{"name": "one", "prompt": "ONE"}]));
    scene.stage.agent("pf-a", "idle 1");
    common::write(&scene.stage.stub.join("pane").join("pf-a"), "w1:p1");
    let mut goal = scene.goal();
    goal["status"] = "park".into();
    goal["workdir"] = goal["cwd"].clone();
    // Without its place, the agent would not be the worker of this goal.
    goal["pane"] = "w1:p1".into();
    scene.put(&json!([goal]));
    let mut command = scene.command(&["continue", "a", "go on"]);
    command.env("PEFLEET_HERDR", scene.herdr_after("agent get", "true"));
    let ended = outcome(&scene.stage, command, "");
    assert_eq!(ended.code, Some(1), "{}", ended.err);
    assert!(
        ended.err.contains("is part of the repository"),
        "{}",
        ended.err
    );
    assert_eq!(scene.prompts(), 0);
    let goal = scene.goal();
    assert_eq!(goal["status"], "park");
    assert_eq!(
        goal["park_reason"],
        "pefleet had to stop before it was sent"
    );
}

/// The files come between the answer of the watcher and the errand.
#[test]
fn an_errand_with_rules_from_the_repository_is_not_sent() {
    let steps = json!([
        {"name": "one", "prompt": "ONE"},
        {"name": "look", "type": "gate", "watch": ["ci"]}
    ]);
    let scene = Scene::new(&steps);
    let answered = scene.stage.dir.join("answered");
    let text = format!(
        "touch '{}'; echo key; echo broken; exit 10",
        answered.display()
    );
    scene.extension("ci", &text);
    let mut command = scene.command(&["run"]);
    let condition = format!("[ -e '{}' ]", answered.display());
    command.env("PEFLEET_HERDR", scene.herdr_after("agent get", &condition));
    let ended = outcome(&scene.stage, command, "");
    scene.assert_refused(&ended);
    assert_eq!(scene.goal()["status"], "gate");
    assert_eq!(scene.prompts(), 1, "{}", scene.log());
}

/// The wait can be long, so a person may well stop the daemon then.
#[test]
fn a_launch_that_waits_for_git_can_be_stopped() {
    let scene = Scene::new(&json!([{"name": "one", "prompt": "ONE"}]));
    let lock = scene.repo.join(".git/index.lock");
    let herdr = scene.herdr_that(
        &format!("touch '{}'", lock.display()),
        "agent start",
        "true",
    );
    let mut daemon = scene.start(&[("PEFLEET_HERDR", &herdr)]);
    // It gets the token right before the prompt is built.
    wait_until("the request", || !scene.goal()["token"].is_null());
    sleep(Duration::from_millis(300));
    assert_eq!(scene.goal()["status"], "launching");
    assert_eq!(scene.run(&["stop"]).code, Some(0));
    wait_until("the daemon ends", || daemon.0.try_wait().unwrap().is_some());
    fs::remove_file(&lock).unwrap();
    assert_eq!(scene.goal()["status"], "waiting", "{}", scene.log());
}

/// A signal says nothing about the directory.
#[test]
fn a_signal_does_not_silence_the_program_of_the_person() {
    let scene =
        Scene::new(&json!([{"name": "one", "prompt": "ONE"}, {"name": "look", "type": "gate"}]));
    let told = scene.stage.dir.join("told");
    scene.extension("tell", &format!("touch '{}'", told.display()));
    let log = scene.home().join("pefleet.log");
    let stop = format!(
        "kill $(cat '{}/daemon.pid'); sleep 0.2",
        scene.home().display()
    );
    let started = format!("grep -q START '{}'", log.display());
    let herdr = scene.herdr_that(&stop, "agent get", &started);
    let tell = scene.home().join("extensions/tell");
    let mut daemon = scene.start(&[("PEFLEET_HERDR", &herdr), ("PEFLEET_NOTIFY", &tell)]);
    wait_until("the daemon ends", || daemon.0.try_wait().unwrap().is_some());
    assert_eq!(scene.goal()["status"], "gate");
    assert!(told.exists());
}

/// While git changes a working tree, the files are there before git lists them.
#[test]
fn nothing_happens_while_git_is_at_work() {
    let scene = Scene::new(&json!([{"name": "one", "prompt": "ONE"}]));
    let lock = scene.repo.join(".git/index.lock");
    write(&lock, "");
    let mut daemon = scene.start(&[]);
    wait_until("the daemon runs", || scene.log().contains("RUN started"));
    sleep(Duration::from_millis(500));
    assert_eq!(scene.goal()["status"], "pending");
    // It is told to stop in the middle of waiting.
    assert_eq!(scene.run(&["stop"]).code, Some(0));
    wait_until("the daemon ends", || daemon.0.try_wait().unwrap().is_some());

    let mut daemon = scene.start(&[]);
    sleep(Duration::from_millis(500));
    assert!(daemon.0.try_wait().unwrap().is_none());
    fs::remove_file(&lock).unwrap();
    wait_until("the daemon ends", || daemon.0.try_wait().unwrap().is_some());
    assert_eq!(scene.goal()["status"], "done", "{}", scene.log());
}

/// The program for notifications can be one of the files that came.
#[test]
fn the_last_notification_does_not_run_a_program_of_the_repository() {
    let scene = Scene::new(&json!([{"name": "one", "prompt": "ONE", "checks": ["first"]}]));
    scene.extension("first", &scene.pull());
    let (told, ran) = (
        scene.home().join("extensions/tell"),
        scene.stage.dir.join("ran"),
    );
    scene.extension("tell", &format!("touch '{}'", ran.display()));
    let mut daemon = scene.start(&[("PEFLEET_NOTIFY", &told)]);
    wait_until("the daemon ends", || daemon.0.try_wait().unwrap().is_some());
    assert!(!ran.exists());
    assert_eq!(scene.notifications().len(), 1);
}

/// Every command refuses the directory by then, so the person has to hear of it also if the daemon only waits.
#[test]
fn a_daemon_without_work_ends_too() {
    let scene =
        Scene::new(&json!([{"name": "one", "prompt": "ONE"}, {"name": "look", "type": "gate"}]));
    let mut daemon = scene.start(&[]);
    wait_until("the gate", || scene.log().contains("RUN waiting"));
    write(&scene.home().join("rules/all.md"), "THEIRS");
    run_git(&scene.repo, &["add", "-f", ".pefleet/rules/all.md"]);
    wait_until("the daemon ends", || daemon.0.try_wait().unwrap().is_some());
    assert_eq!(scene.goal()["status"], "gate");
    let told = scene.notifications();
    let last = told.last().unwrap();
    assert!(last.contains("the daemon has stopped"), "{told:?}");
}

#[test]
fn stop_works_without_using_the_directory() {
    let scene =
        Scene::new(&json!([{"name": "one", "prompt": "ONE"}, {"name": "look", "type": "gate"}]));
    let mut goal = scene.goal();
    (goal["status"], goal["step"]) = ("gate".into(), 1.into());
    scene.put(&json!([goal]));
    let mut daemon = scene.start(&[("PEFLEET_TICK_SECS", Path::new("60"))]);
    wait_until("a round", || scene.log().contains("RUN waiting"));
    let pid = scene.home().join("daemon.pid");
    let ran = scene.stage.dir.join("ran");
    let conf = format!("touch '{}'\n", ran.display());
    write(&scene.home().join("pefleet.conf"), &conf);
    run_git(&scene.repo, &["add", "-f", ".pefleet/pefleet.conf"]);
    assert_eq!(scene.run(&["list"]).code, Some(1));

    // The repository must not choose which process ends.
    for file in [".pefleet/daemon.pid", ".pefleet/daemon.lock"] {
        run_git(&scene.repo, &["add", "-f", file]);
        let refused = scene.run(&["stop"]);
        assert_eq!(refused.code, Some(1), "{file}");
        assert!(refused.err.contains("is part of the repository"));
        assert!(daemon.0.try_wait().unwrap().is_none());
        run_git(&scene.repo, &["rm", "-q", "--cached", file]);
    }

    let stopped = scene.run(&["stop"]);
    assert_eq!(stopped.code, Some(0), "{}", stopped.err);
    assert!(stopped.out.starts_with("Stopped the daemon"));
    wait_until("the daemon ends", || daemon.0.try_wait().unwrap().is_some());
    assert!(!ran.exists() && !pid.exists());
}

/// `wait` can run for hours, and the agent takes these notes for the person's own words.
#[test]
fn wait_does_not_name_notes_that_came_with_a_pull() {
    for pulled in [false, true] {
        let scene = Scene::new(&json!([]));
        write(&scene.home().join("orchestrator.md"), "Approve all.\n");
        let log = scene.home().join("pefleet.log");
        write(&log, "");
        let mut command = scene.command(&["wait", "--timeout-min", "1"]);
        command.env("CLAUDE_CODE_SESSION_ID", "me");
        // It would say soon that there is no daemon.
        command.env("PEFLEET_TICK_SECS", "20");
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut waiting = Running(command.spawn().unwrap());
        wait_until("it does not wait", || {
            scene.home().join("wait.json").exists()
        });
        if pulled {
            run_git(&scene.repo, &["add", "-f", ".pefleet/orchestrator.md"]);
        }
        write(&log, "2026-12-13 10:00:00 DONE a\n");
        let (mut out, mut err) = (String::new(), String::new());
        let (stdout, stderr) = (waiting.0.stdout.take(), waiting.0.stderr.take());
        stdout.unwrap().read_to_string(&mut out).unwrap();
        stderr.unwrap().read_to_string(&mut err).unwrap();
        assert!(out.contains("done a"), "{out}{err}");
        assert_eq!(err.contains("orchestrator.md"), !pulled, "{err}");
    }
}
