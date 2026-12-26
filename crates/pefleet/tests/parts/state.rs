//! What `pefleet state` says. The object is built for a fixed time here, so that the last hour is always the same.

use crate::common;

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, UNIX_EPOCH};

use common::{DAY, Session, Stage, expect, now, put, read, run, write};
use pefleet::history;
use pefleet::settings::Settings;
use pefleet::state::{self, Ask, Sessions};
use pefleet_kernel::Queue;
use pefleet_kernel::past::Past;
use serde_json::{Value, json};

const NOW: i64 = DAY + 10_000;

fn steps() -> Value {
    json!([
        {"name": "impl", "prompt": "x"},
        {"name": "suite", "prompt": "x", "resources": ["suite"]},
        {"name": "review", "type": "gate", "note": "read the diff", "watch": ["w/x"]},
        {"name": "land", "prompt": "x", "resources": ["suite", "land"]}
    ])
}

/// A goal with a record of its time. `at` is when it came to where it is.
fn goal(id: &str, status: &str, step: usize, place: Option<(&str, i64)>, more: Value) -> Value {
    let mut goal =
        json!({"id": id, "prompt": "PROMPT", "status": status, "step": step, "steps": steps()});
    if let Some((state, at)) = place {
        let name = steps()[step]["name"].clone();
        goal["times"] = json!({"since": DAY, "at": at, "step": name, "state": state, "steps": {}});
    }
    let keys = goal.as_object_mut().unwrap();
    keys.extend(more.as_object().unwrap().clone());
    goal
}

fn object(settings: &Settings, goals: &Value, past: &Past, ask: &Ask) -> Value {
    let queue = Queue::from_json(json!({"focus": ["fixes", "inbox"], "goals": goals})).unwrap();
    let sessions = &mut Sessions::default();
    state::object(settings, Ok(&queue), past, Some(42), sessions, NOW, ask)
}

fn ask(span: i64, texts: bool) -> Ask {
    Ask { span, texts }
}

fn find<'a>(object: &'a Value, id: &str) -> &'a Value {
    let goals = object["goals"].as_array().unwrap();
    goals.iter().find(|goal| goal["goal"] == id).unwrap()
}

/// A line of the history about a goal
fn moved(
    at: i64,
    event: &str,
    id: &str,
    was: Option<(&str, i64)>,
    to: (&str, usize, Option<&str>),
) -> Value {
    let (step, index, state) = to;
    json!({"at": at, "event": event, "goal": id, "was": was.map(|was| was.0), "since": was.map(|was| was.1),
        "step": step, "index": index, "of": 4, "gate": step == "review", "resources": [], "state": state})
}

