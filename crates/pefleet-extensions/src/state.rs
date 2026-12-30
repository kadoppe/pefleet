//! The files in the state directory of a goal, as requests and extensions know them.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::answer::End;
use crate::json::{self, Object};
use crate::run;
use crate::world::World;

/// The last range review of this goal. The marks themselves stay with the review tool.
pub fn last_review(world: &World) -> Option<String> {
    fs::read_to_string(world.state().ok()?.join("crit-session")).ok()
}

pub fn remember_review(world: &World, session: &str) -> Result<(), End> {
    use std::io::Write;
    let dir = world.state()?;
    let temp = dir.join(format!("crit-session.{}", run::me()));
    let save = || {
        let mut file = fs::File::create_new(&temp)?;
        file.write_all(session.as_bytes())?;
        fs::rename(&temp, dir.join("crit-session"))
    };
    save().map_err(|_| End::Broken("cannot remember the review session".into()))
}

/// Keep separate records for different review subjects, including concurrent parts.
pub fn has_review_records(world: &World) -> bool {
    world
        .state()
        .is_ok_and(|dir| dir.join("crit-round").exists())
}

pub fn review_record(world: &World, key: &str) -> Option<Receipt> {
    let root = world.state().ok()?.canonicalize().ok()?;
    Receipt::private_dir(&root, "crit-round").ok()?;
    let record = Receipt::open(
        &root.join("crit-round"),
        world.sandbox(),
        key,
        libc::LOCK_EX | libc::LOCK_NB,
    )
    .ok()?;
    if record
        .path
        .symlink_metadata()
        .is_ok_and(|m| m.len() > 4_000_000)
    {
        return None;
    }
    Some(record)
}

