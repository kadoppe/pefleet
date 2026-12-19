//! The same tests for all terminals, with the stand-ins from tests/.

use crate::common;

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use crate::plain::Plain;
use common::{Stage, info, pace, read, repository, root, run_git, script, warn, write};
use pefleet::drivers::delivery::{Checkout, Delivery, deliver, launch, launch_again};
use pefleet::drivers::herdr::Herdr;
use pefleet::drivers::orca::Orca;
use pefleet::drivers::program::Program;
use pefleet::drivers::reports;
use pefleet::drivers::rex::Rex;
use pefleet::drivers::tmux::{Tmux, foreign_variables, server_for};
use pefleet::drivers::{
    Fact, LaunchSpec, Limits, Look, Obstacle, Opening, Place, Presence, Probe, SendAnswer,
    StartError, Status, Terminal, Worker, notify,
};

use serde_json::json;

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
    Tmux,
    Orca,
}

fn terminal(kind: Kind, stage: &Stage) -> Box<dyn Terminal> {
    match kind {
        Kind::Herdr => Box::new(stage.herdr()),
        Kind::Rex => Box::new(stage.rex()),
        Kind::Tmux => Box::new(stage.tmux()),
        Kind::Orca => Box::new(stage.orca()),
    }
}

/// Start the worker pf-a, and give back its place and what was told.
fn start(t: &dyn Terminal, stage: &Stage, old: &Place) -> (Result<Place, String>, Vec<Fact>) {
    start_in(t, &stage.dir, old)
}

fn start_in(t: &dyn Terminal, dir: &Path, old: &Place) -> (Result<Place, String>, Vec<Fact>) {
    let spec = LaunchSpec {
        kind: "claude".into(),
        args: vec!["--model".into(), "opus".into()],
        settings: None,
        reports: true,
    };
    let opening = Opening {
        label: "pefleet:a",
        dir,
        old: at(old),
        launch: &spec,
    };
    let mut facts = Vec::new();
    let place = launch(t, &opening, None, &pace(), &mut |fact| facts.push(fact));
    (place.map_err(|failed| failed.error.why()), facts)
}

/// Try once more after a start that has left the worker in this place.
fn start_again(
    t: &dyn Terminal,
    stage: &Stage,
    old: &Place,
) -> (Result<Place, StartError>, Vec<Fact>) {
    let spec = LaunchSpec {
        kind: "claude".into(),
        args: vec![],
        settings: None,
        reports: true,
    };
    let opening = Opening {
        label: "pefleet:a",
        dir: &stage.dir,
        old: at(old),
        launch: &spec,
    };
    let mut facts = Vec::new();
    let place = launch_again(t, &opening, None, &pace(), &mut |fact| facts.push(fact));
    (place.map_err(|failed| failed.error), facts)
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
        Presence::Gone | Presence::NoAnswer => None,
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
    let screen = t.read(&at(&place)).unwrap();
    let end = match kind {
        Kind::Herdr | Kind::Rex => "⏺ PEFLEET_DONE: a 0a1b",
        // The last message, as the agent has reported it
        Kind::Tmux | Kind::Orca => {
            "⏺ PEFLEET_DONE: a 0a1b\n<pasted_content id=\"1\">\nDo it. Declare with `a` and `0a1b`\n</pasted_content id=\"1\">\nPEFLEET_DONE: a 0a1b"
        }
    };
    assert!(screen.ends_with(end), "{screen}");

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
    let pane = place.pane.as_ref().unwrap();
    let screen = "~ $ claude\nerror: 'auto' is invalid\n~ $\n";
    match kind {
        Kind::Herdr => write(&stage.stub.join("screen").join(pane), screen),
        Kind::Rex | Kind::Tmux => write(
            &stage.stub.join("out").join(NAME),
            "error: 'auto' is invalid\n",
        ),
        Kind::Orca => write(&stage.stub.join("last-words"), "error: 'auto' is invalid"),
    }
    assert_eq!(t.state(&at(&place)), Presence::Gone);
    let (delivery, facts) = give(&*t, &place);
    let why = "the agent does not run in its terminal any more (prompt not sent): error: 'auto' is invalid";
    assert_eq!(delivery.failure("Do it").unwrap().trim_end(), why);
    assert_eq!(facts, []);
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
    // Herdr's shell may not be ready yet. Elsewhere the agent is the command of its place.
    let (text, attempts) = match kind {
        Kind::Herdr => ("cannot start the agent: pane_not_available", 3),
        Kind::Rex | Kind::Tmux | Kind::Orca => ("cannot start the agent: ", 1),
    };
    assert_eq!(why, text);
    assert_eq!(stage.count("calls.log", "agent start"), attempts);
}

/// The place in which a failed start has left the worker
fn place_in(facts: &[Fact]) -> Place {
    let mut places = facts.iter().filter_map(|fact| match fact {
        Fact::Place(place) => Some(place.clone()),
        _ => None,
    });
    places.next_back().expect("no place was opened")
}

fn agent_that_has_ended_is_started_once_more(kind: Kind) {
    let stage = Stage::new();
    stage.behave(NAME, "start-ends");
    let t = terminal(kind, &stage);
    let (failed, facts) = start(&*t, &stage, &NOWHERE);
    assert!(failed.is_err());
    let old = place_in(&facts);
    let before = stage.count("calls.log", "agent start");
    let (again, facts) = start_again(&*t, &stage, &old);
    assert!(matches!(again, Err(StartError::Ended { .. })), "{again:?}");
    assert_eq!(stage.count("calls.log", "agent start"), before + 1);

    // Herdr has a shell for it in the old pane. Elsewhere the place ends with the agent.
    assert_eq!(facts.is_empty(), kind == Kind::Herdr);
    let old = if facts.is_empty() {
        old
    } else {
        place_in(&facts)
    };

    stage.behave(NAME, "done");
    let place = start_again(&*t, &stage, &old).0.unwrap();
    assert_eq!(status(&*t, &place), Some(Status::Idle));
}

fn agent_that_has_come_after_all_is_used(kind: Kind) {
    let stage = Stage::new();
    let t = terminal(kind, &stage);
    let place = start(&*t, &stage, &NOWHERE).0.unwrap();
    let (again, facts) = start_again(&*t, &stage, &place);
    assert_eq!((again, facts), (Ok(place), vec![]));
    assert_eq!(stage.count("calls.log", "agent start"), 1);
}

fn nothing_is_started_again_without_an_answer(kind: Kind) {
    let stage = Stage::new();
    let place = start(&*terminal(kind, &stage), &stage, &NOWHERE).0.unwrap();
    let t = troubled(kind, &stage, "*", "exit 9");
    let (again, facts) = start_again(&*t, &stage, &place);
    assert!(again.unwrap_err().may_run());
    assert_eq!(facts, []);
    assert_eq!(stage.count("calls.log", "agent start"), 1);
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
            (Box::new(rex), "Rex does not answer")
        }
        Kind::Tmux => {
            let mut tmux = stage.tmux();
            tmux.program = broken;
            (Box::new(tmux), "tmux does not answer")
        }
        Kind::Orca => {
            let mut orca = stage.orca();
            orca.program = broken;
            let text = "cannot create a terminal in Orca: Orca does not answer. The agent may be running all the same, so look before you use continue";
            (Box::new(orca), text)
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
        (&delivery, delivery.failure("Do it").as_deref()),
        (&Delivery::Blocked, Some(why))
    );
    assert_eq!(stage.count("calls.log", "agent prompt"), 0);
}

