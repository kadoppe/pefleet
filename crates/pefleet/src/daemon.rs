//! Which process is the daemon of a home: taking its place, finding it, starting and stopping it. What it does all
//! day is in [`crate::rounds`].
//!
//! `daemon.pid` has the PID of the daemon while it runs. But a daemon that was killed leaves the file behind, and
//! its number can belong to another program by then. So the daemon also holds a lock of the system on
//! `daemon.lock`, which ends with the process. Versions up to 0.6.0 know only the first file.
//!
//! `daemon.lock` is never removed. Otherwise two processes could each lock a file of that name. It has the PID of
//! the last daemon that took the lock, which tells a `daemon.pid` of its own from one of an old version.

use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{self, Child, Command, Stdio};
use std::sync::{PoisonError, RwLock, RwLockWriteGuard};
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::drivers::program::{apart, before_fork};
use crate::engine;
use crate::files::{self, lock_file, pid_file, read_pid};
use crate::settings::Given;
use crate::stop;
use crate::store::is_alive;

const PAUSE: Duration = Duration::from_millis(50);
/// How long a new daemon may take until it runs. It only reads its settings and copies files.
const START_LIMIT: Duration = Duration::from_secs(30);
/// How long one that has not made it may take to end
const GRACE: Duration = Duration::from_secs(5);
/// How many lines of a daemon that has not made it are shown
const LAST_WORDS: usize = 20;

fn own_pid() -> i32 {
    process::id().cast_signed()
}

// --- The lock ---------------------------------------------------------------------

/// Set a record lock on a whole file (`F_SETLK`), or ask who keeps us from it (`F_GETLK`). It is not `flock`,
/// because that does not say who has the lock.
fn record_lock(file: &File, operation: libc::c_int) -> io::Result<libc::flock> {
    // SAFETY: flock is a plain C structure, for which all zeros is a valid value. They stand for the whole file.
    let mut lock: libc::flock = unsafe { std::mem::zeroed() };
    lock.l_type = libc::F_WRLCK as _;
    lock.l_whence = libc::SEEK_SET as _;
    // SAFETY: the file is open, and `lock` is valid for the time of the call, which touches no other memory.
    match unsafe { libc::fcntl(file.as_raw_fd(), operation, &mut lock) } {
        -1 => Err(io::Error::last_os_error()),
        _ => Ok(lock),
    }
}

/// The homes whose daemon is this process. Such a process must not open `daemon.lock` again: a record lock is lost
/// as soon as its process closes the file, whichever way it was opened. Nor would it see its own lock.
static OURS: RwLock<Vec<PathBuf>> = RwLock::new(Vec::new());

fn ours() -> RwLockWriteGuard<'static, Vec<PathBuf>> {
    OURS.write().unwrap_or_else(PoisonError::into_inner)
}

enum Owner {
    Nobody,
    Process(i32),
    /// It has no number here, because it runs in another container.
    Elsewhere,
}

fn owner(home: &Path) -> Owner {
    // Kept until the file is closed again, so that no other thread takes the lock meanwhile and loses it by that.
    // Others can ask at the same time: a disk that does not answer for one home must not hold up the rest.
    let ours = OURS.read().unwrap_or_else(PoisonError::into_inner);
    if ours.iter().any(|ours| ours == home) {
        return Owner::Process(own_pid());
    }
    let asked = File::open(lock_file(home)).and_then(|file| record_lock(&file, libc::F_GETLK));
    match asked {
        Ok(lock) if lock.l_type == libc::F_UNLCK as libc::c_short => Owner::Nobody,
        Ok(lock) if lock.l_pid > 0 => Owner::Process(lock.l_pid),
        Ok(_) => Owner::Elsewhere,
        // There is no such file yet, or the file system has no locks.
        Err(_) => Owner::Nobody,
    }
}

/// A daemon that holds no lock: one of version 0.6.0 or older, or one on a file system without locks. There is only
/// its number to go by. `last` is the number in `daemon.lock`.
fn without_lock(home: &Path, last: Option<i32>) -> Option<i32> {
    let pid = read_pid(&pid_file(home))?;
    // One that has used the lock would still hold it.
    (last != Some(pid) && pid != own_pid() && is_alive(pid)).then_some(pid)
}

