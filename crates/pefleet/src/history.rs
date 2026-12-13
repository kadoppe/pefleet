//! `history.jsonl`: a line whenever a goal moves, a check asks for a fix, or a daemon starts or ends. It is only for
//! looking back, also at goals that are gone from the queue. No decision depends on it, and the queue is right if the
//! two differ.
//!
//! Lines are only ever added. Programs that do not know the file leave it alone, and a person may shorten it or
//! remove it. So anything can be missing, and what is missing stays unknown.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use pefleet_kernel::Time;
use pefleet_kernel::json::get;
use pefleet_kernel::times::{Move, State};
use serde_json::{Value, json};

/// The line for the start of a daemon. The settings may have another limit of goals at once by now.
pub fn run(at: Time, pid: u32, version: &str, limit: usize) -> Value {
    json!({"at": at, "event": "run", "pid": pid, "version": version, "limit": limit})
}

/// The line for its end. One that is killed leaves none.
pub fn stop(at: Time, pid: u32) -> Value {
    json!({"at": at, "event": "stop", "pid": pid})
}

pub fn path(home: &Path) -> PathBuf {
    home.join("history.jsonl")
}

/// Add lines with one write, so that those of two processes do not mix. This does not create the home, because somebody
/// may have moved or removed it while a daemon runs.
pub fn append(home: &Path, lines: &[Value]) -> Result<(), String> {
    if lines.is_empty() {
        return Ok(());
    }
    let path = path(home);
    let add = || {
        let mut options = OpenOptions::new();
        let mut file = options.create(true).read(true).append(true).open(&path)?;
        let mut text = String::new();
        // A write that failed halfway, on a full disk for example, must not spoil the next line too.
        if file.seek(SeekFrom::End(0))? > 0 {
            let mut last = [0];
            file.seek(SeekFrom::End(-1))?;
            file.read_exact(&mut last)?;
            if last != *b"\n" {
                text.push('\n');
            }
        }
        for line in lines {
            text += &format!("{line}\n");
        }
        file.write_all(text.as_bytes())
    };
    add().map_err(|error| format!("cannot write {}: {error}", path.display()))
}

/// What is known about a time
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Past {
    /// When the history begins. None if there is none
    pub since: Option<Time>,
    /// In the order in which they began
    pub stays: Vec<Stay>,
    pub runs: Vec<Run>,
    /// The lines about goals themselves, in the order of the file
    pub moves: Vec<Move>,
}

/// A goal was in one state at one step.
#[derive(Clone, Debug, PartialEq)]
pub struct Stay {
    pub goal: String,
    pub step: String,
    pub index: usize,
    pub of: usize,
    pub gate: bool,
    pub resources: Vec<String>,
    pub state: State,
    pub from: Time,
    /// None for the last thing that is known about the goal. If the queue says something else by now, an older
    /// pefleet or a person has moved it since, and nobody knows when.
    pub to: Option<Time>,
}

/// A daemon ran, with this limit of goals at once.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub pid: u64,
    pub version: Option<String>,
    pub limit: u64,
    pub from: Time,
    /// None if nothing tells of its end. It runs, or was killed. If another one has started since, this is the last time
    /// at which a goal went on without a person.
    pub to: Option<Time>,
}

/// What overlaps the time from `start` on. This reads the whole file, because a goal can have been where it is for any
/// time.
pub fn since(home: &Path, start: Time) -> Result<Past, String> {
    let path = path(home);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(format!("cannot read {}: {error}", path.display())),
    };
    let lines = bytes.split(|byte| *byte == b'\n');
    // Not half a line, and nothing that only a later version knows
    let mut past = read(lines.filter_map(|line| serde_json::from_slice(line).ok()));
    let overlaps = |to: Option<Time>| to.is_none_or(|to| to > start);
    past.stays.retain(|stay| overlaps(stay.to));
    past.runs.retain(|run| overlaps(run.to));
    past.moves.retain(|line| line.at >= start);
    Ok(past)
}

fn read(lines: impl Iterator<Item = Value>) -> Past {
    let mut past = Past::default();
    // What each goal is doing, the running daemon, and the last sign of it
    let mut open: HashMap<String, Stay> = HashMap::new();
    let mut running: Option<Run> = None;
    let mut sign = 0;
    for line in lines {
        let number = |key| get(&line, key).as_u64();
        let Some(at) = get(&line, "at").as_i64() else {
            continue;
        };
        past.since.get_or_insert(at);
        // The clock can have been set back.
        let end = |run: Run, to: Time| Run {
            to: Some(to.max(run.from)),
            ..run
        };
        match get(&line, "event").as_str() {
            Some("run") => {
                past.runs.extend(running.take().map(|run| end(run, sign)));
                running = number("pid").zip(number("limit")).map(|(pid, limit)| Run {
                    pid,
                    version: get(&line, "version").as_str().map(String::from),
                    limit,
                    from: at,
                    to: None,
                });
            }
            Some("stop") => {
                let ended = running.take_if(|run| Some(run.pid) == number("pid"));
                past.runs.extend(ended.map(|run| end(run, at)));
            }
            event => {
                if let Some("launch" | "start" | "wait" | "arrive" | "errand" | "return" | "fix") =
                    event
                {
                    sign = at;
                }
                if let Ok(line) = serde_json::from_value::<Move>(line) {
                    past.moves.push(line.clone());
                    // After a fix, the goal stays where it is.
                    if line.event != "fix" {
                        past.stays.extend(change(&mut open, line));
                    }
                }
            }
        }
    }
    past.stays.extend(open.into_values());
    past.stays
        .sort_by(|a, b| (a.from, &a.goal).cmp(&(b.from, &b.goal)));
    past.runs.extend(running);
    past
}

/// Let a goal move, and return where it was until then. If the line does not fit what is known, something in between
/// is missing, and nobody knows when that ended.
fn change(open: &mut HashMap<String, Stay>, line: Move) -> Option<Stay> {
    let before = open.remove(&line.goal);
    let before = before.filter(|stay| {
        line.was == Some(stay.state.at(&stay.step)) && line.since == Some(stay.from)
    });
    if let Some(state) = line.state {
        let stay = Stay {
            goal: line.goal.clone(),
            step: line.step,
            index: line.index,
            of: line.of,
            gate: line.gate,
            resources: line.resources,
            state,
            from: line.at,
            to: None,
        };
        open.insert(line.goal, stay);
    }
    before.map(|stay| Stay {
        to: Some(line.at.max(stay.from)),
        ..stay
    })
}
