//! What `wait` says besides the events. `outside/wait.rs` has which events it tells, and when.

use crate::common;

use common::{Outcome, Stage, executable, now, outcome, put, read, run, write};
use pefleet::engine::local_time;
use serde_json::{Value, json};

const FIRST: &str = "This was the first call, so it shows what waits already. From now on, wait ends only when something new happens.\n";

fn wait(stage: &Stage, more: &[&str]) -> Outcome {
    let words = [&["wait", "--timeout-min", "0"], more].concat();
    let outcome = run(stage, "herdr", &words, "");
    assert_eq!(outcome.code, Some(0), "{}", outcome.err);
    outcome
}

#[test]
fn the_first_call_says_that_the_next_one_waits_for_news() {
    for more in [&[][..], &["--json"]] {
        let stage = Stage::new();
        put(
            &stage,
            &json!([{"id": "a", "prompt": "x", "status": "park", "park_reason": "why", "parked_at": 5}]),
        );
        let first = wait(&stage, more);
        assert_eq!(first.err, FIRST, "{more:?}");
        assert_eq!(first.out.lines().count(), 1, "{}", first.out);
        assert!(first.out.contains("park"), "{}", first.out);
        let second = wait(&stage, more);
        assert_eq!(second.err, "", "{more:?}");
        assert!(second.out.contains("timeout"), "{}", second.out);
    }
}

/// An agent goes on here after its context was compacted.
#[test]
fn an_agent_hears_at_each_call_where_the_notes_are() {
    let stage = Stage::new();
    let gate = json!([{"id": "a", "type": "gate"}]);
    put(
        &stage,
        &json!([{"id": "a", "prompt": "x", "status": "gate", "gate_since": 5, "steps": gate}]),
    );
    let by_agent = |more: &[&str]| {
        let mut command = stage.command(executable(), "herdr");
        command.env("CLAUDE_CODE_SESSION_ID", "me");
        command.args(["wait", "--timeout-min", "0"]).args(more);
        outcome(&stage, command, "").err
    };
    let notes = stage.home().join("orchestrator.md");
    write(&notes, "Ask before noon.\n");
    let line = "Notes for whoever looks after this queue are in DIR/home/orchestrator.md. If you look after it and your context was compacted since you read them, read them again.\n";
    assert_eq!(by_agent(&[]), format!("{FIRST}{line}"));
    assert_eq!(by_agent(&[]), line);
    // For programs, and for a person
    assert_eq!(by_agent(&["--json"]), "");
    assert_eq!(wait(&stage, &[]).err, "");
    std::fs::remove_file(&notes).unwrap();
    assert_eq!(by_agent(&[]), "");
}

#[test]
fn a_first_call_that_shows_no_goals_says_nothing_about_it() {
    let stage = Stage::new();
    put(
        &stage,
        &json!([{"id": "a", "prompt": "x", "status": "pending"}]),
    );
    let first = wait(&stage, &[]);
    assert!(first.out.contains("timeout"), "{}", first.out);
    assert_eq!(first.err, "");
}

#[test]
fn a_gate_cannot_be_approved_before_its_errand_is_over() {
    let stage = Stage::new();
    let goal = |id: &str, more: Value| {
        let mut goal = json!({"id": id, "prompt": "x", "status": "gate", "step": 1, "gate_since": 3,
            "steps": [{"name": "impl", "prompt": "x"}, {"name": "look", "type": "gate", "watch": ["ci"]}],
            "errand": {"key": "k", "watcher": "ci", "text": "fix", "at": 3, "sent_at": 4}});
        let more = more.as_object().unwrap().clone();
        goal.as_object_mut().unwrap().extend(more);
        goal
    };
    put(
        &stage,
        &json!([
            goal("asks", json!({"dialog_since": 5})),
            goal("works", json!({}))
        ]),
    );
    let first = wait(&stage, &["--json"]);
    let asks = "the agent is waiting for an approval or an answer. After its errand, the goal still waits for a person at 2/2 look";
    let works = "waiting for a person at 2/2 look";
    let event = |event: &str, id: &str, at: i64, text: &str| json!({"event": event, "goal": id, "at": at, "text": text, "quick_decision": false});
    let expected = [
        event("dialog", "asks", 5, asks),
        event("gate", "works", 3, works),
    ];
    assert_eq!(first.out, format!("{}\n{}\n", expected[0], expected[1]));
}

