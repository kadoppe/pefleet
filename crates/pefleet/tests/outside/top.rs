//! `pefleet top`, next to a queue that moves

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process;
use std::thread::sleep;
use std::time::Duration;

use crate::common::{read, write};
use crate::scene::play_on_one_terminal;

#[test]
fn the_view_follows_the_queue_and_the_daemon() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_WAIT_HUMAN", "1");
        s.run("add first A");
        s.run("add second B --after first");
        s.behave("first", "working");
        s.behave("second", "human");
        let (mut view, mut top) = s.top();
        let screen = view.wait_until_it_shows("no daemon runs");
        assert!(screen.contains("2 goals are open"), "{screen}");
        assert!(screen.contains("nobody is at work"), "{screen}");

        let mut daemon = s.daemon();
        view.wait_until_it_shows("● up");
        let screen = view.wait_until_it_shows("slots ▮▯ 1/2");
        assert!(!screen.contains("nobody is at work"), "{screen}");
        // The slot is taken before the worker has its request.
        s.wait_until("the worker has its request", || s.has_request("first"));
        s.finish("first");
        let screen = view.wait_until_it_shows("NEEDS YOU 1");
        assert!(screen.contains("done today 1"), "{screen}");
        assert!(screen.contains("✖ second"), "{screen}");

        s.run("stop");
        daemon.ends();
        view.wait_until_it_shows("no daemon runs");
        view.keys.write_all(b"q").unwrap();
        assert_eq!(top.ends(), Some(0));
    });
}

#[test]
fn the_view_comes_back_when_the_queue_can_be_read_again() {
    play_on_one_terminal(|s| {
        s.run("add first A");
        let (mut view, mut top) = s.top();
        view.wait_until_it_shows("first");
        let queue = s.home().join("queue.json");
        let whole = read(&queue);
        write(&queue, &whole[..whole.len() / 2]);
        view.wait_until_it_shows("the queue cannot be read");
        assert!(top.is_running());
        write(&queue, &whole.replace("first", "other"));
        let screen = view.wait_until_it_shows("other");
        assert!(!screen.contains("cannot be read"), "{screen}");
    });
}

fn files(dir: &Path) -> BTreeMap<String, String> {
    let files = fs::read_dir(dir).unwrap().map(|entry| entry.unwrap());
    files
        .map(|file| (file.file_name().into_string().unwrap(), read(&file.path())))
        .collect()
}

#[test]
fn the_view_changes_nothing_and_waits_for_no_lock() {
    play_on_one_terminal(|s| {
        s.run("add first A");
        s.run("tick");
        let owner = format!("{}\n", process::id());
        let lock = s.home().join("queue.json.lock");
        write(&lock.join("pid"), &owner);
        let before = files(&s.home());
        let asked = s.terminal_calls();
        let (mut view, mut top) = s.top();
        view.wait_until_it_shows("first");
        view.keys.write_all(b"t").unwrap();
        // Some more looks
        sleep(Duration::from_millis(2500));
        view.wait_until_it_shows("FLOW");
        view.keys.write_all(b"q").unwrap();
        assert_eq!(top.ends(), Some(0));
        assert_eq!(files(&s.home()), before);
        assert_eq!(read(&lock.join("pid")), owner);
        assert_eq!(
            s.terminal_calls(),
            asked,
            "it asks the terminal of the workers"
        );
        fs::remove_dir_all(&lock).unwrap();
    });
}

