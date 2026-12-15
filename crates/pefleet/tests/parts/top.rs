//! `top` in a pseudo-terminal: it ends when it is told to, and gives the terminal back in any case.

use crate::common;

use std::fs;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};
use std::thread;
use std::time::{Duration, Instant};

use common::pty::{BEGIN, END, Kind, Pty};
use common::{Session, Stage, Started, put, root, run, script, within, write};
use serde_json::json;

/// The object that `src/top/tests.rs` uses
fn object(stage: &Stage) -> String {
    let file = stage.dir.join("state.json");
    let text = root().join("crates/pefleet/tests/texts/top.json");
    write(&file, &fs::read_to_string(text).unwrap());
    file.to_str().unwrap().into()
}

#[test]
fn it_gives_the_terminal_back_however_it_ends() {
    let signal = |signal: libc::c_int| {
        move |top: &Child, _: &mut fs::File| {
            // SAFETY: this is a process that this test has started and not waited for yet.
            unsafe { libc::kill(top.id() as libc::pid_t, signal) };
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
        let mut pty = Pty::new();
        let before = pty.settings();
        let mut top = pty.start(&stage, &["--from", &object(&stage)]);
        pty.wait_for("QUEUE");
        assert!(pty.text().starts_with(BEGIN), "{name}");
        assert_ne!(pty.settings(), before, "{name}");
        end(&top, &mut pty.keys);
        assert_eq!(top.wait().unwrap().code(), Some(code), "{name}");
        pty.wait_for(END);
        assert_eq!(pty.settings(), before, "{name}");
    }
}

/// A person has closed the window. This terminal is not the one of a session, so no signal says so, as for a `top` that
/// ignores SIGHUP.
#[test]
fn it_ends_without_a_signal_when_its_terminal_is_gone() {
    let stage = Stage::new();
    // Nothing else has the terminal open, so it is gone with this.
    let mut pty = Pty::stuck();
    let mut top = pty.start(&stage, &["--from", &object(&stage)]);
    // SAFETY: fcntl only takes numbers here, and the file is open.
    unsafe { libc::fcntl(pty.keys.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) };
    let (mut bytes, mut seen) = ([0; 4096], Vec::new());
    let shows = within(Duration::from_secs(20), || {
        while let Ok(read @ 1..) = pty.keys.read(&mut bytes) {
            seen.extend(&bytes[..read]);
        }
        String::from_utf8_lossy(&seen).contains("QUEUE")
    });
    assert!(shows, "{:?}", String::from_utf8_lossy(&seen));
    drop(pty);
    assert!(top.wait().unwrap().success());
}

#[test]
fn it_follows_the_file_and_the_keys() {
    let stage = Stage::new();
    let file = object(&stage);
    let mut pty = Pty::new();
    let mut top = pty.start(&stage, &["--from", &file, "--still"]);
    pty.wait_for("TRACE");
    pty.keys.write_all(b"t").unwrap();
    pty.wait_for("FLOW");
    pty.keys.write_all(b"Tm").unwrap();
    pty.wait_for("hold");
    // Somebody is still writing the file.
    let whole = fs::read_to_string(&file).unwrap();
    fs::write(&file, &whole[..whole.len() / 2]).unwrap();
    thread::sleep(Duration::from_millis(1500));
    assert_eq!(top.try_wait().unwrap(), None);
    fs::write(&file, whole.replace("\"checkout\"", "\"warehouse\"")).unwrap();
    pty.wait_for("warehouse");
    pty.keys.write_all(b"q").unwrap();
    assert!(top.wait().unwrap().success());
}

#[test]
fn it_refuses_what_it_cannot_show() {
    let stage = Stage::new();
    let file = object(&stage);
    write(&stage.dir.join("half.json"), "{\"as_of\": 1, ");
    for (words, why) in [
        (
            &["top", "a"][..],
            "usage: top [--all | --everywhere | --from FILE] [--no-text] [--still] [--ascii] [--terminal-colors]",
        ),
        (&["top"], "no queue at DIR/home/queue.json"),
        (&["top", "--from"], "without a value: --from"),
        (
            &["top", "--all", "--from", &file],
            "use either --all or --from",
        ),
        (
            &["top", "--everywhere", "--from", &file],
            "use either --all or --from",
        ),
        (
            &["top", "--everywhere"],
            "prints the same as JSON: PEFLEET_HOME=DIR/home pefleet state --everywhere",
        ),
        (
            &["top", "--from", "DIR/none.json"],
            "cannot read DIR/none.json",
        ),
        (
            &["top", "--from", "DIR/half.json"],
            "cannot read DIR/half.json",
        ),
        (&["top", "--from", &file], "this needs a terminal"),
    ] {
        let outcome = run(&stage, "herdr", words, "");
        assert_eq!(outcome.code, Some(1), "{words:?}");
        assert!(outcome.err.contains(why), "{words:?}: {}", outcome.err);
        assert_eq!(outcome.out, "", "{words:?}");
    }
    put(&stage, &json!([]));
    let outcome = run(&stage, "herdr", &["top"], "");
    let why = "pefleet: top needs a terminal to show something in. For programs, this prints the same as JSON: PEFLEET_HOME=DIR/home pefleet state\n";
    assert_eq!((outcome.code, &*outcome.err), (Some(1), why));
}

#[test]
fn what_the_workers_run_is_shown_unless_somebody_must_not_see_it() {
    let stage = Stage::new();
    let file = stage.dir.join("projects/s.jsonl");
    let started = common::now() - 100;
    let record = Session(Vec::new()).calls(1, "t", "Bash", json!({"command": "make SECRET"}));
    let mut record = record.0[0].clone();
    record["timestamp"] = json!(common::utc(started + 1));
    write(&file, &format!("{record}\n"));
    put(
        &stage,
        &json!([{"id": "a", "prompt": "x", "status": "running", "token": "0a1b", "started_at": started, "pane": "p",
            "transcript": file, "transcript_token": "0a1b"}]),
    );
    let object = run(&stage, "herdr", &["state", "--work"], "").out;
    assert!(object.contains("make SECRET"), "{object}");
    let saved = stage.dir.join("state.json");
    // `run` has put a word into the place of the present time.
    write(
        &saved,
        &object.replace(":NOW", &format!(":{}", common::now())),
    );
    let from = ["--from", saved.to_str().unwrap()];
    for source in [&[][..], &from] {
        for (option, shown) in [("--still", true), ("--no-text", false)] {
            let mut pty = Pty::new();
            let mut top = pty.start(&stage, &[source, &[option]].concat());
            let screen = pty.wait_until_it_shows("bash");
            assert_eq!(
                screen.contains("SECRET"),
                shown,
                "{source:?} {option}\n{screen}"
            );
            pty.keys.write_all(b"q").unwrap();
            assert!(top.wait().unwrap().success());
        }
    }
}

#[test]
fn it_shows_only_what_the_terminal_can() {
    let stage = Stage::new();
    let file = object(&stage);
    let usual = Kind::default();
    let wide = Kind {
        wide: "●", ..usual
    };
    let silent = Kind {
        answers: false,
        ..usual
    };
    let (all, marks, ascii) = ("┏─┤ LINE", "┏─┤ LINE", "+-| LINE");
    for (kind, words, more, edge, at_work) in [
        (usual, &[][..], &[][..], all, "● at work"),
        (wide, &[], &[], marks, "* at work"),
        (silent, &[], &[], ascii, "* at work"),
        (usual, &["--ascii"], &[], ascii, "* at work"),
        (usual, &[], &[("LC_ALL", "C")], ascii, "* at work"),
    ] {
        let mut pty = Pty::like(kind);
        let mut top = pty.start_with(&stage, &[&["--from", &file], words].concat(), more);
        let screen = pty.wait_until_it_shows("QUEUE");
        assert!(
            screen.contains(edge) && screen.contains(at_work),
            "{screen}"
        );
        pty.keys.write_all(b"q").unwrap();
        assert!(top.wait().unwrap().success());
    }
}

#[test]
fn without_colors_none_is_sent() {
    let stage = Stage::new();
    let file = object(&stage);
    let colors = |more: &[(&str, &str)]| {
        let mut pty = Pty::new();
        let mut top = pty.start_with(&stage, &["--from", &file, "--still"], more);
        pty.wait_until_it_shows("QUEUE");
        pty.keys.write_all(b"q").unwrap();
        assert!(top.wait().unwrap().success());
        let text = pty.text();
        (text.contains(";38;2;"), text.contains(";48;2;"))
    };
    assert_eq!(colors(&[]), (true, true));
    assert_eq!(colors(&[("NO_COLOR", "1")]), (false, false));
    assert_eq!(colors(&[("TERM", "linux")]), (false, false));
}

#[test]
fn the_colors_can_be_those_of_the_terminal() {
    let stage = Stage::new();
    let file = object(&stage);
    let mut pty = Pty::new();
    let mut top = pty.start(&stage, &["--from", &file, "--terminal-colors"]);
    pty.wait_until_it_shows("QUEUE");
    pty.keys.write_all(b"q").unwrap();
    assert!(top.wait().unwrap().success());
    let text = pty.text();
    assert!(text.contains("\x1b[0;35m"), "{text:?}");
    for own in ["38;2;", "48;2;", "38;5;", "48;5;"] {
        assert!(!text.contains(own), "{own} in {text:?}");
    }
}

#[test]
fn a_person_can_open_a_goal_and_go_back() {
    let stage = Stage::new();
    let file = object(&stage);
    for (columns, lines, view) in [(80, 24, "WAITING 3"), (150, 44, "QUEUE")] {
        let mut pty = Pty::like(Kind {
            columns,
            lines,
            ..Kind::default()
        });
        let mut top = pty.start(&stage, &["--from", &file]);
        pty.wait_until_it_shows(view);
        for (key, shown) in [
            (&b"\x1b[B\x1bOB"[..], view),
            (b"\r", "impl, step 1 of 4"),
            (b"\x1b", view),
            (b"?", "draw everything again"),
        ] {
            pty.keys.write_all(key).unwrap();
            pty.wait_until_it_shows(shown);
        }
        pty.keys.write_all(b"q").unwrap();
        assert!(top.wait().unwrap().success());
    }
}

/// A stand-in for git, with the name that a program looks for. It is only about showing a diff. The real one gets all else.
/// `show` is what it does then, after `--quiet` has said with `changes` whether there is anything to see.
fn fake_git(stage: &Stage, changes: i32, show: &str) {
    let text = format!(
        r#"#!/usr/bin/env bash
case " $* " in
  *" --no-ext-diff "*) ;;
  *) PATH=${{PATH#*:}} exec git "$@" ;;
esac
echo "locks=${{GIT_OPTIONAL_LOCKS-}} dir=${{GIT_DIR-}} $*" >> "$STUB/git.log"
case " $* " in *" --quiet "*) exit {changes} ;; esac
echo $$ > "$STUB/git.pid"
{show}"#
    );
    script(&stage.agents().join("git"), &text);
}

