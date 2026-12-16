//! Which untracked files are copied into a new worktree, and copying them.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

use super::{Failed, Worktrees};
use crate::drivers::include;
use crate::drivers::program::{End, Program};
use crate::drivers::{Fact, Level, Probe, Tell, WorkspaceSpec, last_words};

impl Worktrees {
    /// A worktree contains only tracked files. Local settings, installed packages and other untracked
    /// files that the work needs are copied from the original checkout, if the user lists them or has allowed a
    /// file that does. A file that cannot be copied stops nothing, and this fails only if the copying was cut off.
    pub(super) fn supply(
        &self,
        spec: &WorkspaceSpec,
        top: &Path,
        place: &Path,
        tell: Tell,
    ) -> Result<(), String> {
        let mut wishes: Vec<Wish> = Vec::new();
        wishes.extend(self.included(top, tell).into_iter().map(|path| Wish {
            path,
            by_pattern: true,
        }));
        let setting = self.copy.split([':', '\n']);
        let own = spec.copy.iter().flat_map(|path| path.split('\n'));
        for path in setting.chain(own).map(|path| path.trim_end_matches('/')) {
            let path = PathBuf::from(path);
            if path.to_string_lossy().trim().is_empty() {
                continue;
            }
            match wishes.iter_mut().find(|wish| wish.path == path) {
                // It counts as theirs.
                Some(wish) => wish.by_pattern = false,
                None => wishes.push(Wish {
                    path,
                    by_pattern: false,
                }),
            }
        }
        if wishes.is_empty() {
            return Ok(());
        }
        let (mut copied, mut skipped) = (Told::default(), Told::default());
        let mut skip = |wish: &Wish, why: &str, tell: Tell| {
            let path = wish.shown();
            let text = format!("untracked file not copied: {path} ({why})");
            if skipped.add(wish, (path, why.to_string())) {
                tell(Fact::Log(Level::Warn, text));
            }
        };
        let checks = wishes.iter().map(|wish| self.check(wish, top, place));
        let checks: Vec<_> = checks.collect();
        let possible = wishes.iter().zip(&checks);
        let possible = possible.filter_map(|(wish, check)| check.is_ok().then_some(wish));
        let possible: Vec<&Wish> = possible.collect();
        let mut judged = self.judge(&possible, top, place).into_iter();
        let mut fine = Vec::new();
        for (wish, check) in wishes.iter().zip(checks) {
            match check.and_then(|()| judged.next().unwrap_or(Err(NOT_IGNORED_THERE))) {
                Ok(()) => fine.push(wish),
                Err(why) => skip(wish, why, tell),
            }
        }
        // What is in a directory that is copied comes with it.
        let paths: BTreeSet<&Path> = fine.iter().map(|wish| &*wish.path).collect();
        let comes_along = |wish: &Wish| wish.path.ancestors().skip(1).any(|it| paths.contains(it));
        for wish in fine.iter().filter(|wish| !comes_along(wish)) {
            let path = wish.bare();
            match self.copy(&top.join(path), &place.join(path)) {
                Ok(()) => {
                    copied.add(wish, wish.shown());
                }
                Err(Failed::Refused(why)) => skip(wish, &why, tell),
                Err(Failed::CutOff(why)) => return Err(self.cut_off(top, place, &why)),
            }
        }
        if skipped.more > 0 {
            let text = format!("untracked files not copied: {} more", skipped.more);
            tell(Fact::Log(Level::Warn, text));
        }
        let mut list = copied.list.join(", ");
        if copied.more > 0 {
            list += &format!(" and {} more", copied.more);
        }
        tell(Fact::Copied {
            paths: copied.list,
            skipped: skipped.list,
        });
        if !list.is_empty() {
            let text = format!("copied untracked files into the worktree: {list}");
            tell(Fact::Log(Level::Info, text));
        }
        Ok(())
    }

