//! The parts of the program, one file for each subject. All are one program, because each program is linked with all of
//! pefleet again: `cargo test -p pefleet --test parts terminals::` runs one file of it.
//!
//! The tests run as threads of one process. One that changes something for the whole process, or that looks at what
//! happens only once in it, has to be in a program of its own next to this directory, such as `panics.rs`.

#[path = "../common/mod.rs"]
mod common;

use std::collections::BTreeSet;
use std::fs;

mod allow;
mod author;
mod checks;
mod claude;
mod collect;
mod commands;
mod conditions;
mod daemon;
mod delivery;
mod doctor;
mod documents;
mod examples;
mod facts;
mod history;
mod installed;
mod layers;
mod orchestrate;
mod own;
mod packaging;
mod place;
mod program;
mod promised;
mod queues;
mod reports;
mod rounds;
mod settings;
mod side_by_side;
mod state;
mod store;
mod terminals;
mod texts;
mod top;
mod upgrade;
mod wait;
mod workspace;

/// The files next to this directory that have a reason to be a program of their own. Each says it at its top.
const ALONE: [&str; 2] = ["fork", "panics"];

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
}
