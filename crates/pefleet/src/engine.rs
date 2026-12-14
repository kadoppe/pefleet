//! The one place where a decision of the kernel gets into the queue. What follows from it is in [`crate::chain`].

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{IsTerminal, Write};
use std::mem::ManuallyDrop;
use std::os::fd::FromRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use pefleet_kernel::times::moves;
use pefleet_kernel::{Decision, Effect, Event, Queue, Refusal, Time, decide};
use serde_json::{Value, json};

use crate::drivers::{self, Harness, program::Program};
use crate::history;
use crate::settings::Settings;
use crate::store::{Locked, Store};

/// Why a command ends without success
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    Told(String),
    /// Problems of the queue, one per line
    Lines(String),
    /// There is no such command.
    Usage,
    /// End with this code. Everything has been said.
    Exit(i32),
}

impl From<String> for Failure {
    fn from(why: String) -> Self {
        Failure::Told(why)
    }
}

#[derive(Debug)]
pub enum Refused {
    /// Nothing was decided.
    Kernel(Refusal),
    Failure(Failure),
}

impl From<Failure> for Refused {
    fn from(failure: Failure) -> Self {
        Refused::Failure(failure)
    }
}

impl From<String> for Refused {
    fn from(why: String) -> Self {
        Refused::Failure(why.into())
    }
}

/// A decision that has been written
pub struct Settled {
    /// The queue before it, as it was under the lock
    pub before: Queue,
    pub queue: Queue,
    /// What to do now, in this order
    pub effects: Vec<Effect>,
    /// It answers a command, as [`Decision::own`] says.
    pub own: bool,
}

pub struct Engine {
    pub settings: Settings,
    pub store: Store,
    /// Has the log said that the history cannot be written?
    history_fails: AtomicBool,
    /// Why notifications may not have reached anybody, as far as the log has said it
    unheard: Mutex<BTreeSet<String>>,
}

impl Engine {
    pub fn new(settings: Settings) -> Self {
        let store = Store {
            path: settings.queue.clone(),
        };
        Engine {
            settings,
            store,
            history_fails: AtomicBool::new(false),
            unheard: Mutex::default(),
        }
    }

    /// Decide on the queue as it is under the lock, and write the result. `before_write` gets the new queue
    /// once the kernel has agreed, and can still prevent the write. It runs under the lock, which others
    /// wait for, so it must not take long. The lock is gone when this returns.
    pub fn settle(
        &self,
        event: &Event,
        before_write: &mut dyn FnMut(&Queue) -> Result<(), Failure>,
    ) -> Result<Settled, Refused> {
        self.settle_in(&self.store.lock()?, event, before_write)
    }

    /// The same for a caller that has the lock and keeps it.
    pub fn settle_in(
        &self,
        lock: &Locked,
        event: &Event,
        before_write: &mut dyn FnMut(&Queue) -> Result<(), Failure>,
    ) -> Result<Settled, Refused> {
        let (before, now) = (lock.read()?, now());
        let Decision {
            queue,
            effects,
            own,
        } = decide(&before, event, &self.settings.kernel, now).map_err(Refused::Kernel)?;
        before_write(&queue)?;
        if queue != before {
            lock.replace(&queue)?;
            // Under the same lock, so that the lines are in the order of the decisions
            let moves = moves(&before, &queue, event, now);
            let lines: Vec<Value> = moves.iter().map(|line| json!(line)).collect();
            self.remember(&lines);
        }
        Ok(Settled {
            before,
            queue,
            effects,
            own,
        })
    }

    /// Add to the history. Nothing depends on it, so a failure changes nothing, and the log says so once.
    pub fn remember(&self, lines: &[Value]) {
        if let Err(why) = history::append(&self.settings.home, lines)
            && !self.history_fails.swap(true, Ordering::Relaxed)
        {
            self.log(&format!("WARN {why}. The past will have a hole there"));
        }
    }

    /// Write a line to the log and to the standard error.
    pub fn log(&self, text: &str) {
        write_entry(&self.settings.home, &self.settings.log, text, None);
    }

    /// The same for what a command has decided. The log also says who gave it, if that is known.
    pub fn log_own(&self, text: &str) {
        let asker = self.asker();
        write_entry(
            &self.settings.home,
            &self.settings.log,
            text,
            asker.as_deref(),
        );
    }

    /// The session of the agent that has run this command. `None` for anybody else.
    ///
    /// Variables are inherited, also by the shell of a person in a terminal that an agent has opened. That person has
    /// a terminal in front of them, and an agent reads from a file or a pipe.
    pub fn asker(&self) -> Option<String> {
        if std::io::stderr().is_terminal() {
            return None;
        }
        let given = &self.settings.given.as_ref()?.environment;
        let variable = |name: &str| given.get(OsStr::new(name))?.to_str().map(String::from);
        self.settings.harness().asker(&variable)
    }

    pub fn notify(&self, title: &str, body: &str) {
        let own = self.settings.notifier();
        let in_home = |own: Program| self.is_in_home(own.path.as_ref());
        // The notification is shown in any case, also if this process has to end.
        let trusted =
            !own.is_some_and(in_home) || self.need_own_home().is_ok() || self.has_own_home();
        self.show(title, body, trusted);
    }

