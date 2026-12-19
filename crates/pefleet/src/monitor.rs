//! A queue's request for a listener. Only the daemon reports transitions.
//! The record is independent of the position from which wait reads the log.

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use pefleet_kernel::Queue;
use pefleet_kernel::monitor::{self, Listener, Notice, State};
use serde_json::json;

use crate::engine::{Engine, now};
use crate::flock;

/// Separate from wait.json, which is replaced on each save.
pub const WAITING: &str = "wait.lock";
const RECORD: &str = "monitor.json";

pub fn listener(home: &Path) -> Result<Listener, String> {
    let path = home.join(WAITING);
    match flock::probe(&path) {
        Ok(true) => Ok(Listener::Present),
        Ok(false) => Ok(Listener::Absent),
        Err(error) => Err(format!("cannot check {}: {error}", path.display())),
    }
}

pub fn read(home: &Path) -> Result<State, String> {
    let path = home.join(RECORD);
    let bad = |why: String| {
        format!(
            "cannot read {}: {why}. Check the file and its version before moving it aside",
            path.display()
        )
    };
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path);
    let file = match file {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(State::Off),
        result => result.map_err(|error| bad(error.to_string()))?,
    };
    if !file
        .metadata()
        .map_err(|error| bad(error.to_string()))?
        .is_file()
    {
        return Err(bad("expected a regular file".into()));
    }
    let mut record: serde_json::Value =
        serde_json::from_reader(file).map_err(|error| bad(error.to_string()))?;
    if record["version"] != 1 {
        return Err(bad("expected version 1".into()));
    }
    record
        .as_object_mut()
        .expect("a version belongs to an object")
        .remove("version");
    let state = serde_json::from_value(record.clone()).map_err(|error| bad(error.to_string()))?;
    if json!(state) != record || record["since"].as_i64().is_some_and(|since| since < 0) {
        return Err(bad("invalid monitoring state".into()));
    }
    Ok(state)
}

/// The caller holds the queue lock. Never follow a temporary file left by another process.
fn save(engine: &Engine, state: State) -> Result<(), String> {
    let home = &engine.settings.home;
    let path = home.join(RECORD);
    let failed = |error: std::io::Error| format!("cannot save {}: {error}", path.display());
    let pid = std::process::id();
    let mut temp = home.join(format!("{RECORD}.{pid}.tmp"));
    let mut attempt = 0;
    let mut file = loop {
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)
        {
            // The previous owner of this PID may have died before the rename.
            Err(error) if error.kind() == ErrorKind::AlreadyExists && attempt < 10 => {
                attempt += 1;
                temp = home.join(format!("{RECORD}.{pid}.{attempt}.tmp"));
            }
            result => break result.map_err(failed)?,
        }
    };
    let mut record = json!(state);
    record["version"] = json!(1);
    let written = writeln!(file, "{record}");
    if engine.has_lost_its_home() {
        return Err("the queue directory changed while saving monitoring state".into());
    }
    written
        .and_then(|()| fs::rename(&temp, path.as_path()))
        .map_err(|error| {
            let _ = fs::remove_file(&temp);
            failed(error)
        })
}

pub fn set(engine: &Engine, enabled: bool) -> Result<State, String> {
    let _lock = engine.lock()?;
    let before = read(&engine.settings.home)?;
    let after = match (enabled, before) {
        (false, _) => State::Off,
        (true, State::Off) => State::Ready,
        (true, state) => state,
    };
    if after != before {
        save(engine, after)?;
    }
    Ok(after)
}

#[derive(Default)]
pub struct Monitor {
    continuous: bool,
    warning: Option<String>,
}

impl Monitor {
    pub fn interrupted(&mut self) {
        self.continuous = false;
    }

    pub fn check(&mut self, engine: &Engine, queue: &Queue) {
        let mut warning = None;
        match self.sample(engine, queue, &mut warning) {
            Ok(notice) => report(engine, notice),
            Err(error) => {
                self.interrupted();
                warning = Some(error);
            }
        }
        if !engine.is_over() && warning != self.warning {
            if let Some(why) = &warning {
                engine.log(&format!("MONITOR {why}"));
            }
            self.warning = warning;
        }
    }

    fn sample(
        &mut self,
        engine: &Engine,
        queue: &Queue,
        warning: &mut Option<String>,
    ) -> Result<Notice, String> {
        let home = &engine.settings.home;
        let before = read(home)?;
        if before == State::Off {
            return Ok(Notice::None);
        }
        if engine.need_own_home().is_err() || engine.is_over() {
            self.interrupted();
            return Ok(Notice::None);
        }
        let seen = listener(home).unwrap_or_else(|why| {
            *warning = Some(why);
            Listener::Unknown
        });
        let prior = if self.continuous {
            before
        } else {
            before.interrupted()
        };
        self.continuous = true;
        let at = now();
        if monitor::observe(queue, prior, seen, at).0 == before {
            return Ok(Notice::None);
        }
        // A person may have turned monitoring off or finished the last goal during the probe.
        let lock = engine.lock()?;
        if engine.is_over() || read(home)? != before {
            return Ok(Notice::None);
        }
        let current = lock.read()?;
        current.check_usable()?;
        let (after, notice) = monitor::observe(&current, prior, seen, at);
        if before != after {
            save(engine, after)?;
        }
        Ok(notice)
    }
}

/// The decision is durable and the queue lock is gone before the notifier runs.
fn report(engine: &Engine, notice: Notice) {
    let command = |words| engine.settings.command(words);
    let (title, body) = match notice {
        Notice::None => return,
        Notice::Ended => {
            engine.log("MONITOR no unfinished goals remain");
            return;
        }
        Notice::Loss => (
            "pefleet: no queue wait",
            format!(
                "No queue wait observed for at least {} seconds. Check who owns this queue. In that session run {}, then {} and restart it after each result. To end monitoring run {}.",
                monitor::GRACE,
                command("list"),
                command("wait"),
                command("monitor off")
            ),
        ),
        Notice::Recovery => (
            "pefleet: queue wait resumed",
            format!(
                "Observed {} again. Check that the session collects its output.",
                command("wait")
            ),
        ),
    };
    let project = pefleet_kernel::text::visible(engine.settings.project_name());
    let title = format!("{title} ({project})");
    engine.log(&format!(
        "MONITOR {title}: {}",
        pefleet_kernel::text::visible(&body)
    ));
    engine.notify(&title, &body);
}
