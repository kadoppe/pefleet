//! Only messages appended after the snapshot can confirm this particular send.
//! In particular, two nudges may have identical text and timestamps.
use std::collections::BTreeMap;
use std::fs::{self, File, Metadata};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{is_own, project_dirs, usage};

pub(super) fn watch<'a>(
    projects: &Path,
    dir: &Path,
    session: Option<&Path>,
    mark: Option<&str>,
    text: &'a str,
) -> Option<Box<dyn FnMut() -> bool + 'a>> {
    let mut files = BTreeMap::new();
    let mut dirs = Vec::new();
    if let Some(path) = session {
        files.insert(path.to_owned(), Cursor::before(path).ok()?);
    } else {
        // Without a session, only a request with its own mark can identify the worker.
        let mark = mark?;
        if mark.is_empty() || !text.contains(mark) {
            return None;
        }
        dirs.extend(project_dirs(projects, dir));
        for path in sessions(&dirs).ok()? {
            files.insert(path.clone(), Cursor::before(&path).ok()?);
        }
    }
    let expected = normalized(text);
    Some(Box::new(move || {
        // The first prompt can create both the project and the session file.
        for path in sessions(&dirs).unwrap_or_default() {
            files.entry(path).or_default();
        }
        files
            .iter_mut()
            .any(|(path, cursor)| cursor.received(path, &expected).unwrap_or(false))
    }))
}

/// A failed listing before the send must not make an old session look new.
fn sessions(dirs: &[PathBuf]) -> io::Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for dir in dirs {
        let entries = match fs::read_dir(dir) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            other => other?,
        };
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if path.extension().is_some_and(|ext| ext == "jsonl")
                && !entry.file_name().as_encoded_bytes().starts_with(b".")
                && entry.file_type()?.is_file()
            {
                paths.push(path);
            }
        }
    }
    Ok(paths)
}

#[derive(Default)]
struct Cursor {
    identity: Option<(u64, u64)>,
    offset: u64,
    skip_partial: bool,
    invalid: bool,
}

fn open(path: &Path) -> io::Result<(File, Metadata)> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::other("not a session file"));
    }
    Ok((file, meta))
}

impl Cursor {
    fn before(path: &Path) -> io::Result<Self> {
        let (file, meta) = open(path)?;
        let mut last = *b"\n";
        if meta.len() > 0 {
            file.read_exact_at(&mut last, meta.len() - 1)?;
        }
        Ok(Self {
            identity: Some((meta.dev(), meta.ino())),
            offset: meta.len(),
            skip_partial: last != *b"\n",
            invalid: false,
        })
    }

    fn received(&mut self, path: &Path, expected: &str) -> io::Result<bool> {
        if self.invalid {
            return Ok(false);
        }
        let (mut file, meta) = open(path)?;
        let id = (meta.dev(), meta.ino());
        if *self.identity.get_or_insert(id) != id || meta.len() < self.offset {
            self.invalid = true;
            return Ok(false);
        }
        file.seek(SeekFrom::Start(self.offset))?;
        let mut reader = BufReader::new(file.take(meta.len() - self.offset));
        let mut line = Vec::new();
        loop {
            line.clear();
            reader.read_until(b'\n', &mut line)?;
            if !line.ends_with(b"\n") {
                // Leave the offset at the beginning of a line still being written.
                return Ok(false);
            }
            self.offset += line.len() as u64;
            if std::mem::take(&mut self.skip_partial) {
                continue;
            }
            if let Ok(record) = serde_json::from_slice::<Value>(&line)
                && is_own(&record)
                && record["isMeta"] != true
                && record["isCompactSummary"] != true
                && record["toolUseResult"].is_null()
                && super::parts(&record, "user", "tool_result")
                    .next()
                    .is_none()
                && !expected.is_empty()
                && normalized(&usage::typed(&record)) == expected
            {
                return Ok(true);
            }
        }
    }
}

fn normalized(text: &str) -> String {
    text.replace("\r\n", "\n").trim_end_matches('\n').to_owned()
}
