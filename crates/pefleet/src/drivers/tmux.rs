//! Workers in tmux, each in a session of its own, on a server that only pefleet uses.
//!
//! tmux knows panes and not what the agent in them does. That comes from the agent, see [`super::reports`].
//!
//! A worker is found by a mark on its pane, the directory of its launch. The number of a pane would not do: a new
//! server gives out the same ones again. Nor would the name of the session, which a person can change, and which an
//! old worker may still have.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

use super::processes::Processes;
use super::program::{End, Program, text};
use super::reports::{self, Launch, Listed, Reports};
use super::terminals::{self, Kind, Needs};
use super::{
    AT_A_DIALOG, LaunchSpec, Limits, Look, NoAnswer, Obstacle, Opening, Place, Presence, Probe,
    SendAnswer, StartError, Status, Terminal, Worker, beginning, desktop, last_lines, last_words,
    not_found, too_late, too_late_to_tell,
};

/// The first version that takes `*` in `update-environment`. An older one would not say so, and the worker would
/// get the environment of the server.
const OLDEST: [u32; 2] = [3, 2];

const SILENT: &str = "tmux does not answer";
/// What it says if there is no server: the first with a socket that an old server has left, the second without one.
/// Every other error leaves open whether there is a worker.
const NO_SERVER: [&str; 2] = ["no server running", "(No such file or directory)"];

pub const KIND: Kind = Kind {
    name: "tmux",
    settings: &[
        ("PEFLEET_TMUX", "tmux"),
        ("PEFLEET_TMUX_SERVER", ""),
        ("PEFLEET_TMUX_CONF", ""),
        ("PEFLEET_TMUX_READY_SECS", "60"),
        ("PEFLEET_TMUX_ENTER_DELAY", "0.3"),
    ],
    // Not `TMUX_TMPDIR`, which decides where the server is.
    marks: &["TMUX", "TMUX_PANE"],
    build,
};

fn build(needs: &Needs) -> Result<Box<dyn Terminal>, String> {
    let values = needs.values;
    let variable = |name: &str| needs.environment.get(OsStr::new(name)).cloned();
    let server = values.text("PEFLEET_TMUX_SERVER");
    if !server.is_empty() && !is_server(&server) {
        return Err(format!(
            "invalid PEFLEET_TMUX_SERVER: {server} (letters, digits, - and _, and not \"default\")"
        ));
    }
    let env = foreign_variables(needs.environment.keys().cloned());
    let mut program = needs.program("PEFLEET_TMUX");
    program.env.clone_from(&env);
    Ok(Box::new(Tmux {
        program,
        server: match server.is_empty() {
            true => server_for(needs.home),
            false => server,
        },
        conf: match values.path("PEFLEET_TMUX_CONF") {
            none if none.as_os_str().is_empty() => "/dev/null".into(),
            conf => needs.cwd.join(conf),
        },
        reports: Reports {
            workers: needs.workers.into(),
            pefleet: needs.executable.into(),
            search_path: variable("PATH").unwrap_or_default(),
            config_dir: variable("CLAUDE_CONFIG_DIR"),
            env,
            limit: Duration::from_secs(10),
            pause: Duration::from_millis(500),
        },
        ps: needs.program("PEFLEET_PS"),
        limits: needs.limits(),
        read_lines: values.count("PEFLEET_READ_LINES")?,
        ready_secs: values.count("PEFLEET_TMUX_READY_SECS")?,
        enter_delay: values.seconds("PEFLEET_TMUX_ENTER_DELAY")?,
        verify: Duration::from_secs(values.count("PEFLEET_VERIFY_SECS")?),
        settle: Duration::from_millis(500),
        second: Duration::from_secs(1),
        osascript: Program::new("osascript"),
        notify_send: Program::new("notify-send"),
    }))
}

