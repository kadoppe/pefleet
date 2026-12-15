//! Workers in Orca, each in a terminal of its own under its worktree.
//!
//! Orca types a command line into a new login shell, and its answers say nothing about an agent that this could rely
//! on. So what the agent does comes from the agent itself, see [`super::reports`], and whether it runs comes from the
//! list of processes: the path of its hooks is in its arguments, and no other process has that one.
//!
//! The shell is why both matter. What is typed while the agent is not in front is a command. And when Orca starts
//! again, its terminals can have other names, while the agents have gone on all the time.
//!
//! pefleet never starts Orca, adds nothing to it, and changes none of its settings.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::processes::{self, Found};
use super::program::{End, Program, text};
use super::reports::{self, Launch, Listed, Reports};
use super::terminals::{Kind, Needs};
use super::{
    LaunchSpec, Limits, Look, Namesake, NoAnswer, Obstacle, Opening, Place, Presence, Probe,
    SendAnswer, StartError, Status, Terminal, Worker, beginning, desktop, last_lines, not_found,
    too_late, too_late_to_tell, top,
};

const SILENT: &str = "Orca does not answer";
const DRAFT: &str =
    "there is text in the input line of the worker. Send or delete it (prompt not sent)";
const UNSEEN: &str = "Orca does not show the screen of the worker, so there may be text in its input line (prompt not sent)";
const LOST: &str = "an agent for this goal still runs, but pefleet does not know its terminal, or Orca has lost it. Close it in Orca, or end its process: `ps -e -ww -o pid=,args=` shows it, with `workers/` and the ID of the goal in its arguments (prompt not sent)";
const MAY_RUN: &str = "The agent may be running all the same, so look before you use continue";
const NO_PROCESSES: &str = "cannot list the processes, so nobody knows which agents run";

/// The variables that a worker must not get, if Orca has them from the terminal or the session in which it was started.
/// `env` takes no patterns, so all of them are here by name.
const NOT_FOR_WORKERS: &[&str] = &[
    "CLAUDECODE",
    "CLAUDE_CODE_BRIDGE_SESSION_ID",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_PID",
    "HERDR_BIN_PATH",
    "HERDR_ENV",
    "HERDR_PANE_ID",
    "HERDR_SOCKET_PATH",
    "HERDR_TAB_ID",
    "HERDR_WORKSPACE_ID",
    "PEFLEET_HOME",
    "PEFLEET_SANDBOX",
    "REX_BLOCK",
    "TMUX",
    "TMUX_PANE",
];

/// What the program of Orca must not get from pefleet. The first ones say which of its terminals calls, and Orca closes
/// what one of its own workers has opened together with that worker. The others send the call to another machine.
/// Which Orca on this machine is meant (`ORCA_USER_DATA_PATH`, `ORCA_CLI_COMMAND`) stays.
const NOT_FOR_ORCA: &[&str] = &[
    "ORCA_AGENT_SESSION_ID",
    "ORCA_PANE_KEY",
    "ORCA_TAB_ID",
    "ORCA_TERMINAL_HANDLE",
    "ORCA_WORKSPACE_ID",
    "ORCA_WORKTREE_ID",
    "ORCA_CLI_CWD",
    "ORCA_ENVIRONMENT",
    "ORCA_PAIRING_CODE",
    "ORCA_REMOTE_PAIRING",
    // A server that this starts would pass it on to places that are none of the sandbox.
    "PEFLEET_SANDBOX",
];

/// More than anybody has. Without it, Orca lists 200.
const ALL: &str = "--limit=100000";

pub const KIND: Kind = Kind {
    name: "orca",
    settings: &[("PEFLEET_ORCA", "orca"), ("PEFLEET_ORCA_READY_SECS", "60")],
    marks: &["ORCA_"],
    build,
};

fn build(needs: &Needs) -> Result<Box<dyn Terminal>, String> {
    let values = needs.values;
    let variable = |name: &str| needs.environment.get(OsStr::new(name)).cloned();
    let mut program = needs.program("PEFLEET_ORCA");
    program.env = NOT_FOR_ORCA
        .iter()
        .map(|&name| (name.into(), None))
        .collect();
    Ok(Box::new(Orca {
        program,
        reports: Reports {
            workers: needs.workers.into(),
            pefleet: needs.executable.into(),
            search_path: variable("PATH").unwrap_or_default(),
            config_dir: variable("CLAUDE_CONFIG_DIR"),
            env: reports::foreign_variables(needs.environment.keys().cloned()),
            limit: Duration::from_secs(10),
            pause: Duration::from_millis(500),
        },
        ps: needs.program("PEFLEET_PS"),
        cwd: needs.cwd.into(),
        limits: needs.limits(),
        read_lines: values.count("PEFLEET_READ_LINES")?,
        ready_secs: values.count("PEFLEET_ORCA_READY_SECS")?,
        verify: Duration::from_secs(values.count("PEFLEET_VERIFY_SECS")?),
        settle: Duration::from_millis(500),
        second: Duration::from_secs(1),
        stop: needs.stop,
        osascript: Program::new("osascript"),
        notify_send: Program::new("notify-send"),
    }))
}

