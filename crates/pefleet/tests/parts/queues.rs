//! Several queues of one user: the note that a daemon leaves about its queue, `state --all` and `state --all --stream`. Each queue
//! is found through its repository, without `PEFLEET_HOME`, unless a test is about that.

use crate::common;

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use common::{Outcome, Stage, Started, executable, outcome, read, repository, run_git, write};
use serde_json::{Value, json};

struct Scene(Stage);

impl Scene {
    fn new() -> Scene {
        Scene(Stage::outside())
    }

    fn dir(&self, name: &str) -> PathBuf {
        self.0.dir.join(name)
    }

    /// A repository with a queue. `goals` are open and wait for a person.
    fn queue(&self, name: &str, goals: &[&str]) -> PathBuf {
        let dir = self.dir(name);
        repository(&dir);
        self.goals(name, goals);
        dir
    }

    fn goals(&self, name: &str, goals: &[&str]) {
        let goals = goals.iter().map(|goal| {
            json!({"id": goal, "prompt": "x", "status": "park", "park_reason": "look", "parked_at": 5})
        });
        let queue = json!({"version": 1, "goals": goals.collect::<Vec<_>>()});
        write(
            &self.dir(name).join(".pefleet/queue.json"),
            &queue.to_string(),
        );
    }

    fn command(&self, place: &str, words: &[&str]) -> Command {
        let dir = self.dir(place);
        fs::create_dir_all(&dir).unwrap();
        let mut command = self.0.command(executable(), "herdr");
        command.env_remove("PEFLEET_HOME");
        // Without the settings of the caller, the transcripts would be the real ones.
        command.env("CLAUDE_CONFIG_DIR", self.dir("claude"));
        command.env("PEFLEET_WAIT_HUMAN", "0");
        command.current_dir(&dir).env("PWD", &dir).args(words);
        command
    }

    fn run(&self, place: &str, words: &[&str]) -> Outcome {
        outcome(&self.0, self.command(place, words), "")
    }

    /// Let a daemon leave its note. It ends at once, because the goals wait for a person.
    #[track_caller]
    fn note(&self, place: &str) {
        let ended = self.run(place, &["run"]);
        assert_eq!(ended.code, Some(0), "{}", ended.err);
    }

    fn daemon(&self, place: &str) -> Started {
        let mut command = self.command(place, &["run"]);
        command.env("PEFLEET_WAIT_HUMAN", "1");
        command.stdout(Stdio::null()).stderr(Stdio::null());
        let daemon = Started(command.spawn().unwrap());
        let end = Instant::now() + Duration::from_secs(20);
        while !read(&self.dir(place).join(".pefleet/pefleet.log")).contains("RUN waiting") {
            assert!(Instant::now() < end, "the daemon does not run");
            thread::sleep(Duration::from_millis(10));
        }
        daemon
    }

    /// What `state --all` says there, and what it complains about
    #[track_caller]
    fn all(&self, place: &str) -> (Vec<Value>, String) {
        let said = self.run(place, &["state", "--all"]);
        assert_eq!(said.code, Some(0), "{}", said.err);
        // Not as JSON lines of `plain`, which has words for times
        let lines = said.out.replace(":NOW", ":1");
        let lines = lines
            .lines()
            .map(|line| serde_json::from_str(line).unwrap());
        (lines.collect(), said.err)
    }

    /// The names of the queues in there
    #[track_caller]
    fn names(&self, place: &str) -> Vec<String> {
        let (all, _) = self.all(place);
        let name = |object: &Value| object["queue"]["name"].as_str().unwrap().to_string();
        all.iter().map(name).collect()
    }

    fn notes(&self) -> PathBuf {
        self.dir("state-home/pefleet/queues")
    }
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let files = fs::read_dir(dir).unwrap();
    files.map(|file| file.unwrap().path()).collect()
}

#[test]
fn state_shows_all_queues_with_the_local_one_first() {
    let scene = Scene::new();
    scene.queue("web", &["search"]);
    scene.queue("infra", &["dns"]);
    scene.note("infra");
    let _daemon = scene.daemon("web");

    // From a place without a queue
    let (all, complaints) = scene.all("elsewhere");
    assert_eq!(complaints, "");
    let about = |object: &Value| {
        let goal = object["goals"][0]["goal"].as_str().unwrap().to_string();
        (goal, object["daemon"].is_null())
    };
    let found: Vec<_> = all.iter().map(about).collect();
    assert_eq!(found, [("dns".into(), true), ("search".into(), false)]);
    assert_eq!(all[0]["queue"]["call"], "cd DIR/infra && pefleet");
    let commands = &all[0]["goals"][0]["commands"];
    assert_eq!(commands, &json!(["cd DIR/infra && pefleet continue dns"]));
    // The queue of this place comes first, and once, although it has a note too.
    assert_eq!(scene.names("web/sub"), ["web", "infra"]);
    assert_eq!(scene.names("infra"), ["infra", "web"]);
}