/// The PID of the daemon, if one is running
pub fn running(home: &Path) -> Option<i32> {
    match owner(home) {
        Owner::Process(pid) => Some(pid),
        Owner::Elsewhere => read_pid(&pid_file(home)),
        Owner::Nobody => without_lock(home, read_pid(&lock_file(home))),
    }
}

/// A listener can outlive several daemons. Bind a reader description to one
/// completed startup, including the snapshot in case a PID gets reused.
#[derive(PartialEq, Eq)]
pub(crate) enum Instance {
    Stopped,
    Uncertain,
    Running {
        pid: i32,
        announced: i64,
        nanos: i64,
        file: u64,
        snapshot: u64,
    },
}

pub(crate) fn instance(home: &Path) -> Instance {
    let pid = match owner(home) {
        Owner::Nobody if running(home).is_none() => return Instance::Stopped,
        Owner::Process(pid) => pid,
        _ => return Instance::Uncertain,
    };
    let path = pid_file(home);
    let (Ok(file), Ok(dir)) = (
        path.symlink_metadata(),
        files::kept(home, pid).symlink_metadata(),
    ) else {
        return Instance::Uncertain;
    };
    if !dir.is_dir() || !file.is_file() || read_pid(&path) != Some(pid) {
        return Instance::Uncertain;
    }
    Instance::Running {
        pid,
        announced: file.mtime(),
        nanos: file.mtime_nsec(),
        file: file.ino(),
        snapshot: dir.ino(),
    }
}

/// What the daemon that runs has kept for itself. `None` without a daemon, and while it starts.
pub fn kept(home: &Path) -> Option<PathBuf> {
    let kept = files::kept(home, running(home)?);
    kept.is_dir().then_some(kept)
}

const AGAIN: &str =
    "If you have just stopped it, it is still finishing something: try again a little later";

fn refusal_by_number(home: &Path, pid: i32) -> String {
    let file = pid_file(home);
    let file = file.display();
    format!("already running (PID {pid}). {AGAIN}. If that is another program, remove {file}")
}

/// Why there cannot be another daemon now
fn refusal(home: &Path) -> Option<String> {
    match owner(home) {
        Owner::Process(pid) => Some(format!("already running (PID {pid}). {AGAIN}")),
        Owner::Elsewhere => Some("already running, in another container".into()),
        Owner::Nobody => {
            without_lock(home, read_pid(&lock_file(home))).map(|pid| refusal_by_number(home, pid))
        }
    }
}

/// The place of the daemon, for the process that has it, until this is dropped
#[derive(Debug)]
pub struct Post {
    home: PathBuf,
    /// Open as long as the lock is needed
    lock: File,
}

/// Become the daemon of this home, or say why that cannot be.
pub fn take(home: &Path) -> Result<Post, String> {
    if let Some(why) = refusal(home) {
        return Err(why);
    }
    let path = lock_file(home);
    let failed = |error: io::Error| format!("cannot write {}: {error}", path.display());
    let mut options = OpenOptions::new();
    let options = options.read(true).write(true).create(true).truncate(false);
    // Closing the file would give up a lock that another thread has got meanwhile, so nobody else may be at it.
    let mut ours = ours();
    if ours.iter().any(|ours| ours == home) {
        return Err(format!("already running (PID {})", own_pid()));
    }
    let mut file = options.open(&path).map_err(failed)?;
    let locked = match record_lock(&file, libc::F_SETLK) {
        Ok(_) => true,
        Err(error) if matches!(error.raw_os_error(), Some(libc::EAGAIN | libc::EACCES)) => {
            // Somebody was faster.
            drop(ours);
            return Err(refusal(home).unwrap_or_else(|| "another daemon is starting".into()));
        }
        // The file system has no locks. Then the number in `daemon.pid` has to do.
        Err(_) => false,
    };
    // An old version may have started since the first look. This reads the file that is open: closing another one
    // would give up the lock.
    let mut last = String::new();
    file.read_to_string(&mut last).map_err(failed)?;
    if let Some(pid) = without_lock(home, last.trim().parse().ok()) {
        return Err(refusal_by_number(home, pid));
    }
    // Emptied before our number gets into the lock file. Next to another one there, what a dead daemon has left in
    // `daemon.pid` would look like an old version that runs. It is not removed, because scripts take a missing file
    // as the end of the daemon.
    let path = pid_file(home);
    fs::write(&path, "").map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    file.set_len(0).map_err(failed)?;
    file.rewind().map_err(failed)?;
    if locked {
        file.write_all(format!("{}\n", process::id()).as_bytes())
            .map_err(failed)?;
    }
    ours.push(home.into());
    Ok(Post {
        home: home.into(),
        lock: file,
    })
}

