//! The daemon in the background: `start`, `stop`, and who notices that it is gone. The daemons are real ones, with
//! stand-ins for everything that they call.

use crate::common;

use std::fs;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{self, Command, Stdio};
use std::thread::{self, sleep};
use std::time::{Duration, Instant};

use common::{Outcome, Stage, Started, executable, outcome, put, read, script, write};
use pefleet::daemon::{self, Stopped};
use serde_json::{Value, json};

/// A stage that ends its daemon, whoever has started it. That is no child of the test, and it would go on for ever
/// when its files are gone.
struct Scene(Stage);

impl Scene {
    /// With a goal that is parked, so that a daemon stays
    fn new() -> Self {
        let scene = Scene(Stage::new());
        put(
            &scene.0,
            &json!([{"id": "parked", "prompt": "x", "status": "park", "park_reason": "y"}]),
        );
        scene
    }

    fn command(&self, words: &[&str]) -> Command {
        let mut command = self.0.command(executable(), "herdr");
        self.quick(command.args(words));
        command
    }

    fn quick<'a>(&self, command: &'a mut Command) -> &'a mut Command {
        command.envs([
            ("PEFLEET_WORKTREE", "0"),
            ("PEFLEET_TICK_SECS", "0.2"),
            ("PEFLEET_VERIFY_SECS", "1"),
            ("PEFLEET_IDLE_GRACE_SECS", "0"),
        ])
    }

    fn run(&self, words: &[&str]) -> Outcome {
        outcome(&self.0, self.command(words), "")
    }

    fn fine(&self, words: &[&str]) -> String {
        let outcome = self.run(words);
        assert_eq!(outcome.code, Some(0), "{words:?}: {}", outcome.err);
        outcome.out
    }

    fn pid(&self) -> Option<i32> {
        daemon::running(&self.0.home())
    }

    fn log(&self) -> String {
        read(&self.0.home().join("pefleet.log"))
    }

    fn is_done(&self, id: &str) -> bool {
        let queue: Value = serde_json::from_str(&read(&self.0.queue())).unwrap();
        let goals = queue["goals"].as_array().unwrap();
        goals
            .iter()
            .any(|goal| goal["id"] == id && goal["status"] == "done")
    }

    fn wait_until(&self, what: &str, holds: impl Fn() -> bool) {
        let start = Instant::now();
        while !holds() {
            let late = start.elapsed() > Duration::from_secs(30);
            assert!(!late, "{what}: {}", self.log());
            sleep(Duration::from_millis(20));
        }
    }
}

fn signal(pid: i32, signal: i32) {
    // SAFETY: kill touches no memory. The number is that of a daemon or a child of this test.
    unsafe { libc::kill(pid, signal) };
}

impl Drop for Scene {
    fn drop(&mut self) {
        end_daemon_of(&self.0.home());
    }
}

fn end_daemon_of(home: &Path) {
    let start = Instant::now();
    while let Some(pid) = daemon::running(home) {
        let late = start.elapsed() > Duration::from_secs(5);
        signal(pid, if late { libc::SIGKILL } else { libc::SIGTERM });
        sleep(Duration::from_millis(50));
    }
}

/// A home that has been moved, whose daemon the scene would not find if the test fails
struct Moved(PathBuf);

impl Drop for Moved {
    fn drop(&mut self) {
        end_daemon_of(&self.0);
    }
}

#[test]
fn a_daemon_works_in_the_background_until_it_is_stopped() {
    let s = Scene::new();
    let said = s.fine(&["start"]);
    let pid = s.pid().expect("it runs");
    let expected = format!(
        "Started the daemon (PID {pid}). It writes to DIR/home/pefleet.log\nStop it with: PEFLEET_SANDBOX=DIR PEFLEET_HOME=DIR/home pefleet stop\n"
    );
    assert_eq!(said, expected);
    s.fine(&["add", "a", "do it"]);
    s.wait_until("a is done", || s.is_done("a"));

    let said = s.fine(&["stop"]);
    assert!(
        said.starts_with(&format!("Stopped the daemon (PID {pid}).")),
        "{said}"
    );
    assert_eq!(s.pid(), None);
    assert!(!s.0.home().join("daemon.pid").exists());
    // Its standard error is the log, which has everything once all the same.
    let log = s.log();
    for entry in [" START a daemon", " RUN started", " DONE a", " RUN stopped"] {
        assert_eq!(log.matches(entry).count(), 1, "{entry}: {log}");
    }
    // That is all there is to do for an update.
    s.fine(&["start"]);
    assert_ne!(s.pid(), Some(pid));
}