/// All kinds of goals, with the history that led there
fn scene(stage: &Stage) -> (Value, Past) {
    let dir = |id: &str| stage.dir.join(id).display().to_string();
    let session = |id: &str| stage.dir.join(format!("{id}.jsonl"));
    let of_worker = |id: &str, started: i64| {
        json!({"cwd": dir(id), "token": "0a1b", "started_at": started, "transcript": session(id).display().to_string(),
            "transcript_token": "0a1b", "branch": format!("pefleet/{id}"), "worktree": dir(id), "workdir": dir(id),
            "target": "main", "pane": "p1", "workspace": "w1"})
    };
    let with = |id: &str, started: i64, more: Value| {
        let mut all = of_worker(id, started);
        all.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        all
    };
    let work = Session::new(9000, "0a1b")
        .calls(9100, "t0", "Read", json!({"file_path": "SECRET old"}))
        .calls(
            9900,
            "t1",
            "Agent",
            json!({"description": "SECRET agent", "prompt": "PROMPT"}),
        )
        .calls(9950, "t2", "Bash", json!({"command": "SECRET command"}))
        .answers(9970, "t2", json!({"stdout": "OUTPUT"}))
        .says(9988, "MESSAGE");
    write(&session("busy"), &work.text());
    write(
        &stage.dir.join("busy/subagents/agent-1.jsonl"),
        &Session::new(9991, "0a1b").text(),
    );
    // One that has stopped since still counts for the pulse. Older ones are not even read.
    for (id, changed) in [("stopped", 9000), ("long-ago", 6000)] {
        write(&session(id), &Session::new(8995, "0a1b").text());
        let file = fs::File::options().append(true).open(session(id)).unwrap();
        let time = UNIX_EPOCH + Duration::from_secs((DAY + changed) as u64);
        file.set_modified(time).unwrap();
    }
    let goals = json!([
        goal(
            "long-ago",
            "done",
            3,
            None,
            json!({"done_at": DAY - 80_000, "transcript": session("long-ago").display().to_string()})
        ),
        goal(
            "busy",
            "running",
            3,
            Some(("working", DAY + 9850)),
            with("busy", DAY + 9850, json!({}))
        ),
        goal(
            "stopped",
            "gate",
            2,
            Some(("gate", DAY + 9000)),
            with(
                "stopped",
                DAY + 8000,
                json!({
            "gate_since": DAY + 9000, "reached": {"review": {"at": DAY + 9000, "commit": "abc"}},
            "warnings": [{"step": "impl", "check": "a/b"}], "watching": {"w/x": {"note": "cannot tell"}}})
            )
        ),
        goal(
            "errand",
            "gate",
            2,
            Some(("errand", DAY + 9500)),
            with(
                "errand",
                DAY + 9500,
                json!({"gate_since": DAY + 9000,
            "errand": {"key": "k", "watcher": "w/x", "text": "PROMPT", "at": DAY + 9500, "sent_at": DAY + 9501}})
            )
        ),
        goal(
            "parked",
            "park",
            0,
            Some(("parked", DAY + 9200)),
            json!({"parked_at": DAY + 9200, "park_reason": "why", "done_ready_at": DAY + 9300})
        ),
        goal(
            "watched",
            "done",
            3,
            None,
            json!({"done_at": DAY + 9100, "workdir": "/", "watching": {"w/x": {"note": "look"}}})
        ),
        goal(
            "next",
            "waiting",
            3,
            Some(("waiting", DAY + 9100)),
            json!({"theme": "inbox"})
        ),
        goal(
            "after",
            "pending",
            0,
            None,
            json!({"after": ["stopped", "next@land"], "passed": 3, "theme": "docs"})
        ),
    ]);
    let lines = [
        moved(
            DAY + 100,
            "done",
            "gone",
            Some(("land/working", 50)),
            ("land", 3, None),
        ),
        moved(DAY + 200, "remove", "gone", None, ("land", 3, None)),
        history::run(DAY + 8000, 42, "0.7.0", 1, &BTreeMap::new(), false),
        moved(
            DAY + 8000,
            "launch",
            "stopped",
            None,
            ("impl", 0, Some("starting")),
        ),
        moved(
            DAY + 8005,
            "start",
            "stopped",
            Some(("impl/starting", DAY + 8000)),
            ("impl", 0, Some("working")),
        ),
        moved(
            DAY + 9000,
            "arrive",
            "stopped",
            Some(("impl/working", DAY + 8005)),
            ("review", 2, Some("gate")),
        ),
        // An older pefleet has moved it since.
        moved(
            DAY + 9000,
            "start",
            "next",
            None,
            ("impl", 0, Some("working")),
        ),
    ];
    history::append(&stage.home(), &lines).unwrap();
    (goals, history::since(&stage.home(), 0).unwrap())
}

#[test]
fn the_object_is_this_one() {
    let stage = Stage::new();
    fs::create_dir(stage.home()).unwrap();
    let settings = stage.settings(&[("PEFLEET_MAX_PARALLEL", "5")]);
    let (goals, past) = scene(&stage);
    let mut found = object(&settings, &goals, &past, &ask(3 * 3600, false));
    // Curves are too long to read. The records are at 8995, 9000, 9100, 9900, 9950, 9970, 9988 and 9991.
    let filled = |counts: &Value| {
        let counts = counts.as_array().unwrap().iter().zip(0..);
        let counts: Vec<String> = counts
            .filter(|(count, _)| **count != 0)
            .map(|(count, place)| format!("{place}: {count}"))
            .collect();
        counts.join(", ")
    };
    let pulse = found["pulse"]["counts"].take();
    assert_eq!(pulse.as_array().unwrap().len(), 720);
    assert_eq!(
        filled(&pulse),
        "518: 1, 519: 1, 539: 1, 699: 1, 709: 1, 713: 1, 716: 1, 717: 1"
    );
    let busy = &mut found["goals"][1]["activity"];
    assert_eq!(busy.as_array().unwrap().len(), 60);
    assert_eq!(filled(&busy.take()), "43: 1, 44: 1, 58: 2, 59: 3");

    // A line for each thing that a person would want to compare
    let mut text = String::new();
    for (key, value) in found.as_object().unwrap() {
        match value.as_array() {
            Some(all) if all.iter().any(Value::is_object) => {
                text += &format!("{key}:\n");
                for one in all {
                    text += &format!("  {one}\n");
                }
            }
            _ => text += &format!("{key}: {value}\n"),
        }
    }
    let project = stage.dir.file_name().unwrap().to_str().unwrap();
    let text = text.replace(&*stage.dir.to_string_lossy(), "DIR");
    expect("state.txt", &text.replace(project, "PROJECT"));
}

