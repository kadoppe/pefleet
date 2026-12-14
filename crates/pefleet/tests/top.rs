//! `top` in a pseudo-terminal: it ends when it is told to, and gives the terminal back in any case.

mod common;

use std::fs;
use std::io::{Read, Write};
use std::mem;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::panic;
use std::process::{Child, Command, Stdio};
use std::ptr;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use common::{Stage, executable, root, run, write};
use pefleet::screen::{Depth, Grid, Screen};

const BEGIN: &str = "\x1b[?1049h\x1b[?25l";
const END: &str = "\x1b[?25h\x1b[?1049l";

/// A terminal of 150 x 44, and what has been written to it so far
struct Pty {
    keys: fs::File,
    inside: OwnedFd,
    written: Arc<Mutex<Vec<u8>>>,
}

impl Pty {
    fn new() -> Pty {
        let pty = Pty::stuck();
        let (mut reader, to) = (pty.keys.try_clone().unwrap(), pty.written.clone());
        thread::spawn(move || {
            let mut bytes = [0; 4096];
            while let Ok(read @ 1..) = reader.read(&mut bytes) {
                to.lock().unwrap().extend(&bytes[..read]);
            }
        });
        pty
    }

    /// One that nobody reads, so that it soon takes nothing more
    fn stuck() -> Pty {
        let (mut outside, mut inside) = (0, 0);
        let mut size = libc::winsize {
            ws_row: 44,
            ws_col: 150,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // SAFETY: the pointers are valid for the time of the call, and it takes null for what it need not set.
        let (outside, inside) = unsafe {
            let name = ptr::null_mut();
            let opened = libc::openpty(&mut outside, &mut inside, name, ptr::null_mut(), &mut size);
            assert_eq!(opened, 0);
            // Other tests start programs meanwhile, which must not keep this terminal open.
            libc::fcntl(outside, libc::F_SETFD, libc::FD_CLOEXEC);
            libc::fcntl(inside, libc::F_SETFD, libc::FD_CLOEXEC);
            (fs::File::from_raw_fd(outside), OwnedFd::from_raw_fd(inside))
        };
        Pty {
            keys: outside,
            inside,
            written: Arc::default(),
        }
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.written.lock().unwrap()).into_owned()
    }

    fn wait_for(&self, what: &str) {
        let end = Instant::now() + Duration::from_secs(20);
        while !self.text().contains(what) {
            assert!(Instant::now() < end, "no {what:?} in {:?}", self.text());
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// The settings that a program can leave changed
    fn settings(&self) -> impl PartialEq + std::fmt::Debug + use<> {
        // SAFETY: termios is a plain C structure, and the pointer is valid for the time of the call.
        let settings = unsafe {
            let mut settings: libc::termios = mem::zeroed();
            let got = libc::tcgetattr(self.inside.as_raw_fd(), &mut settings);
            assert_eq!(got, 0);
            settings
        };
        // While a terminal has something to read again, the system sets PENDIN itself.
        let local = settings.c_lflag & !libc::PENDIN;
        (settings.c_iflag, settings.c_oflag, local, settings.c_cc)
    }

    fn start(&self, stage: &Stage, words: &[&str]) -> Child {
        let inside = || Stdio::from(self.inside.try_clone().unwrap());
        let mut command: Command = stage.command(executable(), "herdr");
        command.arg("top").args(words).env("COLORTERM", "truecolor");
        command.env_remove("SSH_CONNECTION");
        let command = command.stdin(inside()).stdout(inside());
        command.stderr(Stdio::piped()).spawn().unwrap()
    }
}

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
        (&["top"][..], "usage: top --from FILE [--still]"),
        (&["top", "--from"], "without a value: --from"),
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
    let pty = Pty::stuck();
    let before = pty.settings();
    let mut top = pty.start(&stage, &["--from", &object(&stage)]);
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