/// As in the pane of a terminal that is closed: all that belongs to the session gets a hangup, and then dies.
#[test]
fn a_daemon_outlives_the_session_that_started_it() {
    let s = Scene::new();
    let mut shell = s.0.command("bash", "herdr");
    let script = r#""$1" start && touch "$2"; sleep 60"#;
    let started = s.0.dir.join("started");
    shell.args(["-c", script, "bash"]).arg(executable());
    s.quick(shell.arg(&started));
    let leave = || {
        // SAFETY: setsid takes no argument and touches no memory of ours.
        unsafe { libc::setsid() };
        Ok(())
    };
    // SAFETY: setsid is allowed between fork and exec.
    unsafe { shell.pre_exec(leave) };
    let mut shell = Started(shell.spawn().unwrap());
    s.wait_until("the daemon runs", || started.exists());
    let group = -shell.0.id().cast_signed();
    signal(group, libc::SIGHUP);
    signal(group, libc::SIGKILL);
    shell.0.wait().unwrap();

    s.fine(&["add", "a", "do it"]);
    s.wait_until("a is done", || s.is_done("a"));
}

/// An agent reads what its command prints until nobody can write any more. A lock could be held in the same way.
#[test]
fn a_daemon_holds_no_file_of_whoever_started_it() {
    let s = Scene::new();
    let mut shell = s.0.command("bash", "herdr");
    let script = r#"exec 7>&1; exec "$1" start >/dev/null"#;
    shell.args(["-c", script, "bash"]).arg(executable());
    s.quick(&mut shell);
    let mut shell = Started(shell.stdout(Stdio::piped()).spawn().unwrap());
    let mut pipe = shell.0.stdout.take().unwrap();
    let (tell, told) = std::sync::mpsc::channel();
    thread::spawn(move || tell.send(pipe.read_to_end(&mut Vec::new()).is_ok()));
    let ended = told.recv_timeout(Duration::from_secs(30));
    assert_eq!(ended, Ok(true), "the daemon has the pipe");
    assert!(s.pid().is_some());
}

#[test]
fn there_is_only_one_daemon() {
    let refused = |outcome: Outcome, pid: i32| {
        assert_eq!(outcome.code, Some(1), "{}", outcome.out);
        let expected = format!("already running (PID {pid})");
        assert!(outcome.err.contains(&expected), "{}", outcome.err);
    };
    let s = Scene::new();
    let both = thread::scope(|scope| {
        let both = [0; 2].map(|_| scope.spawn(|| s.run(&["start"])));
        both.map(|start| start.join().unwrap())
    });
    let pid = s.pid().unwrap();
    let (fine, other): (Vec<_>, Vec<_>) = both.into_iter().partition(|it| it.code == Some(0));
    assert_eq!((fine.len(), other.len()), (1, 1));
    for outcome in other {
        assert_eq!(outcome.err.lines().count(), 1, "{}", outcome.err);
        refused(outcome, pid);
    }
    refused(s.run(&["start"]), pid);
    refused(s.run(&["run"]), pid);
    assert_eq!(s.pid(), Some(pid));
    s.fine(&["stop"]);

    let mut command = s.command(&["run"]);
    let run = Started(command.stderr(Stdio::null()).spawn().unwrap());
    s.wait_until("the daemon runs", || s.pid().is_some());
    refused(s.run(&["start"]), run.0.id().cast_signed());
}

/// It left its files behind, and another program has its number by now.
#[test]
fn a_dead_daemon_is_not_taken_for_one_that_runs() {
    let s = Scene::new();
    s.fine(&["start"]);
    signal(s.pid().unwrap(), libc::SIGKILL);
    s.wait_until("it is dead", || s.pid().is_none());
    let mut other = Started(Command::new("sleep").arg("60").spawn().unwrap());
    let number = format!("{}\n", other.0.id());
    for file in ["daemon.pid", "daemon.lock"] {
        assert!(s.0.home().join(file).exists(), "{file}");
        write(&s.0.home().join(file), &number);
    }
    assert!(s.run(&["list"]).err.contains("No daemon is running"));
    assert_eq!(s.fine(&["stop"]), "No daemon is running\n");
    assert_eq!(other.0.try_wait().unwrap(), None, "it has been left alone");
    s.fine(&["start"]);
}

