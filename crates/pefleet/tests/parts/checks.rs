//! The lock file of a check. What becomes of it when pefleet is killed is in `rounds.rs`.

use crate::common;

use std::fs;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::symlink;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{self, Command};
use std::thread::sleep;
use std::time::{Duration, Instant};

use common::{Temp, args, read, write};
use pefleet::checks::Locks;
use pefleet::drivers::program::{End, Program, Run};
use pefleet::store::is_alive;

/// Run a check that leaves a server behind, and let its owner go. Is the lock still held then?
fn is_held_by_the_server(locks: &Locks, dir: &Path) -> bool {
    let held = locks.hold("a").unwrap();
    assert!(locks.is_held("a").unwrap());

    // Job control gives the server a process group of its own, so it outlives the check.
    let server = "n=0; until [ -e end ] || [ $n -gt 300 ]; do sleep 0.1; n=$((n + 1)); done";
    let command = format!("set -m; {{ {server}; }} & echo $! > server");
    let (bash, words) = (Program::new("bash"), args(&["-c", &command]));
    let out = dir.join("out");
    let share = held.share();
    let end = Run {
        dir: Some(dir),
        pass: Some(share.fd()),
        ..Run::new(&bash, &words, &out)
    }
    .run();
    assert_eq!(end, End::Exited(0), "{}", read(&out));
    // SAFETY: only asks about a file that is open.
    let flags = unsafe { libc::fcntl(share.fd().as_raw_fd(), libc::F_GETFD) };
    assert_eq!(flags, libc::FD_CLOEXEC, "other programs would inherit it");
    drop(share);

    // The file goes away with the lock. A second name for it still tells whether it is locked.
    fs::hard_link(locks.dir.join("a.lock"), locks.dir.join("b.lock")).unwrap();
    drop(held);
    assert!(!locks.dir.join("a.lock").exists());
    assert!(!locks.is_held("a").unwrap());
    let still_held = locks.is_held("b").unwrap();
    let server: i32 = read(&dir.join("server")).trim().parse().unwrap();
    assert!(is_alive(server));

    write(&dir.join("end"), "");
    let start = Instant::now();
    while is_alive(server) && start.elapsed() < Duration::from_secs(20) {
        sleep(Duration::from_millis(20));
    }
    still_held
}

#[test]
fn an_unlocked_check_is_free_although_it_has_left_a_server_behind() {
    let t = Temp::new();
    assert!(!is_held_by_the_server(&Locks::new(&t), &t));
}

/// The counterpart: the server has really inherited the lock.
#[test]
fn closing_the_file_would_not_unlock_it() {
    let t = Temp::new();
    let locks = Locks {
        flock: |file, operation| {
            if operation == libc::LOCK_UN {
                return Ok(());
            }
            // SAFETY: flock touches no memory, and the file is open.
            match unsafe { libc::flock(file.as_raw_fd(), operation) } {
                0 => Ok(()),
                _ => Err(io::Error::last_os_error()),
            }
        },
        ..Locks::new(&t)
    };
    assert!(is_held_by_the_server(&locks, &t));
}

#[test]
fn a_run_has_one_owner() {
    let t = Temp::new();
    let locks = Locks::new(&t);
    let _held = locks.hold("a").unwrap();
    assert!(locks.hold("a").is_err());
    assert!(locks.is_held("a").unwrap());
}

#[test]
fn a_lock_that_cannot_be_looked_at_is_not_free() {
    let t = Temp::new();
    let locks = Locks::new(&t);
    fs::create_dir(&locks.dir).unwrap();
    symlink("a.lock", locks.dir.join("a.lock")).unwrap();
    assert!(locks.is_held("a").is_err());
}

#[test]
fn without_locks_the_numbers_in_the_file_decide() {
    let t = Temp::new();
    let locks = Locks {
        flock: |_, _| Err(io::Error::from_raw_os_error(libc::ENOTSUP)),
        ..Locks::new(&t)
    };
    let held = locks.hold("a").unwrap();
    held.share().note_group(77);
    let file = locks.dir.join("a.lock");
    assert_eq!(read(&file), format!("{}\n77\n", process::id()));
    assert!(locks.is_held("a").unwrap());
    drop(held);
    assert!(!locks.is_held("a").unwrap());

    let mut check = Command::new("sleep")
        .arg("30")
        .process_group(0)
        .spawn()
        .unwrap();
    let mut owner = Command::new("true").spawn().unwrap();
    owner.wait().unwrap();
    let left_behind = |text: &str| {
        write(&file, text);
        locks.is_held("a").unwrap()
    };
    let numbers = format!("{}\n{}\n", owner.id(), check.id());
    assert!(left_behind(&numbers));
    check.kill().unwrap();
    check.wait().unwrap();
    assert!(!left_behind(&numbers));
    for text in [format!("{}\n", owner.id()), "".into(), "0\n1\n".into()] {
        assert!(!left_behind(&text), "{text:?}");
    }
}