/// The control character must not get to the terminal.
const BETWEEN: &str = "main...b\x07";

/// `top` with the details of a goal, whose diff is on its way
fn with_a_diff(stage: &Stage, pty: &mut Pty, more: &[(&str, &str)]) -> Started {
    let file = file_with_diffs(stage);
    let top = pty.start_with(stage, &["--from", &file], more);
    open_a_diff(pty);
    top
}

fn file_with_diffs(stage: &Stage) -> String {
    let mut object: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(object(stage)).unwrap()).unwrap();
    for goal in object["goals"].as_array_mut().unwrap() {
        goal["diff"] = json!(["git", "-C", "/w", "diff", BETWEEN]);
    }
    let file = stage.dir.join("diff.json");
    write(&file, &object.to_string());
    file.to_str().unwrap().into()
}

fn open_a_diff(pty: &mut Pty) {
    pty.wait_until_it_shows("QUEUE");
    pty.keys.write_all(b"\x1b[B\r").unwrap();
    pty.wait_until_it_shows("esc back");
    // The second key is from before the diff, so it must not end the view.
    pty.keys.write_all(b"dq").unwrap();
}

/// The view is there again with what was open, and gives back the terminal as it was before all of this.
fn comes_back(mut top: Started, pty: &mut Pty, before: &impl std::fmt::Debug) {
    let before = format!("{before:?}");
    pty.wait_for_times(BEGIN, 2);
    pty.wait_until_it_shows("esc back");
    assert_ne!(format!("{:?}", pty.settings()), before);
    pty.keys.write_all(b"q").unwrap();
    assert!(top.wait().unwrap().success());
    pty.wait_for_times(END, 2);
    assert_eq!(format!("{:?}", pty.settings()), before);
}

