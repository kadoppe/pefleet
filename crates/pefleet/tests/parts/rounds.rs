//! Rounds in which something goes wrong: crashes, writes that fail, signals, a terminal that cannot do what it is asked.

use crate::common;

use std::io::Write;
use std::os::unix::fs::symlink;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle, sleep};
use std::time::{Duration, Instant};

use common::{
    Session, Silence, Stage, Started, executable, read, repository, run_git, script,
    start_with_usual_signals, within, write,
};
use pefleet::chain::Halt;
use pefleet::checks::Locks;
use pefleet::commands;
use pefleet::drivers::herdr::Herdr;
use pefleet::drivers::program::Program;
use pefleet::drivers::{
    Handover, LaunchSpec, Limits, Look, Obstacle, Opening, Place, Presence, Probe, SendAnswer,
    StartError, Status, Terminal, Worker,
};
use pefleet::engine::{Engine, Failure, Fault, local_time, now};
use pefleet::settings::{Given, Settings};
use pefleet_kernel::{Event, Facts};
use serde_json::{Value, json};

use crate::plain::plain;

/// A terminal, with something that happens before a text is sent to the worker pf-a. With an answer of its own it
/// sends nothing, and with a state of its own it does not ask for that of the worker.
struct Trap {
    inner: Box<dyn Terminal>,
    home: PathBuf,
    spring: fn(&Path),
    answer: Option<SendAnswer>,
    state: Option<Presence>,
    /// Does it open only one place?
    has_one_place: bool,
}

impl Terminal for Trap {
    fn look(&self, probe: &Probe) -> Look {
        self.inner.look(probe)
    }
    fn send(&self, worker: &Worker, text: &str) -> SendAnswer {
        if worker.name == "pf-a" {
            (self.spring)(&self.home);
        }
        self.answer.unwrap_or_else(|| self.inner.send(worker, text))
    }
    fn open(&self, opening: &Opening) -> Result<Place, StartError> {
        let calls = self.home.with_file_name("stub/calls.log");
        if self.has_one_place && calls.exists() && read(&calls).contains("workspace create") {
            return Err(StartError::Final("cannot create a workspace: full".into()));
        }
        self.inner.open(opening)
    }
    fn start(&self, worker: &Worker, launch: &LaunchSpec) -> Result<(), StartError> {
        self.inner.start(worker, launch)
    }
    fn wait_for_input(&self, worker: &Worker) -> Result<(), StartError> {
        self.inner.wait_for_input(worker)
    }
    fn state(&self, worker: &Worker) -> Presence {
        let known = self.state.clone();
        known.unwrap_or_else(|| self.inner.state(worker))
    }
    fn read(&self, worker: &Worker) -> Option<String> {
        self.inner.read(worker)
    }
    fn process_group(&self, worker: &Worker) -> Option<u32> {
        self.inner.process_group(worker)
    }
    fn close(&self, workspace: &str) -> bool {
        self.inner.close(workspace)
    }
    fn notify(&self, title: &str, body: &str) -> Result<(), String> {
        self.inner.notify(title, body)
    }
    fn cannot_notify(&self) -> Option<Obstacle> {
        self.inner.cannot_notify()
    }
    fn handover(&self) -> Option<&dyn Handover> {
        self.inner.handover()
    }
}

/// On [`Plain`](crate::plain::Plain), which answers at once. A process could make a busy machine miss a time limit of
/// pefleet, and then the queue may never break, or not when the test expects it.
fn trap(settings: &Settings, backend: &str, spring: fn(&Path)) -> Option<Box<dyn Terminal>> {
    Some(Box::new(Trap {
        inner: plain(settings, backend)?,
        home: settings.home.clone(),
        spring,
        answer: None,
        state: None,
        has_one_place: false,
    }))
}

fn that_answers(
    settings: &Settings,
    backend: &str,
    answer: SendAnswer,
) -> Option<Box<dyn Terminal>> {
    Some(Box::new(Trap {
        inner: settings.real_terminal(backend)?,
        home: settings.home.clone(),
        spring: |_| {},
        answer: Some(answer),
        state: None,
        has_one_place: false,
    }))
}

fn that_panics(settings: &Settings, backend: &str) -> Option<Box<dyn Terminal>> {
    Some(Box::new(Trap {
        inner: settings.real_terminal(backend)?,
        home: settings.home.clone(),
        spring: |_| panic!("the terminal\nbroke"),
        answer: None,
        state: None,
        has_one_place: false,
    }))
}

/// The worker never shows that a request has arrived.
fn that_spoils_the_queue(settings: &Settings, backend: &str) -> Option<Box<dyn Terminal>> {
    Some(Box::new(Trap {
        inner: plain(settings, backend)?,
        home: settings.home.clone(),
        spring: spoil_the_next_write,
        answer: Some(SendAnswer::Accepted),
        state: Some(Presence::Alive {
            status: Status::Idle,
            marker: String::new(),
        }),
        has_one_place: false,
    }))
}

/// The queue is written to a file beside it first. Let this one lead nowhere. The failed attempt removes it.
fn spoil_the_next_write(home: &Path) {
    let name = format!("queue.json.tmp.{}", process::id());
    let _ = symlink(home.join("no/such/place"), home.join(name));
}

/// Let no write of the queue succeed until [`end_outage`], as when the disk is full.
fn begin_outage(home: &Path) {
    std::fs::create_dir_all(obstacle(home).join("full")).unwrap();
}

fn end_outage(home: &Path) {
    std::fs::remove_dir_all(obstacle(home)).unwrap();
}

fn obstacle(home: &Path) -> PathBuf {
    home.join(format!("queue.json.tmp.{}", process::id()))
}

/// A [`Trap`], and after one of its calls for a launch, something happens to the queue.
struct Full {
    trap: Trap,
    after: &'static str,
    happens: fn(&Path),
}

impl Full {
    fn then<T>(&self, call: &str, answer: T) -> T {
        if call == self.after {
            (self.happens)(&self.trap.home);
        }
        answer
    }
}

impl Terminal for Full {
    fn cannot_notify(&self) -> Option<pefleet::drivers::Obstacle> {
        self.trap.cannot_notify()
    }

    fn look(&self, probe: &Probe) -> Look {
        self.trap.look(probe)
    }
    fn send(&self, worker: &Worker, text: &str) -> SendAnswer {
        self.then("send", self.trap.send(worker, text))
    }
    fn open(&self, opening: &Opening) -> Result<Place, StartError> {
        self.then("open", self.trap.open(opening))
    }
    fn start(&self, worker: &Worker, launch: &LaunchSpec) -> Result<(), StartError> {
        self.then("start", self.trap.start(worker, launch))
    }
    fn wait_for_input(&self, worker: &Worker) -> Result<(), StartError> {
        self.trap.wait_for_input(worker)
    }
    fn state(&self, worker: &Worker) -> Presence {
        self.trap.state(worker)
    }
    fn read(&self, worker: &Worker) -> Option<String> {
        self.trap.read(worker)
    }
    fn process_group(&self, worker: &Worker) -> Option<u32> {
        self.trap.process_group(worker)
    }
    fn close(&self, workspace: &str) -> bool {
        self.trap.close(workspace)
    }
    fn notify(&self, title: &str, body: &str) -> Result<(), String> {
        self.trap.notify(title, body)
    }
}

fn full_after(
    settings: &Settings,
    backend: &str,
    after: &'static str,
) -> Option<Box<dyn Terminal>> {
    happens_after(settings, backend, after, begin_outage)
}

fn happens_after(
    settings: &Settings,
    backend: &str,
    after: &'static str,
    happens: fn(&Path),
) -> Option<Box<dyn Terminal>> {
    Some(Box::new(Full {
        trap: Trap {
            inner: plain(settings, backend)?,
            home: settings.home.clone(),
            spring: |_| {},
            answer: None,
            state: None,
            has_one_place: false,
        },
        after,
        happens,
    }))
}

const IN_PLACE: (&str, &str) = ("PEFLEET_WORKTREE", "0");

fn engine(stage: &Stage) -> Engine {
    let settings = [IN_PLACE, ("PEFLEET_WATCH_SECS", "0")];
    Engine::new(stage.settings_for_rounds(&settings))
}

fn command(stage: &Stage, words: &[&str]) {
    let words: Vec<String> = words.iter().map(|word| word.to_string()).collect();
    commands::run(engine(stage).settings, &words).unwrap();
}

fn add(stage: &Stage, id: &str, steps: &Value) {
    if !stage.queue().exists() {
        command(stage, &["init"]);
    }
    let file = stage.dir.join("steps.json");
    write(&file, &steps.to_string());
    let file = file.to_str().unwrap();
    command(stage, &["add", id, "do it", "--steps-file", file]);
}

fn two_steps() -> Value {
    json!([{"name": "one", "prompt": "ONE"}, {"name": "two", "prompt": "TWO"}])
}

fn goal(stage: &Stage, id: &str) -> Value {
    let queue: Value = serde_json::from_str(&read(&stage.queue())).unwrap();
    let goals = queue["goals"].as_array().unwrap();
    goals.iter().find(|goal| goal["id"] == id).unwrap().clone()
}

fn log(stage: &Stage) -> String {
    read(&stage.home().join("pefleet.log"))
}

// --- Requests that do not arrive ---------------------------------------------------

#[test]
fn a_goal_is_parked_with_what_the_terminal_knows() {
    let cases: [(Terminals, &str); 2] = [
        (
            |settings, backend| that_answers(settings, backend, SendAnswer::AtDialog),
            "the agent is waiting for an approval or an answer (prompt not sent)",
        ),
        (
            |settings, backend| that_answers(settings, backend, SendAnswer::Unknown),
            "cannot confirm that the prompt arrived (not sent again, because it may have been typed)",
        ),
    ];
    for (terminals, why) in cases {
        let stage = Stage::new();
        add(&stage, "a", &two_steps());
        let mut engine = engine(&stage);
        engine.settings.terminals = terminals;
        engine.tick();
        let a = goal(&stage, "a");
        assert_eq!(
            (&a["status"], &a["park_reason"]),
            (&json!("park"), &json!(why))
        );
    }
}

