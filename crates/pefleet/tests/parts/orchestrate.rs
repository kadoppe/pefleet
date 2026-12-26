//! The command `orchestrate`, with stand-ins for the agent and the terminals.

use crate::common;

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use common::{Outcome, Session, Stage, executable, outcome, put, read, repository, run_git, write};
use serde_json::{Value, json};

const ID: &str = "0a1b";
const NAME: &str = "pefleet: repo";

/// A repository `repo` with a queue and a linked worktree `linked`
struct Scene(Stage);

impl Scene {
    fn new() -> Self {
        let stage = Stage::outside();
        let repo = stage.dir.join("repo");
        repository(&repo);
        run_git(&repo, &["worktree", "add", "-q", "--detach", "../linked"]);
        write(
            &repo.join(".pefleet/queue.json"),
            r#"{"version": 1, "goals": []}"#,
        );
        Scene(stage)
    }

    fn command(&self, words: &[&str]) -> Command {
        let mut command = self.0.command(executable(), "herdr");
        command.env_remove("PEFLEET_HOME");
        command.current_dir(self.0.dir.join("linked/sub"));
        command.arg("orchestrate").args(words);
        command
    }

    fn run(&self, words: &[&str]) -> Outcome {
        outcome(&self.0, self.command(words), "")
    }

    fn with(&self, variables: &[(&str, &str)]) -> Outcome {
        let mut command = self.command(&[]);
        command.envs(variables.iter().copied());
        outcome(&self.0, command, "")
    }

    /// What the agent was started with: its PID, its directory, its input, and its arguments
    fn started(&self) -> Option<Vec<String>> {
        let lines = fs::read_to_string(self.0.stub.join("claude-started")).ok()?;
        let dir = self.0.dir.to_string_lossy().into_owned();
        let lines = lines.replace(&dir, "DIR");
        Some(lines.lines().map(String::from).collect())
    }

    /// The arguments after those that are always there
    fn more(&self) -> Vec<String> {
        self.started().unwrap().split_off(7)
    }

    fn runs(&self, sessions: &Value) {
        let file = self.0.stub.join("claude-sessions.json");
        write(&file, &sessions.to_string());
    }

    /// The transcript of a session in the main checkout, with the names that it had
    fn session(&self, id: &str, session: Session, names: &[&str]) -> PathBuf {
        let dir = self.0.dir.join("repo").to_string_lossy().into_owned();
        let dir = dir.replace(|c: char| !c.is_ascii_alphanumeric(), "-");
        let file = self.0.dir.join("projects").join(dir);
        let file = file.join(format!("{id}.jsonl"));
        let titles = names
            .iter()
            .map(|name| json!({"type": "custom-title", "customTitle": name, "sessionId": id}));
        let titles: String = titles.map(|title| format!("{title}\n")).collect();
        write(&file, &(session.text() + &titles));
        file
    }
}

#[test]
fn pefleet_becomes_the_agent() {
    let scene = Scene::new();
    let mut command = scene.command(&["--model", "sonnet", "How is it  going?"]);
    let mut child = command.stdin(Stdio::piped()).spawn().unwrap();
    let typed = std::io::Write::write_all(&mut child.stdin.take().unwrap(), b"typed\n");
    typed.unwrap();
    let pid = child.id().to_string();
    assert_eq!(child.wait().unwrap().code(), Some(7), "that of the agent");
    let text = include_str!("../texts/briefing.txt")
        .replace("PROGRAM", &pefleet::drivers::program::quoted(&executable()));
    let briefing = text.trim_end();
    // The arguments for workers are not among them.
    let expected = [
        &pid,
        "DIR/repo",
        "typed",
        "--name",
        NAME,
        "--append-system-prompt",
        briefing,
        "--model",
        "sonnet",
        "How is it  going?",
    ];
    assert_eq!(scene.started().unwrap(), expected);
}

#[test]
fn another_place_and_another_name() {
    let stage = Stage::outside();
    put(&stage, &json!([]));
    let mut command = stage.command(executable(), "herdr");
    command.arg("orchestrate");
    command.env("PEFLEET_ORCHESTRATE_NAME", "my own");
    outcome(&stage, command, "");
    let started = read(&stage.stub.join("claude-started"));
    assert!(started.contains("\n--name\nmy own\n"), "{started}");
    let home = stage.home().display().to_string();
    let help = format!(
        "`PEFLEET_HOME={home} {} help` lists",
        pefleet::drivers::program::quoted(&executable())
    );
    assert!(started.contains(&help), "{started}");
}

#[test]
fn there_is_one_for_each_queue() {
    let scene = Scene::new();
    let other = json!({"name": "pefleet: other", "cwd": "/o", "pid": 1, "sessionId": "x"});
    let here = json!({"name": NAME, "cwd": "/somewhere", "pid": 23, "sessionId": ID});
    scene.runs(&json!([other, here]));
    let found = scene.with(&[("HERDR_TAB_ID", "w1:t1")]);
    let expected = "pefleet: the session \"pefleet: repo\" is running already, in /somewhere (process 23)\nIf that one is for another queue, set PEFLEET_ORCHESTRATE_NAME in DIR/repo/.pefleet/pefleet.conf\n";
    assert_eq!((found.code, &*found.err), (Some(1), expected));

    let mut behind = here;
    behind["id"] = json!("ab12");
    scene.runs(&json!([behind]));
    let found = scene.run(&[]);
    let how = "(in the background, open it with: claude attach ab12)";
    assert!(found.err.contains(how), "{}", found.err);
    assert_eq!(scene.started(), None);
    assert_eq!(scene.0.count("calls.log", "tab "), 0);
}