fn stream(
    scene: &Scene,
    place: &str,
    other: &str,
) -> (
    Started,
    std::sync::mpsc::Receiver<Value>,
    std::sync::mpsc::Sender<()>,
) {
    let mut cmd = scene.command(place, &["state", "--all", "--stream", "--span", "30m"]);
    let mut child = Started(cmd.stdout(Stdio::piped()).spawn().unwrap());
    let out = child.0.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let (stop, done) = std::sync::mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(out).lines() {
            if done.try_recv().is_ok()
                || tx
                    .send(serde_json::from_str(&line.unwrap()).unwrap())
                    .is_err()
            {
                break;
            }
        }
    });
    let header = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    let queues: Vec<_> = [place, other]
        .into_iter()
        .map(|path| {
            let dir = scene.dir(path).join(".pefleet");
            let name = Path::new(path).file_name().unwrap().to_str().unwrap();
            json!({"home":dir.canonicalize().unwrap(),"name":name})
        })
        .collect();
    assert_eq!(header, json!({"stream":"queues","queues":queues}));
    (child, rx, stop)
}

fn next(
    rx: &std::sync::mpsc::Receiver<Value>,
    name: &str,
    wanted: impl Fn(&Value) -> bool,
) -> Value {
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        let row = rx
            .recv_timeout(end.saturating_duration_since(Instant::now()))
            .unwrap();
        assert_eq!(row["span"], 1800);
        assert!(Path::new(row["queue"]["home"].as_str().unwrap()).is_absolute());
        if row["queue"]["name"] == name && wanted(&row) {
            return row;
        }
    }
}

#[test]
fn stream_keeps_reading_the_home_it_names() {
    use std::os::unix::fs::symlink;
    let scene = Scene::new();
    let first = scene.queue("one/web", &["first"]).join(".pefleet");
    let second = scene.queue("two/web", &["second"]).join(".pefleet");
    scene.note("two/web");
    let alias = scene.dir("local/web/.pefleet");
    fs::create_dir_all(alias.parent().unwrap()).unwrap();
    symlink(&first, &alias).unwrap();
    let (mut child, rx, stop) = stream(&scene, "local/web", "two/web");
    next(&rx, "web", |row| row["goals"][0]["goal"] == "first");
    next(&rx, "web", |row| row["goals"][0]["goal"] == "second");
    let replacement = scene.dir("local/web/new");
    symlink(&second, &replacement).unwrap();
    fs::rename(replacement, alias).unwrap();
    scene.goals("one/web", &["new"]);
    next(&rx, "web", |row| {
        if row["queue"]["call"] == "pefleet" {
            assert_eq!(row["queue"]["home"], json!(first.canonicalize().unwrap()));
            assert_ne!(row["goals"][0]["goal"], "second");
            return row["goals"][0]["goal"] == "new";
        }
        false
    });
    stop.send(()).unwrap();
    assert!(child.wait().unwrap().success());
}

#[test]
fn stream_hides_an_idle_queue_once_and_restores_it() {
    let scene = Scene::new();
    scene.queue("web", &[]);
    scene.queue("infra", &["dns"]);
    scene.note("infra");
    let (mut child, rx, stop) = stream(&scene, "web", "infra");
    let own = next(&rx, "web", |_| true);
    assert_eq!(own["queue"]["call"], "pefleet");
    let before = next(&rx, "infra", |v| v["goals"][0]["goal"] == "dns");
    scene.goals("infra", &[]);
    let hidden = json!({"stream":"hide","home":before["queue"]["home"]});
    assert!((0..8).any(|_| rx.recv_timeout(Duration::from_secs(5)).unwrap() == hidden));
    next(&rx, "web", |_| true);
    next(&rx, "web", |_| true);
    assert_eq!(scene.names("web"), ["web"]);
    scene.goals("infra", &["mail"]);
    next(&rx, "infra", |v| v["goals"][0]["goal"] == "mail");
    stop.send(()).unwrap();
    assert!(child.wait().unwrap().success());
}