/// The worker exits while the round looks at its step, so the next step needs another one.
#[test]
fn the_next_step_without_a_place_for_its_worker_is_no_crash() {
    let stage = Stage::new();
    let leave = stage.home().join("extensions/leave");
    std::fs::create_dir_all(leave.parent().unwrap()).unwrap();
    let agent = stage.stub.join("agents/pf-a");
    let text = format!("#!/usr/bin/env bash\nrm '{}'", agent.display());
    script(&leave, &text);
    let steps = json!([{"name": "one", "prompt": "ONE", "checks": ["leave"]}, {"name": "two", "prompt": "TWO"}]);
    add(&stage, "a", &steps);
    let mut engine = engine(&stage);
    engine.settings.terminals = |settings, backend| {
        Some(Box::new(Trap {
            inner: plain(settings, backend)?,
            home: settings.home.clone(),
            spring: |_| {},
            answer: None,
            state: None,
            has_one_place: true,
        }))
    };
    engine.tick();
    assert_eq!(goal(&stage, "a")["status"], "running", "{}", log(&stage));
    engine.tick();
    let (a, log) = (goal(&stage, "a"), log(&stage));
    let why = "cannot create a workspace: full";
    assert_eq!((&a["status"], &a["step"]), (&json!("park"), &json!(1)));
    assert_eq!(a["park_reason"], why);
    assert!(log.contains(&format!("PARK a: {why}")), "{log}");
    assert!(!log.contains("ERROR") && !log.contains("crash"), "{log}");
    assert_eq!(stage.count("calls.log", "agent prompt"), 1);
}

/// Herdr takes names of up to 32 characters, also its stand-in.
#[test]
fn the_longest_id_makes_a_name_that_herdr_takes() {
    let id = "a-name-that-has-29-characters";
    assert_eq!(id.len(), 29);
    let stage = Stage::new();
    add(&stage, id, &two_steps());
    engine(&stage).tick();
    assert_eq!(goal(&stage, id)["status"], "running", "{}", log(&stage));
}

// --- A terminal that does not answer -----------------------------------------------

/// Herdr with a short limit. What it is asked about the workers in `silent` gets no answer.
fn that_may_be_silent(settings: &Settings, _: &str) -> Option<Box<dyn Terminal>> {
    let limits = Limits {
        question: Duration::from_secs(3),
        ..settings.limits()
    };
    Some(Box::new(Herdr {
        program: Program::new(&settings.values()["PEFLEET_HERDR"]),
        limits,
        read_lines: 400,
        handover_limit: Duration::from_secs(10),
        stop: None,
        inside: true,
        ps: settings.ps(),
        stty: Program::new(&settings.values()["PEFLEET_STTY"]),
        ready_secs: 3,
        second: Duration::from_millis(5),
    }))
}

fn silence(stage: &Stage, worker: &str, calls: &str) {
    write(&stage.stub.join("silent").join(worker), calls);
}

/// A command whose terminal may be silent
fn try_command(stage: &Stage, words: &[&str]) -> Result<(), Failure> {
    let words: Vec<String> = words.iter().map(|word| word.to_string()).collect();
    let mut settings = engine(stage).settings;
    settings.terminals = that_may_be_silent;
    commands::run(settings, &words)
}

#[test]
fn a_worker_without_an_answer_is_not_gone() {
    let stage = Stage::new();
    for id in ["a", "b"] {
        add(&stage, id, &two_steps());
        stage.behave(&format!("pf-{id}"), "working");
    }
    let mut engine = engine(&stage);
    engine.settings.terminals = that_may_be_silent;
    engine.tick();
    silence(&stage, "pf-a", "get");
    stage.behave("pf-b", "done");
    stage.agent("pf-b", "idle 9");
    let token = goal(&stage, "b")["token"].as_str().unwrap().to_string();
    let declared = format!("⏺ PEFLEET_DONE: b {token}\n");
    write(&stage.stub.join("out/pf-b"), &declared);
    let before = goal(&stage, "a");
    engine.tick();
    assert_eq!(goal(&stage, "a"), before, "{}", log(&stage));
    assert_eq!(goal(&stage, "b")["step"], 1, "the others go on");
    assert_eq!(stage.count("calls.log", "agent start"), 2);
    assert_eq!(stage.count("calls.log", "agent prompt pf-a"), 1);
}

/// The worker looks idle, but what it has written cannot be read. That must not look like a missing declaration.
#[test]
fn a_screen_without_an_answer_is_not_an_empty_one() {
    let stage = Stage::new();
    add(&stage, "a", &two_steps());
    let mut engine = engine(&stage);
    engine.settings.terminals = that_may_be_silent;
    engine.tick();
    silence(&stage, "pf-a", "read");
    for state in ["idle 9", "blocked 10"] {
        stage.agent("pf-a", state);
        let before = goal(&stage, "a");
        engine.tick();
        assert_eq!(goal(&stage, "a"), before, "{}", log(&stage));
    }
    assert_eq!(stage.count("calls.log", "agent prompt"), 1);
}

#[test]
fn no_second_agent_starts_without_an_answer() {
    let stage = Stage::new();
    add(&stage, "a", &two_steps());
    stage.behave("pf-a", "human");
    let mut engine = engine(&stage);
    engine.settings.terminals = that_may_be_silent;
    engine.tick();
    engine.tick();
    let parked = goal(&stage, "a");
    assert_eq!(parked["status"], "park", "{}", log(&stage));
    silence(&stage, "pf-a", "get");

    let refused = try_command(&stage, &["continue", "a"]);
    let why = "a: the terminal does not answer, so nobody knows whether its worker is still there. The goal stays parked. Try again when the terminal answers";
    assert_eq!(refused, Err(Failure::Told(why.into())));
    assert_eq!(goal(&stage, "a"), parked);

    try_command(&stage, &["reset", "a"]).unwrap();
    engine.tick();
    let a = goal(&stage, "a");
    assert_eq!(
        (&a["status"], &a["park_reason"]),
        (&json!("park"), &json!("the terminal does not answer"))
    );
    for call in ["workspace create", "agent start", "agent prompt"] {
        assert_eq!(stage.count("calls.log", call), 1, "{call}");
    }

    std::fs::remove_file(stage.stub.join("silent/pf-a")).unwrap();
    stage.behave("pf-a", "working");
    try_command(&stage, &["continue", "a"]).unwrap();
    assert_eq!(goal(&stage, "a")["status"], "running");
    assert_eq!(stage.count("calls.log", "agent start"), 1);
}

#[test]
fn the_list_does_not_call_a_worker_gone_without_an_answer() {
    let stage = Stage::new();
    let ci = stage.home().join("extensions/ci");
    std::fs::create_dir_all(ci.parent().unwrap()).unwrap();
    script(&ci, "#!/bin/bash\nexit 0");
    let steps = json!([{"name": "one", "prompt": "ONE"}, {"name": "look", "type": "gate", "watch": ["ci"]}]);
    add(&stage, "a", &steps);
    let mut engine = engine(&stage);
    engine.settings.terminals = that_may_be_silent;
    engine.tick();
    engine.tick();
    silence(&stage, "pf-a", "get");
    let mut list = stage.command(executable(), "herdr");
    let table = list.arg("list").output().unwrap().stdout;
    let table = String::from_utf8(table).unwrap();
    assert!(
        table.contains("not watched, because its terminal does not answer"),
        "{table}"
    );
}

// --- Tokens -----------------------------------------------------------------------

#[test]
fn tokens_of_a_done_goal_outlast_the_records_of_its_agent() {
    let stage = Stage::new();
    add(&stage, "a", &two_steps());
    let engine = engine(&stage);
    let mut session = Session(Vec::new());
    for (i, model) in ["model-a", "model-b"].into_iter().enumerate() {
        engine.tick();
        let goal = goal(&stage, "a");
        let request = &goal["usage"]["requests"][i];
        assert_eq!(request["token"], goal["token"], "{}", log(&stage));
        let dir = request["dir"].as_str().unwrap();
        let dir = dir.replace(|c: char| !c.is_ascii_alphanumeric(), "-");
        let at = 100 * i as i64;
        let asked = Session::new(at, goal["token"].as_str().unwrap());
        session.0.extend(asked.0);
        session = session.uses(at + 10, &format!("m{i}"), model, [1, 2, 3, 4 + i as u64]);
        let file = stage.dir.join(format!("projects/{dir}/s.jsonl"));
        write(&file, &session.text());
    }
    // This round sees that the goal is done.
    engine.tick();
    std::fs::rename(stage.dir.join("projects"), stage.dir.join("gone")).unwrap();
    let a = goal(&stage, "a");
    assert_eq!(a["status"], "done", "{}", log(&stage));
    let requests = a["usage"]["requests"].as_array().unwrap();
    let used: Vec<_> = requests.iter().map(|r| (&r["step"], &r["used"])).collect();
    let numbers = |output| json!({"input": 1, "cache_write": 2, "cache_read": 3, "output": output});
    let expected = [
        (&json!("one"), &json!({"model-a": numbers(4)})),
        (&json!("two"), &json!({"model-b": numbers(5)})),
    ];
    assert_eq!(used, expected);
    let before = read(&stage.queue());
    engine.tick();
    assert_eq!(read(&stage.queue()), before, "once is enough");
}

// --- A queue that cannot be written ------------------------------------------------

type Terminals = fn(&Settings, &str) -> Option<Box<dyn Terminal>>;

/// An engine that tries again soon, and what tells it to end. The terminal shows the notifications.
fn impatient(stage: &Stage, terminals: Terminals) -> (Arc<Engine>, &'static AtomicBool) {
    let stop: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
    let quick = [
        IN_PLACE,
        ("PEFLEET_TICK_SECS", "0.1"),
        ("PEFLEET_NOTIFY", ""),
    ];
    let mut settings = stage.settings_for_rounds(&quick);
    settings.terminals = terminals;
    settings.stop = Some(stop);
    (Arc::new(Engine::new(settings)), stop)
}

/// How long a test waits for a thread before it fails. None should need more than a few seconds.
const PATIENCE: Duration = Duration::from_secs(30);

/// Begin a round in a thread of its own. An answer waits for the queue as long as it takes, so a test must not wait
/// for the round without a limit, and a scope would. If the test fails, its home goes, and that ends the round too.
fn begin_round(engine: &Arc<Engine>) -> JoinHandle<bool> {
    let engine = Arc::clone(engine);
    thread::spawn(move || engine.tick())
}

#[track_caller]
fn wait_for_end<T>(stage: &Stage, thread: JoinHandle<T>, what: &str) -> T {
    let ended = within(PATIENCE, || thread.is_finished());
    assert!(
        ended,
        "{what} did not end within {PATIENCE:?}\n{}",
        log(stage)
    );
    thread.join().unwrap()
}

#[track_caller]
fn tick(stage: &Stage, engine: &Arc<Engine>) {
    wait_for_end(stage, begin_round(engine), "the round");
}

/// Wait until a person has heard that the queue cannot be used, from what runs in this thread.
#[track_caller]
fn wait_until_told<T>(stage: &Stage, thread: &JoinHandle<T>) {
    within(PATIENCE, || notices(stage) > 0 || thread.is_finished());
    assert!(
        notices(stage) > 0,
        "nobody was told within {PATIENCE:?} that the queue cannot be used, or the round was over before\n{}",
        log(stage)
    );
}

