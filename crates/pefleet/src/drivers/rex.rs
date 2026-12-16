//! Workers in Rex. The agent runs as the only block of a session of its own.
//!
//! A block is addressed by its id, because labels need not be unique. A full id also names its
//! session, so the worker is still found after a person moves it to another session.

use std::path::Path;
use std::thread::sleep;
use std::time::Duration;

use serde_json::Value;

use super::desktop;
use super::processes::Processes;
use super::program::{End, Program, text};
use super::terminals::{Kind, Needs};
use super::{
    AT_A_DIALOG, Limits, Look, NoAnswer, Obstacle, Opening, Place, Presence, Probe, SendAnswer,
    StartError, Status, Terminal, Worker, beginning, found, in_the_way, json, last_lines,
    last_words, not_found, raw, too_late, too_late_to_tell, top, with_version,
};

pub const KIND: Kind = Kind {
    name: "rex",
    settings: &[
        ("PEFLEET_REX", "rex"),
        ("PEFLEET_REX_READY_SECS", "60"),
        ("PEFLEET_REX_ENTER_DELAY", "1"),
    ],
    marks: &["REX_"],
    build,
};

fn build(needs: &Needs) -> Result<Box<dyn Terminal>, String> {
    let values = needs.values;
    Ok(Box::new(Rex {
        program: needs.terminal("PEFLEET_REX"),
        ps: needs.program("PEFLEET_PS"),
        limits: needs.limits(),
        read_lines: values.count("PEFLEET_READ_LINES")?,
        ready_secs: values.count("PEFLEET_REX_READY_SECS")?,
        enter_delay: values.seconds("PEFLEET_REX_ENTER_DELAY")?,
        second: Duration::from_secs(1),
        osascript: Program::new("osascript"),
        notify_send: Program::new("notify-send"),
    }))
}

pub struct Rex {
    pub program: Program,
    pub ps: Program,
    pub limits: Limits,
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
    /// What the block of the worker says. `None` if there is no such block. Every other error leaves open
    /// whether there is a worker.
    fn call(&self, worker: &Worker, method: &str) -> Result<Option<Value>, NoAnswer> {
        let Some(block) = worker.place.pane() else {
            return Ok(None);
        };
        let args = ["block", "call", "-s", block, "-b", block, method];
        let said = self.program.outputs(&args, &self.limits.question());
        match said.end {
            End::Exited(0) => Ok(Some(json(&text(&said.out), ""))),
            NO_BLOCK => Ok(None),
            _ => Err(NoAnswer),
        }
    }

    /// `None` if there is no block.
    fn lives(&self, worker: &Worker) -> Result<Option<bool>, NoAnswer> {
        let answer = self.call(worker, "process")?;
        answer.map(|answer| runs(&answer)).transpose()
    }

    /// An agent in this checkout that was started for a goal with the same ID, by its session. Every queue of the user
    /// has its workers on the same server, so the label alone says nothing.
    fn stray(&self, opening: &Opening) -> Result<Option<String>, NoAnswer> {
        let question = self.limits.question();
        let said = self
            .program
            .outputs(&[START_NOTHING, "ls", "--json"], &question);
        match said.end {
            End::Exited(0) => {}
            // Where no server runs, no agent does. And a version that does not know these words cannot be asked.
            NO_SERVER | UNKNOWN_WORDS => return Ok(None),
            _ => return Err(NoAnswer),
        }
        let ours = top(opening.dir);
        for session in entries(&said.out, "sessions")? {
            if session["label"] != opening.label {
                continue;
            }
            let id = session["session_id"].as_str().ok_or(NoAnswer)?;
            let said = self
                .program
                .outputs(&["block", "ls", "-s", id, "--json"], &question);
            let blocks = match said.end {
                End::Exited(0) => entries(&said.out, "blocks")?,
                // It has been closed meanwhile.
                NO_BLOCK => continue,
                _ => return Err(NoAnswer),
            };
            for block in blocks {
                // Only terminals have processes.
                let creator = block["creator_name"].as_str();
                if creator.is_some_and(|creator| creator != "com.superlogical.terminal") {
                    continue;
                }
                let block = block["block_id"].as_str().ok_or(NoAnswer)?;
                // What a person has opened beside the worker of this goal is no agent that nobody knows.
                let old = opening.old.place;
                if old.workspace() == Some(id) && old.pane() != Some(block) {
                    continue;
                }
                let place = Place {
                    pane: Some(block.into()),
                    workspace: None,
                };
                let worker = Worker {
                    name: opening.old.name,
                    place: &place,
                };
                let Some(answer) = self.call(&worker, "process")? else {
                    continue;
                };
                if !runs(&answer)? {
                    continue;
                }
                let dirs = ["/child/cwd", "/foreground/cwd"];
                let mut dirs = dirs.iter().filter_map(|dir| found(&answer, dir)).peekable();
                // If Rex cannot tell where it works, a person has to look.
                if dirs.peek().is_none() || dirs.any(|dir| top(Path::new(&dir)) == ours) {
                    return Ok(Some(id.into()));
                }
            }
        }
        Ok(None)
    }

