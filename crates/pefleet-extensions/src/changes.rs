//! What a goal changes, compared with the branch it is meant for. Conditions for gates ask this, and it is neither a
//! condition nor a check itself.
//!
//! It looks at the commit with which the goal has reached its step, and only at what git has stored, because the worker can
//! change everything in the worktree. Whatever nobody can tell from the lines of a change is for a person.
//!
//! The name of a file is bytes here, and is never made into a text. With a replaced byte, it could pass where the real one
//! is protected.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;

use crate::answer::{Answer, End};
use crate::git::{self, Git};
use crate::grep::{self, Want};
use crate::world::{Setting, World};

/// The paths that a person has to see, in addition to those in [`ALWAYS`]
pub const PROTECTED: Setting = ("PEFLEET_GATE_PROTECTED", "");

/// Always protected, because programs or agents follow them: everything with a name that begins with a dot, on the way to it
/// too, and the files in which agents look for instructions
const ALWAYS: &str = r"(^|/)\.|(^|/)(claude|agents|gemini|skill)(\.[^/]*)?\.md$";

/// A file that the goal changes
#[derive(Debug, PartialEq)]
pub struct Change {
    /// Can it be run as a program?
    pub is_program: bool,
    pub added: u64,
    pub deleted: u64,
    /// How many characters the longest added line has
    pub longest: usize,
    pub path: Vec<u8>,
}

/// `changes/list`: the mode, the lines added, the lines deleted, the characters in the longest added line, and the path, with
/// tabs between them
pub fn list(world: &World) -> Result<Answer, End> {
    let lines = of(world)?.into_iter().map(|one| {
        let mode = if one.is_program { "100755" } else { "100644" };
        let numbers = format!("{mode}\t{}\t{}\t{}\t", one.added, one.deleted, one.longest);
        [numbers.as_bytes(), &one.path].concat()
    });
    let lines: Vec<_> = lines.collect();
    Ok(match lines.is_empty() {
        true => Answer::Fine,
        false => Answer::Says(lines.join(&b'\n')),
    })
}

/// `changes/protected`: reads paths, one per line, and prints the protected ones
pub fn protected(world: &World) -> Result<Answer, End> {
    let mut found = protected_in(world, &world.input()?)?;
    // `main.rs` ends the last line.
    Ok(match found.pop() {
        None => Answer::Fine,
        Some(_) => Answer::Says(found),
    })
}

/// Those of the paths that no gate should let pass without a person, one per line like the paths
pub fn protected_in(world: &World, paths: &[u8]) -> Result<Vec<u8>, End> {
    let more = world.setting(PROTECTED.0);
    let mut expressions = vec![OsStr::new(ALWAYS)];
    // An empty one would fit everything.
    if !more.is_empty() {
        expressions.push(&more);
    }
    grep::lines(Want::FittingInAnyCase, &expressions, paths)
}

/// The paths of the files, one per line. None has the end of a line in it, see [`Change::begin`].
pub fn paths(changes: &[Change]) -> Vec<u8> {
    let lines = changes.iter().flat_map(|one| [&one.path[..], b"\n"]);
    lines.collect::<Vec<_>>().concat()
}

/// All files that the goal changes
pub fn of(world: &World) -> Result<Vec<Change>, End> {
    let git = Git::unswayed(world)?;
    let (fork, work) = ends(world, &git)?;
    // Settings and files of the repository must not decide what this shows: .gitmodules alone can hide a submodule. And
    // without renames, code that has become a document still shows up as deleted code.
    let args = [
        "-c",
        "core.quotePath=false",
        "diff-tree",
        "-r",
        "--raw",
        "--numstat",
        "-p",
        "-U0",
        "--text",
        "--no-color",
        "--no-renames",
        "--ignore-submodules=none",
        "--no-ext-diff",
        "--no-textconv",
        &fork,
        &work,
        "--",
    ];
    read(&git.read(&args)?)
}