const AFTER_OPEN: Terminals = |settings, backend| full_after(settings, backend, "open");
const AFTER_START: Terminals = |settings, backend| full_after(settings, backend, "start");
const AFTER_SEND: Terminals = |settings, backend| full_after(settings, backend, "send");

/// Run a round in which the launch of `a` cannot be written. `then` happens while it waits, after some more tries.
#[track_caller]
fn tick_in_outage(stage: &Stage, engine: &Arc<Engine>, then: impl FnOnce()) {
    let round = begin_round(engine);
    wait_until_told(stage, &round);
    // It tries again every 100 ms.
    sleep(Duration::from_millis(450));
    let waits = !round.is_finished();
    assert!(waits, "the round did not wait\n{}", log(stage));
    then();
    wait_for_end(stage, round, "the round that waited for the queue");
}

fn notices(stage: &Stage) -> usize {
    stage.calls("notify.log").len()
}

#[test]
fn a_launch_goes_on_when_the_queue_can_be_written_again() {
    for terminals in [AFTER_OPEN, AFTER_START, AFTER_SEND] {
        let stage = Stage::new();
        add(&stage, "a", &two_steps());
        let (engine, _) = impatient(&stage, terminals);
        tick_in_outage(&stage, &engine, || {
            assert_eq!(goal(&stage, "a")["status"], "launching");
            end_outage(&stage.home());
        });
        let log = log(&stage);
        assert_eq!(goal(&stage, "a")["status"], "running", "{log}");
        for call in ["workspace create", "agent start pf-a", "agent prompt pf-a"] {
            assert_eq!(stage.count("calls.log", call), 1, "{call}");
        }
        assert_eq!(notices(&stage), 1);
        assert_eq!(log.matches("ERROR the queue cannot be used: ").count(), 1);
        assert!(log.contains("WARN the queue can be used again after "));
    }
}

#[test]
fn rounds_in_which_nothing_can_be_written_are_told_once() {
    let stage = Stage::new();
    add(&stage, "a", &two_steps());
    let engine = engine(&stage);
    for turn in 1..=2 {
        begin_outage(&stage.home());
        engine.tick();
        engine.tick();
        let log = log(&stage);
        assert_eq!(log.matches("ERROR ").count(), turn, "{log}");
        // The second one comes so soon that only the log has it.
        assert_eq!(notices(&stage), 1);
        end_outage(&stage.home());
        engine.tick();
        assert_eq!(
            goal(&stage, "a")["step"].as_u64().unwrap_or(0) + 1,
            turn as u64
        );
        assert_eq!(goal(&stage, "a")["status"], "running");
    }
}

#[test]
fn a_signal_ends_the_wait_for_the_queue() {
    let stage = Stage::new();
    add(&stage, "a", &two_steps());
    let (engine, stop) = impatient(&stage, AFTER_SEND);
    tick_in_outage(&stage, &engine, || stop.store(true, Ordering::Relaxed));
    // The next daemon finds it like this, and parks it.
    assert_eq!(goal(&stage, "a")["status"], "launching");
    let log = log(&stage);
    assert!(log.contains("ERROR a: the launch crashed: cannot write the queue: "));
}

/// The daemon has nothing to write between the two, so it has to find out that the first one is over.
#[test]
fn a_second_outage_is_not_taken_for_the_first_one() {
    let stage = Stage::new();
    add(&stage, "a", &two_steps());
    let engine = engine(&stage);
    begin_outage(&stage.home());
    engine.tick();
    end_outage(&stage.home());
    command(&stage, &["done", "a"]);
    engine.tick();
    begin_outage(&stage.home());
    add_by_hand(&stage, "b");
    engine.tick();
    let log = log(&stage);
    assert_eq!(
        log.matches("ERROR the queue cannot be used").count(),
        2,
        "{log}"
    );
    end_outage(&stage.home());
}

/// Commands of this process could not write either.
fn add_by_hand(stage: &Stage, id: &str) {
    let mut queue: Value = serde_json::from_str(&read(&stage.queue())).unwrap();
    let goal = json!({"id": id, "prompt": "x", "status": "pending"});
    queue["goals"].as_array_mut().unwrap().push(goal);
    write(&stage.queue(), &queue.to_string());
}

#[test]
fn a_launch_goes_on_when_the_queue_can_be_read_again() {
    let stage = Stage::new();
    add(&stage, "a", &two_steps());
    let terminals: Terminals = |settings, backend| {
        trap(settings, backend, |home| {
            std::fs::rename(home.join("queue.json"), home.join("away")).unwrap();
        })
    };
    let (engine, _) = impatient(&stage, terminals);
    let home = stage.home();
    tick_in_outage(&stage, &engine, || {
        std::fs::rename(home.join("away"), home.join("queue.json")).unwrap();
    });
    assert_eq!(goal(&stage, "a")["status"], "running", "{}", log(&stage));
    assert_eq!(stage.count("calls.log", "agent prompt pf-a"), 1);
    assert_eq!(notices(&stage), 1);
}

/// A comma that is missing, and the queue of a newer pefleet
#[test]
fn rounds_in_which_nothing_can_be_read_are_told_once() {
    let again = "The goals wait until that works again";
    let update =
        "The goals wait until you have updated pefleet, stopped the daemon and started it again";
    for (from, to, why, until) in [
        (",", "", "expected `,`", again),
        (
            "\"version\": 1",
            "\"version\": 2",
            "version 2 is of a newer pefleet, and this one knows only 1",
            update,
        ),
    ] {
        let stage = Stage::new();
        add(&stage, "a", &two_steps());
        let engine = engine(&stage);
        engine.tick();
        let sound = read(&stage.queue());
        // pefleet would write it without the lines at the end.
        let sound = sound + "\n\n";
        let broken = sound.replacen(from, to, 1);
        assert_ne!(broken, sound);
        write(&stage.queue(), &broken);
        let before = log(&stage);
        for _ in 0..3 {
            engine.tick();
        }
        let news = log(&stage).replacen(&before, "", 1);
        assert_eq!(news.lines().count(), 1, "{news}");
        let begin = "ERROR the queue cannot be used: cannot read queue.json: ";
        for part in [begin, why, until] {
            assert!(news.contains(part), "{news}");
        }
        assert_eq!(notices(&stage), 1);
        assert_eq!(read(&stage.queue()), broken, "nobody writes to it");

        write(&stage.queue(), &sound);
        engine.look_at_outage();
        assert_eq!(read(&stage.queue()), sound, "nor right after the repair");
        engine.tick();
        assert_eq!(goal(&stage, "a")["step"], 1, "{}", log(&stage));
        assert!(log(&stage).contains("WARN the queue can be used again after "));
        assert_eq!(notices(&stage), 1);
    }
}

/// A person hears of the second one after five minutes at the earliest, but the log has it at once.
#[test]
fn an_outage_that_turns_into_another_is_in_the_log() {
    let stage = Stage::new();
    add(&stage, "a", &two_steps());
    let engine = engine(&stage);
    begin_outage(&stage.home());
    engine.tick();
    let sound = read(&stage.queue());
    let newer = sound.replacen("\"version\": 1", "\"version\": 2", 1);
    for broken in [sound.replacen(',', "", 1), newer] {
        write(&stage.queue(), &broken);
        engine.tick();
        engine.tick();
    }
    end_outage(&stage.home());
    let log = log(&stage);
    let errors: Vec<&str> = log.lines().filter(|line| line.contains("ERROR")).collect();
    assert_eq!(errors.len(), 3, "{log}");
    for (line, why) in
        errors
            .iter()
            .zip(["cannot write", "expected `,`", "version 2 is of a newer"])
    {
        assert!(line.contains(why), "{log}");
    }
}

/// The queue breaks after the command has looked at it, and before the first round.
#[test]
fn a_daemon_that_begins_without_a_queue_recovers_the_launches_later() {
    let stage = Stage::new();
    add(&stage, "a", &two_steps());
    edit(&stage, "a", json!({"status": "launching"}));
    let sound = read(&stage.queue());
    write(&stage.queue(), "{");
    let (engine, stop) = impatient(&stage, plain);
    let mut engine = Arc::into_inner(engine).unwrap();
    let daemon = thread::spawn(move || engine.run());
    wait_until_told(&stage, &daemon);
    write(&stage.queue(), &sound);
    within(PATIENCE, || goal(&stage, "a")["status"] != "launching");
    stop.store(true, Ordering::Relaxed);
    let _ = wait_for_end(&stage, daemon, "the daemon");
    assert_eq!(goal(&stage, "a")["status"], "park", "{}", log(&stage));
    let sent = stage.count("calls.log", "agent prompt");
    assert_eq!(
        sent, 0,
        "the prompt may have arrived before the interruption"
    );
}

// --- A damaged queue ---------------------------------------------------------------

/// Change the queue as a person does who edits it. The file can be read afterwards.
fn edit_queue(home: &Path, change: impl Fn(&mut Vec<Value>)) {
    let file = home.join("queue.json");
    let mut queue: Value = serde_json::from_str(&read(&file)).unwrap();
    change(queue["goals"].as_array_mut().unwrap());
    write(&file, &queue.to_string());
}

/// Another goal with the ID of the first one, in front of it
fn add_a_twin(goals: &mut Vec<Value>) {
    let twin = json!({"id": goals[0]["id"], "prompt": "x", "status": "pending"});
    goals.insert(0, twin);
}

#[test]
fn rounds_with_a_damaged_queue_are_told_once() {
    type Damage = fn(&mut Vec<Value>);
    let damages: [(Damage, &str); 2] = [
        (
            |goals| goals[1]["timeout_min"] = json!("1h"),
            "cannot read queue.json: b: timeout_min: not a number",
        ),
        (add_a_twin, "duplicate ID: a"),
    ];
    for (damage, why) in damages {
        let stage = Stage::new();
        add(&stage, "a", &two_steps());
        let engine = engine(&stage);
        engine.tick();
        add_by_hand(&stage, "b");
        let sound = read(&stage.queue());
        edit_queue(&stage.home(), damage);
        let damaged = read(&stage.queue());
        let before = log(&stage);
        for _ in 0..3 {
            engine.tick();
        }
        let news = log(&stage).replacen(&before, "", 1);
        assert_eq!(news.lines().count(), 1, "{news}");
        let expected = format!(
            "ERROR the queue cannot be used: {why}. The goals wait until that is repaired in queue.json"
        );
        assert!(news.contains(&expected), "{news}");
        assert_eq!(notices(&stage), 1);
        assert_eq!(read(&stage.queue()), damaged, "nobody writes to it");

        write(&stage.queue(), &sound);
        engine.tick();
        assert_eq!(goal(&stage, "a")["step"], 1, "{}", log(&stage));
        assert!(log(&stage).contains("WARN the queue can be used again after "));
        assert_eq!(notices(&stage), 1);
    }
}

