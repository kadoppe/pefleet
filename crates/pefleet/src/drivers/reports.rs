//! What Claude Code says about itself, for terminals that do not know the state of an agent.
//!
//! There are two sources, and neither is enough. Hooks tell exactly that a request arrived, that a turn ended, and
//! what the last message was, but not that a person has answered a dialog, and nothing after a crash. `claude agents
//! --json` knows about dialogs, but stays busy while a command runs in the background after the turn. If one of the
//! two is missing, nobody knows the state, and that counts as blocked: a person looks, and nothing is typed.
//!
//! Every start of an agent has a directory of its own, `workers/<goal>/<launch>/` in `PEFLEET_HOME`:
//!
//! - `settings.json` registers the hooks, and has the settings of the [`LaunchSpec`]. The agent gets it with
//!   `--settings`, in addition to the user's own.
//! - `events.jsonl` has one line for each event.
//! - `agent.json` says how to ask for the list.

use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

use super::program::{End, Program, Run};
use super::{
    AT_A_DIALOG, LaunchSpec, NoAnswer, SendAnswer, StartError, Status, beginning, terminals,
};
use crate::flock::flock;

/// The first version with the hook `Interrupt`. Nothing would tell that this one is missing.
const OLDEST: [u32; 3] = [2, 1, 335];

const HOOKS: &[&str] = &[
    "SessionStart",
    "UserPromptSubmit",
    // A hook of the user can make the agent go on after `Stop`, without a new request.
    "PreToolUse",
    "Stop",
    "StopFailure",
    "Interrupt",
    "SessionEnd",
];

/// How to start Claude Code so that it reports, and how to ask it
pub struct Reports {
    /// Where the directories of the launches are
    pub workers: PathBuf,
    /// The executable that the hooks call. It should still be there after an upgrade.
    pub pefleet: PathBuf,
    /// Where to look for the agent, as in `PATH`
    pub search_path: OsString,
    /// `CLAUDE_CONFIG_DIR`. Each has a list of its own.
    pub config_dir: Option<OsString>,
    /// How the environment of the agent differs from that of this process
    pub env: Vec<(OsString, Option<OsString>)>,
    /// How long an answer of the agent may take
    pub limit: Duration,
    /// The time before another look, if the first one said nothing
    pub pause: Duration,
}

/// What is wrong with an agent, if anything is. Goes on a sentence that begins with the workers.
pub fn unsuitable(launch: &LaunchSpec) -> Option<String> {
    if Path::new(&launch.kind).file_name() != Some(OsStr::new("claude")) {
        let kind = &launch.kind;
        return Some(format!(
            "need Claude Code (PEFLEET_AGENT_KIND=claude), not {kind}. Use another terminal for other agents"
        ));
    }
    has_settings(&launch.args).then(|| {
        "cannot have --settings in their arguments, because pefleet uses it for its hooks".into()
    })
}

/// Does a person give the agent settings with its arguments?
pub(super) fn has_settings(args: &[String]) -> bool {
    let is = |arg: &String| arg == "--settings" || arg.starts_with("--settings=");
    args.iter().any(is)
}

/// Does this variable describe the session in which pefleet itself runs? Outside of a session such variables are
/// settings of the user.
pub fn is_of_session(name: &str, in_session: bool) -> bool {
    in_session
        && (name == "CLAUDECODE" || name.starts_with("CLAUDE_") && name != "CLAUDE_CONFIG_DIR")
}

/// The variables that the worker must not get, out of those that there are: they tell programs about the terminal
/// or the session in which pefleet itself runs, or belong to pefleet.
pub fn foreign_variables(
    names: impl Iterator<Item = OsString>,
) -> Vec<(OsString, Option<OsString>)> {
    let names: Vec<OsString> = names.collect();
    let in_session = names.iter().any(|name| name == "CLAUDECODE");
    let is_foreign = |name: &OsString| {
        let name = name.to_string_lossy();
        terminals::is_mark(&name)
            || name.starts_with("PEFLEET_")
            || is_of_session(&name, in_session)
    };
    let foreign = names.into_iter().filter(is_foreign);
    foreign.map(|name| (name, None)).collect()
}

