//! The file systems, as the system counts them.

use std::collections::BTreeSet;
use std::ffi::CString;
use std::fs;
use std::io::ErrorKind;
use std::mem::zeroed;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError, mpsc};
use std::thread;
use std::time::Duration;

use super::{Disk, Space};

/// The system answers at once, except for a disk behind a network that is gone. A round must not wait for that.
const LIMIT: Duration = Duration::from_secs(2);

/// Paths about which there was no answer in time. Nobody asks about one again before the answer comes.
static UNANSWERED: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

#[derive(Debug)]
pub struct FileSystems;

impl Disk for FileSystems {
    fn space(&self, path: &Path) -> Option<Space> {
        within(LIMIT, path, look)
    }
}

fn within(limit: Duration, path: &Path, look: fn(&Path) -> Option<Space>) -> Option<Space> {
    let unanswered = || UNANSWERED.lock().unwrap_or_else(PoisonError::into_inner);
    if unanswered().contains(path) {
        return None;
    }
    let (tell, answer) = mpsc::channel();
    let asked = path.to_path_buf();
    let ask = move || {
        // Nobody listens any more after the limit.
        let _ = tell.send(look(&asked));
        unanswered().remove(&asked);
    };
    thread::Builder::new().spawn(ask).ok()?;
    if let Ok(space) = answer.recv_timeout(limit) {
        return space;
    }
    // The thread answers before it waits for the lock. So if there is no answer now, it will remove the path.
    let mut unanswered = unanswered();
    answer.try_recv().unwrap_or_else(|_| {
        unanswered.insert(path.into());
        None
    })
}

fn look(path: &Path) -> Option<Space> {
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
    #[allow(clippy::unnecessary_cast, reason = "the types depend on the system")]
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn a_disk_that_does_not_answer_holds_up_nobody() {
        fn slow(_: &Path) -> Option<Space> {
            thread::sleep(Duration::from_secs(1));
            look(Path::new("/"))
        }
        let path = Path::new("/a/disk/that/does/not/answer");
        let start = Instant::now();
        assert_eq!(within(Duration::from_millis(10), path, slow), None);
        // Not even asked again
        assert_eq!(within(LIMIT, path, slow), None);
        assert!(start.elapsed() < Duration::from_secs(1));
        // Until the answer has come
        while within(LIMIT, path, look).is_none() {
            assert!(start.elapsed() < Duration::from_secs(30));
            thread::sleep(Duration::from_millis(20));
        }
    }
}
