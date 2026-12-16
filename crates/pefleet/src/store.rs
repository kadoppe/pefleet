//! `queue.json` on disk. Several processes share it, and some of them may be `pefleet.sh`: the bash script that
//! pefleet was up to v0.3.0, which somebody may still have.
//!
//! Whoever writes holds the lock: the directory `queue.json.lock`, with the PID of its owner in the file
//! `pid`. The queue is replaced with a rename, so readers need no lock.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::sleep;
use std::time::Duration;

use pefleet_kernel::Queue;
use serde_json::Value;

pub struct Store {
    pub path: PathBuf,
    /// Why nobody may use such a queue, if the settings know a reason. Whatever is read goes through this.
    pub refuses: Option<Refuses>,
}

pub type Refuses = Box<dyn Fn(&Value) -> Result<(), String> + Send + Sync>;

/// The lock is held until this is dropped.
pub struct Locked<'a> {
    store: &'a Store,
    dir: PathBuf,
    /// Its number in the file system. A copy of the directory has our PID too, but another number.
    number: Option<u64>,
}

/// Locks of this process that it could not give back, such as on a full disk: the directory, and its number in the
/// file system. Nobody else may take them away, because their owner lives or was never written.
static LEFT: Mutex<Vec<(PathBuf, u64)>> = Mutex::new(Vec::new());

fn left() -> MutexGuard<'static, Vec<(PathBuf, u64)>> {
    LEFT.lock().unwrap_or_else(PoisonError::into_inner)
}

fn number(dir: &Path) -> Option<u64> {
    fs::metadata(dir).map(|about| about.ino()).ok()
}

/// Give back a lock of our own. The rename comes first, so that the lock never loses its owner without being free: if
/// this process ends before it could give it back, another one finds a dead owner.
fn give_back(dir: &Path) -> io::Result<()> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    let mut old = OsString::from(dir);
    old.push(format!(".old.{}.{n}", process::id()));
    // Left behind by a process that had our number
    let _ = fs::remove_dir_all(&old);
    if let Err(error) = fs::rename(dir, &old) {
        left().extend(number(dir).map(|number| (dir.to_path_buf(), number)));
        return Err(error);
    }
    let _ = fs::remove_dir_all(&old);
    Ok(())
}

/// Try again with a lock that could not be given back.
fn give_back_left(dir: &Path) -> io::Result<()> {
    let then = {
        let mut left = left();
        let place = left.iter().position(|(left, _)| left == dir);
        place.map(|place| left.remove(place).1)
    };
    let Some(then) = then else {
        return Ok(());
    };
    // A person may have removed it, and another process may have one there now, even with the same number.
    let owner = owner_of(dir);
    let is_ours = owner.is_empty() || owner == process::id().to_string();
    match is_ours && number(dir) == Some(then) {
        true => give_back(dir),
        false => Ok(()),
    }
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

/// Some editors begin a file with a byte order mark, which says nothing about the content.
pub fn without_mark(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)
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
        let queue = serde_json::from_slice(without_mark(&bytes))
            .map_err(|error| format!("cannot read queue.json: {error}"))?;
        if let Some(refuses) = &self.refuses {
            refuses(&queue).map_err(|why| format!("cannot use queue.json: {why}"))?;
        }
        Ok(queue)
    }

    pub fn read(&self) -> Result<Queue, String> {
        Queue::from_json(self.json()?).map_err(|why| format!("cannot read queue.json: {why}"))
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "the same lock with the usual patience"
    )]
    pub fn lock(&self) -> Result<Locked<'_>, String> {
        self.lock_within(150, Duration::from_millis(200))
    }

    /// Try again so many times, with a pause in between.
    pub fn lock_within(&self, tries: u32, pause: Duration) -> Result<Locked<'_>, String> {
        let dir = self.beside(".lock");
        let failed = |why: String| format!("cannot get the lock {} ({why})", dir.display());
        let mut tried = 0;
        loop {
            give_back_left(&dir).map_err(|error| failed(error.to_string()))?;
            match fs::create_dir(&dir) {
                Ok(()) => match fs::write(dir.join("pid"), format!("{}\n", process::id())) {
                    Ok(()) => {
                        let number = number(&dir);
                        return Ok(Locked {
                            store: self,
                            dir,
                            number,
                        });
                    }
                    // pefleet.sh has taken the directory away. See `take_away`.
                    Err(error) if error.kind() == ErrorKind::NotFound => {}
                    Err(error) => {
                        let _ = give_back(&dir);
                        return Err(failed(error.to_string()));
                    }
                },
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(failed(error.to_string())),
            }
            let owner = owner_of(&dir);
            if is_dead(&owner) && self.take_away(&dir) {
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

    /// Remove a lock whose owner is dead. False if that has to wait.
    ///
    /// Between a look at the owner and the removal, another process could do the same and get a lock of its
    /// own, which would then be removed. So of the processes that use this code, only one at a time gets here.
    /// `pefleet.sh` does not know about that. It can still lose a lock that it got in this very moment, as it
    /// can among its own kind. Putting such a lock back would be worse: its owner may be done by then, and
    /// nobody would remove it.
    fn take_away(&self, lock: &Path) -> bool {
        let Some(_turn) = self.turn() else {
            return false;
        };
        if !is_dead(&owner_of(lock)) {
            return true;
        }
        let stale = self.beside(&format!(".lock.stale.{}", process::id()));
        // Left behind by a process that had our number
        let _ = fs::remove_dir_all(&stale);
        // pefleet.sh removes locks too, and only one succeeds with the rename.
        match fs::rename(lock, &stale) {
            Ok(()) => {
                let _ = fs::remove_dir_all(&stale);
                true
            }
            Err(error) => error.kind() == ErrorKind::NotFound,
        }
    }

    /// The right to remove a stale lock, until this is dropped. It is a lock of the system on the directory of
    /// the queue, so it leaves no file and ends with the process. `None` if another process has it.
    fn turn(&self) -> Option<File> {
        let dir = self.path.parent().filter(|dir| *dir != Path::new(""));
        let dir = File::open(dir.unwrap_or(Path::new("."))).ok()?;
        // SAFETY: flock touches no memory, and the file is open.
        let failed = unsafe { libc::flock(dir.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0;
        // Some file systems have no such locks. Then two processes can get here at once, as `pefleet.sh` can.
        let busy = failed && io::Error::last_os_error().kind() == ErrorKind::WouldBlock;
        (!busy).then_some(dir)
    }
}

impl Locked<'_> {
    /// `pefleet.sh` may have taken the lock away, see [`Store::take_away`], or somebody has put another directory in
    /// place of the one with the queue.
    fn is_ours(&self) -> bool {
        owner_of(&self.dir) == process::id().to_string() && number(&self.dir) == self.number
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
            let _ = give_back(&self.dir);
        }
    }
}
