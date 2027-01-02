//! What pefleet tells an extension, which is its environment. Nothing else in this crate reads that.

use std::ffi::OsString;
use std::io::{self, Read};
use std::path::PathBuf;

use crate::answer::End;

/// A setting that a person can change, with its default, which is empty if there is none
pub type Setting = (&'static str, &'static str);

/// What one extension may ask for. Its file in `extensions/` says the same to pefleet and to people.
pub struct World {
    pub needs: &'static [&'static str],
    /// What it changes outside of the goal, if it does that. pefleet asks before it runs such a one by hand.
    pub changes: Option<&'static str>,
    pub settings: &'static [Setting],
}

impl World {
    pub fn check_observation_dir(&self) -> Option<PathBuf> {
        set("PEFLEET_CHECK_OBSERVATION_DIR")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
    }

    pub fn user_home(&self) -> Option<PathBuf> {
        set("HOME").map(PathBuf::from)
    }

    pub fn user_state(&self) -> Option<PathBuf> {
        set("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    }

    /// The directory for the files of the goal. With an empty one, they would be looked up in the worktree.
    pub fn state(&self) -> Result<PathBuf, End> {
        let name = "PEFLEET_GOAL_STATE";
        Ok(set(name).ok_or_else(|| is_missing(name))?.into())
    }

    /// The ID of the goal, if pefleet has named it
    pub fn goal(&self) -> Option<OsString> {
        set("PEFLEET_GOAL_ID")
    }

    /// The status of the goal, such as `gate` or `done`, if pefleet has named it
    pub fn status(&self) -> Option<OsString> {
        set("PEFLEET_GOAL_STATUS")
    }

    /// The directory of the queue, if pefleet has named it
    pub fn home(&self) -> Option<OsString> {
        set("PEFLEET_HOME")
    }

    /// The pefleet that runs the extension, which it can ask about cards
    pub fn program(&self) -> Result<OsString, End> {
        let name = "PEFLEET_PROGRAM";
        set(name).ok_or_else(|| is_missing(name))
    }

    /// The step at which the goal is, if pefleet has named it
    pub fn step(&self) -> Option<OsString> {
        set("PEFLEET_STEP")
    }

    /// The repository of the goal, if it has one
    pub fn repo(&self) -> Option<OsString> {
        set("PEFLEET_GOAL_REPO")
    }

    /// The branch of the goal
    pub fn branch(&self) -> Result<String, End> {
        Ok(known("PEFLEET_GOAL_BRANCH")?.to_string_lossy().into())
    }

    /// The pull request that a person has named for the goal, which is then the only one that counts
    pub fn pull_request(&self) -> Option<String> {
        set("PEFLEET_GOAL_PULL_REQUEST").map(|url| url.to_string_lossy().into())
    }

    /// The branch of the goal, if it has one of its own
    pub fn own_branch(&self) -> Option<OsString> {
        set("PEFLEET_GOAL_BRANCH")
    }

    /// The worktree of the goal, if it has one
    pub fn worktree(&self) -> Option<OsString> {
        set("PEFLEET_GOAL_WORKTREE")
    }

    /// The branch that the work is meant for, if there is one
    pub fn target(&self) -> Option<OsString> {
        set("PEFLEET_GOAL_TARGET")
    }

    /// The commit at which the branch of the goal started, if it is known
    pub fn start(&self) -> Option<OsString> {
        set("PEFLEET_GOAL_BASE")
    }

    /// The commit with which the goal has reached its step, if it is known
    pub fn step_commit(&self) -> Option<OsString> {
        set("PEFLEET_STEP_COMMIT")
    }

    pub fn checking_repair(&self) -> bool {
        set("PEFLEET_STEP_REPAIR").is_some_and(|v| v == "1")
    }

    /// When the step has started, in seconds since 1970, or 0 if nobody knows
    pub fn step_started(&self) -> Result<i64, End> {
        let name = "PEFLEET_STEP_STARTED_AT";
        let Some(started) = set(name) else {
            return Ok(0);
        };
        let seconds = started.to_str().and_then(|text| text.parse().ok());
        seconds.ok_or_else(|| End::Broken(format!("{name} is no number of seconds")))
    }

    /// The commit at which the branch of the goal started. pefleet always names it, if only as nothing.
    pub fn started_at(&self) -> Result<String, End> {
        Ok(known("PEFLEET_GOAL_BASE")?.to_string_lossy().into())
    }

    /// The key of the errand because of which this check runs, or nothing at the end of a step
    pub fn errand_key(&self) -> String {
        let key = set("PEFLEET_ERRAND_KEY").unwrap_or_default();
        key.to_string_lossy().into()
    }

    /// The language that the person wants cards in, or nothing. This is a setting of pefleet, and none of an extension.
    pub fn card_language(&self) -> String {
        let language = set("PEFLEET_CARD_LANGUAGE").unwrap_or_default();
        language.to_string_lossy().into()
    }

    /// Does the worker have an errand, so that this check runs because of it, and not at the end of a step?
    pub fn is_errand(&self) -> bool {
        set("PEFLEET_ERRAND_KEY").is_some()
    }

    /// The transcript of the worker, if it has one
    pub fn transcript(&self) -> Option<PathBuf> {
        set("PEFLEET_GOAL_TRANSCRIPT").map(PathBuf::from)
    }

    /// Where goals start, if the person has chosen that. This is a setting of pefleet, and none of an extension.
    pub fn base(&self) -> Option<OsString> {
        set("PEFLEET_BASE")
    }

    /// The directory with what comes with pefleet
    pub fn shipped(&self) -> Result<PathBuf, End> {
        let name = "PEFLEET_DIR";
        Ok(set(name).ok_or_else(|| is_missing(name))?.into())
    }

    /// What a review tool shows, as `PEFLEET_SHOW_FROM`, `PEFLEET_SHOW_TO`, `PEFLEET_SHOW_FILES` or `PEFLEET_SHOW_ADDRESS`
    /// says. pefleet names all four, if only as nothing.
    pub fn show(&self, what: &str) -> Result<OsString, End> {
        known(&format!("PEFLEET_SHOW_{what}"))
    }

    /// The arguments after the name of the extension
    pub fn args(&self) -> Vec<OsString> {
        std::env::args_os().skip(2).collect()
    }

    /// All that somebody gives the extension to read
    pub fn input(&self) -> Result<Vec<u8>, End> {
        let mut input = Vec::new();
        let read = io::stdin().read_to_end(&mut input);
        read.map_err(|error| End::Broken(format!("cannot read the input: {error}")))?;
        Ok(input)
    }

    /// One of the settings of this extension. An empty one counts as not set.
    pub fn setting(&self, name: &str) -> OsString {
        let mut settings = self.settings.iter();
        let (name, default) = settings
            .find(|(known, _)| *known == name)
            .expect("an extension lists its settings in main.rs");
        set(name).unwrap_or_else(|| default.into())
    }

    /// Whoever changes something outside of the goal calls this before.
    pub fn may_change(&self) {
        let is_listed = self.changes.is_some();
        assert!(is_listed, "an extension says in main.rs what it changes");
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

impl World {
    /// A change of gh's active login must not change the actor between approval and posting.
    pub fn fixed_github_login(&self) -> bool {
        set("GH_TOKEN").is_some() || set("GITHUB_TOKEN").is_some()
    }

    pub fn sandbox(&self) -> Option<PathBuf> {
        std::env::var_os("PEFLEET_SANDBOX").map(PathBuf::from)
    }
}

impl World {
    pub fn unattended(&self) -> bool {
        set("PEFLEET_STEP_APPROVED_BY").is_some_and(|by| by == "conditions" || by == "follower")
    }

    pub fn rejected_bases(&self) -> OsString {
        set("PEFLEET_GOAL_REJECTED_BASES").unwrap_or_default()
    }
}
