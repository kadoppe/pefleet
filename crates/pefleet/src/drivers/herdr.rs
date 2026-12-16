//! Workers in Herdr, which finds an agent by its name.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::thread::sleep;
use std::time::Duration;

use serde_json::Value;

use super::program::{End, Outputs, Program};
use super::terminals::{Kind, Needs};
use super::{
    AT_A_DIALOG, FoundAgent, Handover, LaunchSpec, Limits, Look, Namesake, NoAnswer, Obstacle,
    Opening, Place, Presence, Probe, SendAnswer, StartError, Status, Terminal, Worker, beginning,
    found, json, last_lines, not_found, program::text, told, too_late, with_version,
};

pub const KIND: Kind = Kind {
    name: "herdr",
    settings: &[("PEFLEET_HERDR", "herdr"), ("PEFLEET_STTY", "stty")],
    marks: &["HERDR_"],
    build,
};

fn build(needs: &Needs) -> Result<Box<dyn Terminal>, String> {
    let inside = needs.environment.get(OsStr::new("HERDR_ENV"));
    Ok(Box::new(Herdr {
        program: needs.terminal("PEFLEET_HERDR"),
        read_lines: needs.values.count("PEFLEET_READ_LINES")?,
        limits: needs.limits(),
        handover_limit: Duration::from_secs(10),
        stop: needs.stop,
        inside: inside.is_some_and(|value| value == "1"),
        ps: needs.program("PEFLEET_PS"),
        stty: needs.program("PEFLEET_STTY"),
        ready_secs: 60,
        second: Duration::from_secs(1),
    }))
}

pub struct Herdr {
    pub program: Program,
    /// How many lines of output to read.
    pub read_lines: u32,
    pub limits: Limits,
    /// The time limit for finding and renaming an agent. Those run while the queue is locked, so a
    /// Herdr that does not answer must not hold them for long.
    pub handover_limit: Duration,
    /// Set when pefleet is told to end, to end these two as well. They do not get its signals.
    pub stop: Option<&'static AtomicBool>,
    /// Was pefleet started in one of its panes?
    pub inside: bool,
    pub ps: Program,
    pub stty: Program,
    /// How many rounds to wait for an agent to read its terminal
    pub ready_secs: u32,
    /// How long such a round is. Only tests want another value than a second.
    pub second: Duration,
}

/// Who would get what is typed into the pane of a worker
#[derive(Clone, Copy)]
enum Reader {
    Agent,
    /// The agent is in the foreground, but it does not read yet. The terminal keeps what is typed now, and the shell
    /// gets it if the agent ends before that.
    NobodyYet,
    /// There is no agent, or the shell of the pane is in the foreground.
    Shell,
    Unknown,
}

const READS_NOTHING: &str = "the agent does not read its terminal (prompt not sent)";
const WHO_READS: &str = "cannot tell whether the agent reads its terminal, see whether `ps` and `stty` work (prompt not sent)";
const SILENT: &str = "Herdr does not answer";

/// Herdr has no other way to get a request than as an argument of its command. Linux allows 128 KiB for one. On macOS,
/// all arguments and the environment share 1 MiB.
const TOO_LONG: &str = if cfg!(target_os = "linux") {
    "Herdr gets it as an argument, and Linux allows less than 128 KiB for one"
} else {
    "Herdr takes less than 1 MiB with what goes with it, and line breaks and quotes count twice"
};
/// The server of Herdr takes a line of JSON with at most this many bytes, and closes the connection at a longer one
/// (`MAX_INITIAL_REQUEST_BYTES`, read in the source of 0.9.5).
const LONGEST_LINE: usize = 1024 * 1024;
/// More than enough for what stands in that line beside the text
const AROUND_TEXT: usize = 1024;

/// Is the text too long for the server? In JSON, a line break or a quote takes two bytes.
fn is_too_long(text: &str) -> bool {
    Value::from(text).to_string().len() + AROUND_TEXT > LONGEST_LINE
}

