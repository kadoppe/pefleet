//! Everything that touches the terminal, the records of the agent, and git.
//!
//! The drivers report facts and do what they are told. They know neither the queue nor what a goal
//! is in the middle of, and they read no environment variables: programs and settings come in as
//! values, for a terminal through [`terminals::Needs`]. What follows from a fact is decided elsewhere.

pub mod claude;
pub mod codex;
pub mod delivery;
pub mod desktop;
pub mod disk;
mod exchange;
pub mod git;
pub mod github;
pub mod herdr;
pub mod include;
pub mod leftovers;
mod merges;
pub mod orca;
pub(crate) mod pehq;
pub(crate) use exchange::{
    Answer as ExternalAnswer, Card as Submission, Event as AnswerEvent, id as exchange_id,
};
pub(crate) enum Registration {
    Stored(String),
    Returned(String),
}
pub(crate) trait CardExchange {
    fn facts(&self) -> Result<Vec<u8>, String>;
    fn append(&self, event: serde_json::Value) -> Result<(), String>;
    fn register(&self, alias: &str, card: &Submission) -> Result<Registration, String>;
    fn subscribe(
        &self,
        alias: &str,
        after: Option<&str>,
    ) -> Result<(Vec<AnswerEvent>, String), String>;
}
pub mod processes;
pub mod program;
mod records;
pub mod reports;
pub mod rex;
pub mod terminals;
pub mod tmux;
pub mod unknown;
pub mod worktree;

use std::collections::BTreeMap;
use std::fmt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use leftovers::Marks;
use program::{End, Program};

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

    fn workspace(&self) -> Option<&str> {
        let workspace = self.workspace.as_deref();
        workspace.filter(|workspace| !workspace.is_empty())
    }
}

/// Herdr finds a worker by its name, Rex by its place, and tmux and Orca by both.
#[derive(Clone, Copy, Debug)]
pub struct Worker<'a> {
    pub name: &'a str,
    pub place: &'a Place,
}

/// How to start the agent. Herdr wants its kind, the others run the kind as a command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchSpec {
    pub kind: String,
    /// Without `settings`
    pub args: Vec<String>,
    /// What the agent gets with `--settings`, a JSON object. It takes this option only once, so a terminal that has
    /// settings of its own for the agent puts these into them. `None` if there must be none.
    pub settings: Option<serde_json::Value>,
    /// Can the agent report its state to pefleet itself, with hooks and a list of its sessions? Terminals that do not
    /// know the state of an agent need that. Only Claude Code can.
    pub reports: bool,
}

impl LaunchSpec {
    /// All arguments, for a terminal that has no settings of its own for the agent
    pub fn all_args(&self) -> Vec<String> {
        let settings = self.settings.iter();
        let settings = settings.map(|settings| format!("--settings={settings}"));
        self.args.iter().cloned().chain(settings).collect()
    }
}

/// What a worker may do without asking a person, on top of what that person allows
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Permit {
    /// Run a command that begins like this
    Command(String),
    /// Read and write this one file. The path is absolute.
    File(PathBuf),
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
    /// There is no worker, and the terminal says so.
    Gone,
    /// The terminal did not say whether there is one. Whoever takes that for [`Presence::Gone`] can start a second
    /// agent in the same worktree.
    NoAnswer,
    /// The marker changes whenever the status is reported again.
    Alive { status: Status, marker: String },
}

/// Why an agent did not start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartError {
    /// Worth another attempt at once.
    Retry(String),
    /// Do not touch it again. Another attempt could type into a dialog.
    Final(String),
    /// The agent has ended, or could not even be called. Only its program tells whether that may pass, see
    /// [`Harness::is_in_flux`].
    Ended {
        why: String,
        /// Worth another attempt at once, like [`StartError::Retry`]?
        at_once: bool,
    },
    /// A time limit is over, or something did not answer, which may pass.
    Passing {
        why: String,
        /// Can the agent be there all the same, or still be coming?
        may_run: bool,
    },
}

impl StartError {
    pub fn why(self) -> String {
        match self {
            StartError::Retry(why)
            | StartError::Final(why)
            | StartError::Ended { why, .. }
            | StartError::Passing { why, .. } => why,
        }
    }

    pub fn may_run(&self) -> bool {
        matches!(self, StartError::Passing { may_run: true, .. })
    }

