//! `pefleet run`

use std::fs;
use std::thread::sleep;
use std::time::Duration;

use serde_json::json;

use crate::common::commit;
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

/// The queue is written to a file beside it first. A directory in its place is like a full disk.
const FILLS: &str = r#"echo x >> "$PEFLEET_HOME/runs"
mkdir -p "$PEFLEET_HOME/queue.json.tmp.$(cat "$PEFLEET_HOME/daemon.pid")/full""#;

fn end_outage(s: &Scene) {
    let pid = fs::read_to_string(s.home().join("daemon.pid")).unwrap();
    let obstacle = format!("queue.json.tmp.{}", pid.trim());
    fs::remove_dir_all(s.home().join(obstacle)).unwrap();
}

#[test]
fn an_answer_is_not_lost_while_the_queue_cannot_be_written() {
    play_on_one_terminal(|s| {
        s.extension("fills", FILLS);
        s.steps(&json!([{"name": "one", "prompt": "ONE", "checks": ["fills"]}]));
        s.run("add a A --steps-file steps.json");
        let mut daemon = s.daemon();
        s.wait_until("a person hears of it", || s.notices() > 0);
        // It tries again every 0.2 seconds.
        sleep(Duration::from_secs(1));
        assert_eq!((s.status("a").as_str(), s.notices()), ("running", 1));

        end_outage(s);
        assert_eq!(daemon.ends(), Some(0));
        assert_eq!((s.status("a").as_str(), s.notices()), ("done", 1));
        let runs = fs::read_to_string(s.home().join("runs")).unwrap();
        assert_eq!(runs, "x\n", "the check ran once");
    });
}

/// A condition has agreed to the work as it was before the queue could not be written.
#[test]
fn a_gate_does_not_open_for_work_that_changed_while_the_answer_waited() {
    play_on_one_terminal(|s| {
        s.repository();
        s.extension("gate/fills", FILLS);
        s.steps(&json!([
            {"name": "one", "prompt": "ONE"},
            {"name": "look", "type": "gate", "approve_if": ["gate/fills"]},
            {"name": "two", "prompt": "TWO"},
        ]));
        s.run("add a A --steps-file steps.json");
        s.behave("a", "commit:one.txt");
        let mut daemon = s.daemon();
        s.wait_until("a person hears of it", || s.notices() > 0);
        commit(&s.worktree("a"), "later.txt");
        end_outage(s);
        assert_eq!(daemon.ends(), Some(0));
        assert_eq!(s.status("a"), "gate", "a person has to decide");
    });
}
