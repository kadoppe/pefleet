//! `pefleet wait`: what a person or an agent who looks after a queue hears of

mod codex;

use std::fs;
use std::thread::sleep;
use std::time::Duration;

use serde_json::{Value, json};

use crate::common::{now, read, write};
use crate::scene::{Scene, play_on_one_terminal};

/// Three rounds without a daemon are reported. For a test about something else, this is far away.
fn no_daemon_needed(s: &mut Scene) {
    s.set("PEFLEET_TICK_SECS", "60");
}

/// The lines with events in what `wait --json` has said. The others are for a person.
fn lines(said: &str) -> impl Iterator<Item = &str> {
    said.lines().filter(|line| line.starts_with('{'))
}

/// The events of what `wait --json` has said, each as `event goal`, or `event -` without a goal
fn events(said: &str) -> Vec<String> {
    let parse = |line: &str| serde_json::from_str::<Value>(line).unwrap();
    let event = |event: Value| {
        let goal = event["goal"].as_str().unwrap_or("-").to_string();
        format!("{} {goal}", event["event"].as_str().unwrap())
    };
    lines(said).map(parse).map(event).collect()
}

/// What is new now, without waiting for more, separated by commas
#[track_caller]
fn news(s: &Scene) -> String {
    events(&s.run("wait --json --timeout-min 0")).join(",")
}

/// As if the daemon had been gone for so many seconds more when the last call of `wait` ended. It fails if that call
/// saw a daemon.
#[track_caller]
fn gone_longer(s: &Scene, secs: i64) {
    let file = s.home().join("wait.json");
    let mut position: Value = serde_json::from_str(&read(&file)).unwrap();
    let Some(since) = position["gone_since"].as_i64() else {
        panic!("wait has not seen that the daemon is gone: {position}");
    };
    position["gone_since"] = json!(since - secs);
    write(&file, &position.to_string());
}

#[track_caller]
fn daemons_started(s: &Scene) -> usize {
    s.log().matches("RUN started").count()
}

/// Each event has the keys that are promised, a text, and the time when it happened, since `start`.
#[track_caller]
fn is_told_well(said: &str, start: i64) {
    let keys = ["at", "event", "goal", "quick_decision", "text"];
    for line in lines(said) {
        let event: Value = serde_json::from_str(line).unwrap();
        let mut found: Vec<&String> = event.as_object().unwrap().keys().collect();
        found.sort();
        assert_eq!(found, keys, "{event}");
        let at = event["at"].as_i64().unwrap();
        assert!((start..=now()).contains(&at), "{event}");
        assert_ne!(event["text"], "", "{event}");
    }
}

/// A goal with three steps: design, review (a gate), implementation
fn add_gated(s: &Scene, id: &str) {
    s.steps(&json!([
        {"name": "design", "prompt": "write a design note"},
        {"name": "review", "type": "gate", "note": "check the design"},
        {"name": "impl", "prompt": "implement it"},
    ]));
    s.run(&format!(
        "add {id} 'build the search feature' --steps-file steps.json"
    ));
}

/// The first call begins with what waits, and every later one tells what has happened since the one before. Waiting
/// changes nothing.
#[test]
fn wait_tells_what_happened_between_two_calls() {
    play_on_one_terminal(|s| {
        no_daemon_needed(s);
        add_gated(s, "a");
        s.run("add b B");
        s.behave("b", "human");
        s.run("add c C");
        let start = now();
        for _ in 0..3 {
            s.run("tick");
        }
        let all = ["a", "b", "c"].map(|id| s.status(id));
        assert_eq!(all, ["gate", "park", "done"]);

        let files = |s: &Scene| (read(&s.stage.queue()), s.log());
        let before = files(s);
        let said = s.run("wait --json --timeout-min 0");
        let mut first = events(&said);
        first.sort();
        assert_eq!(
            first,
            ["gate a", "park b"],
            "not all that has ever happened"
        );
        is_told_well(&said, start);
        assert_eq!(news(s), "timeout -", "nothing is told twice");
        assert!(
            files(s) == before,
            "waiting changes neither the queue nor the log"
        );
        let said = s.run("wait --timeout-min 0");
        assert!(said.contains("a (gate for "), "{said}");
        assert!(
            s.run("wait --timeout-min 0")
                .contains("no daemon is running")
        );

        // The goal is gone from the queue, so only the log still knows. A refused verdict has never been in the queue.
        // The window opens before the first event that is checked, wherever a second ends.
        let start = now();
        s.run("done b");
        s.run("rm b");
        s.verdict_file("v", "nonsense");
        s.run("tick");
        let said = s.run("wait --json --timeout-min 0");
        assert_eq!(events(&said), ["done b", "verdict_ignored -"]);
        // These come from the log.
        is_told_well(&said, start);
        s.refused("wait --timeout-min soon");
        s.refused("wait a");

        // What waits from now on, also if no round has brought it there
        s.repository();
        let place = s.existing_work("feature/x");
        s.steps(&json!([
            {"name": "design", "prompt": "DESIGN"},
            {"name": "review", "type": "gate"},
            {"name": "impl", "prompt": "IMPL"},
        ]));
        let adopt = "adopt x X --steps-file steps.json --branch feature/x --at review";
        s.run(&format!("{adopt} --worktree {place}"));
        assert_eq!(news(s), "gate x");

        // What tidying up has to keep
        s.set("PEFLEET_WATCH_SECS", "0");
        s.run("add k K");
        s.behave("k", "commit:k.txt");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("k"), "done", "{}", s.log());
        s.run("wait --timeout-min 0");
        s.git("merge -q --no-ff -m merge pefleet/k");
        write(&s.worktree("k").join("draft"), "x\n");
        s.run("tick");
        assert_eq!(news(s), "kept k");
    });
}

/// A start is nothing to act on, and the next round has something.
#[test]
fn wait_ends_when_something_happens_and_tells_everybody_who_waits() {
    play_on_one_terminal(|s| {
        no_daemon_needed(s);
        s.run("add a A");
        s.behave("a", "human");
        assert_eq!(news(s), "timeout -");
        let (mut first, said_first) = s.in_background_to("wait --json", "first");
        let (mut second, said_second) = s.in_background_to("wait --json", "second");
        s.run("tick");
        // Each looks once a second.
        sleep(Duration::from_secs(2));
        assert!(first.is_running(), "{}", read(&said_first));
        assert!(second.is_running(), "{}", read(&said_second));

        s.run("tick");
        assert_eq!((first.ends(), second.ends()), (Some(0), Some(0)));
        assert_eq!(events(&read(&said_first)), ["park a"]);
        assert_eq!(read(&said_first), read(&said_second));
        assert_eq!(news(s), "timeout -");
    });
}

#[test]
fn wait_loses_nothing_if_nobody_reads_it_or_the_log_is_new() {
    play_on_one_terminal(|s| {
        no_daemon_needed(s);
        s.run("add a A");
        assert_eq!(news(s), "timeout -");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
        assert_eq!(s.nobody_reads("wait"), Some(1));
        assert_eq!(news(s), "done a", "what was not printed comes again");

        // As after a rotation. The new log has the same length as the old one, so it has a line end at the same place.
        let log = s.home().join("pefleet.log");
        write(&log, "2026-12-13 10:00:00 PARK z: why\n");
        assert_eq!(news(s), "park z");
        write(&log, "2026-12-13 10:00:01 PARK y: why\n");
        assert_eq!(news(s), "park y");
        write(&log, "2026-12-13 10:00:02 DONE z\n");
        assert_eq!(news(s), "done z");
        let append = |text: &str| {
            let mut all = read(&log);
            all.push_str(text);
            write(&log, &all);
        };
        append("2026-12-13 10:00:03 DO");
        assert_eq!(news(s), "timeout -");
        append("NE y\n");
        assert_eq!(news(s), "done y", "a line that was being written");
    });
}

/// Calls of `wait --timeout-min 0` are too short to tell a restart from an end, so they add up what they have seen.
#[test]
fn wait_reports_a_daemon_that_is_gone_but_no_restart() {
    play_on_one_terminal(|s| {
        // Three rounds are 45 s, which pass only with `gone_longer`. So a slow machine has 10 s to spare.
        s.set("PEFLEET_WAIT_HUMAN", "1");
        s.set("PEFLEET_TICK_SECS", "15");
        s.run("add a A");
        s.behave("a", "working");
        assert_eq!(news(s), "timeout -");
        gone_longer(s, 35);
        assert_eq!(news(s), "timeout -", "a restart is not worth a message");
        gone_longer(s, 40);
        let mut daemon = s.daemon();
        s.wait_until("the daemon has started", || daemons_started(s) == 1);
        assert_eq!(news(s), "timeout -", "it is back");
        s.run("stop");
        daemon.ends();
        assert_eq!(
            news(s),
            "timeout -",
            "only the time since the last daemon counts"
        );
        gone_longer(s, 35);
        assert_eq!(news(s), "timeout -");
        gone_longer(s, 15);
        assert_eq!(news(s), "no_daemon -", "short calls add up");
        gone_longer(s, 70);
        assert_eq!(news(s), "timeout -", "it is told once");
        let mut daemon = s.daemon();
        s.wait_until("the daemon has started", || daemons_started(s) == 2);
        s.run("stop");
        daemon.ends();
        assert_eq!(news(s), "timeout -");
        gone_longer(s, 70);
        assert_eq!(
            news(s),
            "no_daemon -",
            "the next daemon counts again, also if nobody has seen it"
        );

        // One who waits all the time sees that the next daemon has gone, three rounds of a second later.
        s.forget("PEFLEET_TICK_SECS");
        let mut daemon = s.daemon();
        s.wait_until("the daemon has started", || daemons_started(s) == 3);
        let (mut waits, said) = s.in_background_to("wait --json", "waits");
        // It looks once a second, and has to have seen the daemon.
        sleep(Duration::from_millis(1500));
        s.run("stop");
        daemon.ends();
        assert_eq!(waits.ends(), Some(0));
        assert_eq!(events(&read(&said)), ["no_daemon -"]);
    });
}

