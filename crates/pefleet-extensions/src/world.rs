//! What pefleet tells an extension, which is its environment. Nothing else in this crate reads that.

use std::ffi::OsString;
use std::path::PathBuf;

use crate::answer::End;

/// A setting that a person can change, with its default
pub type Setting = (&'static str, &'static str);

/// What one extension may ask for. Its file in `extensions/` says the same to pefleet and to people.
pub struct World {
    pub needs: &'static [&'static str],
    pub settings: &'static [Setting],
}

impl World {
    /// The directory for the files of the goal. With an empty one, they would be looked up in the worktree.
    pub fn state(&self) -> Result<PathBuf, End> {
        let name = "PEFLEET_GOAL_STATE";
        Ok(set(name).ok_or_else(|| is_missing(name))?.into())
    }

    /// The branch of the goal
    pub fn branch(&self) -> Result<String, End> {
        Ok(known("PEFLEET_GOAL_BRANCH")?.to_string_lossy().into())
    }

    /// One of the settings of this extension. An empty one counts as not set.
    pub fn setting(&self, name: &str) -> OsString {
        let mut settings = self.settings.iter();
        let (name, default) = settings
            .find(|(known, _)| *known == name)
            .expect("an extension lists its settings in main.rs");
        set(name).unwrap_or_else(|| default.into())
    }

    /// The GitHub CLI
    pub fn gh(&self) -> OsString {
        let is_listed = self.needs.contains(&"gh");
        assert!(is_listed, "an extension lists in main.rs what it needs");
        set("PEFLEET_GH").unwrap_or_else(|| "gh".into())
    }
}

fn set(name: &str) -> Option<OsString> {
    std::env::var_os(name).filter(|value| !value.is_empty())
}

fn known(name: &str) -> Result<OsString, End> {
    std::env::var_os(name).ok_or_else(|| is_missing(name))
}

fn is_missing(name: &str) -> End {
    End::Broken(format!("{name} is not set"))
}
