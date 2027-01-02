//! The settings: defaults, the environment, and `pefleet.conf`.
//!
//! `pefleet.conf` is a shell script that runs after the environment is known, so a plain `NAME=value`
//! there wins. bash runs it and prints what has become of the variables.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{self, Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use pefleet_kernel::{Config, Goal};

use crate::drivers::claude::ClaudeCode;
use crate::drivers::codex::Codex;
use crate::drivers::disk::FileSystems;
use crate::drivers::git::{self, ABOUT_ANOTHER, Repo};
use crate::drivers::github::Gh;
use crate::drivers::include::Include;
use crate::drivers::program::{Calls, Program, before_fork, quoted};
use crate::drivers::terminals::{self, KINDS, Kind, Needs};
use crate::drivers::unknown::UnknownAgent;
use crate::drivers::worktree::{self, PlainDirectory, Worktrees};
use crate::drivers::{Disk, Harness, Limits, Need, PersonalAgent, Terminal, Tool, Workspace};
use crate::files;
use crate::place::{self, Place, is_same, logical};
use crate::project::{self, Allowed, InUse, Standing};
use crate::queues::fingerprint;
use crate::sandbox::{self, Sandbox};
use crate::scratch::temp_dir;
use crate::store::{Refuses, Store};
use crate::values::Values;
use serde_json::Value;

/// The check of issues that comes with pefleet
pub const ISSUE_CHECK: &str = "issue/form";
/// The extension that knows the parts of a goal that was split, so that a person can review each by itself
pub const REVIEW_PARTS: &str = "split/parts";

/// docs/REFERENCE.md explains them. Those of a single terminal are in its [`Kind`], and those that depend on other
/// settings in [`Settings::from_values`].
const DEFAULTS: &[(&str, &str)] = &[
    ("PEFLEET_BACKEND", KINDS[0].name),
    ("PEFLEET_CLAUDE", "claude"),
    ("PEFLEET_NOTIFY", ""),
    ("PEFLEET_AGENT_KIND", "claude"),
    ("PEFLEET_AGENT_ARGS", ""),
    ("PEFLEET_ORCHESTRATE_KIND", "claude"),
    ("PEFLEET_ORCHESTRATE_NAME", ""),
    ("PEFLEET_CARD_LANGUAGE", ""),
    ("PEFLEET_CARD_CHECK", ""),
    ("PEFLEET_INBOX_TEST", ""),
    ("PEFLEET_REVIEW_TOOL", ""),
    ("PEFLEET_MAX_PARALLEL", "2"),
    ("PEFLEET_MIN_FREE_GB", "5"),
    ("PEFLEET_TICK_SECS", "20"),
    ("PEFLEET_WAIT_HUMAN", "1"),
    ("PEFLEET_TIMEOUT_MIN", "60"),
    ("PEFLEET_IDLE_GRACE_SECS", "120"),
    ("PEFLEET_STALL_SECS", "300"),
    ("PEFLEET_DIALOG_SECS", "180"),
    ("PEFLEET_COMMAND_WAIT", "1"),
    ("PEFLEET_STALL_COMMAND_SECS", "1800"),
    ("PEFLEET_PS", "ps"),
    ("PEFLEET_TRANSCRIPT", "1"),
    ("PEFLEET_TRANSCRIPT_TAIL", "200"),
    ("PEFLEET_VERIFY_SECS", "15"),
    ("PEFLEET_READ_LINES", "400"),
    ("PEFLEET_PLACES", ""),
    ("PEFLEET_PARK_HOLDS", "1"),
    ("PEFLEET_WORKTREE", "1"),
    ("PEFLEET_WORKTREE_ROOT", ""),
    ("PEFLEET_WORKTREE_COPY", ""),
    (SETUP, ""),
    ("PEFLEET_SETUP_TIMEOUT_SECS", "600"),
    ("PEFLEET_MERGE_AFTER", "1"),
    (project::BASE, HEAD),
    ("PEFLEET_BRANCH_PREFIX", "pefleet/"),
    ("PEFLEET_REQUIRE_COMMIT", "1"),
    ("PEFLEET_EXTENSION_TIMEOUT_SECS", "60"),
    ("PEFLEET_WATCH_SECS", "300"),
    ("PEFLEET_MAX_ERRANDS", "2"),
    ("PEFLEET_ERRAND_NEW_WORKER", "0"),
    ("PEFLEET_TIDY", "1"),
    ("PEFLEET_APPROVE_IF", "1"),
    ("PEFLEET_TRACKER", ""),
    ("PEFLEET_TRACKER_PEOPLE", ""),
    ("PEFLEET_ISSUE_CHECK", ISSUE_CHECK),
    ("PEFLEET_FOLLOW", ""),
    ("PEFLEET_FOLLOW_APPROVES", "0"),
    ("PEFLEET_NEEDS_REVIEW", "0"),
    (PROJECT, "1"),
];

const HEAD: &str = "HEAD";
/// What to do if a goal would leave the sandbox
const CLONE: &str = "Clone the repository into a directory in there, and use that one";
/// As those who sell disks count, and macOS
const GB: u64 = 1_000_000_000;
const PROJECT: &str = "PEFLEET_PROJECT";
const SETUP: &str = "PEFLEET_WORKTREE_SETUP";

/// Runs `pefleet.conf` and prints the settings (`set`), what other programs get (`env`), and `end`. It
/// works with bash 3.2. What the file itself prints goes to the standard error. The two directories are
/// arguments, because as variables of the environment they would count as exported. And a common name for the
/// variable of the loops could be one that the user has.
const LOADER: &str = r#"set -uo pipefail
shopt -u patsub_replacement 2>/dev/null
exec 3>&1 1>&2
PEFLEET_HOME=$1 PEFLEET_DIR=$2; shift 2
. "$PEFLEET_HOME/pefleet.conf" 3>&-
{
  for _pefleet_ in "${!PEFLEET_@}" HOME CLAUDE_CONFIG_DIR CODEX_HOME; do
    [ -z "${!_pefleet_+x}" ] || printf 'set %s=%s\0' "$_pefleet_" "${!_pefleet_}"
  done
  compgen -e | while IFS= read -r _pefleet_; do printf 'env %s=%s\0' "$_pefleet_" "${!_pefleet_-}"; done
  printf 'end\0'
} >&3
"#;

/// Stands for the agents that these settings start. It gets into the queue, and the arguments can have a secret in them.
fn agent_of(kind: &str, args: &str) -> String {
    fingerprint(format!("{kind}\n{args}").as_bytes())
}

type Environment = BTreeMap<OsString, OsString>;

/// What a process is started with
#[derive(Clone, Debug)]
pub struct Given {
    pub environment: Environment,
    pub executable: PathBuf,
    /// Without the name of the program
    pub arguments: Vec<OsString>,
    /// The current directory, with links resolved
    pub dir: PathBuf,
}

impl Given {
    pub fn of_this_process() -> Result<Given, String> {
        let dir = std::env::current_dir().map_err(|e| format!("no current directory: {e}"))?;
        let executable = std::env::current_exe();
        let executable = executable.map_err(|e| format!("cannot find the executable: {e}"))?;
        Ok(Given {
            environment: std::env::vars_os().collect(),
            executable,
            arguments: std::env::args_os().skip(1).collect(),
            dir,
        })
    }

    pub(crate) fn variable(&self, name: &str) -> Option<&OsString> {
        let value = self.environment.get(OsStr::new(name));
        value.filter(|value| !value.is_empty())
    }