    /// Is nothing of the agent left in its place, so that nobody needs the place for it? After a dialog, the agent may
    /// still be there, and after a time limit it may still be coming.
    pub fn left_nothing(&self) -> bool {
        matches!(self, StartError::Retry(_) | StartError::Ended { .. })
    }
}

/// Most of what keeps a place from being opened does not pass by itself.
impl From<String> for StartError {
    fn from(why: String) -> Self {
        StartError::Final(why)
    }
}

/// The file of a program, to notice that another one has taken its place
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Build {
    /// With links resolved
    path: PathBuf,
    /// The device, the number and the size of the file, and when it was changed, in seconds and nanoseconds
    file: (u64, u64, u64, i64, i64),
}

impl Build {
    /// `None` if there is no such program.
    fn of(program: &Program) -> Option<Self> {
        let path = program.find()?.canonicalize().ok()?;
        let about = path.metadata().ok()?;
        let changed = (about.mtime(), about.mtime_nsec());
        let file = (about.dev(), about.ino(), about.size(), changed.0, changed.1);
        Some(Build { path, file })
    }
}

/// What a driver may use to ask its tool something without leaving a trace.
#[derive(Clone, Copy)]
pub struct Probe<'a> {
    /// A directory for short-lived files. It exists, and whoever made it removes it.
    pub scratch: &'a Path,
    /// For each call, so that a program that hangs cannot hold up everything.
    pub limit: Duration,
    /// Set when pefleet is told to end, to end the call as well. It does not get the signals of pefleet.
    pub stop: Option<&'static AtomicBool>,
}

/// The terminal did not answer, or not in a way that says anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoAnswer;

/// How long a terminal may take for a call. Rounds look at one goal after the other, so one call that hangs would
/// hold up all of them.
#[derive(Clone, Debug)]
pub struct Limits {
    /// A directory for short-lived files
    pub scratch: PathBuf,
    /// For a question, and for everything that nobody waits for
    pub question: Duration,
    /// For what changes something that pefleet goes by. Only a safety net, because a start can be slow.
    pub change: Duration,
}

impl Limits {
    pub fn new(scratch: PathBuf) -> Self {
        Limits {
            scratch,
            question: Duration::from_secs(5),
            change: Duration::from_secs(120),
        }
    }

    // Being told to end cuts neither of them off: nobody would know what has become of the call.

    fn question(&self) -> Probe<'_> {
        Probe {
            scratch: &self.scratch,
            limit: self.question,
            stop: None,
        }
    }

    fn change(&self) -> Probe<'_> {
        Probe {
            limit: self.change,
            ..self.question()
        }
    }
}

fn too_late(name: &str, limit: Duration) -> String {
    format!("{name} did not answer within {}s", limit.as_secs())
}

/// The same for a call that also starts the agent. Its place is not known then, so the next launch would not find it.
fn too_late_to_tell(name: &str, limit: Duration) -> String {
    may_run_after(&too_late(name, limit))
}

/// The reason why a start has failed, with a warning for whoever goes on from there
pub fn may_run_after(why: &str) -> String {
    format!("{why}. The agent may be running all the same, so look before you use continue")
}

/// What keeps a tool from doing its work, and what a person can do about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Obstacle {
    pub why: String,
    pub repair: String,
}

/// What can be said about a tool before anybody needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Look {
    /// What it is, with its version if it tells one.
    Fine(String),
    Obstacle(Obstacle),
    /// Nobody can tell from here. Says what a person can look at.
    Unclear(String),
}

impl Look {
    fn obstacle(why: impl Into<String>, repair: impl Into<String>) -> Look {
        let (why, repair) = (why.into(), repair.into());
        Look::Obstacle(Obstacle { why, repair })
    }
}

/// Is somebody logged in to the agent?
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Login {
    /// Also with an API key or at another provider
    Done,
    Missing(Obstacle),
    /// Nobody can tell from here.
    Unknown,
    /// The agent took too long, so it is better not to ask it again.
    NoAnswer,
}

/// A program that an extension needs.
pub trait Tool {
    /// What is missing, to follow the words "it needs". Asked before each run of an extension, so it only looks for the
    /// tool and starts nothing.
    fn missing(&self) -> Option<String>;

    fn look(&self, probe: &Probe) -> Look;
}