impl Herdr {
    /// What Herdr knows about the agent. `None` if it says that there is none.
    fn agent(&self, worker: &Worker) -> Result<Option<Value>, NoAnswer> {
        let args = ["agent", "get", worker.name];
        let said = self.program.outputs(&args, &self.limits.question());
        let answer = json(&text(&said.out), "/result/agent");
        match found(&answer, "/result/agent") {
            Some(_) => Ok(Some(answer)),
            None if is_unknown(&said) => Ok(None),
            None => Err(NoAnswer),
        }
    }

    /// Herdr calls an agent idle and ready if its process has been there for 3 seconds and the screen shows nothing
    /// that Herdr knows. An agent that is slow to start looks like that too, and it can still end with an error. So
    /// the terminal is asked whether it hands over single keys. Whoever draws an input line of their own wants that,
    /// and it is off while a program starts. A shell at its prompt wants it too, so the foreground counts as well.
    fn reader(&self, worker: &Worker) -> Result<Reader, NoAnswer> {
        let Some(agent) = self.agent(worker)? else {
            return Ok(Reader::Shell);
        };
        let Some(pane) = pane_of(&agent).or(worker.place.pane().map(String::from)) else {
            return Err(NoAnswer);
        };
        let info = self.process_info(&pane);
        let of = |field| found(&info, &format!("/result/process_info/{field}"));
        let (Some(shell), Some(group)) = (of("shell_pid"), of("foreground_process_group_id"))
        else {
            return Err(NoAnswer);
        };
        if shell == group && !is_agent_itself(&agent, &info, &shell) {
            return Ok(Reader::Shell);
        }
        let question = &self.limits.question();
        let (end, tty) = self.ps.limited(&["-o", "tty=", "-p", &shell], question);
        let tty = tty.trim();
        if end != End::Exited(0) || tty.is_empty() || tty.starts_with('?') {
            return Ok(Reader::Unknown);
        }
        let tty = format!("/dev/{tty}");
        // The first is for macOS, the second for Linux, and for macOS if GNU's comes first in the PATH.
        for option in ["-f", "-F"] {
            let (end, modes) = self.stty.limited(&[option, &tty, "-a"], question);
            if end != End::Exited(0) {
                continue;
            }
            for mode in modes.split([' ', '\t', '\n', ';']) {
                match mode {
                    "-icanon" => return Ok(Reader::Agent),
                    "icanon" => return Ok(Reader::NobodyYet),
                    _ => {}
                }
            }
        }
        Ok(Reader::Unknown)
    }

    /// Wait as long as the agent is there and does not read yet.
    fn wait_for_reader(&self, worker: &Worker) -> Result<Reader, NoAnswer> {
        for _ in 0..self.ready_secs {
            match self.reader(worker)? {
                Reader::NobodyYet => sleep(self.second),
                reader => return Ok(reader),
            }
        }
        Ok(Reader::NobodyYet)
    }

    /// Does the shell of a pane wait for a command? Without an agent that Herdr knows, something can run there all the
    /// same, such as an agent that is slow to start.
    fn is_free(&self, pane: &str) -> Result<bool, NoAnswer> {
        let info = self.process_info(pane);
        let of = |field| found(&info, &format!("/result/process_info/{field}"));
        match (of("shell_pid"), of("foreground_process_group_id")) {
            (Some(shell), Some(group)) => Ok(shell == group),
            _ => Err(NoAnswer),
        }
    }

    fn not_started(&self, why: &str, worker: &Worker) -> String {
        match &*self.last_words(worker) {
            "" => format!("cannot start the agent: {why}"),
            words => format!("cannot start the agent: {why}: {words}"),
        }
    }

    fn process_info(&self, pane: &str) -> Value {
        let args = ["pane", "process-info", "--pane", pane];
        let said = self.program.outputs(&args, &self.limits.question());
        json(&text(&said.out), "/result/process_info")
    }

