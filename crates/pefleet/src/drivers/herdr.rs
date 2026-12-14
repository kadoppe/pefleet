//! Workers in Herdr, which finds an agent by its name.

use std::ffi::OsStr;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use super::program::{End, Program};
use super::terminals::{Kind, Needs};
use super::{
    AT_A_DIALOG, FoundAgent, Handover, LaunchSpec, Limits, Look, Obstacle, Opening, Place,
    Presence, Probe, SendAnswer, StartError, Status, Terminal, Worker, beginning, found, json,
    not_found, program::text, told, too_late, with_version,
};

pub const KIND: Kind = Kind {
    name: "herdr",
    settings: &[("PEFLEET_HERDR", "herdr")],
    marks: &["HERDR_"],
    build,
};

fn build(needs: &Needs) -> Result<Box<dyn Terminal>, String> {
    let inside = needs.environment.get(OsStr::new("HERDR_ENV"));
    Ok(Box::new(Herdr {
        program: needs.program("PEFLEET_HERDR"),
        read_lines: needs.values.count("PEFLEET_READ_LINES")?,
        limits: needs.limits(),
        handover_limit: Duration::from_secs(10),
        stop: needs.stop,
        inside: inside.is_some_and(|value| value == "1"),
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
}

impl Herdr {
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

/// Herdr has no agent with this name. Any other error says nothing about the agent. There may be warnings before it.
fn is_unknown(answer: &[u8]) -> bool {
    let answer = text(answer);
    let code = |text: &str| error_code(text).is_some_and(|code| code == "agent_not_found");
    code(&answer) || answer.lines().any(code)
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
        let args = ["workspace", "create", "--cwd", &dir, "--label"];
        let args = [&args[..], &[opening.label, "--no-focus"]].concat();
        let (end, out) = self.program.limited(&args, &self.limits.change());
        let answer = json(&out, "/result/root_pane/pane_id");
        let pane = found(&answer, "/result/root_pane/pane_id").filter(|pane| !pane.is_empty());
        if pane.is_none() {
            if end == End::TimedOut {
                let why = too_late("Herdr", self.limits.change);
                return Err(format!("cannot create a workspace: {why}"));
            }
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
        if !launch.args.is_empty() {
            args.push("--");
            args.extend(launch.args.iter().map(String::as_str));
        }
        let (end, out) = self.program.limited(&args, &self.limits.change());
        if end == End::Exited(0) {
            return Ok(());
        }
        if end == End::TimedOut {
            // The agent may be running, and another attempt would type into it.
            let why = too_late("Herdr", self.limits.change);
            return Err(StartError::Final(format!("cannot start the agent: {why}")));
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
        let args = ["agent", "get", worker.name];
        let said = self.program.outputs(&args, &self.limits.question());
        let answer = json(&text(&said.out), "/result/agent");
        if found(&answer, "/result/agent").is_none() {
            return match is_unknown(&said.err) || is_unknown(&said.out) {
                true => Presence::Gone,
                false => Presence::NoAnswer,
            };
        }
        let status = found(&answer, "/result/agent/agent_status");
        Presence::Alive {
            status: Status::from_word(status.as_deref().unwrap_or("null")),
            marker: found(&answer, "/result/agent/state_change_seq").unwrap_or_else(|| "0".into()),
        }
    }

    fn send(&self, worker: &Worker, text: &str) -> SendAnswer {
        let args = ["agent", "prompt", worker.name, text];
        SendAnswer::from_end(self.program.finish(&args, &self.limits.change()))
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
        let unknown = is_unknown(&said.err) || is_unknown(&said.out);
        unknown.then(String::new)
    }

    fn process_group(&self, worker: &Worker) -> Option<u32> {
        let pane = worker.place.pane()?;
        let args = ["pane", "process-info", "--pane", pane];
        let said = self.program.outputs(&args, &self.limits.question());
        let group = "/result/process_info/foreground_process_group_id";
        found(&json(&text(&said.out), group), group)?.parse().ok()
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
}