    fn copy(&self, from: &Path, to: &Path) -> Result<(), Failed> {
        let refused = |why: &str| Err(Failed::Refused(why.into()));
        // Where the file system ignores case, another wish can have brought it.
        if to.symlink_metadata().is_ok() {
            return refused(IN_PLACE);
        }
        let made = to
            .parent()
            .is_some_and(|dir| fs::create_dir_all(dir).is_ok());
        // With thousands of files, a process for each takes long.
        let copied = match from.symlink_metadata() {
            Ok(about) if about.is_file() => copy_file(from, to).is_ok(),
            _ => {
                let probe = Probe {
                    scratch: &self.scratch,
                    limit: self.change_limit,
                    stop: self.stop,
                };
                let args = ["-Rp".as_ref(), from.as_os_str(), to.as_os_str()];
                let what = from.display();
                match Program::new("cp").finish(&args, &probe) {
                    End::TimedOut => {
                        let secs = self.change_limit.as_secs();
                        let why =
                            format!("copying {what} was not ready after {secs}s and was stopped");
                        return Err(Failed::CutOff(why));
                    }
                    End::Stopped => {
                        let why = format!("pefleet was stopped while it copied {what}");
                        return Err(Failed::CutOff(why));
                    }
                    end => end == End::Exited(0),
                }
            }
        };
        match made && copied {
            true => Ok(()),
            false => refused("copying failed"),
        }
    }

    /// What the patterns name in this checkout. They are meant for one repository, and a goal can be in another one.
    fn included(&self, top: &Path, tell: Tell) -> Vec<PathBuf> {
        let Some(include) = &self.include else {
            return Vec::new();
        };
        // As text, because the record of what was allowed is JSON
        let same = |repo: PathBuf| repo.to_string_lossy() == include.repo.to_string_lossy();
        if !self.repo(top).common().is_some_and(same) {
            return Vec::new();
        }
        let found = include::to_copy(self.repo(top), &include.patterns, &include.never);
        found.unwrap_or_else(|why| {
            let patterns = include.patterns.display();
            let why = last_words(&why);
            let text =
                format!("cannot tell which files match {patterns}, so none is copied ({why})");
            tell(Fact::Log(Level::Warn, text));
            Vec::new()
        })
    }

    fn check(&self, wish: &Wish, top: &Path, place: &Path) -> Result<(), &'static str> {
        let path = &wish.path;
        if path.is_absolute() || path.components().any(|part| part == Component::ParentDir) {
            return Err("points outside the repository");
        }
        if path.starts_with(".git") {
            return Err("belongs to git");
        }
        if top.join(path).symlink_metadata().is_err() {
            return Err("not in the original checkout");
        }
        // Otherwise the worker could commit the copy. For a pattern, git has just said so.
        let ignored = || {
            let mut args = self.repo(top).args(&["check-ignore", "-q", "--"]);
            args.push(path.into());
            self.git.succeeds(&args)
        };
        if !wish.by_pattern && !ignored() {
            return Err(NOT_IGNORED);
        }
        if place.join(path).symlink_metadata().is_ok() {
            return Err(IN_PLACE);
        }
        let mut above = path.ancestors().skip(1);
        if above.any(|dir| dir != Path::new("") && place.join(dir).is_symlink()) {
            return Err("behind a link in the worktree");
        }
        Ok(())
    }

    /// Does git ignore them in the new worktree too? Its branch can have other rules than the original checkout.
    ///
    /// A directory has to be there for the question. Going by the name alone, git also says yes for `cache/*`, and
    /// then a rule such as `!cache/.env` can take back what is in it. If the directory itself is ignored, no rule can.
    fn judge(&self, wishes: &[&Wish], top: &Path, place: &Path) -> Vec<Result<(), &'static str>> {
        // Rules count as soon as they are copied, and git is asked about the other paths before that. Those that take
        // something back do nothing only in a directory that is ignored itself.
        let risky = |wish: &&Wish| wish.is_rules() && takes_back(&top.join(wish.bare()));
        let subjects = wishes.iter().map(|wish| match risky(wish) {
            true => (*wish, wish.bare().parent().unwrap_or(wish.bare()), true),
            false => (*wish, wish.bare(), false),
        });
        let subjects: Vec<(&Wish, &Path, bool)> = subjects.collect();
        let mut made = Vec::new();
        for (_, path, _) in &subjects {
            let from = top.join(path).symlink_metadata();
            if !from.is_ok_and(|about| about.is_dir()) {
                continue;
            }
            let dirs: Vec<&Path> = path.ancestors().collect();
            for dir in dirs.into_iter().rev().map(|dir| place.join(dir)) {
                if fs::create_dir(&dir).is_ok() {
                    made.push(dir);
                }
            }
        }
        let repo = self.repo(place);
        // There can be thousands of them.
        let by_pattern = subjects.iter().filter(|(wish, ..)| wish.by_pattern);
        let by_pattern: Vec<&Path> = by_pattern.map(|(_, path, _)| *path).collect();
        let mut ignored = BTreeSet::new();
        if !by_pattern.is_empty() {
            ignored.extend(repo.ignores(&by_pattern));
        }
        let answers = subjects.iter().map(|(wish, path, risky)| {
            // One at a time, because git gives up at a path that it cannot judge. And in an argument, git composes
            // the letters of a name on macOS, as `git status` does. The names for patterns are from git itself.
            let answer = match wish.by_pattern {
                true => Some(ignored.contains(*path)),
                false => repo.is_ignored(&Path::new(".").join(path)),
            };
            match answer {
                Some(true) => Ok(()),
                _ if *risky => Err(TAKES_BACK),
                Some(false) => Err(NOT_IGNORED_THERE),
                None => Err("git cannot tell whether the new worktree ignores it"),
            }
        });
        let answers = answers.collect();
        for dir in made.iter().rev() {
            let _ = fs::remove_dir(dir);
        }
        answers
    }
}

