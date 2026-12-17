//! The stand-ins in tests/ take the place of the real terminals and agent. Only tests/real-run.sh may reach those.

use std::fs;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;

use crate::common::{self, Stage, executable, outcome, read, root, script};

/// A test that has lost the setting of a stand-in fails at once, also where the real program is installed.
#[test]
fn a_test_without_its_stand_in_does_not_reach_the_real_terminal() {
    for terminal in ["herdr", "rex", "tmux", "orca"] {
        let stage = Stage::new();
        // The real programs, as they would be installed
        let installed = stage.dir.join("installed");
        let marker = stage.dir.join("the-real-one-was-called");
        fs::create_dir(&installed).unwrap();
        for name in ["herdr", "rex", "tmux", "orca", "claude", "codex"] {
            let text = format!("#!/bin/bash\necho \"{name} $*\" >> '{}'", marker.display());
            script(&installed.join(name), &text);
        }
        let mut inherited = installed.into_os_string();
        inherited.push(":");
        inherited.push(common::path());

        let pefleet = |words: &[&str]| {
            let mut command = stage.command(executable(), terminal);
            command
                .env_remove(format!("PEFLEET_{}", terminal.to_uppercase()))
                .env("PATH", stage.path_over(&inherited))
                .env("PEFLEET_WORKTREE", "0")
                .args(words);
            outcome(&stage, command, "")
        };
        pefleet(&["init"]);
        pefleet(&["add", "a", "Do it"]);
        pefleet(&["tick"]);

        assert!(!marker.exists(), "{terminal}: {}", read(&marker));
        // As at the end of any test
        let failed = panic::catch_unwind(AssertUnwindSafe(|| drop(stage)));
        let failure = failed.expect_err("the test passes");
        let message = failure.downcast_ref::<String>().unwrap();
        let first = message.lines().nth(1).unwrap_or_default();
        assert!(first.starts_with(&format!("{terminal} ")), "{message}");
    }
}

/// Every other file gets the `PATH` from `common`, which puts the stand-ins that fail in front.
#[test]
fn only_common_reads_the_path_of_the_tests() {
    let tests = root().join("crates/pefleet/tests");
    let mut readers = vec![];
    look(&tests, &mut |file, text| {
        let reads = ["var(\"PATH\")", "var_os(\"PATH\")"];
        if reads.iter().any(|read| text.contains(read)) {
            readers.push(file.strip_prefix(&tests).unwrap().display().to_string());
        }
    });
    assert_eq!(readers, ["common/mod.rs"]);
}

fn look(dir: &Path, found: &mut impl FnMut(&Path, &str)) {
    let mut entries: Vec<_> = fs::read_dir(dir).unwrap().flatten().collect();
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            look(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found(&path, &read(&path));
        }
    }
}
