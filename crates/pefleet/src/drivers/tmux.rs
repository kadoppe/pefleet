//! Workers in tmux, each in a session of its own, on a server that only pefleet uses.
//!
//! tmux knows panes and not what the agent in them does. That comes from the agent, see [`super::reports`].
//!
//! A worker is found by a mark on its pane, the directory of its launch. The number of a pane would not do: a new
//! server gives out the same ones again. Nor would the name of the session, which a person can change, and which an
//! old worker may still have.

use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

use super::processes::Processes;
use super::program::{End, Program, text};
use super::reports::{self, Launch, Listed, Reports};
use super::{
    AT_A_DIALOG, LaunchSpec, Look, Opening, Place, Presence, Probe, SendAnswer, StartError, Status,
    Terminal, Worker, beginning, desktop, last_lines, last_words, not_found,
};

/// The first version that takes `*` in `update-environment`. An older one would not say so, and the worker would
/// get the environment of the server.
const OLDEST: [u32; 2] = [3, 2];

pub struct Tmux {
    pub program: Program,
    /// The name of the server for new workers. Those that exist have theirs in their place.
    pub server: String,
    /// The configuration file. It counts when a server starts.
    pub conf: PathBuf,
    pub reports: Reports,
    pub ps: Program,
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
/// or the session in which pefleet itself runs, or belong to pefleet. `TMUX_TMPDIR` stays, because it decides where
/// the server is.
pub fn foreign_variables(
    names: impl Iterator<Item = OsString>,
) -> Vec<(OsString, Option<OsString>)> {
    let names: Vec<OsString> = names.collect();
    let in_session = names.iter().any(|name| name == "CLAUDECODE");
    let is_foreign = |name: &OsString| {
        let name = name.to_string_lossy();
        ["TMUX", "TMUX_PANE"].contains(&&*name)
            || ["HERDR_", "REX_", "PEFLEET_"]
                .iter()
                .any(|start| name.starts_with(start))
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

    fn succeeds(&self, server: &str, args: &[&str]) -> bool {
        self.program.succeeds(&self.args(server, args))
    }

    /// The pane with the mark of a launch. The directory may have another beginning than now, if `PEFLEET_HOME` was
    /// moved.
    fn find(&self, address: &Address, goal: Option<&str>) -> Option<Pane> {
        let format = "#{pane_id}|#{pane_pid}|#{pane_dead}|#{@pefleet}";
        let args = self.args(address.server, &["list-panes", "-a", "-F", format]);
        let wanted = match goal {
            Some(goal) => Path::new("workers").join(goal).join(address.launch),
            None => address.launch.into(),
        };
        let panes = self.program.stdout(&args);
        panes.lines().find_map(|line| {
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
        })
    }

    /// The pane of a worker that is alive
    fn alive(&self, worker: &Worker) -> Option<Pane> {
        let pane = self.find(&Address::of(worker.place)?, Some(goal(worker)))?;
        (!pane.dead).then_some(pane)
    }

    /// The pane of a worker that is alive, and what the agent in it does. If that is unclear, look again a little
    /// later: one call that failed must not park a goal.
    fn look_at(&self, worker: &Worker) -> Option<(Pane, reports::Look)> {
        for _ in 0..2 {
            let pane = self.alive(worker)?;
            let look = self.reports.look(&pane.launch, &pane.pid);
            if look.is_clear() {
                return Some((pane, look));
            }
            sleep(self.reports.pause);
        }
        let pane = self.alive(worker)?;
        let look = self.reports.look(&pane.launch, &pane.pid);
        Some((pane, look))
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

    /// One attempt to open a session with this name.
    fn open_session(
        &self,
        session: &str,
        dir: &Path,
        command: &[String],
        launch: &Launch,
    ) -> Result<String, String> {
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
        let (opened, out) = self.program.merged(&self.args(&self.server, &args));
        // A configuration file may have something to say first.
        let pane = out.lines().find(|line| {
            line.strip_prefix('%')
                .is_some_and(|number| number.parse::<u32>().is_ok())
        });
        match pane {
            Some(pane) if opened => Ok(pane.into()),
            _ => {
                if let Some(pane) = pane {
                    self.succeeds(&self.server, &["kill-pane", "-t", pane]);
                }
                Err(out)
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
        Tmux::check_version(&self.program.stdout(&["-V"]))?;
        let name = opening.old.name;
        let (agent, launch) = self
            .reports
            .prepare(goal(&opening.old), &opening.launch.kind)?;
        // The session of an agent that has ended is kept for its last words. Nobody needs it once a new one starts.
        if let Some(old) = Address::of(opening.old.place)
            && let Some(pane) = self
                .find(&old, Some(goal(&opening.old)))
                .filter(|pane| pane.dead)
        {
            self.succeeds(old.server, &["kill-pane", "-t", &pane.id]);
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
                Err(why) if why.contains("duplicate session") && attempt < 9 => attempt += 1,
                Err(why) => {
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
            let Some(pane) = self.alive(worker) else {
                let words = last_lines(&self.read(worker));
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
            None => Presence::Gone,
            Some((_, look)) => Presence::Alive {
                status: look.status(),
                marker: look.events.len().to_string(),
            },
        }
    }

    fn send(&self, worker: &Worker, text: &str) -> SendAnswer {
        // tmux passes escape sequences on. One that ends the paste would turn the rest into key presses.
        let plain = |c: &char| !c.is_control() || *c == '\n' || *c == '\t';
        let text: String = text.chars().filter(plain).collect();
        let (Some(address), Some((pane, look))) = (Address::of(worker.place), self.look_at(worker))
        else {
            return SendAnswer::CannotType;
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
        if !self.program.feed(&load, &text) || !self.succeeds(address.server, &paste) {
            self.succeeds(address.server, &["delete-buffer", "-b", &buffer]);
            return SendAnswer::CannotType;
        }
        sleep(self.enter_delay);
        // A dialog may have opened meanwhile, and an Enter would answer it.
        let now = self.look_at(worker).map(|(_, look)| look.status());
        if matches!(now, None | Some(Status::Blocked)) || !self.succeeds(address.server, &enter) {
            return SendAnswer::NoSign;
        }
        self.wait_for(&pane.launch, look.events.len(), &text)
    }

    /// The screen, and then what the agent got and said last in each turn. The screen alone can break a long line,
    /// or lose one in a long answer. But it is all there is of what came before a tool call.
    fn read(&self, worker: &Worker) -> String {
        let pane = Address::of(worker.place)
            .and_then(|address| Some((self.find(&address, Some(goal(worker)))?, address)));
        let Some((pane, address)) = pane else {
            return String::new();
        };
        let start = format!("-{}", self.read_lines);
        let capture = ["capture-pane", "-p", "-J", "-S", &start, "-t", &pane.id];
        let (_, screen) = self.program.bytes(&self.args(address.server, &capture));
        let events = pane.launch.events().into_iter();
        let said = events.filter_map(|event| event.prompt.or(event.message));
        std::iter::once(text(&screen))
            .chain(said)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The agent is the command of the pane, so it leads the group in the foreground.
    fn process_group(&self, worker: &Worker) -> Option<u32> {
        let pid = self.alive(worker)?.pid.parse().ok()?;
        Processes::list(&self.ps)?.group_of(pid)
    }

    fn close(&self, workspace: &str) -> bool {
        let Some(address) = Address::parse(workspace) else {
            return false;
        };
        let Some(pane) = self.find(&address, None) else {
            return false;
        };
        // Not the session: a person may have put the pane next to another worker, or opened a shell beside it. The
        // session ends with its last pane.
        let closed = self.succeeds(address.server, &["kill-pane", "-t", &pane.id]);
        if closed {
            pane.launch.remove();
        }
        closed
    }

    fn notify(&self, title: &str, body: &str) {
        desktop::show(&self.osascript, &self.notify_send, title, body);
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
