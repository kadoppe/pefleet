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
