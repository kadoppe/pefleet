//! `history.jsonl`: a line whenever a goal moves, a check asks for a fix, or a daemon starts or ends. It is only for
//! looking back, also at goals that are gone from the queue. No decision depends on it, and the queue is right if the
//! two differ.
//!
//! Lines are only ever added. Programs that do not know the file leave it alone, and a person may shorten it or
//! remove it. So anything can be missing, and what is missing stays unknown.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use pefleet_kernel::Time;
use pefleet_kernel::past::Past;
use serde_json::{Value, json};

/// The line for the start of a daemon. The settings may have another limit of goals at once by now, and other numbers of
/// places. `follows` says whether a follower is set. Without one, what an earlier one said is over.
pub fn run(
    at: Time,
    pid: u32,
    version: &str,
    limit: usize,
    places: &BTreeMap<String, NonZeroUsize>,
    follows: bool,
) -> Value {
    json!({"at": at, "event": "run", "pid": pid, "version": version, "limit": limit, "places": places, "follows": follows})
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

/// What overlaps the time from `start` on. This reads the whole file, because a goal can have been where it is for any
/// time.
pub fn since(home: &Path, start: Time) -> Result<Past, String> {
    let (mut past, _) = read_all(home, false)?;
    let overlaps = |to: Option<Time>| to.is_none_or(|to| to > start);
    past.stays.retain(|stay| overlaps(stay.to));
    past.runs.retain(|run| overlaps(run.to));
    past.moves.retain(|line| line.at >= start);
    past.holes.retain(|hole| hole.to > start);
    Ok(past)
}

/// The whole record and whether any nonblank line was damaged.
pub fn read(home: &Path) -> Result<(Past, bool), String> {
    read_all(home, true)
}

fn read_all(home: &Path, checked: bool) -> Result<(Past, bool), String> {
    let path = path(home);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(format!("cannot read {}: {error}", path.display())),
    };
    let lines = bytes.split(|byte| *byte == b'\n');
    let mut broken = false;
    let values = lines
        .filter(|line| !line.iter().all(u8::is_ascii_whitespace))
        .filter_map(|line| {
            let value = serde_json::from_slice::<Value>(line).ok();
            broken |= value.is_none();
            value
        });
    if !checked {
        return Ok((Past::read(values), false));
    }
    let (past, invalid) = Past::read_checked(values);
    Ok((past, broken || invalid))
}
