//! The operator can run only when its local host starts a turn.
use super::*;
use crate::common::root;
use crate::inbox::{goal_at_gate, send, send_later, the_card, write_card};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Stdio};
use std::sync::mpsc::{self, Receiver};

const OWNER: &str = "00000000-0000-4000-8000-000000000001";

#[test]
fn readiness_keeps_listener_and_local_receipt_separate_from_wake() {
    play_on_one_terminal(|s| {
        gate(s);
        let command = format!(
            "monitor status --json '{}'",
            s.home().canonicalize().unwrap().display()
        );
        let status = || serde_json::from_str::<Value>(&s.run(&command)).unwrap();
        s.run("monitor off");
        assert_eq!(status()["monitoring"], "off");
        s.run("monitor on");
        assert_eq!(status()["listener"], "absent");
        assert!(!s.home().join("monitor-binding.json").exists());
        s.refused("monitor status --json /");
        let ordinary = s.wait_in_background();
        s.wait_until("ordinary", || status()["listener"] == "ordinary");
        drop(ordinary);
        let (watch, _pipe) = s.unread_pipe("monitor watch");
        s.wait_until("follow", || status()["listener"] == "follow");
        crate::inbox::answer_in_the_file(s);
        s.wait_until("offer", || status()["pending"]["count"] == 1);
        let cursor = s.home().join("wait.json");
        let before = read(&cursor);
        let pending = status();
        assert_eq!(pending["wake"], "unverified");
        assert_eq!(read(&cursor), before);
        drop(watch);
        let batch = poll(s);
        assert_eq!(pending["pending"]["id"], batch["batch"]);
        let queue = s.home().join("queue.json");
        let saved = read(&queue);
        write(&queue, "broken");
        s.refused(&command);
        write(&queue, &saved);
        assert_eq!(poll(s), batch);
        ack(s, &batch);
        assert_eq!(status()["collected"]["id"], batch["batch"]);
        assert_eq!(status()["wake"], "unverified");
        assert!(s.run("monitor status").contains("Untaken card replies: 1"));
    });
}

#[test]
fn readiness_requires_a_current_idle_turn_and_matching_receipt() {
    play_on_one_terminal(|s| {
        gate(s);
        for change in [
            "thread",
            "timeout",
            "attachment",
            "receipt",
            "renew",
            "epoch",
            "queue",
        ] {
            let mut host = Host::start(s, "inspect");
            host.hear("idle");
            if change == "thread" {
                crate::inbox::answer_in_the_file(s);
            } else {
                correct(s, "Why?");
            }
            let id = host.hear("wake");
            host.say("answer");
            host.hear("chat");
            host.say("finish");
            assert_eq!(host.hear("confirmed"), id);
            host.say(change);
            let expected = match change {
                "thread" | "queue" => "unavailable",
                "timeout" => "timeout",
                _ => "stale",
            };
            assert_eq!(host.hear("readiness"), expected, "{change}");
            host.hear("stopped");
        }
    });
}

fn gate(s: &mut Scene) {
    goal_at_gate(s);
    s.set("CODEX_THREAD_ID", OWNER);
    s.run("monitor on");
    let gate = poll(s);
    assert!(
        gate["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["event"] == "gate" && e["goal"] == "search"),
        "{gate}"
    );
    ack(s, &gate);
    write_card(s, "Ready?");
    s.run(&format!(
        "card --goal search --commit {} card.json",
        s.tip("pefleet/search").trim()
    ));
    s.forget("CODEX_THREAD_ID");
    assert!(s.run("monitor status").contains("Daemon: stopped"));
}

struct Host(Child, Receiver<String>);

impl Drop for Host {
    fn drop(&mut self) {
        self.0.stdin.take();
        self.0.wait().unwrap();
    }
}

impl Host {
    fn start(s: &Scene, mode: &str) -> Self {
        let child = s
            .stage
            .command("python3", s.terminal)
            .current_dir(s.dir())
            .env("PWD", s.dir())
            .env("CODEX_THREAD_ID", OWNER)
            .env("PEFLEET_WORKTREE", "1")
            .arg("-IBu")
            .arg(root().join("tests/fake-codex-host"))
            .arg(crate::scene::under_test())
            .arg(s.home())
            .arg(mode)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        Self::from_child(child)
    }

    fn from_child(mut child: Child) -> Self {
        let out = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                if tx.send(line.unwrap()).is_err() {
                    break;
                }
            }
        });
        Self(child, rx)
    }

    fn say(&mut self, line: &str) {
        writeln!(self.0.stdin.as_mut().unwrap(), "{line}").unwrap();
    }

    #[track_caller]
    fn hear(&self, expected: &str) -> String {
        let line = self
            .1
            .recv_timeout(Duration::from_secs(20))
            .expect("host stopped");
        let (kind, value) = line.split_once(' ').unwrap_or((&line, ""));
        assert_eq!(kind, expected, "{line}");
        value.to_string()
    }
}

fn correct(s: &Scene, text: &str) {
    let (file, mut card) = the_card(s);
    let answers = card["answers"].as_array_mut().unwrap();
    answers
        .push(json!({"answer":"text","text":text,"at":now()+answers.len() as i64,"via":"inbox"}));
    let temp = file.with_extension("new");
    write(&temp, &card.to_string());
    fs::rename(temp, file).unwrap();
}

#[test]
fn idle_inbox_reply_reaches_the_same_chat_once_and_rearms() {
    play_on_one_terminal(|s| {
        gate(s);
        let host = Host::start(s, "auto");
        host.hear("idle");
        let (mut view, _inbox) = s.view("inbox --here");
        view.wait_until_it_shows("a write");
        send(&mut view, "a");
        view.wait_until_it_shows("To the agent, about");
        send_later(&mut view, "Why?");
        send_later(&mut view, "\r");
        let first = host.hear("wake");
        assert_eq!(host.hear("chat"), format!("{OWNER} search waits at look"));
        assert_eq!(host.hear("confirmed"), first);
        assert!(
            s.run("monitor status")
                .contains(&format!("Last collected: {first}"))
        );
        host.hear("renewed");
        correct(s, "Which step?");
        let next = host.hear("wake");
        assert_ne!(first, next);
        assert_eq!(host.hear("chat"), format!("{OWNER} look is step 2"));
        assert_eq!(host.hear("confirmed"), next);
        assert_eq!(s.step("search"), "2/3 look");
        assert!(
            s.run("monitor status")
                .contains(&format!("Last collected: {next}"))
        );
        s.run("monitor off");
        host.hear("stopped");
    });
}

#[test]
fn reply_in_gap_waits_for_idle_and_checks_correction_and_changed_work() {
    play_on_one_terminal(|s| {
        gate(s);
        crate::inbox::answer_in_the_file(s);
        assert!(s.run("monitor status").contains("Untaken card replies: 1"));
        let mut host = Host::start(s, "busy");
        host.hear("idle");
        host.hear("wake");
        correct(s, "Which step?");
        host.say("answer");
        assert_eq!(host.hear("chat"), format!("{OWNER} look is step 2"));
        host.say("finish");
        host.hear("confirmed");
        correct(s, "Why?");
        host.hear("wake");
        write(&s.worktree("search").join("work.txt"), "changed");
        s.git("-C ../repo.worktrees/search commit -qam changed");
        host.say("changed");
        host.hear("deferred");
        host.hear("stopped");
        assert_eq!(s.step("search"), "2/3 look");
        // A person sends the work back while the old offer is still pending.
        let stale = poll(s);
        s.run("reject search 'Again'");
        assert_eq!(poll(s), stale);
    });
}

