//! A place to try pefleet, away from the queues of the person: `PEFLEET_SANDBOX` names a directory, and everything that
//! pefleet keeps is in there. What leads out of it is refused and not changed, because nobody can tell what was meant.
//!
//! This is about what pefleet itself reads and writes. It confines no program that pefleet starts.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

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
        // Nothing else asks about these. Somebody may have put links there.
        for path in [
            sandbox.state(),
            sandbox.temporary(),
            sandbox.notifications(),
        ] {
            sandbox.need("a file of pefleet", &path)?;
        }
        Ok(Some(sandbox))
    }

    /// Let this process and all that it starts be in the sandbox. Returns the variable for that.
    pub fn enter(&self, given: &mut Given) -> (&'static str, &Path) {
        given.environment.insert(NAME.into(), self.dir().into());
        (NAME, &self.dir)
    }

    /// What git gets, so that it finds no repository around the sandbox, which has nothing to do with it. Only git gets
    /// this: a terminal could pass it on to places that are none of the sandbox.
    pub fn for_git(&self, before: Option<&OsStr>) -> (OsString, OsString) {
        let mut all = OsString::new();
        if let Ok(real) = self.dir.canonicalize()
            && let Some(above) = real.parent()
        {
            all.push(above);
        }
        if let Some(before) = before.filter(|before| !before.is_empty()) {
            all.push(":");
            all.push(before);
        }
        (CEILINGS.into(), all)
    }

    /// `init` leaves this file in the home of a queue that belongs to a sandbox.
    pub fn mark(home: &Path) -> PathBuf {
        home.join(".sandbox")
    }

    /// Fails if this queue was not made in a sandbox. Somebody can name the directory of a real one by mistake.
    pub fn need_own_queue(home: &Path, queue: &Path) -> Result<(), String> {
        if fs::symlink_metadata(queue).is_err() || Self::mark(home).exists() {
            return Ok(());
        }
        Err(format!(
            "the queue {} was not created in a sandbox, so it may be a real one, or a copy with goals that others work on. Name another directory in {NAME}, and create a queue there: pefleet init",
            queue.display()
        ))
    }

    /// Fails if a goal in this queue is elsewhere: cleaning up after it would delete a worktree and a branch there.
    /// Relative paths start at `cwd`.
    pub fn need_goals(&self, queue: &Value, cwd: &Path) -> Result<(), String> {
        for goal in queue["goals"].as_array().into_iter().flatten() {
            for key in ["cwd", "worktree", "workdir"] {
                if let Some(dir) = goal[key].as_str().filter(|dir| !dir.is_empty()) {
                    let id = goal["id"].as_str().unwrap_or("?");
                    self.need(&format!("{id}: {key}"), &cwd.join(dir))?;
                }
            }
        }
        Ok(())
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
