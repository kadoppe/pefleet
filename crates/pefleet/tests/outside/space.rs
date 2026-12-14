//! Little room on a disk. No disk has as much as these tests ask for.

use crate::scene::play_on_one_terminal;

const LIMIT: &str = "PEFLEET_MIN_FREE_GB";
const PLENTY: &str = "1000000000";

#[test]
fn with_little_disk_space_only_goals_under_way_go_on() {
    play_on_one_terminal(|s| {
        s.steps(&serde_json::json!([{"name": "one", "prompt": "ONE"}, {"name": "two", "prompt": "TWO"}]));
        s.run("add old A --steps-file steps.json");
        s.run("tick");
        s.run("add new B");
        s.run("add later C --after new");
        s.run("wait --timeout-min 0");

        s.set(LIMIT, PLENTY);
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("new"), "pending");
        assert_eq!(s.step("old"), "2/2 two");
        assert_eq!(s.notices(), 1);
        let list = s.run("list");
        assert!(list.contains("  disk "), "{list}");
        assert!(list.contains("no new goal starts until"), "{list}");
        let said = s.run("wait --timeout-min 0");
        let news = said.matches("warning: little disk space is left").count();
        assert_eq!(news, 1, "{said}");
        let said = s.run("wait --timeout-min 0");
        assert!(said.contains("timeout: nothing new"), "{said}");
        assert!(said.contains("no new goal starts until"), "{said}");
        let state: serde_json::Value = serde_json::from_str(&s.run("state")).unwrap();
        assert_eq!(state["goals"][1]["waits_for"][0]["kind"], "disk");
        assert_eq!(state["disk"]["limit"], 1_000_000_000_000_000_000_u64);
        let said = s.refused("doctor");
        assert!(said.contains("No new goal starts with less than"), "{said}");

        s.set(LIMIT, "0");
        s.run("tick");
        assert_eq!(s.status("new"), "running");
        assert_eq!(s.notices(), 1);
    });
}

#[test]
fn the_daemon_stays_until_there_is_room() {
    play_on_one_terminal(|s| {
        s.set(LIMIT, PLENTY);
        s.run("add a A");
        let mut daemon = s.daemon();
        let file = s.home().join("pefleet.log");
        s.wait_until("it has noticed", || {
            std::fs::read_to_string(&file).is_ok_and(|log| log.contains("little disk space"))
        });
        // Long enough for several rounds
        std::thread::sleep(std::time::Duration::from_secs(1));
        assert!(daemon.is_running());
        // The first call tells what waits already.
        let said = s.run("wait --timeout-min 0");
        assert!(said.contains("little disk space is left"), "{said}");
        s.run("stop");
        daemon.ends();
    });
}