#[test]
fn wait_tells_the_end_of_run_once() {
    play_on_one_terminal(|s| {
        s.run("add a A");
        assert_eq!(news(s), "timeout -");
        s.run("run");
        assert_eq!(news(s), "done a,run_finished -");
        gone_longer(s, 60);
        assert_eq!(
            news(s),
            "timeout -",
            "that the daemon is gone follows from its end"
        );
        assert!(!fs::exists(s.home().join("daemon.pid")).unwrap());
    });
}

#[test]
fn wait_skips_the_end_of_a_previous_run_after_a_restart() {
    play_on_one_terminal(|s| {
        assert_eq!(news(s), "timeout -");
        s.run("run");
        s.run("add a A");
        s.behave("a", "working");
        let _daemon = s.daemon();
        s.wait_until("the second daemon has started", || daemons_started(s) == 2);
        assert_eq!(news(s), "timeout -");
    });
}

#[test]
fn monitor_warns_once_per_gap_and_leaves_the_news_for_the_owner() {
    crate::scene::play_with_fake_clock(|s| {
        s.set("PEFLEET_WAIT_HUMAN", "1");
        s.set("PEFLEET_MAX_PARALLEL", "4");
        s.set("CODEX_THREAD_ID", "first");
        s.run("add a A");
        s.behave("a", "human");
        let mut daemon = s.daemon();
        s.wait_until("parked", || s.log().contains("RUN waiting"));
        assert_eq!(news(s), "park a");
        s.run("monitor on");
        let phase = |s: &Scene| {
            let file = read(&s.home().join("monitor.json"));
            serde_json::from_str::<Value>(&file).unwrap()["phase"].clone()
        };
        s.wait_until("between calls", || phase(s) == "missing");
        s.ahead(40);
        let mut listener = s.wait_in_background();
        s.wait_until("listening", || phase(s) == "ready");
        assert_eq!(s.notices_about("queue wait"), 0);

        add_gated(s, "b");
        assert_eq!(listener.ends(), Some(0));
        s.wait_until("between calls again", || phase(s) == "missing");
        let position = s.home().join("wait.json");
        let before = read(&position);
        crate::inbox::write_card(s, "Release?");
        s.run("card release card.json");
        let mut card = s.in_background("wait --card release");
        add_gated(s, "c");
        s.wait_until("unread gate", || s.status("c") == "gate");
        daemon.signal(libc::SIGSTOP);
        s.ahead(200);
        let shown = s.run("inbox --here");
        daemon.signal(libc::SIGCONT);
        assert!(shown.contains("Monitoring recovery unverified"), "{shown}");
        s.wait_until("loss without a command", || {
            s.notices_about("no queue wait") == 1
        });
        assert!(card.is_running());
        assert!(s.log().contains("pefleet wait"));
        s.ahead(500);
        drop(daemon);
        let waits = s.log().matches("RUN waiting").count();
        let _daemon = s.daemon();
        s.wait_until("another round", || {
            s.log().matches("RUN waiting").count() > waits
        });
        assert_eq!(read(&position), before);
        s.set("CODEX_THREAD_ID", "second");
        assert_eq!(news(s), "gate c");
        assert_eq!(news(s), "timeout -");
        let listener = s.wait_in_background();
        s.wait_until("recovery", || s.notices_about("queue wait resumed") == 1);
        assert_eq!(s.notices_about("no queue wait"), 1);
        drop(listener);
        s.wait_until("a new gap", || phase(s) == "missing");
        s.ahead(700);
        s.wait_until("second loss", || s.notices_about("no queue wait") == 2);
        assert_eq!(s.notices_about("queue wait resumed"), 1);
        s.run("monitor off");
        assert_eq!(phase(s), "off");
    });
}

#[test]
fn monitor_survives_an_interrupted_write_and_starts_a_fresh_grace() {
    crate::scene::play_with_fake_clock(|s| {
        s.set("PEFLEET_WAIT_HUMAN", "1");
        s.run("add a A");
        s.behave("a", "human");
        let first = s.daemon();
        s.wait_until("parked", || s.log().contains("RUN waiting"));
        assert_eq!(news(s), "park a");
        let pid = read(&s.home().join("daemon.pid"));
        let stale = s.home().join(format!("monitor.json.{}.tmp", pid.trim()));
        write(&stale, "left behind");
        s.run("monitor on");
        let file = s.home().join("monitor.json");
        s.wait_until("first sample", || {
            read(&file).contains("missing") || s.log().contains("MONITOR cannot save")
        });
        let before = read(&file);
        assert!(before.contains("missing"), "{before}");
        assert_eq!(read(&stale), "left behind");
        drop(first);
        s.ahead(300);
        let _daemon = s.daemon();
        s.wait_until("fresh observation", || read(&file) != before);
        assert!(read(&file).contains("missing"));
        s.ahead(500);
        s.wait_until("alert", || s.notices_about("no queue wait") == 1);
        let (mut wait, output) = s.in_background_to("wait --json", "resumed");
        s.wait_until("recovery", || s.notices_about("queue wait resumed") == 1);
        add_gated(s, "b");
        assert_eq!(wait.ends(), Some(0));
        assert_eq!(events(&read(&output)), ["gate b"]);
    });
}

const FOLLOW: &str = "wait --follow --json";
const POLL: &str = "wait --follow --json --timeout-min 0";

fn poll(s: &Scene) -> Value {
    serde_json::from_str(lines(&s.run(POLL)).next().unwrap()).unwrap()
}

fn ack(s: &Scene, batch: &Value) {
    s.run(&format!("monitor ack {}", batch["batch"].as_str().unwrap()));
}

#[test]
fn follow_keeps_the_answer_and_both_gates_during_a_handoff() {
    play_on_one_terminal(|s| {
        s.set("CODEX_THREAD_ID", "owner");
        s.set("PEFLEET_WAIT_HUMAN", "1");
        s.set("PEFLEET_MAX_PARALLEL", "4");
        s.run("add a A");
        s.behave("a", "human");
        crate::inbox::write_card(s, "Release?");
        s.run("card release card.json");
        s.run("monitor on");
        let _daemon = s.daemon();
        s.wait_until("park", || s.status("a") == "park");
        let (mut child, path) = s.in_background_to(FOLLOW, "stream");
        let batches = || {
            lines(&read(&path))
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .collect::<Vec<_>>()
        };
        s.wait_until("offered", || !child.is_running() || !batches().is_empty());
        assert!(child.is_running());
        let first = &batches()[0];
        assert_eq!(first["events"][0]["event"], "park");
        s.refused(POLL);
        s.refused("wait --timeout-min 0");
        crate::inbox::answer_in_the_file(s);
        s.run("wait --card release --timeout-min 0");
        add_gated(s, "b");
        add_gated(s, "c");
        s.wait_until("two gates", || {
            s.status("b") == "gate" && s.status("c") == "gate"
        });
        assert_eq!(batches().len(), 1);
        ack(s, first);
        s.wait_until("another batch", || batches().len() == 2);
        let second = &batches()[1];
        let events = second["events"].as_array().unwrap();
        for goal in ["b", "c"] {
            assert!(
                events
                    .iter()
                    .any(|e| e["goal"] == goal && e["event"] == "gate")
            );
        }
        assert!(events.iter().any(|e| e["event"] == "answer"));
        assert!(!read(&path).contains("Why?"));
        ack(s, first);
        drop(child);
        assert_eq!(&poll(s), second);
        ack(s, second);
        assert!(poll(s)["batch"].is_null());
        assert!(s.run("card --take release").contains("Why?"));
        assert_eq!(s.notices_about("uncollected"), 0);
    });
}

#[test]
fn follow_replays_after_failed_output_and_monitor_off() {
    play_on_one_terminal(|s| {
        no_daemon_needed(s);
        s.run("add a A");
        s.behave("a", "human");
        s.run("tick");
        s.run("tick");
        s.refused(POLL);
        s.run("monitor on");
        assert_ne!(s.nobody_reads(POLL), Some(0));
        assert!(s.run("monitor status").contains("Pending: 1"));
        s.run("monitor off");
        s.refused("wait --timeout-min 0");
        let batch = poll(s);
        s.refused("monitor ack 00000000000000000000000000000000");
        assert_eq!(poll(s), batch);
        ack(s, &batch);
        ack(s, &batch);
        s.refused(POLL);
        assert_eq!(news(s), "timeout -");
        let _wait = s.wait_in_background();
        s.wait_until("ordinary listener", || {
            s.run("monitor status").contains("listener now: present")
        });
        s.run("monitor on");
        s.refused(POLL);
        drop(_wait);
        let line = "2026-12-13 10:00:00 PARK z: why\n";
        write(&s.home().join("pefleet.log"), &line.repeat(2200));
        let (mut stream, pipe) = s.unread_pipe(FOLLOW);
        s.wait_until("large pending batch", || {
            s.run("monitor status").contains("Pending: 2200")
        });
        assert!(stream.is_running());
        drop(pipe);
        assert_ne!(stream.ends(), Some(0));
        let large = poll(s);
        assert_eq!(large["events"].as_array().unwrap().len(), 2200);
        ack(s, &large);
        assert_eq!(news(s), "timeout -");
    });
}

