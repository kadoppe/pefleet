//! A directory for short-lived files outside of the state, which must not change or may not exist yet.

use std::fs::{self, DirBuilder};
use std::io::ErrorKind;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process;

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
            let path = std::env::temp_dir().join(name);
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
