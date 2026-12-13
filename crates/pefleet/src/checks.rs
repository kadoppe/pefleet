//! The lock file of a check. It tells everybody whether the check still runs, also when the pefleet that started
//! it is gone: `check-runs/<run>.lock`, with a lock of the system on it.
//!
//! [`crate::conditions`] uses such a file too, but its programs do not inherit it.
//!
//! The check inherits the open file, and with it the lock. So the lock is held as long as pefleet or the check
//! lives. A PID alone could not tell that, because it can belong to another program by then.

use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::Arc;

use crate::store::is_alive;

/// Lock an open file as `flock` does, or unlock it.
pub type Flock = fn(&File, libc::c_int) -> io::Result<()>;

/// The lock files of all checks, and of those who ask conditions
pub struct Locks {
    pub dir: PathBuf,
    /// Only tests want another one.
    pub flock: Flock,
}

impl Locks {
    pub fn new(home: &Path) -> Self {
        Locks {
            dir: home.join("check-runs"),
            flock,
        }
    }

    fn path(&self, run: &str) -> PathBuf {
        self.dir.join(format!("{run}.lock"))
    }

    /// Create the lock file of a run and lock it. Do this before anybody can learn about the run: whoever asks
    /// between the two would take the check for one that has lost its pefleet.
    pub fn hold(&self, run: &str) -> io::Result<Held> {
        fs::create_dir_all(&self.dir)?;
        let path = self.path(run);
        let mut options = OpenOptions::new();
        let file = options
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)?;
        // From here on, the file goes away again if something fails.
        let held = Held {
            file: Arc::new(file),
            path,
            flock: self.flock,
        };
        let locked = (self.flock)(&held.file, libc::LOCK_EX | libc::LOCK_NB);
        let written = (&*held.file).write_all(format!("{}\n", process::id()).as_bytes());
        match locked {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::WouldBlock => return Err(error),
            // The file system may have no such locks. Then the numbers in the file have to do.
            Err(_) => written?,
        }
        Ok(held)
    }

    /// Does somebody still hold the lock of this run? That can be this process too. An error means that nobody
    /// can tell, so do not take it for a no.
    ///
    /// If the file system has no such locks, the owner and the process group of the check are looked up by their
    /// numbers. Then a file that a dead process with our own number has left behind looks held.
    pub fn is_held(&self, run: &str) -> io::Result<bool> {
        let path = self.path(run);
        // A new open file. The lock belongs to the one that the owner and the check share.
        let file = match File::open(&path) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
            file => file?,
        };
        // A shared one, so that two who ask do not take each other for the owner. It ends with `file`.
        match (self.flock)(&file, libc::LOCK_SH | libc::LOCK_NB) {
            Ok(()) => Ok(false),
            Err(error) if error.kind() == ErrorKind::WouldBlock => Ok(true),
            Err(_) => match fs::read_to_string(&path) {
                Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
                numbers => Ok(somebody_lives(&numbers?)),
            },
        }
    }

    /// The process group of a run, if the pefleet that started it is gone. Ask only about a run that is held and
    /// that this process has not started.
    pub fn abandoned(&self, run: &str) -> Option<Option<i32>> {
        let numbers = fs::read_to_string(self.path(run)).ok()?;
        let (owner, group) = owner_and_group(&numbers);
        let alive = |pid: i32| pid.unsigned_abs() != process::id() && is_alive(pid);
        (!owner.is_some_and(alive)).then_some(group)
    }

    /// Remove the file of a run that is over, and whose owner could not do it.
    pub fn forget(&self, run: &str) {
        let _ = fs::remove_file(self.path(run));
    }
}

/// The PID of the owner and the process group of the check. They are the two lines of a lock file. The second one
/// is missing until the check has started.
fn owner_and_group(numbers: &str) -> (Option<i32>, Option<i32>) {
    let mut numbers = numbers.lines().map(|line| line.parse::<i32>().ok());
    // 0, 1 and negative numbers have a meaning of their own for `kill`.
    let mut next = || numbers.next().flatten().filter(|number| *number > 1);
    (next(), next())
}

fn somebody_lives(numbers: &str) -> bool {
    let (owner, group) = owner_and_group(numbers);
    owner.is_some_and(is_alive) || group.is_some_and(|group| is_alive(-group))
}

fn flock(file: &File, operation: libc::c_int) -> io::Result<()> {
    // SAFETY: flock touches no memory, and the file is open.
    match unsafe { libc::flock(file.as_raw_fd(), operation) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// The lock of a run, for its owner. When this is dropped, the lock is free and the file is gone.
pub struct Held {
    file: Arc<File>,
    path: PathBuf,
    flock: Flock,
}

impl Held {
    /// What the check needs of it
    pub fn share(&self) -> Share {
        Share(self.file.clone())
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        // Closing the file would not be enough: the check may have left a server behind that has inherited it.
        let _ = (self.flock)(&self.file, libc::LOCK_UN);
        let _ = fs::remove_file(&self.path);
    }
}

/// The open lock file, to pass on to the check
pub struct Share(Arc<File>);

impl Share {
    pub fn fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }

    /// Write down the process group of the check, as the second line. Only a file system without locks needs it
    /// to tell whether the check runs, so the check goes on if this fails.
    pub fn note_group(&self, group: u32) {
        let _ = (&*self.0).write_all(format!("{group}\n").as_bytes());
    }
}