const ANY_KEY: &str = "Press any key to go back";

#[test]
fn a_diff_gets_the_terminal_until_the_person_closes_it() {
    let stage = Stage::new();
    fake_git(&stage, 1, "echo 'THE DIFF'; read -r; exit 0");
    let mut pty = Pty::new();
    let before = pty.settings();
    let top = with_a_diff(&stage, &mut pty, &[("GIT_DIR", "/elsewhere")]);
    pty.wait_for("THE DIFF");
    assert_eq!(pty.settings(), before);
    let text = pty.text();
    assert!(text.rfind(END).unwrap() < text.find("THE DIFF").unwrap());
    // Ctrl-C reaches `top` too, but is for the pager.
    for signal in [libc::SIGINT, libc::SIGQUIT] {
        // SAFETY: this is a process that this test has started and not waited for yet.
        unsafe { libc::kill(top.id() as libc::pid_t, signal) };
    }
    // Nobody reads a diff faster than that.
    thread::sleep(Duration::from_millis(2500));
    assert_eq!(pty.text().matches(BEGIN).count(), 1);
    pty.keys.write_all(b"\n").unwrap();
    comes_back(top, &mut pty, &before);
    assert!(!pty.text().contains(ANY_KEY));
    assert_eq!(
        stage.calls("git.log"),
        [
            "locks=0 dir= -C /w -c safe.bareRepository=explicit diff --no-ext-diff --quiet main...b\x07 --",
            "locks=0 dir= -C /w -c safe.bareRepository=explicit diff --no-ext-diff main...b\x07 --"
        ]
    );
}