    fn alive(&self, worker: &Worker) -> Result<bool, NoAnswer> {
        Ok(self.lives(worker)? == Some(true))
    }
}

/// Does the program of a block still run, by the answer about its process?
fn runs(answer: &Value) -> Result<bool, NoAnswer> {
    let null = |field| answer.get(field).is_none_or(Value::is_null);
    match answer.as_object() {
        Some(fields) if !fields.is_empty() => Ok(!null("child") && null("last_exit")),
        _ => Err(NoAnswer),
    }
}

/// A list in an answer. Without any entry, it may be null.
fn entries(answer: &[u8], list: &str) -> Result<Vec<Value>, NoAnswer> {
    let answer: Value = serde_json::from_slice(answer).map_err(|_| NoAnswer)?;
    match answer.get(list) {
        Some(Value::Array(entries)) => Ok(entries.clone()),
        Some(Value::Null) => Ok(Vec::new()),
        _ => Err(NoAnswer),
    }
}

/// There is no block with this ID, or it cannot be one. Seen with the real Rex, for questions and for `capture`.
const NO_BLOCK: End = End::Exited(3);
/// The server could not be reached.
const NO_SERVER: End = End::Exited(4);
const UNKNOWN_WORDS: End = End::Exited(2);
const SILENT: &str = "Rex does not answer";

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
            (NO_SERVER, _) => Look::Fine(format!(
                "{} (no server is running; Rex starts one with the first goal, unless its autostart is switched off)",
                rex()
            )),
            (UNKNOWN_WORDS, _) => Look::Unclear("this version of Rex cannot be asked without starting its server. See whether `rex ls` works in this terminal".into()),
            (End::TimedOut, _) => Look::obstacle(
                format!("Rex did not answer within {}s", probe.limit.as_secs()),
                repair,
            ),
            (_, out) => Look::obstacle(format!("Rex does not answer: {}", last_words(&out)), repair),
        }
    }

    fn open(&self, opening: &Opening) -> Result<Place, StartError> {
        // Nothing has been started yet.
        let silent = |NoAnswer| StartError::Passing {
            why: SILENT.into(),
            may_run: false,
        };
        if let Some(session) = self.stray(opening).map_err(silent)? {
            let who = format!("the agent {} in the session {session}", opening.old.name);
            return Err(in_the_way(&who, opening.dir).into());
        }
        // --keep-open leaves the session of an agent that has exited. Nobody needs it once a new one
        // starts. Only an agent that Rex says has ended is closed, never one that it just does not find.
        if let Some(old) = &opening.old.place.workspace
            && old.starts_with("session:")
            && self.lives(&opening.old).map_err(silent)? == Some(false)
        {
            self.program.finish(&["kill", old], &self.limits.question());
        }
        let dir = opening.dir.to_string_lossy();
        let mut args = vec!["new", opening.label, "--cwd", &dir, "--keep-open", "--json"];
        args.extend(["--", &opening.launch.kind]);
        let own = opening.launch.all_args();
        args.extend(own.iter().map(String::as_str));
        let (end, out) = self.program.limited(&args, &self.limits.change());
        let answer = json(&out, "/initial_windows/0/block_ids/0");
        let pane =
            found(&answer, "/initial_windows/0/block_ids/0").filter(|block| !block.is_empty());
        if pane.is_none() {
            if end == End::TimedOut {
                let why = too_late_to_tell("Rex", self.limits.change);
                return Err(format!("cannot create a Rex session: {why}").into());
            }
            return Err(format!("cannot create a Rex session: {}", beginning(&out)).into());
        }
        Ok(Place {
            pane,
            workspace: found(&answer, "/session_id"),
        })
    }

    /// Wait until it reports that it accepts input.
    fn wait_for_input(&self, worker: &Worker) -> Result<(), StartError> {
        let silent = |NoAnswer| StartError::Passing {
            why: format!("cannot start the agent: {SILENT}"),
            may_run: true,
        };
        for round in 0..self.ready_secs {
            let answer = self.call(worker, "program_status").map_err(silent)?;
            let answer = answer.unwrap_or_default();
            match found(&answer, "/records/0/state").as_deref() {
                Some("idle" | "done") => return Ok(()),
                Some("blocked") => return Err(StartError::Final(AT_A_DIALOG.into())),
                _ => {}
            }
            if round > 0 && !self.alive(worker).map_err(silent)? {
                let words = last_lines(&self.read(worker).unwrap_or_default());
                return Err(StartError::Ended {
                    why: format!("cannot start the agent: {words}"),
                    at_once: false,
                });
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
        let Ok(answer) = self.call(worker, "program_status") else {
            return Presence::NoAnswer;
        };
        let record = answer
            .as_ref()
            .and_then(|answer| answer.pointer("/records/0"));
        if let Some(record) = record.filter(|record| record.is_object()) {
            return Presence::Alive {
                status: Status::from_word(&raw(&record["state"])),
                marker: raw(&record["updated_at"]),
            };
        }
        match self.alive(worker) {
            Err(NoAnswer) => Presence::NoAnswer,
            Ok(false) => Presence::Gone,
            Ok(true) => Presence::Alive {
                status: Status::Blocked,
                marker: "0".into(),
            },
        }
    }

    /// Enter goes separately. The agent needs a moment to take in a long paste, and an Enter that
    /// arrives before that is lost.
    fn send(&self, worker: &Worker, text: &str) -> SendAnswer {
        let Some(block) = worker.place.pane() else {
            return SendAnswer::NotTyped;
        };
        let write = ["send", "-s", block, "-b", block];
        let written = self.program.feed(&write, text, &self.limits.change());
        if written != End::Exited(0) {
            return SendAnswer::from_end(written);
        }
        sleep(self.enter_delay);
        // Without the Enter the text stays in the input, and yet this counts as "not typed", so it is sent again.
        let enter = ["send-key", "-s", block, "-b", block, "enter"];
        SendAnswer::from_end(self.program.finish(&enter, &self.limits.change()))
    }

    fn read(&self, worker: &Worker) -> Option<String> {
        let Some(block) = worker.place.pane() else {
            return Some(String::new());
        };
        let args = ["capture", "-s", block, "-b", block, "--trim", "--unwrap"];
        // Empty lines at the end count, as they do for the tail command.
        let said = self.program.outputs(&args, &self.limits.question());
        match said.end {
            End::Exited(0) => {}
            NO_BLOCK => return Some(String::new()),
            _ => return None,
        }
        let lines = said.out.split_inclusive(|byte| *byte == b'\n');
        let lines: Vec<&[u8]> = lines.collect();
        Some(text(
            &lines[lines.len().saturating_sub(self.read_lines)..].concat(),
        ))
    }

    fn process_group(&self, worker: &Worker) -> Option<u32> {
        let answer = self.call(worker, "process").ok()??;
        let pid = found(&answer, "/foreground/pid")?.parse().ok()?;
        Processes::list(&self.ps)?.group_of(pid)
    }

    fn close(&self, workspace: &str) -> bool {
        let args = ["kill", workspace];
        self.program.finish(&args, &self.limits.change()) == End::Exited(0)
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
        let args = ["window", "rename", name];
        Some(match program.limited(&args, &self.limits.question()) {
            (End::Exited(0), _) => Ok(()),
            (End::TimedOut, _) => Err(too_late("Rex", self.limits.question)),
            (_, out) => Err(beginning(&out)),
        })
    }

    fn notify(&self, title: &str, body: &str) -> Result<(), String> {
        let probe = &self.limits.question();
        desktop::show(&self.osascript, &self.notify_send, probe, title, body)
    }

    fn cannot_notify(&self) -> Option<Obstacle> {
        desktop::obstacle(&self.osascript, &self.notify_send)
    }
}
