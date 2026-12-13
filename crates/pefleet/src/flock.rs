//! Locks of the system on open files.

use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;

/// Lock an open file as `flock` does, or unlock it.
pub type Flock = fn(&File, libc::c_int) -> io::Result<()>;

pub fn flock(file: &File, operation: libc::c_int) -> io::Result<()> {
    // SAFETY: flock touches no memory, and the file is open.
    match unsafe { libc::flock(file.as_raw_fd(), operation) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}