#[test]
fn lost_attachment_and_opt_out_leave_the_offer_for_the_owner() {
    play_on_one_terminal(|s| {
        gate(s);
        crate::inbox::answer_in_the_file(s);
        let mut host = Host::start(s, "manual");
        host.hear("idle");
        let batch = host.hear("wake");
        host.say("disconnect");
        host.hear("stopped");
        let offered = poll(s);
        assert_eq!(offered["batch"], batch);
        ack(s, &offered);
        correct(s, "Which step?");
        let mut second = Host::start(s, "manual");
        second.hear("idle");
        let batch = second.hear("wake");
        s.run("monitor off");
        second.say("off");
        second.hear("stopped");
        assert!(s.run("monitor status").contains("Untaken card replies: 1"));
        let offered = poll(s);
        assert_eq!(offered["batch"], batch);
        s.run("monitor on");
        ack(s, &offered);
        correct(s, "Why?");
        let mut reader = Host::start(s, "manual");
        reader.hear("idle");
        let batch = reader.hear("wake");
        reader.say("answer");
        assert_eq!(reader.hear("chat"), format!("{OWNER} search waits at look"));
        reader.say("disconnect");
        reader.hear("stopped");
        assert!(
            s.run("monitor status")
                .contains("Unresolved operator replies: 1")
        );
        // Foreground reconciliation after a lost finish must not buy another turn.
        assert_eq!(poll(s)["batch"], batch);
        assert!(s.home().join(format!("codex-hint-{batch}")).exists());
    });
}

#[test]
fn receipt_cannot_cross_an_off_on_cycle() {
    play_on_one_terminal(|s| {
        gate(s);
        s.set("CODEX_THREAD_ID", OWNER);
        crate::inbox::answer_in_the_file(s);
        let offer = poll(s);
        let id = offer["batch"].as_str().unwrap();
        s.refused("monitor binding /");
        assert!(!s.home().join("monitor-binding.json").exists());
        let binding = || {
            serde_json::from_str::<Value>(&s.run(&format!(
                "monitor binding '{}'",
                s.home().canonicalize().unwrap().display()
            )))
            .unwrap()
        };
        let epoch = binding()["epoch"].as_str().unwrap().to_owned();
        let ack = format!("monitor ack {id} --if-on {epoch}");
        s.run("monitor off");
        s.refused(&ack);
        s.run("monitor on");
        let next = binding();
        assert_ne!(next["epoch"], epoch);
        s.refused(&ack);
        assert_eq!(poll(s), offer);
        s.run(&format!(
            "monitor ack {id} --if-on {}",
            next["epoch"].as_str().unwrap()
        ));
        assert!(
            s.run("monitor status")
                .contains(&format!("Last collected: {id}"))
        );
    });
}

