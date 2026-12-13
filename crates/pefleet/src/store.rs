//! `queue.json` on disk. Several processes share it, and some of them may be `pefleet.sh`.
//!
//! Whoever writes holds the lock: the directory `queue.json.lock`, with the PID of its owner in the file
//! `pid`. The queue is replaced with a rename, so readers need no lock.

use std::ffi::OsString;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::process;
use std::thread::sleep;
use std::time::Duration;

use pefleet_kernel::Queue;
use serde_json::Value;

pub struct Store {
    pub path: PathBuf,
}

/// The lock is held until this is dropped.
pub struct Locked<'a> {
    store: &'a Store,
    dir: PathBuf,
}

/// Is the process alive? One of another user is.
pub fn is_alive(pid: i32) -> bool {
    // SAFETY: kill touches no memory, and with 0 it sends nothing.
    let found = unsafe { libc::kill(pid, 0) } == 0;
    found || io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

/// What the owner of a lock has written. Empty if it has not come to that yet.
fn owner_of(lock: &Path) -> String {
    let owner = fs::read_to_string(lock.join("pid")).unwrap_or_default();
    owner.trim().into()
}

fn is_dead(owner: &str) -> bool {
    // 0 and negative numbers stand for groups of processes.
    let pid = owner.parse().ok().filter(|pid| *pid > 0);
    pid.is_some_and(|pid| !is_alive(pid))
}

impl Store {
    fn beside(&self, ending: &str) -> PathBuf {
        let mut path = OsString::from(&self.path);
        path.push(ending);
        path.into()
    }

    /// The queue as JSON, whatever is wrong with it
    pub fn json(&self) -> Result<Value, String> {
        let bytes =
            fs::read(&self.path).map_err(|error| format!("cannot read queue.json: {error}"))?;
        serde_json::from_slice(&bytes).map_err(|error| format!("cannot read queue.json: {error}"))
    }

    pub fn read(&self) -> Result<Queue, String> {
        Queue::from_json(self.json()?).map_err(|why| format!("cannot read queue.json: {why}"))
    }

    pub fn lock(&self) -> Result<Locked<'_>, String> {
        self.lock_within(150, Duration::from_millis(200))
    }

    /// Try again so many times, with a pause in between.
    pub fn lock_within(&self, tries: u32, pause: Duration) -> Result<Locked<'_>, String> {
        let dir = self.beside(".lock");
        let failed = |why: String| format!("cannot get the lock {} ({why})", dir.display());
        let mut tried = 0;
        loop {
            match fs::create_dir(&dir) {
                Ok(()) => match fs::write(dir.join("pid"), format!("{}\n", process::id())) {
                    Ok(()) => return Ok(Locked { store: self, dir }),
                    // Another process has moved the directory away. See `take_away`.
                    Err(error) if error.kind() == ErrorKind::NotFound => {}
                    Err(error) => {
                        let _ = fs::remove_dir_all(&dir);
                        return Err(failed(error.to_string()));
                    }
                },
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(failed(error.to_string())),
            }
            let owner = owner_of(&dir);
            if is_dead(&owner) && self.take_away(&dir, &owner) {
                continue;
            }
            tried += 1;
            if tried > tries {
                let owner = if owner.is_empty() { "unknown" } else { &owner };
                return Err(failed(format!("owner PID: {owner}")));
            }
            sleep(pause);
        }
    }

    /// Remove a lock whose owner is dead. False if that is not possible, so that it is no use to hurry.
    fn take_away(&self, lock: &Path, owner: &str) -> bool {
        let stale = self.beside(&format!(".lock.stale.{}", process::id()));
        // Left behind by a process that had our number
        let _ = fs::remove_dir_all(&stale);
        // Of several processes that notice at once, only one succeeds with the rename.
        if let Err(error) = fs::rename(lock, &stale) {
            return error.kind() == ErrorKind::NotFound;
        }
        // Or another one was faster, and this is the lock it has got since. Give it back. If a third
        // process has a lock by now, the owner finds out before it writes.
        if owner_of(&stale) == owner || fs::rename(&stale, lock).is_err() {
            let _ = fs::remove_dir_all(&stale);
        }
        true
    }
}

impl Locked<'_> {
    /// Another process may have taken the lock away. See [`Store::take_away`].
    fn is_ours(&self) -> bool {
        owner_of(&self.dir) == process::id().to_string()
    }

    pub fn read(&self) -> Result<Queue, String> {
        self.store.read()
    }

    /// Replace the queue. If that fails, it is left as it was.
    pub fn replace(&self, queue: &Queue) -> Result<(), String> {
        let failed = |why: String| format!("cannot write the queue: {why}");
        let mut text = serde_json::to_string_pretty(&queue.to_json())
            .map_err(|error| failed(error.to_string()))?;
        text.push('\n');
        let new = self.store.beside(&format!(".tmp.{}", process::id()));
        let written = fs::write(&new, text).map_err(|error| failed(error.to_string()));
        let replaced = written.and_then(|()| {
            if !self.is_ours() {
                return Err(failed("another process has taken the lock".into()));
            }
            fs::rename(&new, &self.store.path).map_err(|error| failed(error.to_string()))
        });
        if replaced.is_err() {
            let _ = fs::remove_file(&new);
        }
        replaced
    }
}

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        if self.is_ours() {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}