#[test]
fn the_span_is_only_about_the_past() {
    let stage = Stage::new();
    fs::create_dir(stage.home()).unwrap();
    let settings = stage.settings(&[]);
    let (goals, past) = scene(&stage);
    let short = object(&settings, &goals, &past, &ask(900, false));
    let long = object(&settings, &goals, &past, &ask(7 * 86_400, false));
    let count = |object: &Value| object["trace"].as_array().unwrap().len();
    // The goals that are under way, and what has ended at 9000
    assert_eq!((count(&short), count(&long)), (5, 7));
    for (key, value) in short.as_object().unwrap() {
        let same = !["trace", "done", "span"].contains(&key.as_str());
        assert_eq!(*value == long[key], same, "{key}");
    }
    // At least the last day
    let before = json!({"goal": "long-ago", "at": DAY - 80_000});
    let has = |object: &Value| object["done"].as_array().unwrap().contains(&before);
    assert_eq!((has(&short), has(&long)), (false, true));
}

#[test]
fn a_check_that_does_not_end_needs_a_person() {
    let stage = Stage::new();
    let settings = stage.settings(&[]);
    let check = json!({"phase": "running", "index": 0, "name": "c/a", "since": 1, "token": "t1", "run": "r1",
        "started_at": 1, "holds": ["suite"], "stuck": true, "cancelled": true});
    let goals = json!([goal(
        "a",
        "done",
        3,
        None,
        json!({"done_at": DAY, "check_run": check})
    )]);
    let found = object(&settings, &goals, &Past::default(), &Ask::default());
    let text = "the check c/a has lost its pefleet and does not end. End by hand whatever still uses check-runs/r1.lock";
    let expected = json!({"why": "check", "since": null, "text": text, "gate": null, "commit": null, "quick_decision": false, "paused_since": null, "broken": false});
    assert_eq!(find(&found, "a")["needs_person"], expected);
    assert_eq!(find(&found, "a")["holds"], json!(["suite"]));
}

#[test]
fn a_watcher_that_only_failed_has_found_nothing() {
    let stage = Stage::new();
    let settings = stage.settings(&[]);
    for (watching, broken) in [
        (json!({"w/x": {"note": "n", "told": ["broken"]}}), true),
        (
            json!({"w/x": {"note": "n", "told": ["person", "broken"]}}),
            true,
        ),
        (
            json!({"w/x": {"note": "n", "told": ["broken", "person"]}}),
            false,
        ),
        (
            json!({"w/x": {"note": "n", "told": ["broken"], "request": "fix"}}),
            false,
        ),
        (
            json!({"w/x": {"note": "n", "told": ["broken"]}, "w/y": {"note": "its errand failed: x"}}),
            false,
        ),
    ] {
        let more = json!({"done_at": DAY, "workdir": "/", "watching": watching});
        let goals = json!([goal("a", "done", 3, None, more)]);
        let found = object(&settings, &goals, &Past::default(), &Ask::default());
        let needs = &find(&found, "a")["needs_person"];
        assert_eq!(needs["why"], "watch");
        assert_eq!(needs["broken"], broken, "{watching}");
    }
}