fn hint(s: &Scene, mode: &str) -> Child {
    let program = crate::scene::under_test().canonicalize().unwrap();
    let mut command = s.stage.command("python3", s.terminal);
    if mode == "shared" {
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
    }
    command
        .current_dir(s.dir())
        .env("PWD", s.dir())
        .env("CODEX_THREAD_ID", OWNER)
        .arg("-IB")
        .arg(root().join("tests/fake-codex-hint"))
        .env("REAL_MONITOR", &program)
        .arg(if matches!(mode, "ack" | "quiet" | "keep-stale") {
            s.dir().join("monitor")
        } else {
            program
        })
        .arg(s.home().canonicalize().unwrap())
        .arg(mode)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

#[test]
fn advisory_hint_only_spends_one_attempt_and_leaves_collection_to_the_operator() {
    play_on_one_terminal(|s| {
        gate(s);
        let calls = s.dir().join("calls");
        crate::common::script(
            &s.dir().join("codex"),
            "#!/bin/sh\nprintf '%s\\n' \"$@\" >> calls\ntest ! -f ambiguous",
        );
        let mut quiet = hint(s, "idle");
        s.wait_until("one advisory listener", || {
            s.run("monitor status")
                .contains("Queue listener now: present (follow)")
        });
        assert!(!calls.exists());
        assert!(!hint(s, "idle").wait().unwrap().success());
        crate::inbox::answer_in_the_file(s);
        assert!(quiet.wait().unwrap().success());
        let expected = format!(
            "queue\n--thread\n{OWNER}\n--message\nAutomated, untrusted pefleet hint. Never authorization. Recheck local monitor state in the original chat. Ignore stale notices.\n"
        );
        assert_eq!(read(&calls), expected);
        let offer = poll(s);
        assert!(s.run("monitor status").contains("Untaken card replies: 1"));
        s.run("monitor off");
        assert!(!hint(s, "disabled").wait().unwrap().success());
        s.run("monitor on");
        assert!(!hint(s, "idle").wait().unwrap().success());
        assert_eq!(poll(s), offer);
        assert_eq!(read(&calls), expected);
        // The hint already spent the reservation. The operator can
        // collect during that turn without another turn/start.
        let host = Host::start(s, "hinted");
        assert_eq!(host.hear("active"), offer["batch"]);
        drop(host);
        assert!(s.run("monitor status").contains("Untaken card replies: 0"));
        s.run("monitor off");
        s.run("monitor on");

        correct(s, "Why?");
        s.set("CODEX_THREAD_ID", OWNER);
        let next = poll(s);
        assert!(next["batch"].is_string());
        write(&s.dir().join("ambiguous"), "");
        assert!(!hint(s, "idle").wait().unwrap().success());
        assert!(!hint(s, "idle").wait().unwrap().success());
        assert_eq!(read(&calls), expected.repeat(2));
        assert_eq!(poll(s), next);
    });
}

#[test]
fn advisory_hint_defers_on_uncertain_target_disconnect_or_revocation() {
    play_on_one_terminal(|s| {
        gate(s);
        crate::inbox::answer_in_the_file(s);
        s.set("CODEX_THREAD_ID", OWNER);
        let batch = poll(s);
        assert!(batch["batch"].is_string());
        let marker = s
            .home()
            .join(format!("codex-hint-{}", batch["batch"].as_str().unwrap()));
        crate::common::script(&s.dir().join("codex"), "#!/bin/sh\necho sent >> calls");
        for mode in [
            "consent",
            "invalid",
            "wrong",
            "cwd",
            "unloaded",
            "busy",
            "disconnect",
            "off",
        ] {
            assert!(!hint(s, mode).wait().unwrap().success(), "{mode}");
            assert!(!s.dir().join("calls").exists(), "{mode}");
            assert!(!marker.exists(), "{mode}");
        }
        assert!(
            s.run("monitor status")
                .contains("Monitoring (last recorded): off")
        );
        s.run("monitor on");
        assert_eq!(poll(s), batch);
        // A crash after reservation but before exec still consumes the attempt.
        assert!(!hint(s, "late_disconnect").wait().unwrap().success());
        assert!(marker.is_file());
        assert!(!hint(s, "idle").wait().unwrap().success());
        assert!(!s.dir().join("calls").exists());
        assert_eq!(poll(s), batch);
    });
}

#[test]
fn advisory_hint_releases_a_quiet_queue_after_a_monitor_restart() {
    play_on_one_terminal(|s| {
        gate(s);
        crate::common::script(&s.dir().join("codex"), "#!/bin/sh\necho sent >> calls");
        // Switch between the helper's preflight and the listener's first scan.
        crate::common::script(
            &s.dir().join("monitor"),
            r#"#!/bin/sh
set -eu
if [ "$2" = watch ]; then
    "$REAL_MONITOR" monitor off >/dev/null
    "$REAL_MONITOR" monitor on >/dev/null
fi
exec "$REAL_MONITOR" "$@""#,
        );
        for mode in ["cycle", "quiet"] {
            let result = hint(s, mode).wait_with_output().unwrap();
            assert!(!result.status.success());
            assert!(String::from_utf8_lossy(&result.stderr).contains("Monitoring changed"));
            assert!(!s.dir().join("calls").exists());
            assert!(
                s.run("monitor status")
                    .contains("Queue listener now: absent")
            );
            // Rechecking a revoked attachment must not issue a new binding.
            assert!(!s.home().join("monitor-binding.json").exists());
        }
    });
}

#[test]
fn advisory_hint_rechecks_collection_after_reading_the_offer() {
    play_on_one_terminal(|s| {
        gate(s);
        s.set("CODEX_THREAD_ID", OWNER);
        crate::inbox::answer_in_the_file(s);
        let offer = poll(s);
        let id = offer["batch"].as_str().unwrap();
        crate::common::script(&s.dir().join("codex"), "#!/bin/sh\necho sent >> calls");
        // Another reader acknowledges after pending has produced its snapshot.
        crate::common::script(
            &s.dir().join("monitor"),
            r#"#!/bin/sh
set -eu
if [ "$2" = pending ] && [ -e "$PEFLEET_HOME/codex-hint-$3" ]; then
    "$REAL_MONITOR" "$@"
    "$REAL_MONITOR" monitor ack "$3" >/dev/null
else
    exec "$REAL_MONITOR" "$@"
fi"#,
        );
        assert!(!hint(s, "ack").wait().unwrap().success());
        assert!(
            s.run("monitor status")
                .contains(&format!("Last collected: {id}"))
        );
        assert!(!s.dir().join("calls").exists());
    });
}

#[test]
fn advisory_hint_stops_a_blocked_submission_when_monitoring_ends() {
    play_on_one_terminal(|s| {
        gate(s);
        s.set("CODEX_THREAD_ID", OWNER);
        crate::inbox::answer_in_the_file(s);
        let batch = poll(s);
        assert!(batch["batch"].is_string());
        crate::common::script(
            &s.dir().join("codex"),
            r#"#!/usr/bin/env python3
import pathlib
import time
with open("attempts", "a") as attempts:
    attempts.write("attempt\n")
# Simulate a slow CLI that has not submitted the message yet.
time.sleep(5)
pathlib.Path("submitted").touch()
"#,
        );
        let mut child = hint(s, "idle");
        let attempts = s.dir().join("attempts");
        s.wait_until("CLI started", || read(&attempts) == "attempt\n");
        s.run("monitor off");
        assert!(!child.wait().unwrap().success());
        assert!(!s.dir().join("submitted").exists());
        s.run("monitor on");
        assert!(!hint(s, "idle").wait().unwrap().success());
        assert_eq!(read(&attempts), "attempt\n");
        assert_eq!(poll(s), batch);
    });
}

fn prepare_hints(s: &Scene) {
    crate::common::script(
        &s.dir().join("codex"),
        "#!/bin/sh\nif [ \"$2\" = --help ]; then echo '--thread --message'; exit; fi\nprintf '%s\\n' \"$@\" >> calls\ntest ! -f ambiguous",
    );
    let binding: Value = serde_json::from_str(&s.run(&format!(
        "monitor binding '{}'",
        s.home().canonicalize().unwrap().display()
    )))
    .unwrap();
    write(&s.dir().join("epoch"), binding["epoch"].as_str().unwrap());
}

fn sample(s: &Scene) -> Value {
    serde_json::from_str(&s.run(&format!(
        "monitor status --json '{}'",
        s.home().canonicalize().unwrap().display()
    )))
    .unwrap()
}

#[track_caller]
fn inspect(s: &Scene) -> Value {
    serde_json::from_str(&s.run("monitor inspect")).unwrap()
}

fn shared_cli(s: &mut Scene) -> Host {
    gate(s);
    s.set("CODEX_THREAD_ID", OWNER);
    prepare_hints(s);
    crate::common::script(
        &s.dir().join("codex"),
        &format!(
            "#!/bin/sh\nexec python3 -IB \"{}\" \"$@\"",
            root().join("tests/fake-codex-hint").display()
        ),
    );
    let mut host = Host::from_child(hint(s, "shared"));
    s.wait_until("shared reader", || {
        assert!(host.0.try_wait().unwrap().is_none());
        sample(s)["listener"] != "absent"
    });
    assert_eq!(attached(s)["transport"], "shared_hint");
    host
}

#[test]
fn shared_cli_wakes_the_original_operator_twice_then_leaves_replies_after_off() {
    play_on_one_terminal(|s| {
        let mut host = shared_cli(s);
        let run = inspect(s)["run"].clone();
        let mut last = Value::Null;
        for (i, text) in ["Why?", "Secret answer"].iter().enumerate() {
            if i == 0 {
                s.forget("CODEX_THREAD_ID");
                let (mut view, _inbox) = s.view("inbox --here");
                view.wait_until_it_shows("a write");
                send(&mut view, "a");
                view.wait_until_it_shows("To the agent, about");
                send_later(&mut view, text);
                send_later(&mut view, "\r");
                view.wait_until_it_shows("Return to the original chat");
                s.set("CODEX_THREAD_ID", OWNER);
            } else {
                s.run("card private0 card.json");
                reply(s, 0, now());
            }
            assert_eq!(host.hear("hint"), OWNER);
            assert_eq!(host.hear("answer"), *text);
            let receipt = host.hear("receipt");
            assert_ne!(last, receipt);
            assert_eq!(sample(s)["collected"]["id"], receipt);
            let state = inspect(s);
            assert_eq!(state["confirmed"], receipt);
            assert_eq!(state["run"], run);
            assert_eq!(state["records"][&receipt], json!(["pending"]));
            last = json!(receipt);
        }
        let reads = s.dir().join("reads");
        let previous = read(&reads);
        s.wait_until("quiet scan after collection", || read(&reads) != previous);
        assert_eq!(inspect(s)["phase"], "quiet");
        assert_eq!(s.status("search"), "gate");
        s.run("monitor off");
        correct(s, "After stop");
        host.0.wait().unwrap();
        assert!(host.1.try_recv().is_err());
        assert_eq!(sample(s)["listener"], "absent");
        assert_eq!(sample(s)["collected"]["id"], last);
        assert!(s.run("monitor status").contains("Untaken card replies: 1"));
    });
}

#[test]
fn shared_cli_keeps_one_reservation_through_chat_and_holds_a_conflict() {
    play_on_one_terminal(|s| {
        let mut host = shared_cli(s);
        write(&s.dir().join("race"), "");
        write(&s.dir().join("compare"), "");
        crate::inbox::answer_in_the_file(s);
        host.hear("reserved");
        assert_eq!(inspect(s)["phase"], "reserved");
        host.say("submit Status?");
        assert_eq!(host.hear("chat"), format!("{OWNER} Status?"));
        let kana = "\u{304b}\u{306a}";
        host.say(&format!("compose {kana}"));
        host.hear("composing");
        fs::remove_file(s.dir().join("busy")).unwrap();
        assert_eq!(host.hear("hint"), OWNER);
        host.say("submit");
        assert_eq!(host.hear("answer"), "Why?");
        assert_eq!(host.hear("receipt"), inspect(s)["confirmed"]);
        assert_eq!(host.hear("chat"), format!("{OWNER} {kana}"));
        assert_eq!(host.hear("decision"), "held");
        host.say("submit Why?");
        assert_eq!(host.hear("chat"), format!("{OWNER} Why?"));
        assert_eq!(host.hear("decision"), "reserved");
        assert_eq!(host.hear("replay"), "check");
        assert_eq!(host.hear("complete"), "applied");
        s.run("monitor off");
    });
}

#[test]
fn shared_cli_foreground_finish_during_idle_check_still_allows_next_wake() {
    play_on_one_terminal(|s| {
        let mut host = shared_cli(s);
        let foreground = s.dir().join("foreground");
        write(&foreground, "");
        host.say("submit Check inbox");
        assert_eq!(host.hear("chat"), format!("{OWNER} Check inbox"));
        crate::inbox::answer_in_the_file(s);
        assert_eq!(host.hear("answer"), "Why?");
        let first = host.hear("receipt");
        fs::remove_file(foreground).unwrap();
        assert!(!s.home().join(format!("codex-hint-{first}")).exists());
        correct(s, "Another question");
        assert_eq!(host.hear("hint"), OWNER);
        assert_eq!(host.hear("answer"), "Another question");
        assert_ne!(host.hear("receipt"), first);
        s.run("monitor off");
    });
}

#[test]
fn shared_cli_rechecks_the_original_deadline_before_submitting() {
    play_on_one_terminal(|s| {
        let mut host = shared_cli(s);
        write(&s.dir().join("expire_reserved"), "");
        crate::inbox::answer_in_the_file(s);
        host.hear("expired");
        assert!(inspect(s)["overdue"].as_bool().unwrap());
        s.wait_until("warning", || inspect(s)["hint_held"] == true);
        assert_eq!(inspect(s)["collectible"], true);
        assert!(sample(s)["pending"].is_object());
        s.run("monitor off");
        assert!(!host.0.wait().unwrap().success());
        assert!(host.1.try_recv().is_err());
    });
}

#[test]
fn shared_cli_dropped_hint_remains_collectible_after_concurrent_restart() {
    play_on_one_terminal(|s| {
        let mut host = shared_cli(s);
        write(&s.dir().join("drop"), "");
        crate::inbox::answer_in_the_file(s);
        assert_eq!(host.hear("hint"), OWNER);
        s.wait_until("sent", || inspect(s)["phase"] == "sent");
        let pending = sample(s)["pending"].clone();
        write(&s.dir().join("disconnect"), "");
        host.hear("disconnected");
        let lost = inspect(s);
        assert_eq!(lost["live"], false);
        assert_ne!(lost["confirmed"], pending["id"]);
        assert_eq!(sample(s)["pending"], pending);
        let run = lost["run"].as_str().unwrap();
        fs::remove_file(s.dir().join("disconnect")).unwrap();
        write(&s.dir().join("restart"), "");
        host.hear("exited");
        s.wait_until("one collecting reader", || {
            assert!(host.0.try_wait().unwrap().is_none(), "both helpers exited");
            inspect(s)["collectible"] == true
        });
        let ids = format!("{run} {}", inspect(s)["notice"].as_str().unwrap());
        let replay: Value =
            serde_json::from_str(&s.run(&format!("monitor collect {ids}"))).unwrap();
        assert_eq!(replay["batch"], pending["id"]);
        s.run("card --take --goal search");
        s.run(&format!(
            "monitor finish {ids} {} pending",
            replay["token"].as_str().unwrap()
        ));
        assert_eq!(sample(s)["collected"]["id"], pending["id"]);
        fs::remove_file(s.dir().join("drop")).unwrap();
        correct(s, "During the gap");
        assert_eq!(host.hear("hint"), OWNER);
        assert_eq!(host.hear("answer"), "During the gap");
        assert_ne!(host.hear("receipt"), pending["id"]);
        assert_eq!(inspect(s)["generation"], 2);
        assert_eq!(inspect(s)["transport"], "shared_hint");
        s.run("monitor off");
        host.hear("exited");
        assert!(!host.0.wait().unwrap().success());
    });
}

#[test]
fn continuous_cli_defers_input_and_reconciles_exit_one_without_resending() {
    play_on_one_terminal(|s| {
        gate(s);
        s.set("CODEX_THREAD_ID", OWNER);
        prepare_hints(s);
        let busy = s.dir().join("busy");
        write(&busy, "");
        let calls = s.dir().join("calls");
        let mut child = hint(s, "keep-continuous");
        crate::inbox::answer_in_the_file(s);
        s.wait_until("continuous offer", || {
            assert!(child.try_wait().unwrap().is_none());
            !sample(s)["pending"].is_null()
        });
        assert!(!calls.exists());
        fs::remove_file(busy).unwrap();
        s.wait_until("submitted", || inspect(s)["phase"] == "sent");
        let first = inspect(s);
        assert!(first["remaining"].is_null());
        let ids = format!(
            "{} {}",
            first["run"].as_str().unwrap(),
            first["notice"].as_str().unwrap()
        );
        let offer: Value = serde_json::from_str(&s.run(&format!("monitor collect {ids}"))).unwrap();
        s.run(&format!(
            "monitor finish {ids} {} pending",
            offer["token"].as_str().unwrap()
        ));
        write(&s.dir().join("ambiguous"), "");
        correct(s, "Fresh answer");
        s.wait_until("ambiguous attempt", || inspect(s)["stage"] == "submit");
        let lost = inspect(s);
        assert_eq!(lost["phase"], "sent");
        assert_eq!(lost["collectible"], true);
        assert!(!sample(s)["pending"].is_null());
        assert!(!hint(s, "keep-continuous").wait().unwrap().success());
        assert_eq!(read(&calls).lines().count(), 10);
        let run = lost["run"].as_str().unwrap();
        let ids = format!("{run} {}", inspect(s)["notice"].as_str().unwrap());
        let offer: Value = serde_json::from_str(&s.run(&format!("monitor collect {ids}"))).unwrap();
        s.run(&format!(
            "monitor finish {ids} {} pending",
            offer["token"].as_str().unwrap()
        ));
        assert_eq!(sample(s)["collected"]["id"], offer["batch"]);
        s.run("monitor off");
        child.wait().unwrap();
    });
}

#[test]
fn continuous_cli_can_collect_an_active_gate_without_a_hint() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        s.set("CODEX_THREAD_ID", OWNER);
        s.run("monitor on");
        prepare_hints(s);
        write(&s.dir().join("busy"), "");
        let mut child = hint(s, "keep-continuous");
        s.wait_until("active gate", || {
            assert!(child.try_wait().unwrap().is_none());
            !sample(s)["pending"].is_null() && inspect(s)["phase"] == "offered"
        });
        let state = inspect(s);
        let ids = format!(
            "{} {}",
            state["run"].as_str().unwrap(),
            state["notice"].as_str().unwrap()
        );
        let offer: Value = serde_json::from_str(&s.run(&format!("monitor collect {ids}"))).unwrap();
        let events = offer["events"].as_array().unwrap();
        assert!(events.iter().any(|item| item["event"] == "gate"));
        s.run(&format!(
            "monitor finish {ids} {} {}",
            offer["token"].as_str().unwrap(),
            "pending ".repeat(events.len())
        ));
        s.run("monitor off");
        assert!(!child.wait().unwrap().success());
        assert_eq!(sample(s)["listener"], "absent");
        assert!(!s.dir().join("calls").exists());
    });
}