#[test]
fn follow_warns_for_uncollected_output_even_across_restart() {
    crate::scene::play_with_fake_clock(|s| {
        s.set("PEFLEET_WAIT_HUMAN", "1");
        s.run("add a A");
        s.behave("a", "human");
        s.set("PEFLEET_MAX_PARALLEL", "4");
        crate::inbox::write_card(s, "Release?");
        s.run("card release card.json");
        for id in ["b", "c"] {
            add_gated(s, id);
            s.behave(id, "working");
        }
        s.run("monitor on");
        let daemon = s.daemon();
        s.wait_until("park with both workers running", || {
            s.status("a") == "park" && s.status("b") == "running" && s.status("c") == "running"
        });
        assert_eq!(news(s), "park a");
        // No more operator commands until the independent warning.
        s.finish("b");
        s.finish("c");
        crate::inbox::answer_in_the_file(s);
        s.wait_until("gates", || {
            s.status("b") == "gate" && s.status("c") == "gate"
        });
        s.wait_until("missing", || {
            read(&s.home().join("monitor.json")).contains("missing")
        });
        s.ahead(180);
        s.wait_until("warning", || s.notices_about("no queue wait") == 1);
        let batch = poll(s);
        assert_eq!(
            batch["events"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|e| e["event"] == "gate")
                .count(),
            2
        );
        assert!(
            batch["events"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["event"] == "answer")
        );
        let (mut child, path) = s.in_background_to(FOLLOW, "unread");
        s.wait_until("replay", || read(&path).contains('\n'));
        drop(daemon);
        let _daemon = s.daemon();
        s.ahead(200);
        for _ in 0..2 {
            let shown = s.run("inbox --here");
            assert_eq!(shown.matches("Batch pending").count(), 1, "{shown}");
        }
        assert_eq!(s.notices_about("queue wait resumed"), 0);
        ack(s, &batch);
        s.wait_until("recovery", || s.notices_about("queue wait resumed") == 1);
        assert!(!s.run("inbox --here").contains("pefleet monitor status"));
        add_gated(s, "d");
        s.wait_until("new offer", || lines(&read(&path)).count() >= 2);
        assert!(!s.run("inbox --here").contains("Batch overdue"));
        s.ahead(450);
        s.wait_until("delivery warning", || s.notices_about("uncollected") == 1);
        assert!(s.run("inbox --here").contains("Batch overdue"));
        assert!(child.is_running());
        child.signal(libc::SIGKILL);
        child.ends();
        let pending = poll(s);
        assert_eq!(pending, poll(s));
        assert_eq!(s.notices_about("queue wait resumed"), 1);
        assert_eq!(s.notices_about("uncollected"), 1);
    });
}

#[test]
fn receipt_between_daemons_starts_a_new_grace_even_with_more_news() {
    crate::scene::play_with_fake_clock(|s| {
        s.set("PEFLEET_WAIT_HUMAN", "1");
        s.run("add a A");
        s.behave("a", "human");
        s.run("monitor on");
        let daemon = s.daemon();
        s.wait_until("park", || s.log().contains("RUN waiting"));
        let monitor =
            || serde_json::from_str::<Value>(&read(&s.home().join("monitor.json"))).unwrap();
        let delivery = || {
            serde_json::from_str::<Value>(&read(&s.home().join("wait.json"))).unwrap()["delivery"]
                .clone()
        };
        let park = poll(s);
        assert_eq!(delivery()["pending"]["id"], park["batch"]);
        s.wait_until("first gap", || monitor()["phase"] == "missing");
        s.sleep(300);
        s.wait_until("wake", || {
            read(&s.home().join("queue.json")).contains("slept")
        });
        assert_eq!(s.notices_about("uncollected"), 0);
        s.ahead(180);
        s.wait_until("alert", || s.notices_about("uncollected") == 1);
        let gap = monitor();
        assert_eq!(gap["phase"], "alerted");
        drop(daemon);
        ack(s, &park);
        let receipt = delivery();
        assert!(receipt["pending"].is_null());
        assert_eq!(receipt["collected"]["id"], park["batch"]);
        let collected = receipt["collected"]["at"].as_i64().unwrap();
        assert!(gap["since"].as_i64().unwrap() < collected);
        crate::inbox::write_card(s, "Release?");
        s.run("card release card.json");
        crate::inbox::answer_in_the_file(s);
        let (mut child, path) = s.in_background_to(FOLLOW, "between");
        s.wait_until("next offer", || read(&path).contains('\n'));
        let next: Value = serde_json::from_str(&read(&path)).unwrap();
        assert_ne!(next["batch"], park["batch"]);
        assert!(
            next["events"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["event"] == "answer")
        );
        let offered = delivery();
        assert_eq!(offered["pending"]["id"], next["batch"]);
        assert_eq!(offered["collected"], receipt["collected"]);
        let at = offered["pending"]["at"].as_i64().unwrap();
        assert!(collected <= at);
        let waits = s.log().matches("RUN waiting").count();
        let _daemon = s.daemon();
        s.wait_until("new grace after restart", || {
            let state = monitor();
            state["phase"] == "missing"
                && state["since"] == at
                && s.log().matches("RUN waiting").count() > waits
                && s.notices_about("queue wait resumed") == 1
        });
        assert_eq!(s.notices_about("uncollected"), 1);
        s.ahead(400);
        s.wait_until("new alert", || s.notices_about("uncollected") == 2);
        assert!(child.is_running());
        let held = child.pause_between_writes(s);
        ack(s, &next);
        let received = delivery();
        assert_eq!(received["collected"]["id"], next["batch"]);
        assert!(received["pending"].is_null());
        let ack_at = received["collected"]["at"].as_i64().unwrap();
        assert_eq!(
            received["scan"], offered["scan"],
            "ack cannot advance the scan"
        );
        drop(held);
        s.wait_until("scanning after receipt", || {
            let scan = delivery()["scan"].as_i64().unwrap();
            scan >= ack_at
                && scan > at
                && monitor()["phase"] == "ready"
                && s.notices_about("queue wait resumed") == 2
        });
        let stopped = child.pause_between_writes(s);
        let scan = delivery()["scan"].clone();
        // From 180 to 600 is less than the 600 seconds after which
        // the untaken answer itself would trigger a new offer.
        s.ahead(600);
        s.wait_until("stalled scan", || {
            s.notices_about("stalled queue listener") == 1
        });
        assert_eq!(delivery()["scan"], scan);
        drop(stopped);
        s.wait_until("scan resumed", || {
            let latest = delivery();
            assert!(
                child.is_running(),
                "{}",
                read(&s.stage.stub.join("between.complained"))
            );
            assert!(
                latest["pending"].is_null(),
                "unexpected offer: {}",
                read(&path)
            );
            latest["scan"] != scan && s.notices_about("queue wait resumed") == 3
        });
        assert_eq!(s.notices_about("uncollected"), 2);
        assert_eq!(s.notices_about("stalled queue listener"), 1);
        // First the offer, then its receipt covered the still untaken reply.
        assert_eq!(s.notices_about("unread inbox replies"), 0);
    });
}

#[test]
fn receipt_ends_a_blocked_replay() {
    play_on_one_terminal(|s| {
        no_daemon_needed(s);
        s.run("monitor on");
        assert!(poll(s)["batch"].is_null());
        write(
            &s.home().join("pefleet.log"),
            &"2026-12-13 10:00:00 PARK z: why\n".repeat(2200),
        );
        let batch = poll(s);
        let (mut stream, _pipe) = s.unread_pipe(FOLLOW);
        s.wait_until("replaying", || {
            s.run("monitor status").contains("present (follow)")
        });
        ack(s, &batch);
        s.wait_until("blocked replay released", || !stream.is_running());
        assert!(poll(s)["batch"].is_null());
    });
}

#[test]
fn receipt_mode_keeps_daemon_absence_across_short_calls() {
    play_on_one_terminal(|s| {
        no_daemon_needed(s);
        s.run("monitor on");
        assert!(poll(s)["batch"].is_null());
        gone_longer(s, 120);
        assert_eq!(poll(s)["events"][0]["event"], "no_daemon");
    });
}

/// Stand in for a host forwarding short notices across turns.
fn watch_queue(s: &Scene) -> (crate::scene::Daemon, std::sync::mpsc::Receiver<String>) {
    use std::io::{BufRead, BufReader};
    let (watch, pipe) = s.unread_pipe("monitor watch");
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(pipe).lines() {
            if send.send(line.unwrap()).is_err() {
                break;
            }
        }
    });
    (watch, receive)
}

fn wake(s: &Scene, receive: &std::sync::mpsc::Receiver<String>) -> Value {
    let line = receive.recv_timeout(Duration::from_secs(15)).unwrap();
    let id = line.strip_prefix("pefleet batch ").unwrap();
    let batch: Value = serde_json::from_str(&s.run(&format!("monitor pending {id}"))).unwrap();
    assert_eq!(batch["batch"], id);
    batch
}

#[test]
fn watch_wakes_the_same_idle_operator_and_keeps_listening_through_work() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_TICK_SECS", "1");
        s.set("CLAUDE_CODE_SESSION_ID", "operator");
        crate::inbox::write_card(s, "Release?");
        s.run("card release card.json");
        s.run("monitor on");
        assert!(poll(s)["batch"].is_null());
        crate::inbox::answer_in_the_file(s);

        let (mut watch, receive) = watch_queue(s);
        let answer = wake(s, &receive);
        assert_eq!(answer["events"][0]["event"], "answer");
        assert!(!answer.to_string().contains("Why?"));
        add_gated(s, "a");
        let mut daemon = s.daemon();
        daemon.ends();
        assert_eq!(s.status("a"), "gate");
        ack(s, &answer);
        let gate = wake(s, &receive);
        assert!(
            gate["events"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["event"] == "gate")
        );
        ack(s, &answer);
        s.refused("monitor pending");
        s.refused(&format!(
            "monitor pending {}",
            answer["batch"].as_str().unwrap()
        ));
        assert_eq!(
            serde_json::from_str::<Value>(&s.run(&format!(
                "monitor pending {}",
                gate["batch"].as_str().unwrap()
            )))
            .unwrap(),
            gate
        );
        ack(s, &gate);
        assert!(s.run("monitor status").contains(&format!(
            "Last collected: {}",
            gate["batch"].as_str().unwrap()
        )));
        assert_eq!(s.status("a"), "gate");
        assert!(s.run("card --take release").contains("Why?"));
        s.run("monitor off");
        watch.ends();
    });
}

