//! `PEFLEET_SANDBOX`: what somebody tries in one directory stays in there. The person whose queues must not notice it has
//! a home directory of their own here, beside the sandbox.

use crate::common;

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use common::pty::{Kind, Pty};
use common::{Outcome, Stage, Started, executable, outcome, read, repository, script, write};
use serde_json::{Value, json};

struct Scene(Stage);

impl Scene {
    /// The person has a queue that is noted, with a goal and a card. Its `pefleet.conf` leaves a trace when it runs.
    fn new() -> Scene {
        let scene = Scene(Stage::outside());
        let shop = scene.dir("person/shop");
        repository(&shop);
        scene.parked("person/shop/.pefleet", "their-goal");
        scene.card("their-card");
        let noted = scene.person("person/shop", &["run"]);
        assert_eq!(noted.code, Some(0), "{}", noted.err);
        let asked = scene.person("person/shop", &["card", "their-card", "DIR/card.json"]);
        assert_eq!(asked.code, Some(0), "{}", asked.err);
        let trace = format!("touch '{}'\n", scene.trace().display());
        write(&shop.join(".pefleet/pefleet.conf"), &trace);
        fs::create_dir(scene.dir("box")).unwrap();
        scene
    }

    fn dir(&self, name: &str) -> PathBuf {
        self.0.dir.join(name)
    }

    /// Outside of what is compared, because it must not be there at all
    fn trace(&self) -> PathBuf {
        self.dir("trace")
    }

    fn card(&self, title: &str) {
        let card =
            json!({"title": title, "about": "A", "decide": "D", "recommend": "R", "unsure": "U"});
        write(&self.dir("card.json"), &card.to_string());
    }

    fn parked(&self, home: &str, goal: &str) {
        let goals = json!([{"id": goal, "prompt": "x", "status": "park", "park_reason": "look", "parked_at": 5}]);
        let queue = json!({"version": 1, "goals": goals});
        write(&self.dir(home).join("queue.json"), &queue.to_string());
    }

    /// A command of the person, in no sandbox
    fn command(&self, place: &str, words: &[&str]) -> Command {
        let dir = self.dir(place);
        let mut command = self.0.command(executable(), "herdr");
        for name in ["PEFLEET_HOME", "PEFLEET_TRANSCRIPT_ROOT", "XDG_STATE_HOME"] {
            command.env_remove(name);
        }
        let all = self.0.dir.to_str().unwrap();
        command
            .env("HOME", self.dir("person"))
            .env("PEFLEET_WAIT_HUMAN", "0")
            .current_dir(&dir)
            .env("PWD", &dir)
            .args(words.iter().map(|word| word.replace("DIR", all)));
        command
    }

    fn person(&self, place: &str, words: &[&str]) -> Outcome {
        outcome(&self.0, self.command(place, words), "")
    }

    fn in_box(&self, words: &[&str]) -> Command {
        let mut command = self.command("box", words);
        command.env("PEFLEET_SANDBOX", self.dir("box"));
        command
    }

    /// Run a command in the sandbox that has to succeed.
    #[track_caller]
    fn says(&self, words: &[&str]) -> String {
        self.succeeds(self.in_box(words))
    }

    #[track_caller]
    fn succeeds(&self, command: Command) -> String {
        let said = outcome(&self.0, command, "");
        assert_eq!(said.code, Some(0), "{}{}", said.out, said.err);
        said.out + &said.err
    }

    #[track_caller]
    fn refuses(&self, command: Command, why: &str) {
        let said = outcome(&self.0, command, "");
        assert_eq!(said.code, Some(1), "{}{}", said.out, said.err);
        assert!(said.err.contains(why), "no {why:?} in {}", said.err);
    }
}

