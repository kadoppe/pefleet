//! `inbox` in a pseudo-terminal: it ends when it is told to, and gives the terminal back in any case.

use crate::common;

use std::fs;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::thread;
use std::time::{Duration, Instant};

use common::pty::{BEGIN, END, Pty};
use common::{Stage, put, within};
use serde_json::json;
use std::process::Child;
#[test]
fn it_gives_the_terminal_back_however_it_ends() {
    let signal = |signal: libc::c_int| {
        move |inbox: &Child, _: &mut fs::File| {
            // SAFETY: this is a process that this test has started and not waited for yet.
            unsafe { libc::kill(inbox.id() as libc::pid_t, signal) };
        }
    };
    let key =
        |key: &'static [u8]| move |_: &Child, keys: &mut fs::File| keys.write_all(key).unwrap();
    type End = Box<dyn Fn(&Child, &mut fs::File)>;
    let ends: [(&str, End, i32); 6] = [
        ("q", Box::new(key(b"q")), 0),
        ("an arrow and q", Box::new(key(b"\x1b[A\x1bOBq")), 0),
        ("Ctrl-C", Box::new(key(b"\x03")), 0),
        ("TERM", Box::new(signal(libc::SIGTERM)), 143),
        ("HUP", Box::new(signal(libc::SIGHUP)), 129),
        ("QUIT", Box::new(signal(libc::SIGQUIT)), 131),
    ];
    for (name, end, code) in ends {
        let stage = Stage::new();
        put(&stage, &json!([]));
        let mut pty = Pty::new();
        let before = pty.settings();
        let mut inbox = pty.start(&stage, &[]);
        pty.wait_for("SANDBOX");
        assert!(pty.text().starts_with(BEGIN), "{name}");
        assert_ne!(pty.settings(), before, "{name}");
        end(&inbox, &mut pty.keys);
        assert_eq!(inbox.wait().unwrap().code(), Some(code), "{name}");
        pty.wait_for(END);
        assert_eq!(pty.settings(), before, "{name}");
    }
}

/// A person has closed the window. This terminal is not the one of a session, so no signal says so, as for a `inbox` that
/// ignores SIGHUP.
#[test]
fn it_ends_without_a_signal_when_its_terminal_is_gone() {
    let stage = Stage::new();
    put(&stage, &json!([]));
    // Nothing else has the terminal open, so it is gone with this.
    let mut pty = Pty::stuck();
    let mut inbox = pty.start(&stage, &[]);
    // SAFETY: fcntl only takes numbers here, and the file is open.
    unsafe { libc::fcntl(pty.keys.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) };
    let (mut bytes, mut seen) = ([0; 4096], Vec::new());
    let shows = within(Duration::from_secs(20), || {
        while let Ok(read @ 1..) = pty.keys.read(&mut bytes) {
            seen.extend(&bytes[..read]);
        }
        String::from_utf8_lossy(&seen).contains("SANDBOX")
    });
    assert!(shows, "{:?}", String::from_utf8_lossy(&seen));
    drop(pty);
    assert!(inbox.wait().unwrap().success());
}
#[test]
fn a_signal_ends_it_also_when_the_terminal_takes_nothing() {
    let stage = Stage::new();
    put(&stage, &json!([]));
    ends_with_a_stuck_terminal(&stage, &[]);
}

fn ends_with_a_stuck_terminal(stage: &Stage, words: &[&str]) {
    let pty = Pty::stuck();
    let before = pty.settings();
    let mut inbox = pty.start(stage, words);
    let end = Instant::now() + Duration::from_secs(20);
    while pty.settings() == before {
        assert!(Instant::now() < end);
        thread::sleep(Duration::from_millis(10));
    }
    // By then, the first picture is more than the terminal holds back.
    thread::sleep(Duration::from_millis(500));
    while inbox.try_wait().unwrap().is_none() {
        assert!(Instant::now() < end, "it goes on");
        // SAFETY: this is a process that this test has started and not waited for yet.
        unsafe { libc::kill(inbox.id() as libc::pid_t, libc::SIGTERM) };
        thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(inbox.wait().unwrap().code(), Some(143));
    assert_eq!(pty.settings(), before);
}