pub struct Tmux {
    pub program: Program,
    /// The name of the server for new workers. Those that exist have theirs in their place.
    pub server: String,
    /// The configuration file. It counts when a server starts.
    pub conf: PathBuf,
    pub reports: Reports,
    pub ps: Program,
    pub limits: Limits,
    pub read_lines: usize,
    /// How many rounds to wait for a started agent to accept input
    pub ready_secs: u32,
    /// The time between pasting a prompt and pressing Enter
    pub enter_delay: Duration,
    /// How long to wait for the agent to report a prompt
    pub verify: Duration,
    /// After that report: how long somebody has to stop the agent, which would take the prompt back
    pub settle: Duration,
    /// How long a round of `ready_secs` is. Only tests want another value than a second.
    pub second: Duration,
    /// tmux has no notifications of its own.
    pub osascript: Program,
    pub notify_send: Program,
}

/// What the queue stores as the workspace: `<server>:<session>:<launch>`. The server is in it so that a worker is
/// still found after the setting has changed.
struct Address<'a> {
    server: &'a str,
    session: &'a str,
    launch: &'a str,
}

impl<'a> Address<'a> {
    fn parse(workspace: &'a str) -> Option<Self> {
        let mut parts = workspace.split(':').filter(|part| !part.is_empty());
        let (server, session, launch) = (parts.next()?, parts.next()?, parts.next()?);
        parts.next().is_none().then_some(Address {
            server,
            session,
            launch,
        })
    }

    fn of(place: &'a Place) -> Option<Self> {
        Address::parse(place.workspace.as_deref()?)
    }
}

/// The pane of a worker
struct Pane {
    id: String,
    pid: String,
    dead: bool,
    launch: Launch,
}

/// The name of the goal, which is that of its directory too
fn goal<'a>(worker: &Worker<'a>) -> &'a str {
    worker.name.strip_prefix("pf-").unwrap_or(worker.name)
}

/// tmux takes a `;` at the end of an argument for the end of the command.
fn argument(text: &str) -> String {
    match text.strip_suffix(';') {
        Some(start) => format!(r"{start}\;"),
        None => text.into(),
    }
}

/// Text as one word for a shell
fn word(text: &str) -> String {
    let plain = |c: char| c.is_alphanumeric() || "/._-+@%:,".contains(c);
    match text.chars().all(plain) {
        true => text.into(),
        false => format!("'{}'", text.replace('\'', r"'\''")),
    }
}

/// A name for the server of a queue, so that two queues never meet: goals in them can have the same ID. It is
/// FNV-1a, because the hash of the standard library may change from one version to the next.
pub fn server_for(home: &Path) -> String {
    let home = home.canonicalize().unwrap_or_else(|_| home.into());
    let bytes = home.as_os_str().as_bytes();
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("pefleet-{:08x}", (hash >> 32) ^ (hash & 0xffff_ffff))
}

/// May the user call the server so? The default one is that of the user's own sessions.
pub fn is_server(name: &str) -> bool {
    let fine = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    !name.is_empty() && name != "default" && name.chars().all(fine)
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
            || reports::is_of_session(&name, in_session)
    };
    let foreign = names.into_iter().filter(is_foreign);
    foreign.map(|name| (name, None)).collect()
}

