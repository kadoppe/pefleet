//! The cards of several queues and of none: whose they are, and what tidies them away. Each queue is found through its
//! repository, without `PEFLEET_HOME`.

use crate::common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use common::{
    Outcome, Silence, Stage, executable, outcome, read, repository, run_git, within, write,
};
use pefleet::flock::flock;
use serde_json::{Value, json};

const MONTH: i64 = 31 * 86400;

struct Scene(Stage);

impl Scene {
    /// Two projects, which have a goal of the same name at a gate
    fn new() -> Scene {
        let scene = Scene(Stage::new());
        for name in ["web", "infra"] {
            repository(&scene.dir(name));
            scene.gate_since(name, 900);
        }
        scene.card("Old or new?");
        scene
    }

    fn dir(&self, name: &str) -> PathBuf {
        self.0.dir.join(name)
    }

    fn gate_since(&self, name: &str, since: i64) {
        let goals = json!([{"id": "a", "prompt": "Do it", "status": "gate", "gate_since": since,
            "steps": [{"name": "impl", "prompt": "I", "done_when": {"artifacts": ["plan.md"]}},
                {"name": "look", "type": "gate"}], "step": 1, "cwd": self.dir(name)}]);
        let queue = json!({"version": 1, "goals": goals});
        write(
            &self.dir(name).join(".pefleet/queue.json"),
            &queue.to_string(),
        );
    }

    fn card(&self, title: &str) {
        let card =
            json!({"title": title, "about": "A", "decide": "D", "recommend": "R", "unsure": "U"});
        write(&self.dir("card.json"), &card.to_string());
    }

    fn run(&self, place: &str, words: &[&str]) -> Outcome {
        outcome(&self.0, self.command(place, words), "")
    }

    fn command(&self, place: &str, words: &[&str]) -> Command {
        let dir = self.dir(place);
        fs::create_dir_all(&dir).unwrap();
        let mut command = self.0.command(executable(), "herdr");
        command.env_remove("PEFLEET_HOME");
        command.env("CLAUDE_CONFIG_DIR", self.dir("claude"));
        command.current_dir(&dir).env("PWD", &dir).args(words);
        command
    }

    #[track_caller]
    fn says(&self, place: &str, words: &[&str]) -> String {
        let said = self.run(place, words);
        assert_eq!(said.code, Some(0), "{}", said.err);
        said.out
    }

    fn cards(&self) -> PathBuf {
        self.dir("state-home/pefleet/cards")
    }

    fn open(&self) -> Vec<PathBuf> {
        json_files(&self.cards())
    }

    fn closed(&self) -> Vec<PathBuf> {
        json_files(&self.cards().join("closed"))
    }

    /// Change something in the only open card.
    fn edit(&self, key: &str, value: Value) {
        let open = self.open();
        assert_eq!(open.len(), 1, "{open:?}");
        let mut card: Value = serde_json::from_str(&read(&open[0])).unwrap();
        card[key] = value;
        write(&open[0], &card.to_string());
    }
}

fn json_files(dir: &Path) -> Vec<PathBuf> {
    let files = fs::read_dir(dir).into_iter().flatten();
    let files = files.map(|file| file.unwrap().path());
    files
        .filter(|path| path.extension().is_some_and(|end| end == "json"))
        .collect()
}

const ABOUT_GOAL: [&str; 4] = ["card", "--goal", "a", "../card.json"];

#[test]
fn two_projects_can_have_the_same_names() {
    let scene = Scene::new();
    assert_eq!(
        scene.says("web", &ABOUT_GOAL),
        "card \"Old or new?\" (1 card is open in this queue)\n"
    );
    scene.says("infra", &ABOUT_GOAL);
    // Neither is a question with the name of a goal the same as that goal.
    scene.says("web", &["card", "a", "../card.json"]);
    let said = scene.says("elsewhere", &["card", "a", "../card.json"]);
    assert!(said.contains("1 card is open in this directory"), "{said}");
    assert_eq!(scene.open().len(), 4);

    scene.says("web", &["card", "--close", "--goal", "a"]);
    assert_eq!((scene.open().len(), scene.closed().len()), (3, 1));
    let again = scene.run("web", &["card", "--close", "--goal", "a"]);
    assert_eq!(again.code, Some(1));
    assert!(
        again.err.contains("There is one in DIR/infra/.pefleet"),
        "{}",
        again.err
    );

    // Only the person can read them.
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&scene.cards()), 0o700);
    assert!(scene.open().iter().all(|card| mode(card) == 0o600));
}