#[test]
fn what_nobody_could_read_yet_stays_until_a_key() {
    for (changes, show, shown) in [
        (1, "echo 'THE DIFF'", "THE DIFF"),
        (1, "echo 'fatal: no'; exit 128", "fatal: no"),
        (0, "", "main...b  has no changes"),
    ] {
        let stage = Stage::new();
        fake_git(&stage, changes, show);
        let mut pty = Pty::new();
        let before = pty.settings();
        let top = with_a_diff(&stage, &mut pty, &[]);
        pty.wait_for(ANY_KEY);
        assert!(pty.text().contains(shown), "{shown}");
        thread::sleep(Duration::from_millis(300));
        assert_eq!(pty.text().matches(BEGIN).count(), 1, "{shown}");
        pty.keys.write_all(b"q").unwrap();
        comes_back(top, &mut pty, &before);
    }
}

#[test]
fn the_terminal_is_right_after_a_pager_that_could_not_clean_up() {
    let stage = Stage::new();
    fake_git(
        &stage,
        1,
        "stty raw -echo <&1; printf '\\033[?1049h\\033[?1hTHE DIFF'; exec sleep 60",
    );
    let mut pty = Pty::new();
    let before = pty.settings();
    let top = with_a_diff(&stage, &mut pty, &[]);
    pty.wait_for("THE DIFF");
    assert_ne!(pty.settings(), before);
    let pid: libc::pid_t = common::read(&stage.stub.join("git.pid"))
        .trim()
        .parse()
        .unwrap();
    // SAFETY: `top` has started this process and waits for it, so the number still belongs to it.
    unsafe { libc::kill(pid, libc::SIGKILL) };
    // It does not matter whether the view waits for a key, which depends on how fast this was.
    pty.wait_for_times("\x1b[?1000l", 2);
    pty.keys.write_all(b" ").unwrap();
    comes_back(top, &mut pty, &before);
}

