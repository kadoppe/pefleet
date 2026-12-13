//! `pefleet run`

use std::thread::sleep;
use std::time::Duration;

use crate::common::script;
use crate::scene::{Scene, play_on_one_terminal};

#[test]
fn run_stays_while_a_goal_is_parked_until_it_is_stopped() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_WAIT_HUMAN", "1");
        s.run("add a A");
        s.behave("a", "human");
        let mut daemon = s.daemon();
        s.wait_until("run waits", || s.log().contains("RUN waiting"));
        assert_eq!(s.status("a"), "park");
        // Nothing tells that it will not end, so give it some rounds.
        sleep(Duration::from_secs(1));
        assert!(daemon.is_running());

        assert!(s.run("stop").contains("Stopped the daemon"));
        daemon.ends();
        assert!(!s.home().join("daemon.pid").exists());
        assert_eq!(s.status("a"), "park", "the queue stays as it is");
        assert!(s.run("stop").contains("No daemon is running"));
    });
}

/// Let goals park while notifications go to this program, and expect one line about it in the log.
#[track_caller]
fn says_once_that_nobody_hears(s: &mut Scene, goals: &[&str], program: &str, why: &str) {
    s.set("PEFLEET_NOTIFY", program);
    for id in goals {
        s.run(&format!("add {id} A"));
        s.behave(id, "human");
    }
    assert_eq!(s.daemon().ends(), Some(0));
    for id in goals {
        assert_eq!(s.status(id), "park");
    }
    let log = s.log();
    let warnings: Vec<_> = log.lines().filter(|line| line.contains(" WARN ")).collect();
    let [warning] = warnings[..] else {
        panic!("not one warning: {warnings:?}");
    };
    let text = format!(
        " WARN a notification may not have reached you, and later ones may not either: {why}. PEFLEET_NOTIFY can name a program that reaches you"
    );
    assert!(warning.ends_with(&text), "{warning}");
}

#[test]
fn a_missing_program_for_notifications_is_in_the_log_once() {
    play_on_one_terminal(|s| {
        let why = "no-such-notifier is not in the PATH";
        says_once_that_nobody_hears(s, &["a", "b"], "no-such-notifier", why);
    });
}

#[test]
fn a_program_for_notifications_that_fails_is_in_the_log_once() {
    play_on_one_terminal(|s| {
        let path = s.dir().join("fails");
        script(&path, "#!/usr/bin/env bash\nexit 3");
        let path = path.to_str().unwrap();
        let why = format!("{path} failed with exit code 3");
        says_once_that_nobody_hears(s, &["a", "b"], path, &why);
    });
}

#[test]
fn a_program_for_notifications_that_hangs_is_in_the_log() {
    play_on_one_terminal(|s| {
        let path = s.dir().join("hangs");
        script(&path, "#!/usr/bin/env bash\nsleep 60");
        let path = path.to_str().unwrap();
        let why = format!("{path} took longer than 5s and was stopped");
        says_once_that_nobody_hears(s, &["a"], path, &why);
    });
}