/// One that nothing is known about, except that it has to be there.
impl Tool for Program {
    fn missing(&self) -> Option<String> {
        if self.find().is_some() {
            return None;
        }
        let name = self.path.to_string_lossy();
        Some(match name.contains('/') {
            true => format!("{name}, but there is no such program"),
            false => format!("{name}, which is not in the PATH of pefleet"),
        })
    }

    fn look(&self, _probe: &Probe) -> Look {
        let name = self.path.to_string_lossy();
        match self.find() {
            Some(_) => Look::Fine(name.into()),
            None => Look::obstacle(not_found(&name), format!("install {name}")),
        }
    }
}

/// What an extension says it needs, read from one word
pub enum Need<'a> {
    /// A program, by its name or with its whole path
    Program(&'a str),
    /// At least this version of pefleet: `pefleet>=0.6`
    Since(SinceVersion),
    /// Neither of them, such as `jq,` or `bin/tool`. That path would be another one in each worktree.
    Unclear(UnclearNeed),
}

impl<'a> Need<'a> {
    pub fn read(word: &'a str) -> Self {
        let version = word.strip_prefix("pefleet>=");
        if let Some(wanted) = version.filter(|version| numbers(version).is_some()) {
            return Need::Since(SinceVersion(wanted.into()));
        }
        let is_name = match word.contains('/') {
            true => word.starts_with('/'),
            false => !word.contains([',', ';', '<', '>', '=']),
        };
        match is_name {
            true => Need::Program(word),
            false => Need::Unclear(UnclearNeed(word.into())),
        }
    }
}

pub struct SinceVersion(String);

impl SinceVersion {
    const OURS: &str = env!("CARGO_PKG_VERSION");

    fn holds(&self) -> bool {
        // What follows a `-` is about a version that is not finished.
        let ours = Self::OURS.split(['-', '+']).next().unwrap_or_default();
        numbers(ours) >= numbers(&self.0)
    }
}

/// The numbers of a version, without zeros at the end: 0.6 is the same as 0.6.0.
fn numbers(version: &str) -> Option<Vec<u64>> {
    let numbers = version.split('.').map(|number| number.parse().ok());
    let mut numbers: Vec<u64> = numbers.collect::<Option<_>>()?;
    while numbers.last() == Some(&0) {
        numbers.pop();
    }
    Some(numbers)
}

impl Tool for SinceVersion {
    fn missing(&self) -> Option<String> {
        let (wanted, ours) = (&self.0, Self::OURS);
        // Whoever has just updated pefleet would not believe the number.
        (!self.holds()).then(|| {
            format!("pefleet {wanted} or later, and this is {ours} (a daemon keeps its version until it is restarted)")
        })
    }

    fn look(&self, _probe: &Probe) -> Look {
        let (wanted, ours) = (&self.0, Self::OURS);
        match self.holds() {
            true => Look::Fine(format!("pefleet {ours}")),
            false => Look::obstacle(
                format!("pefleet {wanted} or later is needed, and this is {ours}"),
                "update pefleet, and restart the daemon",
            ),
        }
    }
}

pub struct UnclearNeed(String);

impl Tool for UnclearNeed {
    fn missing(&self) -> Option<String> {
        let word = &self.0;
        Some(format!(
            "\"{word}\", which is no name of a program and no version. Write it like this: # pefleet-needs: jq gh pefleet>=0.6"
        ))
    }

    fn look(&self, _probe: &Probe) -> Look {
        let word = &self.0;
        Look::obstacle(
            format!("\"{word}\" is no name of a program and no version"),
            "write the line like this: # pefleet-needs: jq gh pefleet>=0.6",
        )
    }
}

