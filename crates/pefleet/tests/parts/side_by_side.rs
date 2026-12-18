//! `tests/cargo.sh`, which runs the programs of `cargo test` side by side. What cargo has built is made up here.

use crate::common;

use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use common::{Started, Temp, read, root, script, write};
use serde_json::json;

/// The script with a cargo that has built these programs. `build` and `examples` are how its two calls end.
fn command(dir: &Temp, programs: &[(&str, &str)], build: &str, examples: &str) -> Command {
    let built = |name: &str, test: bool| {
        let (manifest, program) = (dir.join("a crate/Cargo.toml"), dir.join(name));
        json!({"reason": "compiler-artifact", "target": {"name": name, "kind": ["test"]}, "profile": {"test": test},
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
        "#!/bin/sh\necho \"$*\" >> '{top}/calls'\ncase \"$*\" in *--doc*) {examples} ;; esac\ncat '{top}/messages'\n{build}"
    );
    script(&dir.join("bin/cargo"), &cargo);
    let path = common::path();
    let path = path.to_str().unwrap();
    let mut command = Command::new("bash");
    command
        .arg(root().join("tests/cargo.sh"))
        .arg("--locked")
        .env("PATH", format!("{top}/bin:{path}"));
    command
}

/// Run it. Gives back whether it succeeded, and what it printed.
fn run(dir: &Temp, programs: &[(&str, &str)], build: &str) -> (bool, String) {
    ended(command(dir, programs, build, "exit 0"))
}

fn ended(mut command: Command) -> (bool, String) {
    let output = command.output().unwrap();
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
        "FAILED fails (test), ",
        "FAILED dies (test), ",
        "why it fails\n",
        "this one passes\n",
    ] {
        assert!(printed.contains(line), "{line}: {printed}");
    }
}

/// A mistake that only this bash makes something of would otherwise be found in CI, after the landing.
#[test]
fn on_macos_the_programs_find_the_bash_that_comes_with_it() {
    if !cfg!(target_os = "macos") {
        return;
    }
    let dir = scene();
    // Whoever calls it has another one first, which also starts the script itself.
    let another =
        "#!/bin/sh\n[ \"$1\" != -c ] || { echo it is another one; exit; }\nexec /bin/bash \"$@\"";
    script(&dir.join("bin/bash"), another);
    let asks = "bash -c 'echo \"it is $BASH_VERSION\"'";
    let (good, printed) = run(&dir, &[("one", asks)], "");
    assert!(good && printed.contains("\nit is 3.2."), "{printed}");
}

/// A test that gives git no name would otherwise fail only in CI on Linux, after the landing.
#[test]
fn git_knows_nobody_in_the_programs() {
    let dir = scene();
    let asks = "git --version && ! git var GIT_COMMITTER_IDENT";
    let mut command = command(&dir, &[("one", asks)], "", "exit 0");
    // Whoever calls it has a name, in each of the ways that git knows.
    let config = dir.join("config");
    write(&config, "[user]\nname = me\nemail = me@example.invalid\n");
    command
        .env("GIT_CONFIG_GLOBAL", &config)
        .env("GIT_COMMITTER_NAME", "me")
        .env("GIT_COMMITTER_EMAIL", "me@example.invalid")
        .env("GIT_CONFIG_COUNT", "2")
        .env("GIT_CONFIG_KEY_0", "user.name")
        .env("GIT_CONFIG_VALUE_0", "me")
        .env("GIT_CONFIG_KEY_1", "user.email")
        .env("GIT_CONFIG_VALUE_1", "me@example.invalid");
    let (good, printed) = ended(command);
    assert!(good, "{printed}");
}

#[test]
fn nothing_runs_if_the_build_fails() {
    let dir = scene();
    let (good, printed) = run(&dir, &[("one", "echo it ran")], "exit 101");
    assert!(!good && !printed.contains("it ran"), "{printed}");
    let (good, _) = run(&dir, &[], "");
    assert!(!good, "a run without any test passes");
}

#[test]
fn an_example_in_a_comment_that_fails_fails_the_run() {
    let dir = scene();
    let (good, printed) = ended(command(&dir, &[("one", "true")], "", "exit 101"));
    assert!(!good, "{printed}");
}

#[test]
fn stopping_it_ends_the_programs_and_shows_what_they_said() {
    let dir = scene();
    let hangs = format!(
        "echo it hangs here; touch '{}/started'; exec sleep 60",
        dir.display()
    );
    let mut command = command(&dir, &[("hangs", &hangs)], "", "exit 0");
    let child = Started(command.stdout(Stdio::piped()).spawn().unwrap());
    let started = Instant::now();
    while !dir.join("started").exists() {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "it never started"
        );
        sleep(Duration::from_millis(20));
    }
    let script = child.id().cast_signed();
    // SAFETY: kill only takes numbers. The script has not been waited for, so the number is still its own.
    assert_eq!(unsafe { libc::kill(script, libc::SIGTERM) }, 0);
    let output = child.output();
    let printed = String::from_utf8(output.stdout).unwrap();
    assert_eq!(output.status.code(), Some(143), "{printed}");
    assert!(printed.contains("it hangs here"), "{printed}");
    // Its output ends with the last process that has it, so by now the program has ended too, or not by itself.
    assert!(
        started.elapsed() < Duration::from_secs(50),
        "the program went on"
    );
}