/// What is below a directory: for each file its content and when it was changed
fn content(dir: &Path) -> BTreeMap<PathBuf, (Vec<u8>, i64, i64)> {
    let mut all = BTreeMap::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let about = fs::symlink_metadata(&path).unwrap();
        let bytes = match about.is_dir() {
            true => {
                all.extend(content(&path));
                Vec::new()
            }
            false => fs::read(&path).unwrap(),
        };
        all.insert(path, (bytes, about.mtime(), about.mtime_nsec()));
    }
    all
}

#[test]
fn a_sandbox_leaves_everything_of_the_person_alone() {
    let scene = Scene::new();
    let before = content(&scene.dir("person"));
    let told = scene.0.count("calls.log", "notification");

    let work = |run: &dyn Fn(&[&str]) -> String| {
        let mut said = run(&["init"]);
        said += &run(&["add", "mine", "Do it"]);
        // It parks, and that is a notification.
        scene.0.behave("pf-mine", "human");
        said += &run(&["run"]);
        said += &run(&["card", "my-card", "DIR/card.json"]);
        for view in [&["inbox"][..], &["state", "--all"], &["list"], &["stop"]] {
            said += &run(view);
        }
        said
    };
    scene.card("my-card");
    let said = work(&|words| {
        let mut command = scene.in_box(words);
        command.env("PEFLEET_WORKTREE", "0");
        command.env_remove("PEFLEET_NOTIFY");
        scene.succeeds(command)
    });
    let mut pty = Pty::new();
    let mut command = scene.in_box(&["inbox"]);
    pty.give_to(&mut command);
    let inbox = Started(command.spawn().unwrap());
    let screen = pty.wait_until_it_shows("my-card");
    drop(inbox);
    for shown in [&said, &screen] {
        assert!(shown.contains("mine"), "{shown}");
        assert!(!shown.contains("their-"), "{shown}");
    }
    assert!(!scene.trace().exists(), "the script of the person has run");
    assert_eq!(content(&scene.dir("person")), before);
    assert_eq!(scene.0.count("calls.log", "notification"), told);
    let kept = read(&scene.dir("box/notifications.log"));
    assert!(kept.contains("mine"), "{kept}");
    assert_eq!(files(&scene.dir("box/state/queues")).len(), 1);

    // Without the sandbox, all of that happens. Otherwise the test would see nothing.
    fs::create_dir(scene.dir("elsewhere")).unwrap();
    let said = work(&|words| {
        let mut command = scene.command("elsewhere", words);
        command.env("PEFLEET_WORKTREE", "0");
        command.env_remove("PEFLEET_NOTIFY");
        scene.succeeds(command)
    });
    assert!(said.contains("their-goal"), "{said}");
    assert!(scene.trace().exists());
    assert_ne!(content(&scene.dir("person")), before);
    assert!(scene.0.count("calls.log", "notification") > told);
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let files = fs::read_dir(dir).unwrap();
    files.map(|file| file.unwrap().path()).collect()
}

