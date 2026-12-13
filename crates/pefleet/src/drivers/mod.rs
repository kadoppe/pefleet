//! Everything that touches the terminal, the records of the agent, and git.
//!
//! The drivers report facts and do what they are told. They know neither the queue nor what a goal
//! is in the middle of, and they read no environment variables: programs and settings come in as
//! values. What follows from a fact is decided elsewhere.

pub mod claude;
pub mod delivery;
pub mod git;
pub mod herdr;
mod merges;
pub mod processes;
pub mod program;
pub mod rex;
pub mod worktree;

use std::fmt;
use std::path::{Path, PathBuf};

use program::Program;

/// Where a worker is, in words that only its terminal understands. The queue stores both.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub pane: Option<String>,
    pub workspace: Option<String>,
}

impl Place {
    fn pane(&self) -> Option<&str> {
        self.pane.as_deref().filter(|pane| !pane.is_empty())
    }
}

/// Herdr finds a worker by its name, Rex by its place.
#[derive(Clone, Copy, Debug)]
pub struct Worker<'a> {
    pub name: &'a str,
    pub place: &'a Place,
}

/// How to start the agent. Herdr wants its kind, Rex runs the kind as a command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchSpec {
    pub kind: String,
    pub args: Vec<String>,
}

/// A place to open for a worker.
pub struct Opening<'a> {
    pub label: &'a str,
    pub dir: &'a Path,
    /// The worker with the place it had before, if any.
    pub old: Worker<'a>,
    pub launch: &'a LaunchSpec,
}

/// What the terminal says about the agent. It is shown to people in the terminal's own word.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Idle,
    Done,
    Working,
    Blocked,
    Other(String),
}

impl Status {
    fn from_word(word: &str) -> Self {
        match word {
            "idle" => Status::Idle,
            "done" => Status::Done,
            "working" => Status::Working,
            "blocked" => Status::Blocked,
            other => Status::Other(other.to_string()),
        }
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Status::Idle => "idle",
            Status::Done => "done",
            Status::Working => "working",
            Status::Blocked => "blocked",
            Status::Other(word) => word,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Presence {
    /// There is no worker, or the terminal did not answer.
    Gone,
    /// The marker changes whenever the status is reported again.
    Alive { status: Status, marker: String },
}

/// Why an agent did not start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartError {
    /// Worth another attempt.
    Retry(String),
    /// Do not touch it again. Another attempt could type into a dialog.
    Final(String),
}

/// What a terminal knows after it was told to type a request. Whether the request may be sent again depends on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendAnswer {
    /// The text is in the terminal. It must not be sent again.
    Typed,
    /// Nothing was typed, so another attempt is safe. Herdr and Rex also answer this when their command
    /// failed, which proves less. A terminal that can tell the difference answers `Unknown` then.
    NotTyped,
    /// The agent sits at a dialog, and the terminal has typed nothing for that reason.
    AtDialog,
    /// The text may have been typed or not. It must not be sent again.
    Unknown,
    /// The command succeeded, and the terminal says no more than that.
    Accepted,
}

impl SendAnswer {
    /// The answer of a terminal whose command only succeeds or fails. A failure counts as "not typed",
    /// although such a terminal does not promise that.
    fn from_success(succeeded: bool) -> Self {
        match succeeded {
            true => SendAnswer::Accepted,
            false => SendAnswer::NotTyped,
        }
    }
}

/// A terminal in which workers run.
pub trait Terminal: Send + Sync {
    /// Open a place without taking the focus.
    fn open(&self, opening: &Opening) -> Result<Place, String>;

    /// Show the place under its repository. Only the display depends on this.
    fn file_under(&self, _label: &str, _repo: &Path, _worktree: &Path) -> Result<(), String> {
        Ok(())
    }

    /// Start the agent in its place, and wait until it accepts input.
    fn start(&self, worker: &Worker, launch: &LaunchSpec) -> Result<(), StartError>;

