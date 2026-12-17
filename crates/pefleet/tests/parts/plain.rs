//! A terminal for tests that are not about one. It is there so that a goal gets on, starts no program, and plays the
//! workers too.
//!
//! Its state is in the files of `tests/fake-herdr`, so what [`crate::common::Stage`] can do with the workers there works here as
//! well: `agents/`, `out/`, `behavior/`, `panes/`, `procinfo/`, `calls.log` and `notify.log`. Of the behaviors it knows
//! those in [`Plain::act`]. `parts/terminals.rs` holds it to what the stand-in for Herdr answers.
//!
//! It never fails: every request arrives, every agent starts, and every question has an answer. A test about the
//! opposite needs a real driver, or a terminal around this one that gives other answers, as in `rounds.rs`.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

use pefleet::drivers::{
    LaunchSpec, Look, Obstacle, Opening, Place, Presence, Probe, SendAnswer, StartError, Status,
    Terminal, Worker,
};
use pefleet::settings::Settings;

use crate::common::{read, run_git, write};

pub struct Plain {
    /// The directory `stub` of the stage
    pub stub: PathBuf,
}

/// For `Settings::terminals`: it stands in for every terminal, whatever its name.
pub fn plain(settings: &Settings, _: &str) -> Option<Box<dyn Terminal>> {
    let stub = settings.home.with_file_name("stub");
    Some(Box::new(Plain { stub }))
}

impl Plain {
    fn file(&self, kind: &str, name: &str) -> PathBuf {
        self.stub.join(kind).join(name)
    }

    fn append(&self, file: PathBuf, line: &str) {
        let file = OpenOptions::new().create(true).append(true).open(file);
        writeln!(file.unwrap(), "{line}").unwrap();
    }

    fn called(&self, call: &str) {
        self.append(self.stub.join("calls.log"), call);
    }

    /// The status of an agent with the number of its changes, or nothing if there is none
    fn agent(&self, name: &str) -> Option<(String, u32)> {
        let agent = fs::read_to_string(self.file("agents", name)).ok()?;
        let (status, changes) = agent.trim().split_once(' ').unwrap();
        Some((status.into(), changes.parse().unwrap()))
    }

    /// What the worker does with a request.
    fn act(&self, worker: &Worker, id: &str, token: &str) {
        let behavior = read(&self.file("behavior", worker.name));
        let status = match behavior.trim() {
            "working" => "working",
            "silent" => "idle",
            "human" => {
                let asks = format!("⏺ PEFLEET_NEED_HUMAN: {token} please choose an approach");
                self.append(self.file("out", worker.name), &asks);
                "idle"
            }
            behavior => {
                let pane = worker.place.pane.as_deref().unwrap();
                let dir = PathBuf::from(read(&self.file("panes", pane)));
                match behavior.split_once(':') {
                    Some(("make", file)) => write(&dir.join(file), "made\n"),
                    Some(("commit", file)) => {
                        write(&dir.join(file), &format!("made by {}\n", worker.name));
                        run_git(&dir, &["add", "-A"]);
                        run_git(&dir, &["commit", "-q", "-m", &format!("stub: {file}")]);
                    }
                    Some(("branch", name)) => {
                        run_git(&dir, &["switch", "-q", "-c", name]);
                    }
                    _ => assert!(["", "done"].contains(&behavior), "unknown: {behavior}"),
                }
                let declared = format!("⏺ PEFLEET_DONE: {id} {token}");
                self.append(self.file("out", worker.name), &declared);
                "idle"
            }
        };
        let (_, changes) = self.agent(worker.name).unwrap();
        let agent = format!("{status} {}\n", changes + 1);
        write(&self.file("agents", worker.name), &agent);
    }
}

impl Terminal for Plain {
    fn look(&self, _: &Probe) -> Look {
        Look::Fine("plain".into())
    }

    fn open(&self, opening: &Opening) -> Result<Place, StartError> {
        self.called(&format!("workspace create {}", opening.label));
        // No place is used twice.
        let calls = self.stub.join("calls.log");
        let count = read(&calls).matches("workspace create").count();
        let workspace = format!("w{count}");
        let pane = format!("{workspace}-pane");
        write(&self.file("panes", &pane), opening.dir.to_str().unwrap());
        Ok(Place {
            pane: Some(pane),
            workspace: Some(workspace),
        })
    }

    fn start(&self, worker: &Worker, _: &LaunchSpec) -> Result<(), StartError> {
        self.called(&format!("agent start {}", worker.name));
        write(&self.file("out", worker.name), "");
        write(&self.file("agents", worker.name), "idle 1\n");
        Ok(())
    }

    fn wait_for_input(&self, _: &Worker) -> Result<(), StartError> {
        Ok(())
    }

    fn state(&self, worker: &Worker) -> Presence {
        let Some((status, changes)) = self.agent(worker.name) else {
            return Presence::Gone;
        };
        let status = match &*status {
            "idle" => Status::Idle,
            "done" => Status::Done,
            "working" => Status::Working,
            "blocked" => Status::Blocked,
            other => panic!("unknown: {other}"),
        };
        Presence::Alive {
            status,
            marker: changes.to_string(),
        }
    }

    fn send(&self, worker: &Worker, text: &str) -> SendAnswer {
        match self.state(worker) {
            Presence::Alive {
                status: Status::Blocked,
                ..
            } => return SendAnswer::AtDialog,
            Presence::Alive { .. } => {}
            _ => return SendAnswer::NotInFront,
        }
        let first = text.lines().next().unwrap_or_default();
        self.called(&format!("agent prompt {} {first}", worker.name));
        self.append(self.file("out", worker.name), &format!("❯ {text}"));
        let id = worker.name.strip_prefix("pf-").unwrap();
        // A nudge has no token, so the one before it counts.
        let known = self.stub.join(format!("token.{}", worker.name));
        let token = text.split_once(&format!("`{id}` and `"));
        let token = token.and_then(|(_, rest)| rest.split_once('`'));
        if let Some((token, _)) = token {
            write(&known, token);
        }
        self.act(worker, id, &read(&known));
        SendAnswer::Arrived { alone: true }
    }

    fn read(&self, worker: &Worker) -> Option<String> {
        let screen = read(&self.file("out", worker.name));
        Some(screen.trim_end().into())
    }

    /// Nobody can tell.
    fn last_words(&self, _: &Worker) -> String {
        String::new()
    }

    fn process_group(&self, worker: &Worker) -> Option<u32> {
        let pane = worker.place.pane.as_deref()?;
        let group = read(&self.file("procinfo", pane));
        // Without the file, one that is in no table of processes
        Some(group.trim().parse().unwrap_or(99))
    }

    fn close(&self, workspace: &str) -> bool {
        self.called(&format!("workspace close {workspace}"));
        true
    }

    fn notify(&self, title: &str, body: &str) -> Result<(), String> {
        self.called(&format!("notification show {title} --body {body}"));
        self.append(self.stub.join("notify.log"), title);
        Ok(())
    }

    fn cannot_notify(&self) -> Option<Obstacle> {
        None
    }
}
