//! What a panic does. These tests change that for the whole process, so they are a program of their own, and one waits for
//! the other.

mod common;

use std::fs;
use std::os::fd::AsRawFd;
use std::panic::{self, catch_unwind};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use common::pty::{BEGIN, END, Pty};
use common::{Stage, plain, read};
use pefleet::rounds;
use pefleet::screen::{Depth, Grid, Screen};

/// As long as a test keeps this, the hook for panics is its own.
fn alone() -> MutexGuard<'static, ()> {
    static HOOK: Mutex<()> = Mutex::new(());
    HOOK.lock().unwrap_or_else(PoisonError::into_inner)
}

#[test]
fn the_log_says_where_a_panic_was() {
    let _alone = alone();
    let stage = Stage::new();
    fs::create_dir(stage.home()).unwrap();
    let log = stage.home().join("pefleet.log");
    rounds::note_panics(stage.home(), log.clone());
    let line = line!() + 1;
    assert!(catch_unwind(|| panic!("two\nlines")).is_err());
    let _ = panic::take_hook();
    let found = plain(&stage, &read(&log));
    let place = format!("{}:{line}:", file!());
    assert!(
        found.starts_with(&format!("TIME CRASH at {place}")),
        "{found}"
    );
    assert!(found.ends_with(": two lines\n"), "{found}");
}

#[test]
fn the_message_of_a_panic_comes_after_the_screen_is_back() {
    let _alone = alone();
    let pty = Arc::new(Pty::new());
    let before = pty.settings();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (note, terminal) = (seen.clone(), pty.clone());
    panic::set_hook(Box::new(move |info| {
        // This is where the message would be printed. The terminal may still be reading what came before it.
        let mine = info.payload().downcast_ref() == Some(&"mine");
        let end = Instant::now() + Duration::from_secs(if mine { 20 } else { 0 });
        while !terminal.text().ends_with(END) && Instant::now() < end {
            thread::sleep(Duration::from_millis(10));
        }
        note.lock().unwrap().push(terminal.text().ends_with(END));
    }));
    let inside = pty.inside.as_raw_fd();
    let broken = thread::spawn(move || {
        let mut screen = Screen::open(inside, inside, Depth::Full).unwrap();
        screen.show(Grid::new(150, 44, [0; 3])).unwrap();
        // Another thread that fails leaves the screen alone.
        assert!(thread::spawn(|| panic!("not mine")).join().is_err());
        panic!("mine");
    });
    assert!(broken.join().is_err());
    let _ = panic::take_hook();
    assert!(pty.text().starts_with(BEGIN));
    assert_eq!(pty.text().matches(END).count(), 1);
    assert_eq!(pty.settings(), before);
    assert_eq!(*seen.lock().unwrap(), [false, true]);
}
