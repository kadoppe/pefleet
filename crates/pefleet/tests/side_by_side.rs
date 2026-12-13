//! `tests/cargo.sh`, which runs the programs of `cargo test` side by side. What cargo has built is made up here.

mod common;

use std::process::Command;

use common::{Temp, read, root, script, write};
use serde_json::json;

/// Run the script with a cargo that has built these programs. Gives back whether it succeeded, and what it printed.
fn run(dir: &Temp, programs: &[(&str, &str)], build: &str) -> (bool, String) {
    let built = |name: &str, test: bool| {
        let (manifest, program) = (dir.join("a crate/Cargo.toml"), dir.join(name));
        json!({"reason": "compiler-artifact", "target": {"name": name}, "profile": {"test": test},
            "manifest_path": manifest, "executable": program})
    };
    let mut messages = vec![json!({"reason": "build-finished"}), built("no-test", false)];
    script(
        &dir.join("no-test"),
        "#!/bin/sh\necho a program that is no test",
    );
    for (name, text) in programs {
        script(&dir.join(name), &format!("#!/bin/sh\n{text}"));
        messages.push(built(name, true));
    }
    let messages: String = messages.iter().map(|line| format!("{line}\n")).collect();
    write(&dir.join("messages"), &messages);
    write(&dir.join("a crate/Cargo.toml"), "");
    let top = dir.display();
    let cargo = format!(
        "#!/bin/sh\necho \"$*\" >> '{top}/calls'\ncase \"$*\" in *--doc*) exit 0 ;; esac\ncat '{top}/messages'\n{build}"
    );
    script(&dir.join("bin/cargo"), &cargo);
    let path = std::env::var("PATH").unwrap();
    let output = Command::new("bash")
        .arg(root().join("tests/cargo.sh"))
        .arg("--locked")
        .env("PATH", format!("{top}/bin:{path}"))
        .output()
        .unwrap();
    let printed = String::from_utf8(output.stdout).unwrap();
    (output.status.success(), printed)
}

fn scene() -> Temp {
    let dir = Temp::new();
    std::fs::create_dir(dir.join("bin")).unwrap();
    dir
}

#[test]
fn each_test_program_runs_at_the_top_of_its_crate() {
    let dir = scene();
    let (good, printed) = run(&dir, &[("one", "pwd"), ("two", "echo two says this")], "");
    assert!(good, "{printed}");
    assert!(
        printed.contains(&format!("\n{}/a crate\n", dir.display())),
        "{printed}"
    );
    assert!(printed.contains("\ntwo says this\n"), "{printed}");
    assert!(!printed.contains("a program that is no test"), "{printed}");
    let calls = read(&dir.join("calls"));
    assert!(
        calls.lines().all(|call| call.ends_with(" --locked")),
        "{calls}"
    );
    assert!(calls.contains("test --doc"), "{calls}");
}

#[test]
fn a_program_that_fails_or_dies_fails_the_run_and_stops_no_other() {
    let dir = scene();
    let programs = [
        ("fails", "echo why it fails; exit 101"),
        ("dies", "kill -9 $$"),
        ("passes", "echo this one passes"),
    ];
    let (good, printed) = run(&dir, &programs, "");
    assert!(!good, "{printed}");
    for line in [
        "FAILED fails, ",
        "FAILED dies, ",
        "why it fails\n",
        "this one passes\n",
    ] {
        assert!(printed.contains(line), "{line}: {printed}");
    }
}

#[test]
fn nothing_runs_if_the_build_fails() {
    let dir = scene();
    let (good, printed) = run(&dir, &[("one", "echo it ran")], "exit 101");
    assert!(!good && !printed.contains("it ran"), "{printed}");
    let (good, _) = run(&dir, &[], "");
    assert!(!good, "a run without any test passes");
}