#[test]
fn quick_decisions_come_before_reviews() {
    let stage = Stage::new();
    let goal = |id: &str, quick: bool| {
        json!({"id": id, "prompt": "x", "status": "gate", "step": 1, "gate_since": 3, "steps": [
            {"name": "work", "prompt": "x"}, {"name": "look", "type": "gate", "quick_decision": quick}]})
    };
    put(&stage, &json!([goal("long", false), goal("short", true)]));
    let first = wait(&stage, &["--json"]);
    let event = |id: &str, what: &str, quick: bool| {
        let text = format!("waiting for {what} at 2/2 look");
        json!({"event": "gate", "goal": id, "at": 3, "text": text, "quick_decision": quick})
    };
    let expected = [
        event("short", "a quick decision", true),
        event("long", "a person", false),
    ];
    assert_eq!(first.out, format!("{}\n{}\n", expected[0], expected[1]));
    let second = wait(&stage, &[]);
    let (_, goals) = second
        .out
        .split_once("for a person: short (gate for ")
        .unwrap();
    let (_, long) = goals
        .split_once(", quick decision), long (gate for ")
        .unwrap();
    assert!(!long.contains("quick"), "{long}");
}

#[test]
fn a_goal_at_a_dialog_waits_for_a_person() {
    let stage = Stage::new();
    put(
        &stage,
        &json!([
            {"id": "a", "prompt": "x", "status": "running", "started_at": 4, "dialog_since": 5},
            {"id": "b", "prompt": "x", "status": "done", "started_at": 4, "dialog_since": 5,
                "errand": {"key": "k", "watcher": "ci", "text": "fix", "at": 3, "sent_at": 4}}
        ]),
    );
    let first = wait(&stage, &["--json"]);
    let why = "the agent is waiting for an approval or an answer";
    let event = |id: &str| json!({"event": "dialog", "goal": id, "at": 5, "text": why, "quick_decision": false});
    assert_eq!(first.out, format!("{}\n{}\n", event("a"), event("b")));
    let second = wait(&stage, &[]);
    assert!(second.out.contains("a (dialog for "), "{}", second.out);
}

/// `wait.json` says which pefleet has written it. Up to 0.13.0, it did not.
#[test]
fn the_first_call_after_an_update_says_how_to_update_the_skills() {
    let ours = env!("CARGO_PKG_VERSION");
    let stage = Stage::new();
    let gate = json!([{"id": "a", "type": "gate"}]);
    put(
        &stage,
        &json!([{"id": "a", "prompt": "x", "status": "gate", "gate_since": 5, "steps": gate}]),
    );
    // A queue that nobody has waited for was not updated.
    let first = wait(&stage, &[]);
    assert!(!first.out.contains("updated"), "{}", first.out);

    let file = stage.home().join("wait.json");
    let log = stage.home().join("pefleet.log");
    let by = |version: Option<&str>| {
        let mut position: Value = serde_json::from_str(&read(&file)).unwrap();
        assert_eq!(position["version"], ours);
        match version {
            Some(version) => position["version"] = json!(version),
            None => drop(position.as_object_mut().unwrap().remove("version")),
        }
        write(&file, &position.to_string());
    };
    for (version, said) in [
        (Some("0.1.2"), "was 0.1.2 at"),
        // Also back to an older one
        (Some("99.0.0"), "was 99.0.0 at"),
        (None, "was an older version at"),
    ] {
        by(version);
        // It comes before other news. And another log is no update, so it is not told twice.
        write(&log, &format!("2026-12-13 10:00:00 DONE {}\n", said.len()));
        let told = wait(&stage, &["--json"]).out.replace(":NOW", ":0");
        let events: Vec<Value> = told
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let kinds: Vec<_> = events.iter().map(|event| &event["event"]).collect();
        assert_eq!(kinds, ["updated", "done"], "{told}");
        assert_eq!(events[0]["goal"], Value::Null);
        let text = events[0]["text"].as_str().unwrap();
        for part in [
            &format!("pefleet is {ours} now, and {said} the last call"),
            "`claude plugin marketplace update pefleet` and `claude plugin update pefleet@pefleet`",
            "/reload-plugins",
        ] {
            assert!(text.contains(part), "{text}");
        }
        assert!(!text.contains("daemon"), "none is running: {text}");
        write(&log, "2026-12-13 10:00:00 INFO another log\n");
        let next = wait(&stage, &[]).out;
        assert!(next.contains("timeout"), "{next}");
        assert!(!next.contains("updated"), "{next}");
    }
}

