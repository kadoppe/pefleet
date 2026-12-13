//! What the log has of a panic. This is alone in its file, because it changes what a panic does in the whole process.

mod common;

use std::fs;
use std::panic::catch_unwind;

use common::{Stage, plain, read};
use pefleet::rounds;

#[test]
fn the_log_says_where_a_panic_was() {
    let stage = Stage::new();
    fs::create_dir(stage.home()).unwrap();
    let log = stage.home().join("pefleet.log");
    rounds::note_panics(stage.home(), log.clone());
    let line = line!() + 1;
    assert!(catch_unwind(|| panic!("two\nlines")).is_err());
    let found = plain(&stage, &read(&log));
    let place = format!("{}:{line}:", file!());
    assert!(
        found.starts_with(&format!("TIME CRASH at {place}")),
        "{found}"
    );
    assert!(found.ends_with(": two lines\n"), "{found}");
}