pub fn review_generation() -> Option<String> {
    use std::io::Read;
    let mut bytes = [0u8; 16];
    fs::File::open("/dev/urandom")
        .ok()?
        .read_exact(&mut bytes)
        .ok()?;
    Some(format!("{:032x}", u128::from_be_bytes(bytes)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewAnswers {
    pub version: u32,
    pub round: String,
    pub from: Option<String>,
    pub to: Option<String>,
    pub files: Option<Vec<String>>,
    pub answers: Vec<ReviewAnswer>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewAnswer {
    pub key: String,
    pub body: String,
}

pub fn review_answers(world: &World) -> std::io::Result<ReviewAnswers> {
    use std::io::{ErrorKind, Read};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let root = world.state().map_err(|_| ErrorKind::NotFound)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(root.join("crit-answers.json"))?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.nlink() != 1 || meta.len() > 100_000 {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(serde_json::from_reader(file.take(100_001))?)
}

/// An entry of `prs.json`, as far as anybody here reads it: a pull request of the goal when `github/pr` has looked. They are
/// in the order in which they are stacked, the lowest first.
///
/// An older version can have written the file, and an older one or somebody's own extension can read it.
#[derive(Debug, Deserialize, PartialEq)]
pub struct PullRequest {
    pub url: String,
    pub branch: String,
    pub state: String,
    /// The commit that the branch had here
    #[serde(default, rename = "headRefOid", deserialize_with = "word")]
    pub commit: Option<String>,
    #[serde(rename = "diffLines")]
    pub diff_lines: Option<u64>,
}

/// The same entry with everything that `github/pr` writes into it
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewPullRequest {
    pub branch: String,
    pub url: String,
    pub state: String,
    pub is_draft: bool,
    /// The commit that the branch has here, also if GitHub has merged a later one
    pub head_ref_oid: String,
    pub base_ref_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff_lines: Option<u64>,
}

/// The pull requests of the goal. `None` if `github/pr` has not written any file yet.
pub fn pull_requests(world: &World) -> Result<Option<Vec<Object<PullRequest>>>, End> {
    let path = prs(world)?;
    if !path.exists() {
        return Ok(None);
    }
    let found: Option<Vec<Object<PullRequest>>> = fs::read(&path)
        .ok()
        .and_then(|text| serde_json::from_slice(&text).ok());
    let wrong = || End::Broken(format!("{} is not what github/pr writes", path.display()));
    let mut found = found.ok_or_else(wrong)?;
    // What a worker has added to the file does not count for a goal whose pull request a person has named.
    if let Some(named) = world.pull_request() {
        found.retain(|one| one.url == named);
    }
    Ok(Some(found))
}

/// Leave out of `prs.json`, as it was read, what a worker has added beside the pull request that a person has named. Without
/// one, everything stays.
pub fn only_named(world: &World, prs: &mut Value) {
    if let (Some(named), Some(list)) = (world.pull_request(), prs.as_array_mut()) {
        list.retain(|one| one.get("url").and_then(Value::as_str) == Some(&*named));
    }
}

/// The pull requests that `github/pr` has found the last time. It is about to write the file again, so an empty one is none.
pub fn last_pull_requests(world: &World) -> Result<Vec<Object<PullRequest>>, End> {
    let text = fs::read(prs(world)?);
    if text.is_ok_and(|text| text.trim_ascii().is_empty()) {
        return Ok(vec![]);
    }
    Ok(pull_requests(world)?.unwrap_or_default())
}

/// Write `prs.json` as a whole, since somebody can read it at any time.
pub fn write_pull_requests(world: &World, found: &[NewPullRequest]) -> Result<(), End> {
    let path = prs(world)?;
    let new = path.with_extension("json.tmp");
    let write = || {
        fs::write(&new, serde_json::to_string(found)? + "\n")?;
        fs::rename(&new, &path)
    };
    write().map_err(|error| End::Broken(format!("cannot write {}: {error}", path.display())))
}

/// Where `prs.json` is
pub fn prs(world: &World) -> Result<PathBuf, End> {
    Ok(world.state()?.join("prs.json"))
}

/// `reviewing.json` in this state directory, in which a goal that reviews a pull request of somebody else names it
pub struct Reviewing(PathBuf);

/// The entry of `reviewing.json`
#[derive(Deserialize)]
struct Reviewed {
    url: String,
}

impl Reviewing {
    pub fn history(&self) -> Option<Value> {
        let path = self.0.with_file_name("comments.json");
        if path.is_symlink() || self.0.is_symlink() || !path.is_file() || !self.0.is_file() {
            return None;
        }
        let comments: Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
        Some(serde_json::json!({"url":self.url()?,"commit":comments["commit_id"]}))
    }
    pub fn of(state: &Path) -> Self {
        Reviewing(state.join("reviewing.json"))
    }

    pub fn is_there(&self) -> bool {
        self.0.exists()
    }

    pub fn path(&self) -> String {
        self.0.display().to_string()
    }

    /// The address that it names, without any judgement of it. `None` if it is no file of that form, also if it is no file
    /// at all, since a pipe would make this wait.
    pub fn url(&self) -> Option<String> {
        let is_file = fs::metadata(&self.0).is_ok_and(|about| about.is_file());
        let text = fs::read(&self.0).ok().filter(|_| is_file)?;
        let found = serde_json::from_value::<Object<Reviewed>>(json::read(&text)?).ok()?;
        Some(found.0.url)
    }
}

/// `segments.json`, in which the worker says into which branches it has split the work of the goal
pub struct Split(PathBuf);

/// One of these branches. What is missing, empty or no text is `None`, so that a message can name all of it.
#[derive(Debug, Deserialize, PartialEq)]
pub struct Segment {
    #[serde(default, deserialize_with = "word")]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "word")]
    pub branch: Option<String>,
    /// The branch on which it builds, which is that of an earlier one or any other
    #[serde(default)]
    pub base: Base,
    /// Why this one can be released without those after it
    #[serde(default, deserialize_with = "word")]
    pub releasable_why: Option<String>,
}

/// What a segment says about its base
#[derive(Debug, Default, Deserialize, PartialEq)]
#[serde(from = "Value")]
pub enum Base {
    /// Nothing, `null` or an empty text
    #[default]
    Missing,
    Branch(String),
    /// Something else than a text, so nobody can compare it with a branch
    Wrong,
}

impl From<Value> for Base {
    fn from(value: Value) -> Self {
        match value {
            Value::Null => Base::Missing,
            Value::String(text) if text.is_empty() => Base::Missing,
            Value::String(text) => Base::Branch(text),
            _ => Base::Wrong,
        }
    }
}

impl Base {
    pub fn branch(&self) -> Option<&str> {
        match self {
            Base::Branch(name) => Some(name),
            Base::Missing | Base::Wrong => None,
        }
    }
}

#[derive(Deserialize)]
struct Segments {
    segments: Vec<Object<Segment>>,
}

impl Split {
    pub fn of(world: &World) -> Result<Self, End> {
        Ok(Split(world.state()?.join("segments.json")))
    }

    /// Was the work split? An empty file counts as none.
    pub fn is_there(&self) -> bool {
        fs::metadata(&self.0).is_ok_and(|about| about.len() > 0)
    }

    /// The path, for a message
    pub fn path(&self) -> String {
        self.0.display().to_string()
    }

    /// The branches in their order, the lowest first. `None` if the file does not have the right form. One with nothing but
    /// blanks names no branch.
    pub fn segments(&self) -> Option<Vec<Object<Segment>>> {
        let text = fs::read(&self.0).ok()?;
        if text.trim_ascii().is_empty() {
            return Some(vec![]);
        }
        let read = serde_json::from_value::<Object<Segments>>(json::read(&text)?);
        Some(read.ok()?.0.segments)
    }
}

/// Does this file in the directory of the goal, such as `before-merge.md`, say anything? One that is not there says nothing.
pub fn says_something(world: &World, name: &str) -> Result<bool, End> {
    let path = world.state()?.join(name);
    if !path.exists() {
        return Ok(false);
    }
    let cannot = |_| End::Broken(format!("cannot read {name} in the directory of the goal"));
    let text = fs::read(&path).map_err(cannot)?;
    Ok(text.iter().any(|byte| !b" \t\n\x0b\x0c\r".contains(byte)))
}

impl Split {
    /// What the last segment names as its branch, as jq gives it for `.segments[-1].branch`: `null` for nothing. `None` if the
    /// file is not there, or has nothing but blanks.
    pub fn last_branch(&self) -> Result<Option<String>, End> {
        if !self.0.exists() {
            return Ok(None);
        }
        let wrong = || End::Broken(format!("{} is not as expected", self.path()));
        let text = fs::read(&self.0).map_err(|_| wrong())?;
        if text.trim_ascii().is_empty() {
            return Ok(None);
        }
        let file = json::lossy(&text).ok_or_else(wrong)?;
        let last = match &file {
            Value::Null => &Value::Null,
            Value::Object(file) => match file.get("segments").unwrap_or(&Value::Null) {
                Value::Null => &Value::Null,
                Value::Array(segments) => match segments.last().unwrap_or(&Value::Null) {
                    Value::Null => &Value::Null,
                    Value::Object(segment) => segment.get("branch").unwrap_or(&Value::Null),
                    _ => return Err(wrong()),
                },
                _ => return Err(wrong()),
            },
            _ => return Err(wrong()),
        };
        let raw = match last {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        Ok(Some(raw.trim_end_matches('\n').to_string()))
    }
}

/// A text that is not empty, or else `None`
fn word<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::String(text) if !text.is_empty() => Some(text),
        _ => None,
    })
}

/// What `github/ask-again` keeps in `ask-again.json` about one pull request. Copies of the old script read and write it
/// too, so it has the same fields with the same types.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Asked {
    /// The number of the pull request
    pub number: u64,
    /// The name of its card
    pub name: String,
    /// Its commit at the last look
    pub head: String,
    /// The IDs of those who were asked, or for whom the person has said no, at this commit
    pub handled: Vec<String>,
    /// The logins of those who were asked after the last answer
    pub sent: Vec<String>,
    /// The logins of those whom GitHub refused then
    pub denied: Vec<String>,
    /// Those whom GitHub has refused, and of whom the person has not heard yet
    pub refused: Vec<String>,
    /// Is the next look the one to say so?
    pub ready: bool,
    /// The commit that the last answer was about, if it was too late
    pub unused: String,
    /// What was asked, if anything
    #[serde(default)]
    pub card: Option<AskedCard>,
}

/// The question to the person about a pull request
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct AskedCard {
    /// Is the card there? It is written only after this note.
    pub asked: bool,
    /// The commit that it is about
    pub head: String,
    pub people: Vec<Object<Reviewer>>,
    /// The text of the card, as it was written
    pub text: serde_json::Map<String, Value>,
}

/// Somebody on GitHub
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Reviewer {
    pub id: String,
    pub login: String,
}

/// What `github/ask-again` keeps, by the address of each pull request, in the order in which they came
pub type AskedAbout = Vec<(String, Asked)>;

fn asked_again(world: &World) -> Result<PathBuf, End> {
    Ok(world.state()?.join("ask-again.json"))
}

/// What `github/ask-again` has kept. A file that is not as it writes it counts as none, as with the old script.
pub fn asked(world: &World) -> Result<AskedAbout, End> {
    let path = asked_again(world)?;
    let Ok(text) = fs::read(&path) else {
        return Ok(vec![]);
    };
    let read = || -> Option<AskedAbout> {
        let Value::Object(all) = json::lossy(&text)? else {
            return None;
        };
        let one = |(url, entry): (String, Value)| {
            let entry = serde_json::from_value::<Object<Asked>>(entry).ok()?;
            Some((url, entry.0))
        };
        all.into_iter().map(one).collect()
    };
    Ok(read().unwrap_or_default())
}

/// Write what `github/ask-again` keeps, as a whole, since a copy of it can read it at any time.
pub fn write_asked(world: &World, about: &AskedAbout) -> Result<(), End> {
    let path = asked_again(world)?;
    let all: serde_json::Map<String, Value> = about
        .iter()
        .map(|(url, entry)| {
            (
                url.clone(),
                serde_json::to_value(entry).expect("our own type"),
            )
        })
        .collect();
    let mut text = json::as_jq_writes(&all);
    text.push(b'\n');
    let mut new = path.clone().into_os_string();
    new.push(format!(".{}", std::process::id()));
    let write = || {
        fs::write(&new, &text)?;
        fs::rename(&new, &path)
    };
    write().map_err(|_| {
        let _ = fs::remove_file(&new);
        End::Broken(format!("cannot write {}", path.display()))
    })
}

/// The directory in which `github/answers`, `github/comments` and `github/proposal` keep a file about each card, and in
/// `goals/` one about each goal
pub fn proposals(world: &World) -> Result<PathBuf, End> {
    let home = world
        .home()
        .ok_or_else(|| End::Broken("PEFLEET_HOME is not set".into()))?;
    Ok(PathBuf::from(home).join("proposals"))
}

/// The one document in such a file, as jq reads it. `None` if the file is not there, or has no such document.
///
/// Copies of the old scripts read and write these files too, and they take them as jq does, with whatever is in them. So
/// here they stay values of JSON, and what reads them takes a missing field as `null`, as jq does.
pub fn document(path: &Path) -> Option<Value> {
    json::lossy(&fs::read(path).ok()?)
}

/// Write such a file as a whole, as jq writes it, beside it first. Whoever reads it gets the old or the new one.
pub fn write_document(path: &Path, value: &Value) -> Result<(), End> {
    let mut text = json::as_jq_writes_pretty(value);
    text.push(b'\n');
    let mut new = path.as_os_str().to_owned();
    new.push(".tmp");
    let write = || {
        fs::write(&new, &text)?;
        fs::rename(&new, path)
    };
    write().map_err(|_| End::Broken(format!("cannot write {}", path.display())))
}

/// A person can run a watcher by hand beside the daemon, and only one of the two may post about a card. The lock is a link
/// beside the file of the card that names the process, so that the lock of a process that was ended does not hold.
pub struct Lock {
    path: PathBuf,
    me: String,
}

impl Lock {
    /// The lock of this file, or `None` if another process that runs has it
    pub fn of(file: &Path) -> Option<Lock> {
        let mut path = file.as_os_str().to_owned();
        path.push(".lock");
        let lock = Lock {
            path: path.into(),
            me: run::me().to_string(),
        };
        if symlink(&lock.me, &lock.path).is_ok() {
            return Some(lock);
        }
        let owner = fs::read_link(&lock.path).unwrap_or_default();
        let owner = owner.to_string_lossy();
        if owner.is_empty() || run::runs(&owner) {
            return None;
        }
        let _ = fs::remove_file(&lock.path);
        symlink(&lock.me, &lock.path).ok().map(|()| lock)
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let owner = fs::read_link(&self.path).unwrap_or_default();
        if owner.as_os_str() == self.me.as_str() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Reservations outlive the queue. The lock stays on a separate inode when the record is replaced.
pub struct Receipt {
    _lock: fs::File,
    dir: fs::File,
    path: PathBuf,
}

impl Receipt {
    pub fn lock(
        dir: &Path,
        checkout: &Path,
        sandbox: Option<PathBuf>,
        key: &str,
    ) -> std::io::Result<Self> {
        if dir.starts_with(checkout) {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        Self::open(dir, sandbox, key, libc::LOCK_EX)
    }

    /// Only the actual watcher may take this lock. A preview runs on a disposable copy.
    pub fn for_stack(world: &World, goal: &str) -> Result<Self, End> {
        let unsafe_state = || End::Person(b"Check the private merge state of this goal".to_vec());
        let (_, root) = Self::roots(world, goal).map_err(|_| unsafe_state())?;
        Self::private_dir(&root, "merge-stack").map_err(|_| unsafe_state())?;
        Self::open(
            &root.join("merge-stack"),
            world.sandbox(),
            "progress",
            libc::LOCK_EX | libc::LOCK_NB,
        )
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::WouldBlock {
                End::Later("Another watcher is checking the stack".into())
            } else {
                unsafe_state()
            }
        })
    }

    fn roots(world: &World, goal: &str) -> Result<(PathBuf, PathBuf), End> {
        let unsafe_state = || End::Person(b"Cannot verify private goal state".to_vec());
        let root = world.state()?;
        let home = PathBuf::from(world.home().ok_or_else(unsafe_state)?);
        if !root.is_absolute()
            || root != home.join("goals").join(goal)
            || root.canonicalize().ok().as_ref() != Some(&root)
            || !goal.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
            || world
                .sandbox()
                .is_some_and(|s| !s.canonicalize().is_ok_and(|s| root.starts_with(s)))
        {
            return Err(unsafe_state());
        }
        Ok((home, root))
    }

    fn private_dir(root: &Path, name: &str) -> std::io::Result<bool> {
        use std::os::unix::fs::DirBuilderExt;
        let dir = root.join(name);
        if let Err(e) = fs::DirBuilder::new().mode(0o700).create(&dir) {
            if e.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(e);
            }
            Ok(false)
        } else {
            fs::File::open(root)?.sync_all()?;
            Ok(true)
        }
    }

    fn open(dir: &Path, sandbox: Option<PathBuf>, key: &str, flags: i32) -> std::io::Result<Self> {
        use std::io::{Error, ErrorKind};
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        let denied = || Error::from(ErrorKind::PermissionDenied);
        if !dir.is_absolute()
            || dir.canonicalize()?.as_os_str() != dir.as_os_str()
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
        {
            return Err(denied());
        }
        if let Some(root) = sandbox
            && (!root.is_absolute() || !dir.starts_with(root.canonicalize()?))
        {
            return Err(denied());
        }
        let directory = fs::File::open(dir)?;
        let meta = directory.metadata()?;
        // SAFETY: geteuid takes no arguments and has no preconditions.
        let uid = unsafe { libc::geteuid() };
        if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
            return Err(denied());
        }
        let lock = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(dir.join(format!("{key}.lock")))?;
        let meta = lock.metadata()?;
        if !meta.is_file() || meta.uid() != uid || meta.nlink() != 1 || meta.mode() & 0o077 != 0 {
            return Err(denied());
        }
        // SAFETY: the file remains open for the lifetime of this lock.
        if unsafe { libc::flock(lock.as_raw_fd(), flags) } != 0 {
            return Err(Error::last_os_error());
        }
        Ok(Self {
            _lock: lock,
            dir: directory,
            path: dir.join(format!("{key}.json")),
        })
    }

    pub fn read<T: serde::de::DeserializeOwned>(&self) -> std::io::Result<Option<T>> {
        use std::io::{Error, ErrorKind};
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        let file = match fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&self.path)
        {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let meta = file.metadata()?;
        if !meta.is_file()
            || meta.uid() != self.dir.metadata()?.uid()
            || meta.nlink() != 1
            || meta.mode() & 0o077 != 0
        {
            return Err(Error::from(ErrorKind::PermissionDenied));
        }
        Ok(Some(serde_json::from_reader(file)?))
    }

    pub fn save(&self, record: &impl Serialize) -> std::io::Result<()> {
        use std::os::unix::fs::OpenOptionsExt;
        // An interruption before rename left the old record authoritative.
        // A fresh name lets its next reader reconcile even if the temporary file remains.
        let temp = self.path.with_extension(format!("{}.tmp", run::me()));
        let file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&temp)?;
        serde_json::to_writer(&file, record)?;
        file.sync_all()?;
        fs::rename(temp, &self.path)?;
        self.dir.sync_all()
    }
}