    /// The current directory as the shell calls it. With links in it, `$PWD` is another path than the one
    /// that the system knows, and goals are added with the former.
    pub(crate) fn logical_dir(&self) -> PathBuf {
        let same = |path: &PathBuf| path.is_absolute() && is_same(path, &self.dir);
        let shell = self.variable("PWD").map(PathBuf::from).filter(same);
        shell.unwrap_or_else(|| self.dir.clone())
    }
}

/// The path by which this process was started, or under which it is in `PATH`. On Linux the system only knows the one
/// behind all links, and with Homebrew that has the version in it, so an upgrade would remove it.
fn lasting(executable: &Path, dir: &Path) -> PathBuf {
    let same = |path: &PathBuf| {
        let real = path.canonicalize();
        real.is_ok_and(|real| executable.canonicalize().is_ok_and(|own| own == real))
    };
    let called = std::env::args_os().next().map(PathBuf::from);
    let called = called.filter(|path| path.components().count() > 1);
    let found = std::env::var_os("PATH").unwrap_or_default();
    let found = std::env::split_paths(&found).map(|place| place.join("pefleet"));
    let mut paths = called.into_iter().chain(found).map(|path| dir.join(path));
    let path = paths.find(same).unwrap_or_else(|| executable.into());
    // A worker has the permission for one spelling of it, however the next process is called.
    Some(logical(&path)).filter(same).unwrap_or(path)
}

/// What the name `pefleet` leads to in the `PATH`
#[derive(Debug, PartialEq, Eq)]
pub enum ByName {
    /// Only to this pefleet
    This,
    /// Also or only to another one, such as this
    Another(PathBuf),
    Nothing,
}

pub struct Loaded {
    pub settings: Settings,
    /// How the environment of other programs differs from the one that was given. A variable without a
    /// value is taken away.
    pub environment: Vec<(OsString, Option<OsString>)>,
    /// What the person has to know about the place of the queue
    pub note: Option<String>,
}

/// Why there are no settings
#[derive(Debug, PartialEq, Eq)]
pub enum Stop {
    Failure(String),
    /// `pefleet.conf` ended the shell. The shell has said why.
    Exit(i32),
}

/// Where the daemon of a home has the files that it has kept, if one runs: [`crate::daemon::kept`]. The caller gives it,
/// because what finds the daemon is further out.
pub type Kept = fn(&Path) -> Option<PathBuf>;

/// The settings are those for the directory in [`Settings::cwd`]. It is up to the caller to go there, because the
/// directory belongs to the whole process.
pub fn load(given: &Given, kept: Kept) -> Result<Loaded, Stop> {
    load_for(given, kept, None)
}

/// A command started by a view must still find the same directory, even if a link
/// or the repository's choice of home has changed. Check before running pefleet.conf.
pub fn load_for(given: &Given, kept: Kept, expected: Option<String>) -> Result<Loaded, Stop> {
    let place = place::find(given).map_err(Stop::Failure)?;
    // Before anything in there is used
    let refused = place.refuse_tracked().err();
    if let Some(why) = refused.as_ref().filter(|_| !can_stop(given, &place)) {
        return Err(Stop::Failure(why.clone()));
    }
    let home = place.home.clone();
    check_home(&home, expected.as_deref()).map_err(Stop::Failure)?;
    let sandbox = Sandbox::of(given).map_err(Stop::Failure)?;
    let moved = !is_same(&place.cwd, &given.dir);
    // Resolved now, because the executable may be replaced while this process runs. A PEFLEET_DIR from
    // outside does not count: an extension gets the one of the pefleet that started it.
    let dir = files::shipped(&given.executable);

    let conf = home.join("pefleet.conf");
    if let Some(sandbox) = &sandbox {
        // It can be a link to that of a real queue.
        let inside = sandbox.need("pefleet.conf", &conf);
        inside.map_err(Stop::Failure)?;
    }
    let (mut set, env) = if refused.is_none() && conf.is_file() {
        let printed = run_conf(given, &conf, &place.cwd, &home, &dir)?;
        (printed.set, Some(printed.env))
    } else {
        let names = |(name, value): (&OsString, &OsString)| {
            Some((name.to_str()?.to_string(), value.clone()))
        };
        (given.environment.iter().filter_map(names).collect(), None)
    };
    for (name, path) in [("PEFLEET_HOME", &home), ("PEFLEET_DIR", &dir)] {
        // The file may change them.
        if env.is_none() || set.get(name).is_none_or(|value| value.is_empty()) {
            set.insert(name.into(), path.into());
        }
    }
    // Nor can the file leave the sandbox or enter one: what this process starts would look elsewhere than it does.
    match &sandbox {
        Some(sandbox) => set.insert(sandbox::NAME.into(), sandbox.dir().into()),
        None => set.remove(sandbox::NAME),
    };
    // The usual place has all sessions of the person. Who wants those names it.
    const TRANSCRIPTS: &str = "PEFLEET_TRANSCRIPT_ROOT";
    if let Some(sandbox) = &sandbox
        && set.get(TRANSCRIPTS).is_none_or(|dir| dir.is_empty())
    {
        set.insert(TRANSCRIPTS.into(), sandbox.transcripts().into());
    }
    const CODEX: &str = "PEFLEET_CODEX_HOME";
    if let Some(sandbox) = &sandbox
        && set.get(CODEX).is_none_or(|dir| dir.is_empty())
    {
        set.insert(CODEX.into(), sandbox.dir().join("codex").into());
    }
    let mut environment = match env {
        Some(env) => differences(&given.environment, &env),
        // Like the shell: what was exported stays so, with the new value.
        None => [("PEFLEET_HOME", home), ("PEFLEET_DIR", dir)]
            .into_iter()
            .filter(|(name, _)| given.environment.contains_key(OsStr::new(name)))
            .map(|(name, path)| (name.into(), Some(path.into())))
            .collect(),
    };
    if moved {
        environment.push(("PWD".into(), Some(place.cwd.clone().into())));
    }
    // `stop` goes on without them if the directory is part of the repository. Nothing in there may be used then.
    let (project, values) = if refused.is_some() {
        Default::default()
    } else {
        let command = given.arguments.first().and_then(|word| word.to_str());
        let kept = files::go_with_daemon(command).then_some(kept);
        // Called from elsewhere, what is there says nothing about the sandbox.
        let is_inside = |sandbox: &Sandbox| sandbox.holds(&place.cwd);
        if sandbox.as_ref().is_none_or(is_inside) {
            project_files(&set, &place.cwd, kept)
        } else {
            Default::default()
        }
    };
    let mut settings =
        Settings::with_project(place.cwd.clone(), set, project, values).map_err(Stop::Failure)?;
    if let Some(sandbox) = sandbox {
        settings.stay_in(sandbox).map_err(Stop::Failure)?;
    }
    // The configuration can itself change PEFLEET_HOME.
    settings.expected_home = expected;
    settings.check_home().map_err(Stop::Failure)?;
    settings.executable = lasting(&given.executable, &given.dir);
    // A daemon lives on, and so may what it starts. A person who answers a notification is not the agent that has
    // started the daemon. The settings keep what was given, for this command itself.
    let sessions = settings
        .harnesses()
        .iter()
        .filter_map(|harness| harness.session_variable())
        .collect::<Vec<_>>();
    let sessions = sessions
        .into_iter()
        .filter(|name| given.environment.contains_key(OsStr::new(name)));
    environment.extend(sessions.map(|name| (name.into(), None)));
    let other = place.other(&settings.home);
    let brought = other.as_ref().map(|it| place.tracked(it));
    let brought = brought.transpose().map_err(Stop::Failure)?.flatten();
    let tell = if brought.is_some() {
        Place::note_tracked
    } else {
        Place::note
    };
    let note = other.as_ref().map(|it| tell(&settings.home, it));
    if let Some(other) = other.filter(|_| brought.is_none())
        && !settings.queue.is_file()
    {
        return Err(Stop::Failure(place.refusal(&settings.home, &other)));
    }
    settings.project_name = place.project();
    settings.session = place.session();
    settings.here.clone_from(&place.here);
    settings.linked.clone_from(&place.linked);
    settings.given_home.clone_from(&place.given);
    settings.place = Some(place);
    settings.given = Some(given.clone());
    Ok(Loaded {
        settings,
        environment,
        note,
    })
}