#[test]
fn a_worker_at_a_dialog_needs_a_person_also_on_an_errand() {
    let stage = Stage::new();
    let settings = stage.settings(&[]);
    let errand = json!({"key": "k", "watcher": "w/x", "text": "fix", "at": DAY, "sent_at": DAY});
    let dialog = json!({"why": "dialog", "since": DAY + 9, "gate": null, "commit": null,
        "quick_decision": false, "paused_since": null, "broken": false, "text": "the agent is waiting for an approval or an answer"});
    for (status, step, more) in [
        ("running", 0, json!({})),
        ("gate", 2, json!({"gate_since": DAY, "errand": errand})),
        (
            "done",
            3,
            json!({"done_at": DAY, "errand": errand, "watching": {"w/x": {"note": "look"}}}),
        ),
    ] {
        let need = |more: Value| {
            let goals = json!([goal("a", status, step, None, more)]);
            let found = object(&settings, &goals, &Past::default(), &Ask::default());
            find(&found, "a")["needs_person"].clone()
        };
        assert_eq!(need(more.clone()), Value::Null, "{status}");
        let mut asks = more;
        asks["dialog_since"] = json!(DAY + 9);
        assert_eq!(need(asks), dialog, "{status}");
    }
}

#[test]
fn a_gate_needs_a_person_only_if_its_conditions_leave_it_to_one() {
    let stage = Stage::new();
    let settings = stage.settings(&[]);
    let need = |conditions: Value| {
        let more = json!({"gate_since": DAY, "conditions": conditions});
        let goals = json!([goal("a", "gate", 2, None, more)]);
        let found = object(&settings, &goals, &Past::default(), &Ask::default());
        find(&found, "a")["needs_person"].clone()
    };
    let asking = need(json!({"gate": "review", "since": DAY, "state": "due"}));
    assert_eq!(asking, Value::Null);
    let left = json!({"gate": "review", "since": DAY, "state": "person", "name": "gate/x", "why": "too large"});
    assert_eq!(need(left)["text"], "read the diff; gate/x: too large");
}

#[test]
fn a_goal_that_is_back_at_its_gate_says_what_to_look_at() {
    let stage = Stage::new();
    let settings = stage.settings(&[]);
    let why = "look again (c/land): it has changed";
    let more = json!({"gate_since": DAY, "conditions": {"gate": "review", "since": DAY, "state": "person", "why": why},
        "look": {"check": "c/land", "text": "it has changed", "commit": "abc", "at": 5}});
    let goals = json!([goal("a", "gate", 2, None, more)]);
    let found = object(&settings, &goals, &Past::default(), &Ask::default());
    let text = &find(&found, "a")["needs_person"]["text"];
    assert_eq!(*text, format!("{why}; read the diff"));
}

#[test]
fn transcripts_are_not_read_if_they_must_not() {
    let stage = Stage::new();
    fs::create_dir(stage.home()).unwrap();
    let (goals, past) = scene(&stage);
    let settings = stage.settings(&[("PEFLEET_TRANSCRIPT", "0")]);
    let found = object(&settings, &goals, &past, &ask(3600, true));
    let counts = found["pulse"]["counts"].as_array().unwrap();
    assert!(counts.iter().all(|count| *count == 0));
    let wire = found["wire"].as_array().unwrap();
    assert!(wire.iter().all(|event| event["event"] != "tool"));
}

#[test]
fn a_goal_that_starts_anew_is_not_done() {
    let stage = Stage::new();
    let settings = stage.settings(&[]);
    let lines = [
        moved(DAY + 100, "done", "a", None, ("land", 3, None)),
        moved(DAY + 200, "reset", "a", None, ("impl", 0, None)),
        moved(DAY + 300, "done", "b", None, ("land", 3, None)),
    ];
    let home = common::Temp::new();
    history::append(&home, &lines).unwrap();
    let past = history::since(&home, 0).unwrap();
    let goals = json!([
        goal("a", "pending", 0, None, json!({})),
        goal("b", "done", 3, None, json!({"done_at": DAY + 300}))
    ]);
    let found = object(&settings, &goals, &past, &Ask::default());
    assert_eq!(found["done"], json!([{"goal": "b", "at": DAY + 300}]));
}

#[test]
fn the_limit_is_that_of_the_daemon_that_runs() {
    let stage = Stage::new();
    let settings = stage.settings(&[("PEFLEET_MAX_PARALLEL", "5")]);
    let home = common::Temp::new();
    let lines = [
        history::run(DAY, 42, "0.6.1", 9, &BTreeMap::new(), false),
        history::stop(DAY + 1, 42),
        history::run(DAY + 2, 42, "0.7.0", 0, &BTreeMap::new(), false),
    ];
    let goals = json!([goal("a", "pending", 0, None, json!({}))]);
    let with = |lines: &[Value]| {
        history::append(&home, lines).unwrap();
        let past = history::since(&home, 0).unwrap();
        let found = object(&settings, &goals, &past, &Ask::default());
        let waits = find(&found, "a")["waits_for"].as_array().unwrap().len();
        (
            found["daemon"].clone(),
            found["slots"]["limit"].clone(),
            waits,
        )
    };
    // One from before the history
    let unknown = json!({"pid": 42, "version": null, "since": null});
    assert_eq!(with(&lines[..2]), (unknown, json!(5), 0));
    let known = json!({"pid": 42, "version": "0.7.0", "since": DAY + 2});
    assert_eq!(with(&lines[2..]), (known, json!(0), 1));
}