/// A status assignment needs both the owner's exact grant and an outstanding
/// intent from the queue. A JSON request on its own authorizes nothing.
pub fn project_assignment(
    world: &World,
    grant: &Value,
    entry: &str,
    expected: &str,
    target: &str,
) -> bool {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let Some(home) = world.home().map(PathBuf::from) else {
        return false;
    };
    let private = |name: &str| -> Option<Value> {
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(home.join(name))
            .ok()?;
        let m = file.metadata().ok()?;
        // SAFETY: geteuid takes no arguments and has no preconditions.
        if !m.is_file() || m.mode() & 0o077 != 0 || m.uid() != unsafe { libc::geteuid() } {
            return None;
        }
        serde_json::from_reader(file).ok()
    };
    let Some(state) = private("project-sync-state.json") else {
        return false;
    };
    let mut pinned = grant.clone();
    pinned["enabled"] = Value::Bool(false);
    state["grant"] == pinned
        && state["pins"].as_object().is_some_and(|pins| {
            pins.values().any(|p| {
                p["entry"] == entry && p["expected"] == expected && p["pending"][0] == target
            })
        })
        && private("project-sync.json").as_ref() == Some(grant)
}

/// The checkout may be shared by many goals. These files belong to only one.
pub struct LandingFiles(pub PathBuf);

