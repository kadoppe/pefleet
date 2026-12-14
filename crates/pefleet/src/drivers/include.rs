//! The ignored files that a file with patterns names, such as `.worktreeinclude`. It has the syntax of `.gitignore`, and
//! git does the matching. What is decided here is only which ignored directories git has to look into: without that,
//! it would walk through every `node_modules`.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use super::git::Repo;

/// Patterns for the files that each new worktree gets
#[derive(Clone)]
pub struct Include {
    /// The file with them
    pub patterns: PathBuf,
    /// The repository for which they are meant: the directory that all its working trees share
    pub repo: PathBuf,
    /// Is never copied, whatever matches
    pub never: PathBuf,
}

/// As git prints it: from the top of the checkout, and a directory has a slash at its end
type Name = Vec<u8>;

/// Arguments have a limit. Whatever is above this number costs only time.
const MOST_EXCLUSIONS: usize = 1000;
const AT_ONCE: usize = 1000;

/// What to copy for these patterns, as paths from the top of the checkout, which `repo.dir` has to be. A directory
/// has a slash at its end and stands for all that is in it. But other repositories, also linked worktrees, and `never`
/// are left out: what is around them is named in smaller parts.
pub fn to_copy(repo: Repo, patterns: &Path, never: &Path) -> Result<Vec<PathBuf>, String> {
    let never = below(repo.dir, never);
    let is_never = |name: &[u8]| never.iter().any(|never| path(name).starts_with(never));
    let (dirs, mut found): (Vec<Name>, Vec<Name>) = matching(repo, patterns)?
        .into_iter()
        .filter(|name| !is_never(name))
        .partition(|name| is_dir(name));
    for dirs in dirs.chunks(AT_ONCE) {
        let names: BTreeSet<Name> = repo.untracked_in(dirs)?.into_iter().collect();
        // Git names another repository like a directory. It does not know one any more whose worktree was given up, but
        // that has a `.git` all the same.
        let is_repository = |dir: &[u8]| {
            let git = repo.dir.join(path(dir)).join(".git");
            git.symlink_metadata().is_ok()
        };
        let around: BTreeSet<&[u8]> = names.iter().flat_map(|name| above(name)).collect();
        let others: BTreeSet<&[u8]> = around
            .into_iter()
            .filter(|dir| is_repository(dir))
            .collect();
        let is_out = |name: &Name| {
            is_dir(name) || is_never(name) || above(name).any(|dir| others.contains(dir))
        };
        // Each directory that has something in it that stays out
        let broken: BTreeSet<&[u8]> = names
            .iter()
            .filter(|name| is_out(name))
            .flat_map(|name| above(name).chain([&**name]))
            .collect();
        for dir in dirs.iter().filter(|dir| !broken.contains(&***dir)) {
            found.push(dir.clone());
        }
        for name in names.iter().filter(|name| !is_out(name)) {
            if !above(name).any(|dir| broken.contains(dir)) {
                continue;
            }
            // The largest part around it that can be copied as a whole
            let matches = |dir: &&[u8]| dirs.iter().any(|known| dir.starts_with(known));
            let whole = above(name)
                .filter(matches)
                .find(|dir| !broken.contains(dir));
            found.push(whole.unwrap_or(name).into());
        }
    }
    found.sort();
    found.dedup();
    let found = found.into_iter();
    Ok(found.map(|name| OsString::from_vec(name).into()).collect())
}

/// The ignored files and directories that match
fn matching(repo: Repo, patterns: &Path) -> Result<Vec<Name>, String> {
    let text = fs::read(patterns);
    let text = text.map_err(|error| format!("cannot read {}: {error}", patterns.display()))?;
    let text = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&text);
    let lines: Vec<&[u8]> = text.split(|byte| *byte == b'\n').map(trimmed).collect();
    let ignored = without_echo(repo.ignored()?);
    // First without what is in the ignored directories. The larger ones are usually further up.
    let closed: BTreeSet<&Name> = ignored.iter().filter(|name| is_dir(name)).collect();
    let mut exclusions: Vec<&Name> = closed.iter().copied().collect();
    exclusions.sort_by_key(|dir| dir.iter().filter(|byte| **byte == b'/').count());
    exclusions.truncate(MOST_EXCLUSIONS);
    let mut found = BTreeSet::new();
    for name in without_echo(repo.matching(patterns, &exclusions)?) {
        if above(&name).any(|dir| ignored.contains(dir)) {
            continue;
        }
        if ignored.contains(&name) {
            found.insert(name);
        } else if is_dir(&name) {
            // It matches, but only some of what is in it is ignored.
            let inside = ignored.range(name.clone()..);
            found.extend(inside.take_while(|it| it.starts_with(&name)).cloned());
        }
    }
    // Then in those that a pattern names. Only the patterns that do so count there.
    let mut named: BTreeMap<Vec<&[u8]>, Vec<&Name>> = BTreeMap::new();
    for dir in closed.into_iter().filter(|dir| !found.contains(*dir)) {
        let leads = |line: &&&[u8]| leads_into(line, dir);
        if lines.iter().any(|line| leads_into(line, dir)) {
            let takes_back = |line: &&&[u8]| line.starts_with(b"!");
            let lines = lines.iter().filter(|line| leads(line) || takes_back(line));
            named.entry(lines.copied().collect()).or_default().push(dir);
        }
    }
    for (lines, dirs) in named {
        for dirs in dirs.chunks(AT_ONCE) {
            let names = without_echo(repo.matching_in(&lines, dirs)?);
            let inside = |name: &Name| above(name).any(|dir| ignored.contains(dir));
            found.extend(names.into_iter().filter(inside));
        }
    }
    Ok(found.into_iter().collect())
}