/// The events that a call tells, each with its goal
fn events(stage: &Stage) -> Vec<(String, String, Value)> {
    let told = wait(stage, &["--json"]).out.replace(":NOW", ":0");
    let told = told.lines().map(|line| {
        let event: Value = serde_json::from_str(line).unwrap();
        let word = |key: &str| event[key].as_str().unwrap_or("-").to_string();
        (word("event"), word("goal"), event.clone())
    });
    told.collect()
}

fn kinds(events: &[(String, String, Value)]) -> Vec<String> {
    let kinds = events
        .iter()
        .map(|(kind, goal, _)| format!("{kind} {goal}"));
    kinds.collect()
}

/// Entries of the log, the first one so many seconds ago, and the others each a second after the one before
fn add_to_log(stage: &Stage, ago: i64, entries: &[String]) {
    let file = stage.home().join("pefleet.log");
    let mut log = read(&file);
    for (entry, at) in entries.iter().zip(now() - ago..) {
        log += &format!("{} {entry}\n", local_time(at));
    }
    write(&file, &log);
}

const DAYS: i64 = 3 * 24 * 60 * 60;

fn dones(count: usize) -> Vec<String> {
    (0..count).map(|i| format!("DONE old-{i}")).collect()
}

/// A queue for which somebody has called `wait` before anything was in its log
fn known(goals: &Value) -> Stage {
    let stage = Stage::new();
    put(&stage, &json!([]));
    add_to_log(&stage, DAYS + 60, &["INFO the first line".into()]);
    assert_eq!(kinds(&events(&stage)), ["timeout -"]);
    put(&stage, goals);
    stage
}

#[test]
fn after_a_long_gap_wait_tells_what_waits_now() {
    let goals = json!([
        {"id": "a", "prompt": "x", "status": "park", "park_reason": "why", "parked_at": 5},
        {"id": "b", "prompt": "x", "status": "done", "done_at": 5}
    ]);
    let entries = [
        dones(30),
        vec!["PARK b: over".into(), "DONE b".into(), "PARK a: why".into()],
    ];
    let stage = known(&goals);
    add_to_log(&stage, DAYS, &entries.concat());
    let told = events(&stage);
    assert_eq!(kinds(&told), ["left_out -", "park a"]);
    let (left_out, park) = (&told[0].2, &told[1].2);
    let at = left_out["at"].as_i64().unwrap();
    assert!((DAYS..DAYS + 60).contains(&(now() - at)), "{left_out}");
    let text = left_out["text"].as_str().unwrap();
    for part in ["33 events since ", &local_time(at), "/pefleet.log"] {
        assert!(text.contains(part), "{text}");
    }
    assert_eq!(park["at"], 5);
    assert_eq!(kinds(&events(&stage)), ["timeout -"], "nothing comes twice");

    // People read the same.
    let stage = known(&goals);
    add_to_log(&stage, DAYS, &entries.concat());
    let told = wait(&stage, &[]).out;
    let lines: Vec<&str> = told.lines().collect();
    assert_eq!(lines.len(), 2, "{told}");
    assert!(lines[0].contains(" left_out: 33 events since "), "{told}");
    assert!(lines[1].ends_with(" park a: why"), "{told}");
}

/// It takes both: many events, and a long time. And if nobody waits for a person, the call ends all the same.
#[test]
fn only_many_old_events_are_left_out() {
    let stage = known(&json!([]));
    for (count, ago) in [(20, DAYS), (30, 20 * 60 * 60)] {
        add_to_log(&stage, ago, &dones(count));
        let told = events(&stage);
        assert_eq!(told.len(), count);
        assert!(told.iter().all(|(kind, ..)| kind == "done"), "{told:?}");
    }
    add_to_log(&stage, DAYS, &dones(21));
    assert_eq!(kinds(&events(&stage)), ["left_out -"]);
    assert_eq!(kinds(&events(&stage)), ["timeout -"]);
    // Another log is all new, but not all of it matters.
    write(&stage.home().join("pefleet.log"), "");
    add_to_log(&stage, DAYS, &dones(22));
    assert_eq!(kinds(&events(&stage)), ["left_out -"]);
}

