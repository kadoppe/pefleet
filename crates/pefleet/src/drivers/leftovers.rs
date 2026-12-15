//! The new files that a setup has left in a worktree although git does not ignore them. Nobody would miss them, so they
//! do not keep the worktree, but only as long as they are as the setup has left them.
//!
//! What cannot be recognized for certain is never taken for such a file: what is staged, another repository, or a name
//! that is no text. Nor is a file with rules for git, because without it, git would see other files in another way. A
//! change to a file that git tracks does not count either: it may well belong in a commit.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, ErrorKind};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::git::Repo;

/// The path of each file from the top of the worktree, and a mark that changes with the file
pub type Marks = BTreeMap<String, String>;

/// They are in the queue, which is read and written all the time. Whatever leaves more than this, such as installed
/// packages, belongs in a directory that git ignores.
const MOST: usize = 500;

/// A line of `git status`
struct Change {
    /// What git says about it: in the index, and in the worktree
    code: [u8; 2],
    path: Vec<u8>,
}

impl Change {
    /// The path, if this is a new file
    fn plain(&self) -> Option<&str> {
        let is_plain = self.code == *b"??";
        let path = str::from_utf8(&self.path).ok().filter(|_| is_plain)?;
        let name = path.rsplit('/').next();
        (!matches!(name, Some(RULES | ".gitattributes"))).then_some(path)
    }
}

/// What git shows before a setup runs
pub struct Before {
    paths: BTreeSet<Vec<u8>>,
    /// Those that an earlier run has left, and nobody has changed since
    known: Marks,
}

/// Look at a worktree before its setup runs. `earlier` is what the last run has left there. Fails if git does not answer,
/// as the others here do.
pub fn before(repo: &Repo, earlier: &Marks) -> Result<Before, String> {
    let changes = changes(repo)?;
    let names = changes.iter().filter_map(Change::plain);
    let names: Vec<&str> = names.filter(|name| earlier.contains_key(*name)).collect();
    let mut known = marks(repo, &names)?;
    known.retain(|name, mark| earlier.get(name) == Some(mark));
    let paths = changes.into_iter().map(|change| change.path).collect();
    Ok(Before { paths, known })
}

/// What the setup has left. A file that was there before it is somebody's work, whatever the setup has done with it, unless
/// an earlier run had left it.
pub fn after(repo: &Repo, before: &Before) -> Result<Marks, String> {
    let changes = changes(repo)?;
    let is_its_own = |change: &&Change| {
        let was_there = before.paths.contains(&change.path);
        !was_there
            || change
                .plain()
                .is_some_and(|it| before.known.contains_key(it))
    };
    let names = changes.iter().filter(is_its_own).filter_map(Change::plain);
    let names: Vec<&str> = names.collect();
    if names.len() > MOST {
        return Err(format!("{} files are too many", names.len()));
    }
    marks(repo, &names)
}

/// All that git shows, if nothing of it is anything else than what the setup has left
pub fn only(repo: &Repo, left: &Marks) -> Result<Option<Vec<String>>, String> {
    let changes = changes(repo)?;
    let names = changes.iter().map(Change::plain);
    let names = names.map(|name| name.filter(|name| left.contains_key(*name)));
    let Some(names) = names.collect::<Option<Vec<&str>>>() else {
        return Ok(None);
    };
    let now = marks(repo, &names)?;
    let is_same = |name: &&str| now.contains_key(*name) && now.get(*name) == left.get(*name);
    let is_all = names.iter().all(is_same);
    Ok(is_all.then(|| names.into_iter().map(String::from).collect()))
}

/// Where the files are while git removes the worktree. Nothing is deleted before git has agreed, so they can come back.
/// It is a directory in the worktree, so it is on the same disk and goes with it.
#[derive(Default)]
pub struct Aside {
    dir: PathBuf,
    moved: Vec<String>,
}

impl Aside {
    /// Move these files there. Fails if one has changed since somebody looked. After a failure, [`Aside::put_back`] is
    /// for those that were moved.
    ///
    /// git sees the directory until all of them have turned out to be the same. So if pefleet is killed before that, the
    /// worktree stays.
    pub fn take(&mut self, repo: &Repo, files: Vec<String>, left: &Marks) -> Result<(), String> {
        let failed = |error| format!("cannot move what the setup has left: {error}");
        let name = new_dir(repo.dir).map_err(failed)?;
        self.dir = repo.dir.join(&name);
        for file in files {
            let to = self.dir.join(&file);
            let parent = to.parent().unwrap_or(&self.dir);
            fs::create_dir_all(parent).map_err(failed)?;
            fs::rename(repo.dir.join(&file), &to).map_err(failed)?;
            self.moved.push(file);
        }
        let names = self.moved.iter().map(|file| format!("{name}/{file}"));
        let names: Vec<String> = names.collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let now = marks(repo, &names)?;
        let mut files = self.moved.iter().zip(&names);
        if !files.all(|(file, name)| now.contains_key(*name) && now.get(*name) == left.get(file)) {
            return Err("a file that the setup has left is changing".into());
        }
        fs::write(self.dir.join(RULES), "*\n").map_err(failed)
    }

