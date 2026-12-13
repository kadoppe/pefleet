//! Workers in Rex. The agent runs as the only block of a session of its own.
//!
//! A block is addressed by its id, because labels need not be unique. A full id also names its
//! session, so the worker is still found after a person moves it to another session.

use std::io::ErrorKind;
use std::thread::sleep;
use std::time::Duration;

use serde_json::Value;

use super::processes::Processes;
use super::program::{End, Program, text};
use super::{
    AT_A_DIALOG, LaunchSpec, Look, Opening, Place, Presence, Probe, SendAnswer, StartError, Status,
    Terminal, Worker, beginning, found, json, last_words, not_found, raw, with_version,
};

pub struct Rex {
    pub program: Program,
    pub ps: Program,
    /// How many lines of output to read.
    pub read_lines: usize,
    /// How many rounds to wait for a started agent to accept input.
    pub ready_secs: u32,
    /// The time between writing a prompt and pressing Enter.
    pub enter_delay: Duration,
    /// How long such a round is. Only tests want another value than a second.
    pub second: Duration,
    /// Rex has no command for notifications, so these show them on the desktop: `osascript`, and
    /// `notify-send` where that does not exist.
    pub osascript: Program,
    pub notify_send: Program,
}

impl Rex {
    fn call(&self, worker: &Worker, method: &str) -> Option<Value> {
        let block = worker.place.pane()?;
        let args = ["block", "call", "-s", block, "-b", block, method];
        Some(json(&self.program.stdout(&args), ""))
    }

    fn alive(&self, worker: &Worker) -> bool {
        let null = |answer: &Value, field| answer.get(field).is_none_or(Value::is_null);
        self.call(worker, "process")
            .is_some_and(|answer| !null(&answer, "child") && null(&answer, "last_exit"))
    }

    /// The last lines of a worker that has ended, for a message.
    fn last_words(&self, worker: &Worker) -> String {
        let out = self.read(worker);
        let lines: Vec<&str> = out.lines().filter(|line| !line.trim().is_empty()).collect();
        let last = &lines[lines.len().saturating_sub(3)..];
        let text: String = last.iter().map(|line| format!("{line} ")).collect();
        text.chars().take(200).collect()
    }
}

/// Every command of Rex starts a missing server, unless it is told not to.
const START_NOTHING: &str = "--autostart=false";

impl Terminal for Rex {
    fn look(&self, probe: &Probe) -> Look {
        if self.program.find().is_none() {
            let name = self.program.path.to_string_lossy();
            let repair = "install Rex (https://www.superlogical.com/rex) and its command";
            return Look::obstacle(not_found(&name), repair);
        }
        let rex = || with_version("Rex", &self.program, &[START_NOTHING, "version"], probe);
        let repair = "see whether `rex ls` works in this terminal";
        match self.program.limited(&[START_NOTHING, "ls", "--json"], probe) {
            (End::Exited(0), _) => Look::Fine(rex()),
            // The server could not be reached.
            (End::Exited(4), _) => Look::Fine(format!(
                "{} (no server is running; Rex starts one with the first goal, unless its autostart is switched off)",
                rex()
            )),
            // It does not know the words.
            (End::Exited(2), _) => Look::Unclear("this version of Rex cannot be asked without starting its server. See whether `rex ls` works in this terminal".into()),
            (End::TimedOut, _) => Look::obstacle(
                format!("Rex did not answer within {}s", probe.limit.as_secs()),
                repair,
            ),
            (_, out) => Look::obstacle(format!("Rex does not answer: {}", last_words(&out)), repair),
        }
    }

    fn open(&self, opening: &Opening) -> Result<Place, String> {
        // --keep-open leaves the session of an agent that has exited. Nobody needs it once a new one
        // starts.
        if let Some(old) = &opening.old.place.workspace
            && old.starts_with("session:")
            && !self.alive(&opening.old)
        {
            self.program.succeeds(&["kill", old]);
        }
        let dir = opening.dir.to_string_lossy();
        let mut args = vec!["new", opening.label, "--cwd", &dir, "--keep-open", "--json"];
        args.extend(["--", &opening.launch.kind]);
        args.extend(opening.launch.args.iter().map(String::as_str));
        let (_, out) = self.program.merged(&args);
        let answer = json(&out, "/initial_windows/0/block_ids/0");
        let pane =
            found(&answer, "/initial_windows/0/block_ids/0").filter(|block| !block.is_empty());
        if pane.is_none() {
            return Err(format!("cannot create a Rex session: {}", beginning(&out)));
        }
        Ok(Place {
            pane,
            workspace: found(&answer, "/session_id"),
        })
    }