/// What the record of an agent says about a text that was typed into its terminal. See [`Harness::arrival`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrival {
    /// A message of the person with the mark of the text is in the record.
    Arrived,
    /// No message of the person has been recorded since then, so nothing was submitted.
    Nothing,
    /// A message was recorded since then, but it is not the text.
    Other,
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
    /// The agent itself has reported that it got the text. `alone` is false if there was other text with it,
    /// such as a draft of a person.
    Arrived { alone: bool },
    /// The terminal has waited for such a report by itself, and there was none. The text may have been typed, so
    /// it must not be sent again. Its status is no sign either: a dialog may have opened before the Enter.
    NoSign,
    /// Nothing was typed, and another attempt would fail in the same way.
    CannotType,
    /// Nothing was typed, because the agent is not in the foreground: it has ended, or a shell has the terminal.
    NotInFront,
    /// The terminal did not answer before anything was typed.
    NoAnswer,
    /// Nothing was typed for this reason, and it has been waited for long enough.
    Refused(&'static str),
    /// Nothing was typed, because the text is longer than what this terminal takes. Says how much that is, to follow
    /// the words "the request has ... bytes, but".
    TooLong(&'static str),
}

impl SendAnswer {
    /// The answer of a terminal whose command only succeeds or fails. A failure counts as "not typed",
    /// although such a terminal does not promise that.
    fn from_end(end: End) -> Self {
        match end {
            End::Exited(0) => SendAnswer::Accepted,
            End::TimedOut => SendAnswer::Unknown,
            _ => SendAnswer::NotTyped,
        }
    }
}

fn not_found(name: &str) -> String {
    if name.contains('/') {
        return format!("there is no program {name}");
    }
    format!("{name} is not in the PATH")
}

/// A tool with the version that it tells. It is only for the reader, so a program that tells none is fine.
pub(crate) fn with_version(name: &str, program: &Program, args: &[&str], probe: &Probe) -> String {
    let version = match program.limited(args, probe) {
        (End::Exited(0), answer) => version_in(&answer),
        _ => None,
    };
    version.map_or_else(|| name.into(), |version| format!("{name} {version}"))
}

/// The first word that looks like a version, such as the number in `git version 2.54.0`.
fn version_in(answer: &str) -> Option<String> {
    let mut words = answer.split_whitespace().map(|word| {
        let word = word.trim_end_matches([',', ';', ')']);
        word.strip_prefix('v').unwrap_or(word)
    });
    words
        .find(|word| word.starts_with(|c: char| c.is_ascii_digit()) && word.contains('.'))
        .map(String::from)
}

/// The last line of an answer with something in it, short enough for a message.
fn last_words(answer: &str) -> String {
    let last = answer.lines().rev().find(|line| !line.trim().is_empty());
    last.unwrap_or("no answer")
        .trim()
        .chars()
        .take(200)
        .collect()
}

/// A terminal in which workers run.
pub trait Terminal: Send + Sync {
    /// Is it there, and does it answer from here? Opens nothing and starts nothing.
    fn look(&self, probe: &Probe) -> Look;

    /// Why this agent cannot run here, if that is known without trying.
    fn refuses(&self, _launch: &LaunchSpec) -> Option<String> {
        None
    }

    /// Open a place without taking the focus.
    fn open(&self, opening: &Opening) -> Result<Place, StartError>;

    /// A place for another attempt, after one in the old place of `opening` has failed and its agent is gone. If something
    /// may still run there, the error says so ([`StartError::may_run`]).
    fn open_again(&self, opening: &Opening) -> Result<Place, StartError> {
        self.open(opening)
    }

    /// Show the place under its repository. Only the display depends on this.
    fn file_under(&self, _label: &str, _repo: &Path, _worktree: &Path) -> Result<(), String> {
        Ok(())
    }

    /// Start the agent in its place, and wait until it accepts input. In most terminals, it runs since the place was
    /// opened.
    fn start(&self, worker: &Worker, _launch: &LaunchSpec) -> Result<(), StartError> {
        self.wait_for_input(worker)
    }

    /// Wait until an agent that runs already accepts input. Starts nothing.
    fn wait_for_input(&self, worker: &Worker) -> Result<(), StartError>;

    fn state(&self, worker: &Worker) -> Presence;

    /// Type a text and press Enter, but only if the agent is there to read it. Whatever else is in the foreground,
    /// such as a shell, would take each line for a command. Only [`SendAnswer::Arrived`] says that the agent received
    /// it.
    fn send(&self, worker: &Worker, text: &str) -> SendAnswer;

    /// The recent output with wrapped lines joined. Empty if there is none, and `None` if the terminal did not
    /// answer.
    fn read(&self, worker: &Worker) -> Option<String>;

    /// What an agent has left on the screen when it ended, short enough for a message. Empty if that is unknown.
    fn last_words(&self, worker: &Worker) -> String {
        let screen = self.read(worker).unwrap_or_default();
        last_lines(&screen).trim_end().into()
    }

    /// The process group of the agent itself.
    fn process_group(&self, worker: &Worker) -> Option<u32>;

    /// Why closing the place of a worker would not be right, although the worker itself is gone or does nothing: somebody
    /// else is at work there, or the worker is in another place by now.
    fn stranger(&self, _worker: &Worker) -> Result<Option<String>, NoAnswer> {
        Ok(None)
    }

    /// The agent that [`Terminal::state`] finds, if only its name fits and not the place of the worker. Somebody else can
    /// have started it. `None` if it is in that place, or if there is none.
    fn namesake(&self, _worker: &Worker) -> Result<Option<Namesake>, NoAnswer> {
        Ok(None)
    }

    /// Close a place by its workspace.
    fn close(&self, workspace: &str) -> bool;

    /// Show a notification. An error says in a few words why it may not have been seen. The same trouble has to give
    /// the same words each time.
    fn notify(&self, title: &str, body: &str) -> Result<(), String>;

    /// What keeps it from showing notifications, if that is known without trying, such as a missing program
    fn cannot_notify(&self) -> Option<Obstacle>;

    /// The command with which a person gets to see a worker, if the terminal does not show it by itself.
    fn how_to_look(&self, _place: &Place) -> Option<String> {
        None
    }

    /// Name the tab that a process with these variables runs in. `None` if it does not run in this terminal.
    fn name_tab(
        &self,
        _variable: &dyn Fn(&str) -> Option<String>,
        _name: &str,
    ) -> Option<Result<(), String>> {
        None
    }

    /// Taking over an agent that somebody else has started, if the terminal can do that.
    fn handover(&self) -> Option<&dyn Handover> {
        None
    }
}

/// See [`Terminal::namesake`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Namesake {
    /// Where a person finds it, to follow its name
    pub place: String,
    /// Where it works, as far as the terminal knows. Its program and its shell can be in different directories.
    pub dirs: Vec<PathBuf>,
}

