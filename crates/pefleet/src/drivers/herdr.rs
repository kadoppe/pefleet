//! Workers in Herdr, which finds an agent by its name.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use super::program::{End, Program};
use super::{
    AT_A_DIALOG, FoundAgent, Handover, LaunchSpec, Look, Opening, Place, Presence, Probe,
    SendAnswer, StartError, Status, Terminal, Worker, beginning, found, json, not_found,
    with_version,
};

pub struct Herdr {
    pub program: Program,
    /// How many lines of output to read.
    pub read_lines: u32,
    /// A directory for short-lived files.
    pub scratch: PathBuf,
    /// The time limit for finding and renaming an agent. Those run while the queue is locked, so a
    /// Herdr that does not answer must not hold them for long.
    pub handover_limit: Duration,
    /// Set when pefleet is told to end, to end these two as well. They do not get its signals.
    pub stop: Option<&'static AtomicBool>,
    /// Was pefleet started in one of its panes?
    pub inside: bool,
}

impl Herdr {
    /// Both outputs, and whether the call succeeded within the limit.
    fn limited(&self, args: &[&str]) -> (bool, String) {
        let probe = Probe {
            scratch: &self.scratch,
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

    fn open(&self, opening: &Opening) -> Result<Place, String> {
        let dir = opening.dir.to_string_lossy();
        let (_, out) = self.program.merged(&[
            "workspace",
            "create",
            "--cwd",
            &dir,
            "--label",
            opening.label,
            "--no-focus",
        ]);
        let answer = json(&out, "/result/root_pane/pane_id");
        let pane = found(&answer, "/result/root_pane/pane_id").filter(|pane| !pane.is_empty());
        if pane.is_none() {
            return Err(format!("cannot create a workspace: {}", beginning(&out)));
        }
        let workspace = found(&answer, "/result/workspace/workspace_id").unwrap_or_default();
        Ok(Place {
            pane,
            workspace: Some(workspace),
        })
    }

    /// Herdr finds the workspace that is already open in this worktree and lists it under the one of
    /// the repository. Opening the worktree without creating the workspace first would start at its
    /// top, even if the goal works in a subdirectory.
    fn file_under(&self, label: &str, repo: &Path, worktree: &Path) -> Result<(), String> {
        let (repo, worktree) = (repo.to_string_lossy(), worktree.to_string_lossy());
        let listed = self.program.succeeds(&[
            "worktree",
            "open",
            "--cwd",
            &repo,
            "--path",
            &worktree,
            "--label",
            label,
            "--no-focus",
        ]);
        if listed {
            return Ok(());
        }
        Err("Herdr could not list the workspace under its repository".into())
    }

    fn start(&self, worker: &Worker, launch: &LaunchSpec) -> Result<(), StartError> {
        let pane = worker.place.pane().unwrap_or_default();
        let mut args = vec!["agent", "start", worker.name, "--kind", &launch.kind];
        args.extend(["--pane", pane]);
        if !launch.args.is_empty() {
            args.push("--");
            args.extend(launch.args.iter().map(String::as_str));
        }
        let (started, out) = self.program.merged(&args);
        if started {
            return Ok(());
        }
        Err(match error_code(&out) {
            // The agent is up but sits at a dialog. Another attempt would type into that.
            Some(code) if code == "agent_not_ready" => StartError::Final(AT_A_DIALOG.into()),
            code => {
                let why = code.unwrap_or_else(|| beginning(&out));
                StartError::Retry(format!("cannot start the agent: {why}"))
            }
        })
    }

    fn state(&self, worker: &Worker) -> Presence {
        let answer = json(
            &self.program.stdout(&["agent", "get", worker.name]),
            "/result/agent",
        );
        if found(&answer, "/result/agent").is_none() {
            return Presence::Gone;
        }
        let status = found(&answer, "/result/agent/agent_status");
        Presence::Alive {
            status: Status::from_word(status.as_deref().unwrap_or("null")),
            marker: found(&answer, "/result/agent/state_change_seq").unwrap_or_else(|| "0".into()),
        }
    }

    fn send(&self, worker: &Worker, text: &str) -> SendAnswer {
        let args = ["agent", "prompt", worker.name, text];
        SendAnswer::from_success(self.program.succeeds(&args))
    }

    fn read(&self, worker: &Worker) -> String {
        let lines = self.read_lines.to_string();
        self.program.stdout(&[
            "agent",
            "read",
            worker.name,
            "--source",
            "recent-unwrapped",
            "--lines",
            &lines,
        ])
    }

    fn process_group(&self, worker: &Worker) -> Option<u32> {
        let pane = worker.place.pane()?;
        let answer = self
            .program
            .stdout(&["pane", "process-info", "--pane", pane]);
        let group = "/result/process_info/foreground_process_group_id";
        found(&json(&answer, group), group)?.parse().ok()
    }

    fn close(&self, workspace: &str) -> bool {
        self.program.succeeds(&["workspace", "close", workspace])
    }

    fn notify(&self, title: &str, body: &str) {
        self.program.succeeds(&[
            "notification",
            "show",
            title,
            "--body",
            body,
            "--sound",
            "request",
        ]);
    }

    fn name_tab(
        &self,
        variable: &dyn Fn(&str) -> Option<String>,
        name: &str,
    ) -> Option<Result<(), String>> {
        let tab = variable("HERDR_TAB_ID").filter(|tab| !tab.is_empty())?;
        Some(match self.limited(&["tab", "rename", &tab, name]) {
            (true, _) => Ok(()),
            (false, out) => Err(error_of(&out)),
        })
    }

    fn handover(&self) -> Option<&dyn Handover> {
        Some(self)
    }
}

impl Handover for Herdr {
    fn find(&self, target: &str) -> Result<FoundAgent, String> {
        let (answered, out) = self.limited(&["agent", "get", target]);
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
        match self.limited(&["agent", "rename", target, name.unwrap_or("--clear")]) {
            (true, _) => Ok(()),
            (false, out) => Err(error_of(&out)),
        }
    }
}