#[test]
fn watch_reconnects_without_stealing_a_stalled_listener_or_acknowledging_on_exit() {
    play_on_one_terminal(|s| {
        no_daemon_needed(s);
        s.run("monitor on");
        assert!(poll(s)["batch"].is_null());
        write(
            &s.home().join("pefleet.log"),
            "2026-12-13 10:00:00 PARK z: why\n",
        );
        let (mut first, path) = s.in_background_to("monitor watch", "first");
        s.wait_until("notice", || {
            !first.is_running() || read(&path).contains('\n')
        });
        assert!(first.is_running());
        first.signal(libc::SIGSTOP);
        s.refused("monitor watch");
        first.signal(libc::SIGCONT);
        drop(first);
        let (mut a, left) = s.in_background_to("monitor watch", "left");
        let (mut b, right) = s.in_background_to("monitor watch", "right");
        s.wait_until("one restart", || {
            (!a.is_running() || !b.is_running())
                && format!("{}{}", read(&left), read(&right)) == read(&path)
        });
        s.run("monitor off");
        a.ends();
        b.ends();
        s.refused("monitor watch");
        let replay = poll(s);
        assert_eq!(
            read(&path).trim(),
            format!("pefleet batch {}", replay["batch"].as_str().unwrap())
        );
    });
}

#[test]
fn watch_deadline_rearms_in_the_idle_session_without_a_user_prompt() {
    use std::sync::mpsc;

    play_on_one_terminal(|s| {
        no_daemon_needed(s);
        s.set("CLAUDE_CODE_SESSION_ID", "original");
        crate::inbox::write_card(s, "Release?");
        s.run("card release card.json");
        s.run("monitor on");
        let s = &*s;
        std::thread::scope(|scope| {
            let (send, receive) = mpsc::channel();
            // The local host reports a deadline, then forwards the next line.
            // The operator is idle until the host wakes it.
            let operator = scope.spawn(move || {
                let (mut watch, pipe) = s.unread_pipe("monitor watch");
                s.wait_until("first scan", || {
                    s.run("monitor status").contains("Last follow scan")
                });
                drop(pipe);
                watch.ends();
                let status = s.run("monitor status");
                assert!(status.contains("on, ready") && status.contains("listener now: absent"));
                let (watch, notices) = watch_queue(s);
                s.wait_until("replacement", || {
                    s.run("monitor status").contains("present (follow)")
                });
                send.send(()).unwrap();
                let batch = wake(s, &notices);
                let id = batch["batch"].as_str().unwrap();
                assert_eq!(batch["events"][0]["event"], "answer");
                ack(s, &batch);
                assert!(
                    s.run("monitor status")
                        .contains(&format!("Last collected: {id}"))
                );
                drop(watch);
            });
            receive.recv_timeout(Duration::from_secs(15)).unwrap();
            crate::inbox::answer_in_the_file(s);
            operator.join().unwrap();
        });
    });
}

#[test]
fn codex_recovers_a_reply_between_turns_without_a_daemon_at_the_gate() {
    play_on_one_terminal(|s| {
        use crate::inbox::{goal_at_gate, send, send_later, write_card};

        no_daemon_needed(s);
        goal_at_gate(s);
        s.set("CODEX_THREAD_ID", "operator");
        write_card(s, "Ready?");
        let tip = s.tip("pefleet/search");
        s.run(&format!(
            "card --goal search --commit {} card.json",
            tip.trim()
        ));
        s.run("monitor on");
        ack(s, &poll(s));
        let (mut watch, pipe) = s.unread_pipe("monitor watch");
        s.wait_until("listener", || {
            s.run("monitor status").contains("present (follow)")
        });
        drop(pipe);
        watch.ends();

        s.forget("CODEX_THREAD_ID");
        let (mut view, _inbox) = s.view("inbox --here");
        view.wait_until_it_shows("a write");
        send(&mut view, "a");
        view.wait_until_it_shows("To the agent, about");
        send_later(&mut view, "Why so?");
        send_later(&mut view, "\r");
        let shown = view.wait_until_it_shows("Not read yet.");
        assert!(shown.contains("No listener"), "{shown}");
        assert!(!shown.contains("For gate approval, use y"), "{shown}");
        s.set("CODEX_THREAD_ID", "operator");
        let status = s.run("monitor status");
        assert!(status.contains("Daemon: stopped") && status.contains("no offered batch"));
        assert!(status.contains("Untaken card replies: 1"), "{status}");
        assert!(!status.contains("Why so?"));
        let reply = poll(s);
        assert_eq!(reply["events"][0]["event"], "answer");
        let taken: Value = serde_json::from_str(&s.run("card --take --goal search")).unwrap();
        assert_eq!(taken["text"], "Why so?");
        assert_eq!(taken["own"], true);
        assert!(taken["taken_at"].is_null());
        // The operator lost the result handle after taking the answer, before ack.
        assert_eq!(poll(s), reply);
        let again: Value = serde_json::from_str(&s.run("card --take --goal search")).unwrap();
        assert!(again["taken_at"].is_number());
        s.set("CODEX_THREAD_ID", "other");
        s.refused("card --take --goal search");
        s.set("CODEX_THREAD_ID", "operator");
        ack(s, &reply);
        let status = s.run("monitor status");
        assert!(status.contains("Untaken card replies: 0"));
        assert_eq!(s.step("search"), "2/3 look");
        assert!(
            status.contains("Unresolved operator replies: 1"),
            "{status}"
        );
        assert!(
            s.run("inbox --here")
                .contains("Operator: check what happened")
        );
        s.refused("continue search");
        assert!(
            s.run("monitor status")
                .contains("Unresolved operator replies: 1")
        );
        s.run("approve search");
        assert!(
            s.run("monitor status")
                .contains("Unresolved operator replies: 0")
        );
        assert!(!s.run("inbox --here").contains("Operator:"));
        assert!(status.contains(&format!(
            "Last collected: {}",
            reply["batch"].as_str().unwrap()
        )));
        assert_eq!(s.status("search"), "gate");
        assert_eq!(s.notices_about("unread inbox reply"), 1);
        assert_eq!(s.notices_about("Why so?"), 0);
    });
}

#[test]
fn unresolved_replies_survive_collection_and_competing_readers() {
    play_on_one_terminal(|s| {
        no_daemon_needed(s);
        s.run("monitor on");
        s.set("CODEX_THREAD_ID", "owner");
        crate::inbox::write_card(s, "Ship?");
        s.run("card release card.json");
        crate::inbox::answer_in_the_file(s);
        let batch = poll(s);
        assert_eq!(poll(s), batch);
        ack(s, &batch);
        assert!(s.run("inbox --here").contains("Operator: read"));
        s.forget("CODEX_THREAD_ID");
        let (mut a, _) = s.in_background_to("card --take release", "a");
        let (mut b, _) = s.in_background_to("card --take release", "b");
        assert_ne!(a.ends() == Some(0), b.ends() == Some(0));
        let (file, mut card) = crate::inbox::the_card(s);
        card["answers"][0]["taken_at"] = json!(now() - 90000);
        write(&file, &card.to_string());
        let status = s.run("monitor status");
        assert!(status.contains("Unresolved operator replies: 1") && !status.contains("Why?"));
        assert!(
            s.run("inbox --here")
                .contains("Operator: check what happened")
        );
        card["answers"].as_array_mut().unwrap().push(json!({
            "answer":"text","text":"Wait instead","at":now()+1,"via":"inbox"
        }));
        write(&file, &card.to_string());
        s.refused("card --close release");
        let view = s.run("inbox --here");
        assert!(
            view.contains("Wait instead") && view.contains("Operator: read"),
            "{view}"
        );
        assert!(s.run("card --take release").contains("Wait instead"));
        s.run("card --close release --say 'Stopped'");
        s.run("card program --to x/y card.json");
        crate::inbox::answer_in_the_file(s);
        s.run("card --take program --to x/y");
        assert!(
            s.run("monitor status")
                .contains("Unresolved operator replies: 0")
        );
        assert!(!s.run("inbox --here").contains("Operator:"));
    });
}