impl LandingFiles {
    pub fn tested(&self) -> Option<String> {
        let text = fs::read_to_string(self.0.join("tested")).ok()?;
        let id = text.trim_end_matches('\n');
        let hex = |c| matches!(c,b'0'..=b'9'|b'a'..=b'f');
        ((40..=64).contains(&id.len()) && id.bytes().all(hex)).then(|| id.to_owned())
    }

    /// Truncate before asking Git so a failed diff cannot leave an older patch here.
    pub fn diff(&self) -> Result<(PathBuf, fs::File), End> {
        let path = self.0.join("landing.diff");
        let file =
            fs::File::create(&path).map_err(|e| End::Broken(format!("{}: {e}", path.display())))?;
        Ok((path, file))
    }

    /// A crash between writing this and parking the goal must never count as acceptance.
    pub fn shown(
        &self,
        parked: bool,
        work: &str,
        trunk: &str,
        rejected: &[u8],
    ) -> Result<bool, End> {
        let path = self.0.join("shown");
        let mut text = format!("{work} {trunk}").into_bytes();
        if !rejected.is_empty() {
            text.extend(b" with ");
            text.extend(rejected);
        }
        if parked && let Ok(mut old) = fs::read(&path) {
            while old.last() == Some(&b'\n') {
                old.pop();
            }
            if old == text {
                return Ok(true);
            }
        }
        text.push(b'\n');
        fs::write(&path, text).map_err(|e| End::Broken(format!("{}: {e}", path.display())))?;
        Ok(false)
    }
}

