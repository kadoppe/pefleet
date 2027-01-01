//! Only the named files below the configured roots. Keep directory handles through lookup.
use std::collections::BTreeSet;
use std::ffi::{CStr, CString};
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use crate::files;

const FLAGS: i32 = libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC;

fn child(parent: &File, name: &str, flags: i32) -> io::Result<File> {
    if name.is_empty() || name.contains('/') || matches!(name, "." | "..") {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let name = CString::new(name)?;
    // SAFETY: The handle and C string live through openat. No creation flag needs a mode.
    let fd = unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), FLAGS | flags) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: openat gave us sole ownership of this descriptor.
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn directory(root: &Path, kind: &str) -> io::Result<File> {
    let root = OpenOptions::new()
        .read(true)
        .custom_flags(FLAGS | libc::O_DIRECTORY)
        .open(root)?;
    child(&root, kind, libc::O_DIRECTORY)
}

pub(super) fn has_rules(root: &Path) -> io::Result<bool> {
    match directory(root, "rules") {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

pub(super) fn open(root: &Path, kind: &str, name: &str) -> io::Result<Option<File>> {
    let read = directory(root, kind).and_then(|dir| child(&dir, name, 0));
    match read {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Ok(file) if file.metadata()?.is_file() => Ok(Some(file)),
        Ok(_) => Err(io::ErrorKind::InvalidInput.into()),
        Err(e) => Err(e),
    }
}

pub(super) fn text(file: File) -> io::Result<String> {
    // Do not chase a writer appending to a file. Reject a short read too.
    let bytes = file.metadata()?.len();
    let mut text = String::new();
    file.take(bytes).read_to_string(&mut text)?;
    if text.len() as u64 != bytes {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(text)
}

pub(super) fn pipelines(root: &Path, names: &mut BTreeSet<String>) -> io::Result<()> {
    let dir = match directory(root, "pipelines") {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        other => other?,
    };
    let fd = dir.into_raw_fd();
    // SAFETY: Transfer the open directory to the stream on success only.
    let stream = unsafe { libc::fdopendir(fd) };
    if stream.is_null() {
        let error = io::Error::last_os_error();
        // SAFETY: fdopendir failed, so the descriptor still belongs to us.
        drop(unsafe { File::from_raw_fd(fd) });
        return Err(error);
    }
    let mut result = Ok(());
    loop {
        // SAFETY: On the supported systems errno is writable thread-local storage.
        #[cfg(target_os = "macos")]
        unsafe {
            *libc::__error() = 0;
        }
        #[cfg(target_os = "linux")]
        // SAFETY: Clear this thread's errno to distinguish end-of-stream from failure.
        unsafe {
            *libc::__errno_location() = 0;
        }
        // SAFETY: This thread alone uses the stream, until closed below.
        let entry = unsafe { libc::readdir(stream) };
        if entry.is_null() {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(0) {
                result = Err(error);
            }
            break;
        }
        // SAFETY: d_name is terminated and valid until the next read of this stream.
        let file = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
        if let Ok(file) = file.to_str()
            && let Some(name) = file.strip_suffix(".json")
            && files::is_pipeline_name(name)
        {
            names.insert(name.into());
        }
    }
    // SAFETY: The stream is still open and is not used again.
    unsafe { libc::closedir(stream) };
    result
}
