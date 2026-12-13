//! What can be said about one worker at one moment, from its terminal, its records and its files.
//!
//! These are facts. Whether a worker that has been silent gets a nudge, or its goal is parked, is
//! decided elsewhere.

use std::cell::OnceCell;
use std::path::{Path, PathBuf};

use super::processes::Processes;
use super::program::Program;
use super::{Harness, Presence, Status, Terminal, Worker, Workspace};

/// The worker writes `PEFLEET_DONE: <id> <token>` when its work is finished,
pub const DONE_MARK: &str = "PEFLEET_DONE";
/// and `PEFLEET_NEED_HUMAN: <token> <reason>` when it cannot go on.
pub const HUMAN_MARK: &str = "PEFLEET_NEED_HUMAN";

#[derive(Clone, Copy)]
pub struct Drivers<'a> {
    pub terminal: &'a dyn Terminal,
    pub harness: &'a dyn Harness,
    pub workspace: &'a dyn Workspace,
    pub ps: &'a Program,
}

/// What the worker was asked for.
#[derive(Clone, Copy)]
pub struct Request<'a> {
    pub id: &'a str,
    pub token: &'a str,
    /// When the request or the nudge was sent, whichever is later.
    pub since: i64,
    /// Where the worker works.
    pub dir: &'a Path,
    /// The session that was found for the same token before.
    pub known: Option<&'a Path>,
    /// Files that have to exist. A relative path starts at `dir`.
    pub artifacts: &'a [PathBuf],
    /// `None` if nothing has to be committed.
    pub commits: Option<Commits<'a>>,
}

#[derive(Clone, Copy)]
pub struct Commits<'a> {
    pub worktree: &'a Path,
    pub branch: &'a str,
    /// The worker may leave the worktree on another branch.
    pub any_branch: bool,
}

/// How many seconds of silence mean something.
#[derive(Clone, Copy)]
pub struct Patience {
    /// After this, a worker that only looks busy counts as free.
    pub idle_grace: i64,
    /// After this, an agent in the background counts as lost. 0 means never.
    pub command_limit: i64,
    /// Look for commands and agents that the worker waits for.
    pub command_wait: bool,
}

/// How long nothing has been recorded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quiet {
    pub secs: i64,
    pub session: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Evidence {
    Gone,
    /// The worker is busy, so its screen was not read.
    Busy,
    /// There is no declaration.
    Nothing,
    /// The worker asked for a decision, possibly after it had declared completion.
    Human {
        reason: String,
        after_done: bool,
    },
    /// The worker declared completion, but an agent of it is still running.
    AgentRunning,
    /// The worker declared completion. The conditions that are not met, one per entry.
    Done {
        unmet: Vec<String>,
    },
}

/// One look at a worker. It asks for the state and the session when they are needed for the first time,
/// and then keeps them, so use a new one for every round.
pub struct Look<'a> {
    drivers: Drivers<'a>,
    worker: Worker<'a>,
    request: Request<'a>,
    patience: Patience,
    now: i64,
    presence: OnceCell<Presence>,
    quiet: OnceCell<Option<Quiet>>,
}

impl<'a> Look<'a> {
    pub fn new(
        drivers: Drivers<'a>,
        worker: Worker<'a>,
        request: Request<'a>,
        patience: Patience,
        now: i64,
    ) -> Self {
        Look {
            drivers,
            worker,
            request,
            patience,
            now,
            presence: OnceCell::new(),
            quiet: OnceCell::new(),
        }
    }

    pub fn presence(&self) -> &Presence {
        self.presence
            .get_or_init(|| self.drivers.terminal.state(&self.worker))
    }

    /// `None` if there is no record of the session.
    ///
    /// Counts from the last record or the request, whichever is newer. Otherwise the age of older
    /// records would count as silence right after a request.
    pub fn quiet(&self) -> Option<&Quiet> {
        let look = || {
            let Request {
                dir, token, known, ..
            } = self.request;
            let session = self.drivers.harness.session(dir, token, known)?;
            let last = self.drivers.harness.last_record(&session)?;
            let secs = (self.now - last.max(self.request.since)).max(0);
            Some(Quiet { secs, session })
        };
        self.quiet.get_or_init(look).as_ref()
    }

    /// Does a worker that looks busy show no sign of work? The status of an agent can stay "working"
    /// after its last reply (observed). Processes do not help here, because helpers may live on. The
    /// record has to be silent, without an open tool call and without anything in the background.
    pub fn settled(&self) -> bool {
        let Some(Quiet { secs, session }) = self.quiet() else {
            return false;
        };
        if *secs <= self.patience.idle_grace {
            return false;
        }
        let harness = self.drivers.harness;
        if !harness.open_calls(session).is_empty() {
            return false;
        }
        let background = harness.background(session);
        background.commands.is_empty() && background.agents.is_empty()
    }