/// `stop` uses nothing in the directory except for the two files that say which process is the daemon. But they must
/// not be tracked, or the repository could choose which process ends: also the lock can be a link to another file.
fn can_stop(given: &Given, place: &Place) -> bool {
    let stop = given.arguments.first().is_some_and(|word| word == "stop");
    let files = [files::pid_file(&place.home), files::lock_file(&place.home)];
    let is_own = |file: &PathBuf| matches!(place.tracked(file), Ok(None));
    stop && files.iter().all(is_own)
}

/// The settings of the shipped checks that a project may choose: those that this executable came with, also while a
/// daemon of another version runs
fn shipped_names(set: &BTreeMap<String, OsString>, cwd: &Path) -> BTreeSet<String> {
    let dir = set.get("PEFLEET_DIR").map(|dir| cwd.join(dir));
    dir.map_or_else(BTreeSet::new, |dir| project::names_of_checks(&dir))
}

/// The files of the project that this process has to use, and what they set. If they cannot be used, that is no
/// failure here, because the command that repairs it needs the settings too.
fn project_files(
    set: &BTreeMap<String, OsString>,
    cwd: &Path,
    kept: Option<Kept>,
) -> (InUse, project::Values) {
    let given = |name: &str| set.get(name).filter(|value| !value.is_empty());
    let mut project = InUse {
        on: given(PROJECT).is_none_or(|value| value == "1"),
        ..InUse::default()
    };
    if !project.on {
        return (project, project::Values::new());
    }
    let home = cwd.join(given("PEFLEET_HOME").map(PathBuf::from).unwrap_or_default());
    let kept = kept.and_then(|kept| kept(&home));
    let found = project::in_use(&home, kept.as_deref());
    let read = found.and_then(|(dir, repo)| {
        let names = shipped_names(set, cwd);
        let values = dir.as_ref().map(|dir| project::settings(dir, &names));
        let values = values.transpose().map_err(|wrong| wrong.join("\n"))?;
        Ok((dir, repo, values.unwrap_or_default()))
    });
    match read {
        Ok((dir, repo, values)) => {
            project.dir = dir;
            project.repo = repo;
            (project, values)
        }
        Err(why) => {
            project.broken = Some(why);
            (project, project::Values::new())
        }
    }
}

struct Printed {
    set: BTreeMap<String, OsString>,
    env: Environment,
}

fn run_conf(
    given: &Given,
    conf: &Path,
    cwd: &Path,
    home: &Path,
    dir: &Path,
) -> Result<Printed, Stop> {
    let failed =
        |error: io::Error| Stop::Failure(format!("cannot read {}: {error}", conf.display()));
    let mut out = scratch_file(home)?;
    before_fork();
    let status = Command::new("bash")
        .args(["-c", LOADER])
        .arg(&given.executable)
        .args([home, dir])
        .args(&given.arguments)
        .env_clear()
        .envs(&given.environment)
        .env("PWD", cwd)
        .current_dir(cwd)
        .stdin(Stdio::inherit())
        .stdout(out.try_clone().map_err(failed)?)
        .status()
        .map_err(failed)?;
    let mut bytes = Vec::new();
    out.rewind().map_err(failed)?;
    out.read_to_end(&mut bytes).map_err(failed)?;
    parse(&bytes).ok_or_else(|| {
        let signal = || 128 + status.signal().unwrap_or(0);
        match status.code().unwrap_or_else(signal) {
            // So ends `bash -c` at a variable that is not set. In a script, the same is a 1.
            127 => Stop::Exit(1),
            code => Stop::Exit(code),
        }
    })
}

/// A file without a name. With a pipe, a process that `pefleet.conf` leaves in the background could hold
/// the other end, and pefleet would wait for that process.
fn scratch_file(home: &Path) -> Result<File, Stop> {
    let temporary = temp_dir();
    let file = scratch_file_in(&temporary).or_else(|_| scratch_file_in(home));
    file.map_err(|error| Stop::Failure(format!("cannot create a temporary file: {error}")))
}

fn scratch_file_in(dir: &Path) -> io::Result<File> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    loop {
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("pefleet.{}.{n}.conf", process::id()));
        let mut options = OpenOptions::new();
        options.read(true).write(true).create_new(true).mode(0o600);
        match options.open(&path) {
            Ok(file) => {
                fs::remove_file(&path)?;
                return Ok(file);
            }
            // Another process with the same number has left it behind.
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
}

/// What [`LOADER`] prints. `None` if it did not get to the end.
fn parse(bytes: &[u8]) -> Option<Printed> {
    let records = bytes.strip_suffix(b"end\0")?;
    let mut printed = Printed {
        set: BTreeMap::new(),
        env: Environment::new(),
    };
    for record in records.split(|byte| *byte == 0) {
        let Some((kind, variable)) = record.split_at_checked(4) else {
            continue; // after the last one
        };
        let at = variable.iter().position(|byte| *byte == b'=')?;
        let name = OsStr::from_bytes(&variable[..at]);
        let value = OsString::from_vec(variable[at + 1..].to_vec());
        if kind == b"set " {
            printed.set.insert(name.to_str()?.into(), value);
        } else {
            printed.env.insert(name.into(), value);
        }
    }
    Some(printed)
}

fn differences(before: &Environment, after: &Environment) -> Vec<(OsString, Option<OsString>)> {
    // The shell sets these for itself. And it does not pass on what cannot be the name of a variable.
    let own = |name: &OsStr| {
        ["_", "_pefleet_", "SHLVL", "PWD", "OLDPWD", sandbox::NAME]
            .iter()
            .any(|own| name == *own)
    };
    let changed = after
        .iter()
        .filter(|(name, value)| !own(name) && before.get(*name) != Some(value))
        .map(|(name, value)| (name.clone(), Some(value.clone())));
    let gone = before
        .keys()
        .filter(|name| !own(name) && !after.contains_key(*name) && is_variable(name))
        .map(|name| (name.clone(), None));
    changed.chain(gone).collect()
}

fn is_variable(name: &OsStr) -> bool {
    let bytes = name.as_bytes();
    let word = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'_';
    !bytes.is_empty() && !bytes[0].is_ascii_digit() && bytes.iter().all(word)
}

/// What prepares a new worktree, if the goal says nothing about it
pub enum Setup {
    None,
    /// A shell command
    Person(String),
    /// A program
    Project(PathBuf),
}

pub type Terminals = fn(&Settings, &str) -> Option<Box<dyn Terminal>>;

/// A queue that a process looks at which was called for another one
#[derive(Clone, Debug)]
struct Elsewhere {
    caller_names_home: bool,
}