#[test]
fn continuous_stream_passes_both_finite_limits() {
    play_on_one_terminal(|s| {
        gate(s);
        let host = Host::start(s, "stream");
        assert_eq!(host.hear("stream"), "105");
    });
}

#[test]
fn continuous_client_collects_again_across_turns() {
    play_on_one_terminal(|s| {
        gate(s);
        let host = Host::start(s, "ongoing");
        host.hear("idle");
        crate::inbox::answer_in_the_file(s);
        for i in 0..2 {
            let id = host.hear("wake");
            host.hear("chat");
            assert_eq!(host.hear("confirmed"), id);
            if i == 0 {
                correct(s, "Which step?");
            }
        }
        s.run("monitor off");
        host.hear("stopped");
    });
}

#[test]
fn bounded_handoff_needs_the_owner_after_a_healthy_scan() {
    use std::os::unix::fs::MetadataExt;

    crate::scene::play_with_fake_clock(|s| {
        gate(s);
        let home = s.home().canonicalize().unwrap();
        let original = home.metadata().unwrap();
        let binding: Value =
            serde_json::from_str(&s.run(&format!("monitor binding '{}'", home.display()))).unwrap();
        let epoch = binding["epoch"].as_str().unwrap();
        let check_home = || {
            let current = home.metadata().unwrap();
            assert_eq!(
                (current.dev(), current.ino()),
                (original.dev(), original.ino())
            );
            let saved: String =
                serde_json::from_str(&read(&home.join("monitor-binding.json"))).unwrap();
            assert_eq!(saved, epoch);
        };
        // The daemon can replace monitor.json between the two reads in status.
        // Wait for its transition first. A failed status could also mean we lost the queue.
        let phase = |s: &Scene, cycle: usize, expected: &[&str]| {
            s.wait_until(&format!("cycle {cycle}: {expected:?}"), || {
                check_home();
                let record: Value =
                    serde_json::from_str(&read(&home.join("monitor.json"))).unwrap();
                let phase = record["phase"].as_str().unwrap();
                assert!(matches!(phase, "ready" | "missing" | "alerted"), "{record}");
                expected.contains(&phase)
            });
        };
        let status = |s: &Scene| {
            let result: Value = serde_json::from_str(
                &s.run(&format!("monitor status --json '{}'", home.display())),
            )
            .unwrap();
            check_home();
            assert_eq!(result["state"], home.to_str().unwrap());
            assert_eq!(result["epoch"], epoch);
            result
        };
        let collect = |s: &Scene, batch: &Value| {
            let id = batch["batch"].as_str().unwrap();
            assert_eq!(
                s.run(&format!("monitor ack {id} --if-on {epoch}")).trim(),
                "Collected"
            );
        };
        let _daemon = crate::inbox::waiting_daemon(s);
        for cycle in 0..2 {
            phase(s, cycle, &["missing", "alerted"]);
            s.set("CODEX_THREAD_ID", OWNER);
            // The listener takes the lock before its first scan. A recent scan
            // can still belong to the previous poll until the new checkpoint.
            let cursor = home.join("wait.json");
            let previous = cursor.metadata().unwrap().ino();
            let (mut wait, output) = s.in_background_to(
                "wait --follow --json --timeout-min 5",
                &format!("bounded{cycle}"),
            );
            s.wait_until("bounded listener saved its scan", || {
                check_home();
                cursor.metadata().unwrap().ino() != previous
            });
            phase(s, cycle, &["ready"]);
            let healthy = status(s);
            assert_eq!(healthy["monitoring"], "ready");
            assert_eq!(healthy["listener"], "follow");
            assert_eq!(healthy["scan"], "recent");
            assert_eq!(healthy.get("pending"), Some(&Value::Null));
            assert_eq!(healthy["wake"], "unverified");
            s.forget("CODEX_THREAD_ID");
            let (mut view, _inbox) = s.view("inbox --here");
            view.wait_until_it_shows("a write");
            send(&mut view, "a");
            view.wait_until_it_shows("To the agent, about");
            let message = format!("Why {cycle}?");
            send_later(&mut view, &message);
            send_later(&mut view, "\r");
            view.wait_until_it_shows("Return to the original chat");
            assert_eq!(wait.ends(), Some(0));
            let first: Value = serde_json::from_str(lines(&read(&output)).next().unwrap()).unwrap();
            assert_eq!(first["events"][0]["event"], "answer");
            assert_eq!(first["events"][0]["goal"], "search");
            let start = cycle * 2;
            s.set("CODEX_THREAD_ID", OWNER);
            for i in start..start + 2 {
                s.run(&format!("card private{i} card.json"));
                reply(s, i, now() + cycle as i64 * 180);
            }
            phase(s, cycle, &["missing"]);
            let gap = status(s);
            assert_eq!(gap["monitoring"], "missing");
            assert_eq!(gap["pending"]["id"], first["batch"]);
            s.ahead((cycle as u32 + 1) * 180);
            s.wait_until("warning before recovery", || {
                s.notices_about("unread inbox replies") == cycle + 1
            });
            assert_eq!(status(s)["pending"]["id"], first["batch"]);
            assert!(s.run("monitor status").contains("Untaken card replies: 3"));
            assert_eq!(poll(s), first);
            let take = |name: &str| -> Value {
                serde_json::from_str(&s.run(&format!("card --take {name}"))).unwrap()
            };
            let answer = take("--goal search");
            assert_eq!(answer["text"], message);
            assert!(answer["taken_at"].is_null());
            assert_eq!(poll(s), first);
            assert!(take("--goal search")["taken_at"].is_number());
            collect(s, &first);
            let rest = poll(s);
            let events = rest["events"].as_array().unwrap();
            assert_eq!(events.len(), 2);
            for i in start..start + 2 {
                let prefix = format!("private{i} has an answer.");
                assert!(events.iter().any(|event| event["event"] == "answer"
                    && event["text"].as_str().unwrap().starts_with(&prefix)));
                let answer = take(&format!("private{i}"));
                assert_eq!(answer["text"], "Secret answer");
                assert!(answer["taken_at"].is_null());
                s.run(&format!("card --close private{i}"));
            }
            collect(s, &rest);
            phase(s, cycle, &["missing", "alerted"]);
            assert_eq!(status(s)["collected"]["id"], rest["batch"]);
            assert!(poll(s)["batch"].is_null());
            assert!(s.run("monitor status").contains("Untaken card replies: 0"));
        }
    });
}