#[test]
fn a_better_text_is_the_same_question_and_a_later_stop_another_one() {
    let scene = Scene::new();
    scene.says("web", &ABOUT_GOAL);
    scene.edit("asked_at", json!(5));
    scene.card("Better");
    scene.says("web", &ABOUT_GOAL);
    let card: Value = serde_json::from_str(&read(&scene.open()[0])).unwrap();
    assert_eq!(
        (&card["title"], &card["asked_at"]),
        (&json!("Better"), &json!(5))
    );
    assert!(scene.closed().is_empty());

    scene.gate_since("web", 1000);
    scene.says("web", &ABOUT_GOAL);
    let card: Value = serde_json::from_str(&read(&scene.open()[0])).unwrap();
    assert!(card["asked_at"].as_i64() > Some(5), "{card}");
    assert_eq!(scene.closed().len(), 1);
}

#[test]
fn files_that_the_step_had_to_write_count_as_work() {
    let scene = Scene::new();
    write(&scene.dir("web/plan.md"), "one\n");
    scene.says("web", &ABOUT_GOAL);
    assert!(!scene.says("web", &["inbox"]).contains("has changed"));
    write(&scene.dir("web/plan.md"), "two\n");
    let shown = scene.says("web", &["inbox"]);
    assert!(shown.contains("The work has changed"), "{shown}");
}

#[test]
fn what_is_over_is_tidied_away_but_only_for_a_queue_that_says_so() {
    let scene = Scene::new();
    scene.says("web", &ABOUT_GOAL);
    let queue = scene.dir("web/.pefleet/queue.json");
    let whole = read(&queue);

    // Nobody knows how the goal is, so its card stays, and the inbox says so.
    write(&queue, "{");
    scene.says("web", &["card", "other", "../card.json"]);
    assert_eq!((scene.open().len(), scene.closed().len()), (2, 0));
    let shown = scene.says("web", &["inbox"]);
    assert!(shown.contains("web: cannot read queue.json"), "{shown}");
    assert!(
        shown.contains("Nobody can see here how this goal is now."),
        "{shown}"
    );
    write(&queue, &whole);

    // Another queue does not judge it, also when it is over.
    scene.gate_since("web", 1000);
    scene.says("infra", &ABOUT_GOAL);
    assert_eq!((scene.open().len(), scene.closed().len()), (3, 0));
    scene.says("web", &["card", "--close", "other"]);
    assert_eq!((scene.open().len(), scene.closed().len()), (1, 2));
}

#[test]
fn what_is_old_goes_when_nobody_can_need_it() {
    let scene = Scene::new();
    scene.says("web", &ABOUT_GOAL);
    let now = common::now();
    scene.edit("asked_at", json!(now - MONTH));
    let old = scene
        .cards()
        .join(format!("closed/x-card-y.{}.json", now - MONTH));
    write(&old, "{}");
    scene.says("infra", &ABOUT_GOAL);
    // The queue of the old card is still there.
    assert_eq!(scene.open().len(), 2);
    assert!(!old.exists());
    fs::rename(scene.dir("web"), scene.dir("moved")).unwrap();
    scene.says("infra", &ABOUT_GOAL);
    assert_eq!((scene.open().len(), scene.closed().len()), (1, 1));
}

#[test]
fn a_damaged_file_hides_nothing_else() {
    let scene = Scene::new();
    scene.says("web", &ABOUT_GOAL);
    let damaged = scene.cards().join("damaged.json");
    write(&damaged, "{\"name\": ");
    // A file that a later version may keep beside a card, and a copy of one
    let card = scene
        .open()
        .into_iter()
        .find(|card| *card != damaged)
        .unwrap();
    write(&card.with_extension("answer.json"), "{}");
    fs::copy(&card, scene.cards().join("copy.json")).unwrap();
    let shown = scene.says("web", &["inbox"]);
    assert_eq!(shown.matches("Old or new?").count(), 1, "{shown}");
    scene.says("web", &["card", "other", "../card.json"]);
    assert!(damaged.exists());
}

/// Also without any queue in sight
#[test]
fn a_card_of_a_queue_that_is_not_known_here_is_shown_with_a_doubt() {
    let scene = Scene::new();
    scene.says("web", &ABOUT_GOAL);
    let shown = scene.says("elsewhere", &["inbox"]);
    assert!(shown.contains("Old or new?"), "{shown}");
    assert!(
        shown.contains("Nobody can see here how this goal is now."),
        "{shown}"
    );
}