pub struct Orca {
    pub program: Program,
    pub reports: Reports,
    pub ps: Program,
    /// The main checkout, for a look before the first goal
    pub cwd: PathBuf,
    pub limits: Limits,
    pub read_lines: usize,
    /// How many rounds to wait for Orca to find a new worktree, and then for a started agent to accept input
    pub ready_secs: u32,
    /// How long to wait for the agent to report a prompt
    pub verify: Duration,
    /// After that report: how long somebody has to stop the agent, which would take the prompt back
    pub settle: Duration,
    /// How long a round of `ready_secs` is. Only tests want another value than a second.
    pub second: Duration,
    /// Set when pefleet is told to end
    pub stop: Option<&'static AtomicBool>,
    /// Orca shows notifications only about its own agents.
    pub osascript: Program,
    pub notify_send: Program,
}

/// What the queue stores as the workspace: `<handle>:<launch>:<ID of the PTY>`. The handle is the name of a terminal as
/// long as Orca runs. The PTY lives on when Orca ends, and has its ID in it, with a path and more colons.
struct Address<'a> {
    handle: &'a str,
    launch: &'a str,
    pty: &'a str,
}

impl<'a> Address<'a> {
    fn parse(workspace: &'a str) -> Option<Self> {
        let mut parts = workspace.splitn(3, ':');
        let (handle, launch, pty) = (parts.next()?, parts.next()?, parts.next()?);
        // The launch becomes a part of a path.
        let fine = !handle.is_empty() && !launch.is_empty() && !launch.contains(['/', '.']);
        fine.then_some(Address {
            handle,
            launch,
            pty,
        })
    }

    fn of(place: &'a Place) -> Option<Self> {
        Address::parse(place.workspace.as_deref()?)
    }
}

const NOTHING_SEEN: reports::Look = reports::Look {
    events: vec![],
    listed: Listed::Missing,
};

/// What Orca has said
enum Answer {
    Done(Value),
    Refused {
        code: String,
        message: String,
        /// Orca has done nothing, and says so.
        untouched: bool,
    },
    /// Nothing that can be read
    Silent(End),
}

/// Where a worker is that is not gone
enum Whereabouts {
    Here(Spot),
    /// Its process runs, and Orca has no terminal for it or nobody knows which one. This is its PID. It is not the same
    /// as no answer: Orca may be there for all other workers.
    Lost(u32),
}

/// A worker whose terminal is there
struct Spot {
    handle: String,
    launch: Launch,
    /// The agent, if it gets what is typed
    agent: Option<Found>,
}

/// The name of the goal, which is that of its directory too
fn goal<'a>(worker: &Worker<'a>) -> &'a str {
    worker.name.strip_prefix("pf-").unwrap_or(worker.name)
}

/// Why this text cannot be in the command line. fish reads a backslash between single quotes in another way than the
/// other shells do, and that leaves no way to write a quote that all of them understand. Control characters are keys.
fn unwritable(text: &str) -> Option<&'static str> {
    let bad = text.contains(['\'', '\\']) || text.contains(char::is_control);
    bad.then_some("a single quote, a backslash or a control character, which not every shell would read in the same way")
}

/// Text as one word, for every shell
fn quoted(text: &str) -> Result<String, String> {
    match unwritable(text) {
        Some(why) => Err(format!("cannot type this into a shell: {text} has {why}")),
        None => Ok(format!("'{text}'")),
    }
}

/// The same for a path
fn path(path: &Path) -> Result<String, String> {
    let text = path.to_str();
    quoted(text.ok_or_else(|| format!("the path is not UTF-8: {}", path.display()))?)
}

/// How Orca is told which worktree is meant
fn worktree(top: &Path) -> String {
    format!("--worktree=path:{}", top.display())
}