#[derive(Clone, Debug)]
pub struct Settings {
    /// `PEFLEET_HOME`
    pub home: PathBuf,
    /// Set only while a view or a command on its behalf is bound to one queue.
    pub(crate) expected_home: Option<String>,
    /// `PEFLEET_DIR`, where the files are that come with pefleet
    pub dir: PathBuf,
    /// pefleet itself, for programs that have to call it
    pub executable: PathBuf,
    /// The directory in which pefleet works: the main checkout of the repository. Outside of one, or with
    /// `PEFLEET_HOME`, it is the one in which pefleet was started.
    pub cwd: PathBuf,
    /// The directory in which pefleet was started. Paths that a person types start there.
    pub here: PathBuf,
    /// The top of the linked worktree that this is in, if `cwd` is its main checkout
    linked: Option<PathBuf>,
    /// `PEFLEET_HOME` from the environment, absolute
    given_home: Option<PathBuf>,
    /// What nothing of pefleet's may leave, if somebody only tries it
    sandbox: Option<Sandbox>,
    /// Has somebody chosen the terminal? Otherwise it is the default.
    pub is_terminal_named: bool,
    /// Is this process about several queues, and this one not that of its own directory?
    elsewhere: Option<Elsewhere>,
    /// What this process was started with, before `pefleet.conf`. `None` if the settings were not loaded from that
    pub given: Option<Given>,
    /// Where the queue was found. `None` only in tests
    pub place: Option<Place>,
    /// Why this process must not use the directory of the queue any more, once that is so. See [`crate::own`].
    pub refusal: OnceLock<String>,
    /// What a person calls the project of this queue
    project_name: String,
    /// What comes after `pefleet: ` in the name of the session about this queue
    session: String,
    /// What it brings for everybody who works on it
    pub project: InUse,
    /// The settings that the person has given, also with an empty value
    own: BTreeSet<String>,
    names_of_checks: BTreeSet<String>,
    pub queue: PathBuf,
    pub log: PathBuf,
    pub verdicts: PathBuf,
    /// The terminal for goals that name none, and for notifications
    pub backend: String,
    pub kernel: Config,
    /// Where goals start from that say nothing else
    pub base: String,
    pub require_commit: bool,
    /// Zero means no limit, here and for extensions.
    pub setup_limit: Duration,
    pub extension_limit: Duration,
    /// How long git may take for an answer that a round waits for. Only tests want another one.
    pub git_limit: Duration,
    /// Only for questions asked in the background on behalf of a view.
    pub(crate) git_calls: Option<std::sync::Arc<Calls>>,
    /// How long it may take to create a worktree, and to remove one. Only tests want another one.
    pub worktree_limit: Duration,
    pub tick: Duration,
    pub wait_human: bool,
    /// Do rounds clean up after goals that are over?
    pub tidy: bool,
    /// The extension that asks the tracker about issues. Without one, there are no issues for pefleet.
    pub tracker: String,
    /// The IDs of the people whose issues count, and who can accept those of others
    pub tracker_people: Vec<String>,
    /// The extension that says what an issue lacks when a goal is made from it. `None` if nobody is to look
    pub issue_check: Option<String>,
    /// The extension that says who has the next move at the gates. Without one, nobody asks.
    pub follow: String,
    /// Set when pefleet is told to end. `None` if nobody listens to signals
    pub stop: Option<&'static AtomicBool>,
    /// How to get a terminal by its name. Only tests want another one.
    pub terminals: Terminals,
    /// Who knows how much room there is. Only tests want another one.
    pub disk: &'static dyn Disk,
    merge_after: bool,
    transcripts: Option<PathBuf>,
    /// Where the other agent keeps the records of its sessions, `None` if they must not be read
    rollouts: Option<PathBuf>,
    transcript_tail: usize,
    values: BTreeMap<String, OsString>,
}

/// Private argument for a command that must resolve its own settings again.
/// Passing PEFLEET_HOME instead would bypass the check for tracked files.
pub const EXPECT_HOME: &str = "--expect-inbox-home";

const HOME_CHANGED: &str = "The queue has changed. Reopen the inbox.";

fn home_id(real: &Path) -> Result<String, String> {
    let meta = real.metadata().map_err(|_| HOME_CHANGED)?;
    let name = real
        .to_str()
        .ok_or_else(|| format!("{} is not UTF-8", real.display()))?;
    Ok(format!("{}:{}:{name}", meta.dev(), meta.ino()))
}

fn check_home(path: &Path, expected: Option<&str>) -> Result<(), String> {
    if let Some(expected) = expected
        && home_id(&path.canonicalize().map_err(|_| HOME_CHANGED)?)? != expected
    {
        return Err(HOME_CHANGED.into());
    }
    Ok(())
}

impl Settings {
    pub(crate) fn keep_home(&mut self, canonical: &Path) -> Result<(), String> {
        self.expected_home = Some(home_id(canonical)?);
        Ok(())
    }

    pub(crate) fn check_home(&self) -> Result<(), String> {
        if self.expected_home.is_none() {
            return Ok(());
        }
        check_home(&self.cwd.join(&self.home), self.expected_home.as_deref())
    }

    /// `set` has the variables of the shell. An empty one counts as unset.
    pub fn from_values(cwd: PathBuf, set: BTreeMap<String, OsString>) -> Result<Settings, String> {
        Settings::with_project(cwd, set, InUse::default(), project::Values::new())
    }