/// What an object with the goals says at a time, and whether it is the same as if everything had been read anew
fn look(settings: &Settings, goals: &Value, sessions: &mut Sessions, now: i64) -> Value {
    let queue = Queue::from_json(json!({"goals": goals})).unwrap();
    let with = |sessions: &mut Sessions| {
        let past = &Past::default();
        state::object(
            settings,
            Ok(&queue),
            past,
            None,
            sessions,
            now,
            &ask(3600, true),
        )
    };
    let found = with(sessions);
    assert_eq!(found, with(&mut Sessions::default()), "at {now}");
    found
}

#[test]
fn a_later_look_knows_what_an_earlier_one_has_read() {
    let stage = Stage::new();
    let settings = stage.settings(&[]);
    let file = stage.dir.join("s.jsonl");
    let goals = |started: i64| {
        let more = json!({"token": "0a1b", "started_at": DAY + started, "pane": "p",
            "transcript": file.display().to_string(), "transcript_token": "0a1b"});
        json!([goal(
            "a",
            "running",
            0,
            Some(("working", DAY + started)),
            more
        )])
    };
    let mut sessions = Sessions::default();
    let mut tool = |goals: &Value, now| {
        let found = look(&settings, goals, &mut sessions, now);
        let doing = &find(&found, "a")["doing"];
        (doing["tool"].clone(), doing["open"].clone())
    };
    let command = || json!({"command": "make"});
    let session = Session::new(5000, "0a1b").calls(5001, "t1", "Bash", command());
    write(&file, &session.text());
    assert_eq!(tool(&goals(5000), NOW), (json!("bash"), json!(true)));
    // The result of a call that was read before
    let session = session.answers(9000, "t1", json!({}));
    write(&file, &session.text());
    assert_eq!(tool(&goals(5000), NOW + 1), (json!("bash"), json!(false)));
    let agent = Session::new(9100, "0a1b").calls(9101, "t2", "Grep", command());
    write(&stage.dir.join("s/subagents/agent-1.jsonl"), &agent.text());
    assert_eq!(tool(&goals(5000), NOW + 2), (json!("grep"), json!(true)));
    // Another request in the same session
    assert_eq!(tool(&goals(9500), NOW + 3), (Value::Null, Value::Null));
    // Another file with the same name, which is shorter
    let other = Session::new(9600, "0a1b").calls(9601, "t3", "Read", command());
    write(&file, &other.text());
    assert_eq!(tool(&goals(9500), NOW + 4), (json!("read"), json!(true)));
    // Much later, what is old is gone from the last hour.
    assert_eq!(tool(&goals(9500), NOW + 9000), (json!("read"), json!(true)));
}

#[test]
fn a_transcript_that_is_not_there_is_not_searched_for_all_the_time() {
    let stage = Stage::new();
    let settings = stage.settings(&[]);
    let more = json!({"token": "0a1b", "started_at": DAY + 9000, "pane": "p", "workdir": "/w"});
    let goals = json!([goal("a", "running", 0, Some(("working", DAY + 9000)), more)]);
    let queue = Queue::from_json(json!({"goals": goals})).unwrap();
    let mut sessions = Sessions::default();
    let mut record_at = |now| {
        let past = &Past::default();
        let found = state::object(
            &settings,
            Ok(&queue),
            past,
            None,
            &mut sessions,
            now,
            &Ask::default(),
        );
        find(&found, "a")["record_at"].clone()
    };
    assert_eq!(record_at(NOW), Value::Null);
    let file = stage.dir.join("projects/-w/s.jsonl");
    write(&file, &Session::new(9001, "0a1b").text());
    assert_eq!(record_at(NOW + 4), Value::Null);
    assert_eq!(record_at(NOW + 5), DAY + 9001);
    // Once it is known, every look sees what is new.
    write(&file, &Session::new(9001, "0a1b").says(9002, "x").text());
    assert_eq!(record_at(NOW + 6), DAY + 9002);
}