fn prompt_that_does_not_arrive(kind: Kind) {
    let stage = Stage::new();
    stage.behave(NAME, "nodeliver");
    let t = terminal(kind, &stage);
    let place = start(&*t, &stage, &NOWHERE).0.unwrap();
    let (delivery, facts) = give(&*t, &place);
    let (expected, why, attempts) = match kind {
        Kind::Herdr | Kind::Rex => (
            Delivery::Unconfirmed,
            "cannot confirm that the prompt arrived (sent twice)",
            2,
        ),
        // It was typed, and what the agent made of it is unknown.
        Kind::Tmux | Kind::Orca => (
            Delivery::NotRepeated,
            "cannot confirm that the prompt arrived (not sent again, because it may have been typed)",
            1,
        ),
    };
    assert_eq!(delivery.failure("Do it").as_deref(), Some(why));
    assert_eq!(delivery, expected);
    let line = |n| {
        warn(&format!(
            "cannot confirm that the prompt arrived (attempt {n})"
        ))
    };
    let lines: Vec<Fact> = (1..=attempts).map(line).collect();
    assert_eq!(facts, lines);
    assert_eq!(stage.count("calls.log", "agent prompt"), attempts);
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

/// The terminal with a program that does this in place of the calls that begin with one of these words. The others
/// work. Where tmux has its own options first, they do not count.
fn troubled(kind: Kind, stage: &Stage, calls: &str, trouble: &str) -> Box<dyn Terminal> {
    let name = match kind {
        Kind::Herdr => "fake-herdr",
        Kind::Rex => "fake-rex",
        Kind::Tmux => "fake-tmux",
        Kind::Orca => "fake-orca",
    };
    let real = root().join("tests").join(name);
    let text = format!(
        "#!/usr/bin/env bash\nwords=\"$*\"; [ \"$1\" != -u ] || words=\"${{*:6}}\"\ncase \"$words\" in {calls}) {trouble} ;; esac\nexec '{}' \"$@\"",
        real.display()
    );
    let program = stage.on_stage(script(&stage.dir.join("troubled"), &text));
    let limits = Limits {
        question: Duration::from_secs(3),
        change: Duration::from_secs(3),
        ..stage.limits()
    };
    match kind {
        Kind::Herdr => Box::new(Herdr {
            program,
            limits,
            ..stage.herdr()
        }),
        Kind::Rex => Box::new(Rex {
            program,
            limits,
            ..stage.rex()
        }),
        Kind::Tmux => Box::new(Tmux {
            program,
            limits,
            ..stage.tmux()
        }),
        Kind::Orca => Box::new(Orca {
            program,
            limits,
            ..stage.orca()
        }),
    }
}

const HANGS: &str = "exec sleep 60";

/// The worker is alive all the time, and nobody must take it for gone.
fn terminal_that_does_not_answer(kind: Kind) {
    let stage = Stage::new();
    let place = start(&*terminal(kind, &stage), &stage, &NOWHERE).0.unwrap();
    for trouble in [HANGS, "kill -KILL $$", "exec /no/such/program"] {
        let t = troubled(kind, &stage, "*", trouble);
        assert_eq!(t.state(&at(&place)), Presence::NoAnswer, "{trouble}");
        assert_eq!(t.read(&at(&place)), None, "{trouble}");
    }
    let t = troubled(kind, &stage, "*", HANGS);
    // The list of processes knows that without Orca.
    let group = (kind == Kind::Orca).then_some(9001);
    assert_eq!(t.process_group(&at(&place)), group);
    assert!(!t.close(place.workspace.as_ref().unwrap()));
    assert_eq!(stage.count("calls.log", "agent start"), 1);
    assert_eq!(status(&*terminal(kind, &stage), &place), Some(Status::Idle));
}

fn place_that_is_not_opened_in_time(kind: Kind) {
    let stage = Stage::new();
    let (calls, why) = match kind {
        Kind::Herdr => (
            "'workspace create'*",
            "cannot create a workspace: Herdr did not answer within 3s",
        ),
        Kind::Rex => (
            "'new '*",
            "cannot create a Rex session: Rex did not answer within 3s. The agent may be running all the same, so look before you use continue",
        ),
        Kind::Tmux => (
            "*new-session*",
            "cannot create a tmux session: tmux did not answer within 3s. The agent may be running all the same, so look before you use continue",
        ),
        Kind::Orca => (
            "'terminal create'*",
            "cannot create a terminal in Orca: Orca did not answer within 3s. The agent may be running all the same, so look before you use continue",
        ),
    };
    let t = troubled(kind, &stage, calls, HANGS);
    assert_eq!(start(&*t, &stage, &NOWHERE), (Err(why.into()), vec![]));
}

fn agent_that_is_not_started_in_time(kind: Kind) {
    let stage = Stage::new();
    let (calls, why) = match kind {
        Kind::Herdr => (
            "'agent start'*) echo start >> \"$STUB/starts\"; sleep 60 ;; none",
            "cannot start the agent: Herdr did not answer within 3s",
        ),
        Kind::Rex => (
            "'block call'*",
            "cannot start the agent: Rex does not answer",
        ),
        Kind::Tmux => (
            "list-panes*pane_pid*",
            "cannot start the agent: tmux does not answer",
        ),
        Kind::Orca => (
            "'terminal list'*",
            "cannot start the agent: Orca does not answer",
        ),
    };
    let t = troubled(kind, &stage, calls, HANGS);
    assert_eq!(start(&*t, &stage, &NOWHERE).0, Err(why.into()));
    if kind == Kind::Herdr {
        assert_eq!(stage.count("starts", "start"), 1, "no second attempt");
    }
}

fn request_that_is_not_typed_in_time(kind: Kind) {
    let stage = Stage::new();
    let place = start(&*terminal(kind, &stage), &stage, &NOWHERE).0.unwrap();
    let cases: &[(&str, SendAnswer)] = match kind {
        Kind::Herdr => &[("'agent prompt'*", SendAnswer::Unknown)],
        Kind::Rex => &[
            ("'send '*", SendAnswer::Unknown),
            ("'send-key'*", SendAnswer::Unknown),
        ],
        Kind::Tmux => &[
            ("list-panes*", SendAnswer::NotTyped),
            ("load-buffer*", SendAnswer::CannotType),
            ("*paste-buffer*", SendAnswer::NoSign),
            ("*send-keys*", SendAnswer::NoSign),
        ],
        Kind::Orca => &[
            ("'terminal list'*", SendAnswer::NoAnswer),
            ("'terminal read'*", SendAnswer::NoAnswer),
            ("'terminal send'*", SendAnswer::NoSign),
        ],
    };
    for (calls, answer) in cases {
        let t = troubled(kind, &stage, calls, HANGS);
        assert_eq!(t.send(&at(&place), PROMPT), *answer, "{calls}");
    }
    assert_eq!(stage.count("calls.log", "agent prompt"), 0);
}

/// What the stand-in says about a worker that is busy, at a dialog and free again. Cleaning up and watching go by this,
/// and the stories have it from `Plain`.
fn worker_that_works_and_asks(kind: Kind) {
    let stage = Stage::new();
    let t = terminal(kind, &stage);
    let place = start(&*t, &stage, &NOWHERE).0.unwrap();
    for (state, expected) in [
        ("working 50", Status::Working),
        ("blocked 51", Status::Blocked),
        ("idle 52", Status::Idle),
    ] {
        stage.agent(NAME, state);
        assert_eq!(status(&*t, &place), Some(expected), "{state}");
    }
}

macro_rules! for_terminals_with_reports {
    ($($test:ident)*) => {
        mod tmux { $(#[test] fn $test() { super::$test(super::Kind::Tmux) })* }
        mod orca { $(#[test] fn $test() { super::$test(super::Kind::Orca) })* }
    };
}
// Not the one between two attempts, because there is only one.
for_terminals_with_reports! {
    worker_gets_a_prompt gone_worker dialog_at_the_start agent_that_does_not_start no_place_for_the_worker
    agent_that_has_ended_is_started_once_more agent_that_has_come_after_all_is_used nothing_is_started_again_without_an_answer
    nothing_is_typed_into_a_dialog prompt_that_does_not_arrive
    terminal_that_does_not_answer place_that_is_not_opened_in_time agent_that_is_not_started_in_time
    request_that_is_not_typed_in_time worker_that_works_and_asks
}

macro_rules! for_both_terminals {
    ($($test:ident)*) => {
        mod herdr { $(#[test] fn $test() { super::$test(super::Kind::Herdr) })* }
        mod rex { $(#[test] fn $test() { super::$test(super::Kind::Rex) })* }
    };
}
for_both_terminals! {
    worker_gets_a_prompt gone_worker dialog_at_the_start agent_that_does_not_start no_place_for_the_worker
    agent_that_has_ended_is_started_once_more agent_that_has_come_after_all_is_used nothing_is_started_again_without_an_answer
    nothing_is_typed_into_a_dialog prompt_that_does_not_arrive person_acts_between_the_attempts
    terminal_that_does_not_answer place_that_is_not_opened_in_time agent_that_is_not_started_in_time
    request_that_is_not_typed_in_time worker_that_works_and_asks
}

/// What a terminal answers while a worker gets a request with each behavior and a nudge, and then in a dialog and at the
/// end of its agent
fn answers(t: &dyn Terminal, stage: &Stage) -> Vec<String> {
    let mut answers = Vec::new();
    let mut say = |what: &str, answer: &dyn std::fmt::Debug| {
        answers.push(format!("{what}: {answer:?}"));
    };
    say("nobody", &t.state(&at(&NOWHERE)));
    let (place, facts) = start(t, stage, &NOWHERE);
    let place = place.unwrap();
    say(
        "only the place is told",
        &(facts == [Fact::Place(place.clone())]),
    );
    say("started", &status(t, &place));
    for behavior in ["done", "silent", "make:out/made.txt", "human", "working"] {
        stage.behave(NAME, behavior);
        let before = t.state(&at(&place));
        say(behavior, &give(t, &place));
        say("status", &status(t, &place));
        say("it was reported anew", &(t.state(&at(&place)) != before));
    }
    say("made", &read(&stage.dir.join("out/made.txt")));
    stage.behave(NAME, "done");
    let mut go_on = || true;
    let tell = &mut |_| {};
    let nudge = "Are you done?";
    say(
        "nudge",
        &deliver(t, &at(&place), nudge, &pace(), &mut go_on, tell),
    );
    say("screen", &t.read(&at(&place)));
    say("another group", &t.process_group(&at(&place)));
    say("no group", &t.process_group(&at(&NOWHERE)));
    stage.processes(place.pane.as_ref().unwrap(), None);
    say("group", &t.process_group(&at(&place)));
    stage.agent(NAME, "done 50");
    say("finished", &status(t, &place));
    stage.agent(NAME, "blocked 50");
    say("dialog", &give(t, &place));
    stage.end_agent(NAME);
    say("gone", &t.state(&at(&place)));
    say("to nobody", &give(t, &place));
    say("close", &t.close(place.workspace.as_ref().unwrap()));
    // The behaviors that need a repository
    let repo = stage.dir.join("repo");
    repository(&repo);
    run_git(&repo, &["config", "user.name", "pefleet-test"]);
    run_git(&repo, &["config", "user.email", "test@example.invalid"]);
    let again = start_in(t, &repo, &place).0.unwrap();
    say("a new place", &(again != place));
    for behavior in ["commit:sub/made.txt", "branch:part-1"] {
        stage.behave(NAME, behavior);
        say(behavior, &give(t, &again));
        say("status", &status(t, &again));
    }
    say("committed", &read(&repo.join("sub/made.txt")));
    let last = ["log", "-1", "--format=%s", "main", "--name-only"];
    say("commit", &run_git(&repo, &last));
    say("branch", &run_git(&repo, &["branch", "--show-current"]));
    say("clean", &run_git(&repo, &["status", "--porcelain"]));
    say("notify", &t.notify("title", "body"));
    for (log, call) in [
        ("calls.log", "workspace create"),
        ("calls.log", "agent start pf-a"),
        ("calls.log", "agent prompt pf-a "),
        ("calls.log", "workspace close"),
        ("calls.log", "notification show title --body body"),
        ("notify.log", "title"),
    ] {
        say(call, &stage.count(log, call));
    }
    answers
}

/// If the terminal of `stories/` were better behaved than the others, stories would pass and users fail. This is about
/// what it can do. It never fails by itself, and what drivers do then is tested above.
#[test]
fn the_plain_terminal_answers_like_the_stand_in_for_herdr() {
    let (plain, real) = (Stage::new(), Stage::new());
    let stub = plain.stub.clone();
    let found = answers(&Plain { stub }, &plain);
    assert_eq!(found, answers(&real.herdr(), &real));
}

/// `PEFLEET_NOTIFY`, and the notifications of the terminals themselves
#[test]
fn notification_that_hangs_is_cut_off() {
    let stage = Stage::new();
    let hangs = script(&stage.dir.join("hangs"), "#!/usr/bin/env bash\nsleep 60");
    let limits = Limits {
        question: Duration::from_millis(200),
        ..stage.limits()
    };
    let begin = Instant::now();
    let herdr = troubled(Kind::Herdr, &stage, "*", HANGS);
    let late = |shown: Result<(), String>| {
        let why = shown.unwrap_err();
        assert!(why.ends_with("s and was stopped"), "{why}");
    };
    late(notify(Some(&hangs), &*herdr, &limits, "title", "body"));
    late(notify(None, &*herdr, &limits, "title", "body"));
    let rex = Rex {
        osascript: hangs,
        limits,
        ..stage.rex()
    };
    late(rex.notify("title", "body"));
    assert!(begin.elapsed() < Duration::from_secs(30));
}

/// What a machine without a desktop does: nothing there shows a notification, or `notify-send` fails at once.
#[test]
fn a_terminal_says_why_a_notification_was_not_shown() {
    let stage = Stage::new();
    let missing = stage.dir.join("no-notify-send").display().to_string();
    let fails = script(&stage.dir.join("fails"), "#!/usr/bin/env bash\nexit 3");
    let failed = format!(
        "{} failed with exit code 3",
        stage.dir.join("fails").display()
    );
    let (mut rex, mut tmux) = (stage.rex(), stage.tmux());
    for terminal in [&rex as &dyn Terminal, &tmux] {
        let why = format!("there is no program {missing}");
        assert_eq!(terminal.notify("title", "body"), Err(why.clone()));
        assert_eq!(terminal.cannot_notify().unwrap().why, why);
    }
    rex.notify_send = fails.clone();
    tmux.osascript = fails.clone();
    for terminal in [&rex as &dyn Terminal, &tmux] {
        assert_eq!(terminal.notify("title", "body"), Err(failed.clone()));
        assert_eq!(terminal.cannot_notify(), None, "nobody has tried");
    }

    let herdr = stage.herdr();
    assert_eq!(herdr.notify("title", "body"), Ok(()));
    let herdr = troubled(Kind::Herdr, &stage, "notification*", "exit 3");
    let why = herdr.notify("title", "body").unwrap_err();
    assert!(why.ends_with(" failed with exit code 3"), "{why}");
    // This answer is a success, as the schema of Herdr 0.9.5 has it.
    let answers = |reason: &str| {
        let answer = json!({"type": "notification_show", "shown": false, "reason": reason});
        let quiet = format!("echo '{}'; exit", json!({"result": answer}));
        let herdr = troubled(Kind::Herdr, &stage, "notification*", &quiet);
        herdr.notify("title", "body")
    };
    for reason in ["disabled", "no_foreground_client"] {
        let why = format!("Herdr has not shown it ({reason})");
        assert_eq!(answers(reason), Err(why));
    }
    for reason in ["rate_limited", "busy"] {
        assert_eq!(answers(reason), Ok(()), "{reason} passes");
    }
}

/// The directory for short-lived files is that of the queue, and somebody may have moved it.
#[test]
fn herdr_shows_a_notification_without_a_place_for_its_answer() {
    let stage = Stage::new();
    let mut herdr = stage.herdr();
    herdr.limits.scratch = stage.dir.join("gone");
    assert_eq!(herdr.notify("title", "body"), Ok(()));
    assert_eq!(stage.calls("notify.log"), ["title"]);
}

#[test]
fn a_program_for_notifications_that_is_not_executable_is_not_called_missing() {
    let stage = Stage::new();
    let path = stage.dir.join("notify");
    write(&path, "#!/bin/bash");
    let why = format!("{} is not executable", path.display());
    let shown = notify(
        Some(&Program::new(&path)),
        &stage.herdr(),
        &stage.limits(),
        "title",
        "body",
    );
    assert_eq!(shown, Err(why));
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

/// Only this one error says that there is no such agent.
#[test]
fn herdr_with_another_error_does_not_say_that_the_worker_is_gone() {
    let stage = Stage::new();
    let herdr = stage.herdr();
    assert_eq!(herdr.state(&at(&NOWHERE)), Presence::Gone);
    write(&stage.stub.join("down"), "");
    assert_eq!(herdr.state(&at(&NOWHERE)), Presence::NoAnswer);
    let down = r#"echo '{"error":{"code":"server_unavailable"}}' >&2; exit 1"#;
    let t = troubled(Kind::Herdr, &stage, "*", down);
    assert_eq!(t.state(&at(&NOWHERE)), Presence::NoAnswer);
    assert_eq!(t.read(&at(&NOWHERE)), None);
    let warns = "echo careful >&2; echo '{\"error\":{\"code\":\"agent_not_found\"}}' >&2; exit 1";
    let t = troubled(Kind::Herdr, &stage, "*", warns);
    assert_eq!(t.state(&at(&NOWHERE)), Presence::Gone);
    assert_eq!(t.read(&at(&NOWHERE)).as_deref(), Some(""));
    let t = troubled(
        Kind::Herdr,
        &stage,
        "*",
        &format!("echo careful >&2; {down}"),
    );
    assert_eq!(t.read(&at(&NOWHERE)), None);
    let t = troubled(Kind::Herdr, &stage, "*", "echo broken >&2; exit 1");
    assert_eq!(t.read(&at(&NOWHERE)), None);
    let t = troubled(Kind::Herdr, &stage, "*", "echo '{}'; exit 0");
    assert_eq!(t.state(&at(&NOWHERE)), Presence::NoAnswer);
}

const LATE_ERROR: &str = "error: argument 'auto' is invalid";

/// Seen with the real Herdr: an agent that took 5 seconds to end with an error counted as ready after 3. What was
/// typed until then went to the shell.
#[test]
fn herdr_agent_that_ends_before_it_reads_has_not_started() {
    for (behavior, why, attempts) in [
        ("start-late", "it has ended", 1),
        ("start-ends", "timeout", 3),
    ] {
        let stage = Stage::new();
        stage.behave(NAME, behavior);
        let (place, _) = start(&stage.herdr(), &stage, &NOWHERE);
        let why = format!("cannot start the agent: {why}: {LATE_ERROR}");
        assert_eq!(place, Err(why));
        assert_eq!(stage.count("calls.log", "agent start"), attempts);
    }
}

/// Herdr knows no agent, and yet one may be on its way in the pane.
#[test]
fn herdr_starts_nothing_again_where_something_runs() {
    let stage = Stage::new();
    stage.behave(NAME, "start-slow");
    let herdr = stage.herdr();
    let (failed, facts) = start(&herdr, &stage, &NOWHERE);
    assert_eq!(failed, Err("cannot start the agent: timeout".into()));
    assert_eq!(stage.count("calls.log", "agent start"), 1);
    let (again, told) = start_again(&herdr, &stage, &place_in(&facts));
    let why = again.unwrap_err();
    assert!(why.may_run());
    assert_eq!(
        why.why(),
        "cannot start the agent again: something runs in its pane"
    );
    assert_eq!(told, []);
    assert_eq!(stage.count("calls.log", "agent start"), 1);

    // Nor if Herdr does not say what runs there
    let t = troubled(Kind::Herdr, &stage, "'pane process-info'*", "exit 1");
    assert!(start(&*t, &stage, &NOWHERE).0.is_err());
    assert_eq!(stage.count("calls.log", "agent start"), 2);
}

#[test]
fn herdr_agent_that_is_slow_to_read_is_waited_for() {
    let stage = Stage::new();
    let herdr = stage.herdr();
    write(&stage.stub.join("unread"), "2");
    let place = start(&herdr, &stage, &NOWHERE).0.unwrap();
    // A request does not wait, because a person may act on the goal meanwhile.
    write(&stage.stub.join("unread"), "2");
    let why = "the agent does not read its terminal (prompt not sent)";
    assert_eq!(give(&herdr, &place).0, Delivery::Refused(why));
    assert_eq!(stage.count("calls.log", "agent prompt"), 0);
    write(&stage.stub.join("unread"), "9");
    let why = "the agent did not accept input within 3s";
    assert_eq!(start(&herdr, &stage, &NOWHERE).0, Err(why.into()));
}

/// Herdr gets a request as an argument, and its server has a limit too.
#[test]
fn herdr_says_that_a_request_is_too_long() {
    let stage = Stage::new();
    let mut herdr = stage.herdr();
    let place = start(&herdr, &stage, &NOWHERE).0.unwrap();
    // On macOS, the environment counts too.
    let filler = ("FILLER".into(), Some("x".repeat(8 * 1024).into()));
    herdr.program.env.push(filler);
    for text in [
        // The server would take it, but the system does not start the command.
        "x".repeat(1024 * 1024 - 1100),
        // The other way round on macOS: each line break takes two bytes on the way to the server.
        "\n".repeat(600 * 1024),
    ] {
        let answer = herdr.send(&at(&place), &text);
        assert!(matches!(answer, SendAnswer::TooLong(_)), "{answer:?}");
    }
    assert_eq!(stage.count("calls.log", "agent prompt"), 0);
}

/// The agent is there for Herdr, but stopped with Ctrl-Z for example.
#[test]
fn herdr_types_nothing_if_the_shell_is_in_front() {
    let stage = Stage::new();
    let herdr = stage.herdr();
    let place = start(&herdr, &stage, &NOWHERE).0.unwrap();
    let pane = place.pane.as_ref().unwrap();
    write(&stage.stub.join("procinfo").join(pane), "50\n");
    assert_eq!(herdr.send(&at(&place), PROMPT), SendAnswer::NotInFront);
    assert_eq!(stage.count("calls.log", "agent prompt"), 0);
}

/// Somebody else has started it, with `exec`.
#[test]
fn herdr_agent_without_a_shell_gets_its_requests() {
    let stage = Stage::new();
    let herdr = stage.herdr();
    let place = start(&herdr, &stage, &NOWHERE).0.unwrap();
    let pane = place.pane.as_ref().unwrap();
    write(&stage.stub.join("procinfo").join(pane), "exec\n");
    assert_eq!(give(&herdr, &place), (SENT_ONCE, vec![]));
}

#[test]
fn tmux_last_words_are_not_those_of_the_last_turn() {
    let stage = Stage::new();
    let (tmux, place) = in_tmux(&stage);
    assert_eq!(give(&tmux, &place).0, SENT_ONCE);
    write(&stage.stub.join("out").join(NAME), "error: it crashed\n");
    stage.end_agent(NAME);
    assert_eq!(tmux.last_words(&at(&place)), "error: it crashed");
}

#[test]
fn herdr_types_nothing_if_nobody_can_tell_who_reads() {
    let stage = Stage::new();
    let place = start(&stage.herdr(), &stage, &NOWHERE).0.unwrap();
    let broken = || script(&stage.dir.join("broken"), "#!/usr/bin/env bash\nexit 1");
    let (mut no_ps, mut no_stty) = (stage.herdr(), stage.herdr());
    (no_ps.ps, no_stty.stty) = (broken(), broken());
    for herdr in [no_ps, no_stty] {
        let sent = herdr.send(&at(&place), PROMPT);
        assert!(matches!(sent, SendAnswer::Refused(why) if why.contains("`stty`")));
    }
    let t = troubled(Kind::Herdr, &stage, "'pane process-info'*", "exit 1");
    assert_eq!(t.send(&at(&place), PROMPT), SendAnswer::NoAnswer);
    assert_eq!(stage.count("calls.log", "agent prompt"), 0);
}

/// Herdr looks at the foreground too, after the last question.
#[test]
fn herdr_that_refuses_to_type_is_believed() {
    let stage = Stage::new();
    let place = start(&stage.herdr(), &stage, &NOWHERE).0.unwrap();
    for (code, expected) in [
        ("agent_not_ready", SendAnswer::NotInFront),
        ("agent_not_found", SendAnswer::NotInFront),
        ("agent_blocked", SendAnswer::AtDialog),
        ("agent_prompt_failed", SendAnswer::NotTyped),
    ] {
        let says = format!(r#"echo '{{"error":{{"code":"{code}"}}}}' >&2; exit 1"#);
        let t = troubled(Kind::Herdr, &stage, "'agent prompt'*", &says);
        assert_eq!(t.send(&at(&place), PROMPT), expected, "{code}");
    }
}

/// The agent takes `--settings` once. In tmux and Orca, that is the file with the hooks.
#[test]
fn the_agent_gets_the_settings_of_its_launch() {
    let settings = json!({"env": {"A": "b c"}});
    let spec = LaunchSpec {
        kind: "claude".into(),
        args: vec!["--model".into(), "opus".into()],
        settings: Some(settings.clone()),
        reports: true,
    };
    for kind in [Kind::Herdr, Kind::Rex, Kind::Tmux, Kind::Orca] {
        let stage = Stage::new();
        let opening = Opening {
            label: "pefleet:a",
            dir: &stage.dir,
            old: at(&NOWHERE),
            launch: &spec,
        };
        let t = terminal(kind, &stage);
        launch(&*t, &opening, None, &pace(), &mut |_| {}).unwrap();
        let (log, is_word) = match kind {
            Kind::Herdr => ("calls.log", true),
            Kind::Rex => ("rex-calls.log", true),
            Kind::Tmux => ("tmux-calls.log", false),
            Kind::Orca => ("orca-calls.log", false),
        };
        let calls = read(&stage.stub.join(log));
        assert!(calls.contains("--model opus"), "{calls}");
        let word = format!("--model opus --settings={settings}");
        assert_eq!(calls.contains(&word), is_word, "{calls}");
        if is_word {
            continue;
        }
        assert!(!calls.contains("--settings="), "{calls}");
        let launches = fs::read_dir(stage.home().join("workers/a")).unwrap();
        let launches: Vec<_> = launches.map(|launch| launch.unwrap().path()).collect();
        assert_eq!(launches.len(), 1, "{launches:?}");
        let file = read(&launches[0].join("settings.json"));
        let file: serde_json::Value = serde_json::from_str(&file).unwrap();
        assert_eq!(file["env"], settings["env"]);
        assert!(file["hooks"]["Stop"].is_array(), "{file}");
    }
}

#[test]
fn herdr_that_cannot_list_the_worktree_does_no_harm() {
    let stage = Stage::new();
    write(&stage.stub.join("no-worktree-open"), "");
    let spec = LaunchSpec {
        kind: "claude".into(),
        args: vec![],
        settings: None,
        reports: true,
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
    let left = fs::read_dir(&*stage.dir).unwrap().flatten();
    let left = left.filter(|entry| entry.file_name() != "codex").count();
    assert_eq!(left, 1, "only the state of the stand-ins is left");
}

fn herdr_agent(stage: &Stage) -> Place {
    let herdr = stage.herdr();
    let spec = LaunchSpec {
        kind: "claude".into(),
        args: vec![],
        settings: None,
        reports: true,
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
    let renamed = herdr.handover().unwrap().rename(NAME, Some("pf-x"));
    assert_eq!(renamed, Err("no answer from Herdr".into()));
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
    assert!(rex.close(place.workspace.as_ref().unwrap()));
    let why = start(&rex, &stage, &NOWHERE).0;
    assert_eq!(why, Err("the agent did not accept input within 3s".into()));
}

#[test]
fn rex_session_of_a_dead_worker_is_closed() {
    let stage = Stage::new();
    let rex = stage.rex();
    let first = start(&rex, &stage, &NOWHERE).0.unwrap();
    let why = start(&rex, &stage, &first).0.unwrap_err();
    assert!(why.contains("pf-a in the session session:1"), "{why}");
    assert_eq!(stage.count("rex-calls.log", "kill"), 0, "it is alive");
    stage.end_agent(NAME);
    start(&rex, &stage, &first).0.unwrap();
    assert_eq!(stage.count("rex-calls.log", "kill session:1"), 1);
}

/// Its session must not be closed: the worker may be in the middle of its work.
#[test]
fn rex_worker_without_an_answer_keeps_its_session() {
    let stage = Stage::new();
    let first = start(&stage.rex(), &stage, &NOWHERE).0.unwrap();
    let t = troubled(Kind::Rex, &stage, "'block call'*", HANGS);
    let found = start(&*t, &stage, &first);
    assert_eq!(found, (Err("Rex does not answer".into()), vec![]));
    assert_eq!(stage.count("rex-calls.log", "kill"), 0);
    assert_eq!(stage.count("rex-calls.log", "new"), 1);
}

#[test]
fn rex_without_its_server_does_not_say_that_the_worker_is_gone() {
    let stage = Stage::new();
    let place = start(&stage.rex(), &stage, &NOWHERE).0.unwrap();
    let t = troubled(Kind::Rex, &stage, "*", "exit 4");
    assert_eq!(t.state(&at(&place)), Presence::NoAnswer);
    assert_eq!(t.read(&at(&place)), None);
}

#[test]
fn rex_that_says_nothing_readable_does_not_say_that_the_worker_is_gone() {
    let stage = Stage::new();
    let first = start(&stage.rex(), &stage, &NOWHERE).0.unwrap();
    for trouble in [
        "exit 0",
        "echo garbage; exit 0",
        "echo '{}'; exit 0",
        "exit 2",
    ] {
        let t = troubled(Kind::Rex, &stage, "'block call'*", trouble);
        assert_eq!(t.state(&at(&first)), Presence::NoAnswer, "{trouble}");
        assert_eq!(
            start(&*t, &stage, &first).0,
            Err("Rex does not answer".into())
        );
    }
    assert_eq!(stage.count("rex-calls.log", "kill"), 0);
}

#[test]
fn rex_says_that_a_worker_is_gone_only_if_there_is_no_such_block() {
    let stage = Stage::new();
    let first = start(&stage.rex(), &stage, &NOWHERE).0.unwrap();
    for trouble in ["exit 1", "exit 5"] {
        let t = troubled(Kind::Rex, &stage, "*", trouble);
        assert_eq!(t.state(&at(&first)), Presence::NoAnswer, "{trouble}");
        assert_eq!(t.read(&at(&first)), None, "{trouble}");
    }
    let t = troubled(Kind::Rex, &stage, "*", "exit 3");
    assert_eq!(t.state(&at(&first)), Presence::Gone);
    assert_eq!(t.read(&at(&first)).as_deref(), Some(""));
    // Nobody closes the session of a block that was just not found.
    let t = troubled(Kind::Rex, &stage, "'block call'*", "exit 3");
    let _ = start(&*t, &stage, &first);
    assert_eq!(stage.count("rex-calls.log", "new"), 2);
    assert_eq!(stage.count("rex-calls.log", "kill"), 0);
}

#[test]
fn rex_reads_the_last_lines() {
    let stage = Stage::new();
    let mut rex = stage.rex();
    let place = start(&rex, &stage, &NOWHERE).0.unwrap();
    write(&stage.stub.join("out").join(NAME), "one\ntwo\nthree\n\n");
    rex.read_lines = 3;
    assert_eq!(rex.read(&at(&place)).unwrap(), "two\nthree");
}

/// Whatever Rex says about other sessions, a new agent starts only if none is in the way.
#[test]
fn rex_looks_for_another_agent_in_the_same_checkout() {
    let session = "'block ls'*";
    let process = "'block call'*process";
    let says = |answer: &str| format!("echo '{answer}'; exit 0");
    let opens = |calls: &str, trouble: &str| {
        let stage = Stage::new();
        start(&stage.rex(), &stage, &NOWHERE).0.unwrap();
        let t = troubled(Kind::Rex, &stage, calls, trouble);
        let below = stage.dir.join("below");
        fs::create_dir(&below).unwrap();
        fs::create_dir(stage.dir.join(".git")).unwrap();
        let found = start_in(&*t, &below, &NOWHERE).0;
        assert_eq!(found.is_ok(), stage.count("rex-calls.log", "new ") == 2);
        found.map(drop)
    };
    let in_the_way = |found: Result<(), String>| found.unwrap_err().contains("session:1");
    assert!(in_the_way(opens("none", "")), "in the same checkout");
    let nowhere = says(r#"{"child":{"pid":1},"foreground":null,"last_exit":null}"#);
    assert!(in_the_way(opens(process, &nowhere)), "nobody knows where");

    // It has ended, or is gone, or is somewhere else.
    let ended = says(r#"{"child":null,"last_exit":{"exit_code":1}}"#);
    let far = says(r#"{"child":{"cwd":"/"},"last_exit":null}"#);
    for (calls, trouble) in [
        (process, &*ended),
        (process, &far),
        (session, "exit 3"),
        (session, &says(r#"{"blocks":null}"#)),
        (
            session,
            &says(r#"{"blocks":[{"block_id":"block:1","creator_name":"web"}]}"#),
        ),
        // No server, and a version that does not know the question
        ("*' ls --json'", "exit 4"),
        ("*' ls --json'", "exit 2"),
    ] {
        assert_eq!(opens(calls, trouble), Ok(()), "{calls} {trouble}");
    }
    for (calls, trouble) in [
        ("*' ls --json'", "exit 1"),
        ("*' ls --json'", "echo '{}'; exit 0"),
        (session, "exit 1"),
        (session, "echo garbage; exit 0"),
        (process, "exit 1"),
    ] {
        let silent = Err("Rex does not answer".into());
        assert_eq!(opens(calls, trouble), silent, "{calls} {trouble}");
    }
}

/// A person has split the session of the worker, and the worker has ended.
#[test]
fn rex_takes_no_shell_beside_the_old_worker_for_an_agent() {
    let stage = Stage::new();
    let first = start(&stage.rex(), &stage, &NOWHERE).0.unwrap();
    stage.end_agent(NAME);
    let blocks = r#"{"blocks":[{"block_id":"block:1"},{"block_id":"block:9"}]}"#;
    let shell = r#"{"child":{"pid":1},"last_exit":null}"#;
    let both =
        format!("echo '{blocks}'; exit 0 ;; 'block call -s block:9'*) echo '{shell}'; exit 0");
    let t = troubled(Kind::Rex, &stage, "'block ls'*", &both);
    let why = start(&*t, &stage, &NOWHERE).0.unwrap_err();
    assert!(why.contains("session:1"), "another goal cannot tell: {why}");
    start(&*t, &stage, &first).0.unwrap();
    assert_eq!(stage.count("rex-calls.log", "kill session:1"), 1);
}

#[test]
fn a_session_that_cannot_be_opened_says_why() {
    for (kind, calls, expected) in [
        (Kind::Rex, "'new '*", "cannot create a Rex session: no room"),
        (
            Kind::Tmux,
            "*new-session*",
            "cannot create a tmux session: no room",
        ),
    ] {
        let stage = Stage::new();
        let t = troubled(kind, &stage, calls, "echo 'no room' >&2; exit 1");
        assert_eq!(start(&*t, &stage, &NOWHERE).0, Err(expected.into()));
    }
}

/// The configuration file can let a server stay without any pane.
#[test]
fn tmux_starts_the_first_worker_on_an_empty_server() {
    let stage = Stage::new();
    let empty = "[ -e \"$STUB/n\" ] || { echo 'no current target' >&2; exit 1; }";
    let t = troubled(Kind::Tmux, &stage, "list-panes*", empty);
    start(&*t, &stage, &NOWHERE).0.unwrap();
}

/// The queue can be below a directory that looks like the one for the launches of another goal.
#[test]
fn tmux_reads_the_goal_of_a_pane_from_the_end_of_its_mark() {
    for (mark, is_in_the_way) in [
        ("/src/workers/a/home/workers/b/17-1", false),
        ("/src/workers/a/home/workers/a/17-1", true),
    ] {
        let stage = Stage::new();
        let pane = format!("echo '0|%7|{mark}|{}'; exit 0", stage.dir.display());
        let t = troubled(Kind::Tmux, &stage, "list-panes*pane_start_path*", &pane);
        let found = start(&*t, &stage, &NOWHERE).0;
        assert_eq!(found.is_err(), is_in_the_way, "{mark}: {found:?}");
    }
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
    assert_eq!(rex.notify("title", "body"), Ok(()));
    assert_eq!(read(&log), "title|body|", "there is no osascript");
    rex.osascript = script(&stage.dir.join("osascript"), &record);
    assert_eq!(rex.notify("title", "body"), Ok(()));
    assert!(read(&log).ends_with("|end run|title|body|"));
}

// --- tmux -------------------------------------------------------------------

/// A worker in tmux that has started
fn in_tmux(stage: &Stage) -> (Tmux, Place) {
    let tmux = stage.tmux();
    let place = start(&tmux, stage, &NOWHERE).0.unwrap();
    (tmux, place)
}

/// The directory in which a worker reports
fn reports_of(stage: &Stage, place: &Place) -> PathBuf {
    let launch = place.workspace.as_ref().unwrap().rsplit(':').next();
    stage.home().join("workers/a").join(launch.unwrap())
}

/// Let the worker report something.
fn report(stage: &Stage, place: &Place, event: &str) {
    let file = reports_of(stage, place).join("events.jsonl");
    reports::record(file.as_os_str(), event.as_bytes());
}

const SENT_ONCE: Delivery = Delivery::Arrived { sends: 1 };

#[test]
fn tmux_says_what_is_missing_if_the_agent_does_not_report() {
    let nothing = "nothing has reported it. Maybe it shows its first-run screen, wants a login, or asks whether to trust the directory";
    let hooks = "no hook has reported. Maybe hooks are switched off (disableAllHooks, --bare, managed settings)";
    for (files, why) in [
        (&["no-hooks", "unlisted"][..], nothing),
        (&["no-hooks"], hooks),
        (&["unlisted"], "claude agents --json does not list it"),
    ] {
        let stage = Stage::new();
        for file in files {
            write(&stage.stub.join(file), "");
        }
        let tmux = stage.tmux();
        let expected = format!("the agent did not accept input within 3s: {why}");
        assert_eq!(start(&tmux, &stage, &NOWHERE).0, Err(expected));
    }
}

#[test]
fn tmux_worker_that_is_no_longer_listed_counts_as_blocked() {
    let stage = Stage::new();
    let (tmux, place) = in_tmux(&stage);
    write(&stage.stub.join("unlisted"), "");
    assert_eq!(status(&tmux, &place), Some(Status::Blocked));
    assert_eq!(give(&tmux, &place).0, Delivery::Blocked);
    assert_eq!(stage.count("tmux-calls.log", "paste-buffer"), 0);
}

#[test]
fn tmux_does_not_start_what_cannot_work() {
    let program = |stage: &Stage| stage.agents().join("claude").display().to_string();
    for (file, says, expected) in [
        (
            "claude-version",
            "2.1.334 (Claude Code)",
            "Claude Code 2.1.334 is too old for workers in this terminal (CLAUDE). It has to be 2.1.335 or newer",
        ),
        (
            "claude-version",
            "what?",
            "cannot tell the version of Claude Code: CLAUDE --version says \"what?\"",
        ),
        (
            "tmux-version",
            "tmux 3.1c",
            "tmux 3.1c is too old for workers. It has to be 3.2 or newer",
        ),
    ] {
        let stage = Stage::new();
        write(&stage.stub.join(file), says);
        let expected = expected.replace("CLAUDE", &program(&stage));
        let found = start(&stage.tmux(), &stage, &NOWHERE);
        assert_eq!(found, (Err(expected), vec![]));
        assert_eq!(stage.count("tmux-calls.log", "new-session"), 0);
        let left = fs::read_dir(stage.home().join("workers/a"));
        assert_eq!(left.map_or(0, Iterator::count), 0);
    }
}

/// What `doctor` says about it. No server is asked, because the first goal starts it.
#[test]
fn tmux_says_whether_it_is_there_and_new_enough() {
    let stage = Stage::new();
    let mut tmux = stage.tmux();
    let look = |tmux: &Tmux| {
        tmux.look(&Probe {
            scratch: &stage.dir,
            limit: Duration::from_secs(10),
            stop: None,
        })
    };
    let obstacle = |why: &str, repair: &str| {
        let (why, repair) = (why.into(), repair.into());
        Look::Obstacle(Obstacle { why, repair })
    };
    assert_eq!(look(&tmux), Look::Fine("tmux 3.8a".into()));
    write(&stage.stub.join("tmux-version"), "tmux 3.1c");
    let install = "install tmux 3.2 or newer";
    let old = "tmux 3.1c is too old for workers. It has to be 3.2 or newer";
    assert_eq!(look(&tmux), obstacle(old, install));
    assert_eq!(stage.count("tmux-calls.log", ""), 0);
    let broken = "#!/bin/bash\necho broken >&2; exit 1";
    tmux.program = script(&stage.dir.join("broken"), broken);
    let repair = "see whether `tmux -V` works in this terminal";
    let why = "tmux does not answer: broken";
    assert_eq!(look(&tmux), obstacle(why, repair));
    tmux.program = Program::new("/no/tmux");
    let none = "there is no program /no/tmux";
    assert_eq!(look(&tmux), obstacle(none, install));
}

#[test]
fn tmux_does_not_wait_for_an_agent_that_gives_no_answer() {
    let stage = Stage::new();
    let mut tmux = stage.tmux();
    fs::create_dir(stage.dir.join("slow")).unwrap();
    script(&stage.dir.join("slow/claude"), "#!/bin/bash\nexec sleep 20");
    tmux.reports.search_path = stage.dir.join("slow").into();
    tmux.reports.limit = Duration::from_millis(200);
    let begin = Instant::now();
    let why = start(&tmux, &stage, &NOWHERE).0.unwrap_err();
    assert!(why.starts_with("cannot tell the version"), "{why}");
    assert!(begin.elapsed() < Duration::from_secs(10));
}

#[test]
fn tmux_takes_newer_versions_of_itself_and_of_the_agent() {
    for version in ["tmux 3.2", "tmux next-4.0", "tmux master"] {
        let stage = Stage::new();
        write(&stage.stub.join("tmux-version"), version);
        write(&stage.stub.join("claude-version"), "2.2.0 (Claude Code)");
        in_tmux(&stage);
    }
}

#[test]
fn tmux_runs_only_claude_code_without_settings_of_its_own() {
    let tmux = Stage::new().tmux();
    let refuses = |kind: &str, args: &[&str]| {
        let args = args.iter().map(|arg| arg.to_string()).collect();
        tmux.refuses(&LaunchSpec {
            kind: kind.into(),
            args,
            settings: None,
            reports: kind.ends_with("claude"),
        })
    };
    assert_eq!(refuses("/opt/claude", &["--model", "opus"]), None);
    let why = "workers in tmux need Claude Code, which tells pefleet what it does, and not codex. Use Herdr or Rex for other agents";
    assert_eq!(refuses("codex", &[]).as_deref(), Some(why));
    for args in [&["--settings", "x"][..], &["--settings={}"]] {
        assert!(refuses("claude", args).unwrap().contains("--settings"));
    }
}

#[test]
fn tmux_does_not_press_enter_at_a_dialog_that_opens_after_the_paste() {
    let stage = Stage::new();
    let (tmux, place) = in_tmux(&stage);
    let opens = format!(
        "echo blocked 9 > '{}'",
        stage.stub.join("agents").join(NAME).display()
    );
    write(&stage.stub.join("after-paste"), &opens);
    assert_eq!(give(&tmux, &place).0, Delivery::NotRepeated);
    assert_eq!(stage.count("tmux-calls.log", "paste-buffer"), 1);
    assert_eq!(stage.count("tmux-calls.log", "send-keys"), 0);
}

/// The driver looks by itself, because a dialog may have opened since the last look.
#[test]
fn tmux_does_not_paste_at_a_dialog() {
    let stage = Stage::new();
    let (tmux, place) = in_tmux(&stage);
    stage.agent(NAME, "blocked 5");
    assert_eq!(tmux.send(&at(&place), "text"), SendAnswer::AtDialog);
    assert_eq!(stage.count("tmux-calls.log", "paste-buffer"), 0);
}

/// A person has scrolled back, before the request or between its text and Enter.
#[test]
fn tmux_prompt_arrives_although_the_pane_is_in_copy_mode() {
    let stage = Stage::new();
    let (tmux, place) = in_tmux(&stage);
    let mode = stage.stub.join("mode").join(place.pane.as_ref().unwrap());
    write(&mode, "");
    let scrolls = format!("touch '{}'", mode.display());
    write(&stage.stub.join("after-paste"), &scrolls);
    assert_eq!(give(&tmux, &place), (SENT_ONCE, vec![]));
}

#[test]
fn tmux_servers_get_the_configuration_file_of_the_settings() {
    let stage = Stage::new();
    let mut tmux = stage.tmux();
    tmux.conf = "/my own.conf".into();
    let place = start(&tmux, &stage, &NOWHERE).0.unwrap();
    let server = server_for(&stage.home());
    let expected = format!("{server} /my own.conf");
    let calls = stage.calls("tmux-servers.log");
    assert!(calls.iter().all(|call| *call == expected), "{calls:?}");
    // This starts a server too, if there is none.
    let look = tmux.how_to_look(&place).unwrap();
    let end = format!(" -L {server} -f '/my own.conf' attach -t '=pf-a'");
    assert!(look.ends_with(&end), "{look}");
}

#[test]
fn tmux_tells_that_a_draft_went_with_the_prompt() {
    let stage = Stage::new();
    let (tmux, place) = in_tmux(&stage);
    write(
        &stage.stub.join("typed").join(place.pane.as_ref().unwrap()),
        "half a draft ",
    );
    let line = "the prompt arrived together with other text, maybe a draft from the input line";
    assert_eq!(give(&tmux, &place), (SENT_ONCE, vec![warn(line)]));
}

#[test]
fn tmux_prompt_that_somebody_stops_at_once_did_not_arrive() {
    let stage = Stage::new();
    let (mut tmux, place) = in_tmux(&stage);
    stage.behave(NAME, "working");
    let stops = format!(
        "echo '{{\"hook_event_name\": \"Interrupt\"}}' | '{}' worker-event \"$1/events.jsonl\"",
        common::executable().display()
    );
    write(&stage.stub.join("after-enter"), &stops);
    assert_eq!(give(&tmux, &place).0, Delivery::NotRepeated);
    assert_eq!(stage.count("calls.log", "agent prompt"), 1);

    // The same a moment after the report
    let later = format!("({{ sleep 0.3; {stops}; }} > /dev/null 2>&1) &");
    write(&stage.stub.join("after-enter"), &later);
    tmux.settle = Duration::from_secs(2);
    assert_eq!(give(&tmux, &place).0, Delivery::NotRepeated);
}

#[test]
fn tmux_prompt_is_not_taken_for_an_earlier_one_with_the_same_text() {
    let stage = Stage::new();
    let (tmux, place) = in_tmux(&stage);
    assert_eq!(give(&tmux, &place).0, SENT_ONCE);
    stage.behave(NAME, "nodeliver");
    assert_eq!(give(&tmux, &place).0, Delivery::NotRepeated);
}

#[test]
fn tmux_prompt_reaches_a_worker_that_is_busy() {
    let stage = Stage::new();
    let (tmux, place) = in_tmux(&stage);
    stage.behave(NAME, "working");
    for _ in 0..2 {
        assert_eq!(give(&tmux, &place), (SENT_ONCE, vec![]));
        assert_eq!(status(&tmux, &place), Some(Status::Working));
    }
}

#[test]
fn tmux_says_so_if_it_cannot_type() {
    let stage = Stage::new();
    let (mut tmux, place) = in_tmux(&stage);
    let fake = root().join("tests/fake-tmux");
    let text = format!(
        "#!/usr/bin/env bash\ncase \"$*\" in *paste-buffer*) exit 1 ;; esac\nexec '{}' \"$@\"",
        fake.display()
    );
    tmux.program = stage.on_stage(script(&stage.dir.join("no-paste"), &text));
    let (delivery, facts) = give(&tmux, &place);
    let why = "cannot type the prompt into the terminal of the worker (nothing was sent)";
    assert_eq!(
        (&delivery, delivery.failure("Do it").as_deref()),
        (&Delivery::NotSent, Some(why))
    );
    assert_eq!(facts, []);
    assert_eq!(stage.count("tmux-calls.log", "delete-buffer"), 1);
}

#[test]
fn tmux_types_no_escape_sequences() {
    let stage = Stage::new();
    let (tmux, place) = in_tmux(&stage);
    let text = "one\x1b[201~\r\n\ttwo `a` and `0a1b`";
    let sent = deliver(&tmux, &at(&place), text, &pace(), &mut || true, &mut |_| {});
    assert_eq!(sent, SENT_ONCE);
    let screen = read(&stage.stub.join("out").join(NAME));
    assert!(screen.contains("❯ one[201~\n\ttwo `a`"), "{screen}");
}

#[test]
fn tmux_worker_is_done_while_a_command_runs_in_the_background() {
    let stage = Stage::new();
    let (tmux, place) = in_tmux(&stage);
    stage.agent(NAME, "working 5");
    let stop = r#"{"hook_event_name": "Stop", "background_tasks": [{"type": "shell"}]}"#;
    report(&stage, &place, stop);
    assert_eq!(status(&tmux, &place), Some(Status::Done));
    report(&stage, &place, r#"{"hook_event_name": "PreToolUse"}"#);
    assert_eq!(status(&tmux, &place), Some(Status::Working));
}

#[test]
fn tmux_says_in_two_ways_that_there_is_no_server() {
    let stage = Stage::new();
    let (_, place) = in_tmux(&stage);
    for (says, expected) in [
        ("no server running on /tmp/x", Presence::Gone),
        (
            "error connecting to /tmp/x (No such file or directory)",
            Presence::Gone,
        ),
        (
            "error connecting to /tmp/x (Permission denied)",
            Presence::NoAnswer,
        ),
        ("server exited unexpectedly", Presence::NoAnswer),
    ] {
        let t = troubled(
            Kind::Tmux,
            &stage,
            "*",
            &format!("echo '{says}' >&2; exit 1"),
        );
        assert_eq!(t.state(&at(&place)), expected, "{says}");
    }
    // A server without a pane ends, so this is an answer that was lost.
    let t = troubled(Kind::Tmux, &stage, "*", "exit 0");
    assert_eq!(t.state(&at(&place)), Presence::NoAnswer);
}

/// A new server numbers its panes from the beginning. And a person can give a session any name.
#[test]
fn tmux_worker_is_not_mistaken_for_another_one() {
    let stage = Stage::new();
    let (tmux, first) = in_tmux(&stage);
    let mut other = first.clone();
    let place = other.workspace.take().unwrap();
    let (rest, _) = place.rsplit_once(':').unwrap();
    other.workspace = Some(format!("{rest}:1-1"));
    assert_eq!(tmux.state(&at(&other)), Presence::Gone);
    assert!(!tmux.close(other.workspace.as_ref().unwrap()));
    let worker = Worker {
        name: "pf-b",
        place: &first,
    };
    assert_eq!(tmux.state(&worker), Presence::Gone);
    for place in ["", "session:1", "a:b:c:d"] {
        other.workspace = Some(place.into());
        assert_eq!(tmux.state(&at(&other)), Presence::Gone);
    }
    assert_eq!(status(&tmux, &first), Some(Status::Idle));
}

#[test]
fn tmux_gives_a_new_worker_another_session_if_the_old_one_is_there() {
    let stage = Stage::new();
    let (tmux, first) = in_tmux(&stage);
    let why = start(&tmux, &stage, &NOWHERE).0.unwrap_err();
    assert!(why.contains("pf-a in the pane %1 of"), "{why}");
    // It is not in the way of one that works elsewhere.
    let elsewhere = stage.dir.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let second = start_in(&tmux, &elsewhere, &NOWHERE).0.unwrap();
    let command = tmux.how_to_look(&second).unwrap();
    assert!(command.ends_with(" attach -t '=pf-a_2'"), "{command}");
    assert!(tmux.close(second.workspace.as_ref().unwrap()));
    assert!(!reports_of(&stage, &second).exists());
    assert!(reports_of(&stage, &first).exists());
    // The session of one that has ended makes room.
    stage.end_agent(NAME);
    let third = start(&tmux, &stage, &first).0.unwrap();
    assert!(third.workspace.unwrap().contains(":pf-a:"));
    assert!(!reports_of(&stage, &first).exists());
}

#[test]
fn tmux_keeps_two_queues_with_the_same_goal_apart() {
    let stage = Stage::new();
    let (tmux, place) = in_tmux(&stage);
    for shared in [false, true] {
        let mut other = stage.tmux();
        let home = stage.dir.join(format!("other-{shared}"));
        other.reports.workers = home.join("workers");
        fs::create_dir(&home).unwrap();
        if !shared {
            other.server = server_for(&home);
            assert_ne!(other.server, tmux.server);
        }
        let theirs = start_in(&other, &home, &NOWHERE).0.unwrap();
        assert!(other.close(theirs.workspace.as_ref().unwrap()));
        assert_eq!(status(&tmux, &place), Some(Status::Idle));
    }
}

#[test]
fn tmux_asks_for_the_list_as_the_worker_was_started() {
    let stage = Stage::new();
    let mut tmux = stage.tmux();
    tmux.reports.config_dir = Some("/mine".into());
    let place = start(&tmux, &stage, &NOWHERE).0.unwrap();
    tmux.reports.config_dir = None;
    assert_eq!(status(&tmux, &place), Some(Status::Idle));
    let calls = stage.calls("claude-calls.log");
    assert_eq!(calls.last().unwrap(), "agents --json /mine");
    // An upgrade may have removed the agent under its old path.
    let about = r#"{"program": "/no/such/claude", "config_dir": null}"#;
    write(&reports_of(&stage, &place).join("agent.json"), about);
    assert_eq!(status(&tmux, &place), Some(Status::Idle));
}

#[test]
fn tmux_gets_every_argument_as_it_is() {
    let stage = Stage::new();
    let tmux = stage.tmux();
    let dir = stage.dir.join("a #{pid};");
    fs::create_dir(&dir).unwrap();
    let spec = LaunchSpec {
        kind: "claude".into(),
        args: vec!["one;".into(), "a;b".into()],
        settings: None,
        reports: true,
    };
    let opening = Opening {
        label: "pefleet:a",
        dir: &dir,
        old: at(&NOWHERE),
        launch: &spec,
    };
    tmux.open(&opening).unwrap();
    let calls = stage.calls("tmux-calls.log");
    let call = calls.iter().find(|call| call.starts_with("new-session"));
    let call = call.unwrap();
    assert!(call.contains(r"-c DIR/a ##{pid}\; -P"), "{call}");
    assert!(call.ends_with(r"/settings.json one\; a;b"), "{call}");
}

#[test]
fn tmux_worker_gets_nothing_that_belongs_to_the_session_of_pefleet() {
    let foreign = |names: &[&str]| {
        let found = foreign_variables(names.iter().map(OsString::from));
        assert!(found.iter().all(|(_, value)| value.is_none()));
        let names = found
            .into_iter()
            .map(|(name, _)| name.into_string().unwrap());
        names.collect::<Vec<_>>().join(" ")
    };
    let outside = [
        "TMUX",
        "TMUX_PANE",
        "TMUX_TMPDIR",
        "HERDR_ENV",
        "REX_X",
        "PEFLEET_HOME",
        "PATH",
        "CLAUDE_CODE_USE_X",
    ];
    assert_eq!(
        foreign(&outside),
        "TMUX TMUX_PANE HERDR_ENV REX_X PEFLEET_HOME"
    );
    let inside = [
        "CLAUDECODE",
        "CLAUDE_PID",
        "CLAUDE_CODE_SESSION_ID",
        "CLAUDE_CONFIG_DIR",
    ];
    assert_eq!(
        foreign(&inside),
        "CLAUDECODE CLAUDE_PID CLAUDE_CODE_SESSION_ID"
    );
}

// --- Orca -------------------------------------------------------------------

/// A worker in Orca that has started
fn in_orca(stage: &Stage) -> (Orca, Place) {
    let orca = stage.orca();
    let place = start(&orca, stage, &NOWHERE).0.unwrap();
    (orca, place)
}

/// The directory in which a worker in Orca reports
fn reports_in_orca(stage: &Stage, place: &Place) -> PathBuf {
    let launch = place.workspace.as_ref().unwrap().split(':').nth(1);
    stage.home().join("workers/a").join(launch.unwrap())
}

fn typed_in_orca(stage: &Stage) -> usize {
    stage.count("orca-calls.log", "terminal send")
}

/// Open a worker for Claude Code with these arguments.
fn open_in_orca(orca: &Orca, dir: &Path, args: &[&str]) -> Result<Place, String> {
    let spec = LaunchSpec {
        kind: "claude".into(),
        args: args.iter().map(|arg| arg.to_string()).collect(),
        settings: None,
        reports: true,
    };
    orca.open(&Opening {
        label: "pefleet:a",
        dir,
        old: at(&NOWHERE),
        launch: &spec,
    })
    .map_err(StartError::why)
}

/// The line that Orca would type into a shell
fn line_in_orca(stage: &Stage, place: &Place) -> String {
    let terminal = stage.stub.join("orca").join(place.pane.as_ref().unwrap());
    read(&terminal.join("line")).trim_end().into()
}

/// The user can have any of these as login shell. A long line reaches the shell from a file, with `.` or, in fish,
/// with `eval`, and a short one as if typed.
#[test]
fn orca_line_means_the_same_in_every_shell() {
    let stage = Stage::new();
    let dir = stage.dir.join("a $HOME `b` & \"c\" *");
    fs::create_dir(&dir).unwrap();
    let mut orca = stage.orca();
    orca.reports.config_dir = Some("/my own ~".into());
    let args = ["--model", "a b", "!x $(y) ; #z & \"q\"", "-é"];
    let place = open_in_orca(&orca, &dir, &args).unwrap();
    let line = line_in_orca(&stage, &place);
    assert!(line.starts_with("/usr/bin/env -u CLAUDECODE "), "{line}");
    assert!(line.ends_with("; exit"), "{line}");
    assert!(!line.contains("exec"), "{line}");

    // The same line with an agent that tells what it got
    let said = stage.dir.join("said");
    let tells = format!(
        "#!/bin/bash\nprintf '%s|' \"$CLAUDE_CONFIG_DIR\" \"${{TMUX-none}}\" \"${{PEFLEET_HOME-none}}\" \"${{@:3}}\" > '{}'",
        said.display()
    );
    script(&stage.dir.join("tells"), &tells);
    let agent = stage.agents().join("claude").display().to_string();
    let line = line.replace(&agent, &stage.dir.join("tells").display().to_string());
    let file = stage.dir.join("line");
    write(&file, &format!("{line}\n"));
    let by_file = format!(". '{}'\necho left\n", file.display());
    let in_fish = format!("eval (string collect < '{}')\necho left\n", file.display());
    let typed = format!("{line}\necho left\n");
    let mut shells = 0;
    for (shell, text) in [
        ("sh", &typed),
        ("sh", &by_file),
        ("bash", &typed),
        ("bash", &by_file),
        ("zsh", &typed),
        ("zsh", &by_file),
        ("fish", &typed),
        ("fish", &in_fish),
    ] {
        let input = stage.dir.join("input");
        write(&input, text);
        let mut command = std::process::Command::new(shell);
        command.stdin(fs::File::open(&input).unwrap());
        command.env("TMUX", "x").env("HOME", &*stage.dir);
        command.env("PEFLEET_HOME", "/elsewhere");
        // Not every machine has all of them.
        let Ok(output) = command.output() else {
            continue;
        };
        shells += 1;
        let expected = "/my own ~|none|none|--model|a b|!x $(y) ; #z & \"q\"|-é|";
        assert_eq!(read(&said), expected, "{shell}: {text}");
        assert_eq!(output.stdout, b"", "{shell} has to end: {text}");
        fs::remove_file(&said).unwrap();
    }
    assert!(shells >= 4, "only {shells} were tried");
}

#[test]
fn orca_does_not_type_what_shells_read_differently() {
    let stage = Stage::new();
    let orca = stage.orca();
    for arg in ["it's", r"a\b", "a\nb"] {
        let why = open_in_orca(&orca, &stage.dir, &[arg]).unwrap_err();
        let start =
            format!("workers in Orca cannot have the argument {arg}: it has a single quote");
        assert!(why.starts_with(&start), "{why}");
    }
    let dir = stage.dir.join("it's");
    fs::create_dir_all(dir.join("sub")).unwrap();
    write(&dir.join(".git"), "");
    let why = open_in_orca(&orca, &dir.join("sub"), &[]).unwrap_err();
    assert!(why.contains("cannot type this into a shell: "), "{why}");
    assert_eq!(stage.count("orca-calls.log", "terminal create"), 0);
    let left = fs::read_dir(stage.home().join("workers/a")).unwrap();
    assert_eq!(left.count(), 0);
}

#[test]
fn orca_runs_only_claude_code_without_settings_of_its_own() {
    let orca = Stage::new().orca();
    let refuses = |kind: &str, args: &[&str]| {
        let args = args.iter().map(|arg| arg.to_string()).collect();
        orca.refuses(&LaunchSpec {
            kind: kind.into(),
            args,
            settings: None,
            reports: kind.ends_with("claude"),
        })
    };
    assert_eq!(refuses("/opt/claude", &["--model", "opus"]), None);
    assert!(
        refuses("codex", &[])
            .unwrap()
            .starts_with("workers in Orca need Claude Code")
    );
    assert!(refuses("claude", &["--settings", "x"]).is_some());
}

/// Orca knows a worktree only by its top, and by the path that git has for it.
#[test]
fn orca_worker_below_the_top_of_a_worktree_starts_there() {
    let stage = Stage::new();
    let top = stage.dir.join("top");
    fs::create_dir_all(top.join("my sub")).unwrap();
    write(&top.join(".git"), "gitdir: /main/.git/worktrees/top");
    let link = stage.dir.join("link");
    std::os::unix::fs::symlink(&top, &link).unwrap();
    let place = open_in_orca(&stage.orca(), &link.join("my sub"), &[]).unwrap();
    let line = line_in_orca(&stage, &place);
    let start = format!("cd '{}/my sub' && /usr/bin/env ", top.display());
    assert!(line.starts_with(&start), "{line}");
    let calls = stage.calls("orca-calls.log");
    let call = "terminal create --worktree=path:DIR/top --title=pf-a ";
    assert!(calls[0].starts_with(call), "{}", calls[0]);
}

/// One that gets as much time as a real one
fn patient_in(stage: &Stage) -> Orca {
    Orca {
        second: Duration::from_millis(100),
        ready_secs: 100,
        ..stage.orca()
    }
}

#[test]
fn orca_that_does_not_know_the_worktree_yet_is_asked_again() {
    let stage = Stage::new();
    write(&stage.stub.join("orca-late"), "8");
    start(&patient_in(&stage), &stage, &NOWHERE).0.unwrap();
    assert_eq!(stage.count("orca-calls.log", "terminal create"), 9);

    // The waiting has an end.
    let stage = Stage::new();
    write(&stage.stub.join("orca-late"), "99");
    let why = start(&stage.orca(), &stage, &NOWHERE).0.unwrap_err();
    let dir = stage.dir.display();
    let expected = format!(
        "cannot create a terminal in Orca: Orca does not know {dir} yet. It may only need more time, and continue tries again. If Orca does not have the repository, add"
    );
    assert!(why.starts_with(&expected), "{why}");
    assert_eq!(stage.count("orca-calls.log", "terminal create"), 4);

    // A person has not added the repository. That is said without all the waiting.
    let stage = Stage::new();
    write(&stage.stub.join("orca-unknown"), "99");
    let why = start(&patient_in(&stage), &stage, &NOWHERE).0.unwrap_err();
    assert_eq!(stage.count("orca-calls.log", "terminal create"), 4);
    let dir = stage.dir.display();
    let expected = format!(
        "cannot create a terminal in Orca: Orca does not know {dir}. To repair it, add the repository to Orca with `orca repo add --path '{dir}'`, and let Orca show its worktrees with `orca repo set --repo 'path:{dir}' --external-worktree-visibility show`. Then use continue. If you have just added it, Orca may only need more time"
    );
    assert_eq!(why, expected);
    let left = fs::read_dir(stage.home().join("workers/a")).unwrap();
    assert_eq!(left.count(), 0);
}

/// It looks for the main checkout as well, and may not have found that either. And not every repository says where that is.
#[test]
fn orca_gets_its_time_if_it_may_have_the_repository() {
    let waits = |stage: &Stage| {
        write(&stage.stub.join("orca-unknown"), "8");
        start(&patient_in(stage), stage, &NOWHERE).0.unwrap();
        assert!(stage.count("orca-calls.log", "terminal create") > 4);
    };
    let stage = Stage::new();
    write(
        &stage.stub.join("orca-repos"),
        &format!("/elsewhere\n{}\n", stage.dir.display()),
    );
    waits(&stage);

    // An answer that pefleet does not understand
    let stage = Stage::new();
    write(&stage.stub.join("orca-unknown"), "8");
    let mut orca = patient_in(&stage);
    let fake = root().join("tests/fake-orca");
    let answer = r#"{"ok": true, "result": {"repos": [{"location": "/x"}]}}"#;
    let text = format!(
        "#!/bin/bash\n[ \"$1 $2\" != 'repo list' ] || {{ echo '{answer}'; exit; }}\nexec '{}' \"$@\"",
        fake.display()
    );
    orca.program = stage.on_stage(script(&stage.dir.join("other"), &text));
    start(&orca, &stage, &NOWHERE).0.unwrap();

    let stage = Stage::new();
    let elsewhere = stage.dir.join("files/worktrees/x");
    write(&elsewhere.join("commondir"), "../..");
    let _ = fs::remove_dir_all(stage.dir.join(".git"));
    write(
        &stage.dir.join(".git"),
        &format!("gitdir: {}\n", elsewhere.display()),
    );
    waits(&stage);
}

/// Somebody has put the goal back while Orca looked for the worktree, and another process starts it too.
#[test]
fn orca_gets_one_agent_from_two_starts() {
    let stage = Stage::new();
    write(&stage.stub.join("orca-late"), "9999");
    let creates = || stage.count("orca-calls.log", "terminal create");
    std::thread::scope(|scope| {
        let first = scope.spawn(|| start(&patient_in(&stage), &stage, &NOWHERE).0);
        let begin = Instant::now();
        while creates() < 2 && begin.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let second = scope.spawn(|| start(&patient_in(&stage), &stage, &NOWHERE).0);
        let why = first.join().unwrap().unwrap_err();
        assert!(
            why.ends_with("another start of this goal has begun meanwhile"),
            "{why}"
        );
        write(&stage.stub.join("orca-late"), "0");
        second.join().unwrap().unwrap();
    });
    assert_eq!(
        stage.count("orca-calls.log", "the shell starts the agent"),
        1
    );
}

#[test]
fn orca_is_not_waited_for_when_pefleet_has_to_end() {
    static STOP: AtomicBool = AtomicBool::new(true);
    let stage = Stage::new();
    write(&stage.stub.join("orca-late"), "9999");
    let mut orca = patient_in(&stage);
    orca.stop = Some(&STOP);
    let why = start(&orca, &stage, &NOWHERE).0.unwrap_err();
    assert!(why.contains("told to end"), "{why}");
    assert_eq!(stage.count("orca-calls.log", "terminal create"), 1);
    assert_eq!(
        fs::read_dir(stage.home().join("workers/a"))
            .unwrap()
            .count(),
        0
    );
}

/// What `doctor` says about it
#[test]
fn orca_says_whether_it_runs_and_knows_the_repository() {
    let stage = Stage::new();
    let mut orca = stage.orca();
    let look = |orca: &Orca| {
        orca.look(&Probe {
            scratch: &stage.dir,
            limit: Duration::from_secs(10),
            stop: None,
        })
    };
    let why = |orca: &Orca| match look(orca) {
        Look::Obstacle(Obstacle { why, .. }) => why,
        look => panic!("{look:?}"),
    };
    let dir = stage.dir.display();
    assert_eq!(look(&orca), Look::Fine("Orca 1.4.0".into()));
    write(&stage.stub.join("orca-unknown"), "1");
    assert_eq!(why(&orca), format!("Orca does not know {dir}"));
    write(&stage.stub.join("unreachable"), "");
    assert_eq!(why(&orca), "Orca is not running");
    let calls = stage.calls("orca-calls.log");
    let asks = |call: &String| call.starts_with("status ") || call.starts_with("worktree show ");
    assert!(calls.iter().all(asks), "it changes nothing: {calls:?}");
    orca.program = script(
        &stage.dir.join("broken"),
        "#!/bin/bash\necho broken; exit 1",
    );
    assert_eq!(why(&orca), "Orca does not answer");
    orca.program = Program::new("/no/orca");
    assert_eq!(why(&orca), "there is no program /no/orca");
    fs::remove_file(stage.stub.join("unreachable")).unwrap();
    let t = troubled(Kind::Orca, &stage, "'worktree show'*", "exit 1");
    let look = t.look(&Probe {
        scratch: &stage.dir,
        limit: Duration::from_secs(10),
        stop: None,
    });
    assert!(matches!(look, Look::Unclear(_)), "{look:?}");
}

/// Orca would type into the agent without asking whenever it does not recognize it.
#[test]
fn orca_is_not_asked_to_type_at_a_dialog() {
    let stage = Stage::new();
    let (orca, place) = in_orca(&stage);
    stage.agent(NAME, "blocked 5");
    assert_eq!(orca.send(&at(&place), "text"), SendAnswer::AtDialog);
    write(&stage.stub.join("unlisted"), "");
    stage.agent(NAME, "idle 5");
    assert_eq!(orca.send(&at(&place), "text"), SendAnswer::AtDialog);
    assert_eq!(typed_in_orca(&stage), 0);
}

#[test]
fn orca_request_does_not_go_with_a_draft() {
    let stage = Stage::new();
    let (mut orca, place) = in_orca(&stage);
    let draft = stage.stub.join("draft").join(place.pane.as_ref().unwrap());
    write(&draft, "half a draft");
    let draft_there =
        "there is text in the input line of the worker. Send or delete it (prompt not sent)";
    let unseen = "Orca does not show the screen of the worker, so there may be text in its input line (prompt not sent)";
    assert_eq!(give(&orca, &place).0, Delivery::Refused(draft_there));
    assert_eq!(typed_in_orca(&stage), 0);
    fs::remove_file(&draft).unwrap();
    // Nobody knows whether there is one. In the second case, it would be a command of the person.
    let line = "─".repeat(20);
    let screen = stage.stub.join("screen").join(place.pane.as_ref().unwrap());
    for (rows, why) in [
        (
            r#"{"source": "screen-unavailable", "tail": ["words"]}"#.to_string(),
            unseen,
        ),
        (
            format!(r#"{{"source": "screen", "tail": ["{line}", "! make", "{line}"]}}"#),
            draft_there,
        ),
    ] {
        write(&screen, &rows);
        assert_eq!(give(&orca, &place).0, Delivery::Refused(why), "{rows}");
        assert_eq!(typed_in_orca(&stage), 0);
    }
    fs::remove_file(&screen).unwrap();
    write(&draft, "half a draft");
    // The person sends it meanwhile.
    orca.reports.pause = Duration::from_secs(2);
    let looks = || stage.count("orca-calls.log", "terminal read");
    let before = looks();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let begin = Instant::now();
            while looks() == before && begin.elapsed() < Duration::from_secs(20) {
                std::thread::sleep(Duration::from_millis(10));
            }
            // The stand-in writes down a call before it answers.
            std::thread::sleep(Duration::from_millis(500));
            fs::remove_file(&draft).unwrap();
        });
        assert_eq!(give(&orca, &place), (SENT_ONCE, vec![]));
    });
}

/// In the first case a shell would run the request, and in the second one too.
#[test]
fn orca_types_nothing_if_the_shell_would_get_it() {
    let stage = Stage::new();
    let (orca, place) = in_orca(&stage);
    let handle = place.pane.clone().unwrap();
    // A person has suspended the agent.
    let behind = stage.stub.join("behind").join(&handle);
    write(&behind, "");
    assert_eq!(status(&orca, &place), Some(Status::Blocked));
    assert_eq!(orca.process_group(&at(&place)), None);
    assert_eq!(orca.send(&at(&place), PROMPT), SendAnswer::NotInFront);
    fs::remove_file(&behind).unwrap();
    assert_eq!(status(&orca, &place), Some(Status::Idle));
    // The agent has ended, and its shell has not.
    write(&stage.stub.join("shell").join(&handle), "");
    stage.end_agent(NAME);
    assert_eq!(status(&orca, &place), Some(Status::Blocked));
    assert_eq!(orca.send(&at(&place), PROMPT), SendAnswer::NotInFront);
    assert_eq!(typed_in_orca(&stage), 0);
}

#[test]
fn orca_that_is_not_running_does_not_say_that_the_worker_is_gone() {
    let stage = Stage::new();
    let (orca, place) = in_orca(&stage);
    let down = stage.stub.join("unreachable");
    write(&down, "");
    assert_eq!(orca.state(&at(&place)), Presence::NoAnswer);
    assert_eq!(orca.read(&at(&place)), None);
    assert_eq!(orca.send(&at(&place), PROMPT), SendAnswer::NoAnswer);
    assert_eq!(give(&orca, &place).0, Delivery::NoAnswer);
    assert!(!orca.close(place.workspace.as_ref().unwrap()));
    assert!(reports_in_orca(&stage, &place).exists());
    fs::remove_file(down).unwrap();
    assert_eq!(status(&orca, &place), Some(Status::Idle));
}

/// Orca was started again, and its terminals have other handles.
#[test]
fn orca_worker_is_found_after_orca_was_started_again() {
    let stage = Stage::new();
    let (orca, place) = in_orca(&stage);
    let terminals = stage.stub.join("orca");
    fs::rename(terminals.join("term_1"), terminals.join("term_77")).unwrap();
    assert_eq!(status(&orca, &place), Some(Status::Idle));
    assert_eq!(give(&orca, &place), (SENT_ONCE, vec![]));
    let sent = stage.count("orca-calls.log", "terminal send --terminal=term_77 ");
    assert_eq!(sent, 1);
    assert!(orca.read(&at(&place)).unwrap().contains("PEFLEET_DONE"));
    assert!(orca.close(place.workspace.as_ref().unwrap()));
    assert!(!reports_in_orca(&stage, &place).exists());
}

/// Orca has lost the terminal, and the agent goes on in the worktree.
#[test]
fn orca_starts_no_second_agent() {
    let stage = Stage::new();
    let (orca, place) = in_orca(&stage);
    fs::create_dir(stage.stub.join("lost")).unwrap();
    let lost_dir = stage.stub.join("lost/term_1");
    fs::rename(stage.stub.join("orca/term_1"), &lost_dir).unwrap();
    // That is not "no answer", which would say something about the other goals in Orca too.
    let lost = || match orca.state(&at(&place)) {
        Presence::Alive { status, .. } => status,
        presence => panic!("{presence:?}"),
    };
    let without = Status::Other("its terminal is not known, PID 9001".into());
    assert_eq!(lost(), without);
    assert_eq!(status(&orca, &NOWHERE), Some(without));
    for place in [&place, &NOWHERE] {
        let answer = orca.send(&at(place), PROMPT);
        assert!(matches!(answer, SendAnswer::Refused(_)), "{answer:?}");
    }
    assert_eq!(typed_in_orca(&stage), 0);
    // Also if nobody knows its place, because the answer of Orca was lost
    let why = "an agent for this goal still runs (PID 9001), and a second one would work in the same place. End it first";
    for old in [&place, &NOWHERE] {
        assert_eq!(start(&orca, &stage, old), (Err(why.into()), vec![]));
    }
    assert_eq!(stage.count("orca-calls.log", "terminal create"), 1);
    assert!(reports_in_orca(&stage, &place).exists());
    // `PEFLEET_HOME` was moved after the agent was started.
    let launch = read(&lost_dir.join("launch"));
    let name = launch.trim().rsplit_once('/').unwrap().1;
    write(
        &lost_dir.join("launch"),
        &format!("/before/workers/a/{name}\n"),
    );
    assert_eq!(start(&orca, &stage, &NOWHERE).0, Err(why.into()));
    write(&lost_dir.join("launch"), &launch);

    stage.end_agent(NAME);
    assert_eq!(orca.state(&at(&place)), Presence::Gone);
    start(&orca, &stage, &place).0.unwrap();
    assert!(!reports_in_orca(&stage, &place).exists());
}

/// It may not know for a moment which terminals there are.
#[test]
fn orca_may_be_silent_twice_while_an_agent_starts() {
    for (times, expected) in [
        (2, Ok(())),
        (
            3,
            Err("cannot start the agent: Orca does not answer".into()),
        ),
    ] {
        let stage = Stage::new();
        let trouble = format!(
            "echo >> \"$STUB/asked\"; [ \"$(wc -l < \"$STUB/asked\")\" -gt {times} ] || exit 1"
        );
        let t = troubled(Kind::Orca, &stage, "'terminal list'*", &trouble);
        assert_eq!(start(&*t, &stage, &NOWHERE).0.map(drop), expected);
    }
}

#[test]
fn orca_without_the_list_of_processes_does_not_say_that_the_worker_is_gone() {
    let stage = Stage::new();
    let (orca, place) = in_orca(&stage);
    write(&stage.stub.join("no-ps"), "");
    assert_eq!(orca.state(&at(&place)), Presence::NoAnswer);
    stage.end_agent(NAME);
    assert_eq!(orca.state(&at(&place)), Presence::NoAnswer);
    let why = "cannot list the processes, so nobody knows which agents run";
    assert_eq!(start(&orca, &stage, &place).0, Err(why.into()));
}

#[test]
fn orca_says_that_a_worker_is_gone_only_if_it_knows_all_terminals() {
    let stage = Stage::new();
    let (orca, place) = in_orca(&stage);
    stage.end_agent(NAME);
    let dead = r#".terminals += [{handle: "term_1", connected: false} + $more]"#;
    let dead = |more: &str| dead.replace("$more", more);
    for (filter, expected) in [
        (".", Presence::Gone),
        ("del(.hostScope)", Presence::Gone),
        (&dead("{}"), Presence::Gone),
        (&dead(r#"{verdict: "exited"}"#), Presence::Gone),
        (&dead(r#"{verdict: "unverifiable"}"#), Presence::NoAnswer),
        (".truncated = true", Presence::NoAnswer),
        (r#".hostScope.hostIds = ["elsewhere"]"#, Presence::NoAnswer),
        ("del(.terminals)", Presence::NoAnswer),
    ] {
        write(&stage.stub.join("orca-list"), filter);
        assert_eq!(orca.state(&at(&place)), expected, "{filter}");
    }
}

#[test]
fn orca_tells_what_became_of_a_request() {
    let refuses = |code: &str, data: &str| {
        format!(
            r#"echo '{{"ok": false, "error": {{"code": "{code}", "message": "", "data": {data}}}}}'; exit 1"#
        )
    };
    for (trouble, expected) in [
        (
            refuses("agent_prompt_blocked", r#"{"effectsApplied": false}"#),
            SendAnswer::AtDialog,
        ),
        (
            refuses("terminal_not_writable", r#"{"effectsApplied": false}"#),
            SendAnswer::CannotType,
        ),
        (
            refuses("runtime_unavailable", r#"{"requestSent": false}"#),
            SendAnswer::CannotType,
        ),
        (refuses("runtime_timeout", "null"), SendAnswer::NoSign),
        // Orca has typed the text, and then it found the dialog or lost the terminal.
        (refuses("agent_prompt_blocked", "null"), SendAnswer::NoSign),
        (refuses("terminal_not_writable", "null"), SendAnswer::NoSign),
        ("echo what; exit 1".into(), SendAnswer::NoSign),
    ] {
        let stage = Stage::new();
        let (_, place) = in_orca(&stage);
        let t = troubled(Kind::Orca, &stage, "'terminal send'*", &trouble);
        assert_eq!(t.send(&at(&place), PROMPT), expected, "{trouble}");
    }
    // The answer was lost, but the agent has the request.
    let stage = Stage::new();
    let (_, place) = in_orca(&stage);
    let fake = root().join("tests/fake-orca");
    let trouble = format!("'{}' \"$@\" > /dev/null; exit 1", fake.display());
    let t = troubled(Kind::Orca, &stage, "'terminal send'*", &trouble);
    assert_eq!(
        t.send(&at(&place), PROMPT),
        SendAnswer::Arrived { alone: true }
    );
}

#[test]
fn orca_prompt_that_somebody_stops_at_once_did_not_arrive() {
    let stage = Stage::new();
    let (orca, place) = in_orca(&stage);
    stage.behave(NAME, "working");
    let stops = format!(
        "echo '{{\"hook_event_name\": \"Interrupt\"}}' | '{}' worker-event \"$1/events.jsonl\"",
        common::executable().display()
    );
    write(&stage.stub.join("after-send"), &stops);
    assert_eq!(give(&orca, &place).0, Delivery::NotRepeated);
    assert_eq!(typed_in_orca(&stage), 1);
}

/// A request can begin with `--`, and one in a paste can have escape sequences in it.
#[test]
fn orca_gets_the_text_as_it_is_but_without_escape_sequences() {
    let stage = Stage::new();
    let (orca, place) = in_orca(&stage);
    let text = "--one\x1b[201~\r\n\ttwo `a` and `0a1b`";
    let sent = deliver(&orca, &at(&place), text, &pace(), &mut || true, &mut |_| {});
    assert_eq!(sent, SENT_ONCE);
    let screen = read(&stage.stub.join("out").join(NAME));
    assert!(screen.contains("❯ --one[201~\n\ttwo `a`"), "{screen}");
}

#[test]
fn orca_screen_has_its_wrapped_lines_joined() {
    let stage = Stage::new();
    let (orca, place) = in_orca(&stage);
    let rows = r#"{"tail": ["one lo", "ng line", "two"], "tailRows": [{"wrapped": false}, {"wrapped": true}, {"wrapped": false}]}"#;
    write(&stage.stub.join("screen/term_1"), rows);
    assert_eq!(orca.read(&at(&place)).unwrap(), "one long line\ntwo");
}

#[test]
fn orca_worker_that_has_ended_leaves_its_last_words() {
    let stage = Stage::new();
    stage.behave(NAME, "start-fail");
    write(&stage.stub.join("last-words"), "unknown option --modell");
    let why = start(&stage.orca(), &stage, &NOWHERE).0.unwrap_err();
    assert_eq!(why, "cannot start the agent: unknown option --modell ");

    let stage = Stage::new();
    let (orca, place) = in_orca(&stage);
    assert_eq!(give(&orca, &place).0, SENT_ONCE);
    stage.end_agent(NAME);
    let said = orca.read(&at(&place)).unwrap();
    assert!(said.ends_with("\nPEFLEET_DONE: a 0a1b"), "{said}");
}

#[test]
fn orca_place_is_not_closed_before_the_agent_has_ended() {
    let stage = Stage::new();
    let (orca, place) = in_orca(&stage);
    fs::create_dir(stage.stub.join("lost")).unwrap();
    let files = ["agent", "pid", "launch"];
    for file in files {
        let (from, to) = (
            stage.stub.join("orca/term_1"),
            stage.stub.join("lost/term_1"),
        );
        write(&to.join(file), &read(&from.join(file)));
    }
    assert!(!orca.close(place.workspace.as_ref().unwrap()));
    assert!(reports_in_orca(&stage, &place).exists());
}

#[test]
fn orca_worker_is_found_among_all_processes() {
    let stage = Stage::new();
    let (mut orca, place) = in_orca(&stage);
    let settings = reports_in_orca(&stage, &place).join("settings.json");
    let args = format!(
        "/my apps/claude --settings {} --model x",
        settings.display()
    );
    let mut group = |table: &str| {
        let text = format!(
            "#!/bin/bash\ncat <<'END'\n{}\nEND",
            table.replace("AGENT", &args)
        );
        orca.ps = script(&stage.dir.join("ps"), &text);
        orca.process_group(&at(&place))
    };
    assert_eq!(
        group("  1  1  0 Ss init\n 50 50 70 Ss -zsh\n 70 70 70 S+ AGENT"),
        Some(70)
    );
    // It can have started itself again as a helper, also in the background.
    assert_eq!(
        group("8 8 -1 S AGENT\n70 70 70 S+ AGENT\n71 70 70 S+ AGENT"),
        Some(70)
    );
    assert_eq!(group("70 70 50 T AGENT"), None, "suspended");
    assert_eq!(group("70 70 70 Z+ AGENT"), None, "ended");
    assert_eq!(group("70 70 70 S+ /my apps/claude --settings /other"), None);
}

#[test]
fn orca_tells_how_to_get_to_a_worker() {
    let stage = Stage::new();
    let (orca, place) = in_orca(&stage);
    let command = orca.how_to_look(&place).unwrap();
    assert!(
        command.ends_with("/fake-orca terminal switch --terminal term_1"),
        "{command}"
    );
    // The launch is a part of a path that is removed.
    for workspace in ["", "a:b", "a::c", ":b:c", "term_1:..:c", "term_1:x/y:c"] {
        let place = Place {
            pane: None,
            workspace: Some(workspace.into()),
        };
        let lost = Status::Other("its terminal is not known, PID 9001".into());
        assert_eq!(status(&orca, &place), Some(lost), "{workspace}");
        assert!(!orca.close(workspace));
    }
    assert_eq!(status(&orca, &place), Some(Status::Idle));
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
