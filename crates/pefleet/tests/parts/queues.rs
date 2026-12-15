//! Several queues of one user: the note that a daemon leaves about its queue, `state --all` and `top --all`. Each queue
//! is found through its repository, without `PEFLEET_HOME`, unless a test is about that.

use crate::common;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use common::pty::Pty;
use common::{Outcome, Stage, Started, executable, outcome, read, repository, run_git, write};
use serde_json::{Value, json};

struct Scene(Stage);

impl Scene {
    fn new() -> Scene {
        Scene(Stage::new())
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
fn one_view_shows_all_queues_and_tab_chooses_one() {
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

    let mut pty = Pty::new();
    let mut command = scene.command("web", &["top", "--all", "--still"]);
    pty.give_to(&mut command);
    let mut top = Started(command.spawn().unwrap());
    let screen = pty.wait_until_it_shows("web/search");
    for text in ["web 0/2", "infra NO DAEMON", "infra/dns", "[tab] queue"] {
        assert!(screen.contains(text), "no {text:?} in\n{screen}");
    }
    let mut after_tab = |shown: &str, hidden: &str| {
        pty.keys.write_all(b"\t").unwrap();
        let screen = pty.wait_until_it_shows(shown);
        assert!(!screen.contains(hidden), "{hidden:?} is in\n{screen}");
    };
    after_tab("web  ● up", "dns");
    after_tab("infra  ○ NO DAEMON", "search");
    after_tab("infra/dns", "● up");
    pty.keys.write_all(b"q").unwrap();
    assert!(top.wait().unwrap().success());
}

#[test]
fn a_queue_goes_away_when_nothing_is_left_to_do_and_comes_back() {
    let scene = Scene::new();
    scene.queue("web", &["search"]);
    scene.queue("infra", &["dns"]);
    scene.note("infra");
    let mut pty = Pty::new();
    let mut command = scene.command("web", &["top", "--all"]);
    pty.give_to(&mut command);
    let mut top = Started(command.spawn().unwrap());
    pty.wait_until_it_shows("infra/dns");
    scene.goals("infra", &[]);
    // With a single queue left, nobody has to say which one it is.
    let screen = pty.wait_until_it_shows("web  ○ NO DAEMON");
    assert!(!screen.contains("[tab]"), "{screen}");
    assert_eq!(scene.names("web"), ["web"]);
    scene.goals("infra", &["mail"]);
    pty.wait_until_it_shows("infra/mail");
    pty.keys.write_all(b"q").unwrap();
    assert!(top.wait().unwrap().success());
}

/// What is read can be on a disk that does not answer.
#[test]
fn a_queue_without_an_answer_keeps_no_other_one_away() {
    let scene = Scene::new();
    scene.queue("web", &["search"]);
    scene.queue("infra", &["dns"]);
    scene.note("infra");
    // Nobody ever writes into this pipe.
    let history = scene.dir("infra/.pefleet/history.jsonl");
    fs::remove_file(&history).unwrap();
    let made = Command::new("mkfifo").arg(&history).status();
    assert!(made.unwrap().success());
    let mut pty = Pty::new();
    let mut command = scene.command("web", &["top", "--all"]);
    pty.give_to(&mut command);
    let mut top = Started(command.spawn().unwrap());
    let screen = pty.wait_until_it_shows("web/search");
    assert!(screen.contains("✖ infra"), "{screen}");
    assert!(screen.contains("no answer yet"), "{screen}");
    pty.keys.write_all(b"q").unwrap();
    assert!(top.wait().unwrap().success());
}

#[test]
fn a_queue_that_stops_answering_does_not_stop_the_view() {
    let scene = Scene::new();
    scene.queue("web", &["search"]);
    scene.queue("infra", &["dns"]);
    scene.note("infra");
    let mut pty = Pty::new();
    let mut command = scene.command("web", &["top", "--all"]);
    pty.give_to(&mut command);
    let mut top = Started(command.spawn().unwrap());
    pty.wait_until_it_shows("infra/dns");
    let pipe = scene.dir("pipe");
    assert!(
        Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    fs::rename(&pipe, scene.dir("infra/.pefleet/daemon.lock")).unwrap();
    // The next look at it, which comes each second, waits for ever.
    thread::sleep(Duration::from_millis(1500));
    scene.goals("web", &["search", "cart"]);
    pty.wait_until_it_shows("web/cart");
    pty.keys.write_all(b"q").unwrap();
    assert!(top.wait().unwrap().success());
}

/// The daemon was started with it once. That is no word about files that come later.
#[test]
fn a_tracked_home_is_refused_although_its_daemon_was_given_it() {
    let scene = Scene::new();
    let shop = scene.queue("shop", &["cart"]);
    let home = shop.join(".pefleet");
    scene.note("shop");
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
    scene.note("web");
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
    let pty = Pty::new();
    let mut command = scene.command("elsewhere", &["top", "--all"]);
    pty.give_to(&mut command);
    let said = command.stderr(Stdio::piped()).output().unwrap();
    let said = String::from_utf8(said.stderr).unwrap();
    assert!(said.contains("no queue is known"), "{said}");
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
    // This is how a home gets into the list that is only named with the variable otherwise.
    let infra = scene.dir("infra");
    run_git(&infra, &["config", "pefleet.home", "../notes"]);
    scene.note("infra");
    run_git(&infra, &["config", "--unset", "pefleet.home"]);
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

/// Two queues in the list, with a card and a question, and a new home of somebody who tries something
struct Scratch {
    scene: Scene,
    home: PathBuf,
    /// Is there once the `pefleet.conf` of `infra` has run
    trace: PathBuf,
}

impl Scratch {
    fn new() -> Scratch {
        let scene = Scene::new();
        scene.queue("web", &["search"]);
        let infra = scene.queue("infra", &["dns"]);
        for name in ["web", "infra"] {
            scene.note(name);
        }
        for (place, words, title) in [
            ("web", &["card", "--goal", "search"][..], "Which search?"),
            ("elsewhere", &["card", "release"], "When to release?"),
            ("web", &["card", "old"], "Closed by now?"),
        ] {
            let card = json!({"title": title, "about": "A", "decide": "D", "recommend": "R", "unsure": "U"});
            let file = scene.dir("card.json");
            write(&file, &card.to_string());
            let said = scene.run(place, &[words, &[file.to_str().unwrap()]].concat());
            assert_eq!(said.code, Some(0), "{}", said.err);
        }
        let said = scene.run("web", &["card", "--close", "old", "--say", "It is."]);
        assert_eq!(said.code, Some(0), "{}", said.err);
        let trace = scene.dir("ran");
        let conf = format!("touch '{}'\n", trace.display());
        write(&infra.join(".pefleet/pefleet.conf"), &conf);
        let home = scene.dir("scratch-home");
        Scratch { scene, home, trace }
    }

    fn command(&self, words: &[&str]) -> Command {
        let mut command = self.scene.command("scratch", words);
        command.env("PEFLEET_HOME", &self.home);
        command
    }

    #[track_caller]
    fn run(&self, words: &[&str]) -> Outcome {
        let said = outcome(&self.scene.0, self.command(words), "");
        assert_eq!(said.code, Some(0), "{words:?}: {}", said.err);
        said
    }

    /// A queue in there, with a goal that waits for a person
    fn fill(&self) {
        self.run(&["init"]);
        let goal = json!({"id": "trial", "prompt": "x", "status": "park", "park_reason": "look", "parked_at": 5});
        let queue = json!({"version": 1, "goals": [goal]});
        write(&self.home.join("queue.json"), &queue.to_string());
    }

    /// Everything in the list of queues, and when it was written
    fn list(&self) -> Vec<(PathBuf, String, std::time::SystemTime)> {
        let about = |file: PathBuf| {
            let changed = fs::metadata(&file).unwrap().modified().unwrap();
            (file.clone(), read(&file), changed)
        };
        let mut list: Vec<_> = files(&self.scene.notes()).into_iter().map(about).collect();
        list.sort();
        list
    }
}

const OF_OTHERS: [&str; 5] = [
    "search",
    "dns",
    "Which search?",
    "When to release?",
    "Closed by now?",
];

#[test]
fn a_scratch_home_sees_and_changes_no_other_queue() {
    let scratch = Scratch::new();
    let before = scratch.list();
    assert_eq!(before.len(), 2);

    // Before there is a queue
    let refused = outcome(&scratch.scene.0, scratch.command(&["state", "--all"]), "");
    assert_eq!((refused.code, &*refused.out), (Some(0), ""));
    scratch.fill();
    scratch.run(&["run"]);
    let log = read(&scratch.home.join("pefleet.log"));
    assert!(log.contains("is not in the list of your queues"), "{log}");
    for (words, all) in [
        (&["inbox"][..], "inbox --everywhere"),
        (&["state", "--all"], "state --everywhere"),
    ] {
        let said = scratch.run(words);
        assert!(said.out.contains("trial"), "{}", said.out);
        for other in OF_OTHERS {
            assert!(!said.out.contains(other), "{other:?} is in\n{}", said.out);
        }
        let hint = format!("To see all: PEFLEET_HOME=DIR/scratch-home pefleet {all}\n");
        assert!(said.err.ends_with(&hint), "{}", said.err);
        assert_eq!(said.err.lines().count(), 1, "{}", said.err);
    }
    let mut pty = Pty::new();
    let mut command = scratch.command(&["top", "--all"]);
    pty.give_to(&mut command);
    let mut top = Started(command.spawn().unwrap());
    let screen = pty.wait_until_it_shows("trial");
    assert!(!screen.contains("[tab]"), "{screen}");
    pty.keys.write_all(b"q").unwrap();
    assert!(top.wait().unwrap().success());

    assert!(!scratch.trace.exists(), "the pefleet.conf of infra has run");
    assert_eq!(scratch.list(), before);
}

#[test]
fn a_scratch_home_shows_all_queues_when_asked() {
    let scratch = Scratch::new();
    scratch.fill();
    let shown = scratch.run(&["inbox", "--everywhere"]);
    for what in OF_OTHERS.iter().chain(&["trial"]) {
        assert!(shown.out.contains(what), "no {what:?} in\n{}", shown.out);
    }
    assert_eq!(shown.err, "");
    assert!(scratch.trace.exists());
    let state = scratch.run(&["state", "--everywhere"]);
    assert_eq!((state.out.lines().count(), &*state.err), (3, ""));

    let wrong = outcome(&scratch.scene.0, scratch.command(&["inbox", "--all"]), "");
    let usage = "pefleet: usage: inbox [--everywhere]\n";
    assert_eq!((wrong.code, &*wrong.err), (Some(1), usage));
}

#[test]
fn a_named_home_in_the_list_is_no_scratch_home() {
    let scene = Scene::new();
    let web = scene.queue("web", &["search"]);
    scene.queue("infra", &["dns"]);
    scene.note("web");
    scene.note("infra");
    std::os::unix::fs::symlink(&web, scene.dir("link")).unwrap();
    for name in ["web", "link"] {
        let home = scene.dir(name).join(".pefleet");
        let mut command = scene.command("elsewhere", &["state", "--all"]);
        command.env("PEFLEET_HOME", &home);
        let said = outcome(&scene.0, command, "");
        assert_eq!((said.out.lines().count(), &*said.err), (2, ""), "{name}");
    }
    // Its daemon goes on writing the note.
    let home = web.join(".pefleet");
    let mut command = scene.command("web", &["run"]);
    command.env("PEFLEET_HOME", &home);
    assert_eq!(outcome(&scene.0, command, "").code, Some(0));
    let notes: Vec<String> = files(&scene.notes())
        .iter()
        .map(|file| read(file))
        .collect();
    let named = format!("\"PEFLEET_HOME\":\"{}\"", home.display());
    assert!(notes.iter().any(|note| note.contains(&named)), "{notes:?}");
}

/// Cards can be there although no queue is in the list.
#[test]
fn an_inbox_of_a_scratch_home_says_that_it_hides_cards() {
    let scratch = Scratch::new();
    fs::remove_dir_all(scratch.scene.notes()).unwrap();
    scratch.fill();
    let said = scratch.run(&["inbox"]);
    assert!(!said.out.contains("When to release?"), "{}", said.out);
    assert!(said.err.contains("inbox --everywhere"), "{}", said.err);
    // No view of queues hides anything then.
    assert_eq!(scratch.run(&["state", "--all"]).err, "");
    fs::remove_dir_all(scratch.scene.dir("state-home")).unwrap();
    assert_eq!(scratch.run(&["inbox"]).err, "");
}

/// An agent that looks after a real queue goes by what `card` says.
#[test]
fn an_inbox_of_a_scratch_home_counts_only_there() {
    let scratch = Scratch::new();
    scratch.fill();
    let mut pty = Pty::new();
    let mut command = scratch.command(&["inbox"]);
    pty.give_to(&mut command);
    let mut inbox = Started(command.spawn().unwrap());
    pty.wait_until_it_shows("trial");
    let card = scratch.scene.dir("card.json");
    let ask = ["card", "ask", card.to_str().unwrap()];
    let unseen = "No inbox is open";
    let real = scratch.scene.run("web", &ask);
    assert!(real.out.contains(unseen), "{}", real.out);
    let own = scratch.run(&ask);
    assert!(!own.out.contains(unseen), "{}", own.out);
    pty.keys.write_all(b"q").unwrap();
    assert!(inbox.wait().unwrap().success());

    // The file for that goes with the next card, once it is old.
    let is_mark = |file: &PathBuf| file.to_string_lossy().contains("/.open-");
    let marks = || {
        let all = files(&scratch.scene.dir("state-home/pefleet/cards"));
        all.into_iter().filter(is_mark).collect::<Vec<_>>()
    };
    scratch.scene.run("web", &ask);
    let [mark] = &marks()[..] else {
        panic!("{:?}", marks())
    };
    let old = std::time::SystemTime::now() - Duration::from_secs(31 * 86400);
    fs::File::options()
        .append(true)
        .open(mark)
        .unwrap()
        .set_modified(old)
        .unwrap();
    scratch.scene.run("web", &ask);
    assert_eq!(marks(), [""; 0].map(PathBuf::from));
}