/// The new process gets the number that a dead daemon has left behind, and fails. `pefleet.conf` runs in both, so it
/// makes the files look like that, and ends only the second one.
#[test]
fn a_number_from_before_does_not_count_as_a_start() {
    let s = Scene::new();
    let conf = r#"if [ -e "$PEFLEET_HOME/first" ]; then
  echo "$PPID" > "$PEFLEET_HOME/daemon.lock"; echo "$PPID" > "$PEFLEET_HOME/daemon.pid"
  sleep 0.5; echo "no settings" >&2; exit 3
fi
touch "$PEFLEET_HOME/first""#;
    write(&s.0.home().join("pefleet.conf"), conf);
    let outcome = s.run(&["start"]);
    assert_eq!(
        (outcome.code, &*outcome.err),
        (Some(1), "pefleet: the daemon did not start: no settings\n")
    );
}

/// Nobody would find it there, and another one could start.
#[test]
fn a_daemon_ends_when_its_home_is_gone() {
    let s = Scene::new();
    s.fine(&["start"]);
    let (home, moved) = (s.0.home(), Moved(s.0.dir.join("moved")));
    fs::rename(&home, &moved.0).unwrap();
    // It says so after it has given up its place.
    let log = moved.0.join("pefleet.log");
    s.wait_until("it says why it ends", || {
        read(&log).contains("has been removed, moved or replaced")
    });
    assert_eq!(daemon::running(&moved.0), None);
    assert!(!home.exists());
}

/// The first of two launches that it recovers keeps it busy with a notification while the home goes. What it has to say
/// after that must not create the home again, wherever the log is in there.
#[test]
fn a_home_that_goes_while_the_daemon_is_busy_is_not_created_again() {
    // The last one is relative to the directory of the project.
    for (log, set) in [
        ("pefleet.log", "DIR/home/pefleet.log"),
        ("logs/pefleet.log", "DIR/home/logs/pefleet.log"),
        ("logs/pefleet.log", "home/logs/pefleet.log"),
    ] {
        let s = Scene::new();
        let goal = |id| json!({"id": id, "prompt": "x", "status": "launching"});
        put(&s.0, &json!([goal("a"), goal("b")]));
        let (asked, go_on) = (s.0.dir.join("asked"), s.0.dir.join("go-on"));
        let notify = s.0.dir.join("slow-notify");
        let text = format!(
            "#!/bin/bash\ntouch '{}'\nfor _ in {{1..200}}; do [ -e '{}' ] && exit; sleep 0.05; done",
            asked.display(),
            go_on.display()
        );
        script(&notify, &text);
        let (home, moved) = (s.0.home(), Moved(s.0.dir.join("moved")));
        let mut command = s.command(&["start"]);
        command.env("PEFLEET_NOTIFY", &notify);
        command.env("PEFLEET_LOG", set.replace("DIR", s.0.dir.to_str().unwrap()));
        assert_eq!(outcome(&s.0, command, "").code, Some(0));
        s.wait_until("it notifies", || asked.exists());
        fs::rename(&home, &moved.0).unwrap();
        write(&go_on, "");
        // Its standard error is still the file that has been moved.
        let log = moved.0.join(log);
        s.wait_until("it says why it ends", || {
            read(&log).contains("has been removed, moved or replaced")
        });
        // There was an entry after that.
        assert!(read(&log).contains("cannot write "), "{}", read(&log));
        assert_eq!(daemon::running(&moved.0), None);
        assert!(!home.exists(), "{set}");
    }
}