/// A target is the name or the pane of an agent.
pub trait Handover {
    /// What people call the terminal
    fn title(&self) -> &'static str;

    fn find(&self, target: &str) -> Result<FoundAgent, String>;

    /// Without a name, take the present one away.
    fn rename(&self, target: &str, name: Option<&str>) -> Result<(), String>;

    /// The command with which a person does the same as `rename`, to undo what pefleet has done.
    fn undo(&self, target: &str, name: Option<&str>) -> String;

    /// The command with which a person ends the agent in this pane. pefleet never does that itself.
    fn end(&self, pane: &str) -> String;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundAgent {
    pub name: Option<String>,
    pub pane: Option<String>,
    pub status: Status,
    pub dir: Option<PathBuf>,
}

/// Show a notification with the user's own command, or else with the terminal of the setting, which
/// need not be the one a goal runs in. The command may take as long as a question to a terminal. The error is that of
/// [`Terminal::notify`].
pub fn notify(
    custom: Option<&Program>,
    terminal: &dyn Terminal,
    limits: &Limits,
    title: &str,
    body: &str,
) -> Result<(), String> {
    match custom {
        Some(program) => tell(program, &[title, body], &limits.question()),
        None => terminal.notify(title, body),
    }
}

/// Run a program that shows a notification. What it prints is not read: it may leave something running that goes on
/// printing.
fn tell(program: &Program, args: &[&str], probe: &Probe) -> Result<(), String> {
    told(program, program.finish(args, probe), probe)
}

/// What the end of such a program says
fn told(program: &Program, end: End, probe: &Probe) -> Result<(), String> {
    let name = program.path.to_string_lossy();
    match end {
        End::Exited(0) => Ok(()),
        End::TimedOut => Err(format!(
            "{name} took longer than {}s and was stopped",
            probe.limit.as_secs()
        )),
        // The exit code of a script can also mean that something in it is missing.
        _ if program.find().is_none() => {
            Err(match name.contains('/') && Path::new(&*name).exists() {
                true => format!("{name} is not executable"),
                false => not_found(&name),
            })
        }
        end => Err(format!("{name} failed with exit code {}", end.code())),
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

/// What differs between agents: how to start one, and how to read its records. See [`claude::ClaudeCode`],
/// [`codex::Codex`] and, for an agent about which nothing is known, [`unknown::UnknownAgent`].
pub trait Harness: Send + Sync {
    /// Is the agent there? Starts no session.
    fn look(&self, probe: &Probe) -> Look;

    /// Would an agent in this directory find a login? `main` is the main checkout of its repository, and `own_args` are
    /// the arguments of all goals that count. Starts no session.
    fn login(&self, dir: &Path, main: Option<&Path>, own_args: &str, probe: &Probe) -> Login;

    /// What nobody but a person can find out before the first goal: whether the agent trusts the directory and may do
    /// the work, and also whether it is logged in if that is not known. Says where to look.
    fn to_look_at(&self, dir: &Path, login: &Login) -> String;

    /// The arguments of the setting, and after them those of the goal, so that these win. What is `allowed` comes
    /// last. It is left out for an agent about which nothing is known, and if the agent would take it for something else.
    /// An agent about which nothing is known gets no settings either.
    fn launch(&self, own_args: Option<&str>, allowed: &[Permit]) -> LaunchSpec;

    /// The program of the agent as it is now. `None` if it cannot be found.
    fn build(&self) -> Option<Build>;

    /// Is the program of the agent being replaced, so that an agent that has just ended may start in a moment? `before` is
    /// what [`Harness::build`] said before the start. Starts no session.
    fn is_in_flux(&self, before: Option<&Build>, probe: &Probe) -> bool;

    /// The record of the session that was given the request with this token. `known` is one that was
    /// found for the same token before.
    fn session(&self, dir: &Path, token: &str, known: Option<&Path>) -> Option<PathBuf>;

    /// What the agent has recorded since `since`, in seconds since 1970 of the system's clock, in a session that was
    /// started in `dir` and not by another agent: a message of the person with `mark` in it, or any one if there is no
    /// mark. `None` if this kind of agent keeps no such record that pefleet reads, or if its records must not be read.
    fn arrival(&self, _dir: &Path, _mark: Option<&str>, _since: i64) -> Option<Arrival> {
        None
    }

    /// Take a snapshot before sending. A new receipt can supplement the terminal's
    /// answer even when an absent record says nothing about delivery.
    fn confirmation<'a>(
        &'a self,
        _dir: &Path,
        _session: Option<&Path>,
        _mark: Option<&str>,
        _text: &'a str,
    ) -> Option<Box<dyn FnMut() -> bool + 'a>> {
        None
    }

    /// When something was recorded last, in seconds since 1970.
    fn last_record(&self, session: &Path) -> Option<i64>;

    /// The names of the tools that were called and have no result yet, sorted.
    fn open_calls(&self, session: &Path) -> Vec<String>;

    /// What the agent and its subagents have recorded after the mark, by time. The texts of calls can contain secrets, so
    /// they come only with `texts`.
    fn activity(&self, session: &Path, from: Mark, texts: bool) -> (Vec<Act>, Mark);

    /// Is the last thing in the record a request of the agent itself to its model, without an answer? No if that
    /// is unclear. What a subagent waits for does not count.
    fn awaits_model(&self, session: &Path) -> bool;

    /// What the model has said last to this session. `None` if nobody can tell. What a subagent was told does not count.
    fn said(&self, _session: &Path) -> Option<Said> {
        None
    }

    /// What was started in the background and has not ended.
    fn background(&self, session: &Path) -> Background;

    /// The tokens that were used for each of these requests, in the same order, with those of subagents. All
    /// requests of a goal have to be there, because each one ends where the next one in its session begins. An
    /// agent that does not record this cannot tell.
    fn usage(&self, requests: &[Request]) -> Vec<Found> {
        vec![Found::Unknown; requests.len()]
    }

    /// The variable by which an agent of this kind tells its commands in which session they run. The programs that a
    /// command of pefleet starts in turn do not get it: they may act for somebody else, and long after it.
    fn session_variable(&self) -> Option<&'static str> {
        None
    }