    /// The values of the project come between those of the person and the defaults. An empty one of the person still
    /// wins, and leads to the default.
    fn with_project(
        cwd: PathBuf,
        mut set: BTreeMap<String, OsString>,
        project: InUse,
        of_project: project::Values,
    ) -> Result<Settings, String> {
        let own = set.keys().cloned().collect();
        let names_of_checks = shipped_names(&set, &cwd);
        for (name, value) in of_project {
            set.entry(name).or_insert(value);
        }
        let given = |name: &str| set.get(name).filter(|value| !value.is_empty()).cloned();
        let home = PathBuf::from(given("PEFLEET_HOME").unwrap_or_else(|| ".pefleet".into()));
        let claude = given("CLAUDE_CONFIG_DIR").map(PathBuf::from);
        let claude = claude
            .unwrap_or_else(|| PathBuf::from(given("HOME").unwrap_or_default()).join(".claude"));
        let codex = given("CODEX_HOME").map(PathBuf::from);
        let codex = codex
            .unwrap_or_else(|| PathBuf::from(given("HOME").unwrap_or_default()).join(".codex"));

        // An extension gets all of them, so the defaults are part of it.
        let mut values: BTreeMap<String, OsString> = set
            .iter()
            .filter(|(name, _)| name.starts_with("PEFLEET_") && is_variable(name.as_ref()))
            .filter(|(name, _)| *name != "PEFLEET_SNAPSHOT")
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        let mut default = |name: &str, value: OsString| {
            if given(name).is_none() {
                values.insert(name.into(), value);
            }
        };
        let of_terminals = KINDS.iter().flat_map(|kind| kind.settings);
        for (name, value) in DEFAULTS.iter().chain(of_terminals) {
            default(name, value.into());
        }
        default("PEFLEET_QUEUE", home.join("queue.json").into());
        default("PEFLEET_LOG", home.join("pefleet.log").into());
        default("PEFLEET_VERDICT_DIR", home.join("verdicts").into());
        default("PEFLEET_TRANSCRIPT_ROOT", claude.join("projects").into());
        default("PEFLEET_CODEX_HOME", codex.into());

        let read = Values(&values);
        let backend = read.text("PEFLEET_BACKEND");
        if terminals::find(&backend).is_none() {
            let all = terminals::names(" ");
            return Err(format!(
                "invalid PEFLEET_BACKEND: {backend} (use one of: {all})"
            ));
        }
        let settings = Settings {
            executable: "pefleet".into(),
            dir: read.path("PEFLEET_DIR"),
            // Absolute, because messages name it, and the person may be in another directory.
            queue: cwd.join(read.path("PEFLEET_QUEUE")),
            log: cwd.join(read.path("PEFLEET_LOG")),
            here: cwd.clone(),
            linked: None,
            given_home: None,
            expected_home: None,
            sandbox: None,
            is_terminal_named: given("PEFLEET_BACKEND").is_some(),
            elsewhere: None,
            given: None,
            place: None,
            refusal: OnceLock::new(),
            project_name: place::project_in(&cwd),
            session: place::project_in(&cwd),
            project,
            own,
            names_of_checks,
            cwd,
            verdicts: read.path("PEFLEET_VERDICT_DIR"),
            backend,
            kernel: Config {
                agent: agent_of(
                    &read.text("PEFLEET_AGENT_KIND"),
                    &read.text("PEFLEET_AGENT_ARGS"),
                ),
                agent_kind: read.text("PEFLEET_AGENT_KIND"),
                max_parallel: read.count("PEFLEET_MAX_PARALLEL")?,
                places: read.places("PEFLEET_PLACES")?,
                park_holds: read.on("PEFLEET_PARK_HOLDS"),
                timeout_min: read.number("PEFLEET_TIMEOUT_MIN")?,
                idle_grace_secs: read.number("PEFLEET_IDLE_GRACE_SECS")?,
                stall_secs: read.number("PEFLEET_STALL_SECS")?,
                command_wait: read.on("PEFLEET_COMMAND_WAIT"),
                dialog_secs: read.number("PEFLEET_DIALOG_SECS")?,
                stall_command_secs: read.number("PEFLEET_STALL_COMMAND_SECS")?,
                worktree: read.on("PEFLEET_WORKTREE"),
                branch_prefix: read.text("PEFLEET_BRANCH_PREFIX"),
                watch_secs: read.number("PEFLEET_WATCH_SECS")?,
                max_errands: read.count("PEFLEET_MAX_ERRANDS")?,
                errand_new_worker: read.on("PEFLEET_ERRAND_NEW_WORKER"),
                verify_secs: read.number("PEFLEET_VERIFY_SECS")?,
                approve_if: read.on("PEFLEET_APPROVE_IF"),
                min_free: read.count::<u64>("PEFLEET_MIN_FREE_GB")?.saturating_mul(GB),
                goal_state: files::goal_state_pattern(&home),
                follows: !read.text("PEFLEET_FOLLOW").is_empty(),
                follow_source: read.text("PEFLEET_FOLLOW"),
                follow_approves: read.on("PEFLEET_FOLLOW_APPROVES"),
                needs_review: read.on("PEFLEET_NEEDS_REVIEW"),
            },
            base: read.text(project::BASE),
            require_commit: read.on("PEFLEET_REQUIRE_COMMIT"),
            setup_limit: Duration::from_secs(read.count("PEFLEET_SETUP_TIMEOUT_SECS")?),
            extension_limit: Duration::from_secs(read.count("PEFLEET_EXTENSION_TIMEOUT_SECS")?),
            git_limit: git::LIMIT,
            git_calls: None,
            worktree_limit: worktree::LIMIT,
            tick: read.seconds("PEFLEET_TICK_SECS")?,
            wait_human: read.on("PEFLEET_WAIT_HUMAN"),
            tidy: read.on("PEFLEET_TIDY"),
            tracker: read.text("PEFLEET_TRACKER"),
            tracker_people: {
                let people = read.text("PEFLEET_TRACKER_PEOPLE");
                people.split_whitespace().map(String::from).collect()
            },
            // Empty leads to the default, as for all settings.
            issue_check: Some(read.text("PEFLEET_ISSUE_CHECK")).filter(|name| name != "0"),
            follow: read.text("PEFLEET_FOLLOW"),
            stop: None,
            terminals: Settings::real_terminal,
            disk: &FileSystems,
            merge_after: read.on("PEFLEET_MERGE_AFTER"),
            transcripts: read
                .on("PEFLEET_TRANSCRIPT")
                .then(|| read.path("PEFLEET_TRANSCRIPT_ROOT")),
            rollouts: read
                .on("PEFLEET_TRANSCRIPT")
                .then(|| read.path("PEFLEET_CODEX_HOME").join("sessions")),
            transcript_tail: read.count("PEFLEET_TRANSCRIPT_TAIL")?,
            home,
            values,
        };
        // A wrong setting of a terminal is refused at once, also if nobody uses that terminal yet.
        for kind in KINDS {
            settings.build(kind)?;
        }
        Ok(settings)
    }

    /// Keep everything of pefleet's in the sandbox. Fails if a setting leads out of it, also one from `pefleet.conf`.
    fn stay_in(&mut self, sandbox: Sandbox) -> Result<(), String> {
        let read = Values(&self.values);
        for name in [
            "PEFLEET_HOME",
            "PEFLEET_QUEUE",
            "PEFLEET_LOG",
            "PEFLEET_VERDICT_DIR",
            "PEFLEET_WORKTREE_ROOT",
        ] {
            let path = read.path(name);
            if !path.as_os_str().is_empty() {
                sandbox.need(name, &self.cwd.join(path))?;
            }
        }
        Sandbox::need_own_queue(&self.home, &self.queue)?;
        sandbox.need("inbox actions", &self.home.join("inbox-actions"))?;
        self.sandbox = Some(sandbox);
        Ok(())
    }

    pub fn sandbox(&self) -> Option<&Sandbox> {
        self.sandbox.as_ref()
    }

    /// Fails if a goal in this repository would leave the sandbox: pefleet makes branches there, and worktrees beside it.
    pub fn need_repository_inside(&self, git: &Program, dir: &Path) -> Result<(), String> {
        let Some(sandbox) = self.sandbox.as_ref().filter(|_| self.kernel.worktree) else {
            return Ok(());
        };
        // Without one, there is nothing to leave, and whoever needs it says so.
        let Some(main) = (Repo { git, dir }).main_checkout() else {
            return match git.was_silent() {
                true => Err(format!("git does not answer in {}", dir.display())),
                false => Ok(()),
            };
        };
        let root = self.worktrees().root_of(&main);
        let inside = sandbox.need("the repository of the goal", &main);
        let inside = inside
            .and_then(|()| sandbox.need("the directory for its worktrees", &self.cwd.join(&root)));
        inside.map_err(|why| format!("{why}. {CLONE}"))
    }

    /// A command that a person can copy from a message. Without `PEFLEET_HOME`, it finds the same queue from
    /// everywhere in the repository.
    pub fn command(&self, words: &str) -> String {
        match &self.given_home {
            _ if self.elsewhere.is_some() => format!("{} {words}", self.call()),
            Some(_) => format!("{}pefleet {words}", self.place_in_words()),
            None => format!("pefleet {words}"),
        }
    }

    /// The variables before a command that say where the queue is, if it needs any
    fn place_in_words(&self) -> String {
        let mut words = String::new();
        let mut home = self.given_home.as_deref();
        if let Some(sandbox) = &self.sandbox {
            words = format!("{}={} ", sandbox::NAME, quoted(sandbox.dir()));
            home = home.filter(|home| *home != sandbox.home());
        }
        if let Some(home) = home {
            words += &format!("PEFLEET_HOME={} ", quoted(home));
        }
        words
    }