    /// The screen of a pane, whether there is an agent or not
    fn screen(&self, pane: &str) -> String {
        let lines = self.read_lines.to_string();
        let args = ["pane", "read", pane, "--source"];
        let args = [&args[..], &["recent-unwrapped", "--lines", &lines]].concat();
        let said = self.program.outputs(&args, &self.limits.question());
        match said.end {
            End::Exited(0) => text(&said.out),
            _ => String::new(),
        }
    }

    /// Both outputs, and whether the call succeeded within the limit.
    fn handover_call(&self, args: &[&str]) -> (bool, String) {
        let probe = Probe {
            scratch: &self.limits.scratch,
            limit: self.handover_limit,
            stop: self.stop,
        };
        let (end, answer) = self.program.limited(args, &probe);
        (end == End::Exited(0), answer.trim_end().into())
    }
}

fn error_code(answer: &str) -> Option<String> {
    found(&json(answer, "/error/code"), "/error/code").filter(|code| !code.is_empty())
}

/// The error in an answer. There may be warnings before it.
fn error_in(said: &Outputs) -> Option<String> {
    [&said.err, &said.out].into_iter().find_map(|answer| {
        let answer = text(answer);
        error_code(&answer).or_else(|| answer.lines().find_map(error_code))
    })
}

/// Herdr has no agent with this name. Any other error says nothing about the agent.
fn is_unknown(said: &Outputs) -> bool {
    error_in(said).is_some_and(|code| code == "agent_not_found")
}

/// The pane in which an agent is now. A person may have moved it.
fn pane_of(agent: &Value) -> Option<String> {
    found(agent, "/result/agent/pane_id").filter(|pane| !pane.is_empty())
}

/// Is the first process of the pane the agent, and no shell? So it is after `exec claude`, for an agent that somebody
/// else has started. No shell comes back when that one ends.
fn is_agent_itself(agent: &Value, info: &Value, first: &str) -> bool {
    let kind = found(agent, "/result/agent/agent").filter(|kind| !kind.is_empty());
    let processes = info.pointer("/result/process_info/foreground_processes");
    let (Some(kind), Some(processes)) = (kind, processes.and_then(Value::as_array)) else {
        return false;
    };
    let mut processes = processes.iter();
    let process = processes.find(|process| found(process, "/pid").as_deref() == Some(first));
    process.is_some_and(|process| {
        let names = ["/name", "/argv0", "/cmdline"].map(|field| found(process, field));
        let mut words = names
            .iter()
            .flatten()
            .flat_map(|name| name.split_whitespace());
        words.any(|word| word.rsplit('/').next() == Some(&*kind))
    })
}

/// What the last command has printed, on the screen of a shell that shows its prompt again. `None` if no prompt is
/// recognized: the last line has to be one, and the line of the command has to begin in the same way.
fn printed_last(screen: &str) -> Option<String> {
    let lines: Vec<&str> = screen.trim().lines().map(str::trim).collect();
    let (prompt, lines) = lines.split_last()?;
    let is_command =
        |line: &&str| !prompt.is_empty() && line.len() > prompt.len() && line.starts_with(prompt);
    let command = lines.iter().rposition(is_command)?;
    let (mut above, mut printed) = (&lines[..command], &lines[command + 1..]);
    // A prompt can have more lines above that. After several attempts, the same error stands above those of the
    // command too, so an empty line ends them, and one line always stays.
    while let Some((line, rest)) = above.split_last()
        && let Some((last, before)) = printed.split_last()
        && !line.is_empty()
        && !before.is_empty()
        && last.starts_with(line)
    {
        (above, printed) = (rest, before);
    }
    Some(printed.join("\n").trim().into())
}

fn error_of(answer: &str) -> String {
    error_code(answer).unwrap_or_else(|| match answer {
        "" => "no answer from Herdr".into(),
        _ => beginning(answer),
    })
}