    /// The session that has run a command with these variables, if an agent of this kind says so. It goes into the log,
    /// so it is on one line and without blanks.
    fn asker(&self, _variable: &dyn Fn(&str) -> Option<String>) -> Option<String> {
        None
    }

    /// The same for the session with this record
    fn asker_of(&self, _session: &Path) -> Option<String> {
        None
    }

    /// What the agent asks on this screen, at which it stopped as it started, if it is a question that this kind of agent
    /// is known to ask then. A reason for a person, without what to do about it.
    fn question_at_start(&self, _screen: &str) -> Option<String> {
        None
    }
}

/// What the model of an agent has said last. The times are in seconds since 1970.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Said {
    Answer {
        at: i64,
    },
    /// Nothing, because a usage limit is reached, and nobody has asked again since.
    Limit {
        at: i64,
        /// When it ends, if the agent says so
        until: Option<i64>,
    },
}

/// A message, a call or a result in the records of an agent. One record can have several of them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Act {
    /// In seconds since 1970
    pub at: i64,
    pub calls: Vec<Call>,
    /// The ids of calls that have a result now. Such a call can be from before the mark.
    pub results: Vec<String>,
}

/// A tool that the agent uses
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub id: String,
    /// In small letters
    pub tool: String,
    /// What for, on one line: the description of a command if there is one, otherwise the command, file or pattern
    pub text: Option<String>,
}