/// An answer waits for a queue that cannot be read, but not for this one. `pefleet stop` would not find the daemon.
#[test]
fn a_daemon_does_not_wait_for_a_queue_that_went_with_the_rest_of_the_home() {
    let s = Scene::new();
    let home = s.0.home();
    let runs = home.join("runs");
    let finish = s.0.dir.join("finish");
    let check = home.join("extensions/slow");
    std::fs::create_dir_all(check.parent().unwrap()).unwrap();
    script(
        &check,
        &format!(
            "#!/bin/bash\ntouch '{}'\nfor _ in {{1..600}}; do [ -e '{}' ] && exit 0; sleep 0.05; done\nexit 1",
            runs.display(),
            finish.display()
        ),
    );
    let steps = s.0.dir.join("steps.json");
    write(
        &steps,
        r#"[{"name": "one", "prompt": "ONE", "checks": ["slow"]}]"#,
    );
    s.fine(&["add", "a", "A", "--steps-file", steps.to_str().unwrap()]);
    s.fine(&["start"]);
    let pid = daemon::running(&home).unwrap();
    s.wait_until("the check runs", || runs.exists());
    let entries: Vec<_> = fs::read_dir(&home)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    // Force the race where a file disappears between listing and removal.
    assert!(entries.contains(&runs));
    fs::remove_file(&runs).unwrap();
    for path in entries {
        let removed = if path.is_dir() {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        if let Err(error) = removed {
            // A missing child of a still present directory is not enough.
            assert!(
                error.kind() == std::io::ErrorKind::NotFound
                    && fs::symlink_metadata(&path)
                        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound),
                "removing {}: {error}",
                path.display()
            );
        }
    }
    assert!(!s.0.queue().try_exists().unwrap());
    write(&finish, "");
    s.wait_until("it ends", || !pefleet::store::is_alive(pid));
}

/// A terminal that does not answer keeps it from its end.
#[test]
fn a_second_stop_ends_a_daemon_that_is_stuck() {
    let s = Scene::new();
    let herdr = s.0.dir.join("silent-herdr");
    let asked = s.0.dir.join("asked");
    let text = format!("#!/bin/bash\ntouch '{}'\nexec sleep 30", asked.display());
    script(&herdr, &text);
    s.fine(&["add", "a", "do it"]);
    let mut command = s.command(&["start"]);
    command.env("PEFLEET_HERDR", &herdr);
    assert_eq!(outcome(&s.0, command, "").code, Some(0));
    s.wait_until("it waits for the terminal", || asked.exists());
    let home = s.0.home();
    // Two commands would do the same, but the first one waits for 10 seconds.
    let first = daemon::stop(&home, Duration::from_millis(500));
    assert!(matches!(first, Ok(Stopped::StillEnding(_))));
    let said = s.fine(&["stop"]);
    assert!(said.contains("has ended in the middle"), "{said}");
}

/// The path that was typed can be a link that outlasts an upgrade. On Linux, the system tells only what is behind it.
#[test]
fn the_daemon_is_called_by_the_name_that_was_typed() {
    let s = Scene::new();
    let mut command = s.command(&["start"]);
    command.arg0("/a/link/to/pefleet");
    assert_eq!(outcome(&s.0, command, "").code, Some(0));
    let pid = s.pid().unwrap().to_string();
    let asked = Command::new("ps")
        .args(["-o", "args=", "-p", &pid])
        .output();
    let args = String::from_utf8(asked.unwrap().stdout).unwrap();
    assert_eq!(args.trim(), "/a/link/to/pefleet run");
}

/// One of 0.5.0 holds no lock. Its number in `daemon.pid` is all there is.
#[test]
fn a_daemon_of_an_old_version_counts() {
    let s = Scene::new();
    let mut old = Started(Command::new("sleep").arg("60").spawn().unwrap());
    let pid = old.0.id();
    let file = s.0.home().join("daemon.pid");
    write(&file, &format!("{pid}\n"));
    // What a newer one has left before
    write(&s.0.home().join("daemon.lock"), "1\n");
    for command in ["start", "run"] {
        let refused = s.run(&[command]);
        assert_eq!(refused.code, Some(1));
        let expected = format!("pefleet: already running (PID {pid}).");
        assert!(refused.err.starts_with(&expected), "{}", refused.err);
        assert!(refused.err.contains("remove DIR/home/daemon.pid"));
    }
    assert_eq!(s.run(&["list"]).err, "");
    let reaper = thread::spawn(move || old.0.wait().unwrap());
    // This one does not clean up.
    let said = s.fine(&["stop"]);
    assert!(said.contains("has ended in the middle"), "{said}");
    assert!(!reaper.join().unwrap().success());
}