/// An offer must never adopt an answer left by an earlier goal with this ID.
pub fn stack_card_name() -> std::io::Result<String> {
    Ok(format!("merge{}", offer_id()?))
}

pub fn offer_id() -> std::io::Result<String> {
    use std::io::Read;
    let mut bytes = [0u8; 16];
    fs::File::open("/dev/urandom")?.read_exact(&mut bytes[4..])?;
    Ok(format!("{:024x}", u128::from_be_bytes(bytes)))
}

fn ci_storage(_: std::io::Error) -> End {
    End::Person(b"Check the private CI retry records before retrying".to_vec())
}

/// A preview gets a copy of the goal directory. It must never use the queue's allowance.
pub struct CiState {
    home: PathBuf,
    root: PathBuf,
    sandbox: Option<PathBuf>,
    goal: String,
}

impl CiState {
    pub fn of(w: &World) -> Result<Self, End> {
        let goal = w
            .goal()
            .and_then(|id| id.into_string().ok())
            .filter(|id| !id.is_empty())
            .ok_or_else(|| End::Person(b"No goal for CI".to_vec()))?;
        let (home, root) = Receipt::roots(w, &goal)?;
        Ok(Self {
            home,
            root,
            sandbox: w.sandbox(),
            goal,
        })
    }

    pub fn current(&self) -> Option<Value> {
        let queue: Value =
            serde_json::from_slice(&fs::read(self.home.join("queue.json")).ok()?).ok()?;
        let mut goals = queue["goals"]
            .as_array()?
            .iter()
            .filter(|g| g["id"] == self.goal);
        let g = goals.next()?;
        goals.next().is_none().then(|| g.clone())
    }