    /// Everything goes back to its place. If somebody has written something there meanwhile, that stays, and git shows
    /// the other file where it is now.
    pub fn put_back(&self, repo: &Repo) {
        if self.dir.as_os_str().is_empty() {
            return;
        }
        let _ = fs::remove_file(self.dir.join(RULES));
        let mut is_empty = true;
        for file in &self.moved {
            let (from, to) = (self.dir.join(file), repo.dir.join(file));
            // Unlike a rename, this never replaces anything.
            let is_back = match fs::hard_link(&from, &to) {
                Ok(()) => fs::remove_file(&from).is_ok(),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => false,
                // Not every disk has such links.
                Err(_) => to.symlink_metadata().is_err() && fs::rename(&from, &to).is_ok(),
            };
            is_empty &= is_back;
        }
        if is_empty {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

const RULES: &str = ".gitignore";

/// Make a directory with a name that nothing has yet. One from before can be there, if pefleet was killed.
fn new_dir(top: &Path) -> io::Result<String> {
    let mut number = 1;
    loop {
        let name = format!(".pefleet-left-{number}");
        match fs::create_dir(top.join(&name)) {
            Ok(()) => return Ok(name),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => number += 1,
            Err(error) => return Err(error),
        }
    }
}

/// Each changed and each untracked file, whatever the settings of the repository hide. Another repository is one name
/// with a slash at its end.
fn changes(repo: &Repo) -> Result<Vec<Change>, String> {
    let args = repo.args(&[
        "status",
        "--porcelain",
        "-z",
        "--no-renames",
        "--untracked-files=all",
        "--ignore-submodules=none",
    ]);
    let (known, list) = repo.git.bytes(&args);
    if !known {
        let dir = repo.dir.display();
        return Err(format!("git status does not answer in {dir}"));
    }
    let lines = list.split(|byte| *byte == 0);
    // XY PATH
    let change = |line: &[u8]| {
        let (code, path) = line.split_at_checked(3)?;
        Some(Change {
            code: [code[0], code[1]],
            path: path.into(),
        })
    };
    Ok(lines.filter_map(change).collect())
}

/// The marks of these files. Those that cannot have one are left out.
fn marks(repo: &Repo, names: &[&str]) -> Result<Marks, String> {
    let mut marks = Marks::new();
    let mut files = Vec::new();
    for name in names {
        match kind(&repo.dir.join(name)) {
            // git takes one name per line, without a carriage return at its end, and one that begins with a quotation
            // mark for a quoted one.
            Some(Kind::File(_)) if name.contains(['\n', '\r']) || name.starts_with('"') => {}
            Some(Kind::File(kind)) => files.push((*name, kind)),
            Some(Kind::Other(mark)) => {
                marks.insert((*name).into(), mark);
            }
            None => {}
        }
    }
    if files.is_empty() {
        return Ok(marks);
    }
    let input: String = files.iter().map(|(name, _)| format!("{name}\n")).collect();
    // The bytes as they are. The attributes of a file can hide a difference.
    let args = repo.args(&["hash-object", "--no-filters", "--stdin-paths"]);
    let hashes = repo.git.made_of(&args, input.as_bytes());
    let hashes = String::from_utf8_lossy(&hashes);
    let hashes: Vec<&str> = hashes.lines().collect();
    // It ends at the first file that it cannot read.
    if hashes.len() != files.len() {
        let dir = repo.dir.display();
        return Err(format!("git cannot read all changed files in {dir}"));
    }
    let hashed = files.iter().zip(hashes);
    marks.extend(hashed.map(|((name, kind), hash)| ((*name).into(), format!("{kind} {hash}"))));
    Ok(marks)
}

enum Kind {
    /// With a content, and a word for whether it can be executed
    File(&'static str),
    /// With this mark
    Other(String),
}

fn kind(path: &Path) -> Option<Kind> {
    let about = path.symlink_metadata().ok()?;
    if about.is_symlink() {
        let target = fs::read_link(path).ok()?;
        return Some(Kind::Other(format!("link {}", target.to_str()?)));
    }
    let word = match about.permissions().mode() & 0o111 {
        0 => "file",
        _ => "program",
    };
    about.is_file().then_some(Kind::File(word))
}