/// Git also names a directory if it names everything in there that it has looked at. That says nothing about the
/// directory itself, which may have more in it.
fn without_echo(names: Vec<Name>) -> BTreeSet<Name> {
    let all: BTreeSet<Name> = names.into_iter().collect();
    let next = all.iter().skip(1).map(Some).chain([None]);
    let echo = |name: &Name, next: Option<&Name>| {
        is_dir(name) && next.is_some_and(|next| next.starts_with(name))
    };
    let own = all
        .iter()
        .zip(next)
        .filter(|(name, next)| !echo(name, *next));
    own.map(|(name, _)| name.clone()).collect()
}

/// Does a pattern name this ignored directory, so that it can match something in there? This compares names, and knows
/// no wildcards but a whole `*` and `**`.
///
/// - After `**/` at the beginning, the next name has to be one of those in the path of the directory.
/// - Otherwise, the pattern has to begin with the path of the directory. `*` stands for any name but the last.
fn leads_into(pattern: &[u8], dir: &[u8]) -> bool {
    if pattern.is_empty() || pattern.starts_with(b"#") || pattern.starts_with(b"!") {
        return false;
    }
    let (pattern, dir) = (parts(pattern), parts(dir));
    if pattern[0] == b"**" {
        return pattern.len() > 2 && dir.contains(&pattern[1]);
    }
    let last = dir.len() - 1;
    pattern.len() > dir.len()
        && pattern[last] == dir[last]
        && (0..last).all(|at| pattern[at] == dir[at] || pattern[at] == b"*")
}

/// A line as git takes it: without blanks at the end, unless a backslash is before one
fn trimmed(line: &[u8]) -> &[u8] {
    let mut line = line.strip_suffix(b"\r").unwrap_or(line);
    while let Some(rest) = line.strip_suffix(b" ") {
        if rest.ends_with(b"\\") {
            break;
        }
        line = rest;
    }
    line
}

/// The names in a path, whatever slashes it has at its ends
fn parts(path: &[u8]) -> Vec<&[u8]> {
    let path = path.strip_prefix(b"/").unwrap_or(path);
    let path = path.strip_suffix(b"/").unwrap_or(path);
    path.split(|byte| *byte == b'/').collect()
}

/// The directories that this is in
fn above(name: &[u8]) -> impl Iterator<Item = &[u8]> {
    let slashes = (1..name.len()).filter(|end| name[end - 1] == b'/');
    slashes.map(|end| &name[..end])
}

fn is_dir(name: &[u8]) -> bool {
    name.ends_with(b"/")
}

fn path(name: &[u8]) -> &Path {
    Path::new(OsStr::from_bytes(name.strip_suffix(b"/").unwrap_or(name)))
}

/// The path from a directory to a place below it: as it is called, and where it really is if that is a link
fn below(top: &Path, place: &Path) -> Vec<PathBuf> {
    let Ok(top) = top.canonicalize() else {
        return Vec::new();
    };
    let called = || {
        Some(
            place
                .parent()?
                .canonicalize()
                .ok()?
                .join(place.file_name()?),
        )
    };
    let places = [called(), place.canonicalize().ok()];
    let below = |place: PathBuf| place.strip_prefix(&top).map(PathBuf::from).ok();
    places.into_iter().flatten().filter_map(below).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pattern_has_to_name_an_ignored_directory() {
        for (pattern, dir) in [
            ("config/secrets/api.key", "config/secrets/"),
            ("config/secrets/api.key", "config/"),
            ("/config/secrets/", "config/"),
            ("cache/*", "cache/"),
            ("vendor/**/config.json", "vendor/"),
            ("**/.claude/skills/*.md", ".claude/"),
            ("**/.claude/skills/*.md", "web/.claude/"),
            ("**/.claude/skills/*.md", "web/.claude/skills/deep/"),
            ("packages/*/dist/x.env", "packages/a/dist/"),
        ] {
            assert!(leads_into(pattern.as_bytes(), dir.as_bytes()), "{pattern}");
        }
        for (pattern, dir) in [
            ("", "node_modules/"),
            ("/", "node_modules/"),
            (".env", "node_modules/"),
            ("**", "node_modules/"),
            ("**/.env", "node_modules/"),
            ("**/node_modules", "node_modules/"),
            ("*/.env", "node_modules/"),
            ("packages/**/.env", "packages/a/node_modules/"),
            ("packages/*/.env", "packages/a/node_modules/"),
            ("config/**/*.key", "config/secrets/"),
            ("conf*/secrets/x", "config/secrets/"),
            ("config/secrets", "config/secrets/"),
            ("secrets/x", "config/secrets/"),
            ("# cache/x", "# cache/"),
            ("!cache/x", "cache/"),
        ] {
            assert!(!leads_into(pattern.as_bytes(), dir.as_bytes()), "{pattern}");
        }
    }
}
