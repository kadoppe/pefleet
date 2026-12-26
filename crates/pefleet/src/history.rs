//! `history.jsonl`: a line whenever a goal moves, a check asks for a fix, or a daemon starts or ends. It is for
//! looking back, also at goals that are gone from the queue. No goal decision depends on it, and the queue is right if the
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

/// Older daemons have no reader description. Corroborate the announcement
/// of a known lock holder only. Missing or ambiguous history proves nothing.
pub(crate) fn legacy_version(home: &Path, pid: i32, announced: i64) -> Option<String> {
    const LIMIT: u64 = 256 * 1024;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path(home))
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let start = meta.len().saturating_sub(LIMIT);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 != meta.len() - start || bytes.last() != Some(&b'\n') {
        return None;
    }
    let mut lines = bytes.split(|b| *b == b'\n');
    if start != 0 {
        lines.next();
    }
    for line in lines.rev().skip(1) {
        let record: Value = serde_json::from_slice(line).ok()?;
        match record["event"].as_str()? {
            "stop" => return None,
            "run" => {
                let at = record["at"].as_i64()?;
                if record["pid"] != pid || !(announced..=announced.saturating_add(1)).contains(&at)
                {
                    return None;
                }
                return Some(record["version"].as_str()?.to_owned());
            }
            _ => {}
        }
    }
    None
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

/// The last observed file length can include an unfinished record.
#[derive(Default)]
pub(crate) struct Cursor {
    // Starting before the file exists is still a baseline at byte zero.
    following: bool,
    file: Option<(u64, u64)>,
    length: u64,
    complete: u64,
}

pub(crate) struct Batch {
    pub moves: Vec<pefleet_kernel::times::Move>,
    pub first: usize,
    pub incomplete: bool,
}

impl Cursor {
    /// Inspect a bounded suffix. Never splice a partial write onto a different file.
    pub fn recent(&mut self, home: &Path, baseline: bool) -> std::io::Result<Option<Batch>> {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

        const BYTES: u64 = 1024 * 1024;
        const LINES: usize = 4096;
        self.following |= baseline;
        let mut file = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(path(home))
        {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound && self.file.is_none() => return Ok(None),
            Err(e) => return Err(e),
        };
        let info = file.metadata()?;
        if !info.is_file() {
            return Err(ErrorKind::InvalidData.into());
        }
        let id = (info.dev(), info.ino());
        let end = info.len();
        if self.file == Some(id) && end == self.length {
            return Ok(None);
        }
        let offset = end.saturating_sub(BYTES);
        file.seek(SeekFrom::Start(offset))?;
        let mut bytes = vec![0; (end - offset) as usize];
        file.read_exact(&mut bytes)?;
        let mut ends = bytes
            .iter()
            .enumerate()
            .rev()
            .filter_map(|(i, b)| (*b == b'\n').then_some(i + 1));
        let finish = ends.next().unwrap_or(0);
        let begin = ends.nth(LINES - 1).unwrap_or_else(|| {
            if offset == 0 {
                0
            } else {
                bytes
                    .iter()
                    .position(|b| *b == b'\n')
                    .map_or(finish, |i| i + 1)
            }
        });
        let old = self.complete;
        let skipped = old < offset + begin as u64;
        let gap = self.file.is_some_and(|previous| previous != id)
            || end < self.length
            || (self.following && skipped);
        self.file = Some(id);
        self.length = end;
        self.complete = offset + finish as u64;
        let mut batch = Batch {
            moves: Vec::new(),
            first: 0,
            incomplete: gap || skipped,
        };
        if baseline || gap {
            return Ok(Some(batch));
        }
        let mut position = offset + begin as u64;
        for row in bytes[begin..finish].split_inclusive(|b| *b == b'\n') {
            position += row.len() as u64;
            let parsed = serde_json::from_slice::<Value>(row).ok();
            if matches!(
                parsed.as_ref().and_then(|v| v["event"].as_str()),
                Some("run" | "stop" | "turn")
            ) {
                continue;
            }
            if let Some(line) = parsed.and_then(|value| serde_json::from_value(value).ok()) {
                batch.moves.push(line);
                if position <= old {
                    batch.first = batch.moves.len();
                }
            } else {
                batch.incomplete = true;
                batch.moves.clear();
                batch.first = 0;
            }
        }
        Ok(Some(batch))
    }
}