/// How far the records of a session have been read. The default is the beginning.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mark(BTreeMap<PathBuf, u64>);

impl Mark {
    /// Is every file at least as far as it was then? If not, it is another file by now, and was read from its beginning.
    pub fn is_after(&self, before: &Mark) -> bool {
        let mut files = before.0.iter();
        files.all(|(file, end)| self.0.get(file) >= Some(end))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Running {
    pub id: String,
    pub name: String,
    pub dir: PathBuf,
    /// How a person gets there, in the words of the agent
    pub how: String,
}

/// An interactive agent in the person's terminal. The worker settings do not apply here.
pub trait PersonalAgent {
    fn prepare(
        &self,
        cwd: &Path,
        name: &str,
        briefing: &str,
        words: &[&str],
    ) -> Result<Conversation, String>;
    /// What to do after the person has agreed to update the skills.
    fn skills_update(&self) -> &'static str;
}

pub enum Conversation {
    AlreadyRunning(Running),
    Start {
        program: Program,
        args: Vec<String>,
        warning: Option<String>,
    },
}

/// A request that a worker was given
#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    /// Where the worker was started
    pub dir: &'a Path,
    pub token: &'a str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    Used(Usage),
    /// There are records, and this request is not in them.
    NotThere,
    /// Nobody can tell.
    Unknown,
}

/// Tokens by the name of the model
pub type Usage = std::collections::BTreeMap<String, Tokens>;

/// The kinds are never added up, because their prices differ a lot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tokens {
    /// Without what was written to the cache or came from it
    pub input: u64,
    pub cache_write: u64,
    pub cache_read: u64,
    pub output: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Background {
    /// Text of the last reply if the turn ended and only background work remains.
    pub finished: Option<String>,
    pub commands: std::collections::BTreeSet<String>,
    pub agents: std::collections::BTreeSet<String>,
}

/// What the system knows about its disks
pub trait Disk: fmt::Debug + Send + Sync {
    /// About the disk on which this path is, or would be if it does not exist yet. `None` if there is no answer.
    fn space(&self, path: &Path) -> Option<Space>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Space {
    /// The same number for all paths on one disk
    pub disk: u64,
    /// In bytes
    pub free: u64,
}

/// Where the worker of a goal works.
pub trait Workspace: Send + Sync {
    /// Below which directory the place of a new goal would be. Its tool is not asked, so if the goal begins deep in a
    /// repository, this is not the exact place.
    fn root(&self, cwd: &Path) -> PathBuf;

    /// Is the tool there that this needs? `None` if it needs none.
    fn look(&self, probe: &Probe) -> Option<Look>;

    /// What would stop `prepare`, as far as that can be told without doing it. Changes nothing, and asks no remote. If the
    /// tool does not answer in time, all of it is unclear.
    fn foresee(&self, spec: &WorkspaceSpec, probe: &Probe) -> Foresight;

    fn prepare(&self, spec: &WorkspaceSpec, tell: Tell) -> Result<Prepared, String>;

    /// `None` if there is nothing to say about branches and commits. Fails if there is no answer, which must not look
    /// like a worktree without changes.
    fn inspect(&self, dir: &Path) -> Result<Option<Inspection>, String>;

    /// Would something be lost with the directory, or is there another reason not to remove it? This changes nothing,
    /// so that whoever has to end something else first can ask before that. `left` is what the setup has left there. It
    /// is no loss if nobody has changed it.
    fn removable(&self, repo: &Path, dir: &Path, left: &Marks) -> Result<(), String>;

    /// A more conservative look for a person choosing worktrees. Even files that
    /// removal would discard without complaint are a reason to keep one.
    fn review_cleanup(
        &self,
        _repo: &Path,
        _dir: &Path,
        _left: &Marks,
        _proof: &Proof,
    ) -> Result<(), String> {
        Err("cannot check this workspace".into())
    }