    /// Does the worker still wait for an agent in the background? Its declaration does not count until
    /// then.
    pub fn agent_running(&self) -> bool {
        if !self.patience.command_wait {
            return false;
        }
        let Some(Quiet { secs, session }) = self.quiet() else {
            return false;
        };
        let limit = self.patience.command_limit;
        !self.drivers.harness.background(session).agents.is_empty()
            && (limit <= 0 || *secs <= limit)
    }

    /// What the worker waits for, if it waits for a command. `None` also if that is unclear.
    ///
    /// Nothing is recorded while a slow command runs, so silence alone does not tell whether the worker
    /// waits or is stuck. A call without a result and a process have to agree, also if the command runs
    /// in the background: idle agents can have helpers that never end (observed).
    pub fn waiting(&self) -> Option<String> {
        if !self.patience.command_wait {
            return None;
        }
        let Quiet { session, .. } = self.quiet()?;
        let background = self.drivers.harness.background(session);
        // Such an agent is part of the worker's process, so there is no process to look for.
        if !background.agents.is_empty() {
            return Some("an agent in the background".into());
        }
        let mut tools = self.drivers.harness.open_calls(session).join(",");
        if tools.is_empty() && !background.commands.is_empty() {
            tools = "in the background".into();
        }
        if tools.is_empty() {
            return None;
        }
        let group = self.drivers.terminal.process_group(&self.worker)?;
        let commands = Processes::list(self.drivers.ps)?.started_by(group);
        (commands > 0).then_some(tools)
    }

    /// Can the worker take a request now? One that only looks busy can.
    pub fn free(&self) -> bool {
        let takes_input = match self.presence() {
            Presence::Gone => false,
            Presence::Alive { status, .. } => match status {
                Status::Blocked => false,
                Status::Working => self.settled(),
                Status::Idle | Status::Done | Status::Other(_) => true,
            },
        };
        takes_input && !self.agent_running()
    }

    /// Has the request arrived, as far as the screen or the record shows?
    pub fn shows_request(&self) -> bool {
        let Request {
            dir, token, known, ..
        } = self.request;
        let screen = self.drivers.terminal.read(&self.worker);
        screen.contains(&format!("`{token}`"))
            || self.drivers.harness.session(dir, token, known).is_some()
    }

    /// What the worker has declared. This comes before its status: after declaring, an agent can end up
    /// blocked by a dialog that has nothing to do with the work (observed).
    pub fn evidence(&self) -> Evidence {
        match self.presence() {
            Presence::Gone => return Evidence::Gone,
            Presence::Alive { status, .. } if *status == Status::Working && !self.settled() => {
                return Evidence::Busy;
            }
            Presence::Alive { .. } => {}
        }
        let screen = self.drivers.terminal.read(&self.worker);
        let Request { id, token, .. } = self.request;
        let human_mark = format!("{HUMAN_MARK}: {token}");
        let last = |mark: &str| {
            let lines = screen.split('\n').enumerate();
            lines.filter(|(_, line)| line.contains(mark)).last()
        };
        let done = last(&format!("{DONE_MARK}: {id} {token}"));
        let human = last(&human_mark);
        // If both are there, the later one is what the worker finally meant.
        match (done, human) {
            (None, None) => Evidence::Nothing,
            (Some((done, _)), Some((human, _))) if done >= human => self.declared(),
            (Some(_), None) => self.declared(),
            (done, Some((_, line))) => {
                let reason = line.rsplit(&human_mark).next().unwrap_or_default();
                Evidence::Human {
                    reason: reason.trim_start_matches(' ').chars().take(200).collect(),
                    after_done: done.is_some(),
                }
            }
        }
    }

    fn declared(&self) -> Evidence {
        if self.agent_running() {
            return Evidence::AgentRunning;
        }
        Evidence::Done {
            unmet: self.unmet(),
        }
    }

    fn unmet(&self) -> Vec<String> {
        let missing = |artifact: &&PathBuf| !self.request.dir.join(artifact).exists();
        let artifacts = self.request.artifacts.iter().filter(missing);
        let mut unmet: Vec<String> = artifacts
            .map(|artifact| {
                let path = self.request.dir.join(artifact);
                format!("missing artifact: {}", path.display())
            })
            .collect();
        let Some(Commits {
            worktree,
            branch,
            any_branch,
        }) = self.request.commits
        else {
            return unmet;
        };
        let Some(found) = self.drivers.workspace.inspect(worktree) else {
            return unmet;
        };
        // Later goals start from this branch. They cannot see uncommitted changes.
        match found.branch {
            None => unmet.push("the worktree is not on any branch (detached HEAD)".into()),
            Some(current) if current != branch && !any_branch => unmet.push(format!(
                "the worktree is not on the branch of the goal ({branch}) but on {current}"
            )),
            Some(_) => {}
        }
        if found.uncommitted > 0 {
            unmet.push(format!("uncommitted changes: {}", found.uncommitted));
        }
        unmet
    }
}