/// Only one damage is named at a time, so the next one is news.
#[test]
fn the_next_damage_is_in_the_log_after_the_first_one_is_repaired() {
    let stage = Stage::new();
    for id in ["a", "b"] {
        add(&stage, id, &two_steps());
    }
    let (home, engine) = (stage.home(), engine(&stage));
    edit_queue(&home, |goals| {
        for goal in goals {
            goal["timeout_min"] = json!("1h");
        }
    });
    engine.tick();
    edit_queue(&home, |goals| goals[0]["timeout_min"] = json!(60));
    engine.tick();
    engine.tick();
    let log = log(&stage);
    assert_eq!(log.lines().count(), 2, "{log}");
    for id in ["a", "b"] {
        assert!(log.contains(&format!("queue.json: {id}: timeout_min: ")));
    }
}

/// The launch goes on, whether the damage comes before or after the prompt, and whatever it hides.
#[test]
fn a_launch_goes_on_when_its_damaged_goal_is_repaired() {
    let a_value: Terminals = |settings, backend| {
        happens_after(settings, backend, "open", |home| {
            edit_queue(home, |goals| goals[0]["timeout_min"] = json!("1h"));
        })
    };
    let after_the_prompt: Terminals = |settings, backend| {
        happens_after(settings, backend, "send", |home| {
            edit_queue(home, |goals| goals[0]["timeout_min"] = json!("1h"));
        })
    };
    // These hide where the goal is, while the prompt is being sent.
    let its_step: Terminals = |settings, backend| {
        trap(settings, backend, |home| {
            edit_queue(home, |goals| goals[0]["step"] = json!("one"));
        })
    };
    let a_twin: Terminals =
        |settings, backend| trap(settings, backend, |home| edit_queue(home, add_a_twin));
    for terminals in [a_value, after_the_prompt, its_step, a_twin] {
        let stage = Stage::new();
        add(&stage, "a", &two_steps());
        let (engine, _) = impatient(&stage, terminals);
        tick_in_outage(&stage, &engine, || {
            edit_queue(&stage.home(), |goals| {
                goals.retain(|goal| goal["status"] == "launching");
                assert_eq!(goals.len(), 1);
                let goal = goals[0].as_object_mut().unwrap();
                goal.remove("timeout_min");
                if goal.get("step").is_some_and(Value::is_string) {
                    goal.remove("step");
                }
            });
        });
        let log = log(&stage);
        assert_eq!(goal(&stage, "a")["status"], "running", "{log}");
        for call in ["workspace create", "agent start pf-a", "agent prompt pf-a"] {
            assert_eq!(stage.count("calls.log", call), 1, "{call}");
        }
        assert_eq!(notices(&stage), 1);
        assert_eq!(log.matches("ERROR ").count(), 1, "{log}");
        assert!(log.contains("WARN the queue can be used again after "));
    }
}

/// The crash comes while nobody can tell where the goal is. Nobody else would ever look at it again.
#[test]
fn a_launch_that_crashes_is_parked_when_its_damaged_goal_is_repaired() {
    let its_step: Terminals = |settings, backend| {
        trap(settings, backend, |home| {
            edit_queue(home, |goals| goals[0]["step"] = json!("one"));
            panic!("the terminal broke");
        })
    };
    let a_twin: Terminals = |settings, backend| {
        trap(settings, backend, |home| {
            edit_queue(home, add_a_twin);
            panic!("the terminal broke");
        })
    };
    for terminals in [its_step, a_twin] {
        let stage = Stage::new();
        add(&stage, "a", &two_steps());
        let (engine, _) = impatient(&stage, terminals);
        tick_in_outage(&stage, &engine, || {
            edit_queue(&stage.home(), |goals| {
                goals.retain(|goal| goal["status"] == "launching");
                goals[0]["step"] = json!(0);
            });
        });
        let a = goal(&stage, "a");
        assert_eq!(a["park_reason"], "the launch crashed", "{}", log(&stage));
    }
}

/// Whoever reads the queue next finds the first of these texts, the next read finds the second one, and so on. `then`
/// happens while the last text is being read, so it comes after that look and before anything that follows from it. It
/// needs no clock: each text is in a pipe, and a reader waits there until the writer has put the next one in place.
fn next_looks_find(home: &Path, texts: Vec<String>, then: impl FnOnce() + Send + 'static) {
    let file = home.join("queue.json");
    let pipes: Vec<PathBuf> = (0..texts.len())
        .map(|n| home.with_file_name(format!("look-{n}")))
        .collect();
    let made = process::Command::new("mkfifo").args(&pipes).status();
    assert!(made.unwrap().success());
    let mut pipes = pipes.into_iter();
    std::fs::rename(pipes.next().unwrap(), &file).unwrap();
    std::thread::spawn(move || {
        let mut then = Some(then);
        for text in texts {
            // This returns when somebody has opened it to read.
            let mut pipe = std::fs::OpenOptions::new().write(true).open(&file).unwrap();
            match pipes.next() {
                Some(next) => std::fs::rename(next, &file).unwrap(),
                None => then.take().unwrap()(),
            }
            pipe.write_all(text.as_bytes()).unwrap();
        }
    });
}

#[derive(Clone, Copy)]
enum Flaw {
    /// The rules cannot work with it.
    Twin,
    /// Only a part of the file is there, as while an editor saves it.
    Half,
}

/// Let the next looks at the queue find these flaws. After that, it is as it was.
fn repaired_after(home: &Path, flaws: &[Flaw]) {
    let file = home.join("queue.json");
    let sound = read(&file);
    edit_queue(home, add_a_twin);
    let twin = read(&file);
    let half = sound[..sound.len() / 2].to_string();
    let texts = flaws.iter().map(|flaw| match flaw {
        Flaw::Twin => twin.clone(),
        Flaw::Half => half.clone(),
    });
    let repaired = home.with_file_name("repaired");
    write(&repaired, &sound);
    next_looks_find(home, texts.collect(), move || {
        std::fs::rename(repaired, file).unwrap();
    });
}

/// Wherever the repair comes between two looks
#[test]
fn nobody_hears_of_a_damage_that_is_gone_a_moment_later() {
    use Flaw::{Half, Twin};
    let cases: [&[Flaw]; 4] = [&[Twin], &[Twin, Twin], &[Twin, Half], &[Half, Half]];
    for (n, flaws) in cases.into_iter().enumerate() {
        let stage = Stage::new();
        add(&stage, "a", &two_steps());
        let (engine, _) = impatient(&stage, plain);
        repaired_after(&stage.home(), flaws);
        tick(&stage, &engine);
        tick(&stage, &engine);
        assert_eq!(goal(&stage, "a")["status"], "running", "case {n}");
        assert!(!log(&stage).contains("ERROR"), "case {n}: {}", log(&stage));
        assert_eq!(notices(&stage), 0, "case {n}");
    }
}

/// The same when an answer comes across the damage
#[test]
fn an_answer_tells_nobody_of_a_damage_that_is_gone_a_moment_later() {
    let stage = Stage::new();
    add(&stage, "a", &two_steps());
    let (engine, _) = impatient(&stage, |settings, backend| {
        happens_after(settings, backend, "send", |home| {
            repaired_after(home, &[Flaw::Twin]);
        })
    });
    tick(&stage, &engine);
    assert_eq!(goal(&stage, "a")["status"], "running", "{}", log(&stage));
    assert!(!log(&stage).contains("ERROR"), "{}", log(&stage));
    assert_eq!(notices(&stage), 0);
}

/// Whether the queue can be written is not seen by looking at it, so the end of the damage says nothing about that.
#[test]
fn a_failed_write_is_told_also_if_a_damage_goes_meanwhile() {
    let stage = Stage::new();
    add(&stage, "a", &two_steps());
    let engine = engine(&stage);
    repaired_after(&stage.home(), &[Flaw::Twin]);
    assert!(engine.tell_outage(&Fault::write("cannot write the queue: full".into())));
    assert!(log(&stage).contains("ERROR the queue cannot be used: cannot write the queue: full"));
    assert_eq!(notices(&stage), 1);
}

/// The disk is full by the time of the repair. What waits to be written then waits for something else.
#[test]
fn a_damage_that_turns_into_a_failing_write_is_in_the_log() {
    let stage = Stage::new();
    add(&stage, "a", &two_steps());
    let (engine, _) = impatient(&stage, |settings, backend| {
        happens_after(settings, backend, "open", |home| {
            let sound = read(&home.join("queue.json"));
            write(&home.with_file_name("sound.json"), &sound);
            edit_queue(home, add_a_twin);
        })
    });
    let round = begin_round(&engine);
    wait_until_told(&stage, &round);
    begin_outage(&stage.home());
    std::fs::rename(stage.dir.join("sound.json"), stage.queue()).unwrap();
    let is_said = within(PATIENCE, || log(&stage).contains("cannot write the queue"));
    assert!(is_said, "{}", log(&stage));
    end_outage(&stage.home());
    wait_for_end(&stage, round, "the round that waited for the queue");
    assert_eq!(goal(&stage, "a")["status"], "running", "{}", log(&stage));
}

/// What a launch has made gets into the queue next to a damaged goal. That does not mean that all is well again.
#[test]
fn a_launch_ends_next_to_a_damaged_goal() {
    let stage = Stage::new();
    for id in ["a", "b"] {
        add(&stage, id, &two_steps());
    }
    let terminals: Terminals = |settings, backend| {
        trap(settings, backend, |home| {
            edit_queue(home, |goals| goals[1]["timeout_min"] = json!("1h"));
        })
    };
    let (engine, _) = impatient(&stage, terminals);
    tick(&stage, &engine);
    tick(&stage, &engine);
    let log = log(&stage);
    assert_eq!(goal(&stage, "a")["status"], "running", "{log}");
    assert_eq!(goal(&stage, "b")["status"], "pending");
    assert_eq!(log.matches("ERROR ").count(), 1, "{log}");
    assert!(!log.contains("can be used again"), "{log}");
}

#[test]
fn nobody_hears_of_a_queue_that_is_being_saved() {
    let stage = Stage::new();
    add(&stage, "a", &two_steps());
    let terminals: Terminals = |settings, backend| {
        trap(settings, backend, |home| {
            // Only once: by the next call, the launch has been written.
            if !home.join("saved").exists() {
                write(&home.join("saved"), "");
                repaired_after(home, &[Flaw::Half]);
            }
        })
    };
    // First an answer comes at that moment, and then a round begins.
    let (engine, _) = impatient(&stage, terminals);
    tick(&stage, &engine);
    assert!(stage.home().join("saved").exists());
    assert_eq!(goal(&stage, "a")["status"], "running", "{}", log(&stage));
    repaired_after(&stage.home(), &[Flaw::Half]);
    tick(&stage, &engine);
    assert_eq!(goal(&stage, "a")["step"], 1, "{}", log(&stage));
    assert!(!log(&stage).contains("ERROR"), "{}", log(&stage));
    assert_eq!(notices(&stage), 0);
}