/// The main checkout of a worktree. `.git` is a file there: `gitdir: <main checkout>/.git/worktrees/x`. `None` if the
/// repository has its files elsewhere, because then they do not say where its main checkout is.
fn main_checkout(top: &Path) -> Option<PathBuf> {
    let file = fs::read_to_string(top.join(".git")).unwrap_or_default();
    let Some(dir) = file.trim().strip_prefix("gitdir: ") else {
        return Some(top.into());
    };
    match dir.rsplit_once("/.git/worktrees/") {
        Some((main, _)) => Some(main.into()),
        // Only a worktree has this file.
        None => (!top.join(dir).join("commondir").exists()).then(|| top.into()),
    }
}

/// What a person has to do so that Orca takes workers in this checkout. Only the second line shows worktrees that Orca
/// has not made, and workers run without it too.
fn add(top: &Path) -> String {
    let repo = main_checkout(top).unwrap_or_else(|| "<main checkout>".into());
    let repo = repo.to_string_lossy().replace('\'', r"'\''");
    format!(
        "add the repository to Orca with `orca repo add --path '{repo}'`, and let Orca show its worktrees with `orca repo set --repo 'path:{repo}' --external-worktree-visibility show`"
    )
}

/// Is the input line in the mode of Claude Code in which it runs a command of the person? It begins with `!` then, below
/// a line. Orca finds no draft there.
fn takes_commands(screen: &str) -> bool {
    let is_frame = |line: &str| line.chars().take_while(|c| *c == '─').count() >= 8;
    let lines: Vec<&str> = screen.lines().map(str::trim_start).collect();
    let mut pairs = lines.windows(2);
    pairs.any(|pair| is_frame(pair[0]) && pair[1].starts_with('!'))
}

fn still_runs(pid: u32) -> String {
    format!(
        "an agent for this goal still runs (PID {pid}), and a second one would work in the same place. End it first"
    )
}

impl Orca {
    fn ask(&self, args: &[&str], probe: &Probe) -> Answer {
        let said = self.program.outputs(args, probe);
        let End::Exited(_) = said.end else {
            return Answer::Silent(said.end);
        };
        let out = text(&said.out);
        let mut documents = serde_json::Deserializer::from_str(&out)
            .into_iter::<Value>()
            .map_while(Result::ok);
        let Some(answer) = documents.find(|document| document["ok"].is_boolean()) else {
            return Answer::Silent(said.end);
        };
        if answer["ok"] == true {
            return Answer::Done(answer["result"].clone());
        }
        let error = &answer["error"];
        let data = &error["data"];
        Answer::Refused {
            code: error["code"].as_str().unwrap_or_default().into(),
            message: error["message"].as_str().unwrap_or_default().into(),
            untouched: data["effectsApplied"] == false || data["requestSent"] == false,
        }
    }

    /// The present handle of a terminal. `None` only if Orca says that it has ended.
    fn find(&self, address: &Address) -> Result<Option<String>, NoAnswer> {
        let args = ["terminal", "list", ALL, "--json"];
        let Answer::Done(answer) = self.ask(&args, &self.limits.question()) else {
            return Err(NoAnswer);
        };
        let terminals = answer["terminals"].as_array().ok_or(NoAnswer)?;
        let by_handle = |terminal: &&Value| terminal["handle"] == address.handle;
        // Orca was started again, and may have given out new handles.
        let by_pty =
            |terminal: &&Value| !address.pty.is_empty() && terminal["ptyId"] == address.pty;
        let found = terminals.iter().find(by_handle);
        let Some(found) = found.or_else(|| terminals.iter().find(by_pty)) else {
            // A list with a part missing does not say that this one has ended.
            let hosts = answer["hostScope"]["hostIds"].as_array();
            let whole = answer["truncated"] != true
                && hosts.is_none_or(|hosts| hosts.iter().any(|host| host == "local"));
            return if whole { Ok(None) } else { Err(NoAnswer) };
        };
        if found["connected"] == false {
            // After a start of Orca, there are terminals that it has not looked at yet.
            let known = matches!(found["verdict"].as_str(), None | Some("exited"));
            return if known { Ok(None) } else { Err(NoAnswer) };
        }
        let handle = found["handle"].as_str().ok_or(NoAnswer)?;
        Ok(Some(handle.into()))
    }

    /// The process of an agent, from the path of its hooks. `PEFLEET_HOME` may have been moved, so only the end of the
    /// path counts.
    fn agent(&self, launch: &Launch) -> Result<Option<Found>, NoAnswer> {
        let goal = launch.dir.parent().and_then(Path::file_name);
        let goal = goal.unwrap_or_default().to_string_lossy();
        let settings = format!("/workers/{goal}/{}/settings.json", launch.name());
        processes::find(
            &self.ps,
            |args| args.contains(&settings),
            &self.limits.question(),
        )
    }