fn add_answer(s: &Scene, name: &str, answer: Value) {
    let file = fs::read_dir(s.stage.dir.join("state/cards"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|path| {
            path.to_string_lossy()
                .ends_with(&format!("-card-{name}.json"))
        })
        .unwrap();
    let mut card: Value = serde_json::from_str(&read(&file)).unwrap();
    if card["answers"].is_null() {
        card["answers"] = json!([]);
    }
    card["answers"].as_array_mut().unwrap().push(answer);
    write(&file, &card.to_string());
}

fn reply(s: &Scene, i: usize, at: i64) {
    add_answer(
        s,
        &format!("private{i}"),
        json!({
            "answer":"text", "text":"Secret answer", "at":at, "via":"inbox"
        }),
    );
}

#[test]
fn inbox_recovery_without_a_host_distinguishes_missing_evidence_from_a_late_batch() {
    crate::scene::play_with_fake_clock(|s| {
        no_daemon_needed(s);
        s.set("CODEX_THREAD_ID", "owner");
        s.run("monitor on");
        crate::inbox::write_card(s, "Secret title");
        s.run("card private0 card.json");
        reply(s, 0, now() - 180);
        let shown = s.run("inbox --here");
        assert!(shown.contains("Reply collection unknown"), "{shown}");
        let batch = poll(s);
        // The fallback gets the same offer and exits without a receipt.
        assert_eq!(poll(s), batch);
        let shown = s.run("inbox");
        assert!(
            shown.contains("Batch pending, recovery unverified"),
            "{shown}"
        );
        assert!(!shown.contains("Batch overdue"));
        s.ahead(180);
        let cursor = s.home().join("wait.json");
        let saved = read(&cursor);
        let card = crate::inbox::the_card(s);
        let monitor = s.home().join("monitor.json");
        let state = read(&monitor);
        for command in ["inbox", "inbox --here"] {
            let shown = s.run(command);
            let mut warnings = shown
                .lines()
                .filter(|line| line.contains("pefleet monitor status"));
            let line = warnings.next().expect("one recovery line");
            assert!(line.contains("Batch overdue, no receipt"), "{shown}");
            assert!(warnings.next().is_none());
            for secret in ["Secret", "private0", batch["batch"].as_str().unwrap(), "/"] {
                assert!(!line.contains(secret), "{line}");
            }
        }
        assert_eq!(card, crate::inbox::the_card(s));
        assert_eq!(state, read(&monitor));
        assert_eq!(saved, read(&cursor));
        write(&cursor, "broken");
        assert!(s.run("inbox").contains("Collection unknown"));
        write(&cursor, &saved);
        s.run("monitor off");
        assert!(!s.run("inbox").contains("Batch overdue"));
        s.run("monitor on");
        assert!(s.run("inbox").contains("Batch overdue"));
        ack(s, &batch);
        let shown = s.run("inbox");
        assert!(!shown.contains("pefleet monitor status"), "{shown}");
        assert!(shown.contains("Operator: read"), "{shown}");
    });
}

fn gated_owner(s: &mut Scene) -> crate::scene::Daemon {
    s.set("CODEX_THREAD_ID", "owner");
    s.set("PEFLEET_WAIT_HUMAN", "1");
    add_gated(s, "a");
    let daemon = s.daemon();
    s.wait_until("gate", || s.status("a") == "gate");
    assert_eq!(news(s), "gate a");
    crate::inbox::write_card(s, "Secret title");
    s.run("card private card.json");
    s.run("monitor on");
    daemon
}

fn stalled(s: &Scene) {
    s.wait_until("cursor error", || {
        s.log()
            .lines()
            .any(|line| line.contains("MONITOR") && line.contains("wait.json"))
    });
    s.ahead(180);
    s.wait_until("stalled", || s.notices_about("stalled queue listener") == 1);
}

#[test]
fn monitor_checks_replies_with_a_broken_cursor() {
    crate::scene::play_with_fake_clock(|s| {
        let daemon = gated_owner(s);
        let cursor = s.home().join("wait.json");
        let good = read(&cursor);
        let bad = "{ damaged\n";
        write(&cursor, bad);
        let alerts = || s.notices_about("check inbox replies");
        stalled(s);
        assert_eq!(alerts(), 0);
        let past = json!({"answer":"text","text":"Past","at":now(),"via":"inbox"});
        let mut taken = past.clone();
        taken["taken_at"] = json!(now());
        add_answer(s, "private", taken);
        s.run("card program --to x/y card.json");
        add_answer(s, "program", past.clone());
        s.run("card fallback card.json");
        let mut fallback = past;
        fallback["notified_without_daemon"] = json!(true);
        add_answer(s, "fallback", fallback);
        // A new diagnostic proves the daemon sampled the ineligible answers.
        write(&cursor, "{}");
        s.wait_until("invalid position", || {
            s.log()
                .lines()
                .any(|line| line.contains("MONITOR invalid") && line.contains("wait.json"))
        });
        assert_eq!(alerts(), 0);
        assert!(s.run("card --take fallback").contains("Past"));
        assert!(s.run("card --take program --to x/y").contains("Past"));
        write(&cursor, bad);
        for i in 0..3 {
            s.run(&format!("card private{i} card.json"));
            reply(s, i, now() + 180);
        }
        s.wait_until("collection unknown", || alerts() == 1);
        assert!(s.log().contains("MONITOR pefleet: check inbox replies: Collection is unknown. Return to the original conversation and check pefleet inbox --here. Reconcile earlier actions before acting.\n"));
        drop(daemon);
        let waits = s.log().matches("RUN waiting").count();
        let _daemon = s.daemon();
        s.wait_until("restart", || s.log().matches("RUN waiting").count() > waits);
        assert_eq!(alerts(), 1);
        assert_eq!(read(&cursor), bad);
        write(&cursor, &good);
        let batch = poll(s);
        assert_eq!(
            batch["events"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|e| e["event"] == "answer")
                .count(),
            3
        );
        assert_eq!(batch, poll(s));
        for i in 0..3 {
            assert!(
                s.run(&format!("card --take private{i}"))
                    .contains("Secret answer")
            );
        }
        ack(s, &batch);
        let listener = s.wait_in_background();
        s.wait_until("recovery", || s.notices_about("queue wait resumed") == 1);
        assert_eq!(s.notices_about("unread inbox replies"), 0);
        drop(listener);
        s.wait_until("new gap", || {
            read(&s.home().join("monitor.json")).contains("missing")
        });
        s.ahead(400);
        s.wait_until("warning", || s.notices_about("no queue wait") == 1);
        reply(s, 0, now() + 400);
        s.wait_until("normal summary", || {
            s.notices_about("unread inbox replies") == 1
        });
        let warnings = || s.log().matches("MONITOR cannot read").count();
        let before = warnings();
        write(&cursor, bad);
        s.wait_until("damaged again", || warnings() > before);
        assert_eq!(alerts(), 1);
        assert_eq!(s.status("a"), "gate");
    });
}

#[test]
fn monitor_checks_replies_with_a_newer_pending_offer() {
    crate::scene::play_with_fake_clock(|s| {
        let _daemon = gated_owner(s);
        crate::inbox::answer_in_the_file(s);
        let batch = poll(s);
        let cursor = s.home().join("wait.json");
        let good = read(&cursor);
        let mut newer: Value = serde_json::from_str(&good).unwrap();
        newer["delivery"]["version"] = json!(2);
        let bad = newer.to_string();
        write(&cursor, &bad);
        stalled(s);
        s.refused(&format!("monitor ack {}", batch["batch"].as_str().unwrap()));
        s.wait_until("collection unknown", || {
            s.notices_about("check inbox replies") == 1
        });
        assert_eq!(read(&cursor), bad);
        write(&cursor, &good);
        assert_eq!(poll(s), batch);
        assert!(s.run("card --take private").contains("Why?"));
        ack(s, &batch);
        let _listener = s.wait_in_background();
        s.wait_until("recovery", || s.notices_about("queue wait resumed") == 1);
        assert_eq!(s.notices_about("inbox replies"), 1);
    });
}

#[test]
fn monitor_groups_unread_replies_after_the_warning_and_preserves_replay() {
    crate::scene::play_with_fake_clock(|s| {
        s.set("CODEX_THREAD_ID", "owner");
        s.run("add a A");
        s.behave("a", "human");
        let daemon = crate::inbox::waiting_daemon(s);
        s.run("monitor on");
        assert_eq!(news(s), "park a");
        let missing = || read(&s.home().join("monitor.json")).contains("missing");
        s.wait_until("missing", missing);
        s.ahead(180);
        s.wait_until("warning", || s.notices_about("no queue wait") == 1);
        crate::inbox::write_card(s, "Secret title");
        s.run("card program --to x/y card.json");
        crate::inbox::answer_in_the_file(s);
        for i in 0..6 {
            s.run(&format!("card private{i} card.json"));
        }
        assert_eq!(s.notices_about("unread inbox replies"), 0);
        for i in 0..6 {
            reply(s, i, now() + 180);
        }
        let alerts = || s.notices_about("unread inbox replies");
        s.wait_until("one summary", || alerts() == 1);
        let log = s.log();
        let notice = log
            .lines()
            .find(|line| line.contains("MONITOR pefleet: unread inbox replies"))
            .unwrap();
        assert!(notice.contains("pefleet inbox --here"), "{notice}");
        for private in ["Secret", "private0", s.home().to_str().unwrap()] {
            assert!(!notice.contains(private), "{notice}");
        }
        drop(daemon);
        let _daemon = s.daemon();
        s.wait_until("restart", || s.log().matches("RUN waiting").count() >= 2);
        assert_eq!(alerts(), 1);
        let batch = poll(s);
        assert_eq!(
            batch["events"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|e| e["event"] == "answer")
                .count(),
            6
        );
        assert_eq!(batch, poll(s));
        for i in 0..6 {
            assert!(
                s.run(&format!("card --take private{i}"))
                    .contains("Secret answer")
            );
        }
        ack(s, &batch);
        let listener = s.wait_in_background();
        s.wait_until("recovery", || s.notices_about("queue wait resumed") == 1);
        assert_eq!(alerts(), 1);
        drop(listener);
        s.wait_until("another gap", missing);
        s.ahead(400);
        s.wait_until("another warning", || s.notices_about("no queue wait") == 2);
        assert!(s.run("card --take program --to x/y").contains("Why?"));
        reply(s, 0, now() + 400);
        s.wait_until("another summary", || alerts() == 2);
    });
}

#[test]
fn update_review_reaches_even_an_old_skill_once() {
    play_on_one_terminal(|s| {
        s.repository();
        let wait = "wait --json --timeout-min 0";
        s.run(wait);
        let file = s.home().join("wait.json");
        let mut position: Value = serde_json::from_str(&read(&file)).unwrap();
        position["version"] = json!("0.20.0");
        write(&file, &position.to_string());
        let said = s.run(wait);
        let name = format!("update-{}", env!("CARGO_PKG_VERSION").replace('.', "-"));
        for part in [
            "was 0.20.0",
            "changelog",
            "one card",
            &name,
            "no card",
            "backup",
            "preview",
            "doctor",
        ] {
            assert!(said.contains(part), "{said}");
        }
        assert!(!s.run(wait).contains(&name));
    });
}

#[test]
fn reader_checks_the_offer_before_writing_and_keeps_the_gate_across_restart() {
    play_on_one_terminal(|s| {
        s.set("CODEX_THREAD_ID", "operator");
        s.set("PEFLEET_WAIT_HUMAN", "1");
        crate::inbox::goal_at_gate(s);
        let selected = s.dir().join("queue launcher");
        std::os::unix::fs::symlink(crate::scene::under_test(), &selected).unwrap();
        crate::common::script(&s.stage.stub.join("pefleet"), "#!/bin/sh\nexit 44");
        let path = format!(
            "{}:{}",
            s.stage.stub.display(),
            s.stage.path().to_string_lossy()
        );
        s.set("PATH", &path);
        s.call_by(&selected);
        crate::inbox::write_card(s, "Ready?");
        s.run("card release card.json");
        s.run("monitor on");
        let daemon = s.daemon();
        s.wait_until("started", || daemons_started(s) == 1);
        let cursor = s.home().join("wait.json");
        let path = s
            .home()
            .join(format!("shipped/{}/monitor-reader.json", daemon.pid()));
        let marker =
            json!({"schema":1,"pid":daemon.pid(),"version":"different","features":["delivery-v1"]});
        write(&path, &marker.to_string());
        let refusal = s.refused(POLL);
        assert!(
            refusal.contains("next-conditions") && refusal.contains("restart"),
            "{refusal}"
        );
        assert!(!cursor.exists());
        assert!(s.refused("monitor watch").contains("next-conditions"));
        write(&path, "{}");
        assert!(s.refused(POLL).contains("unknown"));
        let mut compatible = marker;
        compatible["features"] = json!(["delivery-v1", "next-conditions"]);
        write(&path, &compatible.to_string());
        let gate = poll(s);
        assert_eq!(gate["events"][0]["event"], "gate");
        let bytes = read(&cursor);
        let record: Value = serde_json::from_str(&bytes).unwrap();
        assert!(
            !record["delivery"]["pending"]["next"]["conditions"]
                .as_object()
                .unwrap()
                .is_empty()
        );
        compatible["pid"] = json!(daemon.pid() + 1);
        write(&path, &compatible.to_string());
        assert!(
            s.run("monitor status")
                .contains("Pending batch may be unreadable")
        );
        let id = gate["batch"].as_str().unwrap();
        assert!(s.run(&format!("monitor pending {id}")).contains(id));
        drop(daemon);
        crate::inbox::answer_in_the_file(s);
        let _next = s.daemon();
        s.wait_until("restart", || daemons_started(s) == 2);
        let status = s.run("monitor status");
        assert!(
            status.contains("next-conditions") && status.contains(selected.to_str().unwrap()),
            "{status}"
        );
        assert_eq!(poll(s), gate);
        assert_eq!(read(&cursor), bytes);
        ack(s, &gate);
        ack(s, &gate);
        let reply = poll(s);
        assert_eq!(reply["events"].as_array().unwrap().len(), 1);
        assert_eq!(reply["events"][0]["event"], "answer");
        assert!(s.run("inbox --here").contains("Why?"));
        let taken: Value = serde_json::from_str(&s.run("card --take release")).unwrap();
        assert_eq!(taken["text"], "Why?");
        assert!(taken["taken_at"].is_null());
        assert_eq!(poll(s), reply);
        let replay: Value = serde_json::from_str(&s.run("card --take release")).unwrap();
        assert!(replay["taken_at"].is_number());
        ack(s, &reply);
        assert!(
            s.run("monitor status")
                .contains(reply["batch"].as_str().unwrap())
        );
        assert!(poll(s)["batch"].is_null());
    });
}

// CI selects update:: when a release is available.
mod update {
    use super::*;

    #[test]
    fn reader_with_a_released_daemon() {
        let Some(before) = crate::scene::named("PEFLEET_BEFORE") else {
            eprintln!("not tested without PEFLEET_BEFORE");
            return;
        };
        play_on_one_terminal(|s| {
            s.call_by(before.as_ref());
            let version = s.run("--version");
            if !matches!(version.trim(), "pefleet 0.22.0" | "pefleet 0.23.0") {
                eprintln!("not testing the 0.22 to 0.23 transition with {version}");
                return;
            }
            s.set("PEFLEET_WAIT_HUMAN", "1");
            crate::inbox::goal_at_gate(s);
            s.run("monitor on");
            let daemon = s.daemon();
            s.wait_until("started", || daemons_started(s) == 1);
            s.update();
            if version.contains("0.22.0") {
                assert!(s.refused(POLL).contains("0.22.0"));
                s.call_by(before.as_ref());
                assert!(s.run("monitor status").contains("no offered batch"));
                let gate = poll(s);
                let bytes = read(&s.home().join("wait.json"));
                drop(daemon);
                s.update();
                let _new = s.daemon();
                s.wait_until("updated", || daemons_started(s) == 2);
                assert_eq!(poll(s), gate);
                assert_eq!(read(&s.home().join("wait.json")), bytes);
                ack(s, &gate);
                return;
            }
            assert!(
                s.run("monitor status")
                    .contains("version 0.23.0 (delivery-v1, next-conditions)")
            );
            let gate = poll(s);
            assert_eq!(gate["events"][0]["event"], "gate");
            s.call_by(before.as_ref());
            assert_eq!(poll(s), gate);
            ack(s, &gate);
        });
    }
}

#[test]
fn reader_rechecks_the_daemon_between_batches_of_one_watch() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_WAIT_HUMAN", "1");
        s.run("add a A");
        s.behave("a", "human");
        s.run("monitor on");
        let first = s.daemon();
        s.wait_until("park", || s.status("a") == "park");
        let base_only = |pid, version| {
            let file = s.home().join(format!("shipped/{pid}/monitor-reader.json"));
            let reader = json!({"schema":1,"pid":pid,"version":version,"features":["delivery-v1"]});
            write(&file, &reader.to_string());
        };
        base_only(first.pid(), "0.21.0");
        let (mut watch, output) = s.in_background_to("monitor watch", "notice");
        s.wait_until("ordinary offer", || read(&output).ends_with('\n'));
        let notice = read(&output);
        let id = notice.trim().strip_prefix("pefleet batch ").unwrap();
        assert!(s.run(&format!("monitor pending {id}")).contains("park"));
        drop(first);
        let second = s.daemon();
        s.wait_until("replacement", || daemons_started(s) == 2);
        base_only(second.pid(), "0.22.0");
        add_gated(s, "b");
        s.wait_until("gate", || s.status("b") == "gate");
        s.run(&format!("monitor ack {id}"));
        s.wait_until("checked gate", || {
            !watch.is_running() || read(&output) != notice
        });
        assert_eq!(read(&output), notice);
        assert_eq!(watch.ends(), Some(1));
        let why = read(&s.stage.stub.join("notice.complained"));
        assert!(
            why.contains("next-conditions") && why.contains("0.22.0"),
            "{why}"
        );
        let cursor = s.home().join("wait.json");
        let bytes = read(&cursor);
        assert!(s.refused(POLL).contains("next-conditions"));
        assert_eq!(read(&cursor), bytes);
        drop(second);
        let gate = poll(s);
        assert!(
            gate["events"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["event"] == "gate" && e["goal"] == "b")
        );
        ack(s, &gate);
    });
}

