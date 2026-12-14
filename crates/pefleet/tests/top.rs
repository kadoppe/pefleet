//! `top` in a pseudo-terminal: it ends when it is told to, and gives the terminal back in any case.

mod common;

use std::fs;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::panic;
use std::process::{Child, Command};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use common::pty::{Kind, Pty};
use common::{Session, Stage, put, root, run, write};
use pefleet::screen::{Depth, Grid, Screen};
use serde_json::json;

const BEGIN: &str = "\x1b[?1049h\x1b[?25l";
const END: &str = "\x1b[?25h\x1b[?1049l";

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

/// The hook for panics belongs to the whole process, so only one test here can have it.
#[test]
fn the_message_of_a_panic_comes_after_the_screen_is_back() {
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

#[test]
fn it_refuses_what_it_cannot_show() {
    let stage = Stage::new();
    let file = object(&stage);
    write(&stage.dir.join("half.json"), "{\"as_of\": 1, ");
    for (words, why) in [
        (
            &["top", "a"][..],
            "usage: top [--all | --from FILE] [--no-text] [--still] [--ascii]",
        ),
        (&["top"], "no queue at DIR/home/queue.json"),
        (&["top", "--from"], "without a value: --from"),
        (
            &["top", "--all", "--from", &file],
            "use either --all or --from",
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