    /// How to call pefleet for this queue where this process was called, with the same environment
    pub fn call(&self) -> String {
        self.call_with("pefleet")
    }

    /// The operator may listen and acknowledge in different shells.
    pub(crate) fn queue_command(&self, words: &str) -> String {
        let executable = quoted(&self.executable);
        if self.elsewhere.is_some() {
            format!("{} {words}", self.call_with(&executable))
        } else {
            format!("{}{executable} {words}", self.place_in_words())
        }
    }

    fn call_with(&self, executable: &str) -> String {
        let Some(elsewhere) = &self.elsewhere else {
            return executable.into();
        };
        let place = self.place_in_words();
        // It would lead to the queue of the caller.
        let without = elsewhere.caller_names_home && !place.contains("PEFLEET_HOME=");
        let env = if without { "env -u PEFLEET_HOME " } else { "" };
        format!("cd {} && {env}{place}{executable}", quoted(&self.cwd))
    }

    /// What somebody finds who calls `pefleet`. Workers can have the same directories in another order, because the
    /// terminal and the files of their shell have a say in it. So another one counts wherever it is. What only they have
    /// in their `PATH`, nobody can know here.
    pub fn by_name(&self) -> ByName {
        let mut found = Program::new("pefleet").all().peekable();
        if found.peek().is_none() {
            return ByName::Nothing;
        }
        let another = found.find(|path| !is_same(path, &self.executable));
        another.map_or(ByName::This, ByName::Another)
    }

    /// `PEFLEET_HOME` as it was given, absolute
    pub fn given_home(&self) -> Option<&Path> {
        self.given_home.as_deref()
    }

    /// From now on, these are used in a process that was called for another queue.
    pub fn look_from(&mut self, caller: &Given) {
        self.elsewhere = Some(Elsewhere {
            caller_names_home: caller.variable("PEFLEET_HOME").is_some(),
        });
        // `pefleet.conf` may have set relative ones.
        self.home = self.cwd.join(&self.home);
        self.verdicts = self.cwd.join(&self.verdicts);
        self.kernel.goal_state = files::goal_state_pattern(&self.home);
        self.transcripts = self.transcripts.take().map(|dir| self.cwd.join(dir));
        self.rollouts = self.rollouts.take().map(|dir| self.cwd.join(dir));
    }

    /// What a person calls the project of this queue
    pub fn project_name(&self) -> &str {
        &self.project_name
    }

    /// The name of the session in which a person talks to an agent about this queue
    pub fn session_name(&self) -> String {
        let name = Values(&self.values).text("PEFLEET_ORCHESTRATE_NAME");
        if name.is_empty() {
            return format!("pefleet: {}", self.session);
        }
        name
    }

    /// The language in which the person wants to read cards, in their own words. Empty if they have not said it
    pub fn card_language(&self) -> String {
        Values(&self.values).text("PEFLEET_CARD_LANGUAGE")
    }

    /// The extension that looks at the text of a card before it is stored. Empty if there is none
    pub fn card_check(&self) -> String {
        Values(&self.values).text("PEFLEET_CARD_CHECK")
    }

    /// Absolute path of the one diagnostic test allowed from inbox.
    pub fn inbox_test(&self) -> String {
        Values(&self.values).text("PEFLEET_INBOX_TEST")
    }

    /// The extension that opens the review tool of the person. Empty if there is none
    pub fn review_tool(&self) -> String {
        Values(&self.values).text("PEFLEET_REVIEW_TOOL")
    }

    /// The directory for a goal, from what a person has typed. A goal means the same wherever it is added, so a
    /// path inside a linked worktree stands for the one in the main checkout. Otherwise the goal would start from
    /// what that worktree has checked out, and lose its directory with it. But if workers get no worktree, they
    /// work in this very directory.
    ///
    /// In a sandbox, it has to be in there.
    pub fn goal_dir(&self, typed: &str) -> Result<PathBuf, String> {
        let dir = self.goal_dir_anywhere(typed)?;
        if let Some(sandbox) = &self.sandbox {
            let inside = sandbox.need("the directory of the goal", &dir);
            inside.map_err(|why| format!("{why}. {CLONE}"))?;
        }
        Ok(dir)
    }

    fn goal_dir_anywhere(&self, typed: &str) -> Result<PathBuf, String> {
        if typed.is_empty() {
            return Ok(self.cwd.clone());
        }
        if Path::new(typed).is_absolute() {
            return Ok(typed.into());
        }
        let dir = logical(&self.here.join(typed));
        let linked = self.linked.as_ref().filter(|_| self.kernel.worktree);
        let Some(inside) = linked.and_then(|linked| dir.strip_prefix(linked).ok()) else {
            return Ok(dir);
        };
        // Joining nothing would add a slash.
        let in_main = logical(&self.cwd.join(inside));
        if !in_main.is_dir() {
            let inside = inside.display();
            return Err(format!("there is no {inside} in the main checkout"));
        }
        Ok(in_main)
    }

    /// Has the person given this setting?
    pub fn is_own(&self, name: &str) -> bool {
        self.own.contains(name)
    }

    /// Has `pefleet.conf` given this setting a value that was not there before?
    pub fn is_set_by_conf(&self, name: &str) -> bool {
        let before = self.given.as_ref();
        let before = before.and_then(|given| given.environment.get(OsStr::new(name)));
        self.is_own(name) && self.values.get(name) != before
    }

    /// Is it one that has a default here or in a terminal?
    pub fn is_known(name: &str) -> bool {
        let of_terminals = KINDS.iter().flat_map(|kind| kind.settings);
        let mut known = DEFAULTS.iter().chain(of_terminals);
        known.any(|(known, _)| *known == name)
    }

    pub fn setup(&self) -> Setup {
        if self.is_own(SETUP) {
            let command = Values(&self.values).text(SETUP);
            return if command.is_empty() {
                Setup::None
            } else {
                Setup::Person(command)
            };
        }
        let program = self
            .project
            .dir
            .as_ref()
            .map(|dir| dir.join(project::SETUP));
        let program = program.filter(|program| program.is_file());
        program.map_or(Setup::None, Setup::Project)
    }

    /// What the files of a project may set, and do
    pub fn values_of_project(&self, dir: &Path) -> Result<project::Values, Vec<String>> {
        project::settings(dir, &self.names_of_checks)
    }

    /// The same from the content of the file. What cannot be read sets nothing.
    pub fn values_in(&self, content: &[u8]) -> project::Values {
        project::read_settings(content, &self.names_of_checks).unwrap_or_default()
    }

    pub fn names_of_project(&self, dir: &Path) -> Vec<String> {
        let values = self.values_of_project(dir).unwrap_or_default();
        values.into_keys().collect()
    }

    /// The branch on which the files of the project count. An allowed version may name another one than that in which
    /// it was found, and a daemon may still go by an earlier version.
    pub fn base_of_project(&self, allowed: Option<&Allowed>) -> String {
        if self.is_own(project::BASE) {
            return self.base.clone();
        }
        let Some(allowed) = allowed else {
            return HEAD.into();
        };
        let dir = allowed.copy(&self.home).ok().flatten();
        let Some(Ok(mut values)) = dir.map(|dir| self.values_of_project(&dir)) else {
            return allowed.reference.clone();
        };
        let base = values.remove(project::BASE);
        base.map_or(HEAD.into(), |base| base.to_string_lossy().into_owned())
    }