/// Put another home with the same queue in place of this one.
fn replace_home(home: &Path, queue: &str) {
    let (new, moved) = (home.with_file_name("new"), home.with_file_name("moved"));
    write(&new.join("queue.json"), queue);
    std::fs::rename(home, moved).unwrap();
    std::fs::rename(new, home).unwrap();
}

#[test]
fn nothing_gets_into_another_home() {
    let stage = Stage::new();
    for id in ["a", "b"] {
        add(&stage, id, &two_steps());
    }
    let (engine, _) = impatient(&stage, AFTER_SEND);
    tick_in_outage(&stage, &engine, || {
        replace_home(&stage.home(), &read(&stage.queue()));
    });
    assert_eq!(goal(&stage, "a")["status"], "launching");
    assert_eq!(goal(&stage, "b")["status"], "pending", "the round is over");
}

/// The round has read the queue and not locked it yet. No look at the home from before can help here.
#[test]
fn nothing_gets_into_a_home_that_comes_before_the_lock() {
    let stage = Stage::new();
    for id in ["a", "b"] {
        add(&stage, id, &two_steps());
    }
    let (engine, _) = impatient(&stage, |settings, backend| {
        happens_after(settings, backend, "send", |home| {
            let queue = read(&home.join("queue.json"));
            write(&home.with_file_name("then.json"), &queue);
            let (text, home_then) = (queue.clone(), home.to_path_buf());
            next_looks_find(home, vec![text], move || replace_home(&home_then, &queue));
        })
    });
    tick(&stage, &engine);
    assert!(stage.dir.join("moved").exists());
    assert_eq!(read(&stage.queue()), read(&stage.dir.join("then.json")));
    assert!(!stage.home().join("queue.json.lock").exists());
    assert_eq!(notices(&stage), 0);
}

/// The home is still the same when the lock is there. The new one can be a copy, with the lock in it.
#[test]
fn nothing_gets_into_a_home_that_comes_after_the_lock() {
    for with_lock in [false, true] {
        let stage = Stage::new();
        add(&stage, "a", &two_steps());
        let engine = engine(&stage);
        let queue = read(&stage.queue());
        let settled = engine.settle(&Event::Start {}, &mut |_| {
            let owner = read(&stage.home().join("queue.json.lock/pid"));
            replace_home(&stage.home(), &queue);
            if with_lock {
                write(&stage.home().join("queue.json.lock/pid"), &owner);
            }
            Ok(())
        });
        assert!(settled.is_err());
        assert_eq!(read(&stage.queue()), queue);
    }
}

#[test]
fn another_home_gets_no_lock() {
    let stage = Stage::new();
    add(&stage, "a", &two_steps());
    let engine = engine(&stage);
    replace_home(&stage.home(), &read(&stage.queue()));
    let why = engine.lock().err().unwrap();
    assert!(why.contains("moved or replaced meanwhile"), "{why}");
    assert!(!stage.home().join("queue.json.lock").exists());
}

/// The home is replaced after the daemon has taken its place, and before its first round.
#[test]
fn a_daemon_holds_on_to_the_home_that_it_has_taken() {
    let stage = Stage::new();
    add(&stage, "a", &two_steps());
    let mut engine = engine(&stage);
    let post = pefleet::daemon::take(&stage.home()).unwrap();
    replace_home(&stage.home(), &read(&stage.queue()));
    engine.hold_on_to(stage.home().join("daemon.lock"), post.number());
    assert!(engine.lock().is_err());
}

#[test]
fn a_home_that_goes_ends_the_wait_for_the_queue() {
    let stage = Stage::new();
    add(&stage, "a", &two_steps());
    let (engine, _) = impatient(&stage, AFTER_SEND);
    let moved = stage.dir.join("moved");
    tick_in_outage(&stage, &engine, || {
        std::fs::rename(stage.home(), &moved).unwrap();
    });
    assert!(!stage.home().exists());
    assert_eq!(notices(&stage), 1);
    engine.tick();
    assert_eq!(notices(&stage), 1);
}

// --- Crashes ----------------------------------------------------------------------

#[test]
fn a_panic_ends_only_the_work_on_one_goal() {
    let stage = Stage::new();
    for id in ["a", "b"] {
        add(&stage, id, &two_steps());
    }
    let mut engine = engine(&stage);
    engine.tick();
    engine.settings.terminals = that_panics;
    engine.tick();
    let a = goal(&stage, "a");
    assert_eq!(
        (&a["status"], &a["park_reason"]),
        (&json!("park"), &json!("the launch crashed"))
    );
    let log = log(&stage);
    let line = "ERROR a: collecting the result crashed: the terminal broke\n";
    assert!(log.contains(line), "{log}");
    let b = goal(&stage, "b");
    assert_eq!(
        (&b["status"], &b["step"]),
        (&json!("running"), &json!(1)),
        "{log}"
    );
}

#[test]
fn a_park_that_cannot_be_written_waits_until_it_can() {
    let stage = Stage::new();
    add(&stage, "a", &two_steps());
    tick(&stage, &impatient(&stage, plain).0);
    tick(&stage, &impatient(&stage, that_spoils_the_queue).0);
    let a = goal(&stage, "a");
    let why = a["park_reason"].as_str().unwrap();
    assert!(why.starts_with("cannot confirm that the prompt"), "{why}");
    let log = log(&stage);
    let waited = log.contains("ERROR the queue cannot be used: ") && !log.contains("crashed");
    assert!(waited, "{log}");
}

#[test]
fn a_crash_while_an_errand_is_sent() {
    let stage = Stage::new();
    let ci = stage.home().join("extensions/ci");
    std::fs::create_dir_all(ci.parent().unwrap()).unwrap();
    script(&ci, "#!/bin/bash\nexit 0");
    add(
        &stage,
        "a",
        &json!([{"name": "one", "prompt": "ONE"}, {"name": "look", "type": "gate", "watch": ["ci"]}]),
    );
    let mut engine = engine(&stage);
    engine.tick();
    engine.tick();
    assert_eq!(goal(&stage, "a")["status"], "gate", "{}", log(&stage));
    script(
        &ci,
        "#!/bin/bash\nprintf 'ci:1\\nThe build fails\\n'; exit 10",
    );
    engine.settings.terminals = that_panics;
    engine.tick();
    let a = goal(&stage, "a");
    assert_eq!((&a["errand"], &a["status"]), (&Value::Null, &json!("gate")));
    assert_eq!(a["errands"][0]["result"], "failed");
    assert!(log(&stage).contains("ERROR a: watching the goal crashed: the terminal broke\n"));
    let notes = read(&stage.stub.join("notify.log"));
    assert_eq!(notes.matches("errand of a failed").count(), 1, "{notes}");
    command(&stage, &["approve", "a"]);
    assert_eq!(goal(&stage, "a")["status"], "done");
}

#[test]
fn a_crash_while_the_errand_for_a_card_is_sent() {
    let stage = Stage::new();
    for id in ["a", "b"] {
        add(
            &stage,
            id,
            &json!([{"name": "one", "prompt": "ONE"}, {"name": "look", "type": "gate"}]),
        );
    }
    let mut engine = engine(&stage);
    // Where the cards are
    engine.settings.given = Some(Given {
        environment: [("HOME".into(), stage.dir.to_path_buf().into())].into(),
        executable: "pefleet".into(),
        arguments: Vec::new(),
        dir: stage.dir.to_path_buf(),
    });
    engine.tick();
    engine.tick();
    assert_eq!(goal(&stage, "b")["status"], "gate", "{}", log(&stage));
    for goal in ["a", "b"] {
        let seen = engine.store.read().unwrap().goal(goal).unwrap().stamp();
        let (goal, seen) = (goal.into(), Some(seen));
        let again = false;
        let ask = Event::AskCard { goal, seen, again };
        engine.settle(&ask, &mut |_| Ok(())).unwrap();
    }
    engine.settings.terminals = that_panics;
    engine.tick();
    let a = goal(&stage, "a");
    assert_eq!((&a["errand"], &a["status"]), (&Value::Null, &json!("gate")));
    assert_eq!(a["errands"][0]["result"], "failed", "{a}");
    let log = log(&stage);
    let line = "ERROR a: asking for its card crashed: the terminal broke\n";
    assert!(log.contains(line), "{log}");
    // The trap springs once, and the other goal still gets its turn.
    assert_eq!(goal(&stage, "b")["errand"]["kind"], "card", "{log}");
    // It is not tried again by itself.
    engine.tick();
    assert_eq!(goal(&stage, "a")["errand"], Value::Null);
    command(&stage, &["approve", "a"]);
    assert_eq!(goal(&stage, "a")["status"], "done");
}

#[test]
fn a_verdict_is_not_lost_if_the_queue_cannot_be_written() {
    let stage = Stage::new();
    add(
        &stage,
        "a",
        &json!([{"name": "one", "prompt": "ONE"}, {"name": "look", "type": "gate"}]),
    );
    let engine = engine(&stage);
    engine.tick();
    engine.tick();
    let since = &goal(&stage, "a")["gate_since"];
    let verdict = json!({"goal": "a", "gate": "look", "since": since, "verdict": "approve"});
    let file = stage.home().join("verdicts/v.json");
    write(&file, &verdict.to_string());
    spoil_the_next_write(&stage.home());
    engine.tick();
    assert!(file.is_file());
    assert!(log(&stage).contains("ERROR the queue cannot be used: "));
    engine.tick();
    assert_eq!(goal(&stage, "a")["status"], "done");
    assert!(!file.exists());
}

#[test]
fn a_verdict_waits_until_another_goal_is_repaired() {
    let stage = Stage::new();
    add(
        &stage,
        "a",
        &json!([{"name": "one", "prompt": "ONE"}, {"name": "look", "type": "gate"}]),
    );
    let engine = engine(&stage);
    engine.tick();
    engine.tick();
    let since = &goal(&stage, "a")["gate_since"];
    let verdict = json!({"goal": "a", "gate": "look", "since": since, "verdict": "approve"});
    let file = stage.home().join("verdicts/v.json");
    write(&file, &verdict.to_string());
    let sound = read(&stage.queue());
    let mut queue: Value = serde_json::from_str(&sound).unwrap();
    let damaged = json!({"id": "b", "prompt": "x", "status": "done", "resources": "r"});
    queue["goals"].as_array_mut().unwrap().push(damaged);
    write(&stage.queue(), &queue.to_string());
    engine.tick();
    assert!(file.is_file(), "{}", log(&stage));
    write(&stage.queue(), &sound);
    engine.tick();
    assert_eq!(goal(&stage, "a")["status"], "done");
}