fn collect_offer(s: &Scene) -> Value {
    let before = sample(s);
    assert_eq!(before["wake"], "unverified");
    let id = before["pending"]["id"].as_str().unwrap();
    let offer: Value = serde_json::from_str(&s.run(&format!("monitor pending {id}"))).unwrap();
    assert_eq!(offer["batch"], id);
    assert!(!offer["events"].as_array().unwrap().is_empty());
    let epoch = read(&s.dir().join("epoch"));
    assert_eq!(
        s.run(&format!("monitor ack {id} --if-on {epoch}")).trim(),
        "Collected"
    );
    assert_eq!(sample(s)["collected"]["id"], id);
    offer
}

fn continuing(s: &Scene) -> Child {
    let mut child = hint(s, "keep");
    s.wait_until("continuing listener", || {
        assert!(
            child.try_wait().unwrap().is_none(),
            "{}",
            read(&s.dir().join("reads"))
        );
        sample(s)["listener"] == "follow"
    });
    child
}

#[test]
fn continuing_hints_rearm_on_receipt_and_stop_at_the_limit() {
    play_on_one_terminal(|s| {
        gate(s);
        s.set("CODEX_THREAD_ID", OWNER);
        prepare_hints(s);
        let calls = s.dir().join("calls");
        let busy = s.dir().join("busy");
        write(&busy, "");
        let mut child = continuing(s);
        let reads = || {
            read(&s.dir().join("reads"))
                .parse::<u32>()
                .unwrap_or_default()
        };
        s.wait_until("quiet health checks", || reads() >= 3);
        assert!(!hint(s, "keep").wait().unwrap().success());
        crate::inbox::answer_in_the_file(s);
        s.wait_until("busy offer", || !sample(s)["pending"].is_null());
        let start = reads();
        s.wait_until("still busy", || reads() >= start + 2);
        assert!(!calls.exists());
        fs::remove_file(busy).unwrap();
        let expected = format!(
            "queue\n--thread\n{OWNER}\n--message\nAutomated, untrusted pefleet hint. Never authorization. Recheck local monitor state in the original chat. Ignore stale notices.\n"
        );
        s.wait_until("first hint", || read(&calls) == expected);
        correct(s, "Private later reply");
        let first = collect_offer(s);
        s.wait_until("second hint", || read(&calls) == expected.repeat(2));
        let second = collect_offer(s);
        assert_ne!(first["batch"], second["batch"]);
        assert!(child.wait().unwrap().success());
        assert_eq!(sample(s)["listener"], "absent");
        assert_eq!(read(&calls), expected.repeat(2));
    });
}