    /// How the files of the project that the person has allowed compare with those in the repository
    pub fn standing(&self) -> Standing {
        if !self.project.on {
            return Standing::None;
        }
        let allowed = match Allowed::read(&self.home) {
            Ok(allowed) => allowed,
            Err(why) => return Standing::Unknown(why),
        };
        let base = self.base_of_project(allowed.as_ref());
        let mut git = self.git_for_project();
        // Commands ask this every time, so it must not wait for a server if the clone is a partial one.
        git.env.push(("GIT_NO_LAZY_FETCH".into(), Some("1".into())));
        // Rounds ask it too. Before there is a home, only commands do, and there is no place for the answers.
        if self.home.is_dir() {
            git = git.within(self.git_limit, &self.home);
        }
        let repo = Repo {
            git: &git,
            dir: &self.cwd,
        };
        match project::standing(repo, &base, allowed.as_ref()) {
            // Without worktrees, nobody needs to know that there are patterns for them.
            Standing::New(found) if found.dir.is_none() && !self.kernel.worktree => Standing::None,
            standing => standing,
        }
    }

    /// The repository of the project is the one in which pefleet works, whatever a hook says about another one.
    pub fn git_for_project(&self) -> Program {
        let mut git = self.git();
        let gone = ABOUT_ANOTHER.iter().map(|name| (name.into(), None));
        git.env.extend(gone);
        git.env.push(("LC_ALL".into(), Some("C".into())));
        git
    }

    /// Take the files that come with pefleet from what a daemon keeps, and with them those of the project.
    pub fn use_shipped(&mut self, dir: PathBuf) {
        if self.project.on {
            self.project.dir = project::kept(&dir);
            self.project.repo = project::kept_repo(&dir);
        }
        self.values.insert("PEFLEET_DIR".into(), dir.clone().into());
        self.dir = dir;
    }

    /// Every `PEFLEET_*`, also those that only the user knows
    pub fn values(&self) -> &BTreeMap<String, OsString> {
        &self.values
    }

    fn program(&self, name: &str) -> Program {
        Program::new(self.values.get(name).cloned().unwrap_or_default())
    }

    pub fn git(&self) -> Program {
        let mut git = Program::new("git");
        if let Some(sandbox) = &self.sandbox {
            let before = std::env::var_os("GIT_CEILING_DIRECTORIES");
            let (name, value) = sandbox.for_git(before.as_deref());
            git.env.push((name, Some(value)));
        }
        git
    }

    pub fn store(&self) -> Store {
        let refuses = self.sandbox.clone().map(|sandbox| {
            let cwd = self.cwd.clone();
            Box::new(move |queue: &Value| sandbox.need_goals(queue, &cwd)) as Refuses
        });
        Store {
            path: self.queue.clone(),
            refuses,
        }
    }

    /// For questions that a round waits for
    pub fn git_for_questions(&self) -> Program {
        self.git()
            .within(self.git_limit, &self.home)
            .during(self.git_calls.clone())
    }

    pub fn ps(&self) -> Program {
        self.program("PEFLEET_PS")
    }

    /// Does this process have to end? It has been told to, or the directory of the queue is not the person's own any
    /// more.
    pub fn stopped(&self) -> bool {
        self.refusal.get().is_some() || self.stop.is_some_and(|stop| stop.load(Ordering::Relaxed))
    }

    /// Where the workers report, each in a directory under the ID of its goal
    pub fn workers(&self) -> PathBuf {
        self.home.join("workers")
    }

    /// `None` if there is no such terminal. A person can write anything into the queue.
    pub fn terminal(&self, backend: &str) -> Option<Box<dyn Terminal>> {
        (self.terminals)(self, backend)
    }

    /// Every terminal that pefleet knows, for what does not depend on where the workers run
    pub fn all_terminals(&self) -> Vec<Box<dyn Terminal>> {
        let known = KINDS.iter();
        known.filter_map(|kind| self.terminal(kind.name)).collect()
    }

    pub fn real_terminal(&self, backend: &str) -> Option<Box<dyn Terminal>> {
        let built = self.build(terminals::find(backend)?);
        // "There is no such terminal" would be the wrong answer, because then a worker counts as gone.
        Some(built.expect("the settings were checked when they were loaded"))
    }

    /// This reads the environment each time, because what `pefleet.conf` exports comes into it after the settings are
    /// loaded.
    fn build(&self, kind: &Kind) -> Result<Box<dyn Terminal>, String> {
        (kind.build)(&Needs {
            values: Values(&self.values),
            environment: &std::env::vars_os().collect(),
            home: &self.home,
            cwd: &self.cwd,
            workers: &self.workers(),
            executable: &self.executable,
            stop: self.stop,
        })
    }

    /// How long a terminal may take, and the user's own command for notifications
    pub fn limits(&self) -> Limits {
        Limits::new(self.home.clone())
    }

    /// Only orchestrate needs a valid choice. A typo must not stop other commands.
    pub fn for_person(&self) -> Result<Box<dyn PersonalAgent>, String> {
        let kind = Values(&self.values).text("PEFLEET_ORCHESTRATE_KIND");
        match kind.as_str() {
            "claude" => Ok(Box::new(self.claude())),
            "codex" => Ok(Box::new(self.codex(kind, String::new()))),
            _ => Err(format!(
                "invalid PEFLEET_ORCHESTRATE_KIND: {kind} (choose claude or codex)"
            )),
        }
    }

    /// A manually started session can differ from the configured one. Nested sessions
    /// can carry both identities, so give conditional instructions in that case.
    pub fn skills_update(&self) -> String {
        let variable = |name: &str| {
            self.given
                .as_ref()?
                .variable(name)?
                .to_str()
                .map(String::from)
        };
        let claude = self.claude();
        let codex = self.codex("codex".into(), String::new());
        match (claude.asker(&variable), codex.asker(&variable)) {
            (Some(_), Some(_)) => format!(
                "follow only the instructions for this session. In Claude Code, {}. In Codex CLI, {}",
                claude.skills_update(),
                codex.skills_update()
            ),
            (Some(_), None) => claude.skills_update().into(),
            (None, Some(_)) => codex.skills_update().into(),
            (None, None) => self
                .for_person()
                .map_or("see the skill instructions in docs/OPERATING.md", |agent| {
                    agent.skills_update()
                })
                .into(),
        }
    }

    fn codex(&self, kind: String, args: String) -> Codex {
        Codex {
            kind,
            args,
            sessions: self.rollouts.clone(),
            tail: self.transcript_tail,
        }
    }

    pub fn claude(&self) -> ClaudeCode {
        let text = |name| Values(&self.values).text(name);
        ClaudeCode {
            program: self.program("PEFLEET_CLAUDE"),
            list_limit: Duration::from_secs(10),
            scratch: self.home.clone(),
            kind: text("PEFLEET_AGENT_KIND"),
            args: text("PEFLEET_AGENT_ARGS"),
            projects: self.transcripts.clone(),
            tail: self.transcript_tail,
        }
    }

    /// The kind of agent that a goal without its own gets
    pub fn agent_kind(&self) -> String {
        Values(&self.values).text("PEFLEET_AGENT_KIND")
    }