/// A goal at the first of two gates, and an approval for that
fn at_a_gate(stage: &Stage) -> (Engine, Value) {
    let gate = |name: &str| json!({"name": name, "type": "gate"});
    let steps = json!([{"name": "one", "prompt": "ONE"}, gate("look"), gate("again")]);
    add(stage, "a", &steps);
    let engine = engine(stage);
    engine.tick();
    engine.tick();
    let since = goal(stage, "a")["gate_since"].clone();
    let verdict = json!({"goal": "a", "gate": "look", "since": since, "verdict": "approve"});
    (engine, verdict)
}

/// The number of a process that has ended
fn ended() -> u32 {
    let mut child = process::Command::new("true").spawn().unwrap();
    child.wait().unwrap();
    child.id()
}

/// A verdict that this process has
fn taken(stage: &Stage, pid: u32, verdict: &Value) -> PathBuf {
    let file = format!("verdicts/.taking.{pid}.v.json");
    let file = stage.home().join(file);
    write(&file, &verdict.to_string());
    file
}

fn files_in(stage: &Stage, place: &str) -> Vec<String> {
    let files = std::fs::read_dir(stage.home().join("verdicts").join(place));
    let files = files.into_iter().flatten().flatten();
    let files = files.filter(|file| file.path().is_file());
    files
        .map(|file| file.file_name().into_string().unwrap())
        .collect()
}

#[test]
fn a_verdict_is_taken_up_again_if_its_process_is_gone() {
    // This process applies nothing at the moment, so one with its number was another one, or has failed.
    for pid in [ended(), process::id()] {
        let stage = Stage::new();
        let (engine, verdict) = at_a_gate(&stage);
        taken(&stage, pid, &verdict);
        engine.tick();
        assert_eq!(goal(&stage, "a")["step"], 2, "{}", log(&stage));
        assert_eq!(files_in(&stage, "").len(), 0);
        assert_eq!(files_in(&stage, "applied").len(), 1);
        assert_eq!(files_in(&stage, "ignored").len(), 0);
    }
}

#[test]
fn a_verdict_that_another_process_has_is_left_alone() {
    let stage = Stage::new();
    let (engine, verdict) = at_a_gate(&stage);
    let mut other = process::Command::new("sleep").arg("60").spawn().unwrap();
    let file = taken(&stage, other.id(), &verdict);
    engine.tick();
    let left = file.is_file();
    other.kill().unwrap();
    other.wait().unwrap();
    assert!(left);
    assert_eq!(goal(&stage, "a")["step"], 1);
}

#[test]
fn a_verdict_that_was_applied_before_its_process_ended_does_nothing_again() {
    for verdict_is in ["approve", "reject"] {
        let stage = Stage::new();
        let (engine, mut verdict) = at_a_gate(&stage);
        verdict["verdict"] = json!(verdict_is);
        verdict["feedback"] = json!("Once more");
        write(&stage.home().join("verdicts/v.json"), &verdict.to_string());
        engine.tick();
        taken(&stage, ended(), &verdict);
        engine.tick();
        let log = log(&stage);
        assert_eq!(log.matches("VERDICT a: ").count(), 1, "{log}");
        assert!(log.contains("VERDICT ignored: v.json (a is "), "{log}");
        assert_eq!(files_in(&stage, "applied").len(), 1);
        // With the reason
        assert_eq!(files_in(&stage, "ignored").len(), 2);
    }
}

#[test]
fn an_ignored_verdict_is_never_there_without_its_reason() {
    let stage = Stage::new();
    repository(&stage.dir.join("repo"));
    let (engine, mut verdict) = at_a_gate(&stage);
    verdict["gate"] = json!("again");
    let file = stage.home().join("verdicts/v.json");
    write(&file, &verdict.to_string());
    let ignored = stage.home().join("verdicts/ignored");
    std::fs::create_dir_all(&ignored).unwrap();
    // Nobody reads from these pipes, so the round stops where it writes the reason, whichever second that is.
    let pipes: Vec<PathBuf> = (0..60)
        .map(|second| local_time(now() + second).replace(['-', ':'], ""))
        .map(|time| ignored.join(format!("{}-v.json.reason", time.replace(' ', "-"))))
        .collect();
    let made = process::Command::new("mkfifo").args(&pipes).status();
    assert!(made.unwrap().success());
    let answers = || {
        let names = std::fs::read_dir(&ignored).unwrap().flatten();
        let names = names.map(|file| file.file_name().into_string().unwrap());
        names
            .filter(|name| name.ends_with(".json"))
            .collect::<Vec<_>>()
    };
    let mut round = round(&stage);
    let is_claimed = within(Duration::from_secs(20), || !file.exists());
    assert!(is_claimed, "{}", log(&stage));
    // It has no more to do than to get to the pipe.
    sleep(Duration::from_secs(1));
    assert!(round.try_wait().unwrap().is_none());
    assert_eq!(answers(), [""; 0]);
    round.kill().unwrap();
    round.wait().unwrap();
    for pipe in pipes {
        std::fs::remove_file(pipe).unwrap();
    }
    engine.tick();
    let [answer] = &answers()[..] else {
        panic!("{}", log(&stage));
    };
    let reason = read(&ignored.join(format!("{answer}.reason")));
    assert!(reason.contains("another gate"), "{reason}");
}

#[test]
fn a_newer_verdict_counts_and_not_one_that_was_left_behind() {
    let stage = Stage::new();
    let (engine, mut verdict) = at_a_gate(&stage);
    taken(&stage, ended(), &verdict);
    verdict["verdict"] = json!("reject");
    verdict["feedback"] = json!("No");
    write(&stage.home().join("verdicts/v.json"), &verdict.to_string());
    engine.tick();
    let log = log(&stage);
    assert!(
        log.contains("VERDICT ignored: v.json (there is a newer verdict with this name)"),
        "{log}"
    );
    assert!(log.contains("VERDICT a: rejected at gate look"), "{log}");
    assert!(!log.contains("approved"), "{log}");
}

#[test]
fn of_two_rounds_only_one_takes_up_a_verdict() {
    let stage = Stage::new();
    repository(&stage.dir.join("repo"));
    let (_, verdict) = at_a_gate(&stage);
    taken(&stage, ended(), &verdict);
    for mut round in [round(&stage), round(&stage)] {
        assert!(round.wait().unwrap().success());
    }
    let log = log(&stage);
    assert_eq!(log.matches("approved gate look").count(), 1, "{log}");
    assert!(!log.contains("VERDICT ignored"), "{log}");
    assert_eq!(files_in(&stage, "applied").len(), 1);
}

/// Change a goal in the queue as an editor would.
fn edit(stage: &Stage, id: &str, values: Value) {
    let mut queue: Value = serde_json::from_str(&read(&stage.queue())).unwrap();
    let goals = queue["goals"].as_array_mut().unwrap();
    let goal = goals.iter_mut().find(|goal| goal["id"] == id).unwrap();
    for (key, value) in values.as_object().unwrap() {
        goal[key] = value.clone();
    }
    write(&stage.queue(), &queue.to_string());
}

#[test]
fn git_that_does_not_answer_holds_up_neither_the_round_nor_its_verdict_for_good() {
    if Silence::run_elsewhere() {
        return;
    }
    let stage = Stage::new();
    let (mut engine, verdict) = at_a_gate(&stage);
    let repo = stage.dir.join("repo");
    repository(&repo);
    edit(&stage, "a", json!({"repo": repo, "branch": "main"}));
    add(&stage, "b", &two_steps());
    let file = stage.home().join("verdicts/v.json");
    write(&file, &verdict.to_string());
    engine.settings.git_limit = Duration::from_millis(300);
    let silence = Silence::new(&repo);
    engine.tick();
    assert_eq!(goal(&stage, "a")["step"], 1);
    assert_eq!(goal(&stage, "b")["status"], "running");
    assert!(file.is_file());
    let why = "WARN the verdict v.json has to wait: git does not answer in ";
    assert!(log(&stage).contains(why), "{}", log(&stage));
    silence.end();
    engine.settings.git_limit = Duration::from_secs(60);
    engine.tick();
    assert_eq!(goal(&stage, "a")["step"], 2);
}

#[test]
fn a_merge_opens_no_gate_while_git_does_not_say_where_the_branch_is() {
    if Silence::run_elsewhere() {
        return;
    }
    let stage = Stage::new();
    at_a_gate(&stage);
    let repo = stage.dir.join("repo");
    repository(&repo);
    edit(&stage, "a", json!({"repo": repo, "branch": "main"}));
    let tip = run_git(&repo, &["rev-parse", "main"]);
    let says = json!({"goals": [{"goal": "a", "next": "over", "text": "#12 is merged", "url": null,
        "news": ["over:12"], "commit": tip.trim()}]});
    let follower = stage.home().join("extensions/follow/x");
    std::fs::create_dir_all(follower.parent().unwrap()).unwrap();
    script(
        &follower,
        &format!("#!/bin/bash\ncat > /dev/null\necho '{says}'"),
    );
    let settings = [
        ("PEFLEET_FOLLOW", "follow/x"),
        ("PEFLEET_FOLLOW_APPROVES", "1"),
        ("PEFLEET_WATCH_SECS", "0"),
    ];
    let mut engine = Engine::new(stage.settings_for_rounds(&settings));
    engine.settings.git_limit = Duration::from_millis(300);
    let silence = Silence::new(&repo);
    engine.follow_gates();
    let waits = goal(&stage, "a");
    assert_eq!(waits["status"], "gate");
    assert!(waits["next_move"].is_null(), "{waits}");
    silence.end();
    engine.settings.git_limit = Duration::from_secs(60);
    engine.follow_gates();
    assert!(log(&stage).contains("OPEN a: "), "{}", log(&stage));
}

#[test]
fn a_worktree_that_cannot_be_created_in_time_parks_its_goal_and_no_other() {
    let stage = Stage::new();
    let repo = stage.dir.join("repo");
    repository(&repo);
    let hook = repo.join(".git/hooks/post-checkout");
    script(&hook, "#!/bin/bash\ncase \"$PWD\" in */a) sleep 60 ;; esac");
    for id in ["a", "b"] {
        add(&stage, id, &two_steps());
        edit(&stage, id, json!({"cwd": repo}));
    }
    let settings = [("PEFLEET_WORKTREE", "1"), ("PEFLEET_WATCH_SECS", "0")];
    let mut engine = Engine::new(stage.settings_for_rounds(&settings));
    engine.settings.worktree_limit = Duration::from_secs(3);
    engine.tick();
    let parked = goal(&stage, "a");
    assert_eq!(parked["status"], "park", "{}", log(&stage));
    let why = parked["park_reason"].as_str().unwrap();
    assert!(
        why.contains("`git worktree add` was not ready after 3s"),
        "{why}"
    );
    assert_eq!(goal(&stage, "b")["status"], "running", "{}", log(&stage));

    std::fs::remove_file(hook).unwrap();
    command(&stage, &["continue", "a"]);
    engine.settings.worktree_limit = Duration::from_secs(60);
    engine.tick();
    assert_eq!(goal(&stage, "a")["status"], "running", "{}", log(&stage));
    assert!(log(&stage).contains("INFO a: removed an unfinished worktree"));
}