/// The commits to compare: where the goal has left its target, and where it is
fn ends(world: &World, git: &Git) -> Result<(String, String), End> {
    let Some(target) = world.target() else {
        return Err(person("the goal has no branch that it is meant for"));
    };
    let commit = |name: Option<OsString>| name.map_or(Ok(None), |name| git.commit(&name));
    let Some(work) = commit(world.step_commit())? else {
        return Err(person("nobody knows at which commit the goal is"));
    };
    let Some(start) = commit(world.start())? else {
        return Err(person("nobody knows where the goal started"));
    };

    // The target here and where it comes from. The local one is often old, so the one that leaves the fewest commits counts.
    // Other remotes do not: a fork can have work under the same name that nobody here has taken over.
    let name = target.as_bytes();
    let is_target = |name_there: &[u8]| name_there.ends_with(&[b"/", name].concat());
    let local = git::local(&target);
    let args = [
        OsStr::new("for-each-ref"),
        OsStr::new("--format=%(upstream)"),
    ];
    let mut upstream = git.read(&[&args[..], &[&local]].concat())?;
    while upstream.last() == Some(&b'\n') {
        upstream.pop();
    }
    let there = upstream.strip_prefix(b"refs/remotes/");
    if !there.is_some_and(is_target) {
        upstream = [b"refs/remotes/origin/", name].concat();
    }
    let mut refs = vec![local, OsStr::from_bytes(&upstream).into()];
    // The person has chosen this one as the place where goals start.
    if let Some(base) = world.base().filter(|base| is_target(base.as_bytes())) {
        let full = [b"refs/remotes/", base.as_bytes()].concat();
        refs.push(OsStr::from_bytes(&full).into());
    }

    let mut trunk: Option<(u64, String)> = None;
    let mut started_there = false;
    for name in refs {
        let Some(tip) = git.commit(&name)? else {
            continue;
        };
        let count = git.read(&["rev-list", "--count", &work, "--not", &tip])?;
        let count = git::line(&count).parse().map_err(|_| unreadable())?;
        started_there |= git.is_ancestor(&start, &tip)?;
        if trunk.as_ref().is_none_or(|(fewest, _)| count < *fewest) {
            trunk = Some((count, tip));
        }
    }
    let target = |before: &str, after: &str| {
        End::Person([before.as_bytes(), name, after.as_bytes()].concat())
    };
    let Some((_, trunk)) = trunk else {
        return Err(target("there is no branch ", " to compare with"));
    };
    if !started_there {
        return Err(target("the goal started from work that is not on ", ""));
    }
    let fork = git.ask(&["merge-base", "--all", &trunk, &work])?;
    if !fork.succeeded() {
        return Err(target("the goal has no history in common with ", ""));
    }
    let fork = git::line(&fork.out);
    if fork.contains('\n') {
        let before = "the history does not show one place where the goal has left ";
        return Err(target(before, ""));
    }
    Ok((fork, work))
}

/// Read what `git diff-tree` prints. First come lines such as `:100644 100644 1a2b3c 4d5e6f M<tab>path`, then
/// `added<tab>deleted<tab>path`, then an empty line, and then the lines themselves.
fn read(diff: &[u8]) -> Result<Vec<Change>, End> {
    let mut lines = diff.split(|byte| *byte == b'\n');
    let mut files = Vec::new();
    let mut counted = 0;
    for line in lines.by_ref().take_while(|line| !line.is_empty()) {
        if let Some(about) = line.strip_prefix(b":") {
            files.push(Change::begin(about)?);
        } else {
            let file = files.get_mut(counted).ok_or_else(unreadable)?;
            file.count(line)?;
            counted += 1;
        }
    }

    // A line of a file always has one of "+-" in front of it, so nothing in a file looks like one of these two.
    let (mut shown, mut inside) = (0, false);
    for line in lines {
        if line.starts_with(b"diff --git ") {
            (shown, inside) = (shown + 1, false);
        } else if line.starts_with(b"@@ ") {
            inside = true;
        } else if inside {
            // It is inside of one that was shown.
            let file = files.get_mut(shown - 1).ok_or_else(unreadable)?;
            file.look_at(line)?;
        }
    }
    match [counted, shown] == [files.len(); 2] {
        true => Ok(files),
        false => Err(unreadable()),
    }
}

impl Change {
    /// From the modes before and after, and the path
    fn begin(about: &[u8]) -> Result<Self, End> {
        let (words, path) = halves(about, b'\t').ok_or_else(unreadable)?;
        // git has put quotes around it, because of a tab, the end of a line or the like.
        if path.starts_with(b"\"") {
            return Err(about_path("the name ", path, " has unusual characters"));
        }
        let mut modes = words.split(|byte| *byte == b' ');
        let (Some(before), Some(after)) = (modes.next(), modes.next()) else {
            return Err(unreadable());
        };
        // The file is new, or it is gone.
        let none = b"000000";
        let before = if before == none { after } else { before };
        let after = if after == none { before } else { after };
        let is_plain = |mode: &[u8]| mode == b"100644" || mode == b"100755";
        if !is_plain(before) || !is_plain(after) {
            return Err(about_path("", path, " is a link or a submodule"));
        }
        if before != after {
            return Err(about_path("the mode of ", path, " has changed"));
        }
        Ok(Change {
            is_program: after == b"100755",
            added: 0,
            deleted: 0,
            longest: 0,
            path: path.into(),
        })
    }