impl Terminal for Herdr {
    /// This call goes the same way as those of a launch.
    fn look(&self, probe: &Probe) -> Look {
        let start = "start Herdr, and run pefleet inside one of its panes";
        if self.program.find().is_none() {
            let name = self.program.path.to_string_lossy();
            let repair = format!("install Herdr (https://herdr.dev), then {start}");
            return Look::obstacle(not_found(&name), repair);
        }
        let (end, out) = self.program.limited(&["workspace", "list"], probe);
        if end == End::TimedOut {
            let why = format!("Herdr did not answer within {}s", probe.limit.as_secs());
            return Look::obstacle(why, start);
        }
        if end != End::Exited(0) || found(&json(&out, "/result"), "/result").is_none() {
            return Look::obstacle(format!("Herdr does not answer: {}", error_of(&out)), start);
        }
        if !self.inside {
            return Look::Unclear("Herdr answers, but pefleet was not started inside one of its panes, which has never been tried. Start it there".into());
        }
        Look::Fine(with_version("Herdr", &self.program, &["--version"], probe))
    }

    fn open(&self, opening: &Opening) -> Result<Place, StartError> {
        let dir = opening.dir.to_string_lossy();
        let args = ["workspace", "create", "--cwd", &dir, "--label"];
        let args = [&args[..], &[opening.label, "--no-focus"]].concat();
        let (end, out) = self.program.limited(&args, &self.limits.change());
        let answer = json(&out, "/result/root_pane/pane_id");
        let pane = found(&answer, "/result/root_pane/pane_id").filter(|pane| !pane.is_empty());
        if pane.is_none() {
            if end == End::TimedOut {
                let why = too_late("Herdr", self.limits.change);
                return Err(format!("cannot create a workspace: {why}").into());
            }
            return Err(format!("cannot create a workspace: {}", beginning(&out)).into());
        }
        let workspace = found(&answer, "/result/workspace/workspace_id").unwrap_or_default();
        Ok(Place {
            pane,
            workspace: Some(workspace),
        })
    }

    /// The shell stays when an agent ends, so the same pane can have the next one.
    fn open_again(&self, opening: &Opening) -> Result<Place, StartError> {
        let place = opening.old.place;
        let still = |why: &str| StartError::Passing {
            why: format!("cannot start the agent again: {why}"),
            may_run: true,
        };
        match self.is_free(place.pane().unwrap_or_default()) {
            Ok(true) => Ok(place.clone()),
            Ok(false) => Err(still("something runs in its pane")),
            Err(NoAnswer) => Err(still(SILENT)),
        }
    }

    /// Herdr finds the workspace that is already open in this worktree and lists it under the one of
    /// the repository. Opening the worktree without creating the workspace first would start at its
    /// top, even if the goal works in a subdirectory.
    fn file_under(&self, label: &str, repo: &Path, worktree: &Path) -> Result<(), String> {
        let (repo, worktree) = (repo.to_string_lossy(), worktree.to_string_lossy());
        let args = ["worktree", "open", "--cwd", &repo, "--path", &worktree];
        let args = [&args[..], &["--label", label, "--no-focus"]].concat();
        if self.program.finish(&args, &self.limits.change()) == End::Exited(0) {
            return Ok(());
        }
        Err("Herdr could not list the workspace under its repository".into())
    }

