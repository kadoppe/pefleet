//! Where a worker works: a git worktree of its own, or the directory as it is.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use super::git::{Listed, Repo};
use super::program::{End, Program, Run};
use super::{
    Fact, Inspection, Landed, Level, Made, Prepared, Proof, Tell, Work, Workspace, WorkspaceSpec,
    merges,
};

pub struct Worktrees {
    pub git: Program,
    /// Where worktrees go. `None` is `<repository>.worktrees` next to the repository.
    pub root: Option<PathBuf>,
    /// Untracked files to copy into every new worktree, separated by colons.
    pub copy: String,
    /// Start a goal that builds on several others from a merge of their results.
    pub merge_after: bool,
    /// Where goals start from if nothing else says so.
    pub base: String,
    pub fetch_log: PathBuf,
    /// The time limit for getting the latest state of a remote branch.
    pub fetch_limit: Duration,
    /// Set when pefleet is told to end, to end that as well. It does not get the signals of pefleet.
    pub stop: Option<&'static AtomicBool>,
}

/// A commit to start from, and what people call it.
struct Start {
    commit: String,
    label: String,
}

impl Worktrees {
    fn repo<'a>(&'a self, dir: &'a Path) -> Repo<'a> {
        Repo {
            git: &self.git,
            dir,
        }
    }

    /// Both outputs of git in a directory, and whether it succeeded.
    fn git_in(&self, dir: &Path, args: &[&str]) -> (bool, String) {
        self.git.merged(&self.repo(dir).args(args))
    }

    /// Where new worktrees of a repository go.
    pub fn root_of(&self, main: &Path) -> PathBuf {
        self.root.clone().unwrap_or_else(|| {
            let mut root = main.as_os_str().to_owned();
            root.push(".worktrees");
            root.into()
        })
    }

    /// If the ref is a branch of a remote (origin/main), get its latest state. A remote that cannot be
    /// reached does not stop the goal: it starts from the last known commit, and the log says so.
    ///
    /// Fails only if pefleet has been told to end: what was cut off says nothing about the remote.
    fn fetch(&self, top: &Path, reference: &str, tell: Tell) -> Result<(), String> {
        let remotes = self.repo(top).remotes();
        let Some((remote, branch)) = remotes.iter().find_map(|remote| {
            let branch = reference.strip_prefix(remote.as_str())?.strip_prefix('/')?;
            Some((remote, branch))
        }) else {
            return Ok(());
        };
        let _ = fs::write(&self.fetch_log, "");
        let mut git = self.git.clone();
        // Nobody is there to enter a password.
        git.env
            .push(("GIT_TERMINAL_PROMPT".into(), Some("0".into())));
        let args = self.repo(top).args(&["fetch", "-q", remote, branch]);
        let end = Run {
            limit: self.fetch_limit,
            stop: self.stop,
            ..Run::new(&git, &args, &self.fetch_log)
        }
        .run();
        match end {
            End::Exited(0) => return Ok(()),
            End::Stopped => return Err(format!("stopped while fetching {reference}")),
            _ => {}
        }
        let log = fs::read(&self.fetch_log).unwrap_or_default();
        let log = String::from_utf8_lossy(&log);
        let is_error = |line: &&str| {
            let line = line.to_lowercase();
            line.contains("fatal") || line.contains("error")
        };
        let why = log.lines().find(is_error).or(log.lines().last());
        let why = why.unwrap_or_default();
        let text = format!("cannot fetch {reference}, using the last known commit ({why})");
        tell(Fact::Log(Level::Warn, text));
        Ok(())
    }

    /// What a goal starts from. The first commit is the starting one, and the following ones are
    /// merged on top of it in order. Empty if the base does not exist.
    ///
    /// - The goal has a base: only that.
    /// - The goal builds on others: their results. For one that had to reach a step, that is the
    ///   commit at which it did. Work done after that is left out even if it has moved on, so the
    ///   starting point does not depend on when the goal starts. Goals without a branch are skipped.
    /// - Neither: the base of the setting.
    fn plan(&self, spec: &WorkspaceSpec, top: &Path, tell: Tell) -> Result<Vec<Start>, String> {
        let repo = self.repo(top);
        let merging = spec.after.len() <= 1 || self.merge_after;
        let mut starts: Vec<Start> = Vec::new();
        if own_base(spec).is_none() && merging {
            for goal in &spec.after {
                let reached = goal.reached.as_ref().and_then(|reached| {
                    let commit = repo.commit(&reached.commit)?;
                    let label = format!("{}@{}", goal.branch, reached.step);
                    Some(Start { commit, label })
                });
                let start = reached.or_else(|| {
                    let commit = repo.branch_tip(&goal.branch)?;
                    let label = goal.branch.clone();
                    Some(Start { commit, label })
                });
                let Some(start) = start else { continue };
                if !starts.iter().any(|known| known.commit == start.commit) {
                    starts.push(start);
                }
            }
        }
        if starts.is_empty() {
            let label = self.base_of(spec).to_string();
            self.fetch(top, &label, tell)?;
            starts.extend(repo.commit(&label).map(|commit| Start { commit, label }));
        }
        Ok(starts)
    }

