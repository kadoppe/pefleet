//! A directory for short-lived files outside of the state, which must not change or may not exist yet.

use std::fs::{self, DirBuilder};
use std::io::ErrorKind;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::OnceLock;

static OWN: OnceLock<PathBuf> = OnceLock::new();

/// From now on, this process keeps its short-lived files in this directory. It is for the whole process, like the current
/// directory, because not everybody who needs such a file knows the settings.
pub fn use_dir(dir: PathBuf) {
    let _ = OWN.set(dir);
}

/// Where short-lived files go: as the system says, unless [`use_dir`] has named another place
pub fn temp_dir() -> PathBuf {
    let Some(dir) = OWN.get() else {
        return std::env::temp_dir();
    };
    // If this fails, so does whatever needs the directory, and says why. The sandbox itself is not created anew, because
    // somebody may have deleted it under a daemon.
    let _ = DirBuilder::new().mode(0o700).create(dir);
    dir.clone()
}

/// It goes away with this, unless somebody keeps it.
pub struct Scratch {
    path: PathBuf,
    kept: bool,
}

impl Scratch {
    /// `ending` says in its name what it is for.
    pub fn new(ending: &str) -> Result<Scratch, String> {
        let failed = |path: &Path, error| Err(format!("cannot create {}: {error}", path.display()));
        for n in 0.. {
            let name = format!("pefleet.{}.{n}.{ending}", process::id());
            let path = temp_dir().join(name);
            match DirBuilder::new().mode(0o700).create(&path) {
                // Programs that run elsewhere get this path.
                Ok(()) => match path.canonicalize() {
                    Ok(path) => return Ok(Scratch { path, kept: false }),
                    Err(error) => return failed(&path, error),
                },
                // Another process with the same number has left it behind.
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return failed(&path, error),
            }
        }
        unreachable!("the numbers do not end")
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Leave the directory there for a person.
    pub fn keep(mut self) {
        self.kept = true;
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if !self.kept {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}