    fn start(&self, worker: &Worker, launch: &LaunchSpec) -> Result<(), StartError> {
        let pane = worker.place.pane().unwrap_or_default();
        let mut args = vec!["agent", "start", worker.name, "--kind", &launch.kind];
        args.extend(["--pane", pane]);
        let own = launch.all_args();
        if !own.is_empty() {
            args.push("--");
            args.extend(own.iter().map(String::as_str));
        }
        let (end, out) = self.program.limited(&args, &self.limits.change());
        if end == End::Exited(0) {
            return self.wait_for_input(worker);
        }
        if end == End::TimedOut {
            // The agent may be running, and another attempt would type into it.
            let why = too_late("Herdr", self.limits.change);
            return Err(StartError::Passing {
                why: format!("cannot start the agent: {why}"),
                may_run: true,
            });
        }
        Err(match error_code(&out) {
            // The agent is up but sits at a dialog. Another attempt would type into that.
            Some(code) if code == "agent_not_ready" => StartError::Final(AT_A_DIALOG.into()),
            code => {
                // If it ended at once, Herdr only says that the time is over.
                let ended = ["timeout", "agent_start_failed", "agent_name_not_found"];
                let why = code.unwrap_or_else(|| beginning(&out));
                match ended.contains(&&*why) {
                    // Something may be slow to start in there, and another attempt would type into it.
                    true if self.is_free(pane) != Ok(true) => StartError::Passing {
                        why: self.not_started(&why, worker),
                        may_run: true,
                    },
                    true => StartError::Ended {
                        why: self.not_started(&why, worker),
                        at_once: true,
                    },
                    false => StartError::Retry(format!("cannot start the agent: {why}")),
                }
            }
        })
    }

    fn wait_for_input(&self, worker: &Worker) -> Result<(), StartError> {
        Err(match self.wait_for_reader(worker) {
            Ok(Reader::Agent) => return Ok(()),
            // It did run, so it would end again at once.
            Ok(Reader::Shell) => StartError::Ended {
                why: self.not_started("it has ended", worker),
                at_once: false,
            },
            Ok(Reader::NobodyYet) => StartError::Final(format!(
                "the agent did not accept input within {}s",
                self.ready_secs
            )),
            Ok(Reader::Unknown) => StartError::Final(WHO_READS.into()),
            Err(NoAnswer) => StartError::Passing {
                why: format!("cannot start the agent: {SILENT}"),
                may_run: true,
            },
        })
    }

    fn state(&self, worker: &Worker) -> Presence {
        let answer = match self.agent(worker) {
            Ok(Some(answer)) => answer,
            Ok(None) => return Presence::Gone,
            Err(NoAnswer) => return Presence::NoAnswer,
        };
        let status = found(&answer, "/result/agent/agent_status");
        Presence::Alive {
            status: Status::from_word(status.as_deref().unwrap_or("null")),
            marker: found(&answer, "/result/agent/state_change_seq").unwrap_or_else(|| "0".into()),
        }
    }

    /// Herdr looks once more at who is in the foreground, right before it types. So an agent that ends after the
    /// question here does not get the request typed into its shell, unless it ends within the moment that follows.
    fn send(&self, worker: &Worker, text: &str) -> SendAnswer {
        if is_too_long(text) {
            return SendAnswer::TooLong(TOO_LONG);
        }
        // No waiting here, as in `start`: a person may act on the goal meanwhile, and a new status of the agent would
        // look like a sign of the request.
        match self.reader(worker) {
            Ok(Reader::Agent) => {}
            Ok(Reader::Shell) => return SendAnswer::NotInFront,
            Ok(Reader::NobodyYet) => return SendAnswer::Refused(READS_NOTHING),
            Ok(Reader::Unknown) => return SendAnswer::Refused(WHO_READS),
            Err(NoAnswer) => return SendAnswer::NoAnswer,
        }
        let args = ["agent", "prompt", worker.name, text];
        let said = self.program.outputs(&args, &self.limits.change());
        match (said.end, error_in(&said).as_deref()) {
            (End::Exited(0) | End::TimedOut, _) => SendAnswer::from_end(said.end),
            (End::ArgumentsTooLong, _) => SendAnswer::TooLong(TOO_LONG),
            // It has typed nothing in these cases.
            (_, Some("agent_blocked")) => SendAnswer::AtDialog,
            (_, Some("agent_not_ready" | "agent_not_found")) => SendAnswer::NotInFront,
            _ => SendAnswer::from_end(said.end),
        }
    }