    /// Remove the directory, but not what is committed. Fails if something would be lost, as above.
    fn remove(&self, repo: &Path, dir: &Path, left: &Marks) -> Result<(), String>;

    /// Is the work of goals in the branch that it was meant for? One answer for each, in the same order, because
    /// asking for all at once is much faster. An answer is why nobody can tell now if that is so for this one, and all
    /// of it fails if it is so for all.
    fn landed(&self, repo: &Path, works: &[Work]) -> Result<Vec<Result<Landed, String>>, String>;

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
    /// A commit that somebody else has found to be merged, where the tool itself may not see it
    pub merged: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Landed {
    In(Proof),
    /// Not merged, or in a way that cannot be proved. Never because something did not answer, or because the branch
    /// went away meanwhile
    NotYet {
        into: String,
    },
    /// The tool cannot prove it, but the branch is at the commit of `merged`, and its worktree has nothing else. That is
    /// enough to remove the worktree, and not to delete the branch.
    Said {
        into: String,
    },
    /// The branch does not exist any more.
    NoBranch,
    /// Nobody can tell, for this reason, and another look does not change that.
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

/// What can be said about the place of a worker before it is made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Foresight {
    /// What the work starts from.
    pub start: Look,
    /// Is `start` about the branch or the worktree of this goal, so that it says nothing about others?
    pub own: bool,
    /// The branch that the work is meant for, or why there is none. `None` if that is unknown or does not matter.
    pub target: Option<Result<String, String>>,
    /// Why the worker could not commit.
    pub cannot_commit: Option<Obstacle>,
    /// Is there a commit to make before the worker starts? Then nothing works without being able to.
    pub merges: bool,
    /// What the branch starts from, as far as it is there now. `None` without branches, or if something is in the way.
    pub from: Option<StartsFrom>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartsFrom {
    /// The branch of the goal is there already.
    Own,
    /// The results of others: their positions in [`WorkspaceSpec::after`]. Those that are not there are left out.
    Results(Vec<usize>),
    Base {
        base: String,
        /// Is there more than one result, and merging them is switched off?
        merging_off: bool,
    },
}

impl From<Look> for Foresight {
    fn from(start: Look) -> Self {
        Foresight {
            start,
            own: false,
            target: None,
            cannot_commit: None,
            merges: false,
            from: None,
        }
    }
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
    /// Where else the goal has worked. If the worktree is still on one of these and must not be, it is switched back.
    pub other_branches: Vec<String>,
    /// The branch was there before the goal, so it is never created.
    pub adopted: bool,
    /// The branch is somebody's work that exists already: never create it, and the goal's work starts at its tip.
    pub existing_branch: bool,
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

/// The top of the checkout that this is in, by the path that git has for it. Outside of a repository it is the directory
/// itself.
fn top(dir: &Path) -> PathBuf {
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.into());
    let top = dir.ancestors().find(|dir| dir.join(".git").exists());
    top.map_or_else(|| dir.clone(), PathBuf::from)
}

/// Why no agent starts here. Rex and tmux find a worker only by its place, so they notice one that is left from a removed
/// goal with the same ID only when they are about to open another place.
fn in_the_way(who: &str, dir: &Path) -> String {
    format!(
        "{who} already works in {}, and pefleet does not know it as the worker of this goal. It may be from a removed goal with the same ID, from another queue, or from a start of this goal that got no answer. If nobody needs it, close it. A parked goal then needs continue",
        top(dir).display()
    )
}

/// The last lines of a worker that has ended, for a message.
fn last_lines(output: &str) -> String {
    let lines: Vec<&str> = output
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    let last = &lines[lines.len().saturating_sub(3)..];
    let text: String = last.iter().map(|line| format!("{line} ")).collect();
    text.chars().take(200).collect()
}

const AT_A_DIALOG: &str = "the agent stopped at a dialog right after it started";

#[cfg(test)]
mod tests {
    use super::numbers;

    #[test]
    fn versions_are_compared_as_numbers() {
        assert_eq!(numbers("0.6"), numbers("0.6.0"));
        assert!(numbers("0.10") > numbers("0.9.9"));
        assert!(numbers("1") > numbers("0.10"));
        for text in ["", "0.", "v1", "0.6-rc", "soon"] {
            assert_eq!(numbers(text), None, "{text}");
        }
    }
}