const TAKES_BACK: &str = "has rules with `!` (git could stop ignoring other copied files)";
const NOT_IGNORED: &str = "not ignored by git (it could get committed)";
const NOT_IGNORED_THERE: &str = "not ignored by git on the branch of the new worktree (it could get committed; \
                                 a line in .git/info/exclude counts for every branch)";
const IN_PLACE: &str = "already in the worktree";

/// Does a file with rules for git take any of them back? Also if nobody can tell.
fn takes_back(rules: &Path) -> bool {
    fs::read(rules).map_or(true, |rules| {
        let rules = rules.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&rules);
        rules
            .split(|byte| *byte == b'\n')
            .any(|line| line.starts_with(b"!"))
    })
}

/// With its permissions and the time of its last change
fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    let changed = from.metadata()?.modified()?;
    fs::copy(from, to)?;
    File::open(to)?.set_modified(changed)
}

/// Something to copy into a new worktree, from the top of the repository
struct Wish {
    path: PathBuf,
    /// Or did the person name it?
    by_pattern: bool,
}

impl Wish {
    /// Without a slash at its end. `cp` can take `a/` for what is in `a`.
    fn bare(&self) -> &Path {
        let path = self.path.as_os_str().as_bytes();
        Path::new(OsStr::from_bytes(path.strip_suffix(b"/").unwrap_or(path)))
    }

    /// Is it a file with rules for git?
    fn is_rules(&self) -> bool {
        let name = self.path.file_name();
        name.is_some_and(|name| name.eq_ignore_ascii_case(".gitignore"))
    }

    fn shown(&self) -> String {
        let path = self.path.to_string_lossy();
        path.trim_end_matches('/').into()
    }
}

/// What is written down. A pattern can match thousands of files, and the queue is written often.
struct Told<T> {
    list: Vec<T>,
    by_pattern: usize,
    /// How many are not in the list
    more: usize,
}

const MOST_BY_PATTERN: usize = 100;

impl<T> Default for Told<T> {
    fn default() -> Self {
        Told {
            list: Vec::new(),
            by_pattern: 0,
            more: 0,
        }
    }
}

impl<T> Told<T> {
    /// Is there room for it?
    fn add(&mut self, wish: &Wish, what: T) -> bool {
        self.by_pattern += usize::from(wish.by_pattern);
        let room = !wish.by_pattern || self.by_pattern <= MOST_BY_PATTERN;
        match room {
            true => self.list.push(what),
            false => self.more += 1,
        }
        room
    }
}