    fn state(&self, worker: &Worker) -> Presence;

    /// Type a text and press Enter. None of the answers says whether the agent received it.
    fn send(&self, worker: &Worker, text: &str) -> SendAnswer;

    /// The recent output with wrapped lines joined. Empty if it cannot be read.
    fn read(&self, worker: &Worker) -> String;

    /// The process group of the agent itself.
    fn process_group(&self, worker: &Worker) -> Option<u32>;

    /// Close a place by its workspace.
    fn close(&self, workspace: &str) -> bool;

    fn notify(&self, title: &str, body: &str);

    /// Taking over an agent that somebody else has started, if the terminal can do that.
    fn handover(&self) -> Option<&dyn Handover> {
        None
    }
}

/// A target is the name or the pane of an agent.
pub trait Handover {
    fn find(&self, target: &str) -> Result<FoundAgent, String>;

    /// Without a name, take the present one away.
    fn rename(&self, target: &str, name: Option<&str>) -> Result<(), String>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundAgent {
    pub name: Option<String>,
    pub pane: Option<String>,
    pub status: Status,
    pub dir: Option<PathBuf>,
}

/// Show a notification with the user's own command, or else with the terminal of the setting, which
/// need not be the one a goal runs in. Nobody learns whether it worked.
pub fn notify(custom: Option<&Program>, terminal: &dyn Terminal, title: &str, body: &str) {
    match custom {
        Some(program) => {
            program.succeeds(&[title, body]);
        }
        None => terminal.notify(title, body),
    }
}

/// What a driver tells in the middle of its work, at the moment it becomes true. A later failure
/// does not take it back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fact {
    /// A line for the log, without the goal it is about.
    Log(Level, String),
    Place(Place),
    /// The commit a branch starts from, and what that commit is called if the branch is new.
    Base {
        commit: String,
        label: Option<String>,
    },
    /// The branch that the work is meant for. Empty if there is none.
    Target(String),
    /// Untracked files: the paths that were copied, and those that were not, with the reason.
    Copied {
        paths: Vec<String>,
        skipped: Vec<(String, String)>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
}

pub type Tell<'a> = &'a mut dyn FnMut(Fact);

/// The start of the agent's kind of a session. See [`claude::ClaudeCode`].
pub trait Harness: Send + Sync {
    /// The arguments of the setting, and after them those of the goal, so that these win.
    fn launch(&self, own_args: Option<&str>) -> LaunchSpec;

    /// The record of the session that was given the request with this token. `known` is one that was
    /// found for the same token before.
    fn session(&self, dir: &Path, token: &str, known: Option<&Path>) -> Option<PathBuf>;

    /// When something was recorded last, in seconds since 1970.
    fn last_record(&self, session: &Path) -> Option<i64>;

    /// The names of the tools that were called and have no result yet, sorted.
    fn open_calls(&self, session: &Path) -> Vec<String>;

    /// What was started in the background and has not ended.
    fn background(&self, session: &Path) -> Background;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Background {
    pub commands: std::collections::BTreeSet<String>,
    pub agents: std::collections::BTreeSet<String>,
}

/// Where the worker of a goal works.
pub trait Workspace: Send + Sync {
    fn prepare(&self, spec: &WorkspaceSpec, tell: Tell) -> Result<Prepared, String>;

    /// `None` if there is nothing to say about branches and commits.
    fn inspect(&self, dir: &Path) -> Option<Inspection>;

    /// Remove the directory, but not what is committed. Fails if something would be lost.
    fn remove(&self, repo: &Path, dir: &Path) -> Result<(), String>;

    /// Is the work of goals in the branch that it was meant for? One answer for each, in the same order, because
    /// asking for all at once is much faster. Fails if nobody can tell.
    fn landed(&self, repo: &Path, works: &[Work]) -> Result<Vec<Landed>, String>;