#[test]
fn a_record_stays_in_its_part_while_time_goes_on() {
    let stage = Stage::new();
    fs::create_dir(stage.home()).unwrap();
    let settings = stage.settings(&[]);
    let (goals, _) = scene(&stage);
    let counts = |now| {
        let found = look(&settings, &goals, &mut Sessions::default(), now);
        found["pulse"]["counts"].as_array().unwrap().clone()
    };
    let first = counts(NOW);
    assert_eq!(counts(NOW + 4), first);
    assert_eq!(counts(NOW + 5)[..719], first[1..]);
}

#[test]
fn a_queue_that_could_not_be_read_is_read_again_although_it_is_the_same() {
    let stage = Stage::new();
    put(&stage, &json!([goal("a", "pending", 0, None, json!({}))]));
    let mut watcher = state::Watcher::new(stage.settings(&[]), false);
    let allow = |mode| {
        fs::set_permissions(stage.queue(), fs::Permissions::from_mode(mode)).unwrap();
    };
    allow(0o000);
    if fs::read(stage.queue()).is_ok() {
        return; // Nothing is forbidden to root.
    }
    assert_ne!(watcher.look(3600)["queue"]["problem"], Value::Null);
    allow(0o644);
    let found = watcher.look(3600);
    assert_eq!(found["queue"]["problem"], Value::Null);
    assert_eq!(find(&found, "a")["status"], "pending");
}

// --- The command ------------------------------------------------------------------

/// `run` replaces the present time, which is in a few places, with a word.
fn parsed(out: &str) -> Value {
    serde_json::from_str(&out.replace(":NOW", ":0")).expect(out)
}

#[test]
fn texts_of_workers_come_only_if_asked_for() {
    let stage = Stage::outside();
    let dir = stage.dir.join("work");
    fs::create_dir(&dir).unwrap();
    let started = now() - 600;
    let secret = |key: &str| json!({key: "SECRET"});
    let session = Session::new(1, "0a1b")
        .calls(2, "t1", "Bash", secret("command"))
        .calls(
            3,
            "t2",
            "Bash",
            json!({"command": "SECRET", "description": "SECRET"}),
        )
        .calls(4, "t3", "Read", secret("file_path"))
        .calls(5, "t4", "Grep", secret("pattern"))
        .answers(6, "t4", json!({"stdout": "SECRET"}))
        .says(7, "SECRET");
    // The same a moment ago
    let records = session.0.iter().zip(0..).map(|(record, n)| {
        let mut record = record.clone();
        record["timestamp"] = json!(common::utc(started + 1 + n));
        format!("{record}\n")
    });
    let half = r#"{"type":"assistant","message":{"content":"SECRET"#;
    let name = dir
        .to_str()
        .unwrap()
        .replace(|c: char| !c.is_ascii_alphanumeric(), "-");
    let file = stage.dir.join("projects").join(name).join("s.jsonl");
    write(&file, &(records.collect::<String>() + half));
    put(
        &stage,
        &json!([{"id": "a", "prompt": "PROMPT", "status": "running", "cwd": dir, "token": "0a1b", "started_at": started, "pane": "p"}]),
    );
    // Somebody else is writing. Looking does not wait for that.
    write(
        &stage.home().join("queue.json.lock/pid"),
        &format!("{}\n", std::process::id()),
    );
    let before = read(&stage.queue());

    let found = run(&stage, "herdr", &["state"], "");
    assert_eq!((found.code, &*found.err), (Some(0), ""));
    assert!(!found.out.contains("SECRET"), "{}", found.out);
    assert_eq!(found.out.lines().count(), 1);
    let object = parsed(&found.out);
    let doing = &object["goals"][0]["doing"];
    assert_eq!(
        (&doing["tool"], &doing["open"], &doing["text"]),
        (&json!("read"), &json!(true), &Value::Null)
    );
    assert_eq!(object["wire"].as_array().unwrap().len(), 4);

    for (all, work) in [(true, false), (true, true), (false, false), (false, true)] {
        use std::io::{BufRead, BufReader};
        use std::process::Stdio;
        let mut command = stage.command(common::executable(), "herdr");
        command.args(["state", "--stream"]);
        if all {
            command.arg("--all");
        }
        if work {
            command.arg("--work");
        }
        let mut child = common::Started(command.stdout(Stdio::piped()).spawn().unwrap());
        let mut lines = BufReader::new(child.0.stdout.take().unwrap()).lines();
        if all {
            assert_eq!(parsed(&lines.next().unwrap().unwrap())["stream"], "queues");
        }
        let line = lines.next().unwrap().unwrap();
        drop(lines);
        assert!(child.wait().unwrap().success());
        assert_eq!(parsed(&line)["span"], 10800);
        assert_eq!(line.contains("SECRET"), work);
        assert!(!line.contains("PROMPT"));
        assert_eq!(
            parsed(&line)["queue"]["sandbox"],
            object["queue"]["sandbox"]
        );
    }

    let found = run(&stage, "herdr", &["state", "--work"], "");
    let object = parsed(&found.out);
    assert_eq!(object["goals"][0]["doing"]["text"], "SECRET");
    assert!(
        object["wire"]
            .as_array()
            .unwrap()
            .iter()
            .all(|event| event["text"] == "SECRET")
    );
    assert!(!found.out.contains("PROMPT"));

    assert_eq!(read(&stage.queue()), before);
    assert_eq!(
        fs::read_dir(stage.home()).unwrap().count(),
        2,
        "it writes nothing"
    );
}