#[test]
fn goal_details_show_the_branch_and_recent_events_of_this_goal() {
    use serde_json::{Value, json};

    play_on_one_terminal(|s| {
        s.run("add first A");
        let mut report: Value = serde_json::from_str(&s.run("state")).unwrap();
        report["goals"][0]["branch"] = json!("feature/search");
        let now = report["as_of"].as_i64().unwrap();
        report["wire"] = json!([
            {"goal":"first","event":"reject","step":"old","at":now-60},
            {"goal":"first","event":"remove","at":now-50},
            {"goal":"first","event":"fix","step":"build","at":now-40},
            {"goal":"first","event":"errand","step":"review","at":now-30},
            {"goal":"first","event":"return","step":"land","at":now-20},
            {"goal":"first","event":"reject","step":"impl","at":now-10},
            {"goal":"other","event":"reject","step":"wrong","at":now}
        ]);
        let file = s.dir().join("report.json");
        write(&file, &report.to_string());
        let (mut view, _top) = s.view("top --from report.json");
        view.wait_until_it_shows("first");
        view.keys.write_all(b"\x1b[B\r").unwrap();
        let screen = view.wait_until_it_shows("esc back");
        for line in [
            "BRANCH   feature/search",
            "check asked for a fix at build",
            "returned from errand",
            "sent back to impl",
        ] {
            assert!(screen.contains(line), "{line} missing in\n{screen}");
        }
        assert!(!screen.contains("returned from errand at land"));
        assert!(!screen.contains("started errand at review"));
        assert!(!screen.contains("sent back to old"));
        assert!(!screen.contains("sent back to wrong"));
        report["wire"].as_array_mut().unwrap().truncate(4);
        report["goals"][0]["next_move"] = json!({"url":"https://example.org/pull/7"});
        write(&file, &report.to_string());
        let screen = view.wait_until_it_shows("LINK     https://example.org/pull/7");
        assert!(!screen.contains("BRANCH"));
        assert!(screen.contains("started errand at review"));
        assert!(!screen.contains("sent back to old"));
    });
}

#[test]
fn browser_snapshot_shows_progress_without_private_text_or_writes() {
    play_on_one_terminal(|s| {
        s.steps(&serde_json::json!([
            {"name":"build","prompt":"private-request"},
            {"name":"review","type":"gate","note":"private-note"}
        ]));
        s.run("add first private-prompt --steps-file steps.json");
        s.run("add active private-prompt --steps-file steps.json");
        s.run("add later private-prompt --after active");
        s.behave("active", "working");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("first"), "gate");
        s.run("add queued private-prompt --after active");
        s.edit("queued", "status", serde_json::json!("waiting"));
        s.edit("later", "fits", serde_json::json!("private-credential"));
        s.edit(
            "later",
            "steps",
            serde_json::json!([{"name":"<img>&","prompt":"private-step"}]),
        );
        let queue = s.home().join("queue.json");
        let before = read(&queue);
        let page = s.run("state --html");
        for part in [
            "Needs you",
            "Gate decision",
            "review",
            "2 of 2",
            "<td>running</td>",
            "<td>waiting</td>",
            "<td>pending</td>",
            "May be stale",
            "Elapsed",
            "0h",
            "After active",
            "Unknown",
            "Snapshot",
            "No daemon",
            "default-src 'none'",
        ] {
            assert!(page.contains(part), "{part}: {page}");
        }
        assert!(page.contains("&lt;img&gt;&amp;"), "{page}");
        assert!(!page.contains("<img>"));
        assert!(!page.contains("private-"));
        assert_eq!(read(&queue), before);
    });
}

#[test]
fn browser_snapshot_warns_when_the_queue_cannot_be_read() {
    play_on_one_terminal(|s| {
        let queue = s.home().join("queue.json");
        s.run("add broken private-prompt");
        s.edit(
            "broken",
            "steps",
            serde_json::json!([{"name":{"prompt":"private-value"}}]),
        );
        let before = read(&queue);
        let page = s.run("state --html");
        assert!(!page.contains("private-"), "{page}");
        assert!(page.contains("Queue unavailable"), "{page}");
        assert_eq!(read(&queue), before);

        write(&queue, "{");
        let page = s.refused("state --html");
        assert!(page.contains("Queue unavailable"), "{page}");
        assert_eq!(read(&queue), "{");
    });
}
