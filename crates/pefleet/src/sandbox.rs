//! A place to try pefleet, away from the queues of the person: `PEFLEET_SANDBOX` names a directory, and everything that
//! pefleet keeps is in there. What leads out of it is refused and not changed, because nobody can tell what was meant.
//!
//! This is about what pefleet itself reads and writes. It confines no program that pefleet starts.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use crate::drivers::program::quoted;
use crate::queues;
use crate::settings::Given;

pub const NAME: &str = "PEFLEET_SANDBOX";

/// Up to which directories git looks for a repository
const CEILINGS: &str = "GIT_CEILING_DIRECTORIES";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sandbox {
    /// Absolute, as it was given. Only comparisons resolve its links.
    dir: PathBuf,
}

impl Sandbox {
    /// `None` without the variable. An empty one is refused, other than for settings: a script whose own variable is
    /// missing would reach the real queues.
    pub fn of(given: &Given) -> Result<Option<Sandbox>, String> {
        let Some(named) = given.environment.get(OsStr::new(NAME)) else {
            return Ok(None);
        };
        if named.is_empty() {
            return Err(format!(
                "{NAME} is empty. Name a directory, or unset it to use the real queues"
            ));
        }
        // This takes out each `.` too.
        let dir: PathBuf = given.logical_dir().join(named).components().collect();
        if !dir.is_dir() {
            return Err(format!(
                "{NAME}: there is no directory {}. Create it first: mkdir -p {}",
                dir.display(),
                quoted(&dir)
            ));
        }
        let sandbox = Sandbox { dir };
        let ordinary = queues::ordinary_dir(given).filter(|dir| dir.exists());
        if let Some(ordinary) = ordinary
            && (sandbox.holds(&ordinary) || is_below(&sandbox.dir, &ordinary))
        {
            return Err(format!(
                "{} cannot be a sandbox, because your real queues are noted in {}. Name another directory in {NAME}",
                sandbox.dir.display(),
                ordinary.display()
            ));
        }
        Ok(Some(sandbox))
    }

    /// Let this process and all that it starts be in the sandbox. Returns the variables that this changes.
    pub fn enter(&self, given: &mut Given) -> Vec<(OsString, OsString)> {
        let mut changes = vec![(NAME.into(), self.dir.clone().into_os_string())];
        // The sandbox can be somewhere in a repository that has nothing to do with it.
        let real = self.dir.canonicalize().ok();
        if let Some(above) = real.as_deref().and_then(Path::parent) {
            let before = given.variable(CEILINGS).cloned().unwrap_or_default();
            let is_there = std::env::split_paths(&before).any(|dir| dir == above);
            let before = Some(before).filter(|before| !before.is_empty());
            let mut all = above.as_os_str().to_owned();
            if let Some(before) = before {
                all.push(":");
                all.push(before);
            }
            if !is_there {
                changes.push((CEILINGS.into(), all));
            }
        }
        given.environment.extend(changes.iter().cloned());
        changes
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Where the queue is, unless `PEFLEET_HOME` names another place in here
    pub fn home(&self) -> PathBuf {
        self.dir.join(".pefleet")
    }

    /// In place of the directory that all queues of the person share
    pub fn state(&self) -> PathBuf {
        self.dir.join("state")
    }

    pub fn temporary(&self) -> PathBuf {
        self.dir.join("tmp")
    }

    pub fn transcripts(&self) -> PathBuf {
        self.dir.join("projects")
    }

    /// Where notifications go that would disturb the person
    pub fn notifications(&self) -> PathBuf {
        self.dir.join("notifications.log")
    }

    /// Is this absolute path in here, wherever links lead? The directory itself counts too. In doubt, it is not.
    pub fn holds(&self, path: &Path) -> bool {
        is_below(path, &self.dir)
    }

    /// The same for the path as it is written. Somebody who puts a link to a program in here wants it used.
    pub fn names(&self, path: &Path) -> bool {
        let is_plain = !path.components().any(|part| part == Component::ParentDir);
        let real = self.dir.canonicalize();
        is_plain && (path.starts_with(&self.dir) || real.is_ok_and(|real| path.starts_with(real)))
    }

    /// Fails if this path leads out of here. `what` says what it is for, such as the name of a setting.
    pub fn need(&self, what: &str, path: &Path) -> Result<(), String> {
        if self.holds(path) {
            return Ok(());
        }
        Err(format!(
            "{what} leads out of the sandbox {}: {}",
            self.dir.display(),
            path.display()
        ))
    }
}

fn is_below(path: &Path, dir: &Path) -> bool {
    let (path, dir) = (resolved(path), resolved(dir));
    path.zip(dir)
        .is_some_and(|(path, dir)| path.starts_with(dir))
}

/// The path without links, also if its end does not exist yet. `None` if nobody can tell where it leads, as with a link
/// to nothing: whoever writes there creates a file elsewhere.
fn resolved(path: &Path) -> Option<PathBuf> {
    let mut real = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                real.pop();
            }
            part => {
                real.push(part);
                match fs::symlink_metadata(&real) {
                    Ok(_) => real = real.canonicalize().ok()?,
                    Err(error) if error.kind() == ErrorKind::NotFound => {}
                    Err(_) => return None,
                }
            }
        }
    }
    Some(real)
}