#[test]
fn no_terminal_is_asked() {
    let stage = Stage::outside();
    // `list` asks for the worker of this one.
    let more = json!({"workdir": "/w", "watching": {"w/x": {"note": "look"}}, "gate_since": 1,
        "pane": "%1", "workspace": "srv:pf-a:l1"});
    put(
        &stage,
        &json!([goal("a", "gate", 2, Some(("gate", 1)), more)]),
    );
    let asked = || {
        fs::read_dir(&stage.stub)
            .unwrap()
            .filter(|entry| entry.as_ref().unwrap().file_name() != "bin")
            .count()
    };
    assert_eq!(run(&stage, "herdr", &["state"], "").code, Some(0));
    // Also not for the command that shows its worker
    let found = run(&stage, "tmux", &["state"], "");
    assert!(found.out.contains("'=pf-a'"), "{}", found.out);
    assert_eq!(asked(), 0);
    run(&stage, "herdr", &["list"], "");
    assert!(asked() > 0, "this test sees nothing");
}

#[test]
fn a_queue_that_cannot_be_read_is_a_state_too() {
    let stage = Stage::new();
    let look = || {
        let found = run(&stage, "herdr", &["state"], "");
        let object = parsed(&found.out);
        let problem = object["queue"]["problem"].as_str().unwrap().to_string();
        assert_eq!(
            (found.code, found.err),
            (Some(1), format!("pefleet: {problem}\n"))
        );
        assert_eq!(
            (&object["goals"], &object["slots"]["taken"]),
            (&json!([]), &Value::Null)
        );
        problem
    };
    assert!(look().starts_with("no queue at DIR/home/queue.json"));
    write(&stage.queue(), "{\"goals\": [{\"id\": \"SECRET\"");
    let problem = look();
    assert!(
        problem.starts_with("cannot read queue.json: ") && !problem.contains("SECRET"),
        "{problem}"
    );
}

/// The workers go on, so somebody may want to see their goals. `list` shows them too.
#[test]
fn a_damaged_queue_has_a_problem_and_its_goals() {
    let stage = Stage::new();
    let a =
        json!({"id": "a", "prompt": "x", "status": "running", "token": "t1", "timeout_min": "1h"});
    let twin = json!({"id": "b", "prompt": "x", "status": "pending"});
    for (goals, why) in [
        (
            json!([a, twin]),
            "cannot read queue.json: a: timeout_min: not a number",
        ),
        (json!([twin, twin]), "duplicate ID: b"),
    ] {
        put(&stage, &goals);
        let found = run(&stage, "herdr", &["state"], "");
        let object = parsed(&found.out);
        assert_eq!(found.code, Some(0));
        assert_eq!(object["queue"]["problem"], why);
        assert_eq!(object["goals"].as_array().unwrap().len(), 2);
        assert!(object["slots"]["taken"].is_number());

        let found = run(&stage, "herdr", &["list"], "");
        assert_eq!(found.code, Some(0));
        assert_eq!(found.out.lines().count(), 3, "{}", found.out);
        let said =
            format!("{why}. No goal goes on until that is repaired in DIR/home/queue.json\n");
        assert_eq!(found.err, said);
    }
}