#[test]
fn stream_keeps_updating_when_another_queue_is_stuck() {
    let scene = Scene::new();
    scene.queue("web", &["search"]);
    scene.queue("infra", &["dns"]);
    scene.note("infra");
    // The first read blocks until we let the writer open the pipe.
    let history = scene.dir("infra/.pefleet/history.jsonl");
    fs::remove_file(&history).unwrap();
    let made = Command::new("mkfifo").arg(&history).status();
    assert!(made.unwrap().success());

    let (mut child, rx, stop) = stream(&scene, "web", "infra");
    next(&rx, "web", |v| v["goals"][0]["goal"] == "search");
    scene.goals("web", &["search", "cart"]);
    next(&rx, "web", |v| v["goals"][1]["goal"] == "cart");
    use std::os::unix::fs::OpenOptionsExt;
    drop(
        fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&history)
            .unwrap(),
    );
    let recovered = next(&rx, "infra", |v| v["goals"][0]["goal"] == "dns");
    assert_eq!(
        recovered["queue"]["home"],
        json!(history.parent().unwrap().canonicalize().unwrap())
    );
    assert!(recovered["queue"]["problem"].is_null());
    stop.send(()).unwrap();
    assert!(child.wait().unwrap().success());
}

#[test]
fn stream_notices_a_closed_pipe_even_when_idle() {
    let scene = Scene::new();
    scene.queue("infra", &["dns"]);
    scene.note("infra");
    scene.goals("infra", &[]);
    let mut cmd = scene.command("elsewhere", &["state", "--all", "--stream"]);
    let mut child = Started(cmd.stdout(Stdio::piped()).spawn().unwrap());
    let mut lines = BufReader::new(child.0.stdout.take().unwrap()).lines();
    let mut read = || serde_json::from_str::<Value>(&lines.next().unwrap().unwrap()).unwrap();
    let header = read();
    assert_eq!(header["stream"], "queues");
    assert_eq!(
        read(),
        json!({"stream":"hide","home":header["queues"][0]["home"]})
    );
    drop(lines);
    assert!(child.wait().unwrap().success());
}

/// The daemon was started with it once. That is no word about files that come later.
#[test]
fn a_tracked_home_is_refused_although_its_daemon_was_given_it() {
    let scene = Scene::new();
    let shop = scene.queue("shop", &["cart"]);
    let home = shop.join(".pefleet");
    let mut command = scene.command("elsewhere", &["run"]);
    command.env("PEFLEET_HOME", &home);
    assert_eq!(outcome(&scene.0, command, "").code, Some(0));
    assert_eq!(scene.all("other").0.len(), 1);
    let trace = scene.dir("ran");
    write(
        &home.join("pefleet.conf"),
        &format!("touch '{}'\n", trace.display()),
    );
    run_git(&shop, &["add", "-f", ".pefleet/pefleet.conf"]);
    let (all, complaints) = scene.all("other");
    assert_eq!(all.len(), 0);
    assert!(
        complaints.contains("git tracks .pefleet/pefleet.conf"),
        "{complaints}"
    );
    assert!(!trace.exists(), "its pefleet.conf has run");
}

#[test]
fn the_command_for_another_queue_does_not_lead_back_to_the_own_one() {
    let scene = Scene::new();
    let web = scene.queue("web", &["search"]);
    scene.queue("infra", &["dns"]);
    scene.note("infra");
    let mut command = scene.command("web", &["state", "--all"]);
    command.env("PEFLEET_HOME", web.join(".pefleet"));
    let said = outcome(&scene.0, command, "").out;
    let call = |line: &str| {
        let object: Value = serde_json::from_str(&line.replace(":NOW", ":1")).unwrap();
        object["queue"]["call"].as_str().unwrap().to_string()
    };
    let calls: Vec<String> = said.lines().map(call).collect();
    assert_eq!(
        calls,
        ["pefleet", "cd DIR/infra && env -u PEFLEET_HOME pefleet"]
    );
}

#[test]
fn a_home_that_has_become_part_of_its_repository_is_refused() {
    let scene = Scene::new();
    let shop = scene.queue("shop", &["cart"]);
    scene.queue("web", &["search"]);
    scene.note("shop");
    scene.note("web");
    assert_eq!(scene.names("elsewhere"), ["shop", "web"]);
    let trace = scene.dir("ran");
    write(
        &shop.join(".pefleet/pefleet.conf"),
        &format!("touch '{}'\n", trace.display()),
    );
    run_git(&shop, &["add", "-f", ".pefleet/pefleet.conf"]);
    let (all, complaints) = scene.all("elsewhere");
    assert_eq!(all.len(), 1);
    assert_eq!(all[0]["queue"]["name"], "web");
    let why = "pefleet: the queue in DIR/shop/.pefleet is not shown: DIR/shop/.pefleet is part of the repository, because git tracks .pefleet/pefleet.conf";
    assert!(complaints.starts_with(why), "{complaints}");
    assert!(!trace.exists(), "its pefleet.conf has run");
}