#[test]
fn without_git_the_view_says_so_and_comes_back() {
    let stage = Stage::new();
    let mut pty = Pty::new();
    let before = pty.settings();
    let none = stage.dir.join("none");
    fs::create_dir(&none).unwrap();
    let top = with_a_diff(&stage, &mut pty, &[("PATH", none.to_str().unwrap())]);
    pty.wait_for("cannot run git: ");
    pty.wait_for(ANY_KEY);
    pty.keys.write_all(b" ").unwrap();
    comes_back(top, &mut pty, &before);
}

#[test]
fn a_signal_to_end_counts_once_the_pager_is_closed() {
    let stage = Stage::new();
    fake_git(
        &stage,
        1,
        "echo 'THE DIFF'; read -r; stty raw -echo <&1; kill -9 $$",
    );
    let mut pty = Pty::new();
    let before = pty.settings();
    let mut top = with_a_diff(&stage, &mut pty, &[]);
    pty.wait_for("THE DIFF");
    // SAFETY: this is a process that this test has started and not waited for yet.
    unsafe { libc::kill(top.id() as libc::pid_t, libc::SIGTERM) };
    thread::sleep(Duration::from_millis(300));
    assert_eq!(top.try_wait().unwrap(), None);
    pty.keys.write_all(b"\n").unwrap();
    assert_eq!(top.wait().unwrap().code(), Some(143));
    assert_eq!(pty.settings(), before);
    // Also what the pager could not undo
    pty.wait_for_times("\x1b[?1l", 2);
    assert_eq!(pty.text().matches(BEGIN).count(), 1);
}

#[test]
fn a_shell_can_stop_the_pager_and_go_on_with_it_or_end_it() {
    let stage = Stage::new();
    fake_git(&stage, 1, "echo 'THE DIFF'; while :; do read -r; done");
    let mut pty = Pty::new();
    let mut shell = stage.command("bash", "herdr");
    shell.args(["--norc", "--noprofile", "-i"]);
    pty.give_to(&mut shell);
    const PROMPT: &str = "READY> ";
    shell.env("PS1", PROMPT);
    shell.stderr(pty.inside.try_clone().unwrap());
    // SAFETY: both are allowed between fork and exec, and touch no memory.
    unsafe {
        shell.pre_exec(|| {
            let is_own = libc::setsid() != -1 && libc::ioctl(0, libc::TIOCSCTTY as _, 0) != -1;
            is_own
                .then_some(())
                .ok_or_else(std::io::Error::last_os_error)
        });
    }
    let mut shell = Started(shell.spawn().unwrap());
    pty.wait_for(PROMPT);
    let top = format!(
        "{} top --from {}\n",
        common::executable().display(),
        file_with_diffs(&stage)
    );
    pty.keys.write_all(top.as_bytes()).unwrap();
    pty.wait_for(BEGIN);
    open_a_diff(&mut pty);
    pty.wait_for("THE DIFF");
    pty.keys.write_all(b"\x1a").unwrap();
    pty.wait_for("Stopped");
    pty.wait_for_times(PROMPT, 2);
    pty.keys.write_all(b"fg\n").unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    // Ctrl-Z throws away what was typed and not read. So first, the shell has to say which job goes on.
    while !pty
        .text()
        .rsplit(PROMPT)
        .next()
        .unwrap()
        .contains("top --from")
    {
        assert!(Instant::now() < end, "no fg: {:?}", pty.text());
        thread::sleep(Duration::from_millis(10));
    }
    // It can only be stopped again if it has gone on.
    while pty.text().matches("Stopped").count() < 2 {
        assert!(Instant::now() < end, "it does not go on: {:?}", pty.text());
        pty.keys.write_all(b"\x1a").unwrap();
        thread::sleep(Duration::from_millis(100));
    }
    pty.wait_for_times(PROMPT, 3);
    pty.keys.write_all(b"kill %1\n").unwrap();
    // The shell says how a job has ended before its next prompt.
    let end = Instant::now() + Duration::from_secs(20);
    while !pty.text().contains("Exit 143") {
        assert!(Instant::now() < end, "it is still there: {:?}", pty.text());
        pty.keys.write_all(b"\n").unwrap();
        thread::sleep(Duration::from_millis(100));
    }
    pty.keys.write_all(b"exit\n").unwrap();
    assert!(shell.wait().is_ok());
}