#[test]
fn claude_history_confirms_launch_and_send_back_without_warning() {
    for terminal in ["herdr", "rex"] {
        crate::scene::play_only_on(terminal, |s| {
            s.steps(&json!([{"name":"impl","prompt":"I"},{"name":"look","type":"gate"}]));
            write(&s.dir().join("long"), &"private-fixture\n".repeat(800));
            s.run("add a --prompt-file long --steps-file steps.json");
            news(s);
            s.behave("a", "history-user");
            s.run("tick");
            assert_eq!(s.status("a"), "running");
            assert_eq!(s.prompts("a"), 1);
            assert_eq!(s.goal("a")["prompt_sends"], 1);
            assert!(!news(s).contains("warning a"));
            s.finish("a");
            s.run("tick");
            s.run("reject a 'change it' --to impl");
            s.behave("a", "history-block");
            s.run("tick");
            assert_eq!(s.status("a"), "running");
            assert_eq!(s.prompts("a"), 2);
            assert!(!news(s).contains("warning a"));
            assert!(!s.log().contains("cannot confirm"));
            assert!(!s.log().contains("private-fixture"));
        });
    }
}

#[test]
fn claude_history_confirms_only_the_current_addition() {
    crate::scene::play_only_on("herdr", |s| {
        s.run("add a A");
        s.behave("a", "working");
        s.run("tick");
        s.transcript("a");
        news(s);
        let tell = "tell a private-fixture";
        s.behave("a", "history-queued");
        s.run(tell);
        assert!(!news(s).contains("warning a"));
        s.behave("a", "history-echo");
        let why = s.refused(tell);
        assert!(why.contains("recorded in the notes"));
        assert!(!why.contains("private-fixture"));
        assert_eq!(s.prompts("a"), 3);
        assert_eq!(s.status("a"), "running");
        let batch = s.run("wait --json --timeout-min 0");
        assert!(events(&batch).contains(&"warning a".to_string()));
        assert!(!batch.contains("private-fixture"));
        assert!(!s.log().contains("private-fixture"));

        s.set("PEFLEET_TRANSCRIPT", "0");
        s.behave("a", "history-user");
        s.refused(tell);
        assert_eq!(s.prompts("a"), 4);
        s.behave("a", "working");
        s.run(tell);
        assert_eq!(s.prompts("a"), 5);
    });
}

#[test]
fn claude_history_needs_a_new_copy_of_the_same_nudge() {
    for arrived in [false, true] {
        crate::scene::play_only_on("herdr", |s| {
            s.run("add a A");
            s.behave("a", "silent");
            s.run("tick");
            s.began_long_ago("a");
            let token = s.goal("a")["token"].clone();
            let old = json!({"type":"user","timestamp":"2025-01-01T00:00:00Z",
                "message":{"content":pefleet_kernel::text::STALL_IDLE}});
            let file = s.transcript_file("a");
            write(
                &file,
                &format!("{{\"request\":\"`{}`\"}}\n{old}\n", token.as_str().unwrap()),
            );
            news(s);
            s.behave("a", if arrived { "history-user" } else { "nodeliver" });
            s.run("tick");
            assert_eq!(s.prompts("a"), if arrived { 2 } else { 3 });
            assert_eq!(news(s).contains("warning a"), !arrived);
            assert_eq!(s.status("a"), if arrived { "running" } else { "park" });
        });
    }
}

