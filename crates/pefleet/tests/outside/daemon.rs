//! `pefleet run`

use std::thread::sleep;
use std::time::Duration;

use crate::common::{read, root, script};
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

/// Let goals park while notifications go to this program, or to the terminal if it is empty. Expect one line in the log
/// for each of these reasons.
#[track_caller]
fn warns_that_nobody_hears(s: &mut Scene, goals: &[&str], program: &str, reasons: &[&str]) {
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
    let warnings = log.lines().filter_map(|line| line.split_once(" WARN "));
    let mut warnings: Vec<_> = warnings.map(|(_, text)| text.to_string()).collect();
    warnings.sort();
    let way_out = match program {
        "" => "PEFLEET_NOTIFY can name a program that reaches you",
        _ => "Repair the program in PEFLEET_NOTIFY, or name another one",
    };
    let expected: Vec<_> = reasons.iter().map(|why| format!(
        "a notification may not have reached you, and later ones may not either: {why}. {way_out}"
    )).collect();
    assert_eq!(warnings, expected);
}

#[test]
fn a_missing_program_for_notifications_is_in_the_log_once() {
    play_on_one_terminal(|s| {
        let why = "no-such-notifier is not in the PATH";
        warns_that_nobody_hears(s, &["a", "b"], "no-such-notifier", &[why]);
    });
}

#[test]
fn a_program_for_notifications_that_fails_is_in_the_log_once_for_each_reason() {
    play_on_one_terminal(|s| {
        let (path, calls) = (s.dir().join("fails"), s.dir().join("calls"));
        let text = format!(
            "#!/usr/bin/env bash\necho \"$1\" >> '{}'\ncase \"$1\" in *' c '*) exit 4 ;; esac\nexit 3",
            calls.display()
        );
        script(&path, &text);
        let path = path.to_str().unwrap();
        let reasons = [3, 4].map(|code| format!("{path} failed with exit code {code}"));
        let reasons = [&*reasons[0], &*reasons[1]];
        warns_that_nobody_hears(s, &["a", "b", "c"], path, &reasons);
        assert_eq!(read(&calls).lines().count(), 3);
    });
}

#[test]
fn a_program_for_notifications_that_hangs_is_in_the_log() {
    play_on_one_terminal(|s| {
        let path = s.dir().join("hangs");
        script(&path, "#!/usr/bin/env bash\nsleep 60");
        let path = path.to_str().unwrap();
        let why = format!("{path} took longer than 5s and was stopped");
        warns_that_nobody_hears(s, &["a"], path, &[&why]);
    });
}

#[test]
fn a_terminal_that_cannot_show_notifications_is_in_the_log_once() {
    play_on_one_terminal(|s| {
        let path = s.dir().join("herdr");
        let real = root().join("tests/fake-herdr");
        let text = format!(
            "#!/usr/bin/env bash\n[ \"$1\" != notification ] || exit 3\nexec '{}' \"$@\"",
            real.display()
        );
        script(&path, &text);
        let path = path.to_str().unwrap();
        s.set("PEFLEET_HERDR", path);
        let why = format!("{path} failed with exit code 3");
        warns_that_nobody_hears(s, &["a", "b"], "", &[&why]);
    });
}