#[test]
fn the_latest_one_that_has_ended_goes_on() {
    let scene = Scene::new();
    scene.session("renamed", Session::new(900, "t"), &[NAME, "mine"]);
    scene.session("untitled", Session::new(900, "t"), &[]);
    scene.session("empty", Session(vec![]), &[NAME]);
    scene.session("running", Session::new(900, "t"), &[NAME]);
    scene.runs(&json!([{"name": "new name", "cwd": "/r", "pid": 1, "sessionId": "running"}]));
    scene.run(&[]);
    assert_eq!(scene.more(), [""; 0]);

    let before = scene.session("before", Session::new(100, "t"), &["old", NAME]);
    scene.session(ID, Session::new(200, "t"), &[NAME]);
    // Bookkeeping changes the file later than the last message.
    let file = fs::File::options().append(true).open(before).unwrap();
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
    file.set_modified(later).unwrap();
    scene.run(&["hi"]);
    assert_eq!(scene.more(), ["--resume", ID, "hi"]);

    // One of them may be the running one that does not say which it is.
    scene.runs(&json!([{"name": "new name", "cwd": "/r", "pid": 1}]));
    scene.run(&[]);
    assert_eq!(scene.more(), [""; 0]);
    scene.runs(&json!([]));

    for word in ["-c", "--continue", "-rx", "--resume=x", "--session-id"] {
        scene.run(&[word, "x"]);
        assert_eq!(scene.more(), [word, "x"]);
    }
}

#[test]
fn without_a_list_nothing_is_resumed() {
    let scene = Scene::new();
    scene.session(ID, Session::new(200, "t"), &[NAME]);
    write(&scene.0.stub.join("claude-old"), "");
    let found = scene.run(&[]);
    let why = "pefleet: Claude Code does not say which sessions are running, so it does not resume an earlier one\n";
    assert_eq!(found.err, why);
    assert_eq!(scene.more(), [""; 0]);
}

#[test]
fn the_tab_gets_the_name() {
    let scene = Scene::new();
    let calls = || {
        let of_herdr = scene.0.calls("calls.log");
        let of_rex = scene.0.calls("rex-calls.log");
        let calls: Vec<String> = of_herdr.into_iter().chain(of_rex).collect();
        for log in ["calls.log", "rex-calls.log"] {
            write(&scene.0.stub.join(log), "");
        }
        calls
    };
    let herdr = ("HERDR_TAB_ID", "w1:t2");
    let rex = ("REX_BLOCK", "block:3");
    let in_herdr = "tab rename w1:t2 pefleet: repo";
    let in_rex = [
        "window rename pefleet: repo",
        "renamed the window of block:3",
    ];
    assert_eq!(scene.with(&[]).err, "");
    assert_eq!(calls(), [""; 0]);
    assert_eq!(scene.with(&[herdr]).err, "");
    assert_eq!(calls(), [in_herdr]);
    // The setting says herdr.
    assert_eq!(scene.with(&[rex]).err, "");
    assert_eq!(calls(), in_rex);
    assert_eq!(scene.with(&[herdr, rex]).err, "");
    assert_eq!(calls(), [in_herdr, in_rex[0], in_rex[1]]);

    write(&scene.0.stub.join("no-tab-rename"), "");
    let found = scene.with(&[herdr, rex]);
    let why = "pefleet: cannot name the tab: tab_not_found\npefleet: cannot name the tab: rex: no such window\n";
    assert_eq!((found.code, &*found.err), (Some(7), why));
}

#[test]
fn what_is_missing_is_named() {
    let scene = Scene::new();
    let found = scene.with(&[("PEFLEET_CLAUDE", "/no/claude")]);
    assert_eq!(found.code, Some(1));
    let why = "\npefleet: cannot run /no/claude: ";
    assert!(found.err.contains(why), "{}", found.err);
    fs::remove_file(scene.0.dir.join("repo/.pefleet/queue.json")).unwrap();
    let found = scene.run(&[]);
    assert!(found.err.contains("no queue at"), "{}", found.err);
    assert_eq!(scene.started(), None);
}

#[test]
fn queue_delegation_on_start_and_resume() {
    for question in [
        "Draft a release workflow patch and automatic approval condition in scratch and run tests while the issue awaits approval.",
        "Inspect the queue and prepare a card.",
    ] {
        let scene = Scene::new();
        scene.runs(&json!([]));
        let text = include_str!("../texts/briefing.txt")
            .replace("PROGRAM", &pefleet::drivers::program::quoted(&executable()));
        let briefing = text.trim_end();
        scene.run(&[question]);
        assert_eq!(scene.started().unwrap()[6..], [briefing, question]);

        scene.session(ID, Session::new(200, "t"), &[NAME]);
        for words in [vec![question], vec!["--resume", ID, question]] {
            scene.run(&words);
            assert_eq!(
                scene.started().unwrap()[5..],
                ["--append-system-prompt", briefing, "--resume", ID, question]
            );
        }
    }
}