fn bound_watch(s: &mut Scene, attempts: usize) -> (String, String) {
    s.set("CLAUDE_CODE_SESSION_ID", "original");
    s.run("monitor on");
    let state = s.home().canonicalize().unwrap();
    let binding: Value =
        serde_json::from_str(&s.run(&format!("monitor binding '{}'", state.display()))).unwrap();
    let epoch = binding["epoch"].as_str().unwrap();
    (
        format!(
            "monitor watch --bound '{}' --if-on {epoch} --max-attempts {attempts} --minutes 5",
            state.display()
        ),
        epoch.into(),
    )
}

fn bound_line(s: &Scene, path: &std::path::Path, index: usize) -> String {
    s.wait_until("bound notice", || read(path).lines().count() > index);
    let line = read(path);
    let ids = line
        .lines()
        .nth(index)
        .unwrap()
        .strip_prefix("pefleet wake ")
        .unwrap();
    assert_eq!(ids.len(), 65);
    ids.into()
}

#[test]
fn bound_native_monitor_collects_two_replies_and_revokes() {
    play_on_one_terminal(|s| {
        let (watch, _) = bound_watch(s, 2);
        crate::inbox::write_card(s, "Release?");
        s.run("card release card.json");
        crate::inbox::answer_in_the_file(s);
        let (mut listener, path) = s.in_background_to(&watch, "bound");
        let mut last = String::new();
        for index in 0..2 {
            let ids = bound_line(s, &path, index);
            let collect = format!("monitor collect {ids}");
            s.set("CLAUDE_CODE_SESSION_ID", "other");
            s.refused(&collect);
            s.set("CLAUDE_CODE_SESSION_ID", "original");
            let batch: Value = serde_json::from_str(&s.run(&collect)).unwrap();
            assert_eq!(batch["events"][0]["event"], "answer");
            assert!(!batch.to_string().contains("Why?"));
            let id = batch["batch"].as_str().unwrap();
            assert_ne!(last, id);
            last = id.into();
            let token = batch["token"].as_str().unwrap();
            s.refused(&format!("monitor ack {id}"));
            s.refused(&format!("monitor finish {ids} {token}"));
            assert!(s.run("monitor status").contains("Untaken card replies: 1"));
            let taken = s.run("card --take release");
            assert!(taken.contains(if index == 0 { "Why?" } else { "Which step?" }));
            let finish = format!("monitor finish {ids} {token} handled");
            assert_eq!(s.run(&finish).trim(), "Collected");
            s.refused(&finish);
            assert!(
                s.run("monitor status")
                    .contains(&format!("Last collected: {id}"))
            );
            if index == 0 {
                let (file, mut card) = crate::inbox::the_card(s);
                let at = card["answers"][0]["at"].clone();
                card["answers"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"answer":"text","text":"Which step?","at":at,"via":"inbox"}));
                write(&file, &card.to_string());
            }
        }
        listener.ends();
        assert_eq!(read(&path).lines().count(), 2);
        s.run("monitor off");
    });
}

#[test]
fn bound_old_offer_exposes_new_work_and_survives_competing_renewals() {
    play_on_one_terminal(|s| {
        let (watch, epoch) = bound_watch(s, 4);
        crate::inbox::write_card(s, "Release?");
        s.run("card release card.json");
        crate::inbox::answer_in_the_file(s);
        let old = poll(s);
        let (first, path) = s.in_background_to(&watch, "bound");
        let ids = bound_line(s, &path, 0);
        let run = ids.split_whitespace().next().unwrap();
        write(
            &s.home().join("pefleet.log"),
            "2026-12-13 10:00:00 PARK z: why\n",
        );
        let newer = bound_line(s, &path, 1);
        write(
            &s.home().join("pefleet.log"),
            "2026-12-13 10:00:00 PARK z: why\n2026-12-13 10:00:01 NUDGE z: ignore\n",
        );
        s.refused(&format!(
            "monitor ack {} --if-on {epoch}",
            old["batch"].as_str().unwrap()
        ));
        let seen: Value =
            serde_json::from_str(&s.run(&format!("monitor collect {newer}"))).unwrap();
        assert_eq!(seen["batch"], old["batch"]);
        assert_eq!(seen["later"][0]["goal"], "z");
        assert_eq!(seen["events"], old["events"]);
        let resume = format!("monitor watch --continue {run} 1 --if-on {epoch}");
        s.refused(&resume);
        drop(first);
        let (mut a, _) = s.in_background_to(&resume, "left");
        let (mut b, _) = s.in_background_to(&resume, "right");
        s.wait_until("one replacement", || a.is_running() != b.is_running());
        s.wait_until("new generation", || {
            s.run("monitor inspect").contains("\"generation\":2")
        });
        s.refused(&format!(
            "monitor finish {newer} {} pending",
            seen["token"].as_str().unwrap()
        ));
        let replay: Value =
            serde_json::from_str(&s.run(&format!("monitor collect {newer}"))).unwrap();
        s.run(&format!(
            "monitor finish {newer} {} pending",
            replay["token"].as_str().unwrap()
        ));
        s.wait_until("later offer", || {
            s.run("monitor inspect").contains("\"remaining\":1")
        });
        s.run(&format!("monitor revoke {run}"));
        a.ends();
        b.ends();
        assert_eq!(poll(s)["events"][0]["goal"], "z");
        assert!(s.run("monitor status").contains("Untaken card replies: 1"));
    });
}

#[test]
fn continuous_recovery_survives_restarts_and_breaks_only_on_failures() {
    crate::scene::play_with_fake_clock(|s| {
        let (finite, epoch) = bound_watch(s, 1);
        let command = finite.replace("--max-attempts 1 --minutes 5", "--continuous");
        let (mut listener, _) = s.in_background_to(&command, "continuous");
        s.wait_until("armed", || {
            assert!(listener.is_running());
            s.home().join("monitor-wake.json").exists()
        });
        let inspect = || -> Value { serde_json::from_str(&s.run("monitor inspect")).unwrap() };
        let state = inspect();
        assert_eq!(state["mode"], "continuous");
        let run = state["run"].as_str().unwrap();
        drop(listener);
        s.refused("monitor watch");
        for (generation, offset) in [(1, 5), (2, 20)] {
            let recover = format!("monitor recover {run} {generation} transient");
            s.run(&recover);
            let resume = format!("monitor watch --continue {run} {generation} --if-on {epoch}");
            s.refused(&resume);
            s.ahead(offset);
            let (mut a, _) = s.in_background_to(&resume, "left");
            let (mut b, _) = s.in_background_to(&resume, "right");
            s.wait_until("exclusive restart", || {
                a.is_running() != b.is_running() && inspect()["generation"] == generation + 1
            });
            assert_eq!(inspect()["failures"], generation);
        }
        s.run(&format!("monitor recover {run} 3 transient"));
        assert_eq!(inspect()["suspended"], "failures");
        s.ahead(100000);
        s.refused(&format!("monitor watch --continue {run} 3 --if-on {epoch}"));
        s.refused(&command);
        assert_eq!(s.notices_about("wake suspended"), 1);
        s.run("monitor off");
        s.run("monitor on");
        s.refused(&format!("monitor recover {run} 3 resume"));
    });
}

#[test]
fn continuous_native_batches_a_burst_and_stops_on_missing_progress() {
    crate::scene::play_with_fake_clock(|s| {
        let (finite, epoch) = bound_watch(s, 1);
        crate::inbox::write_card(s, "Release?");
        s.run("card release card.json");
        let command = finite.replace("--max-attempts 1 --minutes 5", "--continuous");
        s.refused(&format!("{command} --minutes 5"));
        let (mut listener, path) = s.in_background_to(&command, "notices");
        s.wait_until("initial scan", || {
            assert!(listener.is_running());
            s.home().join("wait.json").exists()
        });
        let log = s.home().join("pefleet.log");
        crate::inbox::answer_in_the_file(s);
        let first = "2026-12-13 10:00:00 PARK first: why\n";
        write(&log, first);
        let two = format!("{first}2026-12-13 10:00:01 PARK second: why\n");
        write(&log, &two);
        let ids = bound_line(s, &path, 0);
        let offer: Value = serde_json::from_str(&s.run(&format!("monitor collect {ids}"))).unwrap();
        assert_eq!(offer["count"], 3);
        s.ahead(15);
        s.run(&format!(
            "monitor finish {ids} {} pending pending pending",
            offer["token"].as_str().unwrap()
        ));
        drop(listener);
        let run = ids.split_whitespace().next().unwrap();
        s.run(&format!("monitor recover {run} 1 transient"));
        // A reminder loses its ordinary cursor key. Preserve the unchanged
        // answer but only notify for the unrelated fresh park after the gap.
        let cursor = s.home().join("wait.json");
        let mut position: Value = serde_json::from_str(&read(&cursor)).unwrap();
        position["answers"] = json!({});
        write(&cursor, &position.to_string());
        s.ahead(90000);
        write(&log, &format!("{two}2026-12-13 10:00:02 PARK later: why\n"));
        let (mut listener, path) = s.in_background_to(
            &format!("monitor watch --continue {run} 1 --if-on {epoch}"),
            "replacement",
        );
        let next = bound_line(s, &path, 0);
        let fresh: Value =
            serde_json::from_str(&s.run(&format!("monitor collect {next}"))).unwrap();
        assert_eq!(fresh["count"], 1);
        assert_eq!(fresh["events"][0]["goal"], "later");
        assert_ne!(ids, next);
        write(
            &log,
            &format!(
                "{two}2026-12-13 10:00:02 PARK later: why\n2026-12-13 10:00:03 PARK another: why\n"
            ),
        );
        s.ahead(90601);
        listener.ends();
        let info: Value = serde_json::from_str(&s.run("monitor inspect")).unwrap();
        assert_eq!(info["suspended"], "overdue");
        assert_eq!(read(&path).lines().count(), 1);
        assert_eq!(s.notices_about("wake suspended"), 1);
        s.run(&format!("monitor revoke {}", info["run"].as_str().unwrap()));
        s.refused(&command);
        assert_eq!(poll(s)["batch"], info["batch"]);
    });
}