impl Reports {
    /// What an agent does, from `look`, which first has to find it. If that is unclear, look again a little later: one
    /// call that failed must not park a goal.
    pub(super) fn look_again<T>(
        &self,
        look: impl Fn() -> Result<Option<(T, Look)>, NoAnswer>,
    ) -> Result<Option<(T, Look)>, NoAnswer> {
        let mut attempt = 1;
        loop {
            let Some((found, look)) = look()? else {
                return Ok(None);
            };
            if look.is_clear() || attempt == 3 {
                return Ok(Some((found, look)));
            }
            attempt += 1;
            sleep(self.pause);
        }
    }

    /// Wait until both the hooks and the list say that an agent that is already running accepts input. `look` fails
    /// with the reason if there is nothing to wait for any more.
    pub(super) fn wait_until_ready(
        &self,
        rounds: u32,
        second: Duration,
        mut look: impl FnMut() -> Result<Look, StartError>,
    ) -> Result<(), StartError> {
        let mut trouble = "nobody has looked".to_string();
        for _ in 0..rounds {
            let look = look()?;
            if look.status() == Status::Idle {
                return Ok(());
            }
            if look.listed == Listed::Waiting {
                return Err(StartError::Final(AT_A_DIALOG.into()));
            }
            trouble = look.trouble();
            sleep(second);
        }
        Err(StartError::Final(format!(
            "the agent did not accept input within {rounds}s: {trouble}"
        )))
    }

    /// Refuse an agent that is too old. `dir` is for its answer.
    fn check_version(&self, agent: &Path, dir: &Path) -> Result<(), StartError> {
        let shown = agent.display();
        let program = Program {
            path: agent.into(),
            env: self.env.clone(),
            patience: None,
        };
        let (end, answer) = self.call(&program, &["--version"], &dir.join("version"));
        let answer = String::from_utf8_lossy(&answer);
        let version = version(&answer).ok_or_else(|| {
            let answer = beginning(&answer);
            let why = format!(
                "cannot tell the version of Claude Code: {shown} --version says \"{answer}\""
            );
            match end {
                End::Exited(0) => StartError::Final(why),
                // So it is while the program is being replaced. By the next question, that can be over.
                _ => StartError::Passing {
                    why,
                    may_run: false,
                },
            }
        })?;
        if version < OLDEST {
            let [found, oldest] =
                [version, OLDEST].map(|version| version.map(|n| n.to_string()).join("."));
            return Err(format!(
                "Claude Code {found} is too old for workers in this terminal ({shown}). It has to be {oldest} or newer"
            )
            .into());
        }
        Ok(())
    }

    /// Call the agent for a question that it answers at once. `out` is a file for the answer, only for this call.
    fn call(&self, program: &Program, args: &[&str], out: &Path) -> (End, Vec<u8>) {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        let end = Run {
            err: Path::new("/dev/null"),
            limit: self.limit,
            ..Run::new(program, &args, out)
        }
        .run();
        let answer = fs::read(out).unwrap_or_default();
        let _ = fs::remove_file(out);
        (end, answer)
    }