    fn read(&self, worker: &Worker) -> Option<String> {
        let lines = self.read_lines.to_string();
        let args = ["agent", "read", worker.name, "--source"];
        let args = [&args[..], &["recent-unwrapped", "--lines", &lines]].concat();
        let said = self.program.outputs(&args, &self.limits.question());
        if said.end == End::Exited(0) {
            return Some(text(&said.out));
        }
        // Without the agent there is nothing to read.
        is_unknown(&said).then(String::new)
    }

    /// The name of an agent goes away with it, so this reads the pane. `read` must not do that: in the shell, a
    /// request that was typed there would look like one that has arrived.
    fn last_words(&self, worker: &Worker) -> String {
        let now = self.agent(worker).ok().flatten();
        let pane = now.as_ref().and_then(pane_of);
        let Some(pane) = pane.or(worker.place.pane().map(String::from)) else {
            return String::new();
        };
        let pane = &*pane;
        let mut screen = self.screen(pane);
        if !screen.is_empty() && printed_last(&screen).is_none() {
            // The shell may be about to show its prompt.
            sleep(self.second);
            screen = self.screen(pane);
        }
        last_lines(&printed_last(&screen).unwrap_or(screen))
            .trim_end()
            .into()
    }

    fn process_group(&self, worker: &Worker) -> Option<u32> {
        let pane = worker.place.pane()?;
        let group = "/result/process_info/foreground_process_group_id";
        found(&self.process_info(pane), group)?.parse().ok()
    }

    /// The name of an agent goes away when it ends or when a person renames it, a person can have another agent next to
    /// it, and an agent can be moved to another workspace. So this looks at all agents.
    fn stranger(&self, worker: &Worker) -> Result<Option<String>, NoAnswer> {
        let Some(place) = worker.place.workspace() else {
            return Ok(None);
        };
        let said = self
            .program
            .outputs(&["agent", "list"], &self.limits.question());
        let answer = json(&text(&said.out), "/result/agents");
        let agents = answer.pointer("/result/agents").and_then(Value::as_array);
        for agent in agents.ok_or(NoAnswer)? {
            let is_worker = agent["name"] == worker.name;
            let now = agent["workspace_id"].as_str().ok_or(NoAnswer)?;
            if is_worker && now != place {
                return Ok(Some(format!(
                    "its worker is in another workspace now ({now})"
                )));
            }
            if !is_worker && now == place {
                let pane = agent["pane_id"].as_str().unwrap_or(now);
                return Ok(Some(format!("another agent is in its place ({pane})")));
            }
        }
        Ok(None)
    }

    fn namesake(&self, worker: &Worker) -> Result<Option<Namesake>, NoAnswer> {
        let Some(agent) = self.agent(worker)? else {
            return Ok(None);
        };
        let pane = pane_of(&agent);
        if pane.is_some() && pane.as_deref() == worker.place.pane() {
            return Ok(None);
        }
        let dirs = ["foreground_cwd", "cwd"].map(|field| {
            let dir = found(&agent, &format!("/result/agent/{field}"));
            dir.filter(|dir| !dir.is_empty()).map(PathBuf::from)
        });
        let pane = pane.unwrap_or_else(|| "that Herdr does not name".into());
        Ok(Some(Namesake {
            place: format!("in the pane {pane}"),
            dirs: dirs.into_iter().flatten().collect(),
        }))
    }

    fn close(&self, workspace: &str) -> bool {
        let args = ["workspace", "close", workspace];
        self.program.finish(&args, &self.limits.change()) == End::Exited(0)
    }

