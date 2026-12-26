//! A consumer of the installed CLI, using only public state output.
use std::fs;
use std::io::{BufRead, BufReader};
use std::process::Stdio;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use crate::common::{Started, script};
use crate::scene::{play_on_one_terminal, under_test};
use serde_json::Value;

#[test]
fn ending_a_stream_ends_its_git_question() {
    use crate::inbox::{TITLE, write_card};
    for signal in [false, true] {
        play_on_one_terminal(|s| {
            s.repository();
            s.steps(&serde_json::json!([{"name":"verify","prompt_file":"verify.md"}]));
            s.run("add search A --steps-file steps.json");
            s.behave("search", "working");
            s.run("tick");
            let goal = s.goal("search");
            let token = goal["token"].as_str().unwrap();
            write_card(s, TITLE);
            s.run(&format!(
                "card --goal search --park {token} --commit {} card.json",
                s.tip("pefleet/search").trim()
            ));
            s.replies(
                "search",
                &format!("PEFLEET_NEED_HUMAN: {token} check"),
                "idle 99",
            );
            s.run("tick");
            s.run("card --until 'at 2099-01-01' --goal search");
            let dir = crate::common::Temp::new();
            let mut git = crate::common::silence::SlowGit::new(&dir);
            s.before_git("refs/heads/pefleet/search", 1, &git.action());
            let mut cmd = s.pefleet("state --stream");
            if signal {
                cmd.arg("--all");
            }
            let mut child = Started(cmd.stdout(Stdio::piped()).spawn().unwrap());
            s.wait_until("git started", || git.active());
            if signal {
                assert_eq!(
                    // SAFETY: this is our own child, not yet reaped.
                    unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) },
                    0
                );
            } else {
                drop(child.stdout.take());
            }
            assert_eq!(
                child.wait().unwrap().code(),
                Some(if signal { 143 } else { 0 })
            );
            git.end();
        });
    }
}

#[test]
fn removed_views_cannot_launch_programs() {
    play_on_one_terminal(|s| {
        s.run("add first A");
        s.behave("first", "working");
        s.run("tick");
        s.run("inbox");
        let bin = s.dir().join("installed");
        fs::create_dir(&bin).unwrap();
        let core = bin.join("pefleet");
        fs::copy(under_test(), &core).unwrap();
        let marker = s.dir().join("ran");
        let trap = "#!/bin/sh\ntouch \"$MARKER\"\nexit 42";
        for dir in [s.dir(), bin] {
            script(&dir.join("pefleet-dashboard"), trap);
        }
        fs::write(s.home().join("pefleet.conf"), "touch \"$MARKER\"\n").unwrap();
        for args in [
            &["top"][..],
            &["top", "--all"],
            &["state", "--html"],
            &["state", "--html", "--work"],
        ] {
            let mut cmd = s.stage.command(&core, "herdr");
            let out = cmd
                .current_dir(s.dir())
                .env("MARKER", &marker)
                .env("PATH", format!(".:{}", s.stage.path().to_string_lossy()))
                .env("PEFLEET_DASHBOARD", s.dir().join("pefleet-dashboard"))
                .args(args)
                .output()
                .unwrap();
            assert!(!marker.exists(), "{args:?}");
            assert_eq!(
                out.status.code(),
                Some(if args[0] == "state" { 1 } else { 2 })
            );
            assert!(out.stdout.is_empty());
            let error = String::from_utf8(out.stderr).unwrap();
            assert!(error.contains("usage: state") || error.contains("Usage: pefleet"));
            assert!(!error.contains("--html") && !error.contains("  top "));
        }
    });
}

#[test]
fn a_single_stream_survives_read_errors_and_holds_its_settings() {
    play_on_one_terminal(|s| {
        s.run("add first A");
        let conf = s.home().join("pefleet.conf");
        fs::write(&conf, "PEFLEET_MAX_PARALLEL=5\n").unwrap();
        let mut cmd = s.stage.command(under_test(), "herdr");
        let mut child = Started(
            cmd.args(["state", "--stream", "--span", "7d"])
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let out = child.0.stdout.take().unwrap();
        let (send, recv) = mpsc::sync_channel(1);
        thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                if send.send(line.unwrap()).is_err() {
                    break;
                }
            }
        });
        let next = || {
            let line = recv.recv_timeout(Duration::from_secs(10)).unwrap();
            let v: Value = serde_json::from_str(&line).unwrap();
            assert!(v.get("stream").is_none());
            assert_eq!(v["span"], 604800);
            assert_eq!(v["slots"]["limit"], 5);
            v
        };
        let first = next();
        assert_eq!(first["goals"][0]["goal"], "first");
        fs::write(conf, "PEFLEET_MAX_PARALLEL=6\n").unwrap();
        let path = s.home().join("queue.json");
        use std::os::unix::fs::PermissionsExt;
        let mode = path.metadata().unwrap().permissions();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        // Privileged users can read even without permission bits.
        if fs::File::open(&path).is_err() {
            assert!((0..5).any(|_| next()["queue"]["problem"].is_string()));
        }
        fs::set_permissions(&path, mode).unwrap();
        assert!((0..5).any(|_| next()["queue"] == first["queue"]));
        let saved = s.home().join("saved");
        fs::rename(&path, &saved).unwrap();
        assert!((0..5).any(|_| next()["queue"]["problem"].is_string()));
        fs::rename(saved, path).unwrap();
        assert!((0..5).any(|_| next()["queue"] == first["queue"]));
        drop(recv);
        assert!(child.wait().unwrap().success());
    });
}