fn inbox_decision(s: &Scene, id: &str, action: &str) {
    let since = s.goal(id)["gate_since"].clone();
    let mut verdict =
        json!({"goal":id,"gate":"review","since":since,"source":"inbox","verdict":action});
    if action == "reject" {
        verdict["feedback"] = json!("Private change");
    }
    s.verdict_file(&format!("inbox-{id}-{since}"), &verdict.to_string());
}

#[test]
fn decision_results_during_follow_survive_interruption() {
    crate::scene::play_with_fake_clock(|s| {
        no_daemon_needed(s);
        s.set("PEFLEET_MAX_PARALLEL", "4");
        for id in ["a", "b"] {
            add_gated(s, id);
        }
        s.run("tick");
        s.run("tick");
        s.run("monitor on");
        let (child, path) = s.in_background_to(FOLLOW, "stream");
        let batches = || {
            lines(&read(&path))
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .collect::<Vec<_>>()
        };
        s.wait_until("setup gates", || !batches().is_empty());
        ack(s, &batches()[0]);
        let at = now() + 2;
        write(&s.stage.stub.join("fixed"), &at.to_string());
        for id in ["a", "b"] {
            inbox_decision(s, id, "approve");
        }
        s.run("tick");
        for id in ["a", "b"] {
            assert_eq!(s.goal(id)["approvals"][0]["at"], at, "{}", s.log());
        }
        // A later visible event also ends the wait on versions missing both verdicts.
        s.verdict_file("invalid", "invalid");
        s.run("tick");
        s.wait_until("news", || batches().len() > 1);
        drop(child);
        let mut offer = poll(s);
        assert_eq!(offer, batches()[1]);
        let mut results = vec![];
        while !offer["batch"].is_null() {
            results.extend(
                offer["events"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|e| e["event"] == "decision_applied")
                    .cloned(),
            );
            ack(s, &offer);
            offer = poll(s);
        }
        assert_eq!(results.len(), 2, "{}", s.log());
        assert_ne!(
            results[0]["decision"]["decision_id"],
            results[1]["decision"]["decision_id"]
        );
        for id in ["a", "b"] {
            let e = results.iter().find(|e| e["goal"] == id).unwrap();
            assert_eq!(e["at"], at);
            assert_eq!(e["decision"]["step"], "review");
            assert_eq!(e["decision"]["next_step"], "impl");
            assert_eq!(e["decision"]["action"], "approved");
        }
    });
}

#[test]
fn decision_results_after_rework_without_a_listener() {
    play_on_one_terminal(|s| {
        no_daemon_needed(s);
        add_gated(s, "a");
        s.run("tick");
        s.run("tick");
        inbox_decision(s, "a", "reject");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "gate");
        inbox_decision(s, "a", "approve");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
        s.run("rm a");
        assert_eq!(news(s), "decision_applied a,decision_applied a");
        s.run("monitor on");
        let batch = poll(s);
        assert!(!batch.to_string().contains("Private change"));
        assert_eq!(batch["events"][0]["decision"]["action"], "rejected");
        assert_eq!(batch["events"][0]["decision"]["next_step"], "design");
        assert_eq!(batch["events"][1]["decision"]["action"], "approved");
        ack(s, &batch);
        assert!(poll(s)["batch"].is_null());
    });
}

#[test]
fn decision_results_distinguish_answers_from_rejections() {
    play_on_one_terminal(|s| {
        add_gated(s, "a");
        s.run("tick");
        s.run("tick");
        let since = s.goal("a")["gate_since"].clone();
        let verdict = json!({"source":"inbox","goal":"a","gate":"review","since":since,
            "verdict":"reject","inbox_text":"Private answer","feedback":"Private answer and questions"});
        s.verdict_file(&format!("inbox-a-{since}"), &verdict.to_string());
        s.run("tick");
        let said = s.run("wait --json --timeout-min 0");
        assert!(!said.contains("Private answer"));
        assert!(said.contains("\"action\":\"answered\""), "{said}");
    });
}

#[test]
fn decision_results_stay_pending_after_bound_collection() {
    play_on_one_terminal(|s| {
        no_daemon_needed(s);
        let (watch, epoch) = bound_watch(s, 4);
        add_gated(s, "a");
        s.run("tick");
        s.run("tick");
        inbox_decision(s, "a", "reject");
        s.run("tick");
        let (listener, path) = s.in_background_to(&watch, "bound-results");
        let ids = bound_line(s, &path, 0);
        let run = ids.split_whitespace().next().unwrap();
        let collect = format!("monitor collect {ids}");
        s.set("CLAUDE_CODE_SESSION_ID", "other");
        s.refused(&collect);
        s.set("CLAUDE_CODE_SESSION_ID", "original");
        let first: Value = serde_json::from_str(&s.run(&collect)).unwrap();
        assert_eq!(first["events"][0]["event"], "decision_applied");
        assert!(!first.to_string().contains("Private change"));
        drop(listener);
        s.run("tick");
        inbox_decision(s, "a", "approve");
        s.run("tick");
        let (replacement, _) = s.in_background_to(
            &format!("monitor watch --continue {run} 1 --if-on {epoch}"),
            "again",
        );
        s.wait_until("replacement", || {
            s.run("monitor inspect").contains("\"generation\":2")
        });
        let replay: Value = serde_json::from_str(&s.run(&collect)).unwrap();
        assert_eq!(replay["batch"], first["batch"]);
        assert_eq!(replay["events"], first["events"]);
        let later = replay["later"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["event"] == "decision_applied")
            .unwrap();
        assert_eq!(later["decision"]["action"], "approved");
        s.run(&format!(
            "monitor finish {ids} {} handled",
            replay["token"].as_str().unwrap()
        ));
        s.run(&format!("monitor revoke {run}"));
        drop(replacement);
        let next = poll(s);
        assert!(next["events"].as_array().unwrap().contains(later));
        ack(s, &next);
        assert!(poll(s)["batch"].is_null());
    });
}

#[test]
fn decision_results_page_through_a_log_replacement() {
    play_on_one_terminal(|s| {
        no_daemon_needed(s);
        s.run("monitor on");
        let mut queue: Value = serde_json::from_str(&read(&s.stage.queue())).unwrap();
        let entry = json!({"goal":"a","at":1,"step":"review","kind":"gate","since":1,
            "route":"inbox","action":"approved","state":"done","next_step":null});
        queue["decision_results_v1"] = json!(vec![entry; 130]);
        write(&s.stage.queue(), &queue.to_string());
        let log = s.home().join("pefleet.log");
        write(&log, "2026-12-13 10:00:00 INFO initial\n");
        let mut seen = 0;
        for size in [64, 64, 2] {
            let batch = poll(s);
            let events = batch["events"].as_array().unwrap();
            assert_eq!(events.len(), size);
            for e in events {
                seen += 1;
                assert_eq!(e["decision"]["decision_id"], seen.to_string());
            }
            ack(s, &batch);
            write(&log, "2026-12-13 10:00:01 INFO replaced\n");
        }
        assert!(poll(s)["batch"].is_null());
    });
}

#[test]
fn continuous_hint_repairs_interrupted_finish_only_for_the_original_host() {
    crate::scene::play_with_fake_clock(|s| {
        let (finite, epoch) = bound_watch(s, 1);
        let command = finite.replace("--max-attempts 1 --minutes 5", "--continuous --shared-hint");
        let host = "a".repeat(64);
        s.set("PEFLEET_WAKE_HOST", &host);
        let (listener, path) = s.in_background_to(&command, "reader");
        s.wait_until("reader ready", || read(&path).starts_with("pefleet ready"));
        write(
            &s.home().join("pefleet.log"),
            "2026-12-13 10:00:00 PARK first: why\n",
        );
        let ids = bound_line(s, &path, 1);
        let run = ids.split_whitespace().next().unwrap();
        let recover = format!("monitor recover {run} 1 auto-reader");
        s.refused(&recover);
        let offer: Value = serde_json::from_str(&s.run(&format!("monitor collect {ids}"))).unwrap();
        let record = s.home().join("monitor-wake.json");
        let mut reading: Value = serde_json::from_str(&read(&record)).unwrap();
        s.run(&format!(
            "monitor finish {ids} {} pending",
            offer["token"].as_str().unwrap()
        ));
        drop(listener);
        // Recreate the crash window after ack_locked but before the final save.
        let done: Value = serde_json::from_str(&read(&record)).unwrap();
        reading["records"] = done["records"].clone();
        write(&record, &reading.to_string());
        s.set("PEFLEET_WAKE_HOST", &"b".repeat(64));
        s.refused(&recover);
        assert_eq!(read(&record), reading.to_string());
        s.set("PEFLEET_WAKE_HOST", &host);
        s.run(&recover);
        let repaired: Value = serde_json::from_str(&s.run("monitor inspect")).unwrap();
        assert_eq!(repaired["confirmed"], offer["batch"]);
        assert_eq!(repaired["phase"], "quiet");
        assert_eq!(repaired["records"], done["records"]);
        assert_eq!(repaired["failures"], 1);
        s.run(&recover);
        s.ahead(5);
        let resume = format!("monitor watch --continue {run} 1 --if-on {epoch}");
        let (reader, path) = s.in_background_to(&resume, "replacement");
        s.wait_until("continued", || read(&path).starts_with("pefleet ready"));
        s.refused(&recover);
        s.refused("monitor watch");
        s.run("monitor off");
        drop(reader);
        s.run("monitor on");
        s.refused(&format!("monitor recover {run} 2 auto-reader"));
    });
}
