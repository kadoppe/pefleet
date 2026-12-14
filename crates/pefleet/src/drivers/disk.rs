//! The file systems, as the system counts them.

use std::ffi::CString;
use std::fs;
use std::io::ErrorKind;
use std::mem::zeroed;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use super::{Disk, Space};

#[derive(Debug)]
pub struct FileSystems;

impl Disk for FileSystems {
    fn space(&self, path: &Path) -> Option<Space> {
        for place in path.ancestors() {
            match fs::metadata(place) {
                Ok(about) => {
                    return Some(Space {
                        disk: about.dev(),
                        free: free(place)?,
                    });
                }
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(_) => return None,
            }
        }
        None
    }
}

/// How many bytes a user can still write who is not root
fn free(path: &Path) -> Option<u64> {
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    // Apple's `statvfs` counts the blocks in 32 bits, which is too few for a large disk.
    #[cfg(target_vendor = "apple")]
    let (blocks, size, all) = {
        // SAFETY: statfs is a plain C structure, for which all zeros is a valid value.
        let mut about: libc::statfs = unsafe { zeroed() };
        // SAFETY: `path` ends with a zero, and both pointers are valid for the time of the call.
        if unsafe { libc::statfs(path.as_ptr(), &mut about) } != 0 {
            return None;
        }
        (about.f_bavail, u64::from(about.f_bsize), about.f_blocks)
    };
    #[cfg(not(target_vendor = "apple"))]
    #[allow(clippy::unnecessary_cast)] // The types depend on the system.
    let (blocks, size, all) = {
        // SAFETY: statvfs is a plain C structure, for which all zeros is a valid value.
        let mut about: libc::statvfs = unsafe { zeroed() };
        // SAFETY: `path` ends with a zero, and both pointers are valid for the time of the call.
        if unsafe { libc::statvfs(path.as_ptr(), &mut about) } != 0 {
            return None;
        }
        (
            about.f_bavail as u64,
            about.f_frsize as u64,
            about.f_blocks as u64,
        )
    };
    // Some file systems that are no disk say that they have no blocks at all.
    (all > 0).then(|| blocks.saturating_mul(size))
}
