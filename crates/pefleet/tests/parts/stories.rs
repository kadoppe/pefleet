//! Stories: what pefleet looks up, decides, sends and writes while goals get on, and what happens if two act at once.
//! They are like the tests in `outside/`, but the commands and rounds run inside of the test, and the terminal is
//! [`Plain`](crate::plain::Plain). That costs a quarter of the CPU time.
//!
//! What such a test cannot have: the terminal as its subject, what a command prints, its exit code, a signal, the daemon,
//! or two processes that both launch or send. pefleet tells its own launches and errands from those of others by the PID,
//! and here all have the same. Whether a check runs is told by a lock on its file, so a thread can stand in for a second
//! process there, until the check is overdue: then its owner is looked up by the PID too. All that belongs in `outside/`.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::thread;
use std::time::Duration;

use pefleet::commands;
use pefleet::engine::Failure;
use pefleet::settings::Settings;
use serde_json::{Value, json};

use crate::common::{Stage, commit, put, read, repository, run_git, script, within, words, write};
use crate::plain::plain;

static NEVER: AtomicBool = AtomicBool::new(false);

/// A queue of its own, with the helpers of `outside/scene.rs` that stories need. Those that are there too have the same names.
struct Scene {
    stage: Stage,
}

fn story(play: impl Fn(&Scene)) {
    let scene = Scene {
        stage: Stage::new(),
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
        let mut settings = self.stage.settings_for_rounds(&[
            ("PEFLEET_WORKTREE", worktree),
            ("PEFLEET_MAX_PARALLEL", "2"),
            // `Plain` shows them.
            ("PEFLEET_NOTIFY", ""),
        ]);
        settings.terminals = plain;
        // Otherwise `accept` and `tick` would take over Ctrl-C from the program of the tests.
        settings.stop = Some(&NEVER);
        settings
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
            Err(Failure::Told(why)) => why,
            other => panic!("pefleet {line}: {other:?}"),
        }
    }

    /// Add a goal with these steps.
    #[track_caller]
    fn add(&self, id: &str, steps: &Value, more: &str) {
        write(&self.stage.dir.join("steps.json"), &steps.to_string());
        self.run(&format!("add {id} A --steps-file steps.json {more}"));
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

    /// Why a goal is parked
    #[track_caller]
    fn reason(&self, id: &str) -> String {
        assert_eq!(self.status(id), "park", "{}", self.log());
        self.goal(id)["park_reason"].as_str().unwrap().into()
    }

    /// Let a time in a goal be so many seconds earlier.
    #[track_caller]
    fn age(&self, id: &str, key: &str, secs: i64) {
        let mut queue: Value = serde_json::from_str(&read(&self.stage.queue())).unwrap();
        let mut goals = queue["goals"].as_array_mut().unwrap().iter_mut();
        let time = &mut goals.find(|goal| goal["id"] == id).unwrap()[key];
        *time = (time.as_i64().unwrap() - secs).into();
        write(&self.stage.queue(), &queue.to_string());
    }

    fn log(&self) -> String {
        read(&self.home().join("pefleet.log"))
    }

    /// A check `slow` that waits until [`Scene::during_check`] lets it go, and then ends like this
    fn slow_check(&self, end: &str) {
        let wait = r#"touch "$PEFLEET_HOME/started"
until [ -e "$PEFLEET_HOME/go" ]; do sleep 0.05; done"#;
        self.extension("slow", &format!("{wait}\n{end}"));
    }

    /// Run a command, do something else while its check `slow` runs, and let the check end. Gives what came of the
    /// command.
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

/// One step with these checks
fn checked(checks: &Value) -> Value {
    json!([{"name": "impl", "prompt": "I", "checks": checks}])
}

/// The first step has the check `slow`.
fn two_steps() -> Value {
    json!([{"name": "impl", "prompt": "I", "checks": ["slow"]}, {"name": "two", "prompt": "T"}])
}

const WANTS_FILE: &str = "test -e fixed.txt || { echo 'please create fixed.txt'; exit 10; }";

// --- Checks ------------------------------------------------------------------------

/// It is still on the screen.
#[test]
fn a_declaration_from_before_the_check_does_not_count_again() {
    story(|s| {
        s.extension("file", WANTS_FILE);
        s.add("a", &checked(&json!(["file"])), "");
        s.run("tick");
        s.behave("a", "silent");
        s.run("tick");
        s.run("tick");
        s.age("a", "idle_since", 5);
        s.run("tick");
        assert_eq!(s.status("a"), "running");
        assert!(s.log().contains("NUDGE a"), "{}", s.log());
    });
}

#[test]
fn a_check_that_fails_again_parks_and_accept_runs_it() {
    story(|s| {
        s.extension("team/file", WANTS_FILE);
        s.add("a", &checked(&json!(["team/file"])), "");
        for _ in 0..3 {
            s.run("tick");
        }
        let why = "the check team/file still fails: please create fixed.txt";
        assert_eq!(s.reason("a").trim_end(), why);
        s.run("tick");
        let ready = &s.goal("a")["done_ready_at"];
        assert!(ready.is_null(), "nobody is told that it is ready");

        assert!(s.refused("accept a").contains("please create fixed.txt"));
        assert_eq!(s.status("a"), "park");
        write(&s.stage.dir.join("fixed.txt"), "");
        s.run("accept a");
        assert_eq!(s.status("a"), "done");
    });
}

#[test]
fn a_warning_lets_the_goal_pass_until_the_next_attempt() {
    story(|s| {
        s.extension("team/file", WANTS_FILE);
        let steps = json!([
            {"name": "impl", "prompt": "I", "checks": [{"run": "team/file", "on_fail": "warn"}]},
            {"name": "look", "type": "gate"},
        ]);
        s.add("a", &steps, "");
        for _ in 0..3 {
            s.run("tick");
        }
        assert_eq!(s.status("a"), "gate");
        let warnings = &s.goal("a")["warnings"];
        assert_eq!(warnings[0]["text"], "please create fixed.txt");
        s.run("reject a again");
        s.run("tick");
        let warnings = &s.goal("a")["warnings"];
        assert!(warnings.as_array().is_none_or(Vec::is_empty), "{warnings}");
    });
}

#[test]
fn a_long_message_is_shortened_for_the_person() {
    story(|s| {
        let lines = r#"for i in 1 2 3 4 5 6 7 8 9 10; do printf "%0100d\n" "$i"; done; exit 20"#;
        s.extension("long", lines);
        s.add("a", &checked(&json!(["long"])), "");
        s.run("tick");
        s.run("tick");
        let reason = s.reason("a");
        assert!(reason.len() < 400, "too long for a notification: {reason}");
        let whole = read(&s.home().join("extension-logs/a.long.out"));
        assert_eq!(whole.lines().count(), 10);
    });
}

#[test]
fn every_check_has_its_own_try_and_all_run_again_after_a_fix() {
    story(|s| {
        s.extension("team/file", WANTS_FILE);
        let second = r#"echo run >> "$PEFLEET_GOAL_STATE/second"
test -e fixed.txt && test -e more.txt || { echo "please create more.txt"; exit 10; }"#;
        s.extension("second", second);
        s.add("a", &checked(&json!(["team/file", "second"])), "");
        s.run("tick");
        s.behave("a", "make:fixed.txt");
        s.run("tick");
        assert!(!s.home().join("goals/a/second").exists());
        s.behave("a", "make:more.txt");
        s.run("tick");
        assert!(s.last_request("a").contains("please create more.txt"));
        s.run("tick");
        assert_eq!(s.status("a"), "done");
    });
}

// --- Decisions made while a check runs ---------------------------------------------

#[test]
fn done_during_a_check_stands() {
    for end in [
        "exit 0",
        "echo no; exit 10",
        "echo no; exit 20",
        "exit 30",
        "exit 1",
    ] {
        story(|s| {
            s.slow_check(end);
            s.add("a", &two_steps(), "");
            s.run("tick");
            s.during_check("tick", || s.run("done a")).unwrap();
            assert_eq!(s.status("a"), "done", "after {end}");
            assert!(s.goal("a")["step"].is_null(), "after {end}");
            assert_eq!(s.prompts("a"), 1, "nothing more is sent after {end}");
        });
    }
}

/// Bring the goal `a`, which works in the directory `sub`, to a gate that `slow` watches.
fn watched_by_slow(s: &Scene) {
    fs::create_dir(s.stage.dir.join("sub")).unwrap();
    s.slow_check("exit 1");
    let gate = json!({"name": "look", "type": "gate", "watch": ["slow"]});
    s.add(
        "a",
        &json!([{"name": "impl", "prompt": "I"}, gate]),
        "--cwd sub",
    );
    s.run("tick");
}

#[test]
fn done_while_a_watcher_runs_leaves_nothing_for_the_person() {
    story(|s| {
        watched_by_slow(s);
        s.during_check("tick", || s.run("done a")).unwrap();
        assert_eq!(s.status("a"), "done");
        assert!(s.goal("a")["watching"].is_null(), "{}", s.log());
        assert!(!s.log().contains("WATCH a"), "{}", s.log());
    });
}

/// Nobody can do anything about the answer any more.
#[test]
fn the_directory_of_a_done_goal_goes_while_a_watcher_runs() {
    story(|s| {
        watched_by_slow(s);
        s.during_check("tick", || s.run("done a")).unwrap();
        s.age("a", "watched_at", 1000);
        let remove = || fs::remove_dir(s.stage.dir.join("sub")).unwrap();
        s.during_check("tick", remove).unwrap();
        assert!(s.goal("a")["watching"].is_null(), "{}", s.log());
        assert!(!s.log().contains("WATCH a"), "{}", s.log());
    });
}

#[test]
fn reset_during_a_check_starts_over() {
    story(|s| {
        s.slow_check("exit 0");
        s.add("a", &two_steps(), "");
        s.run("tick");
        s.during_check("tick", || s.run("reset a")).unwrap();
        assert!(s.goal("a")["step"].is_null(), "still at the first step");
    });
}

#[test]
fn done_during_accept_stands() {
    story(|s| {
        s.extension("slow", "exit 20");
        s.add("a", &two_steps(), "");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        s.slow_check("exit 0");
        let accepted = s.during_check("accept a", || s.run("done a"));
        let Err(Failure::Told(why)) = accepted else {
            panic!("the later decision counts: {accepted:?}")
        };
        assert!(why.contains("a changed in the meantime"), "{why}");
        assert_eq!(s.status("a"), "done");
    });
}

#[test]
fn a_done_goal_keeps_its_resources_until_its_check_has_ended() {
    story(|s| {
        s.slow_check("exit 0");
        s.add("a", &two_steps(), "--resources db");
        s.run("tick");
        s.run("add b B --resources db");
        let other = || {
            s.run("done a");
            assert_eq!(s.status("a"), "done");
            s.run("tick");
            assert_eq!(s.status("b"), "pending", "the check of a still uses it");
            assert!(s.refused("rm a").contains("still runs"));
            assert_eq!(s.status("a"), "done");
        };
        s.during_check("tick", other).unwrap();
        assert!(s.goal("a")["check_run"].is_null());
        assert_eq!(s.status("b"), "running", "it is free now");
    });
}

#[test]
fn a_worker_that_asks_for_a_person_during_a_check_stops_the_goal() {
    story(|s| {
        s.slow_check("exit 0");
        s.add("a", &two_steps(), "");
        s.run("tick");
        let ask = || {
            let token = s.goal("a")["token"].as_str().unwrap().to_string();
            let screen = s.stage.stub.join("out/pf-a");
            let asked = format!("⏺ PEFLEET_NEED_HUMAN: {token} the numbers are wrong\n");
            write(&screen, &(read(&screen) + &asked));
        };
        s.during_check("tick", ask).unwrap();
        assert!(s.reason("a").contains("the numbers are wrong"));
        assert!(s.goal("a")["step"].is_null());
    });
}

#[test]
fn what_a_check_did_is_in_the_log_although_its_goal_is_done() {
    story(|s| {
        s.slow_check("echo 'moved it'");
        s.add("a", &two_steps(), "");
        s.run("tick");
        s.during_check("tick", || s.run("done a")).unwrap();
        let said = |id| {
            let line = format!("CHECK {id}: slow: moved it");
            s.log().matches(&line).count()
        };
        assert_eq!(said("a"), 1, "{}", s.log());

        s.extension("slow", "exit 20");
        s.add("b", &two_steps(), "");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("b"), "park");
        s.slow_check("echo 'moved it'");
        let _ = s.during_check("accept b", || s.run("done b"));
        assert_eq!(s.status("b"), "done");
        assert!(s.goal("b")["step"].is_null());
        assert_eq!(said("b"), 1, "{}", s.log());
    });
}