    /// Any agent of a goal, whichever launch it is from
    fn agent_of(&self, goal: &str) -> Result<Option<Found>, NoAnswer> {
        // The directory of the goal is gone after `rm`, and the agent may not be.
        let workers = &self.reports.workers;
        let workers = workers.canonicalize().unwrap_or_else(|_| workers.clone());
        let dir = workers.join(goal);
        let here = format!("{}/", dir.display());
        // If `PEFLEET_HOME` was moved, the agent still has the old path.
        let launches = fs::read_dir(&dir).into_iter().flatten().flatten();
        let moved: Vec<String> = launches
            .map(|launch| {
                let launch = launch.file_name();
                format!("/workers/{goal}/{}/settings.json", launch.to_string_lossy())
            })
            .collect();
        processes::find(
            &self.ps,
            |args| {
                args.contains(&here) && args.contains("/settings.json")
                    || moved.iter().any(|path| args.contains(path))
            },
            &self.limits.question(),
        )
    }

    fn launch(&self, goal: &str, address: &Address) -> Launch {
        Launch {
            dir: self.reports.workers.join(goal).join(address.launch),
        }
    }

    /// The same without the name of the goal
    fn launch_of_any(&self, address: &Address) -> Option<Launch> {
        let goals = fs::read_dir(&self.reports.workers).ok()?;
        let dirs = goals.flatten().map(|goal| goal.path().join(address.launch));
        let dir = dirs.into_iter().find(|dir| dir.is_dir())?;
        Some(Launch { dir })
    }

    /// Where a worker is. It is gone only if its terminal and its process are. If only the terminal is missing, Orca has
    /// lost it, or its answer never came, and the agent works on. So a new one would be the second, and the worktree
    /// is in use.
    fn spot(&self, worker: &Worker) -> Result<Option<Whereabouts>, NoAnswer> {
        let goal = goal(worker);
        let Some(address) = Address::of(worker.place) else {
            let agent = self.agent_of(goal)?;
            return Ok(agent.map(|agent| Whereabouts::Lost(agent.pid)));
        };
        let launch = self.launch(goal, &address);
        // The terminal first: if both end in between, that looks like an agent that is not in front.
        let Some(handle) = self.find(&address)? else {
            return Ok(self.left_of(goal, &launch)?.map(Whereabouts::Lost));
        };
        let agent = self.agent(&launch)?.filter(|agent| agent.in_front);
        Ok(Some(Whereabouts::Here(Spot {
            handle,
            launch,
            agent,
        })))
    }

    /// The process of this agent, or of another one for the same goal. It may need a moment to end after its terminal.
    fn left_of(&self, goal: &str, launch: &Launch) -> Result<Option<u32>, NoAnswer> {
        let mut attempt = 1;
        loop {
            let left = match self.agent(launch)? {
                None => self.agent_of(goal)?,
                found => found,
            };
            match left {
                Some(_) if attempt < 4 => attempt += 1,
                left => return Ok(left.map(|agent| agent.pid)),
            }
            sleep(self.reports.pause);
        }
    }

    /// What the agent at this place does. If it is not in front, nobody asks: whatever the answer was, nothing must be
    /// typed there.
    fn look(&self, spot: &Spot) -> reports::Look {
        match spot.agent {
            Some(agent) => self.reports.look(&spot.launch, &agent.pid.to_string()),
            None => reports::Look {
                events: spot.launch.events(),
                listed: Listed::Missing,
            },
        }
    }

    fn look_at(&self, worker: &Worker) -> Result<Option<(Whereabouts, reports::Look)>, NoAnswer> {
        self.reports.look_again(|| {
            let spot = self.spot(worker)?;
            Ok(spot.map(|spot| {
                let look = match &spot {
                    Whereabouts::Here(spot) => self.look(spot),
                    Whereabouts::Lost(_) => NOTHING_SEEN,
                };
                (spot, look)
            }))
        })
    }

