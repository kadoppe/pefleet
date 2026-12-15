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
    let Ok(file) = File::open(path) else {
        return false;
    };
    let is_held = || {
        let locked = flock(&file, libc::LOCK_EX | libc::LOCK_NB);
        locked.is_err_and(|error| error.kind() == ErrorKind::WouldBlock)
    };
    // Somebody else who looks has it for a moment too, and whoever is there keeps it.
    (0..3).all(|_| {
        let is_held = is_held();
        if is_held {
            thread::sleep(Duration::from_millis(10));
        }
        is_held
    })
}
