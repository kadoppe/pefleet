//! Only committed bytes are evidence. Nothing read from Git or the policy
//! can be used as a diagnostic, except validated object IDs and positions.
mod patch;

use crate::answer::{Answer, End};
use crate::git::Git;
use crate::world::{Setting, World};
use serde::Deserialize;
use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

pub const FILE: Setting = ("PEFLEET_PRIVATE_HISTORY_FILE", "");
const LIMIT: u64 = 1024 * 1024;

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Policy {
    version: u8,
    patterns: Vec<String>,
    #[serde(default)]
    allow: Vec<Exception>,
}

#[derive(Deserialize, PartialEq, Eq, Hash)]
struct Exception {
    pattern: String,
    commit: String,
    byte: usize,
    #[serde(flatten)]
    location: Location,
}

#[derive(Deserialize, PartialEq, Eq, Hash)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum Location {
    Message { line: usize },
    Path { path: String },
    Added { path: String, line: usize },
}

fn valid_id(id: &str) -> bool {
    matches!(id.len(), 40 | 64)
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

impl Policy {
    fn read(path: &Path) -> Option<Self> {
        if !path.is_absolute() {
            return None;
        }
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .ok()?;
        let meta = file.metadata().ok()?;
        // SAFETY: geteuid has no preconditions.
        let uid = unsafe { libc::geteuid() };
        if !meta.is_file() || meta.uid() != uid || meta.mode() & 0o077 != 0 || meta.len() > LIMIT {
            return None;
        }
        let mut bytes = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 != meta.len() {
            return None;
        }
        // Serde also accepts positional arrays for structs. Require named fields.
        if !bytes.trim_ascii_start().starts_with(b"{") {
            return None;
        }
        let p: Self = serde_json::from_slice(&bytes).ok()?;
        let mut patterns = HashSet::new();
        let mut seen = HashSet::new();
        if p.version != 1
            || p.patterns.is_empty()
            || p.patterns.iter().any(|s| {
                s.trim().is_empty() || s.contains(['\0', '\r', '\n']) || !patterns.insert(s)
            })
            || p.allow.iter().any(|e| {
                !patterns.contains(&e.pattern)
                    || !valid_id(&e.commit)
                    || e.byte == 0
                    || !seen.insert(e)
                    || match &e.location {
                        Location::Message { line } => *line == 0,
                        Location::Path { path } => path.is_empty() || path.contains('\0'),
                        Location::Added { path, line } => {
                            *line == 0 || path.is_empty() || path.contains('\0')
                        }
                    }
            })
        {
            return None;
        }
        Some(p)
    }
}

struct Scan<'a> {
    policy: &'a Policy,
    id: &'a str,
}

impl Scan<'_> {
    // A missing path denotes a message. A missing line denotes a path.
    fn record(&self, path: Option<&[u8]>, line: Option<usize>, text: &[u8]) -> Result<(), End> {
        for (index, pattern) in self.policy.patterns.iter().enumerate() {
            for (i, window) in text.windows(pattern.len()).enumerate() {
                if window != pattern.as_bytes() {
                    continue;
                }
                let byte = i + 1;
                if self.policy.allow.iter().any(|e| {
                    e.commit == self.id
                        && &e.pattern == pattern
                        && e.byte == byte
                        && match &e.location {
                            Location::Message { line: n } => path.is_none() && line == Some(*n),
                            Location::Path { path: p } => {
                                path == Some(p.as_bytes()) && line.is_none()
                            }
                            Location::Added { path: p, line: n } => {
                                path == Some(p.as_bytes()) && line == Some(*n)
                            }
                        }
                }) {
                    continue;
                }
                let kind = match (path, line) {
                    (None, _) => "message",
                    (_, None) => "path",
                    _ => "added",
                };
                let row = line.map(|n| format!(" line {n}")).unwrap_or_default();
                let message = format!(
                    "Private history match in {}: {kind}{row} byte {byte}, pattern {}. Review locally before publishing.",
                    self.id,
                    index + 1
                );
                return Err(End::Person(message.into()));
            }
        }
        Ok(())
    }

    fn commit(&self, git: &Git, parents_seen: &mut HashSet<String>) -> Result<(), End> {
        let raw = git
            .inspect(&["cat-file", "commit", self.id])
            .ok_or_else(scan_error)?;
        let split = raw
            .windows(2)
            .position(|w| w == b"\n\n")
            .ok_or_else(scan_error)?;
        let mut headers = raw[..split].split(|b| *b == b'\n');
        let tree = object(
            headers.next().and_then(|h| h.strip_prefix(b"tree ")),
            self.id,
        )?;
        let mut parents = Vec::new();
        for h in headers {
            if h.starts_with(b"parent") {
                let parent = object(h.strip_prefix(b"parent "), self.id)?;
                parents_seen.insert(parent.to_owned());
                parents.push(parent);
            }
        }
        for (i, line) in raw[split + 2..].split(|b| *b == b'\n').enumerate() {
            self.record(None, Some(i + 1), line)?;
        }
        // An unrelated root can enter through a merge.
        if parents.is_empty() {
            parents.push("--root");
        }
        for parent in parents {
            let diff = git
                .inspect(&[
                    "-c",
                    "diff.submodule=short",
                    "diff-tree",
                    "--no-commit-id",
                    "-r",
                    "--raw",
                    "--numstat",
                    "-z",
                    "--no-abbrev",
                    "-p",
                    "-U0",
                    "--inter-hunk-context=0",
                    "--text",
                    "--no-renames",
                    "--no-relative",
                    "--no-color",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--ignore-submodules=none",
                    parent,
                    self.id,
                    "--",
                ])
                .ok_or_else(scan_error)?;
            if diff.is_empty() {
                // A successful command with no records is only evidence of
                // an empty change when the trees agree independently.
                let unchanged = if parent == "--root" {
                    git.inspect(&["ls-tree", tree])
                        .is_some_and(|out| out.is_empty())
                } else {
                    let previous = git
                        .inspect(&["rev-parse", "--verify", &format!("{parent}^{{tree}}")])
                        .ok_or_else(scan_error)?;
                    previous.strip_suffix(b"\n") == Some(tree.as_bytes())
                };
                if !unchanged {
                    return Err(scan_error());
                }
            } else {
                patch::inspect(self, &diff)?;
            }
        }
        Ok(())
    }
}