impl Tmux {
    fn args<'a>(&'a self, server: &'a str, args: &[&'a str]) -> Vec<OsString> {
        let mut all: Vec<OsString> = ["-u", "-L", server, "-f"].map(OsString::from).into();
        all.push(self.conf.clone().into());
        all.extend(args.iter().map(OsString::from));
        all
    }

    /// Change something. Tells how that ended.
    fn change(&self, server: &str, args: &[&str]) -> End {
        let args = self.args(server, args);
        self.program.finish(&args, &self.limits.change())
    }

    /// Clear something away that nobody needs any more.
    fn clear(&self, server: &str, args: &[&str]) {
        let args = self.args(server, args);
        self.program.finish(&args, &self.limits.question());
    }

    /// The pane with the mark of a launch. The directory may have another beginning than now, if `PEFLEET_HOME` was
    /// moved.
    fn find(&self, address: &Address, goal: Option<&str>) -> Result<Option<Pane>, NoAnswer> {
        let format = "#{pane_id}|#{pane_pid}|#{pane_dead}|#{@pefleet}";
        let args = self.args(address.server, &["list-panes", "-a", "-F", format]);
        let wanted = match goal {
            Some(goal) => Path::new("workers").join(goal).join(address.launch),
            None => address.launch.into(),
        };
        let said = self.program.outputs(&args, &self.limits.question());
        if said.end != End::Exited(0) {
            let why = text(&said.err);
            let none = NO_SERVER.iter().any(|known| why.contains(known));
            return if none { Ok(None) } else { Err(NoAnswer) };
        }
        let panes = text(&said.out);
        if panes.is_empty() {
            // A server without any pane ends. So the answer has been lost, for example because the disk is full.
            return Err(NoAnswer);
        }
        Ok(panes.lines().find_map(|line| {
            let mut fields = line.splitn(4, '|').map(String::from);
            let pane = Pane {
                id: fields.next()?,
                pid: fields.next()?,
                dead: fields.next()? == "1",
                launch: Launch {
                    dir: fields.next()?.into(),
                },
            };
            pane.launch.dir.ends_with(&wanted).then_some(pane)
        }))
    }

    /// The pane of a worker that is alive
    fn alive(&self, worker: &Worker) -> Result<Option<Pane>, NoAnswer> {
        let Some(address) = Address::of(worker.place) else {
            return Ok(None);
        };
        let pane = self.find(&address, Some(goal(worker)))?;
        Ok(pane.filter(|pane| !pane.dead))
    }

    /// The pane of a worker that is alive, and what the agent in it does. If that is unclear, look again a little
    /// later: one call that failed must not park a goal.
    fn look_at(&self, worker: &Worker) -> Result<Option<(Pane, reports::Look)>, NoAnswer> {
        let mut attempt = 1;
        loop {
            let Some(pane) = self.alive(worker)? else {
                return Ok(None);
            };
            let look = self.reports.look(&pane.launch, &pane.pid);
            if look.is_clear() || attempt == 3 {
                return Ok(Some((pane, look)));
            }
            attempt += 1;
            sleep(self.reports.pause);
        }
    }

    /// `None` if tmux does not answer
    fn screen(&self, address: &Address, pane: &Pane) -> Option<String> {
        let start = format!("-{}", self.read_lines);
        let capture = ["capture-pane", "-p", "-J", "-S", &start, "-t", &pane.id];
        let capture = self.args(address.server, &capture);
        let said = self.program.outputs(&capture, &self.limits.question());
        said.end.is_answer().then(|| text(&said.out))
    }

    /// `answer` is what `-V` says.
    fn check_version(answer: &str) -> Result<(), String> {
        // `tmux 3.8a`, `tmux next-3.9`, `tmux master`
        let start = answer.find(|c: char| c.is_ascii_digit());
        let mut numbers = answer[start.unwrap_or(answer.len())..]
            .split(|c: char| !c.is_ascii_digit())
            .map(str::parse);
        match (numbers.next(), numbers.next()) {
            (Some(Ok(major)), Some(Ok(minor))) if [major, minor] < OLDEST => Err(format!(
                "{answer} is too old for workers. It has to be {}.{} or newer",
                OLDEST[0], OLDEST[1]
            )),
            _ => Ok(()),
        }
    }

    /// One attempt to open a session with this name. A failure comes with what tmux said.
    fn open_session(
        &self,
        session: &str,
        dir: &Path,
        command: &[String],
        launch: &Launch,
    ) -> Result<String, (End, String)> {
        // tmux expands formats in the directory.
        let dir = argument(&dir.to_string_lossy().replace('#', "##"));
        let target = format!("={session}:");
        let mark = argument(&launch.dir.to_string_lossy());
        // All of it in one call. So an agent that ends at once leaves its last words, and the pane never lacks its
        // mark. The first command lets the session have the environment of this call, in place of that of the
        // server. With `-e`, everybody could read the values in the list of processes.
        let mut args = vec!["set-option", "-g", "update-environment", "*", ";"];
        args.extend(["new-session", "-d", "-s", session, "-x", "200", "-y", "50"]);
        args.extend(["-c", &dir, "-P", "-F", "#{pane_id}", "--"]);
        args.extend(command.iter().map(String::as_str));
        let option = ["set-option", "-p", "-t", &target];
        for (name, value) in [("remain-on-exit", "on"), ("@pefleet", &*mark)] {
            args.push(";");
            args.extend(option);
            args.extend([name, value]);
        }
        // So that a person who watches in a small window does not shrink the worker
        args.extend([";", "set-option", "-w", "-t", &target]);
        args.extend(["window-size", "manual"]);
        let args = self.args(&self.server, &args);
        let (end, out) = self.program.limited(&args, &self.limits.change());
        // A configuration file may have something to say first.
        let pane = out.lines().find(|line| {
            line.strip_prefix('%')
                .is_some_and(|number| number.parse::<u32>().is_ok())
        });
        match pane {
            Some(pane) if end == End::Exited(0) => Ok(pane.into()),
            _ => {
                if let Some(pane) = pane {
                    self.clear(&self.server, &["kill-pane", "-t", pane]);
                }
                Err((end, out))
            }
        }
    }

    /// Wait for the report of a text that comes after the first `seen` events.
    fn wait_for(&self, launch: &Launch, seen: usize, text: &str) -> SendAnswer {
        let until = Instant::now() + self.verify;
        loop {
            let events = launch.events();
            let new = events.iter().enumerate().skip(seen);
            let mut requests = new.filter(|(_, event)| event.is_request());
            let arrived = requests.find_map(|(at, event)| {
                Some((at, reports::contains(event.prompt.as_deref()?, text)?))
            });
            if let Some((at, alone)) = arrived {
                // Whoever stops the agent right now gets the text back into the input line, as a draft.
                sleep(self.settle);
                let events = launch.events();
                return match events.iter().skip(at).any(reports::Event::is_interrupt) {
                    true => SendAnswer::NoSign,
                    false => SendAnswer::Arrived { alone },
                };
            }
            if Instant::now() >= until {
                return SendAnswer::NoSign;
            }
            sleep(Duration::from_millis(100).min(self.verify));
        }
    }
}

