//! Questions to git about a repository. Nothing here changes one.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::program::Program;

/// Variables that tell git about a repository or its index, as in a hook. With them, it would answer for that one.
pub const ABOUT_ANOTHER: [&str; 4] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_INDEX_FILE",
];

/// Variables that change how git reads the paths in its arguments
const ABOUT_PATHS: [&str; 4] = [
    "GIT_LITERAL_PATHSPECS",
    "GIT_GLOB_PATHSPECS",
    "GIT_NOGLOB_PATHSPECS",
    "GIT_ICASE_PATHSPECS",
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
    /// Somebody has told git to leave it alone (`git worktree lock`).
    pub locked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ref {
    /// The full name, such as `refs/heads/main`
    pub name: String,
    pub commit: String,
    /// The full name of the ref that this one stands for. Empty for a ref with a commit of its own.
    pub symbolic: String,
    /// The full name of the upstream of a branch. Empty if there is none.
    pub upstream: String,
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

/// If the pager ends faster than this, the person has not read anything yet. Many pagers end by themselves if
/// everything fits on the screen.
const GLANCE: Duration = Duration::from_secs(2);

/// How long a round waits for an answer about a goal. A disk that does not answer must not hold up the other goals for
/// good, and in a very large repository `git status` may take a while.
pub const LIMIT: Duration = Duration::from_secs(60);

impl Repo<'_> {
    /// Show a person on the terminal what has changed between two commits, such as `main...branch`, in the pager that
    /// they have set for git. This returns once they have closed it. If there is something left to read on the terminal,
    /// it returns a text to put below that, which can be empty.
    pub fn show_diff(&self, between: &str) -> Option<String> {
        let mut git = self.git.clone();
        let gone = ABOUT_ANOTHER.iter().map(|name| (name.into(), None));
        git.env.extend(gone);
        // A worker may be using git there at this moment.
        git.env
            .push(("GIT_OPTIONAL_LOCKS".into(), Some("0".into())));
        let run = |options: &[&str]| {
            // Files in a project can look like a bare repository, with settings that start programs. A worktree is none.
            let first = [
                "-c",
                "safe.bareRepository=explicit",
                "diff",
                "--no-ext-diff",
            ];
            let args = [&first, options, &[between, "--"]].concat();
            git.on_terminal(&self.args(&args))
        };
        // A pager with nothing in it would not say why.
        match run(&["--quiet"]).map(|status| status.code()) {
            Ok(Some(0)) => {
                return Some(format!(
                    "{between} has no changes. Nothing is committed yet, or it is merged already."
                ));
            }
            Ok(Some(1)) => {}
            // git has said why.
            Ok(Some(_)) => return Some(String::new()),
            // Somebody did not want to wait any longer.
            Ok(None) => return None,
            Err(why) => return Some(why),
        }
        let begun = Instant::now();
        match run(&[]) {
            // Without a code, a signal has ended it: Ctrl-C, or the end of the pager before it had read everything.
            Ok(status)
                if begun.elapsed() > GLANCE && status.code().is_none_or(|code| code == 0) =>
            {
                None
            }
            Ok(_) => Some(String::new()),
            Err(why) => Some(why),
        }
    }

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

    /// The same, but fails if git gives no answer, for example because it took too long. That does not mean no.
    fn hear(&self, args: &[&str]) -> Result<Option<String>, String> {
        match self.git.answer(&self.args(args)) {
            (None, _) => Err(format!("git does not answer in {}", self.dir.display())),
            (Some(0), answer) if !answer.is_empty() => Ok(Some(answer)),
            _ => Ok(None),
        }
    }

    /// The top of the working tree, also if that is a linked one.
    pub fn toplevel(&self) -> Option<PathBuf> {
        self.ask(&["rev-parse", "--show-toplevel"])
            .map(PathBuf::from)
    }

    /// The directory that all working trees of the repository share, with links resolved
    pub fn common(&self) -> Option<PathBuf> {
        let common = self.ask(&["rev-parse", "--git-common-dir"])?;
        self.dir.join(common).canonicalize().ok()
    }

    /// The top of the working tree as above, and the path from there to the directory, without a slash at the end
    pub fn toplevel_and_prefix(&self) -> Option<(PathBuf, String)> {
        // The one in the middle says true here. The paths around it can have line breaks.
        let words = [
            "rev-parse",
            "--show-prefix",
            "--is-inside-work-tree",
            "--show-toplevel",
        ];
        let both = self.ask(&words)?;
        let (prefix, top) = both.split_once("\ntrue\n")?;
        let prefix = prefix.strip_suffix('/').unwrap_or(prefix);
        Some((top.into(), prefix.into()))
    }

    /// The main checkout, even from inside another worktree.
    pub fn main_checkout(&self) -> Option<PathBuf> {
        self.worktrees().into_iter().next().map(|first| first.path)
    }

    /// All worktrees, beginning with the main checkout. Empty if git does not get to the end: half a list would hide
    /// who uses a branch.
    pub fn worktrees(&self) -> Vec<Listed> {
        let list = self.args(&["worktree", "list", "--porcelain"]);
        let (true, list) = self.git.output(&list) else {
            return Vec::new();
        };
        let mut worktrees: Vec<Listed> = Vec::new();
        for line in list.lines() {
            if let Some(path) = line.strip_prefix("worktree ") {
                worktrees.push(Listed {
                    path: path.into(),
                    branch: None,
                    head: None,
                    locked: false,
                });
            } else if let Some(head) = line.strip_prefix("HEAD ")
                && let Some(last) = worktrees.last_mut()
            {
                last.head = Some(head.into());
            } else if let Some(branch) = line.strip_prefix("branch refs/heads/")
                && let Some(last) = worktrees.last_mut()
            {
                last.branch = Some(branch.into());
            } else if (line == "locked" || line.starts_with("locked "))
                && let Some(last) = worktrees.last_mut()
            {
                last.locked = true;
            }
        }
        worktrees
    }

    /// `None` on a detached HEAD.
    pub fn current_branch(&self) -> Option<String> {
        self.hear_current_branch().unwrap_or_default()
    }

    /// The same. Fails if git gives no answer.
    pub fn hear_current_branch(&self) -> Result<Option<String>, String> {
        // Not with --short, which says `heads/x` if there is also a tag `x`.
        let full = self.hear(&["symbolic-ref", "-q", "HEAD"])?;
        Ok(full.map(|full| match full.strip_prefix("refs/heads/") {
            Some(branch) => branch.into(),
            None => full,
        }))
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

    /// The refs with these full names, and those below them. `None` if git does not answer.
    pub fn refs(&self, names: &[&str]) -> Option<Vec<Ref>> {
        let format = "--format=%(refname) %(objectname) %(symref) %(upstream)";
        let args = [&["for-each-ref", format], names].concat();
        let (known, list) = self.git.output(&self.args(&args));
        let refs = list.lines().filter_map(|line| {
            // A name has no blanks.
            let mut words = line.split(' ').map(String::from);
            Some(Ref {
                name: words.next()?,
                commit: words.next()?,
                symbolic: words.next()?,
                upstream: words.next()?,
            })
        });
        known.then(|| refs.collect())
    }

    /// Which of these refs, given by their full names, the commit contains, or which it does not contain. Each with
    /// the commit that it was at when git looked. `None` if git does not answer.
    pub fn merged_into(
        &self,
        commit: &str,
        names: &[&str],
        contained: bool,
    ) -> Option<BTreeSet<(String, String)>> {
        let which = if contained { "merged" } else { "no-merged" };
        let which = format!("--{which}={commit}");
        let format = "--format=%(refname) %(objectname)";
        let args = [&["for-each-ref", &which, format], names].concat();
        let (known, list) = self.git.output(&self.args(&args));
        let refs = list.lines().filter_map(|line| line.split_once(' '));
        known.then(|| refs.map(|(name, at)| (name.into(), at.into())).collect())
    }

    /// Has somebody committed something on the branch after this time? git writes down what moves a branch, and for
    /// how long and whether at all is a setting. So no means that nothing shows it. `None` if git does not answer.
    pub fn has_commits_since(&self, branch: &str, time: i64) -> Option<bool> {
        let branch = format!("refs/heads/{branch}");
        let show = [
            "reflog",
            "show",
            "--date=unix",
            "--format=%gd %gs",
            &branch,
            "--",
        ];
        let (known, log) = self.git.output(&self.args(&show));
        let found = log.lines().any(|line| {
            // refs/heads/search@{1797170530} commit (amend): Find more
            let Some((at, what)) = line
                .split_once("@{")
                .and_then(|(_, rest)| rest.split_once("} "))
            else {
                return false;
            };
            // Not a merge, which can bring the work of others only.
            let made = [
                "commit:",
                "commit (amend):",
                "commit (initial):",
                "cherry-pick:",
                "revert:",
                "am:",
            ];
            at.parse::<i64>().is_ok_and(|at| at > time)
                && made.iter().any(|made| what.starts_with(made))
        });
        known.then_some(found)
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
        self.hear_branch_tip(branch).unwrap_or_default()
    }

    /// The same. Fails if git gives no answer.
    pub fn hear_branch_tip(&self, branch: &str) -> Result<Option<String>, String> {
        let commit = format!("refs/heads/{branch}^{{commit}}");
        self.hear(&["rev-parse", "-q", "--verify", &commit])
    }

    /// A clean index alone does not rule out an unfinished merge.
    pub fn settled_tree(&self, commit: &str) -> Option<String> {
        let path = self
            .dir
            .join(self.ask(&["rev-parse", "--git-path", "MERGE_HEAD"])?);
        if path.try_exists().ok()? {
            return None;
        }
        self.ask(&["rev-parse", "--verify", &format!("{commit}^{{tree}}")])
    }

    pub fn merge_base(&self, one: &str, other: &str) -> Option<String> {
        self.ask(&["merge-base", one, other])
    }

    /// How many commits HEAD has that this one does not have, if git can tell
    pub fn commits_since(&self, commit: &str) -> Option<usize> {
        let range = format!("{commit}..HEAD");
        self.ask(&["rev-list", "--count", &range])?.parse().ok()
    }

    /// False also if git does not answer.
    pub fn is_ancestor(&self, ancestor: &str, of: &str) -> bool {
        self.contains(of, ancestor) == Some(true)
    }

    /// Does the commit have the other one in its history? `None` if git does not answer.
    pub fn contains(&self, commit: &str, other: &str) -> Option<bool> {
        let ask = ["merge-base", "--is-ancestor", other, commit];
        match self.git.code(&self.args(&ask)) {
            Some(0) => Some(true),
            Some(1) => Some(false),
            _ => None,
        }
    }

    /// Do two commits have the same files? `None` if git does not say.
    pub fn same_files(&self, one: &str, other: &str) -> Option<bool> {
        match self
            .git
            .code(&self.args(&["diff-tree", "--quiet", one, other]))
        {
            Some(0) => Some(true),
            Some(1) => Some(false),
            _ => None,
        }
    }

    /// Has this commit, or one before it, exactly the files of `other`? Nobody looks at what `since` contains, nor at what
    /// came in only with a merge of `other`, as in `extensions/split/check`. False also if git does not say.
    pub fn has_had_files_of(&self, commit: &str, other: &str, since: Option<&str>) -> bool {
        let Some(tree) = self.ask(&["log", "-1", "--format=%T", other, "--"]) else {
            return false;
        };
        let without = |commit: &str| format!("^{commit}");
        let (since, other) = (since.map(without), without(other));
        let has_had = |more: &str| {
            let mut ask = vec!["log", "--format=%T", commit, more];
            ask.extend(since.as_deref());
            ask.push("--");
            let trees = self.ask(&ask).unwrap_or_default();
            trees.lines().any(|one| one == tree.trim())
        };
        has_had("--first-parent") || has_had(&other)
    }

    /// Does a branch, a remote-tracking branch or a tag contain this commit? False if git does not know.
    pub fn is_on_a_ref(&self, commit: &str) -> bool {
        let refs = ["refs/heads", "refs/remotes", "refs/tags"];
        let mut args = vec!["for-each-ref", "--count=1", "--contains", commit];
        args.extend(refs);
        self.ask(&args).is_some()
    }

    /// How many commits this one has in its history that no branch, remote-tracking branch or tag contains, apart from
    /// this branch. `None` if git does not answer.
    pub fn commits_only_on(&self, commit: &str, branch: Option<&str>) -> Option<usize> {
        let but = branch.map(|branch| format!("--exclude={branch}"));
        let mut args = vec!["rev-list", "--count", commit, "--not"];
        // It counts for the next option only.
        args.extend(but.as_deref());
        args.extend(["--branches", "--remotes", "--tags"]);
        self.ask(&args)?.parse().ok()
    }

    /// False at the top of a bare repository.
    pub fn is_inside_work_tree(&self) -> bool {
        self.ask(&["rev-parse", "--is-inside-work-tree"]).as_deref() == Some("true")
    }

    pub fn remotes(&self) -> Vec<String> {
        self.known_remotes().unwrap_or_default()
    }

    /// The same, but `None` if git does not answer
    pub fn known_remotes(&self) -> Option<Vec<String>> {
        let (known, remotes) = self.git.output(&self.args(&["remote"]));
        known.then(|| remotes.lines().map(String::from).collect())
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
    pub fn rebasing(&self) -> Option<Vec<String>> {
        let common = self.ask(&["rev-parse", "--git-common-dir"])?;
        let common = self.dir.join(common);
        let entries = |dir: &Path| fs::read_dir(dir).into_iter().flatten().flatten();
        let mut places = vec![common.clone()];
        places.extend(entries(&common.join("worktrees")).map(|entry| entry.path()));
        let found = places
            .iter()
            .flat_map(|place| entries(place))
            .filter(|entry| entry.file_name().to_string_lossy().starts_with("rebase-"))
            .filter_map(|entry| fs::read_to_string(entry.path().join("head-name")).ok())
            .filter_map(|name| name.trim_end().strip_prefix("refs/heads/").map(Into::into));
        Some(found.collect())
    }

    /// Files that are there although git was told not to look at them (`skip-worktree`, `assume-unchanged`). It does
    /// not say if they have changed. `sparse-checkout` marks files that are not there, and those do not count.
    /// `None` if git does not answer.
    pub fn hidden_files(&self) -> Option<Vec<PathBuf>> {
        let (known, list) = self.git.bytes(&self.args(&["ls-files", "-v", "-z"]));
        let hidden = list.split(|byte| *byte == 0).filter_map(|entry| {
            let (tag, path) = entry.split_at_checked(2)?;
            let path = self.dir.join(OsStr::from_bytes(path));
            let is_hidden = tag[0] == b'S' || tag[0].is_ascii_lowercase();
            (is_hidden && path.symlink_metadata().is_ok()).then_some(path)
        });
        known.then(|| hidden.collect())
    }

    /// Has somebody initialised submodules in this worktree?
    pub fn has_submodules(&self) -> Option<bool> {
        let modules = self.ask(&["rev-parse", "--git-path", "modules"])?;
        match self.dir.join(modules).metadata() {
            Ok(found) => Some(found.is_dir()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(false),
            Err(_) => None,
        }
    }

    /// Uncommitted changes and untracked files, one per line of `git status --porcelain`.
    pub fn status(&self) -> Vec<String> {
        self.hear_status().unwrap_or_default()
    }

    /// The same. Fails if git does, because no lines would mean that there are no changes.
    pub fn hear_status(&self) -> Result<Vec<String>, String> {
        match self.git.output(&self.args(&["status", "--porcelain"])) {
            (true, status) => Ok(status.lines().map(String::from).collect()),
            (false, _) => Err(format!(
                "git status does not answer in {}",
                self.dir.display()
            )),
        }
    }

    /// The branch that is checked out, `None` on a detached HEAD, and how many lines [`Repo::status`] has. Fails if git
    /// does.
    pub fn hear_branch_and_changes(&self) -> Result<(Option<String>, usize), String> {
        // Nobody asks here how far the branch is from its upstream, which can take long.
        let args = ["status", "--porcelain=v2", "--branch", "--no-ahead-behind"];
        let dir = self.dir.display();
        let status = match self.git.answer(&self.args(&args)) {
            (Some(0), status) => status,
            (None, _) => return Err(format!("git does not answer in {dir}")),
            _ => return Err(format!("git status does not answer in {dir}")),
        };
        // # branch.head main
        let (about, changes): (Vec<&str>, Vec<&str>) =
            status.lines().partition(|line| line.starts_with("# "));
        let mut about = about.iter();
        let branch = about.find_map(|line| line.strip_prefix("# branch.head "));
        let branch = branch.filter(|branch| *branch != "(detached)");
        Ok((branch.map(String::from), changes.len()))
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

    /// Is this path ignored? `None` if git cannot tell, for example because it is outside of the repository.
    pub fn is_ignored(&self, path: &Path) -> Option<bool> {
        let mut args = self.args(&["check-ignore", "-q", "--"]);
        args.push(path.into());
        match self.git.answer(&args).0 {
            Some(0) => Some(true),
            Some(1) => Some(false),
            _ => None,
        }
    }

    /// Does git track this file? `None` if it cannot tell, as above.
    pub fn is_tracked(&self, path: &Path) -> Option<bool> {
        let mut args = self.args(&["--literal-pathspecs", "ls-files", "--error-unmatch", "--"]);
        args.push(path.into());
        match self.git.answer(&args).0 {
            Some(0) => Some(true),
            Some(1) => Some(false),
            _ => None,
        }
    }

    /// The files that git tracks, as paths from the top of the working tree, which this directory has to be. Staged
    /// ones count, and a link or a submodule is one entry. Fails if git cannot tell, because no files would mean
    /// something else.
    pub fn tracked(&self) -> Result<Vec<PathBuf>, String> {
        let files = self.paths(&["ls-files", "-z"])?;
        // While a clone is being checked out, and after that has failed, there are files but no index.
        if files.is_empty()
            && self
                .hear(&["rev-parse", "-q", "--verify", "HEAD^{commit}"])?
                .is_some()
        {
            return self.paths(&["ls-tree", "-r", "-z", "--name-only", "HEAD"]);
        }
        Ok(files)
    }

    /// The file that is there while git changes the index, and with it the files of the working tree
    pub fn index_lock(&self) -> Result<Option<PathBuf>, String> {
        let lock = self.hear(&["rev-parse", "--git-path", "index.lock"])?;
        Ok(lock.map(|lock| self.dir.join(lock)))
    }

    /// What git ignores and does not track, as it prints it: from the top of the working tree, which this directory has
    /// to be, and a directory with a slash at its end. One that is ignored as a whole stands for what is in it.
    pub(super) fn ignored(&self) -> Result<Vec<Vec<u8>>, String> {
        self.names(&self.args(&[
            "ls-files",
            "-z",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
        ]))
    }

    /// What git does not track and what matches the patterns in a file, in the same form, also if git does not ignore
    /// it. Git does not look into the `closed` directories. If one of them matches itself, it is there.
    pub(super) fn matching(
        &self,
        patterns: &Path,
        closed: &[&Vec<u8>],
    ) -> Result<Vec<Vec<u8>>, String> {
        let mut args = self.args(&["ls-files", "-z", "--others", "--ignored", "--directory"]);
        let mut from = OsString::from("--exclude-from=");
        from.push(patterns);
        args.extend([from, "--".into(), ":(top)".into()]);
        args.extend(closed.iter().map(|dir| {
            let mut exclusion = b":(exclude,top,glob)".to_vec();
            for byte in dir.iter() {
                if b"*?[\\".contains(byte) {
                    exclusion.push(b'\\');
                }
                exclusion.push(*byte);
            }
            exclusion.extend(b"**");
            OsString::from_vec(exclusion)
        }));
        self.names(&args)
    }

    /// The same for what is in these directories, with these patterns
    pub(super) fn matching_in(
        &self,
        patterns: &[&[u8]],
        dirs: &[&Vec<u8>],
    ) -> Result<Vec<Vec<u8>>, String> {
        let mut args = self.args(&["ls-files", "-z", "--others", "--ignored", "--directory"]);
        args.extend(patterns.iter().map(|pattern| {
            let mut exclude = b"--exclude=".to_vec();
            exclude.extend(*pattern);
            OsString::from_vec(exclude)
        }));
        args.push("--".into());
        args.extend(dirs.iter().map(|dir| exact_path(dir)));
        self.names(&args)
    }

    /// Those of these paths that git would ignore here. They need not exist, but git takes what is not
    /// there for a file.
    pub(super) fn ignores(&self, paths: &[&Path]) -> Vec<PathBuf> {
        let mut input = Vec::new();
        for path in paths {
            // Otherwise a colon at the beginning would mean something.
            input.extend(b"./");
            input.extend(path.as_os_str().as_bytes());
            input.push(0);
        }
        let args = self.args(&["check-ignore", "-z", "--stdin"]);
        let names = self.git.made_of(&args, &input);
        let names = names.split(|byte| *byte == 0);
        let names = names.filter_map(|name| name.strip_prefix(b"./"));
        names.map(|name| OsStr::from_bytes(name).into()).collect()
    }

    /// All files in these directories that git does not track. Another repository in there is one name with a slash at
    /// its end.
    pub(super) fn untracked_in(&self, dirs: &[Vec<u8>]) -> Result<Vec<Vec<u8>>, String> {
        let mut args = self.args(&["ls-files", "-z", "--others", "--"]);
        args.extend(dirs.iter().map(|dir| exact_path(dir)));
        self.names(&args)
    }

    fn paths(&self, args: &[&str]) -> Result<Vec<PathBuf>, String> {
        let files = self.names(&self.args(args))?;
        Ok(files
            .into_iter()
            .map(|file| OsString::from_vec(file).into())
            .collect())
    }

    /// The answer of a command that puts a zero after each name
    fn names(&self, args: &[OsString]) -> Result<Vec<Vec<u8>>, String> {
        let mut git = self.git.clone();
        git.env.extend(ABOUT_PATHS.map(|name| (name.into(), None)));
        let (known, names) = git.bytes(args);
        if !known {
            return Err(git.merged(args).1);
        }
        let names = names.split(|byte| *byte == 0);
        Ok(names
            .filter(|name| !name.is_empty())
            .map(Vec::from)
            .collect())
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
        self.git.told(&self.exact(args)).map_err(|(_, why)| why)
    }

    /// `Ok(None)` outside of a repository, in a bare one, or without git. Compares what git says, so it needs `LC_ALL=C`.
    pub fn lead(&self, reference: &str) -> Result<Option<Lead>, String> {
        let args = self.exact(&[
            "rev-parse",
            "--git-common-dir",
            &format!("{reference}^{{commit}}"),
        ]);
        // If there is no such commit, git repeats the question and fails.
        let (known, answer, why) = match self.git.told(&args) {
            Ok(answer) => (true, answer, String::new()),
            Err((answer, why)) => (false, answer, why),
        };
        let answer = String::from_utf8_lossy(&answer);
        let mut lines = answer.lines();
        let Some(common) = lines.next() else {
            let outside = is_outside(&why) || !self.git.succeeds(&["--version"]);
            return if outside { Ok(None) } else { Err(why) };
        };
        let common = self.dir.join(common);
        let common = common
            .canonicalize()
            .map_err(|error| format!("cannot find {}: {error}", common.display()))?;
        let commit = lines.next().filter(|_| known).map(String::from);
        Ok(Some(Lead { common, commit }))
    }

    /// What has one of these names at the top of a commit. Fails if git cannot tell, because nothing would mean
    /// something else.
    pub fn at_top(&self, commit: &str, names: &[&str]) -> Result<Vec<Entry>, String> {
        let mut args = vec!["ls-tree", "-z", "--full-tree", commit];
        args.extend(names);
        entries(&self.exactly(&args)?)
    }

    /// The actual parents, without history simplification or replacement objects.
    pub fn parents_of(&self, id: &str) -> Result<Vec<String>, String> {
        let bytes = self.exactly(&["cat-file", "commit", id])?;
        bytes
            .split(|b| *b == b'\n')
            .take_while(|line| !line.is_empty())
            .filter_map(|line| line.strip_prefix(b"parent "))
            .map(|id| {
                std::str::from_utf8(id)
                    .ok()
                    .filter(|s| is_full(s))
                    .map(String::from)
                    .ok_or_else(|| "Invalid commit parent".into())
            })
            .collect()
    }

    pub fn unique_base(&self, a: &str, b: &str) -> Result<String, String> {
        let bytes = self.exactly(&["merge-base", "--all", a, b])?;
        std::str::from_utf8(&bytes)
            .ok()
            .map(str::trim_end)
            .filter(|id| is_full(id))
            .map(String::from)
            .ok_or_else(|| "Cannot identify a single merge base".into())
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

/// A commit as git and `gates` name it, with SHA-1 or SHA-256. A short name could never equal the tip of the branch.
pub fn is_full(commit: &str) -> bool {
    let digit = |c: u8| matches!(c, b'0'..=b'9' | b'a'..=b'f');
    matches!(commit.len(), 40 | 64) && commit.bytes().all(digit)
}

/// Does git say that there is no repository? A bare one has no files of its own to look at. Needs `LC_ALL=C`.
pub fn is_outside(why: &str) -> bool {
    let mut outside = ["not a git repository", "cannot use bare repository"].iter();
    outside.any(|words| why.contains(words))
}

/// An argument for a path from the top, in which no character means anything else
fn exact_path(path: &[u8]) -> OsString {
    let mut exact = b":(top,literal)".to_vec();
    exact.extend(path);
    OsString::from_vec(exact)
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