impl Post {
    /// Has somebody removed, moved or replaced the home? Then nobody finds this daemon any more, and another one could
    /// start. This does not open the file, which would cost the lock.
    pub fn is_lost(&self) -> bool {
        let id = |about: fs::Metadata| (about.dev(), about.ino());
        match (fs::metadata(lock_file(&self.home)), self.lock.metadata()) {
            (Ok(there), Ok(held)) => id(there) != id(held),
            (Err(error), _) => error.kind() == ErrorKind::NotFound,
            _ => false,
        }
    }

    /// How the file system knows the `daemon.lock` that we hold, whatever is at its path by now
    pub fn number(&self) -> Option<(u64, u64)> {
        let about = self.lock.metadata().ok()?;
        Some((about.dev(), about.ino()))
    }

    /// Let `daemon.pid` name this process. [`start`] takes that as the sign that the daemon runs, so nothing may
    /// fail after it.
    pub fn announce(&self) -> Result<(), String> {
        let path = pid_file(&self.home);
        fs::write(&path, format!("{}\n", process::id()))
            .map_err(|error| format!("cannot write {}: {error}", path.display()))
    }
}

impl Drop for Post {
    fn drop(&mut self) {
        let path = pid_file(&self.home);
        // Empty if it was never announced. If it has another number, it is not ours.
        let left = fs::read_to_string(&path).unwrap_or_default();
        if left.is_empty() || read_pid(&path) == Some(own_pid()) {
            let _ = fs::remove_file(&path);
        }
        // The file is closed right after this, and the lock ends with it.
        ours().retain(|home| *home != self.home);
    }
}

// --- Starting ---------------------------------------------------------------------

pub enum Started {
    Runs(u32),
    /// It had nothing to do, or somebody has stopped it already.
    HasEnded,
}

/// Start `pefleet run` in the background, and come back when it runs. It gets what this process was started with:
/// `pefleet.conf` would otherwise work on its own result.
pub fn start(given: &Given, home: &Path, log: &Path) -> Result<Started, String> {
    if let Some(why) = refusal(home) {
        return Err(why);
    }
    let failed = |why: String| format!("the daemon did not start: {why}");
    let cannot_write = |error| failed(format!("cannot write {}: {error}", log.display()));
    let (out, begin) = open_log(log).map_err(cannot_write)?;
    let err = out.try_clone().map_err(cannot_write)?;
    let mut command = in_background(given);
    command
        .arg("run")
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err);
    let mut child = command.spawn().map_err(|error| {
        failed(format!(
            "cannot run {}: {error}",
            given.executable.display()
        ))
    })?;

    let words = |otherwise: String| {
        let words = last_words(log, begin);
        failed(if words.is_empty() { otherwise } else { words })
    };
    let begun = Instant::now();
    while begun.elapsed() < START_LIMIT {
        let ended = child.try_wait();
        match ended.map_err(|error| failed(error.to_string()))? {
            Some(status) if status.success() => return Ok(Started::HasEnded),
            Some(status) => {
                // Of several at once, all write to the same log.
                if let Some(why) = refusal(home) {
                    return Err(why);
                }
                let log = log.display();
                return Err(words(format!("it ended with {status}. See {log}")));
            }
            // Both, because a dead daemon may have had the same number and left its file behind.
            None if [read_pid(&pid_file(home)), running(home)]
                == [Some(child.id().cast_signed()); 2] =>
            {
                return Ok(Started::Runs(child.id()));
            }
            None => sleep(PAUSE),
        }
    }
    end(&mut child);
    let limit = START_LIMIT.as_secs();
    Err(words(format!("it was not ready within {limit}s")))
}

