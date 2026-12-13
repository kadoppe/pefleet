//! Questions to git about a repository. Nothing here changes one.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::program::Program;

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
}
