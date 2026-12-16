//! The lock of the queue, and replacing the queue.
#![expect(
    clippy::disallowed_methods,
    reason = "these test the lock and the writing alone, without an engine"
)]

use crate::common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};
use std::sync::Barrier;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use common::{Stage, Temp, executable, read, write};
use pefleet::store::Store;

const EMPTY: &str = "{\n  \"version\": 1,\n  \"goals\": []\n}\n";
const SOON: Duration = Duration::from_millis(5);

fn store(dir: &Temp) -> Store {
    let path = dir.join("queue.json");
    write(&path, EMPTY);
    Store {
        path,
        refuses: None,
    }
}

fn names(dir: &Temp) -> Vec<String> {
    let entries = fs::read_dir(&**dir).unwrap();
    let mut names: Vec<String> = entries
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// The number of a process that has ended
fn dead() -> u32 {
    let mut child = Command::new("true").spawn().unwrap();
    child.wait().unwrap();
    child.id()
}

#[test]
fn a_lock_is_held_until_it_is_dropped() {
    let dir = Temp::new();
    let store = store(&dir);
    let lock = store.lock().unwrap();
    let pid = std::process::id();
    assert_eq!(read(&dir.join("queue.json.lock/pid")), format!("{pid}\n"));
    let why = store.lock_within(2, SOON).err().unwrap();
    let path = store.path.display();
    assert_eq!(
        why,
        format!("cannot get the lock {path}.lock (owner PID: {pid})")
    );
    drop(lock);
    assert_eq!(names(&dir), ["queue.json"]);
}

#[test]
fn only_a_dead_owner_makes_a_lock_stale() {
    // A lock without a PID has just been made. 0 would stand for our own group, and 1 is another user's.
    for (pid, owner) in [(None, "unknown"), (Some("0"), "0"), (Some("1"), "1")] {
        let dir = Temp::new();
        let store = store(&dir);
        fs::create_dir(dir.join("queue.json.lock")).unwrap();
        if let Some(pid) = pid {
            write(&dir.join("queue.json.lock/pid"), pid);
        }
        let why = store.lock_within(2, SOON).err().unwrap();
        assert!(why.ends_with(&format!("(owner PID: {owner})")), "{why}");
        assert!(dir.join("queue.json.lock").exists());
    }
    let dir = Temp::new();
    let store = store(&dir);
    write(&dir.join("queue.json.lock/pid"), &format!("{}\n", dead()));
    drop(store.lock_within(0, SOON).unwrap());
    assert_eq!(names(&dir), ["queue.json"]);
}

/// Many notice at once that the owner is dead. Nobody may lose the lock to another one, and none may stay.
#[test]
fn a_stale_lock_is_taken_away_only_once() {
    let dir = Temp::new();
    let store = store(&dir);
    let dead = dead().to_string();
    for _ in 0..50 {
        write(&dir.join("queue.json.lock/pid"), &dead);
        let (start, inside) = (Barrier::new(8), AtomicU32::new(0));
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    start.wait();
                    let lock = store.lock_within(2000, Duration::from_millis(1)).unwrap();
                    assert_eq!(inside.fetch_add(1, Ordering::SeqCst), 0);
                    std::thread::yield_now();
                    inside.fetch_sub(1, Ordering::SeqCst);
                    drop(lock);
                });
            }
        });
        assert_eq!(names(&dir), ["queue.json"]);
    }
}

#[test]
fn the_queue_is_replaced_by_a_rename() {
    use std::os::unix::fs::MetadataExt;
    let dir = Temp::new();
    let store = store(&dir);
    let before = fs::metadata(&store.path).unwrap().ino();
    let lock = store.lock().unwrap();
    let queue = lock.read().unwrap();
    lock.replace(&queue).unwrap();
    drop(lock);
    assert_ne!(fs::metadata(&store.path).unwrap().ino(), before);
    // With two blanks for each level and a newline at the end, because people read and edit this file
    assert_eq!(read(&store.path), EMPTY);
    assert_eq!(names(&dir), ["queue.json"]);
}

#[test]
fn a_lock_that_was_taken_away_stops_the_write() {
    let dir = Temp::new();
    let store = store(&dir);
    let lock = store.lock().unwrap();
    let queue = serde_json::json!({"version": 1, "goals": [{"id": "a"}]});
    let queue = pefleet_kernel::Queue::from_json(queue).unwrap();
    write(&dir.join("queue.json.lock/pid"), "1\n");
    let why = lock.replace(&queue).unwrap_err();
    assert_eq!(
        why,
        "cannot write the queue: another process has taken the lock"
    );
    drop(lock);
    assert_eq!(read(&store.path), EMPTY);
    // The lock of the other one stays.
    assert_eq!(names(&dir), ["queue.json", "queue.json.lock"]);
}

#[test]
fn a_directory_that_cannot_be_written_is_no_reason_to_wait() {
    let dir = Temp::new();
    let store = Store {
        path: dir.join("missing/queue.json"),
        refuses: None,
    };
    let why = store.lock().err().unwrap();
    assert!(why.contains("No such file or directory"), "{why}");
}

/// As on a disk that is full, or that can only be read for a while
#[test]
fn a_lock_that_could_not_be_given_back_is_no_obstacle_later() {
    let dir = Temp::new();
    let store = store(&dir);
    let allow = |mode| fs::set_permissions(&*dir, fs::Permissions::from_mode(mode)).unwrap();
    let lock = store.lock().unwrap();
    allow(0o555);
    if fs::write(dir.join("anyway"), "").is_ok() {
        return allow(0o755); // root may do everything
    }
    let queue = lock.read().unwrap();
    assert!(lock.replace(&queue).is_err());
    drop(lock);
    // Whoever comes after the end of this process finds a dead owner.
    let pid = std::process::id();
    assert_eq!(read(&dir.join("queue.json.lock/pid")), format!("{pid}\n"));
    let why = store.lock_within(1000, SOON).err().unwrap();
    assert!(why.contains("Permission denied"), "{why}");
    allow(0o755);
    drop(store.lock_within(0, SOON).unwrap());
    assert_eq!(names(&dir), ["queue.json"]);
}

#[test]
fn many_processes_add_to_one_queue_at_the_same_time() {
    for _ in 0..5 {
        let stage = Stage::new();
        let run = |words: &[&str]| {
            let mut command = stage.command(executable(), "herdr");
            command.args(words).stdout(Stdio::null());
            command.spawn().unwrap()
        };
        assert!(run(&["init"]).wait().unwrap().success());
        let all: Vec<_> = (0..16)
            .map(|n| run(&["add", &format!("goal-{n}"), "x"]))
            .collect();
        for mut child in all {
            assert!(child.wait().unwrap().success());
        }
        let queue = Store {
            path: stage.queue(),
            refuses: None,
        };
        assert_eq!(queue.read().unwrap().goals().len(), 16);
        assert!(!stage.home().join("queue.json.lock").exists());
    }
}
