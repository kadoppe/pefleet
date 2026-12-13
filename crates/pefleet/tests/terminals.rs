//! The same tests for both terminals, with the stand-ins from tests/.

mod common;

use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use common::{Stage, info, pace, read, root, script, warn, write};
use pefleet::drivers::delivery::{Checkout, Delivery, deliver, launch};
use pefleet::drivers::{Fact, LaunchSpec, Opening, Place, Presence, Status, Terminal, Worker};

static STOP: AtomicBool = AtomicBool::new(true);
const NAME: &str = "pf-a";
const PROMPT: &str = "Do it. Declare with `a` and `0a1b`";
const NOWHERE: Place = Place {
    pane: None,
    workspace: None,
};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Herdr,
    Rex,
}

fn terminal(kind: Kind, stage: &Stage) -> Box<dyn Terminal> {
    match kind {
        Kind::Herdr => Box::new(stage.herdr()),
        Kind::Rex => Box::new(stage.rex()),
    }
}

/// Start the worker pf-a, and give back its place and what was told.
fn start(t: &dyn Terminal, stage: &Stage, old: &Place) -> (Result<Place, String>, Vec<Fact>) {
    let spec = LaunchSpec {
        kind: "claude".into(),
        args: vec!["--model".into(), "opus".into()],
    };
    let opening = Opening {
        label: "pefleet:a",
        dir: &stage.dir,
        old: at(old),
        launch: &spec,
    };
    let mut facts = Vec::new();
    let place = launch(t, &opening, None, &pace(), &mut |fact| facts.push(fact));
    (place, facts)
}

fn at(place: &Place) -> Worker<'_> {
    Worker { name: NAME, place }
}

fn give(t: &dyn Terminal, place: &Place) -> (Delivery, Vec<Fact>) {
    let mut facts = Vec::new();
    let tell = &mut |fact| facts.push(fact);
    let delivery = deliver(t, &at(place), PROMPT, &pace(), &mut || true, tell);
    (delivery, facts)
}

fn status(t: &dyn Terminal, place: &Place) -> Option<Status> {
    match t.state(&at(place)) {
        Presence::Gone => None,
        Presence::Alive { status, .. } => Some(status),
    }
}

fn worker_gets_a_prompt(kind: Kind) {
    let stage = Stage::new();
    let t = terminal(kind, &stage);
    let (place, facts) = start(&*t, &stage, &NOWHERE);
    let place = place.unwrap();
    assert_eq!(facts, [Fact::Place(place.clone())]);
    assert_eq!(status(&*t, &place), Some(Status::Idle));
    assert_eq!(give(&*t, &place), (Delivery::Arrived { sends: 1 }, vec![]));
    let screen = t.read(&at(&place));
    assert!(screen.ends_with("⏺ PEFLEET_DONE: a 0a1b"), "{screen}");

    stage.processes(place.pane.as_ref().unwrap(), None);
    assert_eq!(t.process_group(&at(&place)), Some(100));
    assert!(t.close(place.workspace.as_ref().unwrap()));
}

fn gone_worker(kind: Kind) {
    let stage = Stage::new();
    let t = terminal(kind, &stage);
    assert_eq!(t.state(&at(&NOWHERE)), Presence::Gone);
    let place = start(&*t, &stage, &NOWHERE).0.unwrap();
    stage.end_agent(NAME);
    assert_eq!(t.state(&at(&place)), Presence::Gone);
    assert_eq!(give(&*t, &place).0, Delivery::Unconfirmed);
    assert_eq!(stage.count("calls.log", "agent prompt"), 0);
}

fn dialog_at_the_start(kind: Kind) {
    let stage = Stage::new();
    stage.behave(NAME, "start-blocked");
    let t = terminal(kind, &stage);
    let (place, facts) = start(&*t, &stage, &NOWHERE);
    let why = "the agent stopped at a dialog right after it started";
    assert_eq!(place, Err(why.into()));
    assert!(matches!(facts[..], [Fact::Place(_)]), "the place is known");
    assert_eq!(stage.count("calls.log", "agent start"), 1);
}