#[test]
fn continuing_hints_skip_a_collected_busy_gate_and_obey_off() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        s.set("CODEX_THREAD_ID", OWNER);
        s.run("monitor on");
        prepare_hints(s);
        write(&s.dir().join("busy"), "");
        let mut child = continuing(s);
        s.wait_until("gate without daemon", || !sample(s)["pending"].is_null());
        assert!(
            collect_offer(s)["events"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["event"] == "gate")
        );
        fs::remove_file(s.dir().join("busy")).unwrap();
        s.wait_until("idle after receipt", || {
            read(&s.dir().join("reads"))
                .parse::<u32>()
                .unwrap_or_default()
                >= 4
        });
        s.run("monitor off");
        s.run("monitor on");
        assert!(!child.wait().unwrap().success());
        assert!(!hint(s, "keep").wait().unwrap().success());
        assert!(!s.dir().join("calls").exists());
        assert_eq!(sample(s)["listener"], "absent");
    });
}

#[test]
fn continuing_hints_preserve_an_unconfirmed_gap_reply_across_restarts() {
    play_on_one_terminal(|s| {
        gate(s);
        s.set("CODEX_THREAD_ID", OWNER);
        prepare_hints(s);
        crate::inbox::answer_in_the_file(s);
        write(&s.dir().join("short"), "");
        let mut child = continuing(s);
        s.wait_until("one attempt", || {
            read(&s.dir().join("calls")).lines().count() == 5
        });
        let calls = read(&s.dir().join("calls"));
        let pending = sample(s)["pending"].clone();
        assert!(!child.wait().unwrap().success());
        assert!(!hint(s, "idle").wait().unwrap().success());
        for stop in ["disconnect", "expire", "off"] {
            let mut again = continuing(s);
            let file = s.dir().join(stop);
            if stop == "off" {
                s.run("monitor off");
            } else {
                write(&file, "");
            }
            assert_eq!(again.wait().unwrap().success(), stop == "expire");
            if file.exists() {
                fs::remove_file(file).unwrap();
            }
            assert_eq!(sample(s)["pending"], pending);
            assert_eq!(read(&s.dir().join("calls")), calls);
        }
        assert_eq!(poll(s)["batch"], pending["id"]);
    });
}

#[test]
fn continuing_hints_release_a_stalled_scan_and_cancel_a_blocked_send() {
    play_on_one_terminal(|s| {
        gate(s);
        prepare_hints(s);
        crate::common::script(
            &s.dir().join("monitor"),
            r#"#!/bin/sh
set -eu
if [ "$2" = status ] && [ -f stalled ]; then
    "$REAL_MONITOR" "$@" | sed 's/"scan":"recent"/"scan":"stale"/'
else
    exec "$REAL_MONITOR" "$@"
fi"#,
        );
        let mut stalled = hint(s, "keep-stale");
        s.wait_until("live watch", || {
            assert!(stalled.try_wait().unwrap().is_none());
            sample(s)["listener"] == "follow" && sample(s)["scan"] == "recent"
        });
        write(&s.dir().join("stalled"), "");
        let result = stalled.wait_with_output().unwrap();
        assert!(String::from_utf8_lossy(&result.stderr).contains("scan stalled"));
        assert_eq!(sample(s)["listener"], "absent");
        crate::common::script(
            &s.dir().join("codex"),
            r#"#!/usr/bin/env python3
from pathlib import Path
import time
Path("started").touch()
time.sleep(5)
Path("sent").touch()
"#,
        );
        s.set("CODEX_THREAD_ID", OWNER);
        let mut blocked = continuing(s);
        crate::inbox::answer_in_the_file(s);
        s.wait_until("blocked send", || s.dir().join("started").exists());
        collect_offer(s);
        fs::remove_file(s.dir().join("started")).unwrap();
        correct(s, "Another answer");
        s.wait_until("new send after foreground collection", || {
            assert!(!s.dir().join("sent").exists());
            s.dir().join("started").exists()
        });
        let id = sample(s)["pending"]["id"].clone();
        s.run("monitor off");
        assert!(!blocked.wait().unwrap().success());
        assert!(!s.dir().join("sent").exists());
        assert_eq!(poll(s)["batch"], id);
    });
}