    fn search(&self, kind: &str) -> Option<PathBuf> {
        if kind.contains('/') {
            return std::path::absolute(kind).ok().filter(|path| path.is_file());
        }
        std::env::split_paths(&self.search_path)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(kind))
            .find(|path| {
                let about = path.metadata();
                about.is_ok_and(|about| about.is_file() && about.permissions().mode() & 0o111 != 0)
            })
    }

    /// Find the agent, and make the directory for a new start of it.
    pub fn prepare(&self, goal: &str, spec: &LaunchSpec) -> Result<(PathBuf, Launch), StartError> {
        let kind = &spec.kind;
        let agent = self.search(kind).ok_or_else(|| StartError::Ended {
            why: format!("cannot find the agent in PATH: {kind}"),
            at_once: false,
        })?;
        let failed = |error| format!("cannot prepare the reports of the agent: {error}");
        let dir = self.workers.join(goal);
        private(true).create(&dir).map_err(failed)?;
        let dir = dir.canonicalize().map_err(failed)?;
        // Not a counter: after `rm` it would begin again, and an old worker that still runs would report for the
        // new one.
        let dir = loop {
            let dir = dir.join(format!("{}-{}", millis(), process::id()));
            match private(false).create(&dir) {
                Ok(()) => break dir,
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                    sleep(Duration::from_millis(1));
                }
                Err(error) => return Err(failed(error).into()),
            }
        };
        let launch = Launch { dir };
        self.check_version(&agent, &launch.dir)
            .and_then(|()| {
                Ok(self
                    .write_files(&launch, &agent, spec.settings.as_ref())
                    .map_err(failed)?)
            })
            .inspect_err(|_| launch.remove())?;
        Ok((agent, launch))
    }

    fn write_files(
        &self,
        launch: &Launch,
        agent: &Path,
        settings: Option<&Value>,
    ) -> std::io::Result<()> {
        let hook = json!({
            "type": "command",
            "command": self.pefleet.to_string_lossy(),
            "args": ["worker-event", launch.events_file().to_string_lossy()],
            "timeout": 5,
        });
        let hooks = HOOKS
            .iter()
            .map(|&event| (event.to_string(), json!([{"hooks": [hook]}])));
        let mut settings = settings.cloned().unwrap_or_else(|| json!({}));
        settings["hooks"] = Map::from_iter(hooks).into();
        let path = |path: &OsStr| path.to_string_lossy().into_owned();
        let about = json!({
            "program": path(agent.as_os_str()),
            "config_dir": self.config_dir.as_deref().map(path),
        });
        fs::write(launch.settings(), settings.to_string())?;
        fs::write(launch.dir.join("agent.json"), about.to_string())?;
        fs::write(launch.events_file(), "")
    }

    /// One look at both sources. `pid` is the process of the agent.
    pub fn look(&self, launch: &Launch, pid: &str) -> Look {
        let events = launch.events();
        let session = events.last().and_then(|event| event.session.clone());
        let listed = self.ask(launch, pid, session.as_deref());
        // Again, so that they are not older than the list.
        let events = launch.events();
        Look { events, listed }
    }

    /// What the list says about one agent. It has the names and directories of all sessions of the user, so
    /// nothing of the others may get into a message.
    fn ask(&self, launch: &Launch, pid: &str, session: Option<&str>) -> Listed {
        static CALLS: AtomicU32 = AtomicU32::new(0);
        let about = fs::read(launch.dir.join("agent.json")).unwrap_or_default();
        let about: Value = serde_json::from_slice(&about).unwrap_or_default();
        let known = about["program"].as_str().map(PathBuf::from);
        // An upgrade may have removed it.
        let program = known
            .filter(|path| path.is_file())
            .or_else(|| self.search("claude"));
        let Some(program) = program else {
            return Listed::Unclear("it cannot be called".into());
        };
        let mut env = self.env.clone();
        let config_dir = about["config_dir"].as_str().map(OsString::from);
        env.push(("CLAUDE_CONFIG_DIR".into(), config_dir));
        let program = Program {
            path: program.into(),
            env,
            patience: None,
        };
        let call = CALLS.fetch_add(1, Ordering::Relaxed);
        let out = launch.dir.join(format!("list.{}.{call}", process::id()));
        let (end, answer) = self.call(&program, &["agents", "--json"], &out);
        let Ok(Value::Array(entries)) = serde_json::from_slice(&answer) else {
            return Listed::Unclear(format!("no list, exit code {}", end.code()));
        };
        let pid: Option<u64> = pid.parse().ok();
        let is_pid = |entry: &&Value| pid.is_some() && entry["pid"].as_u64() == pid;
        let is_session =
            |entry: &&Value| session.is_some() && entry["sessionId"].as_str() == session;
        let entry = entries.iter().find(is_pid);
        let Some(entry) = entry.or_else(|| entries.iter().find(is_session)) else {
            return Listed::Missing;
        };
        match entry["status"].as_str() {
            Some("idle") => Listed::Idle,
            Some("busy") => Listed::Busy,
            Some("waiting") => Listed::Waiting,
            _ => Listed::Unclear(format!(
                "status {}",
                beginning(&entry["status"].to_string())
            )),
        }
    }
}

