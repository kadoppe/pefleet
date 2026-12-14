//! Where a worker works: a git worktree of its own, or the directory as it is.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use super::git::{Listed, Repo};
use super::include::{self, Include};
use super::program::{End, Program, Run};
use super::{
    Fact, Foresight, Inspection, Landed, Level, Look, Made, Obstacle, Predecessor, Prepared, Probe,
    Proof, StartsFrom, Tell, Work, Workspace, WorkspaceSpec, last_words, merges, version_in,
};

pub struct Worktrees {
    pub git: Program,
    /// Where worktrees go. `None` is `<repository>.worktrees` next to the repository.
    pub root: Option<PathBuf>,
    /// Untracked files to copy into every new worktree, separated by colons.
    pub copy: String,
    /// More of them, by patterns
    pub include: Option<Include>,
    /// Start a goal that builds on several others from a merge of their results.
    pub merge_after: bool,
    /// Where goals start from if nothing else says so.
    pub base: String,
    /// A directory for short-lived files
    pub scratch: PathBuf,
    pub fetch_log: PathBuf,
    /// The time limit for getting the latest state of a remote branch.
    pub fetch_limit: Duration,
    /// The one for each question about a worktree that is there. Preparing and removing one has none: git changes
    /// something then, which can take long, and would be left half done.
    pub limit: Duration,
    /// Set when pefleet is told to end, to end that as well. It does not get the signals of pefleet.
    pub stop: Option<&'static AtomicBool>,
}