#[test]
fn the_list_does_not_wait_for_git() {
    let scene = Scene::new();
    let web = scene.dir("web");
    run_git(&web, &["branch", "work"]);
    let queue = web.join(".pefleet/queue.json");
    let mut goals: Value = serde_json::from_str(&read(&queue)).unwrap();
    goals["goals"][0]["repo"] = json!(web);
    goals["goals"][0]["branch"] = json!("work");
    write(&queue, &goals.to_string());
    let tip = run_git(&web, &["rev-parse", "work"]);
    let words = [
        "card",
        "--goal",
        "a",
        "--commit",
        tip.trim(),
        "../card.json",
    ];
    scene.says("web", &words);
    let inbox = || {
        let mut command = scene.command("elsewhere", &["inbox"]);
        command.env("PEFLEET_HOME", web.join(".pefleet"));
        outcome(&scene.0, command, "").out
    };
    let shown = inbox();
    assert!(shown.contains("Old or new?"), "{shown}");
    assert!(!shown.contains("git has not answered"), "{shown}");
    let silence = Silence::new(&web);
    let shown = inbox();
    silence.end();
    assert!(shown.starts_with("1 needs you\n"), "{shown}");
    assert!(shown.contains("Old or new?"), "{shown}");
    assert!(shown.contains("git has not answered"), "{shown}");
}

#[test]
fn another_way_to_the_same_directory_changes_nothing() {
    let scene = Scene::new();
    let queue = scene.dir("web/.pefleet/queue.json");
    write(
        &queue,
        &read(&queue).replace("plan.md", "{{state}}/plan.md"),
    );
    write(&scene.dir("web/.pefleet/goals/a/plan.md"), "one\n");
    std::os::unix::fs::symlink(scene.dir("web"), scene.dir("link")).unwrap();
    let run = |home: &str, words: &[&str]| {
        let mut command = scene.command("elsewhere", words);
        command.env("PEFLEET_HOME", scene.dir(home));
        let said = outcome(&scene.0, command, "");
        assert_eq!(said.code, Some(0), "{}", said.err);
        said.out
    };
    run("link/.pefleet", &ABOUT_GOAL);
    let shown = run("web/.pefleet", &["inbox"]);
    assert!(shown.contains("Old or new?"), "{shown}");
    assert!(!shown.contains("has changed"), "{shown}");
}

#[test]
fn a_question_can_be_closed_also_when_its_place_is_another_one_by_now() {
    let scene = Scene::new();
    let ask = ["card", "ask", "../card.json"];
    let close = ["card", "--close", "ask"];
    scene.says("later", &ask);
    write(
        &scene.dir("later/.pefleet/queue.json"),
        "{\"version\": 1, \"goals\": []}",
    );
    repository(&scene.dir("later"));
    scene.says("later", &close);
    assert!(scene.open().is_empty());

    scene.says("gone", &ask);
    // As long as the directory is there, the question belongs to it.
    assert_eq!(scene.run("web", &close).code, Some(1));
    fs::remove_dir(scene.dir("gone")).unwrap();
    scene.says("web", &close);
    assert!(scene.open().is_empty());

    // If nobody closes it, it goes too.
    scene.says("gone", &ask);
    fs::remove_dir(scene.dir("gone")).unwrap();
    scene.edit("asked_at", json!(common::now() - MONTH));
    scene.says("web", &ABOUT_GOAL);
    assert_eq!(scene.open().len(), 1);
}

#[test]
fn a_card_that_waits_for_another_command_ends_when_it_is_told_to() {
    let scene = Scene::new();
    scene.says("web", &["card", "one", "../card.json"]);
    let lock = fs::File::open(scene.cards().join(".lock")).unwrap();
    flock(&lock, libc::LOCK_EX).unwrap();
    let mut command = scene.command("web", &["card", "two", "../card.json"]);
    let mut card = common::start_with_usual_signals(&mut command);
    std::thread::sleep(Duration::from_millis(500));
    assert!(card.0.try_wait().unwrap().is_none(), "it does not wait");
    // SAFETY: kill touches no memory.
    unsafe { libc::kill(card.0.id() as i32, libc::SIGTERM) };
    assert!(within(Duration::from_secs(5), || card
        .0
        .try_wait()
        .unwrap()
        .is_some()));
    assert_eq!(card.wait().unwrap().code(), Some(143));
    assert_eq!(scene.open().len(), 1);
}