    fn lock(&self, root: &Path, name: &str) -> Result<Receipt, End> {
        Receipt::open(
            &root.join("ci-retry"),
            self.sandbox.clone(),
            name,
            libc::LOCK_EX | libc::LOCK_NB,
        )
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::WouldBlock {
                End::Later("Another process is checking a CI retry".into())
            } else {
                ci_storage(e)
            }
        })
    }

    pub fn ledger(&self, create: bool) -> Result<Option<(Receipt, bool)>, End> {
        if !create
            && !self
                .home
                .join("ci-retry")
                .try_exists()
                .map_err(ci_storage)?
        {
            return Ok(None);
        }
        let fresh = create && Receipt::private_dir(&self.home, "ci-retry").map_err(ci_storage)?;
        Ok(Some((self.lock(&self.home, "progress")?, fresh)))
    }

    pub fn offer(&self, create: bool) -> Result<Option<Receipt>, End> {
        if create {
            Receipt::private_dir(&self.root, "ci-retry").map_err(ci_storage)?;
        } else if !self
            .root
            .join("ci-retry")
            .try_exists()
            .map_err(ci_storage)?
        {
            return Ok(None);
        }
        self.lock(&self.root, "offer").map(Some)
    }

    pub fn answer_path(&self, id: &str) -> PathBuf {
        self.root.join("ci-retry").join(format!("answer-{id}.json"))
    }

    pub fn answer(&self, id: &str) -> Result<Option<Vec<u8>>, End> {
        use std::io::Read;
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.answer_path(id));
        let file = match file {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            other => other.map_err(ci_storage)?,
        };
        let meta = file.metadata().map_err(ci_storage)?;
        let mut bytes = Vec::new();
        if !meta.is_file()
            || meta.nlink() != 1
            || meta.uid() != fs::metadata(&self.root).map_err(ci_storage)?.uid()
            || file
                .take(16385)
                .read_to_end(&mut bytes)
                .map_err(ci_storage)?
                > 16384
        {
            return Err(End::Person(b"Unsafe or oversized CI answer".to_vec()));
        }
        Ok(Some(bytes))
    }
    pub fn discard(&self, id: &str) -> Result<(), End> {
        match fs::remove_file(self.answer_path(id)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(ci_storage(e)),
            _ => Ok(()),
        }
    }
}