    fn base_of<'a>(&'a self, spec: &'a WorkspaceSpec) -> &'a str {
        own_base(spec).unwrap_or(&self.base)
    }

    /// Continue from a branch whose worktree is gone.
    fn continue_branch(
        &self,
        spec: &WorkspaceSpec,
        top: &Path,
        place: &Path,
        tell: Tell,
    ) -> Result<(), String> {
        let wt = place.to_string_lossy();
        let branch = &spec.branch;
        // This can take a while and be cut short. Nothing is there yet then, so the next launch does it all again.
        let start = match spec.base_known {
            true => None,
            false => self.plan(spec, top, tell)?.into_iter().next(),
        };
        let (created, out) = self.git_in(top, &["worktree", "add", &wt, branch]);
        if !created {
            return Err(format!("cannot create the worktree: {}", last_line(&out)));
        }
        let text = format!("created the worktree {wt} from the existing branch {branch}");
        tell(Fact::Log(Level::Info, text));
        if let Some(first) = start
            && let Some(commit) = self.repo(place).merge_base("HEAD", &first.commit)
        {
            let label = None;
            tell(Fact::Base { commit, label });
        }
        Ok(())
    }

    /// Create the branch together with its worktree. With several predecessors, merge the remaining
    /// results in order. Conflicts are not resolved here: nothing of the new worktree stays, and a
    /// person has to decide.
    fn create_branch(
        &self,
        spec: &WorkspaceSpec,
        top: &Path,
        place: &Path,
        tell: Tell,
    ) -> Result<(), String> {
        let starts = self.plan(spec, top, tell)?;
        let Some((first, others)) = starts.split_first() else {
            let base = self.base_of(spec);
            return Err(format!("cannot resolve the starting commit: {base}"));
        };
        let (wt, branch) = (place.to_string_lossy(), &spec.branch);
        let add = ["worktree", "add", "-b", branch, &wt, &first.commit];
        let (created, out) = self.git_in(top, &add);
        if !created {
            return Err(format!("cannot create the worktree: {}", last_line(&out)));
        }
        let mut labels = first.label.clone();
        for Start { commit, label } in others {
            let message = format!("pefleet: merge {label} into the base of {}", spec.id);
            let merge = ["merge", "--no-edit", "--no-verify", "-m", &message, commit];
            let (merged, out) = self.git_in(place, &merge);
            if merged {
                labels = format!("{labels} + {label}");
                continue;
            }
            let why = self.conflicts(place).unwrap_or_else(|| last_line(&out));
            self.git_in(place, &["merge", "--abort"]);
            if self.git_in(top, &["worktree", "remove", &wt]).0 {
                self.git_in(top, &["branch", "-D", branch]);
            }
            return Err(format!(
                "cannot combine the starting point: merging {label} into {labels} failed ({why}). \
                 Prepare a merged branch and set it as base"
            ));
        }
        let commit = self.repo(place).commit("HEAD").unwrap_or_default();
        let label = Some(labels.clone());
        tell(Fact::Base { commit, label });
        let text = format!("created the worktree {wt} (branch {branch}, from {labels})");
        tell(Fact::Log(Level::Info, text));
        Ok(())
    }

    /// The first files with a conflict, for a message.
    fn conflicts(&self, place: &Path) -> Option<String> {
        let args = ["diff", "--name-only", "--diff-filter=U"];
        let files = self.git.stdout(&self.repo(place).args(&args));
        let files: String = files.lines().take(3).map(|f| format!("{f} ")).collect();
        // The names come twice, which is a known mistake in the text.
        (!files.is_empty()).then(|| format!("conflicts: {}{files}", files.trim_end_matches(' ')))
    }

    /// A worktree contains only tracked files. Local settings, installed packages and other untracked
    /// files that the work needs are copied from the original checkout, if the user lists them.
    fn supply(&self, spec: &WorkspaceSpec, top: &Path, place: &Path, tell: Tell) {
        let setting = self.copy.split([':', '\n']);
        let own = spec.copy.iter().flat_map(|path| path.split('\n'));
        let mut paths: Vec<&str> = Vec::new();
        for path in setting.chain(own).map(|path| path.trim_end_matches('/')) {
            if !path.trim().is_empty() && !paths.contains(&path) {
                paths.push(path);
            }
        }
        if paths.is_empty() {
            return;
        }
        let (mut copied, mut skipped) = (Vec::new(), Vec::new());
        for path in paths {
            match self.copy_one(path, top, place) {
                Ok(()) => copied.push(path.to_string()),
                Err(why) => {
                    let text = format!("untracked file not copied: {path} ({why})");
                    tell(Fact::Log(Level::Warn, text));
                    skipped.push((path.to_string(), why.to_string()));
                }
            }
        }
        let list = copied.join(", ");
        let paths = copied;
        tell(Fact::Copied { paths, skipped });
        if !list.is_empty() {
            let text = format!("copied untracked files into the worktree: {list}");
            tell(Fact::Log(Level::Info, text));
        }
    }