    /// The screen of a terminal, with wrapped lines joined, and why nothing can be typed into the input line of
    /// the agent, if so
    fn screen(&self, handle: &str) -> Result<(String, Option<&'static str>), NoAnswer> {
        let (terminal, lines) = (format!("--terminal={handle}"), self.read_lines);
        let lines = format!("--limit={lines}");
        let args = ["terminal", "read", &terminal, "--screen", &lines, "--json"];
        let Answer::Done(answer) = self.ask(&args, &self.limits.question()) else {
            return Err(NoAnswer);
        };
        let answer = &answer["terminal"];
        let tail = answer["tail"].as_array().ok_or(NoAnswer)?;
        let mut screen = String::new();
        for (at, line) in tail.iter().enumerate() {
            // It says of a row whether it goes on from the one before.
            if at > 0 && answer["tailRows"][at]["wrapped"] != true {
                screen.push('\n');
            }
            screen += line.as_str().unwrap_or_default();
        }
        // Without a screen, Orca answers with what the terminal has printed, and says nothing about a draft.
        let seen = answer["source"] == "screen";
        let draft = answer["draft"].as_str().unwrap_or_default();
        let trouble = match seen {
            false => Some(UNSEEN),
            true => (!draft.trim().is_empty() || takes_commands(&screen)).then_some(DRAFT),
        };
        Ok((screen, trouble))
    }

    /// The last lines of a terminal that has ended. They are all that is left of it.
    fn last_lines_of(&self, handle: &str) -> String {
        let args = [
            "terminal",
            "show",
            &format!("--terminal={handle}"),
            "--json",
        ];
        match self.ask(&args, &self.limits.question()) {
            Answer::Done(answer) => {
                let preview = answer["terminal"]["preview"].as_str();
                last_lines(preview.unwrap_or_default())
            }
            _ => String::new(),
        }
    }

    /// What Orca types into the shell. fish must read it as the others do, so there are only words in single quotes,
    /// `&&` and `;`.
    ///
    /// The agent is not started with `exec`: Orca sees an agent only if it is a child of the shell. Then the shell has
    /// to end with the agent, or it would take the next request for commands.
    fn line(
        &self,
        dir: &Path,
        agent: &Path,
        launch: &Launch,
        args: &[String],
    ) -> Result<String, String> {
        let mut line = String::new();
        // Orca opens a terminal at the top of a worktree. If this fails, no agent starts in the wrong place.
        let dir = dir.canonicalize().unwrap_or_else(|_| dir.into());
        if dir != top(&dir) {
            line += &format!("cd {} && ", path(&dir)?);
        }
        line += "/usr/bin/env";
        for name in NOT_FOR_WORKERS {
            line += &format!(" -u {name}");
        }
        // The same list of sessions as the one that is asked later
        match &self.reports.config_dir {
            Some(dir) => {
                let setting = format!("CLAUDE_CONFIG_DIR={}", dir.to_string_lossy());
                line += &format!(" {}", quoted(&setting)?);
            }
            None => line += " -u CLAUDE_CONFIG_DIR",
        }
        // Claude Code proposes the next request in its empty input line, and Orca can take that for a draft.
        line += " CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION=false";
        line += &format!(" {} --settings {}", path(agent)?, path(&launch.settings())?);
        for arg in args {
            line += &format!(" {}", quoted(arg)?);
        }
        Ok(line + "; exit")
    }

    /// Does Orca say that it does not have this repository? Not if it says nothing.
    fn lacks(&self, main: &Path) -> bool {
        let question = &self.limits.question();
        let shown = self.ask(&["worktree", "show", &worktree(main), "--json"], question);
        if !matches!(shown, Answer::Refused { code, .. } if code == "selector_not_found") {
            return false;
        }
        // It has to look for the main checkout too, but not for the repositories that a person has added.
        let Answer::Done(answer) = self.ask(&["repo", "list", "--json"], question) else {
            return false;
        };
        // An entry that cannot be read could be the one.
        let is_another = |repo: &Value| {
            let path = repo["path"].as_str().map(Path::new);
            path.is_some_and(|path| {
                path != main && path.canonicalize().map_or(true, |path| path != main)
            })
        };
        let repos = answer["repos"].as_array();
        repos.is_some_and(|repos| repos.iter().all(is_another))
    }

    /// The names of all launches of a goal
    fn launches(&self, goal: &str) -> BTreeSet<OsString> {
        let launches = fs::read_dir(self.reports.workers.join(goal));
        let launches = launches.into_iter().flatten().flatten();
        launches.map(|launch| launch.file_name()).collect()
    }

    /// Why there must not be another attempt to open a terminal. The waiting between two can be long, and a person may
    /// have put the goal back meanwhile, so that another process starts it too.
    fn no_other_attempt(&self, goal: &str, before: &BTreeSet<OsString>) -> Option<String> {
        if self.stop.is_some_and(|stop| stop.load(Ordering::Relaxed)) {
            let why = "pefleet was told to end while it waited for Orca to find the new worktree";
            return Some(format!(
                "{why}. Nothing was started, and continue tries again"
            ));
        }
        // The later one goes on.
        if !self.launches(goal).is_subset(before) {
            return Some("another start of this goal has begun meanwhile".into());
        }
        match self.agent_of(goal) {
            Ok(None) => None,
            Ok(Some(agent)) => Some(still_runs(agent.pid)),
            Err(NoAnswer) => Some(NO_PROCESSES.into()),
        }
    }