#[test]
fn what_leads_out_of_a_sandbox_is_refused() {
    let scene = Scene::new();
    let before = content(&scene.0.dir);
    let set = |name: &str, value: &Path| {
        let mut command = scene.in_box(&["init"]);
        command.env(name, value);
        command
    };
    let empty = set("PEFLEET_SANDBOX", Path::new(""));
    scene.refuses(empty, "PEFLEET_SANDBOX is empty");
    let missing = set("PEFLEET_SANDBOX", &scene.dir("bx"));
    scene.refuses(missing, "there is no directory DIR/bx");
    for around in ["person", "person/.local/state/pefleet/queues", ""] {
        let around = set("PEFLEET_SANDBOX", &scene.dir(around));
        scene.refuses(around, "your real queues are noted in");
    }
    for name in [
        "PEFLEET_HOME",
        "PEFLEET_QUEUE",
        "PEFLEET_LOG",
        "PEFLEET_VERDICT_DIR",
        "PEFLEET_WORKTREE_ROOT",
    ] {
        for place in ["person/shop/.pefleet", "box/../person/new"] {
            let why = format!("{name} leads out of the sandbox DIR/box");
            scene.refuses(set(name, &scene.dir(place)), &why);
        }
    }
    assert_eq!(
        content(&scene.dir("person")),
        content_of(&before, &scene.dir("person"))
    );
    assert!(!scene.dir("box/.pefleet").exists());
    assert!(!scene.trace().exists());

    // Links count by where they lead, also those to nothing.
    symlink(scene.dir("person/shop/.pefleet"), scene.dir("box/link")).unwrap();
    symlink(scene.dir("person/nothing"), scene.dir("box/dead")).unwrap();
    for link in ["box/link", "box/dead"] {
        scene.refuses(
            set("PEFLEET_HOME", &scene.dir(link)),
            "PEFLEET_HOME leads out of the sandbox",
        );
    }
    scene.says(&["init"]);
    let conf = scene.dir("box/.pefleet/pefleet.conf");
    symlink(scene.dir("person/shop/.pefleet/pefleet.conf"), &conf).unwrap();
    scene.refuses(scene.in_box(&["list"]), "pefleet.conf leads out");
    assert!(!scene.trace().exists());
    fs::remove_file(&conf).unwrap();
    write(&conf, "PEFLEET_LOG=../person/log\n");
    scene.refuses(scene.in_box(&["list"]), "PEFLEET_LOG leads out");
}

/// Those of a content that are in this directory
fn content_of(
    all: &BTreeMap<PathBuf, (Vec<u8>, i64, i64)>,
    dir: &Path,
) -> BTreeMap<PathBuf, (Vec<u8>, i64, i64)> {
    let inside = all
        .iter()
        .filter(|(path, _)| path.starts_with(dir) && *path != dir);
    inside
        .map(|(path, about)| (path.clone(), about.clone()))
        .collect()
}

#[test]
fn a_goal_of_a_sandbox_stays_in_there() {
    let scene = Scene::new();
    scene.says(&["init"]);
    let shop = scene.dir("person/shop");
    let shop = shop.to_str().unwrap();
    let outside =
        "the directory of the goal leads out of the sandbox DIR/box: DIR/person/shop. Clone";
    scene.refuses(scene.in_box(&["add", "a", "A", "--cwd", shop]), outside);
    scene.refuses(
        scene.in_box(&["add", "a", "A", "--cwd", "../person/shop"]),
        outside,
    );

    // A worktree in here belongs to a repository that is not, and somebody can write a goal by hand.
    let linked = scene.dir("box/linked");
    common::run_git(
        &scene.dir("person/shop"),
        &["worktree", "add", "-q", linked.to_str().unwrap()],
    );
    let goals = json!([{"id": "linked", "prompt": "x", "status": "pending", "cwd": linked},
        {"id": "by-hand", "prompt": "x", "status": "pending", "cwd": shop}]);
    write(
        &scene.dir("box/.pefleet/queue.json"),
        &json!({"version": 1, "goals": goals}).to_string(),
    );
    scene.says(&["run"]);
    let queue: Value = serde_json::from_str(&read(&scene.dir("box/.pefleet/queue.json"))).unwrap();
    for (n, why) in [
        "the repository of the goal leads out",
        "the directory of the goal leads out",
    ]
    .iter()
    .enumerate()
    {
        let reason = queue["goals"][n]["park_reason"]
            .as_str()
            .unwrap_or_else(|| panic!("{queue}"));
        assert!(reason.contains(why), "{reason}");
    }
    assert!(!scene.dir("person/shop.worktrees").exists());

    // A sandbox somewhere in a repository has nothing to do with that one.
    fs::create_dir_all(scene.dir("person/shop/target/try")).unwrap();
    let inside = |words: &[&str]| {
        let mut command = scene.command("person/shop/target/try", words);
        command.env("PEFLEET_SANDBOX", scene.dir("person/shop/target/try"));
        scene.succeeds(command)
    };
    inside(&["init"]);
    inside(&["add", "a", "A"]);
    inside(&["run"]);
    let said = inside(&["state"]);
    assert!(said.contains("not a git repository"), "{said}");
    assert!(!scene.dir("person/shop.worktrees").exists());
}