#[test]
fn done_during_a_check_warns_about_a_busy_worker() {
    story(|s| {
        s.slow_check("exit 0");
        s.add("a", &two_steps(), "--resources db");
        s.run("tick");
        let finish = || {
            s.stage.agent("pf-a", "working 50");
            s.run("done a");
        };
        s.during_check("tick", finish).unwrap();
        let warning = "WARN a: its worker pf-a is still working, but these resources will be free when the check slow has ended: db. Stop";
        assert!(s.log().contains(warning), "{}", s.log());
    });
}

// --- Worktrees ---------------------------------------------------------------------

/// What git does with this is in `workspace.rs`. Here it has to get there from the queue, and the answer into the queue.
#[test]
fn a_worktree_is_made_from_what_the_queue_says() {
    story(|s| {
        let repo = s.repository();
        run_git(&repo, &["switch", "-q", "-c", "pefleet/x"]);
        let design = commit(&repo, "design.txt");
        commit(&repo, "impl.txt");
        run_git(&repo, &["switch", "-q", "-c", "pefleet/y", "main"]);
        commit(&repo, "y.txt");
        run_git(&repo, &["switch", "-q", "main"]);
        // git does not ignore it.
        write(&repo.join("scratch.txt"), "");

        let steps = json!([{"name": "design", "prompt": "D"}, {"name": "impl", "prompt": "I"}]);
        put(
            &s.stage,
            &json!([
                {"id": "x", "prompt": "X", "status": "done", "cwd": repo, "steps": steps,
                    "reached": {"impl": {"at": 5, "commit": design}}},
                {"id": "y", "prompt": "Y", "status": "done", "cwd": repo},
            ]),
        );
        s.behave("a", "working");
        s.run("add a A --cwd repo --after x@impl,y --copy scratch.txt");
        s.run("tick");

        let a = s.goal("a");
        assert_eq!(a["status"], "running", "{}", s.log());
        assert_eq!(a["base_ref"], "pefleet/x@impl + pefleet/y");
        let worktree = PathBuf::from(a["worktree"].as_str().unwrap());
        assert_eq!(a["base_commit"], run_git(&worktree, &["rev-parse", "HEAD"]));
        let there = ["design.txt", "y.txt", "impl.txt", "scratch.txt"];
        let there = there.map(|file| worktree.join(file).exists());
        assert_eq!(there, [true, true, false, false]);
        assert_eq!(a["copied"], json!([]));
        let skipped = &a["copy_skipped"][0];
        assert_eq!(skipped["path"], "scratch.txt");
        let why = skipped["reason"].as_str().unwrap();
        assert!(why.contains("not ignored by git"), "{why}");
    });
}