    /// Open a terminal and type the line. The failure says whether the agent may run all the same.
    fn create(&self, worker: &str, dir: &Path, line: &str) -> Result<Place, (bool, String)> {
        let goal = worker.strip_prefix("pf-").unwrap_or(worker);
        let before = self.launches(goal);
        let top = top(dir);
        let (worktree, shown) = (worktree(&top), top.display());
        let (title, command) = (format!("--title={worker}"), format!("--command={line}"));
        // Never with `--focus`
        let args = ["terminal", "create", &worktree, &title, &command, "--json"];
        let begin = Instant::now();
        let mut attempt = 1;
        let answer = loop {
            match self.ask(&args, &self.limits.change()) {
                // Orca looks for new worktrees by itself, mostly within a second. For the first one of a repository it
                // has taken more than 4 seconds.
                Answer::Refused { code, .. } if code == "selector_not_found" => {
                    // Waiting does not help if a person has to do something first.
                    let todo = add(&top);
                    if attempt == 4 && main_checkout(&top).is_some_and(|main| self.lacks(&main)) {
                        let why = format!(
                            "Orca does not know {shown}. To repair it, {todo}. Then use continue. If you have just added it, Orca may only need more time"
                        );
                        return Err((false, why));
                    }
                    if attempt >= 4 && begin.elapsed() >= self.second * self.ready_secs {
                        let why = format!(
                            "Orca does not know {shown} yet. It may only need more time, and continue tries again. If Orca does not have the repository, {todo}"
                        );
                        return Err((false, why));
                    }
                }
                Answer::Refused {
                    message, untouched, ..
                } if untouched => return Err((false, beginning(&message))),
                Answer::Refused { message, .. } => {
                    return Err((true, format!("{}. {MAY_RUN}", beginning(&message))));
                }
                Answer::Silent(End::TimedOut) => {
                    return Err((true, too_late_to_tell("Orca", self.limits.change)));
                }
                Answer::Silent(_) => {
                    return Err((true, format!("{SILENT}. {MAY_RUN}")));
                }
                Answer::Done(answer) => break answer,
            }
            attempt += 1;
            sleep(self.second);
            if let Some(why) = self.no_other_attempt(goal, &before) {
                return Err((false, why));
            }
        };
        let terminal = &answer["terminal"];
        let Some(handle) = terminal["handle"].as_str() else {
            let answer = beginning(&answer.to_string());
            return Err((true, format!("it does not say which one it is: {answer}")));
        };
        Ok(Place {
            pane: Some(handle.into()),
            workspace: Some(terminal["ptyId"].as_str().unwrap_or_default().into()),
        })
    }
}

impl Terminal for Orca {
    /// Orca answers this question without being started by it.
    fn look(&self, probe: &Probe) -> Look {
        let name = self.program.path.to_string_lossy();
        if self.program.find().is_none() {
            let install = "install Orca, and its command line from its settings";
            return Look::obstacle(not_found(&name), install);
        }
        let status = match self.ask(&["status", "--json"], probe) {
            Answer::Done(status) => status,
            Answer::Refused { message, .. } => {
                let why = format!("Orca does not answer: {}", beginning(&message));
                return Look::obstacle(why, "see whether `orca status` works in this terminal");
            }
            Answer::Silent(end) => {
                let why = match end {
                    End::TimedOut => too_late("Orca", probe.limit),
                    _ => SILENT.into(),
                };
                return Look::obstacle(why, "see whether `orca status` works in this terminal");
            }
        };
        let runtime = &status["runtime"];
        if runtime["reachable"] != true {
            return Look::obstacle("Orca is not running", "start Orca, and leave it running");
        }
        let fine = match runtime["appVersion"].as_str() {
            Some(version) => format!("Orca {version}"),
            None => "Orca".into(),
        };
        // Goals with another directory have another repository, and nobody has asked about those.
        let top = top(&self.cwd);
        match self.ask(&["worktree", "show", &worktree(&top), "--json"], probe) {
            Answer::Done(_) => Look::Fine(fine),
            Answer::Refused { code, .. } if code == "selector_not_found" => {
                Look::obstacle(format!("Orca does not know {}", top.display()), add(&top))
            }
            _ => Look::Unclear(format!(
                "{fine} does not say whether it knows {}. No worker can start there without",
                top.display()
            )),
        }
    }

