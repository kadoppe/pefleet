mod common;

use std::fs;
use std::os::fd::AsFd;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use common::{Temp, args, read, script};
use pefleet::drivers::program::{End, Program, Run};

/// The `kill` of bash, because not every system has a program of that name
fn kill(signal: &str, pid: &str) -> bool {
    Program::new("bash").succeeds(&["-c", "kill \"$@\"", "bash", signal, pid])
}

/// Is the process alive whose number is in the file? Waits a moment for it to go away.
fn lives(file: &Path) -> bool {
    let pid = read(file);
    assert!(!pid.is_empty(), "{} was not written", file.display());
    let alive = || kill("-0", pid.trim());
    let until = Instant::now() + Duration::from_secs(2);
    while alive() && Instant::now() < until {
        thread::sleep(Duration::from_millis(10));
    }
    alive()
}

/// Run a bash command in `dir`, with changes to the run
fn bash(dir: &Path, command: &str, change: impl FnOnce(&mut Run)) -> End {
    let (program, args) = (Program::new("bash"), args(&["-c", command]));
    let out = dir.join("out");
    let mut run = Run {
        dir: Some(dir),
        ..Run::new(&program, &args, &out)
    };
    change(&mut run);
    run.run()
}

#[test]
fn exit_codes() {
    let t = Temp::new();
    assert_eq!(
        bash(&t, "pwd; echo oops >&2; exit 10", |_| {}),
        End::Exited(10)
    );
    assert_eq!(read(&t.join("out")), format!("{}\noops\n", t.display()));
    assert_eq!(bash(&t, "exit 124", |_| {}), End::Exited(1));
    assert_eq!(bash(&t, "kill -KILL $$", |_| {}), End::Exited(137));
    let (bash, out, gone) = (Program::new("bash"), t.join("out"), t.join("gone"));
    let mut run = Run::new(&bash, &[], &out);
    run.dir = Some(&gone);
    assert_eq!(run.run(), End::NoDirectory);
}

#[test]
fn program_that_cannot_run() {
    let t = Temp::new();
    let out = t.join("out");
    let missing = Program::new(t.join("missing"));
    assert_eq!(Run::new(&missing, &[], &out).run(), End::Exited(127));
    assert!(read(&out).contains("cannot run"));
    fs::write(t.join("data"), "").unwrap();
    let data = Program::new(t.join("data"));
    assert_eq!(Run::new(&data, &[], &out).run(), End::Exited(126));
}

#[test]
fn script_without_an_interpreter_line() {
    let t = Temp::new();
    let program = script(&t.join("plain"), "echo \"got $1\"; exit 20");
    let (out, args) = (t.join("out"), args(&["it"]));
    assert_eq!(Run::new(&program, &args, &out).run(), End::Exited(20));
    assert_eq!(read(&out), "got it\n");
    assert_eq!(program.stdout(&["it"]), "got it");
}

/// The C library would give such a script to `/bin/sh` if pefleet did nothing about it.
#[test]
fn script_without_an_interpreter_line_that_inherits_a_file() {
    let t = Temp::new();
    let out = t.join("out");
    let file = fs::File::create(t.join("file")).unwrap();
    let run = |program: &Program| {
        let mut run = Run::new(program, &[], &out);
        run.pass = Some(file.as_fd());
        run.run()
    };
    let text = "shopt -qo posix && exit 1; [[ -n $BASH_VERSION ]] && exit 20";
    let program = script(&t.join("plain"), text);
    assert_eq!(run(&program), End::Exited(20), "{}", read(&out));
    // One that is not executable stays so.
    fs::write(t.join("data"), "exit 20").unwrap();
    assert_eq!(run(&Program::new(t.join("data"))), End::Exited(126));
}

#[test]
fn limit_ends_the_whole_group() {
    let t = Temp::new();
    let command = "sleep 60 & echo $! > child; wait";
    let end = bash(&t, command, |run| run.limit = Duration::from_secs(2));
    assert_eq!((end, end.code()), (End::TimedOut, 124));
    assert!(!lives(&t.join("child")));
}

#[test]
fn program_that_ignores_the_request_to_end_is_killed() {
    let t = Temp::new();
    let command = "trap '' TERM; echo $$ > leader; while :; do sleep 0.1; done";
    let end = bash(&t, command, |run| {
        run.limit = Duration::from_secs(2);
        run.grace = Duration::from_millis(200);
    });
    assert_eq!(end, End::TimedOut);
    assert!(!lives(&t.join("leader")));
}

#[test]
fn children_outlive_the_program_only_on_request() {
    let t = Temp::new();
    let command = "sleep 60 & echo $! > child; exit 0";
    assert_eq!(bash(&t, command, |_| {}), End::Exited(0));
    assert!(!lives(&t.join("child")));
    assert_eq!(
        bash(&t, command, |run| run.keep_children = true),
        End::Exited(0)
    );
    assert!(lives(&t.join("child")));
    assert!(kill("-KILL", read(&t.join("child")).trim()));
}

#[test]
fn run_can_be_stopped_from_elsewhere() {
    let t = Temp::new();
    let stop = AtomicBool::new(false);
    thread::scope(|scope| {
        scope.spawn(|| {
            while read(&t.join("leader")).is_empty() {
                thread::sleep(Duration::from_millis(10));
            }
            stop.store(true, Ordering::Relaxed);
        });
        let command = format!("echo $$ > '{}'; sleep 60", t.join("leader").display());
        let (bash, out, args) = (Program::new("bash"), t.join("out"), args(&["-c", &command]));
        let mut run = Run::new(&bash, &args, &out);
        run.stop = Some(&stop);
        run.keep_children = true;
        let end = run.run();
        assert_eq!((end, end.code()), (End::Stopped, 143));
    });
    assert!(!lives(&t.join("leader")));
}

#[test]
fn program_that_waits_for_the_terminal_is_given_up() {
    let t = Temp::new();
    // What the system does to a program that reads the terminal from the background
    let end = bash(&t, "echo $$ > leader; kill -TTIN $$; sleep 60", |_| {});
    assert!(matches!(end, End::Exited(code) if code > 128));
    assert!(!lives(&t.join("leader")));
}

#[test]
fn short_calls() {
    let bash = Program::new("bash");
    let both = "echo one; echo two >&2; echo three; echo; exit 3";
    assert_eq!(
        bash.merged(&["-c", both]),
        (false, "one\ntwo\nthree".into())
    );
    assert_eq!(bash.stdout(&["-c", both]), "one\nthree");
    let reads = ["-c", "read -r line; [ \"$line\" = text ]"];
    let limit = Some(Duration::from_millis(300));
    assert!(bash.feed(&reads, "text\n", None) && bash.feed(&reads, "text\n", limit));
    let start = Instant::now();
    assert!(!bash.feed(&["-c", "sleep 30"], "text\n", limit));
    assert!(start.elapsed() < Duration::from_secs(10));
    let missing = Program::new("/nonexistent/program");
    assert_eq!(missing.stdout(&[""]), "");
    assert!(missing.merged(&[""]).1.contains("cannot run"));
}