/// One permanent reservation per issue, even across different tags or a lost reply.
/// Compare queue file identity without interpreting the queue.
pub fn reserve_close(world: &World, row: &Value, guard: &Value, id: &str) -> Option<()> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let home = PathBuf::from(world.home()?);
    let private = |name: &str| -> Option<Value> {
        let f = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(home.join(name))
            .ok()?;
        let m = f.metadata().ok()?;
        // SAFETY: geteuid has no preconditions.
        let owner = unsafe { libc::geteuid() };
        if !m.is_file() || m.mode() & 0o077 != 0 || m.uid() != owner {
            return None;
        }
        serde_json::from_reader(f).ok()
    };
    let valid = || -> Option<()> {
        // SAFETY: getppid takes no arguments and has no preconditions.
        let pid = unsafe { libc::getppid() };
        if guard["pid"] != pid
            || private(&format!("project-close-{pid}.intent"))?
                != serde_json::json!({"row":row,"guard":guard})
            || private("project-close.json")?.ne(row)
        {
            return None;
        }
        for name in ["queue.json", "project-sync.json", "planned.json"] {
            let m = home.join(name).metadata().ok()?;
            if guard[name]
                != serde_json::json!([m.dev(), m.ino(), m.ctime(), m.ctime_nsec(), m.len()])
            {
                return None;
            }
        }
        Some(())
    };
    valid()?;
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(home.join(format!("project-close-{id}.sent")))
        .ok()?;
    serde_json::to_writer(&mut f, row).ok()?;
    f.sync_all().ok()?;
    fs::File::open(&home).ok()?.sync_all().ok()?;
    valid()
}
