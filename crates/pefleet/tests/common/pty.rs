//! A terminal for programs that need one

use std::fs;
use std::io::{Read, Write};
use std::mem;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::process::{Command, Stdio};
use std::ptr;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use super::{Stage, Started, executable, start_with_usual_signals};

/// What `inbox` writes first, and last
pub const BEGIN: &str = "\x1b[?1049h\x1b[?25l";
pub const END: &str = "\x1b[?25h\x1b[?1049l";

/// What a terminal is like
#[derive(Clone, Copy)]
pub struct Kind {
    pub columns: u16,
    pub lines: u16,
    /// These characters take two columns.
    pub wide: &'static str,
    /// Does it say where its cursor is?
    pub answers: bool,
}

impl Default for Kind {
    fn default() -> Kind {
        Kind {
            columns: 150,
            lines: 44,
            wide: "",
            answers: true,
        }
    }
}

/// A terminal, and what has been written to it so far
pub struct Pty {
    pub keys: fs::File,
    pub inside: OwnedFd,
    written: Arc<Mutex<Vec<u8>>>,
}

impl Pty {
    pub fn new() -> Pty {
        Pty::like(Kind::default())
    }

    pub fn like(kind: Kind) -> Pty {
        let pty = Pty::open(kind);
        let (mut reader, to) = (pty.keys.try_clone().unwrap(), pty.written.clone());
        thread::spawn(move || {
            const WHERE: &str = "\x1b[6n";
            let (mut bytes, mut answered) = ([0; 4096], 0);
            while let Ok(read @ 1..) = reader.read(&mut bytes) {
                let mut written = to.lock().unwrap();
                written.extend(&bytes[..read]);
                let text = String::from_utf8_lossy(&written).into_owned();
                drop(written);
                // Each question comes after a character at the beginning of a line.
                let asked: Vec<&str> = text.split_inclusive(WHERE).collect();
                let asked = asked.iter().filter(|part| part.ends_with(WHERE));
                for part in asked.skip(answered).filter(|_| kind.answers) {
                    let ch = part.trim_end_matches(WHERE).chars().next_back().unwrap();
                    let column = if kind.wide.contains(ch) { 3 } else { 2 };
                    let _ = reader.write_all(format!("\x1b[1;{column}R").as_bytes());
                    answered += 1;
                }
            }
        });
        pty
    }

    /// One that nobody reads, so that it soon takes nothing more
    pub fn stuck() -> Pty {
        Pty::open(Kind::default())
    }

    fn open(kind: Kind) -> Pty {
        let (mut outside, mut inside) = (0, 0);
        let mut size = libc::winsize {
            ws_row: kind.lines,
            ws_col: kind.columns,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // On macOS, it can fail if two threads call it at once.
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        // SAFETY: the pointers are valid for the time of the call, and it takes null for what it need not set.
        let (outside, inside) = unsafe {
            let name = ptr::null_mut();
            let opened = libc::openpty(
                &mut outside,
                &mut inside,
                name,
                ptr::null_mut(),
                &raw mut size,
            );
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

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.written.lock().unwrap()).into_owned()
    }

    pub fn wait_for(&self, what: &str) {
        self.wait_for_times(what, 1);
    }

    pub fn wait_for_times(&self, what: &str, times: usize) {
        let end = Instant::now() + Duration::from_secs(20);
        while self.text().matches(what).count() < times {
            assert!(Instant::now() < end, "no {what:?} in {:?}", self.text());
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// The settings that a program can leave changed
    pub fn settings(&self) -> impl PartialEq + std::fmt::Debug + use<> {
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

    /// What the terminal shows, line by line, without colors. The view has to draw everything again for that, because it
    /// only sends what has changed.
    pub fn screen(&mut self) -> String {
        const ALL: &str = "\x1b[2J";
        const READY: &str = "\x1b[?2026l";
        let before = self.text().matches(ALL).count();
        self.keys.write_all(b"\x0c").unwrap();
        let end = Instant::now() + Duration::from_secs(20);
        let picture = loop {
            let text = self.text();
            let (_, after) = text.rsplit_once(ALL).unwrap_or_default();
            if text.matches(ALL).count() > before && after.contains(READY) {
                break after.split(READY).next().unwrap().to_string();
            }
            assert!(Instant::now() < end, "nothing is drawn");
            thread::sleep(Duration::from_millis(10));
        };
        let mut parts = picture.split("\x1b[");
        let mut screen = parts.next().unwrap().to_string();
        for part in parts {
            let end = part.find(|c: char| c.is_ascii_alphabetic()).unwrap();
            if part.starts_with(|c: char| c.is_ascii_digit()) && part[..=end].ends_with(";1H") {
                screen.push('\n');
            }
            screen.push_str(&part[end + 1..]);
        }
        screen
    }

    #[track_caller]
    pub fn wait_until_it_shows(&mut self, what: &str) -> String {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let screen = self.screen();
            if screen.contains(what) {
                return screen;
            }
            assert!(Instant::now() < end, "no {what:?} in\n{screen}");
            thread::sleep(Duration::from_millis(100));
        }
    }

    /// Let a program have this terminal. What it says on its standard error goes elsewhere.
    pub fn give_to(&self, command: &mut Command) {
        let inside = || Stdio::from(self.inside.try_clone().unwrap());
        command.env("COLORTERM", "truecolor");
        command.env("TERM", "xterm-256color");
        command.env("LC_ALL", "en_US.UTF-8");
        command.env_remove("SSH_CONNECTION");
        command.env_remove("NO_COLOR");
        command.stdin(inside()).stdout(inside());
    }

    pub fn start(&self, stage: &Stage, words: &[&str]) -> Started {
        self.start_with(stage, words, &[])
    }

    /// With these variables too
    pub fn start_with(&self, stage: &Stage, words: &[&str], more: &[(&str, &str)]) -> Started {
        let mut command: Command = stage.command(executable(), "herdr");
        command.arg("inbox").args(words);
        self.give_to(&mut command);
        command.envs(more.iter().copied());
        start_with_usual_signals(command.stderr(Stdio::piped()))
    }
}