impl Terminal for Tmux {
    /// No server is asked: the first goal starts the one for this queue.
    fn look(&self, probe: &Probe) -> Look {
        let install = format!("install tmux {}.{} or newer", OLDEST[0], OLDEST[1]);
        if self.program.find().is_none() {
            let name = self.program.path.to_string_lossy();
            return Look::obstacle(not_found(&name), install);
        }
        let repair = "see whether `tmux -V` works in this terminal";
        match self.program.limited(&["-V"], probe) {
            (End::Exited(0), answer) => match Tmux::check_version(&answer) {
                Ok(()) => Look::Fine(answer),
                Err(why) => Look::obstacle(why, install),
            },
            (End::TimedOut, _) => Look::obstacle(
                format!("tmux did not answer within {}s", probe.limit.as_secs()),
                repair,
            ),
            (_, out) => Look::obstacle(
                format!("tmux does not answer: {}", last_words(&out)),
                repair,
            ),
        }
    }

    fn refuses(&self, launch: &LaunchSpec) -> Option<String> {
        reports::unsuitable(launch).map(|why| format!("workers in tmux {why}"))
    }

    fn open(&self, opening: &Opening) -> Result<Place, String> {
        if let Some(why) = self.refuses(opening.launch) {
            return Err(why);
        }
        let (end, version) = self.program.limited(&["-V"], &self.limits.question());
        if end == End::TimedOut {
            return Err(too_late("tmux", self.limits.question));
        }
        Tmux::check_version(&version)?;
        // The session of an agent that has ended is kept for its last words. Nobody needs it once a new one starts.
        let old = match Address::of(opening.old.place) {
            Some(address) => {
                let pane = self.find(&address, Some(goal(&opening.old)));
                let pane = pane.map_err(|NoAnswer| SILENT)?;
                pane.filter(|pane| pane.dead).map(|pane| (address, pane))
            }
            None => None,
        };
        let name = opening.old.name;
        let (agent, launch) = self
            .reports
            .prepare(goal(&opening.old), &opening.launch.kind)?;
        if let Some((address, pane)) = old {
            self.clear(address.server, &["kill-pane", "-t", &pane.id]);
            pane.launch.remove();
        }
        let mut command = vec![
            agent.to_string_lossy().into_owned(),
            "--settings".into(),
            launch.settings().to_string_lossy().into_owned(),
        ];
        command.extend(opening.launch.args.iter().cloned());
        let command: Vec<String> = command.iter().map(|word| argument(word)).collect();
        let mut attempt = 1;
        loop {
            // An old worker may still be there, after `rm` for example. IDs have no "_", so this is not the name of
            // the session of another goal.
            let session = match attempt {
                1 => name.to_string(),
                n => format!("{name}_{n}"),
            };
            match self.open_session(&session, opening.dir, &command, &launch) {
                Ok(pane) => {
                    return Ok(Place {
                        pane: Some(pane),
                        workspace: Some(format!("{}:{session}:{}", self.server, launch.name())),
                    });
                }
                // Its reports stay, because the agent may be there.
                Err((End::TimedOut, _)) => {
                    let why = too_late_to_tell("tmux", self.limits.change);
                    return Err(format!("cannot create a tmux session: {why}"));
                }
                Err((_, why)) if why.contains("duplicate session") && attempt < 9 => attempt += 1,
                Err((_, why)) => {
                    launch.remove();
                    return Err(format!("cannot create a tmux session: {}", beginning(&why)));
                }
            }
        }
    }

