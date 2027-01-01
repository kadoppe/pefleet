//! The parts of the program, one file for each subject. All are one program, because each program is linked with all of
//! pefleet again: `cargo test -p pefleet --test parts terminals::` runs one file of it.
//!
//! The tests run as threads of one process. One that changes something for the whole process, or that looks at what
//! happens only once in it, has to be in a program of its own next to this directory, such as `panics.rs`.

#[path = "../common/mod.rs"]
mod common;

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::process::Command;
use std::time::Duration;

use common::{Started, Temp, within};

mod allow;
mod author;
mod cards;
mod checks;
mod claude;
mod codex;
mod collect;
mod commands;
mod conditions;
mod daemon;
mod daily;
mod delivery;
mod doctor;
mod documents;
mod examples;
mod facts;
mod feedback;
mod for_person;
mod history;
mod inbox_terminal;
mod installed;
mod layers;
mod lists;
mod nightly;
mod orchestrate;
mod own;
mod packaging;
mod place;
mod plain;
mod program;
mod promised;
mod queues;
mod reports;
mod rounds;
mod sandbox;
mod settings;
mod side_by_side;
mod skill_evals;
mod skills;
mod space;
mod stand_ins;
mod state;
mod store;
mod stories;
mod terminals;
mod texts;
mod upgrade;
mod wait;
mod workspace;

/// The files next to this directory that have a reason to be a program of their own. Each says it at its top.
const ALONE: [&str; 2] = ["fork", "panics"];

/// With `nohup` or in the background of a script, a program ignores signals, and what it starts inherits that.
#[test]
fn signals_reach_what_the_tests_start_however_they_were_started() {
    let mut again = Command::new("sh");
    again.args(["-c", r#"trap '' HUP INT QUIT; exec "$@""#, "sh"]);
    again.arg(env::current_exe().unwrap()).args([
        "--exact",
        "inbox_terminal::it_gives_the_terminal_back_however_it_ends",
        "rounds::an_interrupt_does_not_make_a_worker_look_gone",
    ]);
    // Not a pipe, which would stop it when it says much.
    let dir = Temp::new();
    let said = dir.join("said");
    let file = fs::File::create(&said).unwrap();
    again.stdout(file.try_clone().unwrap()).stderr(file);
    let mut again = Started(again.spawn().unwrap());
    // Longer than a test in there waits, so that this one can show what it says.
    within(Duration::from_secs(60), || {
        again.try_wait().unwrap().is_some()
    });
    drop(again);
    let said = common::read(&said);
    assert!(said.contains("2 passed; 0 failed"), "{said}");
}

/// Cargo makes a program of each file next to this directory, and nobody misses a file here that is in no program.
#[test]
fn each_file_of_tests_is_in_one_program() {
    let tests = common::root().join("crates/pefleet/tests");
    let files = |dir| -> BTreeSet<String> {
        let names = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name());
        let names = names.map(|name| name.into_string().unwrap());
        names
            .filter_map(|name| name.strip_suffix(".rs").map(Into::into))
            .collect()
    };
    let alone = files(tests.clone());
    assert!(
        alone.iter().all(|name| ALONE.contains(&name.as_str())),
        "Every program in crates/pefleet/tests costs time in each build. Move a new file to parts/, with \"use crate::common;\" instead of \"mod common;\", and add it to parts/main.rs. Only if it needs a process for itself, add it to ALONE there: {alone:?}"
    );
    let here = common::read(&tests.join("parts/main.rs"));
    for name in files(tests.join("parts")) {
        assert!(
            name == "main" || here.lines().any(|line| line == format!("mod {name};")),
            "The tests in parts/{name}.rs do not run. Add \"mod {name};\" to parts/main.rs"
        );
    }
    let stories = common::read(&tests.join("parts/stories/mod.rs"));
    for name in files(tests.join("parts/stories")) {
        assert!(
            name == "mod" || stories.lines().any(|line| line == format!("mod {name};")),
            "The tests in parts/stories/{name}.rs do not run. Add \"mod {name};\" to parts/stories/mod.rs"
        );
    }
}
