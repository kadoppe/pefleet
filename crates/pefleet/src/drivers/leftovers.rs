//! The files that a setup has left in a worktree although git does not ignore them. Nobody would miss them, so they do
//! not keep the worktree, but only as long as they are as the setup has left them.
//!
//! What cannot be recognized for certain is never taken for such a file: what is staged, another repository, or a name
//! that is no text. Nor is a file with rules for git, because without it, git would see other files in another way.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process;

use super::git::Repo;

/// The path of each file from the top of the worktree, and a mark that changes with the file
pub type Marks = BTreeMap<String, String>;

/// They are in the queue, which is read and written all the time. Whatever leaves more than this, such as installed
/// packages, belongs in a directory that git ignores.
const MOST: usize = 500;

/// The mark of a file that git tracks, and that is not there
const GONE: &str = "gone";

/// A line of `git status`
struct Change {
    /// What git says about it: in the index, and in the worktree
    code: [u8; 2],
    path: Vec<u8>,
}

impl Change {
    /// The path, if the file in the worktree is all there is to it. What is staged can be something else.
    fn plain(&self) -> Option<&str> {
        let is_plain = matches!(&self.code, b"??" | b" M" | b" D" | b" T");
        let path = str::from_utf8(&self.path).ok().filter(|_| is_plain)?;
        let name = path.rsplit('/').next();
        (!matches!(name, Some(".gitignore" | ".gitattributes"))).then_some(path)
    }
}

/// What git shows before a setup runs
pub struct Before {
    paths: BTreeSet<Vec<u8>>,
    /// Those that an earlier run has left, and nobody has changed since
    known: Marks,
}

/// A file that the setup has left, and that is still the same
pub struct Left {
    pub path: String,
    pub is_tracked: bool,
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
pub fn only(repo: &Repo, left: &Marks) -> Result<Option<Vec<Left>>, String> {
    let changes = changes(repo)?;
    let names = changes.iter().map(Change::plain);
    let names = names.map(|name| name.filter(|name| left.contains_key(*name)));
    let Some(names) = names.collect::<Option<Vec<&str>>>() else {
        return Ok(None);
    };
    let now = marks(repo, &names)?;
    let is_same = |name: &&str| now.contains_key(*name) && now.get(*name) == left.get(*name);
    if !names.iter().all(is_same) {
        return Ok(None);
    }
    let found = changes.iter().zip(names).map(|(change, name)| Left {
        path: name.into(),
        is_tracked: change.code != *b"??",
    });
    Ok(Some(found.collect()))
}

/// Where the files are while git removes the worktree. Nothing is deleted before git has agreed, so they can come back.
/// It is a directory in the worktree that git ignores, so it is on the same disk and goes with it.
pub struct Aside {
    dir: String,
    moved: Vec<Left>,
}

impl Default for Aside {
    fn default() -> Self {
        Aside {
            dir: format!(".pefleet-left-{}", process::id()),
            moved: Vec::new(),
        }
    }
}

impl Aside {
    /// Move these files there. Fails if one has changed since somebody looked. After a failure, [`Aside::put_back`] is
    /// for those that were moved.
    pub fn take(&mut self, repo: &Repo, files: Vec<Left>, left: &Marks) -> Result<(), String> {
        let files = files.into_iter();
        let files = files.filter(|file| left.get(&file.path).is_some_and(|mark| mark != GONE));
        let dir = repo.dir.join(&self.dir);
        let failed = |error| format!("cannot move what the setup has left: {error}");
        fs::create_dir(&dir).map_err(failed)?;
        fs::write(dir.join(".gitignore"), "*\n").map_err(failed)?;
        for file in files {
            let to = dir.join(&file.path);
            let parent = to.parent().unwrap_or(&dir);
            fs::create_dir_all(parent).map_err(failed)?;
            fs::rename(repo.dir.join(&file.path), &to).map_err(failed)?;
            self.moved.push(file);
        }
        // Only here can nobody change one between the look and the removal who finds it by its name.
        let names = self.moved.iter().map(|file| self.name_of(file));
        let names: Vec<String> = names.collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let now = marks(repo, &names)?;
        let mut files = self.moved.iter().zip(&names);
        match files.all(|(file, name)| now.get(*name) == left.get(&file.path)) {
            true => Ok(()),
            false => Err("a file that the setup has left is changing".into()),
        }
    }

    fn name_of(&self, file: &Left) -> String {
        format!("{}/{}", self.dir, file.path)
    }

    /// Everything goes back to its place, except where somebody has written something meanwhile.
    pub fn put_back(&self, repo: &Repo) {
        let changes = changes(repo);
        let is_free = |file: &Left| {
            let is_there = repo.dir.join(&file.path).symlink_metadata().is_ok();
            // git may have restored one that it tracks.
            let is_restored = || {
                let same = |change: &Change| change.path == file.path.as_bytes();
                let changes = changes.as_ref();
                file.is_tracked && changes.is_ok_and(|all| !all.iter().any(same))
            };
            !is_there || is_restored()
        };
        let mut is_empty = true;
        for file in &self.moved {
            let (from, to) = (repo.dir.join(self.name_of(file)), repo.dir.join(&file.path));
            is_empty &= is_free(file) && fs::rename(from, to).is_ok();
        }
        if is_empty {
            let _ = fs::remove_dir_all(repo.dir.join(&self.dir));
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
        match kind(repo.dir, name) {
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

fn kind(top: &Path, name: &str) -> Option<Kind> {
    // What is behind a link is not in the worktree, and git says the same.
    let mut above = Path::new(name).ancestors().skip(1);
    if above.any(|dir| top.join(dir).is_symlink() && dir != Path::new("")) {
        return Some(Kind::Other(GONE.into()));
    }
    let path = &top.join(name);
    let about = match path.symlink_metadata() {
        Ok(about) => about,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Some(Kind::Other(GONE.into()));
        }
        Err(_) => return None,
    };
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