    fn copy_one(&self, path: &str, top: &Path, place: &Path) -> Result<(), &'static str> {
        if path.starts_with('/') || path.split('/').any(|part| part == "..") {
            return Err("points outside the repository");
        }
        if path == ".git" || path.starts_with(".git/") {
            return Err("belongs to git");
        }
        let (from, to) = (top.join(path), place.join(path));
        if from.symlink_metadata().is_err() {
            return Err("not in the original checkout");
        }
        // Otherwise the worker could commit the copy.
        let ignored = ["check-ignore", "-q", "--", path];
        if !self.git.succeeds(&self.repo(top).args(&ignored)) {
            return Err("not ignored by git (it could get committed)");
        }
        if to.symlink_metadata().is_ok() {
            return Err("already in the worktree");
        }
        let made = to
            .parent()
            .is_some_and(|dir| fs::create_dir_all(dir).is_ok());
        let args = ["-Rp".as_ref(), from.as_os_str(), to.as_os_str()];
        if !made || !Program::new("cp").succeeds(&args) {
            return Err("copying failed");
        }
        Ok(())
    }
}

impl Workspace for Worktrees {
    /// An existing worktree is used as it is, so that unfinished work is not lost. The recorded one
    /// comes first: it may be somewhere else, because it was taken over or the setting for the place
    /// has changed.
    fn prepare(&self, spec: &WorkspaceSpec, tell: Tell) -> Result<Prepared, String> {
        let cwd = self.repo(&spec.cwd);
        let not_git = || {
            let cwd = spec.cwd.display();
            format!(
                "not a git repository: {cwd} (set PEFLEET_WORKTREE=0 to work without worktrees)"
            )
        };
        let top = cwd.toplevel().ok_or_else(not_git)?;
        let prefix = cwd.prefix();
        let repo = self.repo(&top);
        let main = repo.main_checkout().ok_or_else(not_git)?;
        let listed: Vec<PathBuf> = repo.worktrees().into_iter().map(|w| w.path).collect();

        let recorded = spec.recorded.as_ref();
        let place = match recorded.filter(|place| place.is_dir() && listed.contains(place)) {
            Some(place) => place.clone(),
            None => {
                let root = self.root_of(&main);
                let made = fs::create_dir_all(&root).and_then(|()| root.canonicalize());
                let failed = |_| {
                    let root = root.display();
                    format!("cannot create the directory for worktrees: {root}")
                };
                made.map_err(failed)?.join(&spec.id)
            }
        };

        let (wt, branch) = (place.display(), &spec.branch);
        let mut fresh = true;
        if listed.contains(&place) {
            let current = self.repo(&place).current_branch();
            let usable = match &current {
                Some(current) => current == branch || spec.may_stray,
                None => false,
            };
            if !usable {
                let current = current.as_deref().unwrap_or("detached");
                return Err(format!(
                    "the existing worktree is on another branch: {wt} ({current})"
                ));
            }
            let text = format!("reusing the existing worktree {wt}");
            tell(Fact::Log(Level::Info, text));
            fresh = false;
        } else if place.exists() {
            return Err(format!(
                "something else is in the place of the worktree: {wt}"
            ));
        } else if repo.branch_tip(branch).is_some() {
            self.continue_branch(spec, &top, &place, tell)?;
        } else if spec.adopted {
            // A new branch under the name of, say, an open pull request would be a trap.
            return Err(format!(
                "the branch {branch} was taken over, but it does not exist any more"
            ));
        } else {
            self.create_branch(spec, &top, &place, tell)?;
        }

        let target = spec.target.clone();
        let target = target.or_else(|| cwd.target_from(self.base_of(spec)));
        tell(Fact::Target(target.unwrap_or_default()));
        let dir = if prefix.is_empty() {
            place.clone()
        } else {
            place.join(&prefix)
        };
        if !dir.is_dir() {
            return Err(format!(
                "the working directory does not exist in the worktree: {prefix}"
            ));
        }
        // Copy only into a new worktree. A reused one may hold unfinished work.
        if fresh {
            self.supply(spec, &top, &place, tell);
        }
        Ok(Prepared {
            dir,
            worktree: Some(Made {
                path: place,
                branch: branch.clone(),
                repo: main,
                fresh,
            }),
        })
    }