#[test]
fn a_check_after_which_git_does_not_answer_is_asked_again() {
    let stage = Stage::new();
    let check = stage.home().join("extensions/look");
    std::fs::create_dir_all(check.parent().unwrap()).unwrap();
    let repo = stage.dir.join("repo");
    repository(&repo);
    let place = repo.display();
    // From the second question on, only the look at the files hangs.
    script(
        &check,
        &format!(
            "#!/bin/bash\ncd '{place}' && echo x >> .git/asked && git config core.fsmonitor '{place}/.git/hang'"
        ),
    );
    script(&repo.join(".git/hang"), "#!/bin/bash\nsleep 20");
    let steps = json!([{"name": "one", "prompt": "ONE", "checks": ["look"]}]);
    add(&stage, "a", &steps);
    let mut engine = engine(&stage);
    engine.tick();
    edit(
        &stage,
        "a",
        json!({"repo": repo, "worktree": repo, "branch": "main"}),
    );
    engine.settings.git_limit = Duration::from_secs(3);
    engine.tick();
    let said = log(&stage);
    assert_eq!(goal(&stage, "a")["status"], "running", "{said}");
    let why = "look cannot tell yet: git does not say at which commit the work is";
    assert!(said.contains(why), "{said}");
}

fn that_breaks_the_queue(settings: &Settings, backend: &str) -> Option<Box<dyn Terminal>> {
    // As when an editor saves the file: for a moment, only half of it is there.
    let spring = |home: &Path| {
        let (file, whole) = (home.join("queue.json"), home.join("whole"));
        if whole.exists() {
            write(&file, &read(&whole));
        } else {
            write(&whole, &read(&file));
            write(&file, "{");
        }
    };
    // Only a second call of `send` repairs the queue, and it may not come if the terminal leaves a question without an
    // answer. So no process answers here, because a busy machine can make it miss the time limit. For pefleet, the
    // worker runs already.
    Some(Box::new(Trap {
        inner: settings.real_terminal(backend)?,
        home: settings.home.clone(),
        spring,
        answer: Some(SendAnswer::Accepted),
        state: Some(Presence::Alive {
            status: Status::Idle,
            marker: String::new(),
        }),
        has_one_place: false,
    }))
}

#[test]
fn a_queue_that_is_unreadable_for_a_moment_is_not_the_work_of_a_person() {
    let stage = Stage::new();
    add(&stage, "a", &two_steps());
    let mut engine = engine(&stage);
    engine.settings.terminals = that_breaks_the_queue;
    engine.tick();
    let log = log(&stage);
    assert_eq!(goal(&stage, "a")["status"], "park", "{log}");
    assert!(log.contains("(attempt 2)") && !log.contains("changed by a person"));
}

#[test]
fn a_question_that_comes_back_is_a_crash() {
    let stage = Stage::new();
    add(&stage, "a", &two_steps());
    let engine = engine(&stage);
    engine.tick();
    let seen = engine.store.read().unwrap().stamp("a").unwrap();
    let asked = engine.ask(Some("a"), &|known| Event::Observed {
        goal: "a".into(),
        seen: seen.clone(),
        facts: Facts::default(),
        token: known.token.clone(),
    });
    assert!(matches!(asked, Err(Halt::Crash(why)) if why == "asked twice for Worker"));
}

#[test]
fn the_terminal_is_asked_only_for_what_is_needed() {
    let stage = Stage::new();
    add(&stage, "a", &two_steps());
    stage.behave("pf-a", "silent");
    let engine = engine(&stage);
    engine.tick();
    let before = stage.calls("calls.log").len();
    engine.tick();
    let calls = stage.calls("calls.log");
    assert_eq!(calls[before..].len(), 2, "{:?}", &calls[before..]);
    assert!(calls[before].starts_with("agent get pf-a"));
    assert!(calls[before + 1].starts_with("agent read pf-a"));
}

// --- Other processes --------------------------------------------------------------

/// A round in a process of its own, in a repository with worktrees
fn round(stage: &Stage) -> Started {
    let mut command = stage.command(executable(), "herdr");
    command.current_dir(stage.dir.join("repo"));
    command.env("PEFLEET_VERIFY_SECS", "1").arg("tick");
    Started(command.spawn().unwrap())
}

fn add_in_repository(stage: &Stage, more: &[&str]) {
    let repo = stage.dir.join("repo");
    repository(&repo);
    command(stage, &["init"]);
    let repo = repo.to_str().unwrap();
    command(
        stage,
        &[&["add", "a", "do it", "--cwd", repo][..], more].concat(),
    );
}

fn wait_for(path: &Path) {
    let start = Instant::now();
    while !path.exists() {
        assert!(start.elapsed() < Duration::from_secs(20), "{path:?}");
        sleep(Duration::from_millis(20));
    }
}

fn terminate(child: &mut Started) -> Option<i32> {
    // SAFETY: sends a signal to a child that has not been waited for.
    unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
    child.wait().unwrap().code()
}

/// Is the process alive whose PID is in this file?
fn is_alive(file: &Path) -> bool {
    let pid: i32 = read(file).trim().parse().unwrap();
    // SAFETY: signal 0 only asks whether there is such a process.
    unsafe { libc::kill(pid, 0) == 0 }
}

#[test]
fn a_person_resets_a_goal_while_its_place_is_prepared() {
    let stage = Stage::new();
    let pefleet = executable();
    let setup = format!(
        "PEFLEET_HOME='{}' '{}' reset a",
        stage.home().display(),
        pefleet.display()
    );
    add_in_repository(&stage, &["--setup", &setup]);
    let before = log(&stage).len();
    assert!(round(&stage).wait().unwrap().success());
    let log = log(&stage)[before..].to_string();
    let line = "INFO a: changed by a person in the meantime, leaving it as it is";
    assert!(log.contains(line) && !log.contains("crashed"), "{log}");
    // The round has room, so it begins again. The setup has succeeded, and this time nobody interferes.
    assert_eq!(goal(&stage, "a")["status"], "running", "{log}");
    assert_eq!(log.matches("setup has already succeeded").count(), 1);
    assert_eq!(stage.count("calls.log", "agent prompt"), 1);
}

/// Run a round as a shell does for its terminal, in a process group of its own, and interrupt the whole group as
/// Ctrl-C does. `when` says during which call of `program`: when that has done its work, but has not ended yet.
fn interrupt(stage: &Stage, program: &str, when: &str) -> Option<i32> {
    let pid = stage.dir.join("caller");
    let path = stage.dir.join("bin").join(program);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let path_before = common::path();
    let path_before = path_before.to_str().unwrap();
    let mut command = stage.command(executable(), "herdr");
    let real = if program == "git" {
        let first = path.parent().unwrap().display();
        command.env("PATH", format!("{first}:{path_before}"));
        format!("PATH='{path_before}' git")
    } else {
        command.env("PEFLEET_HERDR", &path);
        format!("'{}'", common::root().join("tests/fake-herdr").display())
    };
    let text = format!(
        r#"#!/bin/bash
out=$({real} "$@"); code=$?
case "$*" in *'{when}'*) [ -e '{pid}' ] || {{ echo $$ > '{pid}'; sleep 1; }} ;; esac
[ -z "$out" ] || printf '%s\n' "$out"; exit $code"#,
        pid = pid.display()
    );
    script(&path, &text);
    command.current_dir(stage.dir.join("repo")).arg("tick");
    command.env("PEFLEET_VERIFY_SECS", "1").process_group(0);
    let mut child = start_with_usual_signals(&mut command);
    wait_for(&pid);
    sleep(Duration::from_millis(100));
    // SAFETY: sends a signal to the group of a child that has not been waited for.
    unsafe { libc::kill(-(child.id() as i32), libc::SIGINT) };
    child.wait().unwrap().code()
}

const INTERRUPTED: Option<i32> = Some(128 + libc::SIGINT);

#[test]
fn an_interrupt_does_not_make_a_worker_look_gone() {
    let stage = Stage::new();
    add_in_repository(&stage, &[]);
    stage.behave("pf-a", "working");
    assert!(round(&stage).wait().unwrap().success());
    assert_eq!(interrupt(&stage, "herdr", "agent get"), INTERRUPTED);
    assert_eq!(goal(&stage, "a")["status"], "running", "{}", log(&stage));
}

#[test]
fn an_interrupt_does_not_send_a_prompt_twice() {
    let stage = Stage::new();
    add_in_repository(&stage, &[]);
    stage.behave("pf-a", "working");
    assert_eq!(interrupt(&stage, "herdr", "agent prompt"), INTERRUPTED);
    assert_eq!(goal(&stage, "a")["status"], "running", "{}", log(&stage));
    assert_eq!(stage.count("calls.log", "agent prompt"), 1);
}

#[test]
fn an_interrupt_does_not_hide_uncommitted_changes() {
    let stage = Stage::new();
    add_in_repository(&stage, &[]);
    assert!(round(&stage).wait().unwrap().success());
    write(&stage.dir.join("repo.worktrees/a/draft"), "");
    let when = "status --porcelain";
    assert_eq!(interrupt(&stage, "git", when), INTERRUPTED);
    assert_eq!(goal(&stage, "a")["status"], "running", "{}", log(&stage));
}

/// A goal whose worker is done, so that the next round runs this check
fn add_with_check(stage: &Stage, text: &str) {
    add_in_repository(stage, &[]);
    let check = stage.home().join("extensions/slow");
    std::fs::create_dir_all(check.parent().unwrap()).unwrap();
    script(&check, &format!("#!/bin/bash\n{text}"));
    let mut queue: Value = serde_json::from_str(&read(&stage.queue())).unwrap();
    queue["goals"][0]["steps"] = json!([{"name": "one", "prompt": "x", "checks": ["slow"]}]);
    write(&stage.queue(), &queue.to_string());
    assert!(round(stage).wait().unwrap().success());
}

/// The runs that have a lock file
fn runs(stage: &Stage) -> Vec<String> {
    let files = std::fs::read_dir(Locks::new(&stage.home()).dir).unwrap();
    let names = files.map(|file| file.unwrap().file_name().into_string().unwrap());
    let run = |name: String| name.strip_suffix(".lock").unwrap().to_string();
    names.map(run).collect()
}