    /// The agent is already running. Wait until both the hooks and the list say that it accepts input.
    fn start(&self, worker: &Worker, _launch: &LaunchSpec) -> Result<(), StartError> {
        let mut trouble = "nobody has looked".to_string();
        for _ in 0..self.ready_secs {
            let pane = self.alive(worker).map_err(|NoAnswer| {
                StartError::Final(format!("cannot start the agent: {SILENT}"))
            })?;
            let Some(pane) = pane else {
                let words = last_lines(&self.read(worker).unwrap_or_default());
                return Err(StartError::Final(format!(
                    "cannot start the agent: {words}"
                )));
            };
            let look = self.reports.look(&pane.launch, &pane.pid);
            if look.status() == Status::Idle {
                return Ok(());
            }
            if look.listed == Listed::Waiting {
                return Err(StartError::Final(AT_A_DIALOG.into()));
            }
            trouble = look.trouble();
            sleep(self.second);
        }
        Err(StartError::Final(format!(
            "the agent did not accept input within {}s: {trouble}",
            self.ready_secs
        )))
    }

    /// The number of events serves as the marker.
    fn state(&self, worker: &Worker) -> Presence {
        match self.look_at(worker) {
            Err(NoAnswer) => Presence::NoAnswer,
            Ok(None) => Presence::Gone,
            Ok(Some((_, look))) => Presence::Alive {
                status: look.status(),
                marker: look.events.len().to_string(),
            },
        }
    }