/// Without this, the setting of a user can hide untracked files, and git would delete them with a worktree.
const SHOW_ALL: [&str; 2] = ["-c", "status.showUntrackedFiles=normal"];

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

    fn for_questions(&self) -> Program {
        self.git.within(self.limit, &self.scratch)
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
        let remotes = match reference.contains('/') {
            true => self.repo(top).remotes(),
            false => Vec::new(),
        };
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
        let mut starts: Vec<Start> = Vec::new();
        for (_, start) in self.results(spec, &repo) {
            if !starts.iter().any(|known| known.commit == start.commit) {
                starts.push(start);
            }
        }
        if starts.is_empty() {
            let label = self.base_of(spec).to_string();
            self.fetch(top, &label, tell)?;
            starts.extend(repo.commit(&label).map(|commit| Start { commit, label }));
        }
        Ok(starts)
    }

    /// The results that a goal builds on, each with its position in `after`. Those that are not there are left out.
    fn results(&self, spec: &WorkspaceSpec, repo: &Repo) -> Vec<(usize, Start)> {
        if own_base(spec).is_some() || self.merging_off(spec) {
            return Vec::new();
        }
        let result = |goal: &Predecessor| {
            let reached = goal.reached.as_ref().and_then(|reached| {
                let commit = repo.commit(&reached.commit)?;
                let label = format!("{}@{}", goal.branch, reached.step);
                Some(Start { commit, label })
            });
            reached.or_else(|| {
                let commit = repo.branch_tip(&goal.branch)?;
                let label = goal.branch.clone();
                Some(Start { commit, label })
            })
        };
        let all = spec.after.iter().enumerate();
        all.filter_map(|(at, goal)| Some((at, result(goal)?)))
            .collect()
    }

    /// Would there be results to merge if that were not switched off?
    fn merging_off(&self, spec: &WorkspaceSpec) -> bool {
        spec.after.len() > 1 && !self.merge_after
    }

    /// What a goal without a branch starts from, as far as it is there now
    fn starts_from(&self, spec: &WorkspaceSpec, top: &Path) -> StartsFrom {
        let repo = self.repo(top);
        let results = self.results(spec, &repo);
        if !results.is_empty() {
            return StartsFrom::Results(results.into_iter().map(|(at, _)| at).collect());
        }
        let base = match self.base_of(spec) {
            "HEAD" => repo.current_branch().unwrap_or_else(|| "HEAD".into()),
            base => base.into(),
        };
        let merging_off = own_base(spec).is_none() && self.merging_off(spec);
        StartsFrom::Base { base, merging_off }
    }

    /// The branch that the work is meant for, unless the goal knows it already.
    fn target_of(&self, spec: &WorkspaceSpec) -> Option<String> {
        let target = spec.target.clone();
        target.or_else(|| self.repo(&spec.cwd).target_from(self.base_of(spec)))
    }

    /// The worktree that the goal has already, if it is still there
    fn recorded(&self, spec: &WorkspaceSpec, listed: &[PathBuf]) -> Option<PathBuf> {
        let recorded = spec.recorded.clone();
        recorded.filter(|place| place.is_dir() && listed.contains(place))
    }

    /// How the goal gets its worktree in this place, or what is in the way
    fn way(
        &self,
        spec: &WorkspaceSpec,
        repo: &Repo,
        place: &Path,
        listed: &[PathBuf],
    ) -> Result<Way, Obstacle> {
        let (wt, branch) = (place.display(), &spec.branch);
        let in_the_way = |why, repair: &str| {
            let repair = repair.into();
            Err(Obstacle { why, repair })
        };
        if listed.iter().any(|known| known == place) {
            let current = self.repo(place).current_branch();
            let usable = match &current {
                Some(current) => current == branch || spec.may_stray,
                None => false,
            };
            if usable {
                return Ok(Way::Reuse);
            }
            let current = current.as_deref().unwrap_or("detached");
            return in_the_way(
                format!("the existing worktree is on another branch: {wt} ({current})"),
                "switch it to the branch of the goal, or remove it with `git worktree remove`",
            );
        }
        if place.exists() {
            return in_the_way(
                format!("something else is in the place of the worktree: {wt}"),
                "look at what it is, and move it away",
            );
        }
        if repo.branch_tip(branch).is_some() {
            return Ok(Way::Continue);
        }
        if spec.adopted {
            // A new branch under the name of, say, an open pull request would be a trap.
            return in_the_way(
                format!("the branch {branch} was taken over, but it does not exist any more"),
                "create the branch again, or remove the goal",
            );
        }
        Ok(Way::Create)
    }

    /// Does the start need a commit that merges the results of several goals?
    fn merges(&self, spec: &WorkspaceSpec) -> bool {
        own_base(spec).is_none() && spec.after.len() > 1 && self.merge_after
    }

    /// Is there something to start from, and is that about the branch or the worktree of this goal? This goes the way of
    /// `prepare`, but makes nothing and does not fetch.
    fn foresee_start(
        &self,
        spec: &WorkspaceSpec,
        top: &Path,
        main: &Path,
        worktrees: &[Listed],
    ) -> (Look, bool) {
        let repo = self.repo(top);
        let listed: Vec<PathBuf> = worktrees.iter().map(|known| known.path.clone()).collect();
        let place = self.recorded(spec, &listed).unwrap_or_else(|| {
            let root = self.root_of(main);
            root.canonicalize().unwrap_or(root).join(&spec.id)
        });
        // Without an ID it is about a goal that does not exist yet.
        let way = match spec.id.is_empty() {
            true => Ok(Way::Create),
            false => self.way(spec, &repo, &place, &listed),
        };
        match way {
            Err(obstacle) => return (Look::Obstacle(obstacle), true),
            Ok(Way::Reuse) => return (Look::Fine(START.into()), true),
            Ok(Way::Continue) => {
                let branch = &spec.branch;
                let holds = |known: &&Listed| known.branch.as_ref() == Some(branch);
                let holder = worktrees.iter().find(holds);
                if holder.is_none() && !repo.rebasing().is_some_and(|all| all.contains(branch)) {
                    return (Look::Fine(START.into()), true);
                }
                let place = holder.map_or(top, |known| &known.path).display();
                let look = Look::obstacle(
                    format!(
                        "the branch {branch} is in use in {place}, and git gives it to only one worktree"
                    ),
                    "switch to another branch there",
                );
                return (look, true);
            }
            Ok(Way::Create) => {}
        }
        (self.foresee_base(spec, top), false)
    }

    /// Is there something to make a new branch from? This follows `plan`.
    fn foresee_base(&self, spec: &WorkspaceSpec, top: &Path) -> Look {
        let repo = self.repo(top);
        if own_base(spec).is_none() && !spec.after.is_empty() && !self.merging_off(spec) {
            return Look::Fine(START.into());
        }
        let base = self.base_of(spec);
        if repo.commit(base).is_some() {
            return Look::Fine(START.into());
        }
        let place = top.display();
        let of_remote = |remote: &String| {
            let branch = base.strip_prefix(remote.as_str());
            branch.is_some_and(|branch| branch.starts_with('/'))
        };
        if repo.remotes().iter().any(of_remote) {
            return Look::Unclear(format!(
                "{base} is not known in {place} yet. The first goal fetches it. See whether `git fetch` can"
            ));
        }
        if repo.commit("HEAD").is_none() {
            return Look::obstacle(
                format!("nothing has been committed in {place}, so there is nothing to start from"),
                "commit something, for example a README",
            );
        }
        let repair = match own_base(spec) {
            Some(_) => "set another base for the goal",
            None => "set PEFLEET_BASE to a branch that exists",
        };
        Look::obstacle(
            format!("there is no {base} in {place} to start from"),
            repair,
        )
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
    /// files that the work needs are copied from the original checkout, if the user lists them or has allowed a
    /// file that does.
    fn supply(&self, spec: &WorkspaceSpec, top: &Path, place: &Path, tell: Tell) {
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
            return;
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
            match copy(&top.join(path), &place.join(path)) {
                Ok(()) => {
                    copied.add(wish, wish.shown());
                }
                Err(why) => skip(wish, why, tell),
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

fn copy(from: &Path, to: &Path) -> Result<(), &'static str> {
    // Where the file system ignores case, another wish can have brought it.
    if to.symlink_metadata().is_ok() {
        return Err(IN_PLACE);
    }
    let made = to
        .parent()
        .is_some_and(|dir| fs::create_dir_all(dir).is_ok());
    // With thousands of files, a process for each takes long.
    let copied = match from.symlink_metadata() {
        Ok(about) if about.is_file() => copy_file(from, to).is_ok(),
        _ => Program::new("cp").succeeds(&["-Rp".as_ref(), from.as_os_str(), to.as_os_str()]),
    };
    if !made || !copied {
        return Err("copying failed");
    }
    Ok(())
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

impl Workspace for Worktrees {
    fn look(&self, probe: &Probe) -> Option<Look> {
        Some(match self.git.limited(&["--version"], probe) {
            (End::Exited(0), answer) => {
                let version = version_in(&answer).unwrap_or_default();
                Look::Fine(format!("git {version}").trim_end().into())
            }
            // On macOS there is a git that only asks for the installation of the real one.
            (_, answer) => Look::obstacle(
                format!("git does not work: {}", last_words(&answer)),
                "install git, so that `git --version` works",
            ),
        })
    }

    fn foresee(&self, spec: &WorkspaceSpec) -> Foresight {
        if !spec.cwd.is_dir() {
            return no_directory(&spec.cwd).into();
        }
        let cwd = self.repo(&spec.cwd);
        let places = cwd.toplevel().and_then(|top| {
            let worktrees = self.repo(&top).worktrees();
            let main = worktrees.first()?.path.clone();
            Some((top, main, worktrees))
        });
        let Some((top, main, worktrees)) = places else {
            let place = spec.cwd.display();
            let (_, why) = self.git_in(&spec.cwd, &["rev-parse", "--show-toplevel"]);
            return Look::obstacle(
                format!("no repository with files to work on: {place} ({})", why.lines().next().unwrap_or_default()),
                "run `git init` there and commit something, or set PEFLEET_WORKTREE=0 to work without worktrees",
            )
            .into();
        };
        let (start, own) = self.foresee_start(spec, &top, &main, &worktrees);
        let from = match &start {
            Look::Obstacle(_) => None,
            _ if own => Some(StartsFrom::Own),
            _ => Some(self.starts_from(spec, &top)),
        };
        let target = self
            .target_of(spec)
            .filter(|target| !target.is_empty())
            .ok_or_else(|| match self.base_of(spec) {
                // `prepare` does not look again.
                _ if spec.target.is_some() => {
                    "there was no branch to aim at when the goal first got its worktree".into()
                }
                "HEAD" => format!("no branch is checked out in {}", top.display()),
                base => format!("{base} is not a branch"),
            });
        let cannot_commit = cwd.identity().err().map(|why| Obstacle {
            why: format!(
                "git does not know who commits in {}: {}",
                top.display(),
                last_words(&why)
            ),
            repair: "git config --global user.name \"Your Name\", and the same with user.email"
                .into(),
        });
        Foresight {
            target: matches!(start, Look::Fine(_)).then_some(target),
            start,
            own,
            cannot_commit,
            merges: self.merges(spec),
            from,
        }
    }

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
        let (top, prefix) = cwd.toplevel_and_prefix().ok_or_else(not_git)?;
        let repo = self.repo(&top);
        let listed: Vec<PathBuf> = repo.worktrees().into_iter().map(|w| w.path).collect();
        let main = listed.first().cloned().ok_or_else(not_git)?;

        let place = match self.recorded(spec, &listed) {
            Some(place) => place,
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
        let way = self.way(spec, &repo, &place, &listed);
        let fresh = match way.map_err(|obstacle| obstacle.why)? {
            Way::Reuse => {
                let text = format!("reusing the existing worktree {wt}");
                tell(Fact::Log(Level::Info, text));
                false
            }
            Way::Continue => {
                self.continue_branch(spec, &top, &place, tell)?;
                true
            }
            Way::Create => {
                self.create_branch(spec, &top, &place, tell)?;
                true
            }
        };

        tell(Fact::Target(self.target_of(spec).unwrap_or_default()));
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

    fn inspect(&self, dir: &Path) -> Result<Option<Inspection>, String> {
        let git = &self.for_questions();
        let repo = Repo { git, dir };
        let (branch, uncommitted) = match repo.hear_branch_and_changes() {
            Ok(found) => found,
            // There is nothing to commit in a directory that is gone.
            Err(_) if !dir.exists() => (None, 0),
            Err(why) => return Err(why),
        };
        Ok(Some(Inspection {
            branch,
            uncommitted,
        }))
    }

    /// git does the removal, without --force: it refuses if there are uncommitted changes or untracked
    /// files. What it does not mind is looked for first: commits that only a detached HEAD holds, changes that git
    /// was told not to show, and other worktrees in an ignored directory of this one.
    ///
    /// A worktree that is gone, and that git does not list any more, counts as removed: pefleet may have
    /// died before it could write that down.
    fn removable(&self, repo: &Path, dir: &Path) -> Result<(), String> {
        let git = &self.for_questions();
        let asked = Repo { git, dir: repo };
        let listed = asked.worktrees();
        // It has at least the main checkout. Without an answer, nobody knows what would be lost.
        if listed.is_empty() {
            let repo = repo.display();
            return Err(format!("git does not list the worktrees of {repo}"));
        }
        let place = real(dir);
        match listed.iter().find(|listed| real(&listed.path) == place) {
            Some(Listed { locked: true, .. }) => {
                return Err("it is locked (git worktree lock)".into());
            }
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
            None => return Err(format!("{} is not a worktree", dir.display())),
            _ => {}
        }
        let paths = listed.iter().map(|listed| real(&listed.path));
        let mut inside = paths.filter(|path| *path != place && path.starts_with(&place));
        if let Some(other) = inside.next() {
            let other = other.display();
            return Err(format!("there is another worktree inside: {other}"));
        }
        if is_gone(dir) {
            return Ok(());
        }
        let (worktree, shown) = (Repo { git, dir }, dir.display());
        let hidden = worktree.hidden_files();
        let hidden = hidden.ok_or_else(|| format!("git does not list the files of {shown}"))?;
        if let Some(file) = hidden.first() {
            let file = file.display();
            return Err(format!(
                "git was told not to show changes in {file} (skip-worktree or assume-unchanged)"
            ));
        }
        if worktree.has_submodules() {
            return Err("git does not remove a worktree with initialised submodules".into());
        }
        let status = ["status", "--porcelain", "--ignore-submodules=none"];
        match git.merged(&worktree.args(&[&SHOW_ALL[..], &status].concat())) {
            (true, changes) if changes.is_empty() => Ok(()),
            (true, _) => Err(format!("uncommitted or untracked files in {shown}")),
            (false, out) => Err(last_line(&out)),
        }
    }

    fn remove(&self, repo: &Path, dir: &Path) -> Result<(), String> {
        self.removable(repo, dir)?;
        let place = real(dir);
        // It may be gone already, see above. Without an answer, nobody knows.
        let has_gone = || {
            let listed = self.repo(repo).worktrees();
            let is_listed = listed.iter().any(|listed| real(&listed.path) == place);
            is_gone(dir) && !listed.is_empty() && !is_listed
        };
        if has_gone() {
            return Ok(());
        }
        // git looks once more for uncommitted changes and untracked files.
        let path = dir.to_string_lossy();
        let remove = [&SHOW_ALL[..], &["worktree", "remove", &path]].concat();
        match self.git_in(repo, &remove) {
            (true, _) => Ok(()),
            // A person was faster.
            (false, _) if has_gone() => Ok(()),
            // git gives the advice to use --force here.
            (false, out) => Err(self.removable(repo, dir).err().unwrap_or(last_line(&out))),
        }
    }

    fn landed(&self, repo: &Path, works: &[Work]) -> Result<Vec<Result<Landed, String>>, String> {
        // Every round asks, so a disk that does not answer must not hold up the other goals for good.
        let git = self.git.within(Duration::from_secs(30), &self.scratch);
        merges::landed(
            &Repo {
                git: &git,
                dir: repo,
            },
            works,
        )
    }

    fn delete_branch(&self, repo: &Path, proof: &Proof, note: &str) -> Result<bool, String> {
        let git = self.git.within(merges::LIMIT, &self.scratch);
        merges::delete_branch(
            &Repo {
                git: &git,
                dir: repo,
            },
            proof,
            note,
        )
    }
}

fn own_base(spec: &WorkspaceSpec) -> Option<&str> {
    spec.base.as_deref().filter(|base| !base.is_empty())
}

/// How a goal gets its worktree
enum Way {
    /// It is there already.
    Reuse,
    /// Its branch is.
    Continue,
    Create,
}

/// What `foresee` calls the thing that it has found
const START: &str = "starting point";

fn no_directory(dir: &Path) -> Look {
    let why = format!("the working directory does not exist: {}", dir.display());
    Look::obstacle(why, "create it, or give the goal another cwd")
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
    fn look(&self, _probe: &Probe) -> Option<Look> {
        None
    }

    fn foresee(&self, spec: &WorkspaceSpec) -> Foresight {
        match spec.cwd.is_dir() {
            true => Look::Fine("working directory".into()).into(),
            false => no_directory(&spec.cwd).into(),
        }
    }

    fn prepare(&self, spec: &WorkspaceSpec, _tell: Tell) -> Result<Prepared, String> {
        Ok(Prepared {
            dir: spec.cwd.clone(),
            worktree: None,
        })
    }

    fn inspect(&self, _dir: &Path) -> Result<Option<Inspection>, String> {
        Ok(None)
    }

    fn removable(&self, _repo: &Path, _dir: &Path) -> Result<(), String> {
        Ok(())
    }

    fn remove(&self, _repo: &Path, _dir: &Path) -> Result<(), String> {
        Ok(())
    }

    fn landed(&self, _repo: &Path, _works: &[Work]) -> Result<Vec<Result<Landed, String>>, String> {
        Err("there are no branches".into())
    }

    fn delete_branch(&self, _repo: &Path, _proof: &Proof, _note: &str) -> Result<bool, String> {
        Ok(false)
    }
}