#[test]
fn a_check_that_has_lost_its_pefleet_begins_again_when_it_has_ended() {
    let stage = Stage::new();
    let (pid, go) = (stage.dir.join("pid"), stage.dir.join("go"));
    let count = stage.dir.join("count");
    // Scripts often use the number 3 for a file of their own. The lock must not depend on it.
    let text = format!(
        "exec 3>&1; echo run >> '{}'; echo $$ > '{}'; n=0; until [ -e '{}' ] || [ $n -gt 300 ]; do sleep 0.1; n=$((n + 1)); done",
        count.display(),
        pid.display(),
        go.display()
    );
    add_with_check(&stage, &text);
    let mut second = round(&stage);
    wait_for(&pid);
    let locks = Locks::new(&stage.home());
    let found = runs(&stage);
    let [run] = &found[..] else {
        panic!("{found:?}")
    };
    // pefleet writes the second number when the check has already started, and the check its own meanwhile.
    let file = locks.dir.join(format!("{run}.lock"));
    let numbers = || format!("{}\n{}", second.id(), read(&pid));
    let start = Instant::now();
    while read(&file) != numbers() {
        let passed = start.elapsed();
        assert!(passed < Duration::from_secs(20), "{}", read(&file));
        sleep(Duration::from_millis(20));
    }
    assert!(locks.is_held(run).unwrap());

    second.kill().unwrap(); // with SIGKILL
    second.wait().unwrap();
    assert!(is_alive(&pid));
    assert!(locks.is_held(run).unwrap());

    // It may still change the worktree.
    let before = goal(&stage, "a");
    assert_eq!(before["check_run"]["phase"], "running");
    assert!(round(&stage).wait().unwrap().success());
    assert_eq!(goal(&stage, "a"), before);
    assert_eq!(read(&count), "run\n");

    write(&go, "");
    let start = Instant::now();
    while locks.is_held(run).unwrap() {
        assert!(start.elapsed() < Duration::from_secs(20));
        sleep(Duration::from_millis(20));
    }
    assert!(round(&stage).wait().unwrap().success());
    assert_eq!(goal(&stage, "a")["status"], "done", "{}", log(&stage));
    assert_eq!(read(&count), "run\nrun\n");
    assert!(runs(&stage).is_empty());
}

/// A check has its lock file before the queue says that it runs, so a second round can always tell.
#[test]
fn a_round_leaves_the_check_of_another_process_alone() {
    let stage = Stage::new();
    let (pid, go) = (stage.dir.join("pid"), stage.dir.join("go"));
    let (pid_text, go_text) = (pid.display(), go.display());
    add_with_check(
        &stage,
        &format!("echo $$ > '{pid_text}'; until [ -e '{go_text}' ]; do sleep 0.1; done"),
    );
    let mut second = round(&stage);
    wait_for(&pid);
    let before = goal(&stage, "a");
    assert_eq!(before["check_run"]["run"], runs(&stage)[0]);
    assert!(round(&stage).wait().unwrap().success());
    assert_eq!(goal(&stage, "a"), before);
    write(&go, "");
    assert!(second.wait().unwrap().success());
    assert_eq!(goal(&stage, "a")["status"], "done", "{}", log(&stage));
}

#[test]
fn a_check_that_does_not_end_without_its_pefleet_needs_a_person() {
    let stage = Stage::new();
    let pid = stage.dir.join("pid");
    add_with_check(&stage, &format!("echo $$ > '{}'; sleep 30", pid.display()));
    let mut second = round(&stage);
    wait_for(&pid);
    // pefleet writes the process group when the check has already started.
    let file = Locks::new(&stage.home())
        .dir
        .join(format!("{}.lock", runs(&stage)[0]));
    let start = Instant::now();
    while read(&file).lines().count() < 2 {
        assert!(start.elapsed() < Duration::from_secs(20), "{}", read(&file));
        sleep(Duration::from_millis(20));
    }
    second.kill().unwrap();
    second.wait().unwrap();
    let mut queue: Value = serde_json::from_str(&read(&stage.queue())).unwrap();
    queue["goals"][0]["check_run"]["started_at"] = 5.into();
    // The check has stood still while the machine slept, so its time is not over.
    queue["slept"] = json!([{"from": 5, "to": pefleet::engine::now()}]);
    write(&stage.queue(), &queue.to_string());
    assert!(round(&stage).wait().unwrap().success());
    assert_eq!(goal(&stage, "a")["status"], "running", "{}", log(&stage));

    queue["slept"] = json!([]);
    write(&stage.queue(), &queue.to_string());
    assert!(round(&stage).wait().unwrap().success());
    let a = goal(&stage, "a");
    let group = read(&pid).trim().to_string();
    assert_eq!(a["status"], "park", "{}", log(&stage));
    let reason = a["park_reason"].as_str().unwrap();
    assert!(
        reason.contains(&format!("process group {group}")),
        "{reason}"
    );
    assert!(is_alive(&pid), "a person decides about the program");
    // SAFETY: the group was started by this test, and still runs.
    unsafe { libc::kill(-group.parse::<i32>().unwrap(), libc::SIGKILL) };
    // Nothing of the check is left, so the person can go on without a round in between.
    let held = || Locks::new(&stage.home()).is_held(&runs(&stage)[0]).unwrap();
    let start = Instant::now();
    while held() {
        assert!(start.elapsed() < Duration::from_secs(20));
        sleep(Duration::from_millis(20));
    }
    command(&stage, &["continue", "a"]);
    assert!(goal(&stage, "a")["check_run"].is_null());
}

#[test]
fn a_check_that_has_answered_leaves_no_lock_file() {
    let stage = Stage::new();
    // Nobody else learns whether there was one.
    add_with_check(&stage, "ls \"$PEFLEET_HOME/check-runs\"; exit 20");
    assert!(round(&stage).wait().unwrap().success());
    let a = goal(&stage, "a");
    assert_eq!(a["status"], "park", "{}", log(&stage));
    let reason = a["park_reason"].as_str().unwrap();
    assert!(reason.contains(".lock"), "{reason}");
    assert!(runs(&stage).is_empty());
}

#[test]
fn a_check_whose_lock_file_cannot_be_created_parks_the_goal() {
    let stage = Stage::new();
    add_with_check(&stage, "exit 0");
    write(&stage.home().join("check-runs"), "");
    assert!(round(&stage).wait().unwrap().success());
    let log = log(&stage);
    let a = goal(&stage, "a");
    assert_eq!(a["status"], "park", "{log}");
    let reason = a["park_reason"].as_str().unwrap();
    assert!(reason.contains("cannot create its lock file"), "{reason}");
}

#[test]
fn a_signal_decides_nothing_about_a_check() {
    let stage = Stage::new();
    let pid = stage.dir.join("pid");
    add_with_check(&stage, &format!("echo $$ > '{}'; sleep 30", pid.display()));
    let before = goal(&stage, "a");
    let mut second = round(&stage);
    wait_for(&pid);
    sleep(Duration::from_millis(100));
    assert_eq!(terminate(&mut second), Some(128 + libc::SIGTERM));
    assert!(!is_alive(&pid));
    let mut after = goal(&stage, "a");
    let check = after.as_object_mut().unwrap().remove("check_run").unwrap();
    assert_eq!(after, before);
    assert_eq!(check["phase"], "queued");
    assert!(check["lost"].is_null());
    assert!(!stage.home().join("queue.json.lock").exists());
    assert!(runs(&stage).is_empty());
}

#[test]
fn a_signal_decides_nothing_about_a_setup() {
    let stage = Stage::new();
    let pid = stage.dir.join("pid");
    let setup = format!("echo $$ > '{}'; sleep 30", pid.display());
    add_in_repository(&stage, &["--setup", &setup]);
    let mut child = round(&stage);
    wait_for(&pid);
    sleep(Duration::from_millis(100));
    assert_eq!(terminate(&mut child), Some(128 + libc::SIGTERM));
    assert!(!is_alive(&pid));
    let a = goal(&stage, "a");
    assert_eq!(
        (&a["status"], &a["setup_run"]),
        (&json!("launching"), &Value::Null)
    );
}

// --- Taking over work while git is silent ---

/// A repository with the branch `mine`, and the words that take it over as the goal x
fn work_to_adopt(stage: &Stage) -> (PathBuf, Vec<String>) {
    let repo = stage.dir.join("repo");
    repository(&repo);
    run_git(&repo, &["branch", "mine"]);
    let steps = stage.dir.join("steps.json");
    write(&steps, &two_steps().to_string());
    let words = format!(
        "adopt x X --steps-file {} --at one --branch mine --base main --park look --cwd {}",
        steps.display(),
        repo.display()
    );
    (repo, words.split(' ').map(String::from).collect())
}

fn adopt(stage: &Stage, words: &[String], limit: Duration) -> Result<(), Failure> {
    let mut settings = stage.settings_for_rounds(&[("PEFLEET_WORKTREE", "1")]);
    settings.git_limit = limit;
    commands::run(settings, words)
}

#[test]
fn adopt_does_not_wait_for_git_for_ever() {
    if Silence::run_elsewhere() {
        return;
    }
    let stage = Stage::new();
    write(&stage.queue(), "{\"version\": 1, \"goals\": []}");
    let (repo, words) = work_to_adopt(&stage);
    let before = read(&stage.queue());
    let silence = Silence::new(&repo);
    let refused = adopt(&stage, &words, Duration::from_secs(1));
    silence.end();
    let why = format!("git does not answer in {}", repo.display());
    assert!(
        matches!(&refused, Err(Failure::Told(said)) if said.starts_with(&why)),
        "{refused:?}"
    );
    assert_eq!(read(&stage.queue()), before);
    assert_eq!(adopt(&stage, &words, Duration::from_secs(60)), Ok(()));
    assert_eq!(goal(&stage, "x")["branch"], "mine");
}

/// The other goal could have the same branch in the same repository.
#[test]
fn adopt_needs_to_know_whether_another_goal_has_the_branch() {
    if Silence::run_elsewhere() {
        return;
    }
    let stage = Stage::new();
    let (_, words) = work_to_adopt(&stage);
    let other = stage.dir.join("other");
    repository(&other);
    for id in ["a", "b"] {
        add(&stage, id, &two_steps());
        // Two goals with one branch are refused otherwise.
        let cwd = if id == "a" { &other } else { &*stage.dir };
        edit(&stage, id, json!({"branch": "mine", "cwd": cwd}));
    }
    let before = read(&stage.queue());
    let silence = Silence::new(&other);
    let refused = adopt(&stage, &words, Duration::from_secs(5));
    silence.end();
    let why = format!("git does not answer in {}", other.display());
    assert!(
        matches!(&refused, Err(Failure::Told(said)) if said.starts_with(&why)),
        "{refused:?}"
    );
    assert_eq!(read(&stage.queue()), before);
    assert_eq!(adopt(&stage, &words, Duration::from_secs(60)), Ok(()));
}
