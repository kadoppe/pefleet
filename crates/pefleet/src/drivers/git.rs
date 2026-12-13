//! Questions to git about a repository. Nothing here changes one.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::program::Program;

/// Variables that tell git about a repository or its index, as in a hook. With them, it would answer for that one.
pub const ABOUT_ANOTHER: [&str; 4] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_INDEX_FILE",
];

/// The repository that a directory is in. The directory may also be a linked worktree.
#[derive(Clone, Copy)]
pub struct Repo<'a> {
    pub git: &'a Program,
    pub dir: &'a Path,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub path: PathBuf,
    /// `None` on a detached HEAD, which includes a branch in the middle of a rebase.
    pub branch: Option<String>,
    /// The commit that is checked out. A bare repository has none.
    pub head: Option<String>,
}

/// Something in a tree
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// `100644`, `100755`, `120000` for a link, `160000` for a submodule, `040000` for a directory
    pub mode: String,
    pub id: String,
    /// From the top of the tree
    pub path: PathBuf,
}

/// Where a reference leads
#[derive(Debug)]
pub struct Lead {
    /// The directory that all working trees of the repository share, with links resolved
    pub common: PathBuf,
    /// `None` if there is no such commit
    pub commit: Option<String>,
}

impl Repo<'_> {
    pub(super) fn args(&self, args: &[&str]) -> Vec<OsString> {
        let mut all = vec!["-C".into(), self.dir.into()];
        all.extend(args.iter().map(OsString::from));
        all
    }

    /// The answer, if git succeeded and gave one.
    fn ask(&self, args: &[&str]) -> Option<String> {
        let (known, answer) = self.git.output(&self.args(args));
        (known && !answer.is_empty()).then_some(answer)
    }

    fn holds(&self, args: &[&str]) -> bool {
        self.git.succeeds(&self.args(args))
    }

    /// The top of the working tree, also if that is a linked one.
    pub fn toplevel(&self) -> Option<PathBuf> {
        self.ask(&["rev-parse", "--show-toplevel"])
            .map(PathBuf::from)
    }

    /// The path from the top to the directory, without a slash at the end.
    pub fn prefix(&self) -> String {
        let prefix = self
            .ask(&["rev-parse", "--show-prefix"])
            .unwrap_or_default();
        prefix.strip_suffix('/').unwrap_or(&prefix).into()
    }

    /// The main checkout, even from inside another worktree.
    pub fn main_checkout(&self) -> Option<PathBuf> {
        self.worktrees().into_iter().next().map(|first| first.path)
    }

    /// All worktrees, beginning with the main checkout.
    pub fn worktrees(&self) -> Vec<Listed> {
        let list = self
            .git
            .stdout(&self.args(&["worktree", "list", "--porcelain"]));
        let mut worktrees: Vec<Listed> = Vec::new();
        for line in list.lines() {
            if let Some(path) = line.strip_prefix("worktree ") {
                worktrees.push(Listed {
                    path: path.into(),
                    branch: None,
                    head: None,
                });
            } else if let Some(head) = line.strip_prefix("HEAD ")
                && let Some(last) = worktrees.last_mut()
            {
                last.head = Some(head.into());
            } else if let Some(branch) = line.strip_prefix("branch refs/heads/")
                && let Some(last) = worktrees.last_mut()
            {
                last.branch = Some(branch.into());
            }
        }
        worktrees
    }

    /// `None` on a detached HEAD.
    pub fn current_branch(&self) -> Option<String> {
        self.ask(&["symbolic-ref", "-q", "--short", "HEAD"])
    }

    /// Is there a local branch with exactly this name? Where the file system ignores case, git itself
    /// finds a branch under a wrong spelling too.
    pub fn has_branch(&self, name: &str) -> bool {
        let refs = ["for-each-ref", "--format=%(refname)", "refs/heads"];
        let wanted = format!("refs/heads/{name}");
        self.git
            .stdout(&self.args(&refs))
            .lines()
            .any(|line| line == wanted)
    }

    pub fn commit(&self, reference: &str) -> Option<String> {
        self.ask(&[
            "rev-parse",
            "-q",
            "--verify",
            &format!("{reference}^{{commit}}"),
        ])
    }

    /// Could somebody commit here? Otherwise git says what it does not know about them.
    pub fn identity(&self) -> Result<(), String> {
        match self.git.merged(&self.args(&["var", "GIT_COMMITTER_IDENT"])) {
            (true, _) => Ok(()),
            (false, why) => Err(why),
        }
    }

    pub fn branch_tip(&self, branch: &str) -> Option<String> {
        self.commit(&format!("refs/heads/{branch}"))
    }

    pub fn merge_base(&self, one: &str, other: &str) -> Option<String> {
        self.ask(&["merge-base", one, other])
    }

    /// How many commits HEAD has that this one does not have, if git can tell
    pub fn commits_since(&self, commit: &str) -> Option<usize> {
        let range = format!("{commit}..HEAD");
        self.ask(&["rev-list", "--count", &range])?.parse().ok()
    }

    pub fn is_ancestor(&self, ancestor: &str, of: &str) -> bool {
        self.holds(&["merge-base", "--is-ancestor", ancestor, of])
    }

    /// Does a branch, a remote-tracking branch or a tag contain this commit? False if git does not know.
    pub fn is_on_a_ref(&self, commit: &str) -> bool {
        let refs = ["refs/heads", "refs/remotes", "refs/tags"];
        let mut args = vec!["for-each-ref", "--count=1", "--contains", commit];
        args.extend(refs);
        self.ask(&args).is_some()
    }

    /// False at the top of a bare repository.
    pub fn is_inside_work_tree(&self) -> bool {
        self.ask(&["rev-parse", "--is-inside-work-tree"]).as_deref() == Some("true")
    }

    pub fn remotes(&self) -> Vec<String> {
        let remotes = self.git.stdout(&self.args(&["remote"]));
        remotes.lines().map(String::from).collect()
    }

    /// The branch that work on top of this ref is meant for, without the name of the remote. `None` if
    /// the ref is not a branch.
    pub fn target_from(&self, reference: &str) -> Option<String> {
        let args = ["rev-parse", "--symbolic-full-name", reference];
        let full = self.git.stdout(&self.args(&args));
        if let Some(branch) = full.strip_prefix("refs/heads/") {
            return Some(branch.into());
        }
        let branch = full.strip_prefix("refs/remotes/")?;
        self.remotes()
            .iter()
            .find_map(|remote| branch.strip_prefix(remote.as_str())?.strip_prefix('/'))
            .map(String::from)
    }

    /// The branches in the middle of a rebase, in any worktree. git does not list them as checked out,
    /// but does not let anybody else check them out either.
    pub fn rebasing(&self) -> Vec<String> {
        let Some(common) = self.ask(&["rev-parse", "--git-common-dir"]) else {
            return Vec::new();
        };
        let common = self.dir.join(common);
        let entries = |dir: &Path| fs::read_dir(dir).into_iter().flatten().flatten();
        let mut places = vec![common.clone()];
        places.extend(entries(&common.join("worktrees")).map(|entry| entry.path()));
        places
            .iter()
            .flat_map(|place| entries(place))
            .filter(|entry| entry.file_name().to_string_lossy().starts_with("rebase-"))
            .filter_map(|entry| fs::read_to_string(entry.path().join("head-name")).ok())
            .filter_map(|name| name.trim_end().strip_prefix("refs/heads/").map(Into::into))
            .collect()
    }

    /// Uncommitted changes and untracked files, one per line of `git status --porcelain`.
    pub fn status(&self) -> Vec<String> {
        let status = self.git.stdout(&self.args(&["status", "--porcelain"]));
        status.lines().map(String::from).collect()
    }

    /// How many uncommitted changes and untracked files there are, whatever the settings of the repository hide.
    /// `None` if git cannot tell.
    pub fn changes(&self) -> Option<usize> {
        let args = [
            "status",
            "--porcelain",
            "--untracked-files=normal",
            "--ignore-submodules=none",
        ];
        let (known, status) = self.git.output(&self.args(&args));
        known.then(|| status.lines().count())
    }

    /// The files that git tracks, as paths from the top of the working tree, which this directory has to be. Staged
    /// ones count, and a link or a submodule is one entry. Fails if git cannot tell, because no files would mean
    /// something else.
    pub fn tracked(&self) -> Result<Vec<PathBuf>, String> {
        let files = self.paths(&["ls-files", "-z"])?;
        // While a clone is being checked out, and after that has failed, there are files but no index.
        if files.is_empty() && self.commit("HEAD").is_some() {
            return self.paths(&["ls-tree", "-r", "-z", "--name-only", "HEAD"]);
        }
        Ok(files)
    }

    /// The file that is there while git changes the index, and with it the files of the working tree
    pub fn index_lock(&self) -> Option<PathBuf> {
        let lock = self.ask(&["rev-parse", "--git-path", "index.lock"])?;
        Some(self.dir.join(lock))
    }

    fn paths(&self, args: &[&str]) -> Result<Vec<PathBuf>, String> {
        let args = self.args(args);
        let (known, files) = self.git.bytes(&args);
        if !known {
            return Err(self.git.merged(&args).1);
        }
        let files = files.split(|byte| *byte == 0);
        let files = files.filter(|file| !file.is_empty());
        Ok(files.map(|file| OsStr::from_bytes(file).into()).collect())
    }

    /// Arguments for what has to be exact. Somebody can put another object in the place of one with `git replace`, and
    /// then an ID says nothing about the content. And git does not take the current directory for a bare repository,
    /// because a clone can contain one, with a configuration of its own.
    fn exact(&self, args: &[&str]) -> Vec<OsString> {
        let first = ["--no-replace-objects", "-c", "safe.bareRepository=explicit"];
        let first = first.into_iter().map(OsString::from);
        first.chain(self.args(args)).collect()
    }

    fn exactly(&self, args: &[&str]) -> Result<Vec<u8>, String> {
        let args = self.exact(args);
        let (known, bytes) = self.git.bytes(&args);
        if !known {
            return Err(self.git.merged(&args).1);
        }
        Ok(bytes)
    }

    /// `Ok(None)` outside of a repository, in a bare one, or without git. Compares what git says, so it needs `LC_ALL=C`.
    pub fn lead(&self, reference: &str) -> Result<Option<Lead>, String> {
        let args = self.exact(&[
            "rev-parse",
            "--git-common-dir",
            &format!("{reference}^{{commit}}"),
        ]);
        // If there is no such commit, git repeats the question and fails.
        let (known, answer) = self.git.output(&args);
        let mut lines = answer.lines();
        let Some(common) = lines.next() else {
            let why = self.git.merged(&args).1;
            // A bare repository has no files of its own to look at.
            let mut outside = ["not a git repository", "cannot use bare repository"].iter();
            let outside =
                outside.any(|words| why.contains(words)) || !self.git.succeeds(&["--version"]);
            return if outside { Ok(None) } else { Err(why) };
        };
        let common = self.dir.join(common);
        let common = common
            .canonicalize()
            .map_err(|error| format!("cannot find {}: {error}", common.display()))?;
        let commit = lines.next().filter(|_| known).map(String::from);
        Ok(Some(Lead { common, commit }))
    }

    /// What has this name at the top of a commit. Fails if git cannot tell, because nothing would mean something else.
    pub fn entry(&self, commit: &str, name: &str) -> Result<Option<Entry>, String> {
        let list = self.exactly(&["ls-tree", "-z", "--full-tree", commit, name])?;
        Ok(entries(&list)?.pop())
    }

    /// All files of a tree, also links and submodules
    pub fn tree_files(&self, id: &str) -> Result<Vec<Entry>, String> {
        entries(&self.exactly(&["ls-tree", "-r", "-z", "--full-tree", id])?)
    }

    /// The content of a file as it was committed, without any of the changes that a checkout makes
    pub fn blob(&self, id: &str) -> Result<Vec<u8>, String> {
        self.exactly(&["cat-file", "blob", id])
    }

    /// The first line of the message of a commit. No command that shows commits, because settings change what those
    /// print.
    pub fn subject(&self, commit: &str) -> Option<String> {
        let commit = self.exactly(&["cat-file", "commit", commit]).ok()?;
        let commit = String::from_utf8_lossy(&commit).into_owned();
        let (_, message) = commit.split_once("\n\n")?;
        message.lines().next().map(String::from)
    }
}

/// What `git ls-tree -z` prints: `MODE TYPE ID<tab>PATH`, each with a zero at the end
fn entries(list: &[u8]) -> Result<Vec<Entry>, String> {
    let lines = list
        .split(|byte| *byte == 0)
        .filter(|line| !line.is_empty());
    let entry = |line: &[u8]| {
        let tab = line.iter().position(|byte| *byte == b'\t')?;
        let about = std::str::from_utf8(&line[..tab]).ok()?;
        let mut about = about.split(' ');
        Some(Entry {
            mode: about.next()?.into(),
            id: about.nth(1)?.into(),
            path: OsStr::from_bytes(&line[tab + 1..]).into(),
        })
    };
    let all: Option<Vec<_>> = lines.map(entry).collect();
    all.ok_or_else(|| "cannot read the answer of git ls-tree".into())
}