    /// The agent is already running. Wait until it reports that it accepts input.
    fn start(&self, worker: &Worker, _launch: &LaunchSpec) -> Result<(), StartError> {
        for round in 0..self.ready_secs {
            let answer = self.call(worker, "program_status").unwrap_or_default();
            match found(&answer, "/records/0/state").as_deref() {
                Some("idle" | "done") => return Ok(()),
                Some("blocked") => return Err(StartError::Final(AT_A_DIALOG.into())),
                _ => {}
            }
            if round > 0 && !self.alive(worker) {
                let words = self.last_words(worker);
                return Err(StartError::Final(format!(
                    "cannot start the agent: {words}"
                )));
            }
            sleep(self.second);
        }
        Err(StartError::Final(format!(
            "the agent did not accept input within {}s",
            self.ready_secs
        )))
    }

    /// The time of the last report serves as the marker. A live agent without any report may be
    /// showing something Rex does not recognize, so it counts as blocked: a person looks, and nothing
    /// is typed.
    fn state(&self, worker: &Worker) -> Presence {
        let answer = self.call(worker, "program_status").unwrap_or_default();
        let record = answer
            .pointer("/records/0")
            .filter(|record| record.is_object());
        if let Some(record) = record {
            return Presence::Alive {
                status: Status::from_word(&raw(&record["state"])),
                marker: raw(&record["updated_at"]),
            };
        }
        if !self.alive(worker) {
            return Presence::Gone;
        }
        Presence::Alive {
            status: Status::Blocked,
            marker: "0".into(),
        }
    }

    /// Enter goes separately. The agent needs a moment to take in a long paste, and an Enter that
    /// arrives before that is lost.
    fn send(&self, worker: &Worker, text: &str) -> SendAnswer {
        let Some(block) = worker.place.pane() else {
            return SendAnswer::NotTyped;
        };
        if !self.program.feed(&["send", "-s", block, "-b", block], text) {
            return SendAnswer::NotTyped;
        }
        sleep(self.enter_delay);
        // Without the Enter the text stays in the input, and yet this counts as "not typed", so it is sent again.
        let enter = ["send-key", "-s", block, "-b", block, "enter"];
        SendAnswer::from_success(self.program.succeeds(&enter))
    }

    fn read(&self, worker: &Worker) -> String {
        let Some(block) = worker.place.pane() else {
            return String::new();
        };
        let args = ["capture", "-s", block, "-b", block, "--trim", "--unwrap"];
        // Empty lines at the end count, as they do for the tail command.
        let (_, out) = self.program.bytes(&args);
        let lines: Vec<&[u8]> = out.split_inclusive(|byte| *byte == b'\n').collect();
        text(&lines[lines.len().saturating_sub(self.read_lines)..].concat())
    }

    fn process_group(&self, worker: &Worker) -> Option<u32> {
        let answer = self.call(worker, "process")?;
        let pid = found(&answer, "/foreground/pid")?.parse().ok()?;
        Processes::list(&self.ps)?.group_of(pid)
    }

    fn close(&self, workspace: &str) -> bool {
        self.program.succeeds(&["kill", workspace])
    }

    /// A tab is a window here. Rex takes the one that contains the block of this variable. Without it, it would
    /// take one that somebody may be looking at.
    fn name_tab(
        &self,
        variable: &dyn Fn(&str) -> Option<String>,
        name: &str,
    ) -> Option<Result<(), String>> {
        let block = variable("REX_BLOCK").filter(|block| !block.is_empty())?;
        let mut program = self.program.clone();
        program.env.push(("REX_BLOCK".into(), Some(block.into())));
        let (renamed, out) = program.merged(&["window", "rename", name]);
        Some(if renamed {
            Ok(())
        } else {
            Err(beginning(&out))
        })
    }

    fn notify(&self, title: &str, body: &str) {
        let script = [
            "-e",
            "on run a",
            "-e",
            "display notification (item 2 of a) with title (item 1 of a)",
            "-e",
            "end run",
            title,
            body,
        ];
        let shown = self.osascript.status(&script);
        if shown.is_err_and(|error| error.kind() == ErrorKind::NotFound) {
            self.notify_send.succeeds(&[title, body]);
        }
    }
}
