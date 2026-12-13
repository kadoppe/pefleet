//! `pefleet run`

use std::thread::sleep;
use std::time::Duration;

use crate::scene::play_on_one_terminal;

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