    fn inspect(&self, dir: &Path) -> Option<Inspection> {
        let repo = self.repo(dir);
        Some(Inspection {
            branch: repo.current_branch(),
            uncommitted: repo.status().len(),
        })
    }

    /// git does the removal, without --force: it refuses if there are uncommitted changes or untracked
    /// files. What it does not mind is looked for first: commits that only a detached HEAD holds, changes that git
    /// was told not to show, and other worktrees in an ignored directory of this one.
    ///
    /// A worktree that is gone, and that git does not list any more, counts as removed: pefleet may have
    /// died before it could write that down.
    fn remove(&self, repo: &Path, dir: &Path) -> Result<(), String> {
        let asked = self.repo(repo);
        let listed = asked.worktrees();
        // It has at least the main checkout. Without an answer, nobody knows what would be lost.
        if listed.is_empty() {
            let repo = repo.display();
            return Err(format!("git does not list the worktrees of {repo}"));
        }
        let place = real(dir);
        match listed.iter().find(|listed| real(&listed.path) == place) {
            Some(Listed {
                branch: None, head, ..
            }) => {
                let head = head.as_deref().unwrap_or_default();
                if !asked.is_on_a_ref(head) {
                    let short = head.get(..7).unwrap_or(head);
                    return Err(format!(
                        "its HEAD is detached at {short}, and git finds no branch or tag with that commit"
                    ));
                }
            }
            None if is_gone(dir) => return Ok(()),
            _ => {}
        }
        let paths = listed.iter().map(|listed| real(&listed.path));
        let mut inside = paths.filter(|path| *path != place && path.starts_with(&place));
        if let Some(other) = inside.next() {
            let other = other.display();
            return Err(format!("there is another worktree inside: {other}"));
        }
        let shown = dir.display();
        if !is_gone(dir) {
            let hidden = self.repo(dir).hidden_files();
            let hidden = hidden.ok_or_else(|| format!("git does not list the files of {shown}"))?;
            if let Some(file) = hidden.first() {
                let file = file.display();
                return Err(format!(
                    "git was told not to show changes in {file} (skip-worktree or assume-unchanged)"
                ));
            }
        }
        // Without this, the setting of a user can hide untracked files, and git would delete them.
        let all = ["-c", "status.showUntrackedFiles=normal"];
        let path = dir.to_string_lossy();
        let remove = [&all[..], &["worktree", "remove", &path]].concat();
        let (removed, out) = self.git_in(repo, &remove);
        if removed {
            return Ok(());
        }
        // git gives the advice to use --force here.
        let status = [&all[..], &["status", "--porcelain"]].concat();
        match self.git.output(&self.repo(dir).args(&status)) {
            (true, changes) if !changes.is_empty() => {
                Err(format!("uncommitted or untracked files in {shown}"))
            }
            _ => Err(last_line(&out)),
        }
    }

    fn landed(&self, repo: &Path, works: &[Work]) -> Result<Vec<Landed>, String> {
        merges::landed(&self.repo(repo), works)
    }

    fn delete_branch(&self, repo: &Path, proof: &Proof, note: &str) -> Result<bool, String> {
        merges::delete_branch(&self.repo(repo), proof, note)
    }
}

fn own_base(spec: &WorkspaceSpec) -> Option<&str> {
    spec.base.as_deref().filter(|base| !base.is_empty())
}

/// The path without symbolic links, also if its last part does not exist.
fn real(path: &Path) -> PathBuf {
    let parent = || Some(path.parent()?.canonicalize().ok()?.join(path.file_name()?));
    let real = path.canonicalize().ok().or_else(parent);
    real.unwrap_or_else(|| path.into())
}

/// Is there certainly nothing at this path? Not being able to look is no answer.
fn is_gone(path: &Path) -> bool {
    let found = path.symlink_metadata();
    found.is_err_and(|error| error.kind() == ErrorKind::NotFound)
}

fn last_line(out: &str) -> String {
    out.lines().last().unwrap_or_default().into()
}

/// The directory as it is, shared with whoever else uses it.
pub struct PlainDirectory;

impl Workspace for PlainDirectory {
    fn prepare(&self, spec: &WorkspaceSpec, _tell: Tell) -> Result<Prepared, String> {
        Ok(Prepared {
            dir: spec.cwd.clone(),
            worktree: None,
        })
    }

    fn inspect(&self, _dir: &Path) -> Option<Inspection> {
        None
    }

    fn remove(&self, _repo: &Path, _dir: &Path) -> Result<(), String> {
        Ok(())
    }

    fn landed(&self, _repo: &Path, _works: &[Work]) -> Result<Vec<Landed>, String> {
        Err("there are no branches".into())
    }

    fn delete_branch(&self, _repo: &Path, _proof: &Proof, _note: &str) -> Result<bool, String> {
        Ok(false)
    }
}