/// `2.1.346 (Claude Code)`
pub(super) fn version(answer: &str) -> Option<[u32; 3]> {
    let mut parts = answer.split_whitespace().next()?.split('.');
    let mut next = || parts.next()?.parse().ok();
    Some([next()?, next()?, next()?])
}

/// What a worker says is nobody else's business.
fn private(with_parents: bool) -> DirBuilder {
    let mut builder = DirBuilder::new();
    builder.mode(0o700).recursive(with_parents);
    builder
}

fn millis() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| {
        u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
    })
}

/// One start of an agent, by its directory
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub dir: PathBuf,
}

impl Launch {
    /// What tells it from all others
    pub fn name(&self) -> String {
        let name = self.dir.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }

    pub fn settings(&self) -> PathBuf {
        self.dir.join("settings.json")
    }

    pub fn events_file(&self) -> PathBuf {
        self.dir.join("events.jsonl")
    }

    /// All events so far. A line that is still being written does not count yet.
    pub fn events(&self) -> Vec<Event> {
        let bytes = fs::read(self.events_file()).unwrap_or_default();
        let lines = bytes.split_inclusive(|byte| *byte == b'\n');
        lines
            .filter(|line| line.ends_with(b"\n"))
            .filter_map(Event::parse)
            .collect()
    }

    pub fn remove(&self) {
        let _ = fs::remove_dir_all(&self.dir);
    }

    /// Wait for the report of a text that comes after the first `seen` events. `settle` is how long somebody has then
    /// to stop the agent.
    pub(super) fn wait_for(
        &self,
        seen: usize,
        text: &str,
        limit: Duration,
        settle: Duration,
    ) -> SendAnswer {
        let until = Instant::now() + limit;
        loop {
            let events = self.events();
            let new = events.iter().enumerate().skip(seen);
            let mut requests = new.filter(|(_, event)| event.is_request());
            let arrived = requests
                .find_map(|(at, event)| Some((at, contains(event.prompt.as_deref()?, text)?)));
            if let Some((at, alone)) = arrived {
                // Whoever stops the agent right now gets the text back into the input line, as a draft.
                sleep(settle);
                let events = self.events();
                return match events.iter().skip(at).any(Event::is_interrupt) {
                    true => SendAnswer::NoSign,
                    false => SendAnswer::Arrived { alone },
                };
            }
            if Instant::now() >= until {
                return SendAnswer::NoSign;
            }
            sleep(Duration::from_millis(100).min(limit));
        }
    }

    /// The screen, and then what the agent got and said last in each turn. Only the screen has what came before a tool
    /// call.
    pub(super) fn with_messages(&self, screen: String) -> String {
        let events = self.events().into_iter();
        let said_before = events.filter_map(|event| event.prompt.or(event.message));
        let all: Vec<String> = std::iter::once(screen).chain(said_before).collect();
        all.join("\n")
    }
}

/// What a hook has reported
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Event {
    pub name: String,
    pub session: Option<String>,
    /// The text of a request, as the agent got it
    pub prompt: Option<String>,
    /// The last message of a turn
    pub message: Option<String>,
    /// Does something still run in the background after the turn?
    pub background: bool,
}

impl Event {
    fn parse(line: &[u8]) -> Option<Event> {
        let line: Value = serde_json::from_slice(line).ok()?;
        let text = |key: &str| line[key].as_str().map(String::from);
        Some(Event {
            name: text("event")?,
            session: text("session"),
            prompt: text("prompt"),
            message: text("message"),
            background: line["background"]
                .as_array()
                .is_some_and(|tasks| !tasks.is_empty()),
        })
    }

    fn is(&self, name: &str) -> bool {
        self.name == name
    }

    pub fn is_request(&self) -> bool {
        self.is("UserPromptSubmit")
    }

    /// Somebody has stopped the agent.
    pub fn is_interrupt(&self) -> bool {
        self.is("Interrupt")
    }
}

