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
        let scene = Scene(Stage::outside());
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
        let card = json!({"title": title, "about": "A", "decide": "D", "recommend": "R", "purpose":"Check the change","progress":"Built","obstacle":"Review pending","reason":"Checks passed","waits":"Release pending","unsure": "U"});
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

    /// The only open card
    #[track_caller]
    fn the_card(&self) -> Value {
        let open = self.open();
        assert_eq!(open.len(), 1, "{open:?}");
        serde_json::from_str(&read(&open[0])).unwrap()
    }

    /// The person answers the only open card, as `inbox` writes it.
    fn answer(&self, answer: &str, text: &str, at: i64) {
        let card = self.the_card();
        let mut answers = card["answers"].as_array().cloned().unwrap_or_default();
        answers.push(json!({"answer": answer, "text": text, "at": at, "via": "inbox t (pid 1)"}));
        self.edit("answers", json!(answers));
    }

    /// The same as `run`, by this session of an agent
    fn run_as(&self, session: &str, place: &str, words: &[&str]) -> Outcome {
        let mut command = self.command(place, words);
        command.env("CLAUDE_CODE_SESSION_ID", session);
        outcome(&self.0, command, "")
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
        "card \"Old or new?\" (1 card is open in this queue). No inbox is open, so say it in the chat as well.\n"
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
fn silence_does_not_leave_a_pipe_in_the_repository() {
    if Silence::run_elsewhere() {
        return;
    }
    let scene = Scene::new();
    let web = scene.dir("web");
    let config = read(&web.join(".git/config"));
    let silence = Silence::new(&web);
    let after = read(&web.join(".git/config"));
    drop(silence);
    assert_eq!(after, config);
}

#[test]
fn the_list_does_not_wait_for_git() {
    if Silence::run_elsewhere() {
        return;
    }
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
    // Time to get to the lock. Under the load of the whole suite, half a second was not always enough to start
    // listening for signals, and the signal then ended it before it could say so.
    std::thread::sleep(Duration::from_secs(2));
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

const ASK: [&str; 3] = ["card", "ask", "../card.json"];
const TAKE: [&str; 3] = ["card", "--take", "ask"];

fn json_of(said: &Outcome) -> Value {
    assert_eq!(said.code, Some(0), "{}", said.err);
    // Times of the last minutes are only a word there.
    serde_json::from_str(&said.out.replace("NOW", "1")).unwrap()
}

#[test]
fn an_answer_is_used_once_and_the_same_session_can_read_it_again() {
    let scene = Scene::new();
    assert_eq!(scene.run_as("me", "web", &ASK).code, Some(0));
    let none = scene.run_as("me", "web", &TAKE);
    assert_eq!(none.code, Some(1));
    assert!(none.err.contains("nobody has answered ask"), "{}", none.err);

    scene.answer("text", "\u{65e5}\u{672c}\n2", 1_700_000_000);
    // Nobody loses it by accident.
    for words in [&ASK[..], &["card", "--close", "ask"]] {
        let refused = scene.run_as("me", "web", words);
        assert_eq!(refused.code, Some(1));
        assert!(
            refused.err.contains("pefleet card --take ask"),
            "{}",
            refused.err
        );
    }
    let first = json_of(&scene.run_as("me", "web", &TAKE));
    assert_eq!(first["text"], "\u{65e5}\u{672c}\n2");
    assert_eq!(first["card"]["title"], "Old or new?");
    let key = |answer: &Value, key: &str| answer[key].clone();
    assert_eq!(
        (key(&first, "own"), key(&first, "fit")),
        (json!(true), json!("now"))
    );
    assert!(first["taken_at"].is_null() && first["worker"].is_null());

    let again = json_of(&scene.run_as("me", "web", &TAKE));
    assert!(again["taken_at"].is_i64(), "{again}");
    let refused = scene.run_as("other", "web", &TAKE);
    assert_eq!(refused.code, Some(1));
    assert!(
        refused.err.contains("ago by another session"),
        "{}",
        refused.err
    );
    let taken_over = json_of(&scene.run_as("other", "web", &["card", "--take", "ask", "--again"]));
    assert_eq!(taken_over["own"], false);
    // Now it is theirs.
    json_of(&scene.run_as("other", "web", &TAKE));

    // The same name with the same words is another question now.
    scene.says("web", &ASK);
    assert!(scene.the_card()["answers"].is_null());
    assert_eq!(scene.closed().len(), 1);
}

#[test]
fn an_answer_about_a_goal_says_whether_that_is_still_as_it_was() {
    let scene = Scene::new();
    write(&scene.dir("web/plan.md"), "one\n");
    scene.says("web", &ABOUT_GOAL);
    let take = ["card", "--take", "--goal", "a"];
    scene.answer("text", "Why?", common::now());
    write(&scene.dir("web/plan.md"), "two\n");
    let said = scene.run_as("me", "web", &take);
    assert_eq!(json_of(&said)["fit"], "changed");
    assert!(
        said.err.contains("Ask again before you act"),
        "{}",
        said.err
    );

    // The goal goes on, and another card tidies up. The agent can still say what it has done.
    scene.gate_since("web", 1000);
    scene.says("web", &["card", "other", "../card.json"]);
    assert_eq!(scene.open().len(), 2);
    assert_eq!(json_of(&scene.run_as("me", "web", &take))["fit"], "over");
    let close = ["card", "--close", "--goal", "a", "--say", "Continued it."];
    scene.says("web", &close);
    let closed = scene.closed();
    assert!(read(&closed[0]).contains("Continued it."));

    // Nobody has read this one, so it stays too, but not forever.
    scene.says("web", &["card", "--close", "other"]);
    scene.says("web", &ABOUT_GOAL);
    scene.answer("text", "And this?", common::now());
    scene.gate_since("web", 1100);
    scene.says("infra", &ABOUT_GOAL);
    scene.says("infra", &["card", "--close", "--goal", "a"]);
    scene.says("web", &["card", "other", "../card.json"]);
    scene.says("web", &["card", "--close", "other"]);
    let mut card = scene.the_card();
    card["answers"][0]["at"] = json!(common::now() - MONTH);
    scene.edit("answers", card["answers"].clone());
    scene.says("web", &["card", "other", "../card.json"]);
    assert_eq!(scene.the_card()["name"], "other");
}

#[test]
fn a_report_needs_a_closed_card_and_is_short() {
    let scene = Scene::new();
    scene.says("web", &ASK);
    let long = "x".repeat(501);
    for say in [&*long, " "] {
        let refused = scene.run("web", &["card", "--close", "ask", "--say", say]);
        assert!(refused.err.contains("at most 500"), "{}", refused.err);
    }
    for words in [
        &["card", "ask", "../card.json", "--say", "x"][..],
        &["card", "--take", "ask", "--close"],
        &["card", "--close", "ask", "--again"],
    ] {
        let refused = scene.run("web", words);
        assert!(refused.err.contains("usage: card"), "{}", refused.err);
    }
    assert_eq!(scene.open().len(), 1);
}

/// A worker runs as the same user, so it can write cards too.
#[test]
fn a_card_says_if_a_worker_has_written_it() {
    let scene = Scene::new();
    let web = scene.dir("web");
    let queue = web.join(".pefleet/queue.json");
    let mut goals: Value = serde_json::from_str(&read(&queue)).unwrap();
    goals["goals"][0]["token"] = json!("abcd1234");
    goals["goals"][0]["transcript_token"] = json!("abcd1234");
    let record = scene.dir("claude/projects/web/worker-1.jsonl");
    write(&record, "`abcd1234`\n");
    goals["goals"][0]["transcript"] = json!(record);
    write(&queue, &goals.to_string());
    scene.run_as("me", "web", &ASK);
    assert!(scene.the_card()["worker"].is_null());
    scene.run_as("worker-1", "web", &ASK);
    assert_eq!(scene.the_card()["worker"], "a");
    scene.answer("yes", "", 5);
    let taken = json_of(&scene.run_as("me", "web", &TAKE));
    assert_eq!(
        (&taken["worker"], &taken["own"]),
        (&json!("a"), &json!(false))
    );
}

/// A worker of Codex can have inherited the session of Claude Code that has started its terminal.
#[test]
fn a_worker_of_codex_is_known_also_with_the_variable_of_claude_code() {
    let scene = Scene::new();
    let web = scene.dir("web");
    let queue = web.join(".pefleet/queue.json");
    let mut goals: Value = serde_json::from_str(&read(&queue)).unwrap();
    goals["goals"][0]["agent_kind"] = json!("codex");
    goals["goals"][0]["token"] = json!("abcd1234");
    goals["goals"][0]["transcript_token"] = json!("abcd1234");
    let record = scene.dir("codex/sessions/2026/12/18/rollout-1.jsonl");
    let meta = json!({"timestamp": "2026-12-18T10:00:00.000Z", "type": "session_meta",
        "payload": {"id": "019b-1", "cwd": web}});
    write(&record, &format!("{meta}\n`abcd1234`\n"));
    goals["goals"][0]["transcript"] = json!(record);
    write(&queue, &goals.to_string());
    let mut command = scene.command("web", &ASK);
    command.env("CLAUDE_CODE_SESSION_ID", "orchestrator");
    command.env("CODEX_THREAD_ID", "019b-1");
    let said = outcome(&scene.0, command, "");
    assert!(
        said.err.contains("only the person can end this"),
        "{}",
        said.err
    );
    assert_eq!(scene.the_card()["worker"], "a");
}

const TAKE_OF_GOAL: [&str; 4] = ["card", "--take", "--goal", "a"];
const NOTHING: [&str; 4] = ["card", "--goal", "a", "--nothing-open"];

/// The goal of this place is at the step before a gate for questions, since this time.
fn before_questions(scene: &Scene, name: &str, more: Value) {
    let mut goal = json!({"id": "a", "prompt": "Do it", "status": "running", "step": 0, "step_started_at": 900,
        "steps": [{"name": "design", "prompt": "D"}, {"name": "decisions", "type": "gate", "only_if_asked": true},
            {"name": "impl", "prompt": "I"}, {"name": "look", "type": "gate"}], "cwd": scene.dir(name)});
    let keys = goal.as_object_mut().unwrap();
    keys.extend(more.as_object().unwrap().clone());
    let queue = json!({"version": 1, "goals": [goal]});
    let file = scene.dir(name).join(".pefleet/queue.json");
    write(&file, &queue.to_string());
}

#[test]
fn a_card_and_the_statement_that_nothing_is_open_replace_each_other() {
    let scene = Scene::new();
    before_questions(&scene, "web", json!({}));
    scene.says("web", &ABOUT_GOAL);
    let said = scene.says("web", &NOTHING);
    assert_eq!(
        said,
        "nothing is open, so a will go past the gate decisions without a stop\n"
    );
    let kept = scene.the_card();
    let stop = json!({"why": "gate", "gate": "decisions", "since": null, "after": 900});
    assert_eq!(
        (&kept["nothing_open"], &kept["goal"], &kept["stop"]),
        (&json!(true), &json!("a"), &stop)
    );
    assert_eq!(scene.closed().len(), 1);
    // It is no card, and no damaged one.
    let none = scene.run("web", &TAKE_OF_GOAL);
    assert!(none.err.contains("no open card"), "{}", none.err);

    scene.says("web", &ABOUT_GOAL);
    assert_eq!(scene.the_card()["title"], "Old or new?");
    // Another project has a goal with the same name.
    before_questions(&scene, "infra", json!({}));
    scene.says("infra", &NOTHING);
    assert_eq!(scene.open().len(), 2);
}

#[test]
fn nothing_open_is_only_for_the_step_before_a_gate_for_questions() {
    let scene = Scene::new();
    let refused = scene.run("web", &NOTHING).err;
    assert!(refused.contains("at the gate look already"), "{refused}");
    for (more, why) in [
        (json!({"step": 2}), "no gate with only_if_asked comes after"),
        (
            json!({"status": "queued", "step_started_at": null}),
            "a is queued, and no worker has begun",
        ),
        (
            json!({"status": "done", "step": 4}),
            "no gate with only_if_asked comes after",
        ),
    ] {
        before_questions(&scene, "web", more);
        let refused = scene.run("web", &NOTHING);
        assert_eq!(refused.code, Some(1));
        assert!(refused.err.contains(why), "{}", refused.err);
    }
    before_questions(&scene, "web", json!({}));
    for words in [
        &["card", "--nothing-open"][..],
        &["card", "a", "--nothing-open"],
        &["card", "--goal", "a", "--nothing-open", "../card.json"],
    ] {
        let refused = scene.run("web", words);
        assert!(refused.err.contains("usage: "), "{}", refused.err);
    }
    let refused = scene.run("web", &["card", "--goal", "b", "--nothing-open"]);
    assert!(refused.err.contains("no such goal: b"), "{}", refused.err);
    assert!(scene.open().is_empty());

    // A person can make up for it, and hears how it goes on.
    before_questions(&scene, "web", json!({"status": "park"}));
    let said = scene.says("web", &NOTHING);
    assert!(said.contains("pefleet accept a"), "{said}");
    before_questions(&scene, "web", json!({"ask_person": true}));
    let said = scene.says("web", &NOTHING);
    assert!(
        said.contains("stops at the gate decisions all the same"),
        "{said}"
    );
}

#[test]
fn the_questions_of_a_parked_goal_do_not_go_away() {
    let scene = Scene::new();
    before_questions(&scene, "web", json!({}));
    scene.says("web", &ABOUT_GOAL);
    before_questions(&scene, "web", json!({"status": "park"}));
    let refused = scene.run("web", &NOTHING).err;
    for what in [
        "\"Old or new?\"",
        "pefleet accept a",
        "card --close --goal a",
    ] {
        assert!(refused.contains(what), "no {what:?} in {refused}");
    }
    // Another card tidies, and leaves it alone.
    let own = ["card", "own", "../card.json"];
    scene.says("web", &own);
    assert!(scene.closed().is_empty());
    scene.says("web", &["card", "--close", "--goal", "a"]);
    scene.says("web", &NOTHING);
}

#[test]
fn nothing_open_does_not_use_up_an_answer() {
    let scene = Scene::new();
    before_questions(&scene, "web", json!({}));
    scene.says("web", &ABOUT_GOAL);
    scene.answer("text", "Take the new one", 950);
    for words in [&NOTHING, &ABOUT_GOAL] {
        let refused = scene.run("web", words).err;
        // Without a card, the goal would be parked. So this must not send the worker on.
        assert!(refused.contains("ask for a human decision"), "{refused}");
    }
    scene.says("web", &TAKE_OF_GOAL);
    scene.says("web", &NOTHING);
    assert_eq!(scene.the_card()["nothing_open"], true);
}

#[test]
fn a_statement_goes_when_its_goal_has_moved_on() {
    let scene = Scene::new();
    let own = ["card", "own", "../card.json"];
    let kept = |scene: &Scene| {
        let open = scene.open();
        open.iter().any(|file| read(file).contains("nothing_open"))
    };
    before_questions(&scene, "web", json!({}));
    scene.says("web", &NOTHING);
    // On its way back to its worker, the same turn can go on.
    for status in ["running", "park", "resuming"] {
        before_questions(&scene, "web", json!({"status": status}));
        scene.says("web", &own);
        assert!(kept(&scene), "{status}");
    }
    // Another queue says nothing about it.
    scene.says("infra", &own);
    assert!(kept(&scene));
    before_questions(&scene, "web", json!({"step_started_at": 901}));
    scene.says("web", &own);
    assert!(!kept(&scene));

    scene.says("web", &NOTHING);
    fs::remove_dir_all(scene.dir("web")).unwrap();
    scene.says("infra", &own);
    assert!(kept(&scene));
    let file = scene
        .open()
        .into_iter()
        .find(|file| read(file).contains("nothing_open"))
        .unwrap();
    let mut said: Value = serde_json::from_str(&read(&file)).unwrap();
    said["said_at"] = json!(said["said_at"].as_i64().unwrap() - MONTH);
    write(&file, &said.to_string());
    scene.says("infra", &own);
    assert!(!kept(&scene));
}

#[test]
fn options_are_not_for_a_gate() {
    let scene = Scene::new();
    let card = json!({"title": "T", "about": "A", "decide": "D", "recommend": "R", "purpose":"Check the change","progress":"Built","obstacle":"Review pending","reason":"Checks passed","waits":"Release pending","unsure": "U",
        "pick":1,"options": ["Old", "New"]});
    write(&scene.dir("card.json"), &card.to_string());
    let refused = scene.run("web", &ABOUT_GOAL);
    assert!(refused.err.contains("leave out options"), "{}", refused.err);
    scene.says("web", &ASK);
    assert_eq!(scene.the_card()["options"], json!(["Old", "New"]));
}

#[test]
fn wait_tells_the_author_of_an_answer_at_once_and_others_later() {
    let scene = Scene::new();
    scene.run_as("me", "web", &ASK);
    let wait = |session: &str, words: &[&str]| {
        let mut all = vec!["wait", "--timeout-min", "0"];
        all.extend(words);
        let said = scene.run_as(session, "web", &all);
        assert_eq!(said.code, Some(0), "{}", said.err);
        said.out
    };
    // What waits already
    wait("me", &[]);
    const ANSWER: &str = "answer: ask has an answer. Read it with: ";
    let now = common::now();
    scene.answer("text", "secret", now);
    assert!(!wait("other", &[]).contains(ANSWER));
    assert!(!wait("me", &["--json"]).contains("has an answer"));
    let told = wait("me", &[]);
    assert!(
        told.contains(ANSWER) && told.contains("pefleet card --take ask"),
        "{told}"
    );
    assert!(!told.contains("secret"), "{told}");
    // Not in a loop
    assert!(!wait("me", &[]).contains(ANSWER));
    let memory = scene.dir("web/.pefleet/wait.json");
    let mut known: Value = serde_json::from_str(&read(&memory)).unwrap();
    let key = known["answers"]
        .as_object()
        .unwrap()
        .keys()
        .next()
        .unwrap()
        .clone();
    known["answers"] = json!({key.clone(): now - 601, format!("{key} author"): now - 601});
    write(&memory, &known.to_string());
    assert!(wait("me", &[]).contains(ANSWER));

    // The author hears of it at once, also if somebody else knows it already.
    let others = json!({key.clone(): common::now()});
    known["answers"] = others;
    write(&memory, &known.to_string());
    assert!(wait("me", &[]).contains(ANSWER));
    assert!(!wait("me", &[]).contains(ANSWER));
    assert!(!wait("other", &[]).contains(ANSWER));

    // Somebody else hears of it when the author has not come.
    let mut answers = scene.the_card()["answers"].clone();
    answers[0]["at"] = json!(now - 121);
    scene.edit("answers", answers);
    let told = wait("other", &["--json"]);
    assert!(
        told.contains("\"event\":\"answer\",\"goal\":null"),
        "{told}"
    );
    scene.run_as("me", "web", &TAKE);
    wait("me", &[]);
    assert!(read(&memory).contains("\"answers\":{}"));
    // Another queue has its own.
    scene.run_as("me", "web", &ASK);
    scene.answer("text", "secret", now - 121);
    wait("me", &[]);
    let other = scene.run_as("me", "infra", &["wait", "--timeout-min", "0"]);
    assert!(!other.out.contains(ANSWER), "{}", other.out);
}

#[test]
fn wait_tells_of_an_answer_after_a_long_gap_too() {
    let scene = Scene::new();
    scene.run_as("me", "web", &ASK);
    let wait = ["wait", "--timeout-min", "0"];
    scene.run_as("me", "web", &wait);
    let now = common::now();
    scene.answer("text", "secret", now - 121);
    let old = pefleet::engine::local_time(now - 3 * 86400);
    let log = scene.dir("web/.pefleet/pefleet.log");
    write(&log, &format!("{old} DONE b\n").repeat(21));
    let told = scene.run_as("other", "web", &wait).out;
    let lines: Vec<&str> = told.lines().collect();
    assert_eq!(lines.len(), 3, "{told}");
    for (line, part) in lines
        .iter()
        .zip([" left_out: 21 ", " gate a: ", " answer: ask has"])
    {
        assert!(line.contains(part), "{told}");
    }
}

#[test]
fn a_session_without_a_queue_can_wait_for_its_own_card() {
    let scene = Scene::new();
    let wait = ["wait", "--card", "ask", "--timeout-min", "0"];
    let none = scene.run("elsewhere", &wait);
    assert!(
        none.err.contains("there is no open card ask"),
        "{}",
        none.err
    );
    scene.says("elsewhere", &ASK);
    let said = scene.says("elsewhere", &wait);
    assert!(
        said.contains("timeout: nobody has answered ask yet"),
        "{said}"
    );

    let mut command = scene.command("elsewhere", &wait[..3]);
    let waiting = command.stdout(std::process::Stdio::piped()).spawn();
    std::thread::sleep(Duration::from_millis(300));
    scene.says("elsewhere", &["card", "--close", "ask"]);
    let said = waiting.unwrap().wait_with_output().unwrap().stdout;
    let said = String::from_utf8(said).unwrap();
    assert!(
        said.contains(" closed: the card ask is not open any more"),
        "{said}"
    );

    scene.says("web", &ASK);
    scene.answer("yes", "", 5);
    // It takes nothing away from whoever looks after the queue.
    let said = scene.says("web", &wait);
    assert!(said.contains("answer: ask has an answer"), "{said}");
    assert!(!scene.dir("web/.pefleet/wait.json").exists());
}

#[test]
fn an_answer_of_a_later_version_is_not_lost() {
    let scene = Scene::new();
    scene.says("web", &ASK);
    scene.answer("later", "x", common::now());
    let mut answers = scene.the_card()["answers"].clone();
    answers[0]["more"] = json!(3);
    scene.edit("answers", answers.clone());
    for words in [&TAKE[..], &ASK] {
        let refused = scene.run("web", words);
        assert_eq!(refused.code, Some(1), "{}", refused.out);
        assert!(!refused.err.contains("no open card"), "{}", refused.err);
    }
    assert_eq!(scene.the_card()["answers"][0]["more"], 3);
    // What it knows, it uses, and it keeps the rest.
    answers[0]["answer"] = json!("yes");
    scene.edit("answers", answers);
    scene.says("web", &TAKE);
    assert_eq!(scene.the_card()["answers"][0]["more"], 3);
}

const FOR: [&str; 5] = ["card", "ask", "--to", "team/thread", "../card.json"];
const TAKE_FOR: [&str; 5] = ["card", "--take", "ask", "--to", "team/thread"];
const STATE: [&str; 3] = ["card", "--state", "ask"];

#[test]
fn a_program_reads_its_answer_as_often_as_it_wants_and_nobody_else_does() {
    let scene = Scene::new();
    // What an extension prints is its answer, so this says nothing.
    assert_eq!(scene.says("web", &FOR), "");
    let now = common::now();
    scene.answer("text", "secret", now - 121);
    let refused = |words: &[&str], why: &str| {
        let said = scene.run_as("me", "web", words);
        assert_eq!(said.code, Some(1), "{words:?}: {}", said.out);
        assert!(said.err.contains(why), "{words:?}: {}", said.err);
        assert!(!format!("{}{}", said.out, said.err).contains("secret"));
    };
    let own = "team/thread reads the answer to ask itself";
    refused(&TAKE, own);
    refused(&["card", "--take", "ask", "--again"], own);
    refused(&["card", "--take", "ask", "--to", "team/other"], own);
    refused(&["wait", "--card", "ask", "--timeout-min", "0"], own);
    // The message names the command that works.
    refused(&FOR, "pefleet card --take ask --to team/thread");
    assert!(scene.the_card()["answers"][0]["taken_at"].is_null());

    // After 2 minutes, everybody would hear of an answer to another card.
    let said = scene.says("web", &["wait", "--timeout-min", "0"]);
    assert!(!said.contains("answer"), "{said}");

    let first = json_of(&scene.run("web", &TAKE_FOR));
    assert_eq!(
        (&first["text"], &first["fit"]),
        (&json!("secret"), &json!("now"))
    );
    assert!(first["taken_at"].is_null(), "{first}");
    let mut answers = scene.the_card()["answers"].clone();
    assert!(answers[0]["taken_at"].is_i64(), "{answers}");
    // Two days later, the person is asked again, and the program still gets what there is.
    answers[0]["taken_at"] = json!(now - 2 * 86400);
    scene.edit("answers", answers.clone());
    let again = json_of(&scene.run("web", &TAKE_FOR));
    assert_eq!(again["taken_at"], now - 2 * 86400);
    assert_eq!(scene.the_card()["answers"], answers);
    let shown = scene.says("web", &["inbox"]);
    assert!(shown.starts_with("2 need you"), "{shown}");
    // A later answer is news.
    scene.answer("text", "stop", now);
    let later = json_of(&scene.run("web", &TAKE_FOR));
    assert!(
        later["text"] == "stop" && later["taken_at"].is_null(),
        "{later}"
    );

    let close = ["card", "--close", "ask", "--say", "Done."];
    assert_eq!(scene.says("web", &close), "");
}

#[test]
fn a_card_for_somebody_else_keeps_its_name() {
    let scene = Scene::new();
    scene.says("web", &ASK);
    let refused = scene.run("web", &FOR);
    assert!(
        refused
            .err
            .contains("ask is the name of another card already"),
        "{}",
        refused.err
    );
    scene.answer("yes", "", 5);
    let refused = scene.run("web", &TAKE_FOR);
    assert!(
        refused.err.contains("ask is not for team/thread"),
        "{}",
        refused.err
    );
    assert!(scene.the_card()["answers"][0]["taken_at"].is_null());
    scene.says("web", &TAKE);
    scene.says("web", &["card", "--close", "ask"]);

    scene.says("web", &FOR);
    for words in [
        &ASK[..],
        &["card", "ask", "--to", "team/other", "../card.json"],
    ] {
        let refused = scene.run("web", words);
        let why = "another card for team/thread already";
        assert!(refused.err.contains(why), "{}", refused.err);
    }
    assert_eq!(scene.the_card()["to"], "team/thread");
    // A better text of its own
    scene.card("Better");
    scene.says("web", &FOR);
    assert_eq!(scene.the_card()["title"], "Better");
    assert_eq!(scene.closed().len(), 1);
    // The same program asks about a goal, and must not take the answer for that of another question.
    let with = [
        "card",
        "ask",
        "--to",
        "team/thread",
        "--with",
        "a",
        "../card.json",
    ];
    let refused = scene.run("web", &with);
    assert!(
        refused.err.contains("another card for team/thread already"),
        "{}",
        refused.err
    );
    scene.says("web", &["card", "--close", "ask"]);
    scene.says("web", &with);
    assert!(scene.says("web", &STATE).contains("\"with\":\"a\""));
    let refused = scene.run("web", &FOR);
    assert!(
        refused
            .err
            .contains("another card for team/thread with a already"),
        "{}",
        refused.err
    );

    // A question with the name of a goal hides no card about that goal.
    scene.says("web", &["card", "a", "--to", "team/thread", "../card.json"]);
    let wait = ["wait", "--card", "a", "--timeout-min", "0"];
    assert_eq!(scene.run("web", &wait).code, Some(1));
    scene.says("web", &ABOUT_GOAL);
    assert!(
        scene
            .says("web", &wait)
            .contains("nobody has answered a yet")
    );
    // Whoever waits for a card need not look after the queue, so the notes for that are not named.
    write(&scene.dir("web/.pefleet/orchestrator.md"), "Be short.");
    assert_eq!(scene.run_as("me", "web", &wait).err, "");
}

#[test]
fn a_question_ends_with_the_goal_that_it_names() {
    let scene = Scene::new();
    let ask = [
        "card",
        "ask",
        "--to",
        "team/thread",
        "--with",
        "a",
        "../card.json",
    ];
    let queue = scene.dir("web/.pefleet/queue.json");
    let open = read(&queue);
    let done = open.replace("\"status\":\"gate\"", "\"status\":\"done\"");
    assert_ne!(done, open);
    let gone = "{\"version\": 1, \"goals\": []}";
    for over in [&*done, gone] {
        // Two that are closed in the same second have the same file.
        fs::remove_dir_all(scene.cards().join("closed")).ok();
        write(&queue, &open);
        scene.says("web", &ask);
        let shown = scene.says("web", &["inbox"]);
        assert!(shown.contains("\nask \u{b7} a \u{b7} open for"), "{shown}");
        // Another gate of the goal changes nothing.
        scene.gate_since("web", 1000);
        assert!(scene.says("web", &["inbox"]).contains("Old or new?"));

        // Nobody is asked any more, and the next card tidies up.
        write(&queue, over);
        let shown = scene.says("web", &["inbox"]);
        assert!(!shown.contains("Old or new?"), "{shown}");
        let before = scene.closed().len();
        scene.says("web", &["card", "other", "../card.json"]);
        assert_eq!(scene.the_card()["name"], "other");
        assert_eq!(scene.closed().len(), before + 1);
        scene.says("web", &["card", "--close", "other"]);

        // What the person has said stays until the program has read it.
        write(&queue, &open);
        scene.says("web", &ask);
        scene.answer("yes", "", common::now());
        write(&queue, over);
        scene.says("web", &["card", "other", "../card.json"]);
        assert_eq!(scene.open().len(), 2);
        let shown = scene.says("web", &["inbox"]);
        assert!(shown.contains("The goal a is over."), "{shown}");
        assert_eq!(shown.contains("may never read it"), over == gone, "{shown}");
        let said = scene.run("web", &TAKE_FOR);
        let answer = json_of(&said);
        assert_eq!(
            (&answer["fit"], &answer["with"]),
            (&json!("over"), &json!("a"))
        );
        for name in ["ask", "other"] {
            scene.says("web", &["card", "--close", name]);
        }
    }
    // Nobody knows how the goal is, so the question stays.
    write(&queue, &open);
    scene.says("web", &ask);
    write(&queue, "{");
    assert!(scene.says("web", &["inbox"]).contains("Old or new?"));

    for (over, why) in [(gone, "no such goal: a"), (&*done, "a is done")] {
        write(&queue, over);
        let refused = scene.run("web", &ask);
        assert!(refused.err.contains(why), "{}", refused.err);
    }
}

#[test]
fn the_state_of_a_question_uses_nothing_up() {
    let scene = Scene::new();
    let state = || {
        let files = || -> Vec<String> {
            let all = scene.open().into_iter().chain(scene.closed());
            all.map(|file| read(&file)).collect()
        };
        let before = files();
        let said = scene.says("web", &STATE);
        assert_eq!(files(), before);
        assert!(!said.contains("secret"), "{said}");
        let said: Value = serde_json::from_str(&said.replace("NOW", "1")).unwrap();
        assert_eq!(said.as_object().unwrap().len(), 5, "{said}");
        said
    };
    let none = json!({"state": "none", "with": null, "asked_at": null, "answered_at": null, "taken_at": null});
    assert_eq!(state(), none);
    // Such a question of a directory that is gone is not this one.
    scene.says("gone", &FOR);
    fs::remove_dir(scene.dir("gone")).unwrap();
    assert_eq!(state(), none);
    let refused = scene.run("web", &TAKE_FOR);
    assert!(
        refused.err.contains("there is no open card ask"),
        "{}",
        refused.err
    );
    scene.says("web", &["card", "--close", "ask"]);

    scene.says("web", &FOR);
    let open = state();
    assert!(
        open["state"] == "open" && open["asked_at"].is_i64(),
        "{open}"
    );
    scene.answer("text", "secret", 5);
    let answered = state();
    assert_eq!(
        (&answered["state"], &answered["answered_at"]),
        (&json!("answered"), &json!(5))
    );
    scene.says("web", &TAKE_FOR);
    let taken = state();
    assert!(
        taken["state"] == "taken" && taken["taken_at"].is_i64(),
        "{taken}"
    );
    scene.says("web", &["card", "--close", "ask"]);
    let closed = state();
    assert_eq!(
        (&closed["state"], &closed["answered_at"]),
        (&json!("closed"), &json!(5))
    );
    scene.says("web", &FOR);
    assert_eq!(state()["state"], "open");

    // "none" would make a program ask again.
    let file = scene.open().remove(0);
    write(&file, "{");
    let refused = scene.run("web", &STATE);
    assert_eq!((refused.code, &*refused.out), (Some(1), ""));
    assert!(
        refused.err.contains("cannot read the card"),
        "{}",
        refused.err
    );
}

#[test]
fn what_is_for_a_program_goes_only_with_what_makes_sense() {
    let scene = Scene::new();
    for words in [
        &["card", "--goal", "a", "--to", "x", "../card.json"][..],
        &["card", "ask", "--with", "a", "../card.json"],
        &["card", "--take", "ask", "--to", "x", "--again"],
        &["card", "--take", "ask", "--to", "x", "--with", "a"],
        &["card", "--close", "ask", "--to", "x"],
        &["card", "--state", "ask", "--take"],
        &["card", "--state", "ask", "--from", "x"],
        &["card", "--state", "ask", "../card.json"],
    ] {
        let refused = scene.run("web", words);
        assert!(
            refused.err.contains("usage: card"),
            "{words:?}: {}",
            refused.err
        );
    }
    for name in ["two words", "/bin/x", "a;b", &"x".repeat(61)] {
        let refused = scene.run("web", &["card", "ask", "--to", name, "../card.json"]);
        assert!(
            refused.err.contains("malformed name of a program"),
            "{}",
            refused.err
        );
    }
    assert!(scene.open().is_empty());
}