    fn refuses(&self, launch: &LaunchSpec) -> Option<String> {
        let why = reports::unsuitable(launch).or_else(|| {
            let mut args = launch.args.iter();
            args.find_map(|arg| {
                Some(format!(
                    "cannot have the argument {arg}: it has {}",
                    unwritable(arg)?
                ))
            })
        });
        why.map(|why| format!("workers in Orca {why}"))
    }

    fn open(&self, opening: &Opening) -> Result<Place, StartError> {
        if let Some(why) = self.refuses(opening.launch) {
            return Err(why.into());
        }
        // An agent can be there without anybody knowing its terminal: the answer to the last attempt was lost, or the
        // goal was removed and added again.
        let goal = goal(&opening.old);
        let found = self.agent_of(goal);
        let found = found.map_err(|NoAnswer| StartError::Passing {
            why: NO_PROCESSES.into(),
            may_run: false,
        })?;
        if let Some(Found { pid, .. }) = found {
            return Err(still_runs(pid).into());
        }
        let (agent, launch) = self.reports.prepare(goal, &opening.launch.kind)?;
        let line = self.line(opening.dir, &agent, &launch, &opening.launch.args);
        let created = line
            .map_err(|why| (false, why))
            .and_then(|line| self.create(opening.old.name, opening.dir, &line));
        let Place { pane, workspace } = created.map_err(|(may_run, why)| {
            if !may_run {
                launch.remove();
            }
            format!("cannot create a terminal in Orca: {why}")
        })?;
        // Nobody needs the reports of the old one any more.
        if let Some(address) = Address::of(opening.old.place) {
            self.launch(goal, &address).remove();
        }
        let (handle, pty) = (pane.unwrap_or_default(), workspace.unwrap_or_default());
        Ok(Place {
            workspace: Some(format!("{handle}:{}:{pty}", launch.name())),
            pane: Some(handle),
        })
    }

    /// The shell starts the agent. Wait until both the hooks and the list say that it accepts input.
    fn wait_for_input(&self, worker: &Worker) -> Result<(), StartError> {
        let mut silent = 0;
        self.reports
            .wait_until_ready(self.ready_secs, self.second, || {
                let spot = match self.spot(worker) {
                    // It may not know for a moment which terminals there are.
                    Err(NoAnswer) | Ok(Some(Whereabouts::Lost(_))) if silent < 2 => {
                        silent += 1;
                        return Ok(NOTHING_SEEN);
                    }
                    Ok(Some(Whereabouts::Lost(pid))) => {
                        return Err(
                            format!("Orca has lost the terminal of the agent (PID {pid})").into(),
                        );
                    }
                    Ok(Some(Whereabouts::Here(spot))) => Some(spot),
                    Ok(None) => None,
                    Err(NoAnswer) => {
                        let why = format!("cannot start the agent: {SILENT}");
                        return Err(StartError::Passing { why, may_run: true });
                    }
                };
                silent = 0;
                let Some(spot) = spot else {
                    let handle = worker.place.pane().unwrap_or_default();
                    let words = self.last_lines_of(handle);
                    return Err(StartError::Ended {
                        why: format!("cannot start the agent: {words}"),
                        at_once: false,
                    });
                };
                Ok(self.look(&spot))
            })
    }

    /// The number of events serves as the marker.
    fn state(&self, worker: &Worker) -> Presence {
        match self.look_at(worker) {
            Err(NoAnswer) => Presence::NoAnswer,
            Ok(None) => Presence::Gone,
            Ok(Some((Whereabouts::Lost(pid), _))) => Presence::Alive {
                status: Status::Other(format!("its terminal is not known, PID {pid}")),
                marker: String::new(),
            },
            Ok(Some((_, look))) => Presence::Alive {
                status: look.status(),
                marker: look.events.len().to_string(),
            },
        }
    }