/// What the list says about an agent
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Listed {
    Idle,
    Busy,
    /// It sits at a dialog.
    Waiting,
    Missing,
    /// There is no answer, or one that nobody expected.
    Unclear(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Look {
    pub events: Vec<Event>,
    pub listed: Listed,
}

impl Look {
    fn has_started(&self) -> bool {
        self.events.iter().any(|event| event.is("SessionStart"))
    }

    /// Do both sources say something? If not, another look may help.
    pub fn is_clear(&self) -> bool {
        self.has_started() && !matches!(self.listed, Listed::Missing | Listed::Unclear(_))
    }

    /// Never [`Status::Other`], because text is typed at that one.
    pub fn status(&self) -> Status {
        if !self.is_clear() {
            return Status::Blocked;
        }
        // While it is busy after the end of a turn, only something in the background runs.
        let is_over = |event: &Event| {
            event.is("Stop") && event.background || event.is("StopFailure") || event.is_interrupt()
        };
        match self.listed {
            Listed::Idle => Status::Idle,
            Listed::Busy if self.events.last().is_some_and(is_over) => Status::Done,
            Listed::Busy => Status::Working,
            _ => Status::Blocked,
        }
    }

    /// Why the agent does not accept input, for a person
    pub fn trouble(&self) -> String {
        match (&self.listed, self.has_started()) {
            (Listed::Missing | Listed::Unclear(_), false) => {
                "nothing has reported it. Maybe it shows its first-run screen, wants a login, or asks whether to trust the directory".into()
            }
            (_, false) => "no hook has reported. Maybe hooks are switched off (disableAllHooks, --bare, managed settings)".into(),
            (Listed::Missing, true) => "claude agents --json does not list it".into(),
            (Listed::Unclear(why), true) => {
                format!("claude agents --json does not say what it does: {why}")
            }
            _ => "it is busy".into(),
        }
    }
}

/// Text with every run of white space as one blank, because a terminal may change that
fn squeezed(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Is this text in a request that the agent got? And was there nothing else with it? Claude Code puts a long one
/// between tags.
pub fn contains(prompt: &str, text: &str) -> Option<bool> {
    let (prompt, text) = (squeezed(prompt), squeezed(text));
    let (before, after) = prompt.split_once(&text)?;
    let is_tag = |part: &str, start: &str| {
        let part = part.trim();
        let inner = part
            .strip_prefix(start)
            .and_then(|rest| rest.strip_suffix('>'));
        part.is_empty() || inner.is_some_and(|inner| !inner.contains('>'))
    };
    Some(is_tag(before, "<pasted_content") && is_tag(after, "</pasted_content"))
}

/// Write down an event. `input` is what Claude Code gives to a hook.
///
/// `pefleet worker-event <file>` does this. Workers go on calling it after an upgrade of pefleet, so later versions
/// have to accept the same arguments, and what they write has to be readable for a daemon that is older.
///
/// Nobody learns about a failure: the output of some hooks goes to the agent, and a worker can do its work without.
pub fn record(file: &OsStr, input: &[u8]) {
    let Ok(input) = serde_json::from_slice::<Value>(input) else {
        return;
    };
    // Subagents run the same hooks. Their turns are not those of the worker.
    if !input["agent_id"].is_null() {
        return;
    }
    let mut event = Map::new();
    event.insert("at".into(), millis().into());
    for (key, name) in [
        ("event", "hook_event_name"),
        ("session", "session_id"),
        ("source", "source"),
        ("prompt", "prompt"),
        ("message", "last_assistant_message"),
    ] {
        if input[name].is_string() {
            event.insert(key.into(), input[name].clone());
        }
    }
    if let Some(tasks) = input["background_tasks"].as_array() {
        let kinds = tasks.iter().map(|task| task["type"].clone());
        event.insert("background".into(), kinds.collect());
    }
    // Without creating it: if it is gone, so is the goal.
    let Ok(mut file) = OpenOptions::new().append(true).open(file) else {
        return;
    };
    // A file system without locks still appends a line as a whole in nearly every case.
    let _ = flock(&file, libc::LOCK_EX);
    let _ = file.write_all(format!("{}\n", Value::from(event)).as_bytes());
}