    fn notify(&self, title: &str, body: &str) -> Result<(), String> {
        let args = ["notification", "show", title, "--body", body];
        let args = [&args[..], &["--sound", "request"]].concat();
        let probe = self.limits.question();
        let (end, out) = match self.program.limited(&args, &probe) {
            // It has not run, because its answer has no place. The notification matters more.
            (End::NoDirectory, _) => (self.program.finish(&args, &probe), String::new()),
            answer => answer,
        };
        told(&self.program, end, &probe)?;
        // It is a success for Herdr too if pop-ups are switched off, or if nobody looks at it.
        let answer = json(&out, "/result/reason");
        let shown = answer
            .pointer("/result/shown")
            .and_then(|shown| shown.as_bool());
        let reason = found(&answer, "/result/reason").unwrap_or_default();
        // These two pass: another notification was there just before, and the next one can be shown.
        let passes = ["rate_limited", "busy"].contains(&&*reason);
        if shown == Some(false) && !passes {
            return Err(format!("Herdr has not shown it ({reason})"));
        }
        Ok(())
    }

    fn cannot_notify(&self) -> Option<Obstacle> {
        self.program.find().is_none().then(|| Obstacle {
            why: not_found(&self.program.path.to_string_lossy()),
            repair: "install Herdr (https://herdr.dev)".into(),
        })
    }

    fn name_tab(
        &self,
        variable: &dyn Fn(&str) -> Option<String>,
        name: &str,
    ) -> Option<Result<(), String>> {
        let tab = variable("HERDR_TAB_ID").filter(|tab| !tab.is_empty())?;
        Some(match self.handover_call(&["tab", "rename", &tab, name]) {
            (true, _) => Ok(()),
            (false, out) => Err(error_of(&out)),
        })
    }

    fn handover(&self) -> Option<&dyn Handover> {
        Some(self)
    }
}

/// Without a name, take the present one away.
fn rename_words<'a>(target: &'a str, name: Option<&'a str>) -> [&'a str; 4] {
    ["agent", "rename", target, name.unwrap_or("--clear")]
}

impl Handover for Herdr {
    fn title(&self) -> &'static str {
        "Herdr"
    }

    fn find(&self, target: &str) -> Result<FoundAgent, String> {
        let (answered, out) = self.handover_call(&["agent", "get", target]);
        let answer = json(&out, "/result/agent");
        if !answered || found(&answer, "/result/agent").is_none() {
            return Err(error_of(&out));
        }
        let of = |field: &str| {
            found(&answer, &format!("/result/agent/{field}")).filter(|text| !text.is_empty())
        };
        Ok(FoundAgent {
            name: of("name"),
            pane: of("pane_id"),
            status: Status::from_word(of("agent_status").as_deref().unwrap_or("null")),
            dir: of("foreground_cwd").or_else(|| of("cwd")).map(Into::into),
        })
    }

    fn rename(&self, target: &str, name: Option<&str>) -> Result<(), String> {
        match self.handover_call(&rename_words(target, name)) {
            (true, _) => Ok(()),
            (false, out) => Err(error_of(&out)),
        }
    }

    fn undo(&self, target: &str, name: Option<&str>) -> String {
        format!("herdr {}", rename_words(target, name).join(" "))
    }

    fn end(&self, pane: &str) -> String {
        format!("herdr pane close {pane}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ERROR: &str = "error: argument 'auto' is invalid.";

    #[test]
    fn last_command_is_found_by_the_prompt() {
        let two_lines = format!(
            "repo on main\n❯ claude --x auto\n{ERROR}\n\nrepo on main\n❯ claude --x auto\n{ERROR}\n\nrepo on main took 5s\n❯\n"
        );
        assert_eq!(printed_last(&two_lines).as_deref(), Some(ERROR));
        let one_line = format!("welcome\nme@here $ claude --x auto\none\n{ERROR}\nme@here $ ");
        assert_eq!(printed_last(&one_line), Some(format!("one\n{ERROR}")));
    }

    #[test]
    fn without_a_prompt_nothing_is_known() {
        assert_eq!(printed_last(&format!("$ claude --x auto\n{ERROR}")), None);
        assert_eq!(printed_last(""), None);
    }
}