#[test]
fn what_may_still_be_true_is_told_after_a_long_gap() {
    let gate = |id: &str, more: Value| {
        let mut goal = json!({"id": id, "prompt": "x", "status": "gate", "step": 1, "gate_since": 3,
            "steps": [{"name": "impl", "prompt": "x"}, {"name": "look", "type": "gate", "watch": ["ci", "pr"]}]});
        let more = more.as_object().unwrap().clone();
        goal.as_object_mut().unwrap().extend(more);
        goal
    };
    let note = |text: &str| json!({"note": text, "told": ["person"]});
    let stuck = json!({"phase": "running", "index": 0,
                "name": "t", "run": "r", "since": 1, "started_at": 1, "cancelled": true, "stuck": true, "commit": "", "head": ""});
    let stage = known(&json!([]));
    let workdir = stage.dir.join("w").display().to_string();
    put(
        &stage,
        &json!([
                    gate("card", json!({"card_failed": {"at": 5, "why": "gone"}})),
                    gate("fixed", json!({})),
                    gate("asked", json!({"question_failed": {"at": 5, "why": "gone", "text": "why?"}})),
                    gate("repair", json!({"watching": {"ci": note("its errand failed: gone")}})),
                    gate("watched", json!({"status": "done", "step": 2, "workdir": workdir, "watching": {"pr": note("look")}})),
                    gate("moves", json!({"next_move": {"source":"x/y","next": "you", "text": "look", "since": 4, "at": now(), "gate_since": 3}})),
                    gate("moved", json!({"next_move": {"source":"x/y","next": "others", "text": "wait", "since": 4, "at": now(), "gate_since": 3}})),
                    {"id": "kept", "prompt": "x", "status": "done", "kept": {"why": "two", "at": 5}},
                    {"id": "runs", "prompt": "x", "status": "running"},
                    {"id": "over", "prompt": "x", "status": "done"},
                    {"id": "stuck", "prompt": "x", "status": "done", "check_run": stuck},
                {"id": "freed", "prompt": "x", "status": "pending", "check_run": stuck},
        ]),
    );
    write(&stage.home().join("pefleet.conf"), "PEFLEET_FOLLOW=x/y\n");
    let mut entries = dones(21);
    entries.extend(
        [
            "ERRAND card: failed: no card: an older reason",
            "NEXT moves: you: first",
            "NEXT moves: you: look",
            "NEXT moved: you: look",
            "ERRAND card: failed: no card: gone",
            "ERRAND fixed: failed: gone",
            "ERRAND fixed: failed: no answer: gone",
            "ERRAND asked: failed: no answer: an older reason",
            "ERRAND asked: failed: no answer: gone",
            "REPLY fixed: its worker has answered",
            "REPLY fixed: its worker has answered",
            "REPLY runs: its worker has answered",
            "ERRAND repair: failed: gone",
            "WATCH fixed: ci: over",
            "WATCH watched: ci: over",
            "WATCH watched: pr: before",
            "WATCH watched: pr: look",
            "WATCH watched: pr asks again for k1",
            "KEEP kept: one",
            "KEEP kept: two",
            "WARN runs: careful",
            "WARN runs: careful",
            "LIMIT runs: the agent has reached its usage limit",
            "WARN over: careful",
            "WARN stuck: it does not end",
            "PARK freed: the check does not end",
            "WARN the follower is broken: why",
            "MARK over: set to done by a person",
            "MARK stuck: set to done by a person",
            "ERROR over: it crashed later",
            "ERROR gone: it crashed",
            "ERROR starting goals crashed: x",
            "WARN little disk space is left: 1 GB",
            "VERDICT ignored: v.json (why)",
            "WARN a text without a colon",
        ]
        .map(String::from),
    );
    add_to_log(&stage, DAYS, &entries);
    let expected = [
        "left_out -",
        "gate card",
        "gate fixed",
        "gate asked",
        "gate repair",
        "gate moves",
        // Others have the next move there, so it does not wait for a person.
        "next moves",
        "errand_failed card",
        "errand_failed asked",
        "reply fixed",
        "errand_failed repair",
        "watch watched",
        "watch watched",
        "kept kept",
        "warning runs",
        "warning stuck",
        "park freed",
        "error over",
        "error -",
        "verdict_ignored -",
        "warning a text without a colon",
    ];
    let told = events(&stage);
    assert_eq!(kinds(&told), expected);
    assert_eq!(told[6].2["text"], "you: look");
    let reply = told[9].2["text"].as_str().unwrap();
    assert!(reply.ends_with(" ask fixed"), "{reply}");
    assert_eq!(told[11].2["text"], "pr: look");
    assert_eq!(told[12].2["text"], "pr asks again for k1");
    assert_eq!(told[13].2["text"], "two");
    assert_eq!(kinds(&events(&stage)), ["timeout -"]);
}