fn agent_that_does_not_start(kind: Kind) {
    let stage = Stage::new();
    stage.behave(NAME, "start-fail");
    let t = terminal(kind, &stage);
    let why = start(&*t, &stage, &NOWHERE).0.unwrap_err();
    // Herdr's shell may not be ready yet. Under Rex the agent is the block's own command.
    let (text, attempts) = match kind {
        Kind::Herdr => ("cannot start the agent: pane_not_available", 3),
        Kind::Rex => ("cannot start the agent: ", 1),
    };
    assert_eq!(why, text);
    assert_eq!(stage.count("calls.log", "agent start"), attempts);
}

fn no_place_for_the_worker(kind: Kind) {
    let stage = Stage::new();
    let broken = stage.on_stage(script(
        &stage.dir.join("broken"),
        "echo no server >&2; exit 1",
    ));
    let (t, text): (Box<dyn Terminal>, _) = match kind {
        Kind::Herdr => {
            let mut herdr = stage.herdr();
            herdr.program = broken;
            (Box::new(herdr), "cannot create a workspace: no server")
        }
        Kind::Rex => {
            let mut rex = stage.rex();
            rex.program = broken;
            (Box::new(rex), "cannot create a Rex session: no server")
        }
    };
    assert_eq!(start(&*t, &stage, &NOWHERE), (Err(text.into()), vec![]));
}

fn nothing_is_typed_into_a_dialog(kind: Kind) {
    let stage = Stage::new();
    let t = terminal(kind, &stage);
    let place = start(&*t, &stage, &NOWHERE).0.unwrap();
    stage.agent(NAME, "blocked 5");
    let (delivery, _) = give(&*t, &place);
    let why = "the agent is waiting for an approval or an answer (prompt not sent)";
    assert_eq!(
        (delivery, delivery.failure()),
        (Delivery::Blocked, Some(why))
    );
    assert_eq!(stage.count("calls.log", "agent prompt"), 0);
}

fn prompt_that_does_not_arrive(kind: Kind) {
    let stage = Stage::new();
    stage.behave(NAME, "nodeliver");
    let t = terminal(kind, &stage);
    let place = start(&*t, &stage, &NOWHERE).0.unwrap();
    let (delivery, facts) = give(&*t, &place);
    let why = "cannot confirm that the prompt arrived (sent twice)";
    assert_eq!(
        (delivery, delivery.failure()),
        (Delivery::Unconfirmed, Some(why))
    );
    let lines = [1, 2].map(|n| {
        warn(&format!(
            "cannot confirm that the prompt arrived (attempt {n})"
        ))
    });
    assert_eq!(facts, lines);
    assert_eq!(stage.count("calls.log", "agent prompt"), 2);
}

fn person_acts_between_the_attempts(kind: Kind) {
    let stage = Stage::new();
    stage.behave(NAME, "nodeliver");
    let t = terminal(kind, &stage);
    let place = start(&*t, &stage, &NOWHERE).0.unwrap();
    let mut asked = 0;
    let go_on = &mut || {
        asked += 1;
        asked == 1
    };
    let delivery = deliver(&*t, &at(&place), PROMPT, &pace(), go_on, &mut |_| {});
    assert_eq!(delivery, Delivery::Overtaken);
    assert_eq!(stage.count("calls.log", "agent prompt"), 1);
}