#[test]
fn nobody_gets_a_worker_in_a_terminal_that_was_not_named() {
    let scene = Scene::new();
    scene.says(&["init"]);
    for words in [&["run"][..], &["tick"], &["start"], &["adopt", "a"]] {
        for empty in [false, true] {
            let mut command = scene.in_box(words);
            match empty {
                true => command.env("PEFLEET_BACKEND", ""),
                false => command.env_remove("PEFLEET_BACKEND"),
            };
            scene.refuses(
                command,
                "name the terminal for the workers: PEFLEET_BACKEND=herdr|",
            );
        }
    }
    let conf = scene.dir("box/.pefleet/pefleet.conf");
    write(&conf, "PEFLEET_BACKEND=herdr\n");
    let mut command = scene.in_box(&["run"]);
    command.env_remove("PEFLEET_BACKEND");
    scene.succeeds(command);
}

/// What a person copies and what a check calls, also if the directory was not absolute or the settings clear the variable
#[test]
fn every_way_back_leads_into_the_sandbox() {
    let scene = Scene::new();
    let mut relative = scene.in_box(&["init"]);
    relative.env("PEFLEET_SANDBOX", "./");
    let said = scene.succeeds(relative);
    assert!(
        said.contains("PEFLEET_SANDBOX=DIR/box pefleet doctor"),
        "{said}"
    );
    let mut named = scene.in_box(&["init"]);
    named.env("PEFLEET_HOME", "second");
    let said = scene.succeeds(named);
    let both = "PEFLEET_SANDBOX=DIR/box PEFLEET_HOME=DIR/box/second pefleet doctor";
    assert!(said.contains(both), "{said}");

    write(
        &scene.dir("box/.pefleet/pefleet.conf"),
        "unset PEFLEET_SANDBOX\nPEFLEET_WORKTREE=0\n",
    );
    let check = scene.dir("box/.pefleet/extensions/look");
    fs::create_dir_all(check.parent().unwrap()).unwrap();
    let text = format!(
        "#!/bin/bash\n'{}' check > \"${{0%/*}}/../../said\" 2>&1\nexit 0\n",
        executable().display()
    );
    script(&check, &text);
    write(
        &scene.dir("box/steps.json"),
        r#"[{"name": "look", "type": "check", "check": "look"}]"#,
    );
    let mut command = scene.in_box(&["extension", "run", "look"]);
    command.env("PEFLEET_SANDBOX", ".");
    scene.succeeds(command);
    let said = read(&scene.dir("box/said"));
    assert!(said.contains("/box/.pefleet\nSANDBOX "), "{said}");

    // An ordinary check gets no such variable, which would be an empty one.
    let check = scene.dir("person/shop/.pefleet/extensions/look");
    fs::create_dir_all(check.parent().unwrap()).unwrap();
    script(&check, "#!/bin/bash\n[ -z \"${PEFLEET_SANDBOX+x}\" ]\n");
    let said = scene.person("person/shop", &["extension", "run", "look"]);
    assert_eq!(said.code, Some(0), "{}{}", said.out, said.err);
}