/// No watcher says this, so it also holds for a gate that has none.
#[test]
fn that_a_directory_is_gone_is_told_after_a_long_gap() {
    let gate = |id: &str, watch: Value| {
        json!({"id": id, "prompt": "x", "status": "gate", "gate_since": 3,
            "steps": [{"name": "look", "type": "gate", "watch": watch}],
            "watching": {"its directory": {"note": "there is no /w"}}})
    };
    let stage = known(&json!([gate("a", json!(["ci"])), gate("b", json!([]))]));
    let mut entries = dones(21);
    entries.extend(["a", "b"].map(|id| format!("WATCH {id}: its directory: there is no /w")));
    add_to_log(&stage, DAYS, &entries);
    let expected = ["left_out -", "gate a", "gate b", "watch a", "watch b"];
    assert_eq!(kinds(&events(&stage)), expected);
}

#[test]
fn a_long_gap_does_not_hide_that_no_daemon_runs() {
    let run = |entries: &[&str]| {
        let stage = known(&json!([]));
        // The call before has told that there is none.
        let file = stage.home().join("wait.json");
        let mut position: Value = serde_json::from_str(&read(&file)).unwrap();
        position["gone_since"] = json!(now() - DAYS);
        position["told_gone"] = json!(true);
        write(&file, &position.to_string());
        let mut all: Vec<String> = entries.iter().map(|entry| entry.to_string()).collect();
        all.extend(dones(21));
        add_to_log(&stage, DAYS, &all);
        [kinds(&events(&stage)), kinds(&events(&stage))]
    };
    let left_out = ["left_out -"];
    // It has ended by itself, which says enough.
    let finished = [
        "RUN started (x)",
        "RUN finished: one",
        "RUN started (x)",
        "RUN finished: two",
    ];
    assert_eq!(
        run(&finished),
        [&["left_out -", "run_finished -"][..], &["timeout -"]]
    );
    assert_eq!(run(&[]), [left_out, ["no_daemon -"]]);
    // This one was stopped, and only the time since this call counts.
    let stopped = [
        "RUN finished: one",
        "RUN started (x)",
        "RUN stopped: told to end",
    ];
    assert_eq!(run(&stopped), [left_out, ["timeout -"]]);
}

/// An update is told even if it comes with a long gap, also from a pefleet that did not know about gaps.
#[test]
fn an_update_is_told_after_a_long_gap_too() {
    let stage = known(&json!([]));
    let file = stage.home().join("wait.json");
    let mut position: Value = serde_json::from_str(&read(&file)).unwrap();
    position["version"] = json!("0.1.2");
    write(&file, &position.to_string());
    add_to_log(&stage, DAYS, &dones(21));
    assert_eq!(kinds(&events(&stage)), ["updated -", "left_out -"]);
}

/// What the same session has decided itself is not told, but it shows what is over.
#[test]
fn after_a_long_gap_the_own_end_of_a_goal_counts() {
    let stage = known(&json!([{"id": "a", "prompt": "x", "status": "done"}]));
    let mut entries = dones(21);
    entries.extend(["WARN a: careful", "DONE a", "COMMAND from claude:me"].map(String::from));
    add_to_log(&stage, DAYS, &entries);
    let mut command = stage.command(common::executable(), "herdr");
    command.args(["wait", "--timeout-min", "0"]);
    command.env("CLAUDE_CODE_SESSION_ID", "me");
    let told = common::outcome(&stage, command, "").out;
    assert_eq!(told.lines().count(), 1, "{told}");
    assert!(told.contains(" left_out: 22 events since "), "{told}");
}

#[test]
fn update_advice_follows_the_calling_session() {
    for (caller, other, plugin) in [
        (true, false, false),
        (true, true, true),
        (false, false, false),
    ] {
        let stage = Stage::new();
        put(&stage, &json!([]));
        wait(&stage, &[]);
        let file = stage.home().join("wait.json");
        let mut position: Value = serde_json::from_str(&read(&file)).unwrap();
        position["version"] = json!("0.1.2");
        write(&file, &position.to_string());
        let mut cmd = stage.command(executable(), "herdr");
        if caller {
            cmd.env("CODEX_THREAD_ID", "mine");
        } else {
            cmd.env("PEFLEET_ORCHESTRATE_KIND", "codex");
        }
        if other {
            cmd.env("CLAUDE_CODE_SESSION_ID", "outer");
        }
        cmd.args(["wait", "--timeout-min", "0"]);
        let text = outcome(&stage, cmd, "").out;
        assert!(text.contains("git pull --ff-only"), "{text}");
        assert!(
            text.contains("pefleet@pefleet")
                && text.contains("codex plugin marketplace upgrade pefleet"),
            "{text}"
        );
        assert_eq!(text.contains("claude plugin"), plugin, "{text}");
    }
}