    fn send(&self, worker: &Worker, text: &str) -> SendAnswer {
        // tmux passes escape sequences on. One that ends the paste would turn the rest into key presses.
        let plain = |c: &char| !c.is_control() || *c == '\n' || *c == '\t';
        let text: String = text.chars().filter(plain).collect();
        let Some(address) = Address::of(worker.place) else {
            return SendAnswer::CannotType;
        };
        let (pane, look) = match self.look_at(worker) {
            Ok(Some(found)) => found,
            Ok(None) => return SendAnswer::CannotType,
            Err(NoAnswer) => return SendAnswer::NotTyped,
        };
        if look.status() == Status::Blocked {
            return SendAnswer::AtDialog;
        }
        // All queues with this server share its buffers.
        let buffer = pane.launch.name();
        let load = self.args(address.server, &["load-buffer", "-b", &buffer, "-"]);
        // While a person scrolls back, the pane takes keys for itself, and what is pasted loses its marks, so that each
        // line would be a request. That mode stays when the person leaves.
        let leave = ["copy-mode", "-q", "-t", &pane.id, ";"];
        let paste = ["paste-buffer", "-p", "-d", "-b", &buffer, "-t", &pane.id];
        let paste = [&leave[..], &paste].concat();
        let enter = [&leave[..], &["send-keys", "-t", &pane.id, "Enter"]].concat();
        let mut done = self.program.feed(&load, &text, &self.limits.change());
        let loaded = done == End::Exited(0);
        if loaded {
            done = self.change(address.server, &paste);
        }
        if done != End::Exited(0) {
            self.clear(address.server, &["delete-buffer", "-b", &buffer]);
            return match loaded && done == End::TimedOut {
                true => SendAnswer::NoSign,
                false => SendAnswer::CannotType,
            };
        }
        sleep(self.enter_delay);
        // A dialog may have opened meanwhile, and an Enter would answer it.
        let Ok(Some((_, now))) = self.look_at(worker) else {
            return SendAnswer::NoSign;
        };
        if now.status() == Status::Blocked || self.change(address.server, &enter) != End::Exited(0)
        {
            return SendAnswer::NoSign;
        }
        self.wait_for(&pane.launch, look.events.len(), &text)
    }

    /// The screen, and then what the agent got and said last in each turn. The screen alone can break a long line,
    /// or lose one in a long answer. But it is all there is of what came before a tool call.
    fn read(&self, worker: &Worker) -> Option<String> {
        let Some(address) = Address::of(worker.place) else {
            return Some(String::new());
        };
        let Some(pane) = self.find(&address, Some(goal(worker))).ok()? else {
            return Some(String::new());
        };
        let screen = self.screen(&address, &pane)?;
        let events = pane.launch.events().into_iter();
        let said_before = events.filter_map(|event| event.prompt.or(event.message));
        let all: Vec<String> = std::iter::once(screen).chain(said_before).collect();
        Some(all.join("\n"))
    }

    /// Only the screen. What the agent said in its last turn is not why it ended.
    fn last_words(&self, worker: &Worker) -> String {
        let screen = Address::of(worker.place).and_then(|address| {
            let pane = self.find(&address, Some(goal(worker))).ok()??;
            self.screen(&address, &pane)
        });
        last_lines(&screen.unwrap_or_default()).trim_end().into()
    }

    /// The agent is the command of the pane, so it leads the group in the foreground.
    fn process_group(&self, worker: &Worker) -> Option<u32> {
        let pid = self.alive(worker).ok()??.pid.parse().ok()?;
        Processes::list(&self.ps)?.group_of(pid)
    }

    fn close(&self, workspace: &str) -> bool {
        let Some(address) = Address::parse(workspace) else {
            return false;
        };
        let Ok(Some(pane)) = self.find(&address, None) else {
            return false;
        };
        // Not the session: a person may have put the pane next to another worker, or opened a shell beside it. The
        // session ends with its last pane.
        let kill = ["kill-pane", "-t", &pane.id];
        let closed = self.change(address.server, &kill) == End::Exited(0);
        if closed {
            pane.launch.remove();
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

    /// With the configuration file, because this command starts the server if there is none. The session is in quotes
    /// because zsh would take a word that begins with `=` for the name of a program.
    fn how_to_look(&self, place: &Place) -> Option<String> {
        let Address {
            server, session, ..
        } = Address::of(place)?;
        let program = word(&self.program.path.to_string_lossy());
        let conf = word(&self.conf.to_string_lossy());
        Some(format!(
            "{program} -L {server} -f {conf} attach -t '={session}'"
        ))
    }
}