fn object<'a>(value: Option<&'a [u8]>, id: &str) -> Result<&'a str, End> {
    value
        .and_then(|b| std::str::from_utf8(b).ok())
        .filter(|s| valid_id(s) && s.len() == id.len())
        .ok_or_else(scan_error)
}

fn scan_error() -> End {
    End::Broken("Cannot inspect private history. Check local Git objects and diff output.".into())
}
fn range_error() -> End {
    End::Broken("Cannot verify private history range. Check the goal base, branch and complete local history.".into())
}

fn tip(git: &Git, world: &World) -> Option<String> {
    let resolve = |name: &str| {
        let bytes = git.inspect(&["rev-parse", "--verify", "--end-of-options", name])?;
        let id = std::str::from_utf8(&bytes).ok()?.strip_suffix('\n')?;
        valid_id(id).then(|| id.to_owned())
    };
    let id = resolve("HEAD")?;
    if let Some(branch) = world.own_branch() {
        let name = format!("refs/heads/{}", branch.to_str()?);
        git.inspect(&["check-ref-format", &name])?;
        if resolve(&name)? != id {
            return None;
        }
    }
    Some(id)
}

fn range(git: &Git, world: &World) -> Option<(String, String)> {
    let base = world.start()?.into_string().ok()?;
    if !valid_id(&base) || git.inspect(&["rev-parse", "--is-shallow-repository"])? != b"false\n" {
        return None;
    }
    let keys = git.inspect(&["config", "--name-only", "--null", "--list"])?;
    if keys
        .split(|b| *b == 0)
        .any(|k| k == b"extensions.partialclone" || k.ends_with(b".promisor"))
    {
        return None;
    }
    let head = tip(git, world)?;
    if base.len() != head.len()
        || git.inspect(&["cat-file", "-t", &base])? != b"commit\n"
        || git.inspect(&["cat-file", "-t", &head])? != b"commit\n"
    {
        return None;
    }
    git.inspect(&["merge-base", "--is-ancestor", &base, &head])?;
    Some((base, head))
}

pub fn check(world: &World) -> Result<Answer, End> {
    let path = world.setting(FILE.0);
    let configuration = || {
        End::Broken(
            "Invalid or changed private history configuration. Check PEFLEET_PRIVATE_HISTORY_FILE, \
             ownership, permissions and JSON.".into(),
        )
    };
    let policy = Policy::read(Path::new(&path)).ok_or_else(configuration)?;
    let git = Git::private_history(world).map_err(|_| range_error())?;
    let (base, head) = range(&git, world).ok_or_else(range_error)?;
    let list = git
        .inspect(&["rev-list", "--topo-order", &head, &format!("^{base}"), "--"])
        .ok_or_else(range_error)?;
    let mut seen = HashSet::new();
    let mut parents = HashSet::new();
    for row in list.split_inclusive(|b| *b == b'\n') {
        let id = object(row.strip_suffix(b"\n"), &head)?;
        if id == base || !seen.insert(id) {
            return Err(range_error());
        }
        Scan {
            policy: &policy,
            id,
        }
        .commit(&git, &mut parents)?;
    }
    // A list cut short at a complete record still contains the tip.
    // Every omitted parent must already be reachable from the base.
    for parent in parents {
        if parent != base && !seen.contains(parent.as_str()) {
            git.inspect(&["merge-base", "--is-ancestor", &parent, &base])
                .ok_or_else(range_error)?;
        }
    }
    if Policy::read(Path::new(&path)).as_ref() != Some(&policy) {
        return Err(configuration());
    }
    if (base == head && !seen.is_empty())
        || (base != head && !seen.contains(head.as_str()))
        || tip(&git, world).as_ref() != Some(&head)
    {
        return Err(range_error());
    }
    Ok(Answer::Fine)
}