macro_rules! for_both_terminals {
    ($($test:ident)*) => {
        mod herdr { $(#[test] fn $test() { super::$test(super::Kind::Herdr) })* }
        mod rex { $(#[test] fn $test() { super::$test(super::Kind::Rex) })* }
    };
}
for_both_terminals! {
    worker_gets_a_prompt gone_worker dialog_at_the_start agent_that_does_not_start no_place_for_the_worker
    nothing_is_typed_into_a_dialog prompt_that_does_not_arrive person_acts_between_the_attempts
}

// --- Herdr ------------------------------------------------------------------

#[test]
fn herdr_says_unknown_statuses_in_its_own_words() {
    let stage = Stage::new();
    stage.agent(NAME, "unknown 7");
    let state = stage.herdr().state(&at(&NOWHERE));
    let (status, marker) = (Status::Other("unknown".into()), "7".into());
    assert_eq!(state, Presence::Alive { status, marker });
}

#[test]
fn herdr_that_cannot_list_the_worktree_does_no_harm() {
    let stage = Stage::new();
    write(&stage.stub.join("no-worktree-open"), "");
    let spec = LaunchSpec {
        kind: "claude".into(),
        args: vec![],
    };
    let opening = Opening {
        label: "pefleet:a",
        dir: &stage.dir,
        old: at(&NOWHERE),
        launch: &spec,
    };
    let checkout = Checkout {
        repo: Path::new("/repo"),
        worktree: Path::new("/wt"),
    };
    let mut facts = Vec::new();
    let tell = &mut |fact| facts.push(fact);
    launch(&stage.herdr(), &opening, Some(&checkout), &pace(), tell).unwrap();
    assert_eq!(
        facts[1..],
        [info(
            "Herdr could not list the workspace under its repository"
        )]
    );
}

#[test]
fn agent_of_somebody_else_is_found_and_renamed() {
    let stage = Stage::new();
    let herdr = stage.herdr();
    let place = herdr_agent(&stage);
    let handover = herdr.handover().unwrap();

    let found = handover.find("helper").unwrap();
    assert_eq!(found.name.as_deref(), Some("helper"));
    assert_eq!(found.pane, place.pane);
    assert_eq!(found.status, Status::Idle);
    assert_eq!(found.dir.as_deref(), Some(&*stage.dir));
    let pane = found.pane.unwrap();
    handover.rename(&pane, Some(NAME)).unwrap();
    assert_eq!(handover.find(&pane).unwrap().name.as_deref(), Some(NAME));
    assert_eq!(handover.find("helper"), Err("agent_not_found".into()));
    handover.rename(NAME, None).unwrap();
    assert_eq!(handover.find(&pane).unwrap().name, None);
    let left = fs::read_dir(&*stage.dir).unwrap().count();
    assert_eq!(left, 1, "only the state of the stand-ins is left");
}

fn herdr_agent(stage: &Stage) -> Place {
    let herdr = stage.herdr();
    let spec = LaunchSpec {
        kind: "claude".into(),
        args: vec![],
    };
    let old = Worker {
        name: "helper",
        place: &NOWHERE,
    };
    let opening = Opening {
        label: "somebody",
        dir: &stage.dir,
        old,
        launch: &spec,
    };
    launch(&herdr, &opening, None, &pace(), &mut |_| {}).unwrap()
}

#[test]
fn herdr_loses_the_answer_to_a_rename() {
    let stage = Stage::new();
    let place = herdr_agent(&stage);
    write(&stage.stub.join("after-rename"), "exit 1");
    let herdr = stage.herdr();
    let pane = place.pane.unwrap();
    assert_eq!(
        Err("timeout".into()),
        herdr.handover().unwrap().rename(&pane, Some(NAME))
    );
    assert_eq!(
        herdr.handover().unwrap().find(NAME).unwrap().pane,
        Some(pane)
    );
}

#[test]
fn herdr_that_hangs_is_not_waited_for() {
    let stage = Stage::new();
    let mut herdr = stage.herdr();
    herdr.program = script(&stage.dir.join("hangs"), "#!/usr/bin/env bash\nsleep 60");
    herdr.handover_limit = Duration::from_millis(300);
    let started = Instant::now();
    let found = herdr.handover().unwrap().find(NAME);
    assert_eq!(found, Err("no answer from Herdr".into()));
    herdr.handover_limit = Duration::from_secs(60);
    herdr.stop = Some(&STOP);
    let found = herdr.handover().unwrap().find(NAME);
    assert_eq!(found, Err("no answer from Herdr".into()));
    assert!(started.elapsed() < Duration::from_secs(30));
}

#[test]
fn herdr_may_warn_before_it_answers() {
    let stage = Stage::new();
    let fake = root().join("tests/fake-herdr");
    let warns = format!(
        "#!/usr/bin/env bash\necho '{{\"level\":\"warn\"}}' >&2\nexec '{}' \"$@\"",
        fake.display()
    );
    let mut herdr = stage.herdr();
    herdr.program = stage.on_stage(script(&stage.dir.join("warns"), &warns));
    let place = start(&herdr, &stage, &NOWHERE).0.unwrap();
    assert_eq!(place.pane.as_deref(), Some("w1:p1"));
}

// --- Rex --------------------------------------------------------------------

#[test]
fn rex_cannot_hand_over_agents() {
    assert!(Stage::new().rex().handover().is_none());
}

#[test]
fn rex_agent_without_a_report_counts_as_blocked() {
    let stage = Stage::new();
    let rex = stage.rex();
    let place = start(&rex, &stage, &NOWHERE).0.unwrap();
    write(&stage.stub.join("mute").join(NAME), "");
    assert_eq!(status(&rex, &place), Some(Status::Blocked));
    let why = start(&rex, &stage, &NOWHERE).0;
    assert_eq!(why, Err("the agent did not accept input within 3s".into()));
}

#[test]
fn rex_session_of_a_dead_worker_is_closed() {
    let stage = Stage::new();
    let rex = stage.rex();
    let first = start(&rex, &stage, &NOWHERE).0.unwrap();
    start(&rex, &stage, &first).0.unwrap();
    assert_eq!(stage.count("rex-calls.log", "kill"), 0, "it is alive");
    stage.end_agent(NAME);
    start(&rex, &stage, &first).0.unwrap();
    assert_eq!(stage.count("rex-calls.log", "kill session:1"), 1);
}

#[test]
fn rex_reads_the_last_lines() {
    let stage = Stage::new();
    let mut rex = stage.rex();
    let place = start(&rex, &stage, &NOWHERE).0.unwrap();
    write(&stage.stub.join("out").join(NAME), "one\ntwo\nthree\n\n");
    rex.read_lines = 3;
    assert_eq!(rex.read(&at(&place)), "two\nthree");
}

#[test]
fn rex_shows_notifications_with_the_desktop() {
    let stage = Stage::new();
    let mut rex = stage.rex();
    let log = stage.dir.join("shown");
    let record = format!(
        "#!/usr/bin/env bash\nprintf '%s|' \"$@\" >> '{}'",
        log.display()
    );
    rex.notify_send = script(&stage.dir.join("notify-send"), &record);
    rex.notify("title", "body");
    assert_eq!(read(&log), "title|body|", "there is no osascript");
    rex.osascript = script(&stage.dir.join("osascript"), &record);
    rex.notify("title", "body");
    assert!(read(&log).ends_with("|end run|title|body|"));
}

/// Not the one of this process, which may have another tab, or none.
#[test]
fn rex_names_the_tab_of_the_block_that_it_is_given() {
    let stage = Stage::new();
    let variable = |name: &str| (name == "REX_BLOCK").then(|| "block:given".into());
    assert_eq!(stage.rex().name_tab(&variable, "x"), Some(Ok(())));
    let calls = ["window rename x", "renamed the window of block:given"];
    assert_eq!(stage.calls("rex-calls.log"), calls);
    assert_eq!(stage.rex().name_tab(&|_| None, "x"), None);
    assert_eq!(stage.calls("rex-calls.log"), calls);
}