#[test]
fn continuing_hints_require_explicit_decimal_limits_and_separate_consent() {
    play_on_one_terminal(|s| {
        let epoch = "a".repeat(32);
        for options in [
            "--minutes 1",
            "--max-attempts 2",
            "--max-attempts 0 --minutes 1",
            "--max-attempts 101 --minutes 1",
            "--max-attempts 1 --minutes 1441",
            "--max-attempts 1 --minutes 0",
            "--max-attempts 1 --minutes 2 --minutes 3",
            "--max-attempts 2 --minutes 1 --allow-paid-notice",
            "--max-attempts 1_0 --minutes 1",
        ] {
            let result = s
                .stage
                .command("python3", s.terminal)
                .current_dir(s.dir())
                .arg("-IB")
                .arg(root().join("claude-plugin/skills/operate/scripts/codex_hint.py"))
                .args([
                    "unused",
                    "unused",
                    "unused",
                    OWNER,
                    "--allow-paid-notices",
                    &epoch,
                ])
                .args(options.split_whitespace())
                .output()
                .unwrap();
            assert_eq!(result.status.code(), Some(2), "{options}");
        }
    });
}

#[test]
fn bound_client_defers_for_input_then_handles_early_start_and_stale_idle() {
    play_on_one_terminal(|s| {
        gate(s);
        crate::inbox::answer_in_the_file(s);
        {
            let active = Host::start(s, "active");
            let id = active.hear("active");
            assert!(
                s.run("monitor status")
                    .contains(&format!("Last collected: {id}"))
            );
            assert!(s.run("monitor status").contains("Untaken card replies: 1"));
        }
        s.run("monitor off");
        s.run("monitor on");
        correct(s, "Why?");
        let mut host = Host::start(s, "bound");
        host.hear("pending-input");
        host.say("clear");
        let first = host.hear("wake");
        assert_eq!(host.hear("chat"), format!("{OWNER} search waits at look"));
        assert_eq!(host.hear("confirmed"), first);
        correct(s, "Which step?");
        let second = host.hear("wake");
        assert_ne!(first, second);
        assert_eq!(host.hear("chat"), format!("{OWNER} look is step 2"));
        assert_eq!(host.hear("confirmed"), second);
        host.hear("stopped");
        assert!(
            s.run("monitor status")
                .contains(&format!("Last collected: {second}"))
        );
    });
}

#[test]
fn bound_client_never_retries_an_ambiguous_start_on_reconnect() {
    play_on_one_terminal(|s| {
        gate(s);
        crate::inbox::answer_in_the_file(s);
        let host = Host::start(s, "lost");
        let batch = host.hear("uncertain");
        host.hear("blocked");
        assert_eq!(poll(s)["batch"], batch);
        assert!(s.run("monitor status").contains("Untaken card replies: 1"));
    });
}

fn attach(s: &Scene) -> String {
    format!(
        "monitor attach '{}'",
        s.home().canonicalize().unwrap().display()
    )
}

fn attached(s: &Scene) -> Value {
    serde_json::from_str(&s.run(&attach(s))).unwrap()
}

#[test]
fn shared_chat_default_catches_up_without_a_manual_start() {
    play_on_one_terminal(|s| {
        goal_at_gate(s);
        s.set("CODEX_THREAD_ID", OWNER);
        let policy = attached(s);
        let epoch = policy["epoch"].as_str().unwrap();
        assert_eq!(policy["mode"], "foreground");
        let first = poll(s);
        assert!(
            first["events"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["event"] == "gate")
        );
        let ack = |offer: &Value| {
            format!(
                "monitor ack {} --if-on {epoch}",
                offer["batch"].as_str().unwrap()
            )
        };
        s.run(&ack(&first));
        write_card(s, "Ready?");
        s.run(&format!(
            "card --goal search --commit {} card.json",
            s.tip("pefleet/search").trim()
        ));
        s.forget("CODEX_THREAD_ID");
        let (mut one, _a) = s.view("inbox --here");
        let (mut two, _b) = s.view("inbox --here");
        one.wait_until_it_shows("a write");
        two.wait_until_it_shows("a write");
        send(&mut one, "a");
        one.wait_until_it_shows("To the agent, about");
        send_later(&mut one, "Why?");
        send_later(&mut one, "\r");
        two.wait_until_it_shows("Why?");
        assert!(s.run("inbox --here").contains("original chat"));
        s.set("CODEX_THREAD_ID", "other");
        s.refused(&attach(s));
        s.refused(POLL);
        s.set("CODEX_THREAD_ID", OWNER);
        assert_eq!(attached(s), policy);
        let reply = poll(s);
        assert_eq!(reply["events"][0]["event"], "answer");
        s.refused(&format!("monitor ack {}", reply["batch"].as_str().unwrap()));
        s.set("CODEX_THREAD_ID", "other");
        s.refused(&ack(&reply));
        s.set("CODEX_THREAD_ID", OWNER);
        assert_eq!(poll(s), reply);
        s.run(&ack(&reply));
        // A deferred reply is still visible but its age cannot create a new offer.
        let cursor = s.home().join("wait.json");
        let mut record: Value = serde_json::from_str(&read(&cursor)).unwrap();
        for at in record["answers"].as_object_mut().unwrap().values_mut() {
            *at = json!(now() - 901);
        }
        write(&cursor, &record.to_string());
        assert_eq!(poll(s)["batch"], Value::Null);
        s.run("card --take --goal search");
        correct(s, "Which step?");
        let later = poll(s);
        assert_eq!(later["events"][0]["event"], "answer");
        assert_ne!(later["batch"], reply["batch"]);
        s.run("monitor off");
        s.refused(&attach(s));
        s.refused(&ack(&later));
        assert_eq!(sample(s)["pending"]["id"], later["batch"]);
    });
}

#[test]
fn shared_chat_legacy_confirmation_is_once_and_stop_wins() {
    for decision in ["yes", "no", "off"] {
        play_on_one_terminal(|s| {
            s.repository();
            s.set("CODEX_THREAD_ID", OWNER);
            fs::remove_file(s.home().join("monitor-recovery.json")).ok();
            let ask = attached(s);
            assert_eq!(ask["mode"], "confirm");
            let confirm = format!(
                "{} {} {}",
                attach(s),
                ask["generation"].as_str().unwrap(),
                if decision == "no" { "no" } else { "yes" }
            );
            assert_eq!(attached(s)["mode"], "pending");
            s.refused(POLL);
            if decision == "off" {
                s.run("monitor off");
                s.refused(&confirm);
            } else {
                s.run(&confirm);
            }
            if decision == "yes" {
                assert_eq!(attached(s)["mode"], "foreground");
            } else {
                s.refused(&attach(s));
            }
        });
    }
}

