//! What is looked up for the kernel. What follows from it is in `spec/`.

mod common;

use std::path::PathBuf;

use common::{DAY, Session, Stage, commit, repository, run_git, write};
use pefleet::facts::{arrived, supply};
use pefleet::settings::Settings;
use pefleet_kernel::{Facts, Need, Queue, Record, Screen, Transcript};
use serde_json::{Value, json};

const TOKEN: &str = "0a1b";

/// A worker pf-a under Herdr, which works in the repository `repo` on the branch main
struct Scene {
    stage: Stage,
    settings: Settings,
    dir: PathBuf,
    goal: Value,
}

impl Scene {
    fn new() -> Self {
        let stage = Stage::new();
        let dir = stage.dir.join("repo");
        repository(&dir);
        // For the answers of the terminal
        std::fs::create_dir(stage.home()).unwrap();
        stage.agent("pf-a", "idle 1");
        let goal = json!({
            "id": "a", "prompt": "x", "status": "running", "token": TOKEN, "started_at": DAY + 1000,
            "cwd": dir, "workdir": dir, "worktree": dir, "repo": dir, "branch": "main",
            "pane": "w1:p1", "workspace": "w1"
        });
        Scene {
            settings: stage.settings_for_rounds(&[]),
            stage,
            dir,
            goal,
        }
    }

    fn screen(&self, lines: &[&str]) {
        write(&self.stage.stub.join("out/pf-a"), &lines.join("\n"));
    }

    fn records(&self, session: &Session) -> String {
        let dir = self.dir.to_str().unwrap();
        let name = dir.replace(|c: char| !c.is_ascii_alphanumeric(), "-");
        let file = self.stage.dir.join("projects").join(name).join("s.jsonl");
        write(&file, &session.text());
        file.to_str().unwrap().into()
    }

    fn queue(&self) -> Queue {
        Queue::from_json(json!({"goals": [self.goal]})).unwrap()
    }

    fn facts(&self, need: Need) -> Facts {
        let mut facts = Facts::default();
        supply(&self.settings, &self.queue().goals()[0], need, &mut facts).unwrap();
        facts
    }

    fn unmet(&self) -> Vec<String> {
        self.facts(Need::Unmet).unmet.unwrap()
    }

    fn arrived(&self) -> bool {
        arrived(&self.settings, &self.queue().goals()[0])
    }
}

#[test]
fn last_declaration_counts() {
    const DONE: &str = "⏺ PEFLEET_DONE: a 0a1b";
    const HUMAN: &str = "⏺ PEFLEET_NEED_HUMAN: 0a1b  which one?";
    let human = |after_done| Screen::Human {
        human: "which one?".into(),
        after_done,
    };
    let s = Scene::new();
    let others = ["⏺ PEFLEET_DONE: a ffff", "⏺ PEFLEET_NEED_HUMAN: ffff"];
    let cases: [(&[&str], Screen); 6] = [
        (&["❯ with `a` and `0a1b`"], Screen::Nothing),
        (&others, Screen::Nothing),
        (&[DONE, "", "❯ "], Screen::Done),
        (&[HUMAN], human(false)),
        (&[DONE, HUMAN], human(true)),
        (&[HUMAN, DONE], Screen::Done),
    ];
    for (screen, expected) in cases {
        s.screen(screen);
        assert_eq!(s.facts(Need::Screen).screen, Some(expected), "{screen:?}");
    }
}

#[test]
fn conditions_that_are_not_met() {
    let mut s = Scene::new();
    let absolute = s.stage.dir.join("design.md");
    s.goal["done_when"]["artifacts"] = json!(["sub/keep.txt"]);
    assert!(s.unmet().is_empty());
    s.goal["done_when"]["artifacts"] = json!(["report.md"]);
    run_git(&s.dir, &["switch", "-q", "-c", "elsewhere"]);
    write(&s.dir.join("draft"), "");
    let missing = format!("missing artifact: {}", s.dir.join("report.md").display());
    let elsewhere = "the worktree is not on the branch of the goal (main) but on elsewhere";
    assert_eq!(s.unmet(), [&missing, elsewhere, "uncommitted changes: 1"]);

    s.goal["done_when"]["artifacts"] = json!([absolute]);
    run_git(&s.dir, &["switch", "-q", "--detach"]);
    commit(&s.dir, "draft");
    let missing = format!("missing artifact: {}", absolute.display());
    let detached = "the worktree is not on any branch (detached HEAD)";
    assert_eq!(s.unmet(), [&missing, detached]);

    s.settings = s
        .stage
        .settings_for_rounds(&[("PEFLEET_REQUIRE_COMMIT", "0")]);
    write(&absolute, "");
    assert!(s.unmet().is_empty());
}

#[test]
fn the_record_tells_what_is_still_open() {
    let s = Scene::new();
    assert_eq!(s.facts(Need::Record).record, Some(Record::None));
    let request = Session::new(1000, TOKEN)
        .calls(1001, "t1", "Read", json!({}))
        .calls(1002, "t2", "Bash", json!({}));
    let plain = Transcript {
        last: DAY + 1002,
        tools: "Bash,Read".into(),
        ..Transcript::default()
    };
    let answers = |about| Session::new(1000, TOKEN).answers(1001, "t1", about);
    let cases = [
        (request, plain),
        (
            answers(json!({"backgroundTaskId": "b1"})),
            Transcript {
                last: DAY + 1001,
                background: true,
                ..Transcript::default()
            },
        ),
        (
            answers(json!({"isAsync": true, "agentId": "g1"})),
            Transcript {
                last: DAY + 1001,
                agents: true,
                ..Transcript::default()
            },
        ),
        (
            Session::new(1000, TOKEN).asks(1001),
            Transcript {
                last: DAY + 1001,
                model: true,
                ..Transcript::default()
            },
        ),
    ];
    for (session, mut expected) in cases {
        expected.path = s.records(&session);
        assert_eq!(s.facts(Need::Record).record, Some(Record::Found(expected)));
    }
}

#[test]
fn a_command_is_a_living_process_of_the_agent() {
    let mut s = Scene::new();
    for (command, runs) in [(Some("S"), true), (Some("Z"), false), (None, false)] {
        s.stage.processes("w1:p1", command);
        assert_eq!(s.facts(Need::Commands).commands, Some(runs), "{command:?}");
    }
    s.stage.processes("w1:p1", Some("S"));
    s.settings = s
        .stage
        .settings_for_rounds(&[("PEFLEET_PS", "/nonexistent/ps")]);
    let unknown = s.facts(Need::Commands).commands;
    assert_eq!(unknown, Some(false), "the processes are unknown");
}

#[test]
fn request_that_arrived_is_on_the_screen_or_in_the_record() {
    let s = Scene::new();
    s.screen(&["❯ with `a` and `ffff`"]);
    assert!(!s.arrived());
    s.screen(&["❯ with `a` and `0a1b`"]);
    assert!(s.arrived());
    s.screen(&[]);
    s.records(&Session::new(1000, TOKEN));
    assert!(s.arrived());
}
