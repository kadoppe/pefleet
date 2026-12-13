//! The one place where a decision of the kernel gets into the queue, and where its effects are carried out.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

use pefleet_kernel::{Effect, Event, Queue, Refusal, Time, decide};

use crate::drivers;
use crate::files;
use crate::settings::Settings;
use crate::store::Store;

/// Why a command ends without success
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    Told(String),
    /// Problems of the queue, one per line
    Lines(String),
    /// There is no such command.
    Usage,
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

pub struct Engine {
    pub settings: Settings,
    pub store: Store,
}

impl Engine {
    pub fn new(settings: Settings) -> Self {
        let store = Store {
            path: settings.queue.clone(),
        };
        Engine { settings, store }
    }

    /// Decide on the queue as it is under the lock, and write the result. `before_write` gets the new queue
    /// once the kernel has agreed, and can still prevent the write. It runs under the lock, which others
    /// wait for, so it must not take long. The lock is gone when this returns.
    pub fn settle(
        &self,
        event: &Event,
        before_write: &mut dyn FnMut(&Queue) -> Result<(), Failure>,
    ) -> Result<Vec<Effect>, Refused> {
        let lock = self.store.lock()?;
        let queue = lock.read()?;
        let decision =
            decide(&queue, event, &self.settings.kernel, now()).map_err(Refused::Kernel)?;
        before_write(&decision.queue)?;
        if decision.queue != queue {
            lock.replace(&decision.queue)?;
        }
        Ok(decision.effects)
    }

    /// Do what follows from a decision, in its order.
    pub fn act(&self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::Log(text) => self.log(&text),
                Effect::Reply(text) => say(&text),
                Effect::Notify { title, body } => self.notify(&title, &body),
                Effect::RemoveState { goal } => files::remove_goal_state(&self.settings, &goal),
                // Only rounds, `continue` and `clean` lead to these, and they are not part of this version.
                Effect::Launch { .. }
                | Effect::Send { .. }
                | Effect::RunCheck { .. }
                | Effect::RunWatcher { .. }
                | Effect::RemoveWorktree { .. } => unreachable!("no command here needs a worker"),
            }
        }
    }

    /// Write a line to the log and to the standard error.
    pub fn log(&self, text: &str) {
        let line = format!("{} {text}", local_time(now()));
        complain(&line);
        let path = &self.settings.log;
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        // One write, so that the lines of two processes do not mix
        let file = OpenOptions::new().create(true).append(true).open(path);
        let written = file.and_then(|mut file| file.write_all(format!("{line}\n").as_bytes()));
        if let Err(error) = written {
            complain(&format!("cannot write {}: {error}", path.display()));
        }
    }

    pub fn notify(&self, title: &str, body: &str) {
        if let Some(terminal) = self.settings.terminal(&self.settings.backend) {
            let own = self.settings.notifier();
            drivers::notify(own.as_ref(), &*terminal, title, body);
        }
    }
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

fn local_time(time: Time) -> String {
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