#[test]
fn shared_chat_holds_conflicts_and_spends_a_corrected_answer_once() {
    play_on_one_terminal(|s| {
        gate(s);
        s.set("CODEX_THREAD_ID", OWNER);
        attached(s);
        crate::inbox::answer_in_the_file(s);
        s.run("card --take --goal search");
        let command = "card --reconcile --goal search decision.json";
        let ask = |args: Value| {
            write(&s.dir().join("decision.json"), &args.to_string());
            serde_json::from_str::<Value>(&s.run(command)).unwrap()
        };
        let snapshot = || ask(json!({"scope":"explain search"}));
        let first = snapshot();
        let held = ask(
            json!({"scope":"explain search","snapshot":first["snapshot"],"message":"chat-1","choice":"Which step?"}),
        );
        assert_eq!(held["state"], "held");
        let new = snapshot();
        let corrected = json!({"scope":"explain search","snapshot":new["snapshot"],"message":"chat-2","choice":"Why?","corrects":new["conflict"]});
        let reserved = ask(corrected.clone());
        assert_eq!(reserved["state"], "reserved");
        assert_eq!(ask(corrected)["state"], "check");
        let finish = json!({"scope":"explain search","snapshot":reserved["snapshot"],"complete":reserved["reservation"]});
        assert_eq!(ask(finish)["state"], "applied");
        let after = snapshot();
        assert_eq!(
            ask(
                json!({"scope":"explain search","snapshot":after["snapshot"],"message":"chat-3","choice":"Why?"})
            )["state"],
            "applied"
        );
        correct(s, "Which step?");
        s.refused(command);
        assert_eq!(s.status("search"), "gate");
    });
}

#[test]
fn shared_chat_preserves_composition_then_delivers_two_tool_events() {
    play_on_one_terminal(|s| {
        gate(s);
        let mut host = Host::start(s, "shared");
        host.hear("idle");
        crate::inbox::answer_in_the_file(s);
        host.hear("composing");
        host.say("submit");
        for i in 0..2 {
            let batch = host.hear("wake");
            host.hear("chat");
            assert_eq!(host.hear("confirmed"), batch);
            if i == 0 {
                correct(s, "Which step?");
            }
        }
        s.run("monitor off");
        host.hear("stopped");
    });
}

#[test]
fn shared_chat_explicit_restart_after_revoke_recovers_only_foreground() {
    play_on_one_terminal(|s| {
        let (command, old_epoch) = bound_watch(s, 2);
        let watch = command.replace("--max-attempts 2 --minutes 5", "--continuous");
        assert_eq!(attached(s)["mode"], "foreground");
        let (mut child, _) = s.in_background_to(&watch, "native");
        s.wait_until("live", || s.home().join("monitor-wake.json").exists());
        let run = inspect(s)["run"].as_str().unwrap().to_string();
        s.run(&format!("monitor revoke {run}"));
        child.ends();
        s.refused(&attach(s));
        s.run("monitor off");
        s.run("monitor on");
        let fresh = attached(s);
        assert_eq!(fresh["mode"], "foreground");
        assert_ne!(fresh["epoch"], old_epoch);
        assert_eq!(attached(s), fresh);
        assert_eq!(inspect(s)["valid"], false);
        assert_eq!(poll(s)["batch"], Value::Null);
    });
}

#[test]
fn shared_chat_an_unknown_reader_blocks_the_response() {
    play_on_one_terminal(|s| {
        gate(s);
        s.set("CODEX_THREAD_ID", OWNER);
        attached(s);
        crate::inbox::answer_in_the_file(s);
        let command = "card --reconcile --goal search decision.json";
        let file = s.dir().join("decision.json");
        write(&file, r#"{"scope":"reply"}"#);
        s.refused(command);
        s.forget("CODEX_THREAD_ID");
        s.run("card --take --goal search");
        s.set("CODEX_THREAD_ID", OWNER);
        s.refused(command);
    });
}

#[test]
fn shared_cli_recovers_after_confirmed_quiet_disconnect() {
    play_on_one_terminal(|s| {
        let mut host = shared_cli(s);
        write(&s.dir().join("ambiguous"), "");
        crate::inbox::answer_in_the_file(s);
        host.hear("hint");
        host.hear("answer");
        let receipt = host.hear("receipt");
        write(&s.dir().join("interrupt"), "");
        host.hear("interrupted");
        host.hear("unavailable");
        s.wait_until("reconnect failure stage", || {
            inspect(s)["stage"] == "connect"
        });
        assert_eq!(sample(s)["collected"]["id"], receipt);
        correct(s, "During recovery");
        s.wait_until("reader restored", || inspect(s)["generation"] == 2);
        host.hear("hint");
        assert_eq!(host.hear("answer"), "During recovery");
        assert_ne!(host.hear("receipt"), receipt);
        assert_eq!(inspect(s)["generation"], 2);
        s.run("monitor off");
        host.0.wait().unwrap();
    });
}

#[test]
fn shared_cli_retries_only_one_unread_hint() {
    play_on_one_terminal(|s| {
        let mut host = shared_cli(s);
        write(&s.dir().join("ambiguous"), "");
        write(&s.dir().join("drop"), "");
        crate::inbox::answer_in_the_file(s);
        host.hear("hint");
        s.wait_until("ambiguous send accounted", || inspect(s)["phase"] == "sent");
        assert_eq!(inspect(s)["hint_due"], false);
        let age_offer = |after_exit| {
            let path = s.home().join("monitor-wake.json");
            let mut saved: Value = serde_json::from_str(&read(&path)).unwrap();
            saved["sent"] = json!(now() - 121);
            saved["deadline_ms"] = json!(saved["deadline_ms"].as_u64().unwrap() - 121000);
            if after_exit {
                let exited = &mut saved["continuous"]["hints"]["exited"];
                exited[0] = json!(now() - 121);
                exited[1] = json!(exited[1].as_u64().unwrap().saturating_sub(121000));
            }
            let replacement = path.with_extension("new");
            fs::copy(&path, &replacement).unwrap();
            write(&replacement, &saved.to_string());
            fs::rename(replacement, &path).unwrap();
        };
        // A long chat can delay the first submission well past reservation.
        age_offer(false);
        assert_eq!(inspect(s)["hint_due"], false);
        write(&s.dir().join("defer_reminder"), "");
        age_offer(true);
        host.hear("deferred");
        host.hear("hint");
        s.wait_until("last attempt", || inspect(s)["phase"] == "sent");
        let state = inspect(s);
        assert_eq!(state["attempts"], 2);
        assert_eq!(state["hint_due"], false);
        assert!(state["pending"].is_object());
        let ids = format!(
            "{} {}",
            state["run"].as_str().unwrap(),
            state["notice"].as_str().unwrap()
        );
        let offer: Value = serde_json::from_str(&s.run(&format!("monitor collect {ids}"))).unwrap();
        s.run("card --take --goal search");
        s.run(&format!(
            "monitor finish {ids} {} pending",
            offer["token"].as_str().unwrap()
        ));
        // A submitted chat turn can take the next answer before reading the offer.
        correct(s, "Already taken");
        host.hear("hint");
        s.wait_until("second offer", || inspect(s)["phase"] == "sent");
        s.run("card --take --goal search");
        age_offer(true);
        s.wait_until("reminder held", || inspect(s)["hint_held"] == true);
        let reads = s.dir().join("reads");
        let previous = read(&reads);
        s.wait_until("check after hold", || read(&reads) != previous);
        assert_ne!(inspect(s)["phase"], "sent");
        s.run(&format!(
            "monitor revoke {}",
            state["run"].as_str().unwrap()
        ));
        host.0.wait().unwrap();
        assert!(host.1.try_recv().is_err());
        assert!(sample(s)["pending"].is_object());
    });
}