    /// How many lines of it git counts
    fn count(&mut self, line: &[u8]) -> Result<(), End> {
        let (added, rest) = halves(line, b'\t').ok_or_else(unreadable)?;
        let (deleted, path) = halves(rest, b'\t').ok_or_else(unreadable)?;
        if path != self.path {
            return Err(unreadable());
        }
        if added == b"-" {
            return Err(about_path("git does not show the lines of ", path, ""));
        }
        let number = |text| git::line(text).parse().map_err(|_| unreadable());
        (self.added, self.deleted) = (number(added)?, number(deleted)?);
        Ok(())
    }

    /// One of its lines, with a `+` or `-` in front
    fn look_at(&mut self, line: &[u8]) -> Result<(), End> {
        let Some((sign @ (b'+' | b'-'), text)) = line.split_first() else {
            return Ok(());
        };
        // This is all that git has of a file in Git LFS, and it changes with each version.
        let is_digit = |byte: &u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
        let id = text.strip_prefix(b"oid sha256:");
        if id.is_some_and(|id| id.len() == 64 && id.iter().all(is_digit)) {
            return Err(about_path("", &self.path, " is in Git LFS"));
        }
        if *sign == b'+' {
            // All bytes count but those that only go on with a character.
            let goes_on = |byte: &&u8| matches!(**byte, 0x80..=0xbf);
            let size = text.len() - text.iter().filter(goes_on).count();
            self.longest = self.longest.max(size);
        }
        Ok(())
    }
}

fn halves(text: &[u8], at: u8) -> Option<(&[u8], &[u8])> {
    let place = text.iter().position(|byte| *byte == at)?;
    Some((&text[..place], &text[place + 1..]))
}

fn person(why: &str) -> End {
    End::Person(why.into())
}

/// The reason why a person has to look at this file
pub fn about_path(before: &str, path: &[u8], after: &str) -> End {
    End::Person([before.as_bytes(), path, after.as_bytes()].concat())
}

fn unreadable() -> End {
    End::Broken("git shows the changes in a form that nobody here knows".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LFS: &str = "oid sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    /// What git prints about one new file with these lines of a patch
    fn diff(lines: &str) -> Vec<u8> {
        format!(
            ":000000 100644 0000000 1a2b3c4 A\ta\n1\t0\ta\n\ndiff --git a/a b/a\n--- /dev/null\n+++ b/a\n@@ -0,0 +1 @@\n{lines}"
        )
        .into_bytes()
    }

    fn longest(lines: &str) -> usize {
        read(&diff(lines)).unwrap()[0].longest
    }

    #[test]
    fn a_line_is_as_long_as_its_characters() {
        assert_eq!(longest("+\n"), 0);
        assert_eq!(longest("+ab\n+é€😀x\n+a\n"), 4);
        assert_eq!(longest("+a\0b\n"), 3);
        // A line that was deleted, and the headers, which begin with a plus too, do not count.
        assert_eq!(longest("-abc\n+a\n\\ No newline at end of file\n"), 1);
    }

    /// Only lines that git has in a pointer, before or after the change
    #[test]
    fn a_file_in_lfs_is_for_a_person() {
        let why = || Err(person("a is in Git LFS"));
        assert_eq!(read(&diff(&format!("+{LFS}\n"))), why());
        assert_eq!(read(&diff(&format!("-{LFS}\n"))), why());
        for fine in [&LFS[1..], &LFS[..LFS.len() - 1], &format!("{LFS}0")] {
            assert!(read(&diff(&format!("+{fine}\n"))).is_ok(), "{fine}");
        }
    }

    /// If git says something that does not go together, nobody knows what has changed.
    #[test]
    fn what_does_not_go_together_is_no_list() {
        let good = ":100644 100644 a b M\ta\n1\t2\ta\n\ndiff --git a/a b/a\n";
        assert_eq!(read(good.as_bytes()).unwrap().len(), 1);
        assert_eq!(read(b""), Ok(vec![]));
        for (from, to) in [
            ("1\t2\ta\n", ""),
            ("1\t2\ta\n", "1\t2\tb\n"),
            ("1\t2\ta\n", "1\t2\ta\n1\t2\ta\n"),
            ("1\t2\ta\n", "x\t2\ta\n"),
            ("1\t2\ta\n", "1 2 a\n"),
            ("diff --git a/a b/a\n", ""),
            (
                "diff --git a/a b/a\n",
                "diff --git a/a b/a\ndiff --git a/a b/a\n",
            ),
            (":100644 100644 a b M\ta\n", ""),
            (":100644 100644 a b M\ta\n", ":100644\ta\n"),
            (":100644 100644 a b M\ta\n", ":100644 100644 a b M\n"),
        ] {
            let broken = good.replacen(from, to, 1);
            assert_eq!(read(broken.as_bytes()), Err(unreadable()), "{broken}");
        }
    }
}