    /// Delete a branch whose work has landed. False if something has moved since the proof. Then, and if this fails,
    /// the branch stays. `note` is for the record of the tool.
    fn delete_branch(&self, repo: &Path, proof: &Proof, note: &str) -> Result<bool, String>;
}

/// The work of a goal, to find out what has become of it
#[derive(Clone, Debug, Default)]
pub struct Work {
    pub branch: String,
    /// The branch it is meant for
    pub target: Option<String>,
    /// What the branch was made from, as people call it. `None` if it was there before the goal
    pub base: Option<String>,
    /// The commit that the work started from
    pub started: Option<String>,
    /// Commits count as work only after this time.
    pub since: i64,
    /// The worktree, if there still is one
    pub worktree: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Landed {
    In(Proof),
    /// Not merged, or in a way that cannot be proved
    NotYet {
        into: String,
    },
    /// The branch does not exist any more.
    NoBranch,
    /// Nobody can tell, for this reason.
    Unknown(String),
}

/// What shows that the work on a branch is merged
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proof {
    pub branch: String,
    pub commit: String,
    /// The full name of a ref that contains the commit, and where that was then
    pub target: String,
    pub target_commit: String,
    /// The target as people call it: `main`, `origin/main`
    pub into: String,
    /// Does anything show that somebody has committed to the branch for this goal? That it has moved does not: it
    /// may only have caught up with the target.
    pub has_commits: bool,
    /// Why the branch cannot be deleted now, if somebody uses it
    pub in_use: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct WorkspaceSpec {
    pub id: String,
    /// The directory in which the goal was added, possibly below the top of the repository.
    pub cwd: PathBuf,
    pub branch: String,
    /// The worktree that the goal had before.
    pub recorded: Option<PathBuf>,
    /// The worktree may be on another branch by now.
    pub may_stray: bool,
    /// The branch was there before the goal, so it is never created.
    pub adopted: bool,
    pub base: Option<String>,
    /// The starting commit is settled already.
    pub base_known: bool,
    pub after: Vec<Predecessor>,
    /// The branch the work is meant for, once that is settled. Empty if there is none.
    pub target: Option<String>,
    /// Untracked files to copy, in addition to those of the setting.
    pub copy: Vec<String>,
}

/// A goal on whose result another one builds.
#[derive(Clone, Debug)]
pub struct Predecessor {
    pub branch: String,
    pub reached: Option<Reached>,
}

/// The commit at which a goal reached a step.
#[derive(Clone, Debug)]
pub struct Reached {
    pub step: String,
    pub commit: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prepared {
    /// Where the worker starts.
    pub dir: PathBuf,
    pub worktree: Option<Made>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Made {
    pub path: PathBuf,
    pub branch: String,
    /// The main checkout.
    pub repo: PathBuf,
    /// Created just now, so nothing that ran in an earlier one counts.
    pub fresh: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inspection {
    /// `None` on a detached HEAD.
    pub branch: Option<String>,
    pub uncommitted: usize,
}

/// The document of an answer in JSON that has what is wanted. `Null` if there is none. A program may
/// print others before it, such as a warning.
fn json(answer: &str, wanted: &str) -> serde_json::Value {
    serde_json::Deserializer::from_str(answer)
        .into_iter()
        .map_while(Result::ok)
        .find(|document| found(document, wanted).is_some())
        .unwrap_or_default()
}

/// A value as `jq -r` prints it.
fn raw(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// The text at a place in an answer, unless it is missing, null or false.
fn found(value: &serde_json::Value, pointer: &str) -> Option<String> {
    use serde_json::Value::{Bool, Null};
    value
        .pointer(pointer)
        .filter(|value| !matches!(value, Null | Bool(false)))
        .map(raw)
}

/// The beginning of an answer that nobody expected, short enough for a message.
fn beginning(answer: &str) -> String {
    let bytes = &answer.as_bytes()[..answer.len().min(200)];
    String::from_utf8_lossy(bytes).trim_end_matches('\n').into()
}

const AT_A_DIALOG: &str = "the agent stopped at a dialog right after it started";