/// This pefleet in a session of its own, so that it lives on without the terminal. It gets what `given` was started with. The
/// caller adds the command and the three standard files.
pub fn in_background(given: &Given) -> Command {
    keep_our_files();
    let mut command = Command::new(&given.executable);
    // It finds the path that lasts by the name that it was called with, as we do.
    if let Some(name) = std::env::args_os().next() {
        command.arg0(name);
    }
    command
        .env_clear()
        .envs(&given.environment)
        .current_dir(&given.dir);
    before_fork();
    apart(&mut command);
    command
}

/// The log for the output of the daemon, and where that begins. Lines without a time belong to the entry before
/// them, so this writes one for whatever the daemon says before its first own entry.
fn open_log(log: &Path) -> io::Result<(File, u64)> {
    if let Some(dir) = log.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(log)?;
    let entry = engine::entry("START a daemon in the background");
    file.write_all(format!("{entry}\n").as_bytes())?;
    let begin = file.metadata()?.len();
    Ok((file, begin))
}

/// Do not pass on the files that whoever called us has left open. The daemon would hold their pipes and locks for as
/// long as it runs. What pefleet opens itself is not passed on anyway.
fn keep_our_files() {
    let names = fs::read_dir("/dev/fd").into_iter().flatten().flatten();
    let files = names.filter_map(|entry| entry.file_name().to_str()?.parse::<libc::c_int>().ok());
    for file in files.filter(|file| *file > 2).collect::<Vec<_>>() {
        // SAFETY: fcntl touches no memory with these arguments. For a number that is not open any more, it fails.
        unsafe { libc::fcntl(file, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
}

/// The end of what the log has got since then
fn last_words(log: &Path, begin: u64) -> String {
    let mut bytes = Vec::new();
    let read = File::open(log).and_then(|mut file| {
        file.seek(SeekFrom::Start(begin))?;
        file.read_to_end(&mut bytes)
    });
    if read.is_err() {
        return String::new();
    }
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().collect();
    let last = lines[lines.len().saturating_sub(LAST_WORDS)..].join("\n");
    let last = last.trim();
    last.strip_prefix("pefleet: ").unwrap_or(last).into()
}

fn end(child: &mut Child) {
    // SAFETY: kill touches no memory. The child has not been waited for, so the number is still its own.
    unsafe { libc::kill(child.id().cast_signed(), libc::SIGTERM) };
    let asked = Instant::now();
    while asked.elapsed() < GRACE {
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        sleep(PAUSE);
    }
    let _ = child.kill();
    let _ = child.wait();
}

// --- Stopping ---------------------------------------------------------------------

pub enum Stopped {
    NoneRuns,
    Ended(i32),
    /// It did not come to its own end. A second signal does that.
    CutOff(i32),
    /// It knows, but is not done with something yet.
    StillEnding(i32),
}

/// Tell the daemon to end, and wait for that, but not longer than this.
pub fn stop(home: &Path, patience: Duration) -> Result<Stopped, String> {
    let pid = match owner(home) {
        Owner::Elsewhere => {
            return Err("the daemon runs in another container. Stop it there".into());
        }
        Owner::Process(pid) => pid,
        Owner::Nobody => match without_lock(home, read_pid(&lock_file(home))) {
            Some(pid) => pid,
            None => return Ok(Stopped::NoneRuns),
        },
    };
    if let Err(error) = stop::tell(pid) {
        // It can have ended by itself just now.
        if error.raw_os_error() != Some(libc::ESRCH) {
            return Err(format!("cannot stop the daemon (PID {pid}): {error}"));
        }
    }
    let asked = Instant::now();
    while running(home) == Some(pid) {
        if asked.elapsed() >= patience {
            return Ok(Stopped::StillEnding(pid));
        }
        sleep(PAUSE);
    }
    // It removes this file at its end.
    if read_pid(&pid_file(home)) == Some(pid) {
        return Ok(Stopped::CutOff(pid));
    }
    Ok(Stopped::Ended(pid))
}