    fn send(&self, worker: &Worker, text: &str) -> SendAnswer {
        // Orca makes escape sequences harmless. But then they are still in the text.
        let plain = |c: &char| !c.is_control() || *c == '\n' || *c == '\t';
        let text: String = text.chars().filter(plain).collect();
        // Text that a person has begun to write would go with the request. They may be about to send it.
        let mut attempt = 1;
        let (spot, look) = loop {
            // Orca has an eye on dialogs as well, but not in every case. And it types into a shell without asking, and
            // wakes an agent that it has put to sleep.
            let (spot, look) = match self.look_at(worker) {
                Ok(Some((Whereabouts::Here(spot), look))) => (spot, look),
                Ok(Some((Whereabouts::Lost(_), _))) => return SendAnswer::Refused(LOST),
                Ok(None) => return SendAnswer::NotInFront,
                Err(NoAnswer) => return SendAnswer::NoAnswer,
            };
            if spot.agent.is_none() {
                return SendAnswer::NotInFront;
            }
            if look.status() == Status::Blocked {
                return SendAnswer::AtDialog;
            }
            match self.screen(&spot.handle) {
                Err(NoAnswer) => return SendAnswer::NoAnswer,
                Ok((_, None)) => break (spot, look),
                Ok((_, Some(why))) if attempt == 3 => return SendAnswer::Refused(why),
                Ok(_) => attempt += 1,
            }
            sleep(self.reports.pause);
        };
        let (terminal, text_arg) = (
            format!("--terminal={}", spot.handle),
            format!("--text={text}"),
        );
        let args = ["terminal", "send", &terminal, &text_arg, "--enter"];
        let args = [&args[..], &["--wait-submit=5", "--json"]].concat();
        match self.ask(&args, &self.limits.change()) {
            // Without that, the text can be there and only Enter is missing: Orca looks at the agent again in between.
            Answer::Refused {
                code,
                untouched: true,
                ..
            } => {
                return match &*code {
                    "agent_prompt_blocked" => SendAnswer::AtDialog,
                    _ => SendAnswer::CannotType,
                };
            }
            Answer::Refused { .. } => {}
            // Whatever Orca says about it, only the agent knows what it got.
            Answer::Done(_) | Answer::Silent(_) => {}
        }
        spot.launch
            .wait_for(look.events.len(), &text, self.verify, self.settle)
    }

    /// The screen alone can break a long line, or lose one in a long answer. It is gone with the terminal, but what the
    /// agent has reported is not.
    fn read(&self, worker: &Worker) -> Option<String> {
        let Some(address) = Address::of(worker.place) else {
            return Some(String::new());
        };
        let screen = match self.find(&address).ok()? {
            Some(handle) => self.screen(&handle).ok()?.0,
            None => String::new(),
        };
        Some(self.launch(goal(worker), &address).with_messages(screen))
    }

    /// Not with the messages of the agent: they are not why it ended.
    fn last_words(&self, worker: &Worker) -> String {
        let address = Address::of(worker.place);
        let words = address.map(|address| self.last_lines_of(address.handle));
        words.unwrap_or_default().trim_end().into()
    }

    fn process_group(&self, worker: &Worker) -> Option<u32> {
        let address = Address::of(worker.place)?;
        let agent = self.agent(&self.launch(goal(worker), &address)).ok()??;
        agent.in_front.then_some(agent.group)
    }

    /// Without a place, the agent is known only from the arguments of its process, which name the goal.
    fn namesake(&self, worker: &Worker) -> Result<Option<Namesake>, NoAnswer> {
        if Address::of(worker.place).is_some() {
            return Ok(None);
        }
        let agent = self.agent_of(goal(worker))?;
        Ok(agent.map(|agent| Namesake {
            place: format!("with the PID {}", agent.pid),
            dirs: vec![],
        }))
    }

    fn close(&self, workspace: &str) -> bool {
        let Some(address) = Address::parse(workspace) else {
            return false;
        };
        let Ok(Some(handle)) = self.find(&address) else {
            return false;
        };
        // Only this one, and not its tab: a person may have split it.
        let args = [
            "terminal",
            "close",
            &format!("--terminal={handle}"),
            "--json",
        ];
        let Answer::Done(_) = self.ask(&args, &self.limits.change()) else {
            return false;
        };
        let Some(launch) = self.launch_of_any(&address) else {
            return true;
        };
        // Its reports are the trace of an agent that has not ended, so they stay then.
        let goal = launch.dir.parent().and_then(Path::file_name);
        let goal = goal.unwrap_or_default().to_string_lossy();
        let closed = matches!(self.left_of(&goal, &launch), Ok(None));
        if closed {
            launch.remove();
        }
        closed
    }

    fn notify(&self, title: &str, body: &str) -> Result<(), String> {
        let probe = &self.limits.question();
        desktop::show(&self.osascript, &self.notify_send, probe, title, body)
    }

    fn cannot_notify(&self) -> Option<Obstacle> {
        desktop::obstacle(&self.osascript, &self.notify_send)
    }

    fn how_to_look(&self, place: &Place) -> Option<String> {
        let handle = Address::of(place)?.handle;
        let program = self.program.path.to_string_lossy();
        Some(format!("{program} terminal switch --terminal {handle}"))
    }
}
