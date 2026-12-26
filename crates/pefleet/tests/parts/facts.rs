//! What is looked up for the kernel. What follows from it is in `spec/`.

use crate::common;

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::{DAY, Session, Silence, Stage, commit, repository, run_git, script, write};
use pefleet::cards::{Cards, Place};
use pefleet::facts::{arrived, branch_tip, changes, head, supply, uncommitted};
use pefleet::settings::{Given, Settings};
use pefleet_kernel::cards::{Asks, Card, Nothing, Stop};
use pefleet_kernel::{Facts, Need, Queue, Record, Said, Screen, Transcript};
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
        fs::create_dir(stage.home()).unwrap();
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
    // A worker can declare its step and then stop at a dialog.
    s.screen(&[DONE]);
    s.stage.agent("pf-a", "blocked 2");
    assert_eq!(s.facts(Need::Screen).screen, Some(Screen::Done));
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
    // A later step, whose work may be on any branch
    s.goal["steps"] = json!([{"name": "impl"}, {"name": "split", "any_branch": true}]);
    s.goal["step"] = 1.into();
    assert_eq!(s.unmet(), ["uncommitted changes: 1"]);

    s.goal["done_when"]["artifacts"] = json!([absolute]);
    run_git(&s.dir, &["switch", "-q", "--detach"]);
    commit(&s.dir, "draft");
    let missing = format!("missing artifact: {}", absolute.display());
    let detached = "the worktree is not on any branch (detached HEAD)";
    assert_eq!(s.unmet(), [detached], "also if any branch will do");
    s.goal["steps"] = json!(null);
    s.goal["step"] = json!(null);
    assert_eq!(s.unmet(), [&missing, detached]);

    s.settings = s
        .stage
        .settings_for_rounds(&[("PEFLEET_REQUIRE_COMMIT", "0")]);
    write(&absolute, "");
    assert!(s.unmet().is_empty());
}

#[test]
fn a_worker_has_to_say_whether_it_asks_something() {
    let mut s = Scene::new();
    // Where the cards are
    s.settings.given = Some(Given {
        environment: [("HOME".into(), s.stage.dir.to_path_buf().into())].into(),
        executable: "pefleet".into(),
        arguments: Vec::new(),
        dir: s.stage.dir.to_path_buf(),
    });
    s.goal["step"] = json!(0);
    s.goal["step_started_at"] = json!(900);
    s.goal["steps"] = json!([{"name": "design", "prompt": "D"},
        {"name": "decisions", "type": "gate", "only_if_asked": true}, {"name": "impl", "prompt": "I"}]);
    let queue = json!({"version": 1, "goals": [s.goal]});
    write(&s.stage.home().join("queue.json"), &queue.to_string());
    let asks = |s: &Scene| s.facts(Need::Asks).asks.unwrap();
    assert_eq!(asks(&s), Asks::Unsaid);
    let unmet = s.unmet();
    assert!(
        matches!(&unmet[..], [one] if one.ends_with(" card --goal a --nothing-open")),
        "{unmet:?}"
    );

    // With this, the goal stops there anyway.
    s.goal["ask_person"] = json!(true);
    assert!(s.unmet().is_empty());
    s.goal["ask_person"] = Value::Null;

    let cards = Cards::of(s.settings.given.as_ref()).unwrap();
    let place = Place::of(&s.settings).unwrap();
    let home = place.home.clone().unwrap();
    let said = Nothing::of(&s.queue().goals()[0], home, None, 950).unwrap();
    cards.lock(|| false).unwrap().write_nothing(&said).unwrap();
    assert_eq!(asks(&s), Asks::Nothing);
    assert!(s.unmet().is_empty());
    // It was about the turn before.
    s.goal["step_started_at"] = json!(960);
    assert_eq!(asks(&s), Asks::Unsaid);
    assert_eq!(s.unmet().len(), 1);

    let card = Card {
        stop: Stop::ahead(&s.queue().goals()[0]),
        ..place.card("a", true, 970)
    };
    cards.lock(|| false).unwrap().write(&card).unwrap();
    assert_eq!(asks(&s), Asks::Card);
    assert!(s.unmet().is_empty());
    // What nobody can read says nothing.
    for file in fs::read_dir(s.stage.dir.join(".local/state/pefleet/cards")).unwrap() {
        let file = file.unwrap().path();
        if file.extension().is_some_and(|end| end == "json") {
            write(&file, "{\"nothing_open\": tr");
        }
    }
    assert_eq!(asks(&s), Asks::Unsaid);
}

#[test]
fn git_that_does_not_answer_does_not_say_that_the_work_is_finished() {
    if Silence::run_elsewhere() {
        return;
    }
    let mut s = Scene::new();
    s.settings.git_limit = Duration::from_millis(300);
    let queue = s.queue();
    let goal = &queue.goals()[0];
    let silence = Silence::new(&s.dir);
    let why = format!("git does not answer in {}", s.dir.display());
    assert!(s.facts(Need::Unmet).git_silent);
    assert!(s.facts(Need::Commit).git_silent);
    assert_eq!(uncommitted(&s.settings, goal), Err(why));
    assert_eq!(changes(&s.settings, goal), None);
    assert_eq!(branch_tip(&s.settings, goal), "");
    assert_eq!(head(&s.settings, goal), "");
    silence.end();
    assert_eq!(head(&s.settings, goal).len(), 40);

    // Only the look at the files hangs.
    write(&s.dir.join("draft"), "");
    let hook = s.stage.dir.join("watches-files");
    script(&hook, "#!/bin/bash\nsleep 20");
    run_git(
        &s.dir,
        &["config", "core.fsmonitor", hook.to_str().unwrap()],
    );
    let start = Instant::now();
    assert!(s.facts(Need::Unmet).git_silent);
    assert!(start.elapsed() < Duration::from_secs(15));
    run_git(&s.dir, &["config", "--unset", "core.fsmonitor"]);
    s.settings.git_limit = Duration::from_secs(60);
    assert_eq!(s.unmet(), ["uncommitted changes: 1"]);

    // It answers, but cannot tell.
    write(&s.dir.join(".git/index"), "no index");
    assert!(s.facts(Need::Unmet).git_silent);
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
        said: Some(Said::Answer { at: DAY + 1002 }),
        ..Transcript::default()
    };
    let answers = |about| Session::new(1000, TOKEN).answers(1001, "t1", about);
    let (at, until) = (DAY + 1001, Some(DAY + 9000));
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
        (
            Session::new(1000, TOKEN).meets_limit(1001, Some(9000)),
            Transcript {
                last: DAY + 1001,
                said: Some(Said::Limit { at, until }),
                ..Transcript::default()
            },
        ),
    ];
    for (session, mut expected) in cases {
        expected.path = s.records(&session);
        assert_eq!(s.facts(Need::Record).record, Some(Record::Found(expected)));
    }
}

/// The queue still names the record of the attempt before, whose worker got another token.
#[test]
fn the_record_of_the_attempt_before_does_not_count() {
    let mut s = Scene::new();
    s.goal["transcript"] = s
        .records(&Session::new(1000, "ffff").says(1001, "x"))
        .into();
    s.goal["transcript_token"] = "ffff".into();
    assert_eq!(s.facts(Need::Record).record, Some(Record::None));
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