#[test]
fn a_note_that_cannot_be_written_stops_nothing() {
    let scene = Scene::new();
    scene.queue("web", &["search"]);
    // A file, because nothing else stops root
    write(&scene.dir("state-home"), "");
    scene.note("web");
    let log = read(&scene.dir("web/.pefleet/pefleet.log"));
    let warned = log
        .lines()
        .filter(|line| line.contains("WARN cannot write into"));
    assert_eq!(warned.count(), 1, "{log}");
    assert!(log.contains("RUN finished"), "{log}");
    assert_eq!(scene.names("web"), ["web"]);
}

#[test]
fn a_daemon_leaves_one_private_note() {
    use std::os::unix::fs::PermissionsExt;
    let scene = Scene::new();
    let web = scene.queue("web", &["search"]);
    scene.note("web");
    scene.note("web/sub");
    let notes = files(&scene.notes());
    assert_eq!(notes.len(), 1, "{notes:?}");
    let note: Value = serde_json::from_str(&read(&notes[0])).unwrap();
    let expected = json!({"home": web.join(".pefleet"), "dir": web, "PEFLEET_HOME": null});
    assert_eq!(note, expected);
    let mode = fs::metadata(scene.notes()).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
}

#[test]
fn a_note_that_leads_nowhere_is_skipped() {
    let scene = Scene::new();
    let moved = scene.queue("moved", &["a"]);
    let gone = scene.queue("gone", &["b"]);
    scene.queue("web", &["search"]);
    for name in ["moved", "gone", "web"] {
        scene.note(name);
    }
    write(&scene.notes().join("half.json"), "{\"home\": \"/");
    write(&scene.notes().join("other.json"), "{\"version\": 9}");
    fs::create_dir(moved.join("new")).unwrap();
    fs::copy(
        moved.join(".pefleet/queue.json"),
        moved.join("new/queue.json"),
    )
    .unwrap();
    run_git(&moved, &["config", "pefleet.home", "new"]);
    fs::remove_dir_all(&gone).unwrap();
    let (all, complaints) = scene.all("elsewhere");
    assert_eq!(complaints, "");
    assert_eq!(all.len(), 1);
    assert_eq!(all[0]["queue"]["name"], "web");

    fs::remove_dir_all(scene.notes()).unwrap();
    let nothing = scene.run("elsewhere", &["state", "--all"]);
    assert_eq!((nothing.code, &*nothing.out), (Some(0), ""));

    let empty = scene.run("elsewhere", &["state", "--all", "--stream"]);
    assert_eq!((empty.code, &*empty.out), (Some(1), ""));
    assert!(empty.err.contains("no queue"));
    let missing = scene.run("elsewhere", &["state", "--stream"]);
    assert_eq!((missing.code, &*missing.out), (Some(1), ""));
    assert!(missing.err.contains("no queue"));
}

#[test]
fn each_queue_has_its_own_settings() {
    let scene = Scene::new();
    let web = scene.queue("web", &["search"]);
    let conf = "PEFLEET_MAX_PARALLEL=5 PEFLEET_STALL_SECS=80 PEFLEET_HOME=.pefleet\n";
    write(&web.join(".pefleet/pefleet.conf"), conf);
    scene.queue("infra", &["dns"]);
    let named = scene.dir("notes");
    fs::rename(scene.dir("infra/.pefleet"), &named).unwrap();
    let mut command = scene.command("infra", &["run"]);
    command.env("PEFLEET_HOME", &named);
    assert_eq!(outcome(&scene.0, command, "").code, Some(0));
    scene.note("web");

    let mut command = scene.command("elsewhere", &["state", "--all"]);
    command.env("PEFLEET_MAX_PARALLEL", "9");
    let said = outcome(&scene.0, command, "");
    let said = said.out.replace(":NOW", ":1");
    let all: Vec<Value> = said
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let about = |object: &Value| {
        json!([
            object["queue"]["home"],
            object["queue"]["call"],
            object["slots"]["limit"],
            object["quiet_from"]
        ])
    };
    let found: Vec<Value> = all.iter().map(about).collect();
    let expected = [
        json!([
            "DIR/notes",
            "cd DIR/infra && PEFLEET_HOME=DIR/notes pefleet",
            2,
            150
        ]),
        json!(["DIR/web/.pefleet", "cd DIR/web && pefleet", 5, 40]),
    ];
    assert_eq!(found, expected);
}