    /// The agent of this kind. This is the only place that knows agents by their names. The arguments of the setting go
    /// only to agents of the kind of the setting, because another agent would not understand them.
    pub fn harness_of(&self, kind: &str) -> Box<dyn Harness> {
        // A known agent is the same by the name of its program, also in a path.
        let known = |kind: &str| [ClaudeCode::is_kind(kind), Codex::is_kind(kind)];
        let setting = self.agent_kind();
        let same =
            kind == setting || (known(kind) == known(&setting) && known(kind).contains(&true));
        let args = match same {
            true => Values(&self.values).text("PEFLEET_AGENT_ARGS"),
            false => String::new(),
        };
        if ClaudeCode::is_kind(kind) {
            return Box::new(ClaudeCode {
                kind: kind.into(),
                args,
                ..self.claude()
            });
        }
        if Codex::is_kind(kind) {
            return Box::new(self.codex(kind.into(), args));
        }
        Box::new(UnknownAgent {
            kind: kind.into(),
            args,
        })
    }

    /// The agent of a goal: its own kind, or that of the setting
    pub fn harness_for(&self, goal: &Goal) -> Box<dyn Harness> {
        self.harness_of(&self.agent_kind_of(goal))
    }

    /// The kind of agent of a goal: its own, or that of the setting
    pub fn agent_kind_of(&self, goal: &Goal) -> String {
        match goal.text("agent_kind") {
            Some(kind) if !kind.is_empty() => kind.into(),
            _ => self.agent_kind(),
        }
    }

    /// The agent that a goal without a kind of its own gets
    pub fn harness(&self) -> Box<dyn Harness> {
        self.harness_of(&self.agent_kind())
    }

    /// Every agent that pefleet knows, for what does not depend on a goal
    pub fn harnesses(&self) -> Vec<Box<dyn Harness>> {
        vec![self.harness_of("claude"), self.harness_of("codex")]
    }

    /// Which ignored files the project wants in each worktree, as far as the person has allowed it
    fn include(&self) -> Option<Include> {
        let patterns = self.project.dir.as_ref()?.join(project::INCLUDE);
        Some(Include {
            repo: self.project.repo.clone()?,
            never: self.home.clone(),
            patterns: Some(patterns).filter(|patterns| patterns.is_file())?,
        })
    }

    pub fn worktrees(&self) -> Worktrees {
        let read = Values(&self.values);
        let root = read.path("PEFLEET_WORKTREE_ROOT");
        Worktrees {
            git: self.git(),
            root: (!root.as_os_str().is_empty()).then_some(root),
            copy: read.text("PEFLEET_WORKTREE_COPY"),
            include: self.include(),
            merge_after: self.merge_after,
            base: self.base.clone(),
            scratch: self.home.clone(),
            fetch_log: self.home.join("fetch.log"),
            fetch_limit: Duration::from_secs(60),
            limit: self.git_limit,
            change_limit: self.worktree_limit,
            stop: self.stop,
        }
    }

    /// Where workers work
    pub fn workspace(&self) -> Box<dyn Workspace> {
        match self.kernel.worktree {
            true => Box::new(self.worktrees()),
            false => Box::new(PlainDirectory),
        }
    }

    /// What a word in the line `# pefleet-needs:` of an extension stands for: a program or, as `pefleet>=0.6`, a version
    /// of pefleet. The extensions take the program for GitHub from a setting.
    pub fn tool(&self, word: &str) -> Box<dyn Tool> {
        let name = match Need::read(word) {
            Need::Program(name) => name,
            Need::Since(version) => return Box::new(version),
            Need::Unclear(need) => return Box::new(need),
        };
        if name != "gh" {
            return Box::new(Program::new(name));
        }
        let own = self.program("PEFLEET_GH");
        let program = if own.path.is_empty() {
            Program::new(name)
        } else {
            own
        };
        Box::new(Gh { program })
    }

    /// The user's own command for notifications
    pub fn notifier(&self) -> Option<Program> {
        Some(self.program("PEFLEET_NOTIFY")).filter(|program| !program.path.is_empty())
    }
}

impl Settings {
    /// A private user installation. Project settings cannot select launchers.
    pub(crate) fn exchange(
        &self,
    ) -> Result<(PathBuf, impl crate::drivers::CardExchange + use<>), String> {
        let dir = self
            .given
            .as_ref()
            .and_then(crate::queues::dir_of_user)
            .ok_or(crate::queues::NO_DIR)?
            .join("pehq");
        if let Some(sandbox) = self.sandbox() {
            sandbox.need("exchange", &dir)?;
        }
        Ok((dir.clone(), crate::drivers::pehq::Local(dir)))
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    /// A new setting is not for projects, until somebody decides that and changes this list.
    #[test]
    fn a_project_can_set_only_these() {
        let dir = std::env::temp_dir().join(format!("pefleet-settings.{}", process::id()));
        fs::create_dir(&dir).unwrap();
        let checks = [
            "PEFLEET_GH",
            "PEFLEET_REVIEW_AGENT",
            "PEFLEET_GITHUB_CI_IGNORE",
        ];
        let of_terminals = KINDS.iter().flat_map(|kind| kind.settings);
        let names = DEFAULTS.iter().chain(of_terminals);
        let names = names.map(|(name, _)| *name).chain(checks);
        let shipped =
            project::names_of_checks(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."));
        let allowed: Vec<&str> = names
            .filter(|name| {
                fs::write(dir.join(project::SETTINGS), format!("{name}=1\n")).unwrap();
                project::settings(&dir, &shipped).is_ok()
            })
            .collect();
        fs::remove_dir_all(&dir).unwrap();
        let expected = [
            "PEFLEET_TIMEOUT_MIN",
            "PEFLEET_SETUP_TIMEOUT_SECS",
            "PEFLEET_BASE",
            "PEFLEET_EXTENSION_TIMEOUT_SECS",
            "PEFLEET_REVIEW_AGENT",
            "PEFLEET_GITHUB_CI_IGNORE",
        ];
        assert_eq!(allowed, expected);
        assert_eq!(shipped.len(), 5);
    }

    /// Settings without a row in docs/REFERENCE.md. This may only become shorter.
    const WITHOUT_A_ROW: &[&str] = &[
        "PEFLEET_PS", // for the tests, which put a stand-in there
        // The programs that the terminal drivers call. Tests put stand-ins here too.
        "PEFLEET_HERDR",
        "PEFLEET_STTY",
        "PEFLEET_REX",
        "PEFLEET_TMUX",
        "PEFLEET_ORCA",
    ];

    #[test]
    fn every_default_is_on_the_page() {
        let page = include_str!("../../../docs/REFERENCE.md");
        let mut problems = Vec::new();
        let of_terminals = KINDS.iter().flat_map(|kind| kind.settings);
        for (name, default) in DEFAULTS.iter().chain(of_terminals) {
            let row = format!("| `{name}` | ");
            let row = page.lines().find_map(|line| line.strip_prefix(&row));
            let said = row.and_then(|row| row.split(" | ").next());
            let right = match *default {
                "" => "empty".into(),
                default => format!("`{default}`"),
            };
            let known = WITHOUT_A_ROW.contains(name);
            match said {
                None if !known => problems.push(format!(
                    "{name} has no row under \"Settings\" in docs/REFERENCE.md. Add one, with the default {right}."
                )),
                Some(_) if known => problems.push(format!(
                    "{name} has a row in docs/REFERENCE.md now. Good. Remove it from WITHOUT_A_ROW in {}.",
                    file!()
                )),
                Some(said) if said != right => problems.push(format!(
                    "{name} has the default {right}, but docs/REFERENCE.md says {said}."
                )),
                _ => {}
            }
        }
        let gone = WITHOUT_A_ROW
            .iter()
            .filter(|name| !Settings::is_known(name));
        problems.extend(gone.map(|name| {
            format!(
                "{name} is no setting any more. Remove it from WITHOUT_A_ROW in {}.",
                file!()
            )
        }));
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }
}