#[test]
fn a_goal_that_is_sent_back_goes_on_with_its_commits() {
    story(|s| {
        let repo = s.repo();
        repository(&repo);
        let steps = json!([{"name": "design", "prompt": "D"}, {"name": "look", "type": "gate"}]);
        s.add("a", &steps, "--cwd repo");
        s.run("tick");
        let worktree = PathBuf::from(s.goal("a")["worktree"].as_str().unwrap());
        let design = commit(&worktree, "design.txt");
        s.run("tick");
        assert_eq!(s.status("a"), "gate", "{}", s.log());

        s.behave("a", "working");
        s.run("reject a again");
        s.run("tick");
        assert_eq!(s.status("a"), "running", "{}", s.log());
        assert_eq!(run_git(&worktree, &["rev-parse", "HEAD"]), design);
        assert!(worktree.join("design.txt").exists());
    });
}

/// When such a step is complete is in `facts.rs`. This is about a new worker in the middle of it.
#[test]
fn a_new_worker_goes_on_on_another_branch_if_the_step_allows_any() {
    story(|s| {
        repository(&s.repo());
        let steps = json!([{"name": "split", "prompt": "S", "any_branch": true}]);
        s.behave("a", "working");
        s.add("a", &steps, "--cwd repo");
        s.run("tick");
        let worktree = PathBuf::from(s.goal("a")["worktree"].as_str().unwrap());
        run_git(&worktree, &["switch", "-q", "-c", "part-1"]);
        fs::remove_file(s.stage.stub.join("agents/pf-a")).unwrap();
        s.run("tick");
        assert_eq!(s.status("a"), "park", "{}", s.log());

        s.run("continue a");
        s.run("tick");
        assert_eq!(s.status("a"), "running", "{}", s.log());
        assert_eq!(s.prompts("a"), 2);
        let branch = run_git(&worktree, &["branch", "--show-current"]);
        assert_eq!(branch, "part-1");
    });
}