    /// The same without a question to git. Unless `trusted`, a program in the directory of the queue does not run,
    /// and the terminal shows the notification. Nothing depends on whether that works, but the log says once for each
    /// reason why it did not.
    pub fn show(&self, title: &str, body: &str, trusted: bool) {
        let own = self.settings.notifier();
        let own = own.filter(|own| trusted || !self.is_in_home(own.path.as_ref()));
        if let Some(terminal) = self.settings.terminal(&self.settings.backend) {
            let limits = self.settings.limits();
            if let Err(why) = drivers::notify(own.as_ref(), &*terminal, &limits, title, body) {
                let way_out = match (own, self.settings.notifier()) {
                    (Some(_), _) => "Repair the program in PEFLEET_NOTIFY, or name another one",
                    (None, Some(_)) => {
                        "The program in PEFLEET_NOTIFY was not used, because it is in the directory of the queue"
                    }
                    (None, None) => "PEFLEET_NOTIFY can name a program that reaches you",
                };
                self.warn_unheard(why, way_out);
            }
        }
    }

    fn warn_unheard(&self, why: String, way_out: &str) {
        let mut said = self.unheard.lock().unwrap_or_else(PoisonError::into_inner);
        if said.insert(why.clone()) {
            self.log(&format!(
                "WARN a notification may not have reached you, and later ones may not either: {why}. {way_out}"
            ));
        }
    }
}

/// A text as it stands in the log
pub fn entry(text: &str) -> String {
    format!("{} {text}", local_time(now()))
}

/// Begins the entry that says who gave the command that led to the entry before it. It is one of its own, so that this
/// one looks the same for everybody who reads the log.
pub const ASKED_BY: &str = "COMMAND from ";

/// Write an entry to the log and to the standard error. For a daemon in the background, both are the same file, which
/// then gets it once. Only the log gets the `asker`.
pub fn write_entry(home: &Path, log: &Path, text: &str, asker: Option<&str>) {
    let line = entry(text);
    if let Some(dir) = log.parent() {
        create_log_dir(home, dir);
    }
    let file = OpenOptions::new().create(true).append(true).open(log);
    if !file.as_ref().is_ok_and(is_standard_error) {
        complain(&line);
    }
    let mark = asker.map_or(String::new(), |asker| {
        entry(&format!("{ASKED_BY}{asker}")) + "\n"
    });
    // One write, so that the lines of two processes do not mix
    let written = file.and_then(|mut file| file.write_all(format!("{line}\n{mark}").as_bytes()));
    if let Err(error) = written {
        complain(&format!("cannot write {}: {error}", log.display()));
    }
}

/// Create the directory of the log, but never the home: somebody may have moved or removed that while a daemon runs.
/// If this fails, so does opening the log, which says why.
fn create_log_dir(home: &Path, dir: &Path) {
    let Ok(below) = dir.strip_prefix(home) else {
        let _ = fs::create_dir_all(dir);
        return;
    };
    let mut path = home.to_path_buf();
    for part in below {
        path.push(part);
        let _ = fs::create_dir(&path);
    }
}

fn is_standard_error(file: &File) -> bool {
    // SAFETY: nothing in pefleet closes the standard error, and the standard library opens it at the start if it was
    // closed. `ManuallyDrop` keeps it open here.
    let standard = ManuallyDrop::new(unsafe { File::from_raw_fd(libc::STDERR_FILENO) });
    let id = |file: &File| file.metadata().map(|about| (about.dev(), about.ino())).ok();
    let file = id(file);
    file.is_some() && file == id(&standard)
}

/// Print to the standard output. Whoever reads it may have gone, as in `list | head`.
pub fn say(text: &str) {
    let _ = std::io::stdout().write_all(format!("{text}\n").as_bytes());
}

pub fn complain(text: &str) {
    let _ = std::io::stderr().write_all(format!("{text}\n").as_bytes());
}

pub fn now() -> Time {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_secs() as Time)
}

/// The other way round: what [`local_time`] has made, in seconds. In the hour that comes twice when the clock is set
/// back, this can be the wrong one of the two.
pub fn seconds(local: &str) -> Option<Time> {
    let mut numbers = Vec::new();
    let mut rest = local;
    for (digits, end) in [(4, "-"), (2, "-"), (2, " "), (2, ":"), (2, ":"), (2, "")] {
        let (number, after) = rest.split_at_checked(digits)?;
        if !number.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        numbers.push(number.parse::<libc::c_int>().ok()?);
        rest = after.strip_prefix(end)?;
    }
    if !rest.is_empty() {
        return None;
    }
    // SAFETY: tm is a plain C structure, for which all zeros is a valid value.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = numbers[0] - 1900;
    tm.tm_mon = numbers[1] - 1;
    tm.tm_mday = numbers[2];
    tm.tm_hour = numbers[3];
    tm.tm_min = numbers[4];
    tm.tm_sec = numbers[5];
    // Whether it is summer time is for the system to find out.
    tm.tm_isdst = -1;
    // SAFETY: the pointer is valid for the time of the call. As in `local_time`, nothing changes TZ meanwhile.
    Some(unsafe { libc::mktime(&mut tm) } as Time)
}

pub fn local_time(time: Time) -> String {
    // SAFETY: tm is a plain C structure, for which all zeros is a valid value.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are valid for the time of the call. It reads TZ, and nothing in pefleet changes
    // the environment after the start of `main`.
    unsafe { libc::localtime_r(&(time as libc::time_t), &mut tm) };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}
