use crate::common;

use std::fs;
use std::os::fd::AsFd;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use common::{Temp, args, read, script};
use pefleet::drivers::Probe;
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
        // Everything else waits meanwhile.
        assert!(run.grace <= Duration::from_secs(10));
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
    let missing = Program::new("/nonexistent/program");
    assert_eq!(missing.stdout(&[""]), "");
    assert!(missing.merged(&[""]).1.contains("cannot run"));
}

// --- Short calls with a time limit ----------------------------------------------

fn within(dir: &Path, limit: Duration) -> Probe<'_> {
    Probe {
        scratch: dir,
        limit,
        stop: None,
    }
}

const PLENTY: Duration = Duration::from_secs(30);

#[test]
fn limited_calls() {
    let t = Temp::new();
    let (bash, probe) = (Program::new("bash"), within(&t, PLENTY));
    let both = "echo one; echo two >&2; echo three; echo; exit 3";
    let (end, out) = bash.limited(&["-c", both], &probe);
    assert_eq!((end, &*out), (End::Exited(3), "one\ntwo\nthree"));
    let said = bash.outputs(&["-c", both], &probe);
    assert_eq!(said.end, End::Exited(3));
    assert_eq!(
        (&*said.out, &*said.err),
        (&b"one\nthree\n\n"[..], &b"two\n"[..])
    );
    assert_eq!(bash.finish(&["-c", both], &probe), End::Exited(3));
    let reads = ["-c", "read -r line; [ \"$line\" = text ]"];
    assert_eq!(bash.feed(&reads, "text\n", &probe), End::Exited(0));
    let left = fs::read_dir(&*t).unwrap().count();
    assert_eq!(left, 0, "short-lived files");
}

#[test]
fn limited_call_leaves_no_file_even_if_pefleet_is_killed() {
    let t = Temp::new();
    let list = format!("sleep 0.5; ls -A '{}'", t.display());
    let said = Program::new("bash").outputs(&["-c", &list], &within(&t, PLENTY));
    assert_eq!((said.end, &*said.out), (End::Exited(0), &b""[..]));
}

#[test]
fn only_the_program_itself_can_answer() {
    let t = Temp::new();
    let probe = within(&t, PLENTY);
    let bash = |command| Program::new("bash").finish(&["-c", command], &probe);
    for command in ["exit 0", "exit 1", "exit 4"] {
        assert!(bash(command).is_answer(), "{command}");
    }
    for command in ["no-such-program", "/", "kill -KILL $$"] {
        assert!(!bash(command).is_answer(), "{command}");
    }
    let missing = Program::new(t.join("missing"));
    assert!(!missing.finish(&[""], &probe).is_answer());
    let gone = t.join("gone");
    let nowhere = within(&gone, PLENTY);
    assert!(
        !Program::new("true")
            .outputs(&[""], &nowhere)
            .end
            .is_answer()
    );
}

#[test]
fn program_that_hangs_and_reads_nothing_is_cut_off() {
    let t = Temp::new();
    let begin = Instant::now();
    let probe = within(&t, Duration::from_millis(300));
    // More than fits into a pipe
    let text = "x".repeat(1 << 20);
    let end = Program::new("bash").feed(&["-c", "sleep 60"], &text, &probe);
    assert_eq!(end, End::TimedOut);
    assert!(!end.is_answer());
    assert!(begin.elapsed() < Duration::from_secs(20));
    // One that ends well without all of it has not done its work.
    let end = Program::new("bash").feed(&["-c", "exit 0"], &text, &within(&t, PLENTY));
    assert_eq!(end, End::Exited(1));
}

#[test]
fn program_that_may_leave_its_input_ends_with_its_own_code() {
    let t = Temp::new();
    // More than fits into a pipe
    let text = "x".repeat(1 << 20);
    let (bash, out) = (Program::new("bash"), t.join("out"));
    for code in [0, 3] {
        let args = args(&["-c", &format!("exit {code}")]);
        let run = Run {
            input: Some(text.as_bytes()),
            may_leave_input: true,
            ..Run::new(&bash, &args, &out)
        };
        assert_eq!(run.run(), End::Exited(code));
    }
}

/// A terminal starts its server like this, and a `PEFLEET_NOTIFY` a mail that takes long.
#[test]
fn limited_call_can_leave_something_in_the_background() {
    let t = Temp::new();
    let command = format!("sleep 60 & echo $! > '{}'", t.join("child").display());
    let end = Program::new("bash").finish(&["-c", &command], &within(&t, PLENTY));
    assert_eq!(end, End::Exited(0));
    let child = read(&t.join("child"));
    assert!(kill("-0", child.trim()));
    assert!(kill("-KILL", child.trim()));
}

#[test]
fn a_short_call_with_patience_ends_and_counts_as_failed() {
    let t = Temp::new();
    let patient = |secs: f64| Program::new("bash").within(Duration::from_secs_f64(secs), &t);
    let slow = ["-c", "echo begun; sleep 30"];
    let start = Instant::now();
    assert!(!patient(0.2).output(&slow).0);
    assert!(!patient(0.2).succeeds(&slow));
    assert!(start.elapsed() < Duration::from_secs(10));
    assert_eq!(patient(0.2).answer(&slow), (None, String::new()));
    let late = "bash has not answered within 0s";
    assert_eq!(patient(0.2).merged(&slow), (false, late.into()));
    assert!(start.elapsed() < Duration::from_secs(20));
    let fails = ["-c", "echo no; echo why >&2; exit 128"];
    assert_eq!(patient(30.0).answer(&fails), (Some(128), "no".into()));
    assert_eq!(patient(30.0).merged(&fails), (false, "no\nwhy".into()));
    let answer = patient(30.0).output(&["-c", "echo yes"]);
    assert_eq!(answer, (true, "yes".into()));
}
