//! Locks of the system on open files.

use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::thread;
use std::time::Duration;

/// Lock an open file as `flock` does, or unlock it.
pub type Flock = fn(&File, libc::c_int) -> io::Result<()>;

pub fn flock(file: &File, operation: libc::c_int) -> io::Result<()> {
    // SAFETY: flock touches no memory, and the file is open.
    match unsafe { libc::flock(file.as_raw_fd(), operation) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Say that somebody is there, for as long as the file exists that this returns. Several can do so at once. The system
/// ends it too, however the process ends.
pub fn hold(path: &Path) -> io::Result<File> {
    let mut file = OpenOptions::new();
    let file = file.create(true).append(true).mode(0o600).open(path)?;
    // Whoever looks has it for a moment only.
    flock(&file, libc::LOCK_SH)?;
    Ok(file)
}

/// Is somebody there who has called [`hold`]?
pub fn is_held(path: &Path) -> bool {
    probe(path).unwrap_or(false)
}

/// Distinguish an unreadable lock from a listener that is gone.
pub fn probe(path: &Path) -> io::Result<bool> {
    held(path, libc::LOCK_EX, true)
}

/// Only an exclusive subscriber excludes a shared reader.
pub fn exclusive(path: &Path) -> io::Result<bool> {
    held(path, libc::LOCK_SH, true)
}

/// Ordinary readers can overlap. A subscription needs the cursor to itself.
pub fn reader(path: &Path, follow: bool) -> io::Result<File> {
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("expected a regular lock file"));
    }
    let mode = if follow { libc::LOCK_EX } else { libc::LOCK_SH };
    if busy(&file, mode, true)? {
        return Err(io::Error::other("another queue listener is active"));
    }
    Ok(file)
}

/// Revalidate a sample under the queue lock without sleeping.
pub fn same_reader(path: &Path, present: bool, follow: bool) -> io::Result<bool> {
    Ok(held(path, libc::LOCK_EX, false)? == present
        && (!present || held(path, libc::LOCK_SH, false)? == follow))
}

fn held(path: &Path, mode: libc::c_int, retry: bool) -> io::Result<bool> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
    {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
        file => file?,
    };
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("expected a regular lock file"));
    }
    busy(&file, mode, retry)
}

fn busy(file: &File, mode: libc::c_int, retry: bool) -> io::Result<bool> {
    // Somebody else who looks has it for a moment too, and whoever is there keeps it.
    for _ in 0..3 {
        match flock(file, mode | libc::LOCK_NB) {
            Ok(()) => return Ok(false),
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                if !retry {
                    return Ok(true);
                }
                thread::sleep(Duration::from_millis(10))
            }
            Err(error) => return Err(error),
        }
    }
    Ok(true)
}