/// Programs read the table, so it does not change.
#[test]
fn the_list_says_when_nothing_goes_on() {
    let s = Scene::new();
    let without = s.run(&["list"]);
    assert_eq!(without.code, Some(0));
    assert_eq!(
        without.err,
        "No daemon is running, so nothing goes on here. Start it with: PEFLEET_SANDBOX=DIR PEFLEET_HOME=DIR/home pefleet start\n"
    );
    s.fine(&["start"]);
    let with = s.run(&["list"]);
    assert_eq!((with.out, with.err), (without.out, String::new()));
    s.fine(&["stop"]);

    // Nobody misses a daemon that would end at once.
    let mut command = s.command(&["list"]);
    command.env("PEFLEET_WAIT_HUMAN", "0");
    assert_eq!(outcome(&s.0, command, "").err, "");
    put(&s.0, &json!([{"id": "a", "prompt": "x", "status": "done"}]));
    assert_eq!(s.run(&["list"]).err, "");
}

#[test]
fn start_says_why_there_is_no_daemon() {
    let s = Scene::new();
    write(&s.0.home().join("shipped"), "in the way");
    let outcome = s.run(&["start"]);
    assert_eq!((outcome.code, &*outcome.out), (Some(1), ""));
    let why = "cannot create DIR/home/shipped/";
    let expected = format!("pefleet: the daemon did not start: {why}");
    assert!(outcome.err.starts_with(&expected), "{}", outcome.err);
    assert!(s.log().contains("pefleet: cannot create "), "{}", s.log());
    assert_eq!(s.pid(), None);
    fs::remove_file(s.0.home().join("shipped")).unwrap();

    // What is wrong with the queue is said at once.
    let goal = json!({"id": "a", "prompt": "x", "status": "pending", "after": ["nobody"]});
    put(&s.0, &json!([goal]));
    let outcome = s.run(&["start"]);
    assert_eq!(outcome.code, Some(1));
    assert!(outcome.err.ends_with("pefleet: queue.json has problems\n"));

    // With nothing to do, it ends like `run`. Whether `start` still sees it run is a matter of chance.
    put(&s.0, &json!([]));
    let said = s.fine(&["start"]);
    let ended = said
        == "The daemon has ended again, because nothing is left to do without a person, or because somebody has stopped it\n";
    assert!(ended || said.starts_with("Started the daemon"), "{said}");
    s.wait_until("it has ended", || s.pid().is_none());
    assert!(s.log().contains("RUN finished"), "{}", s.log());
}

/// `pefleet.conf` has changed the environment of `start`. The daemon must not begin with that.
#[test]
fn the_settings_are_those_of_run() {
    let s = Scene::new();
    let conf = r#"export PEFLEET_AGENT_ARGS="$PEFLEET_AGENT_ARGS --extra""#;
    write(&s.0.home().join("pefleet.conf"), conf);
    s.fine(&["add", "a", "do it"]);
    s.fine(&["start"]);
    s.wait_until("a is done", || s.is_done("a"));
    let calls = s.0.calls("calls.log").join("\n");
    assert_eq!(calls.matches("--extra").count(), 1, "{calls}");
}

/// Of two that begin at the same time in one process, too. Here nobody else can ask for the lock.
#[test]
fn the_place_is_free_again_after_its_daemon() {
    let stage = Stage::new();
    let home = stage.home();
    fs::create_dir(&home).unwrap();
    let ours = process::id().cast_signed();
    // Our own number, left behind by somebody who had it before. In a container that is the rule.
    write(&home.join("daemon.pid"), &ours.to_string());
    assert_eq!(daemon::running(&home), None);
    let post = daemon::take(&home).unwrap();
    assert_eq!(read(&home.join("daemon.pid")), "", "not before it is ready");
    assert_eq!(daemon::running(&home), Some(ours));
    let why = daemon::take(&home).unwrap_err();
    assert!(
        why.starts_with(&format!("already running (PID {ours})")),
        "{why}"
    );
    post.announce().unwrap();
    assert_eq!(read(&home.join("daemon.pid")), format!("{ours}\n"));
    drop(post);
    assert_eq!(daemon::running(&home), None);
    assert!(!home.join("daemon.pid").exists());
    drop(daemon::take(&home).unwrap());
    assert!(!home.join("daemon.pid").exists());
}