#[test]
fn wrong_arguments_are_explained() {
    let stage = Stage::new();
    put(&stage, &json!([]));
    let usage = "usage: state [--span 3h] [--work] [--all] [--stream]";
    let span = "--span has to be a time such as 30m, 3h or 7d";
    for (words, why) in [
        (&["state", "a"][..], usage),
        (&["state", "--every"], usage),
        (&["state", "--stream", "--no-text"], usage),
        (&["state", "--html", "--work"], usage),
        (&["state", "--all", "--html"], usage),
        (&["state", "--span", "3"], span),
        (&["state", "--span", "0h"], span),
        (&["state", "--span", "é"], span),
        (&["state", "--span", "-3h"], span),
    ] {
        let found = run(&stage, "herdr", words, "");
        assert_eq!(
            (found.code, found.out, found.err),
            (Some(1), String::new(), format!("pefleet: {why}\n"))
        );
    }
    for (typed, seconds) in [("30m", 1800), ("3h", 10_800), ("7d", 604_800)] {
        let found = run(&stage, "herdr", &["state", "--span", typed], "");
        let object = parsed(&found.out);
        assert_eq!(object["span"], seconds);
    }
}

#[test]
fn a_person_can_type_what_lets_a_goal_go_on() {
    let stage = Stage::new();
    let settings = stage.settings(&[("PEFLEET_BACKEND", "tmux")]);
    let goals = json!([
        goal(
            "gate",
            "gate",
            2,
            None,
            json!({"pane": "%1", "workspace": "srv:pf-gate:l1", "worktree": "/w t", "branch": "b"})
        ),
        goal(
            "parked",
            "park",
            0,
            None,
            json!({"parked_at": 1, "target": "main", "branch": "b"})
        ),
        goal(
            "checked",
            "park",
            0,
            None,
            json!({"parked_at": 1, "check_run": {"name": "a/b", "run": "r"}})
        ),
        goal(
            "busy",
            "running",
            0,
            None,
            json!({"target": "main", "branch": "b", "worktree": "/w"})
        ),
    ]);
    let found = object(&settings, &goals, &Past::default(), &ask(60, false));
    let commands = |id: &str| find(&found, id)["commands"].clone();
    let typed = |words: &str| json!([settings.command(words)]);
    assert_eq!(commands("gate"), typed("approve gate"));
    assert_eq!(commands("parked"), typed("continue parked"));
    assert_eq!(commands("checked"), json!([]), "the check is not over");
    assert_eq!(commands("busy"), json!([]));
    // Nobody knows where the work of the first one goes, and the second one has no worktree.
    assert_eq!(find(&found, "gate")["diff"], Value::Null);
    assert_eq!(find(&found, "parked")["diff"], Value::Null);
    assert_eq!(
        find(&found, "busy")["diff"],
        json!(["git", "-C", "/w", "diff", "main...b"])
    );

    // A gate does not wait for the end of a check that nobody needs any more. If parked goals do not keep their
    // resources, `continue` works only while nobody else has them.
    let settings = stage.settings(&[("PEFLEET_PARK_HOLDS", "0")]);
    let check = json!({"name": "a/b", "run": "r", "cancelled": true});
    let goals = json!([
        goal("gate", "gate", 2, None, json!({"check_run": check})),
        goal("parked", "park", 1, None, json!({"parked_at": 1})),
        goal(
            "ready",
            "park",
            1,
            None,
            json!({"parked_at": 1, "done_ready_at": 2})
        ),
        goal("busy", "running", 1, None, json!({})),
    ]);
    let found_2 = object(&settings, &goals, &Past::default(), &ask(60, false));
    let commands = |id: &str| find(&found_2, id)["commands"].clone();
    assert_eq!(commands("gate"), json!([settings.command("approve gate")]));
    assert_eq!(commands("parked"), json!([]));
    assert_eq!(commands("ready"), json!([settings.command("accept ready")]));

    let look = find(&found, "gate")["worker"]["look"].as_str().unwrap();
    assert!(look.ends_with("attach -t '=pf-gate'"), "{look}");
}