/// What is read can be on a disk that does not answer.
#[test]
fn it_ends_also_while_a_look_gets_no_answer() {
    let stage = Stage::new();
    put(&stage, &json!([]));
    let mut pty = Pty::new();
    let mut top = pty.start(&stage, &[]);
    pty.wait_until_it_shows("QUEUE");
    let pipe = stage.dir.join("pipe");
    assert!(
        Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    fs::rename(&pipe, stage.queue()).unwrap();
    // Nobody ever writes into it. Opened for both directions, it does not wait here for the other side.
    let _other_side = fs::File::options()
        .read(true)
        .write(true)
        .open(stage.queue())
        .unwrap();
    assert!(pty.screen().contains("QUEUE"));
    pty.keys.write_all(b"q").unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while top.try_wait().unwrap().is_none() {
        assert!(Instant::now() < end, "it goes on");
        thread::sleep(Duration::from_millis(10));
    }
    pty.wait_for(END);
}

#[test]
fn it_waits_for_a_file_that_is_being_written() {
    let stage = Stage::new();
    let file = object(&stage);
    let whole = fs::read(&file).unwrap();
    fs::write(&file, "").unwrap();
    let mut pty = Pty::new();
    let mut top = pty.start(&stage, &["--from", &file]);
    thread::sleep(Duration::from_millis(300));
    fs::write(&file, whole).unwrap();
    pty.wait_for("QUEUE");
    pty.keys.write_all(b"q").unwrap();
    assert!(top.wait().unwrap().success());
}

#[test]
fn a_signal_ends_it_also_when_the_terminal_takes_nothing() {
    let stage = Stage::new();
    put(&stage, &json!([]));
    for words in [&["--from", &object(&stage)][..], &[]] {
        ends_with_a_stuck_terminal(&stage, words);
    }
}

fn ends_with_a_stuck_terminal(stage: &Stage, words: &[&str]) {
    let pty = Pty::stuck();
    let before = pty.settings();
    let mut top = pty.start(stage, words);
    let end = Instant::now() + Duration::from_secs(20);
    while pty.settings() == before {
        assert!(Instant::now() < end);
        thread::sleep(Duration::from_millis(10));
    }
    // By then, the first picture is more than the terminal holds back.
    thread::sleep(Duration::from_millis(500));
    while top.try_wait().unwrap().is_none() {
        assert!(Instant::now() < end, "it goes on");
        // SAFETY: this is a process that this test has started and not waited for yet.
        unsafe { libc::kill(top.id() as libc::pid_t, libc::SIGTERM) };
        thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(top.wait().unwrap().code(), Some(143));
    assert_eq!(pty.settings(), before);
}
