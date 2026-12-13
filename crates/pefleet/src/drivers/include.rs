//! The ignored files that a file with patterns names, such as `.worktreeinclude`. It has the syntax of `.gitignore`, and
//! git does the matching. What is decided here is only which ignored directories git has to look into: without that,
//! it would walk through every `node_modules`.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::git::Repo;

/// Patterns for the files that each new worktree gets
pub struct Include {
    /// The file with them
    pub patterns: PathBuf,
    /// A directory in the repository for which they are meant
    pub of: PathBuf,
    /// Is never copied, whatever matches
    pub never: PathBuf,
}

/// As git prints it: from the top of the checkout, and a directory has a slash at its end
type Name = Vec<u8>;

/// Arguments have a limit. Whatever is above this number costs only time.
const MOST_EXCLUSIONS: usize = 1000;
const AT_ONCE: usize = 1000;

/// What to copy for these patterns, as paths from the top of the checkout, which `repo.dir` has to be. A directory
/// stands for all that is in it. But another repository in there, also a linked worktree, and `never` are left out:
/// then the other files are named one by one.
pub fn to_copy(repo: Repo, patterns: &Path, never: &Path) -> Result<Vec<PathBuf>, String> {
    let never = below(repo.dir, never);
    let is_never = |name: &Name| {
        let never = never.as_ref();
        never.is_some_and(|never| path(name).starts_with(never))
    };
    let (dirs, files): (Vec<Name>, Vec<Name>) = matching(repo, patterns)?
        .into_iter()
        .filter(|name| !is_never(name))
        .partition(|name| is_dir(name));
    let mut found: Vec<PathBuf> = files.iter().map(|name| path(name).into()).collect();
    for dirs in dirs.chunks(AT_ONCE) {
        let mut inside: BTreeMap<&Name, Vec<Name>> =
            dirs.iter().map(|dir| (dir, Vec::new())).collect();
        for name in repo.untracked_in(dirs)? {
            if let Some((dir, names)) = inside.range_mut::<Name, _>(..=&name).next_back()
                && name.starts_with(dir)
            {
                names.push(name);
            }
        }
        for (dir, names) in inside {
            let whole = !names.iter().any(|name| is_dir(name) || is_never(name));
            if whole {
                found.push(path(dir).into());
                continue;
            }
            let names = names.iter().filter(|name| !is_dir(name) && !is_never(name));
            found.extend(names.map(|name| PathBuf::from(path(name))));
        }
    }
    found.sort();
    Ok(found)
}

/// The ignored files and directories that match
fn matching(repo: Repo, patterns: &Path) -> Result<Vec<Name>, String> {
    let text = fs::read(patterns);
    let text = text.map_err(|error| format!("cannot read {}: {error}", patterns.display()))?;
    let lines: Vec<&[u8]> = text.split(|byte| *byte == b'\n').collect();
    let ignored = without_echo(repo.ignored()?);
    let unnamed = |dir: &&Name| is_dir(dir) && !lines.iter().any(|line| leads_into(line, dir));
    let closed: BTreeSet<Name> = ignored.iter().filter(unnamed).cloned().collect();
    // The larger ones are usually further up.
    let mut exclusions: Vec<&Name> = closed.iter().collect();
    exclusions.sort_by_key(|dir| dir.iter().filter(|byte| **byte == b'/').count());
    exclusions.truncate(MOST_EXCLUSIONS);
    let matches = without_echo(repo.matching(patterns, &exclusions)?);

    let mut found = Vec::new();
    for name in matches {
        if above(&name).any(|dir| closed.contains(dir)) {
            continue;
        }
        if ignored.contains(&name) || above(&name).any(|dir| ignored.contains(dir)) {
            found.push(name);
        } else if is_dir(&name) {
            // It matches, but only some of what is in it is ignored.
            let inside = ignored.range(name.clone()..);
            found.extend(inside.take_while(|it| it.starts_with(&name)).cloned());
        }
    }
    Ok(found)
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
    let pattern = pattern.strip_prefix(b"\xef\xbb\xbf").unwrap_or(pattern);
    let pattern = pattern.strip_suffix(b"\r").unwrap_or(pattern);
    let end = pattern.iter().rposition(|byte| *byte != b' ');
    let pattern = &pattern[..end.map_or(0, |end| end + 1)];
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

/// The path from one directory to another one below it
fn below(top: &Path, place: &Path) -> Option<PathBuf> {
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.into());
    real(place).strip_prefix(real(top)).map(PathBuf::from).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pattern_has_to_name_an_ignored_directory() {
        for (pattern, dir) in [
            ("config/secrets/api.key", "config/secrets/"),
            ("config/secrets/api.key", "config/"),
            ("/config/secrets/ \r", "config/"),
            ("\u{feff}cache/*", "cache/"),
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
            ("\r", "node_modules/"),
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