#[test]
fn queues_of_one_sandbox_see_each_other() {
    let scene = Scene::new();
    for (home, goal) in [("one", "first"), ("two", "second")] {
        scene.parked(&format!("box/{home}"), goal);
        let mut command = scene.in_box(&["run"]);
        command.env("PEFLEET_HOME", home);
        scene.succeeds(command);
    }
    // Somebody has copied the directory, and the note still names the place of the person.
    let home = scene.dir("person/shop/.pefleet");
    let note = json!({"home": home, "dir": scene.dir("person/shop"), "PEFLEET_HOME": null});
    write(&scene.dir("box/state/queues/copy.json"), &note.to_string());
    let said = scene.says(&["inbox"]);
    assert!(said.starts_with("SANDBOX DIR/box: "), "{said}");
    for part in [
        "first",
        "second",
        "DIR/person/shop/.pefleet is not shown: its directory leads out",
    ] {
        assert!(said.contains(part), "no {part:?} in {said}");
    }
    assert!(!said.contains("their-"), "{said}");
    assert!(!scene.trace().exists());

    // The views say where they are, also without any queue.
    for (words, size) in [
        (&["top", "--all"][..], (150, 44)),
        (&["inbox"], (150, 44)),
        (&["top", "--all"], (60, 20)),
        (&["inbox"], (45, 14)),
    ] {
        let mut pty = Pty::like(Kind {
            columns: size.0,
            lines: size.1,
            ..Kind::default()
        });
        let mut command = scene.in_box(words);
        pty.give_to(&mut command);
        let _view = Started(command.spawn().unwrap());
        let screen = pty.wait_until_it_shows("SANDBOX");
        assert!(
            screen.lines().take(2).any(|line| line.contains("SANDBOX")),
            "{screen}"
        );
    }
    let said = scene.person("person/shop", &["inbox"]);
    assert!(!said.out.contains("SANDBOX"), "{}", said.out);
}

#[test]
fn only_a_notifier_of_the_sandbox_is_called() {
    let scene = Scene::new();
    write(
        &scene.dir("box/.pefleet/pefleet.conf"),
        "PEFLEET_WORKTREE=0\n",
    );
    scene.says(&["init"]);
    let text = "#!/bin/bash\necho \"$2\" >> \"$0.said\"\n";
    script(&scene.dir("person/tell"), text);
    script(&scene.dir("box/tell"), text);
    let notify = |goal: &str, program: PathBuf| {
        scene.says(&["add", goal, "Do it"]);
        scene.0.behave(&format!("pf-{goal}"), "human");
        let mut command = scene.in_box(&["run"]);
        command.env("PEFLEET_NOTIFY", program);
        scene.succeeds(command);
    };
    notify("a", scene.dir("person/tell"));
    assert!(!scene.dir("person/tell.said").exists());
    let log = scene.dir("box/notifications.log");
    assert_eq!(read(&log).lines().count(), 1, "{}", read(&log));
    notify("b", scene.dir("box/tell"));
    assert!(scene.dir("box/tell.said").exists());
    assert_eq!(read(&log).lines().count(), 1, "{}", read(&log));
}

/// A server that the call starts would pass it on to places of the person.
#[test]
fn no_terminal_learns_of_the_sandbox() {
    let scene = Scene::new();
    write(
        &scene.dir("box/.pefleet/pefleet.conf"),
        "PEFLEET_WORKTREE=0\n",
    );
    scene.says(&["init"]);
    for terminal in ["herdr", "rex", "tmux", "orca"] {
        let name = format!("PEFLEET_{}", terminal.to_uppercase());
        let seen = scene.dir(&format!("{terminal}.seen"));
        let program = scene.dir(&format!("box/{terminal}"));
        let text = format!(
            "#!/bin/bash\necho \"call ${{PEFLEET_SANDBOX+with it}}\" >> '{}'\nexec '{}' \"$@\"\n",
            seen.display(),
            common::root()
                .join(format!("tests/fake-{terminal}"))
                .display()
        );
        script(&program, &text);
        scene.says(&["add", terminal, "Do it"]);
        let mut command = scene.in_box(&["tick"]);
        command.env("PEFLEET_BACKEND", terminal).env(name, program);
        let said = scene.succeeds(command);
        let seen = read(&seen);
        assert!(seen.contains("call"), "{terminal} was not asked: {said}");
        assert!(!seen.contains("with it"), "{terminal}: {seen}");
    }
}
