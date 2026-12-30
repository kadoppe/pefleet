//! Questions to git about the repository in which the extension runs

use std::ffi::{OsStr, OsString};

use crate::answer::End;
use crate::run::{self, Output};
use crate::world::World;

/// How git is asked
pub struct Git {
    set: Vec<(&'static str, OsString)>,
    /// Arguments before those of the question
    before: Vec<OsString>,
}

impl Git {
    /// Never include Git diagnostics or partial output in a privacy check.
    pub fn inspect(&self, args: &[&str]) -> Option<Vec<u8>> {
        let args: Vec<_> = self
            .before
            .iter()
            .cloned()
            .chain(args.iter().map(OsString::from))
            .collect();
        run::quiet_output("git", &args, &self.set, 64 * 1024 * 1024)
    }

    pub fn private_history(world: &World) -> Result<Self, End> {
        let mut git = release_history();
        // Otherwise diff-tree can substitute a worktree file for a missing blob.
        git.set
            .push(("GIT_INDEX_FILE", world.shipped()?.join("no-index").into()));
        git.set.push(("LC_ALL", "C".into()));
        Ok(git)
    }

    /// As a person would ask it
    pub fn plain() -> Self {
        Git {
            set: vec![],
            before: vec![],
        }
    }

    /// About the repository at this path. git must not fetch a commit that is missing in a partial clone, and refs/replace
    /// must not give a commit other parents.
    pub fn of(repo: &str) -> Self {
        let set = vec![
            ("GIT_NO_LAZY_FETCH", "1".into()),
            ("GIT_NO_REPLACE_OBJECTS", "1".into()),
        ];
        let before = vec!["-C".into(), repo.into()];
        Git { set, before }
    }

    /// What the repository says about its own history does not count, because the worker can write that too. This is for
    /// whoever decides in place of a person.
    pub fn unswayed(world: &World) -> Result<Self, End> {
        let set = vec![
            ("LC_ALL", "C".into()),
            ("GIT_NO_REPLACE_OBJECTS", "1".into()),
            // There is no such file with grafts. git would have something to say about an empty one.
            ("GIT_GRAFT_FILE", "/dev/null/none".into()),
            // Nor is there such an index. With that of the worktree, git can read a file from there instead of its own copy.
            ("GIT_INDEX_FILE", world.shipped()?.join("no-index").into()),
        ];
        Ok(Git {
            set,
            before: vec![],
        })
    }

    /// What git answers, whatever its exit code says
    pub fn ask(&self, args: &[impl AsRef<OsStr>]) -> Result<Output, End> {
        let args = args.iter().map(|arg| arg.as_ref().to_owned());
        let args: Vec<OsString> = self.before.iter().cloned().chain(args).collect();
        let said = run::output_of(OsStr::new("git"), &args, &self.set, b"");
        said.map_err(|error| End::Broken(format!("cannot ask git: {error}")))
    }

    /// An optional comparison should not hold up a review.
    pub fn changes_within(
        &self,
        from: &str,
        to: &str,
        limit: std::time::Duration,
    ) -> Option<Vec<u8>> {
        let args = [
            "diff-tree",
            "-r",
            "-M",
            "--raw",
            "--no-abbrev",
            "-z",
            from,
            to,
        ];
        self.answer_within(&args, limit)
    }

    pub fn answer_within(&self, args: &[&str], limit: std::time::Duration) -> Option<Vec<u8>> {
        let args: Vec<_> = self
            .before
            .iter()
            .cloned()
            .chain(args.iter().map(OsString::from))
            .collect();
        let said = run::output_within(OsStr::new("git"), &args, &self.set, limit).ok()?;
        said.succeeded().then_some(said.out)
    }

    /// The ID that git gives these bytes as a file, as `git hash-object --stdin` does
    pub fn hash(&self, input: &[u8]) -> Result<String, End> {
        let args = ["hash-object", "--stdin"].map(OsString::from);
        let args: Vec<OsString> = self.before.iter().cloned().chain(args).collect();
        let said = run::output_of(OsStr::new("git"), &args, &self.set, input);
        let said = said.map_err(|error| End::Broken(format!("cannot ask git: {error}")))?;
        match said.succeeded() {
            true => Ok(line(&said.out)),
            false => Err(failed(&said)),
        }
    }

    /// What git prints. If it fails, so does the extension.
    pub fn read(&self, args: &[impl AsRef<OsStr>]) -> Result<Vec<u8>, End> {
        let said = self.ask(args)?;
        match said.succeeded() {
            true => Ok(said.out),
            false => Err(failed(&said)),
        }
    }

    /// The ID of the commit that this name stands for, if there is one
    pub fn commit(&self, name: &OsStr) -> Result<Option<String>, End> {
        self.id(name, "commit")
    }

    /// The ID of all the files in the commit that this name stands for, if there is one
    pub fn tree(&self, name: &OsStr) -> Result<Option<String>, End> {
        self.id(name, "tree")
    }

    fn id(&self, name: &OsStr, kind: &str) -> Result<Option<String>, End> {
        let mut what = name.to_owned();
        what.push(format!("^{{{kind}}}"));
        let args = ["rev-parse", "-q", "--verify"].map(OsStr::new);
        let said = self.ask(&[&args[..], &[&what]].concat())?;
        Ok(said.succeeded().then(|| line(&said.out)))
    }

    /// Prefer the target's upstream. Another fork can have a branch with the
    /// same name that contains work pushed by the goal itself.
    pub fn branch_tips(&self, branch: &str) -> Result<Vec<String>, End> {
        let local = format!("refs/heads/{branch}");
        let remotes = line(&self.read(&["remote"])?);
        let mut names = vec![local.clone()];
        names.extend(
            remotes
                .lines()
                .map(|r| format!("refs/remotes/{r}/{branch}")),
        );
        let mut args = vec![
            "for-each-ref",
            "--format=%(objectname) %(refname) %(upstream)",
        ];
        args.extend(names.iter().map(String::as_str));
        let refs = line(&self.read(&args)?);
        let mut tips = Vec::new();
        let mut tracking = Vec::new();
        let mut upstream = None;
        for entry in refs.lines() {
            let mut fields = entry.split_ascii_whitespace();
            let (Some(id), Some(name)) = (fields.next(), fields.next()) else {
                return Err(End::Broken("cannot read git for-each-ref".into()));
            };
            if name == local {
                tips.push(id.to_owned());
                upstream = fields.next();
            } else if names.iter().any(|n| n == name) {
                tracking.push((name, id));
            }
        }
        let origin = format!("refs/remotes/origin/{branch}");
        let preferred = upstream.unwrap_or_else(|| match tracking.as_slice() {
            [(only, _)] => only,
            _ => &origin,
        });
        if let Some((_, id)) = tracking.into_iter().find(|(name, _)| *name == preferred) {
            tips.push(id.to_owned());
        }
        Ok(tips)
    }

    /// Which of these commits contains all the others, if any?
    pub fn newest(&self, commits: &[String]) -> Result<Option<String>, End> {
        if let [only] = commits {
            return Ok(Some(only.clone()));
        }
        let mut args = vec!["merge-base", "--independent"];
        args.extend(commits.iter().map(String::as_str));
        let newest = line(&self.read(&args)?);
        Ok(commits.contains(&newest).then_some(newest))
    }

    /// Merge without checking anything out. Keep inherited lines in conflicting
    /// hunks so a resolution can be counted against them. Never diff markers.
    pub fn merged_tree(&self, inherited: &str, incoming: &str) -> Result<String, End> {
        let mut args = vec![
            "merge-tree",
            "--write-tree",
            "--no-messages",
            inherited,
            incoming,
        ];
        let mut result = self.ask(&args)?;
        if result.code == Some(1) {
            args.insert(3, "-Xours");
            result = self.ask(&args)?;
        }
        let id = line(&result.out);
        if !result.succeeded()
            || !matches!(id.len(), 40 | 64)
            || !id.bytes().all(|b| b.is_ascii_hexdigit())
            || self.tree(OsStr::new(&id))?.as_deref() != Some(&id)
        {
            return Err(End::Broken(format!(
                "git merge-tree could not combine {inherited} and {incoming}. Check Git support for --write-tree and, for conflicts, -Xours, and check for unresolved conflicts."
            )));
        }
        Ok(id)
    }

    /// Does the history of `later` contain `earlier`?
    pub fn is_ancestor(&self, earlier: &str, later: &str) -> Result<bool, End> {
        let said = self.ask(&["merge-base", "--is-ancestor", earlier, later])?;
        match said.code {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(failed(&said)),
        }
    }

    /// The commit at which the histories of the two have parted, if they have one in common
    pub fn fork(&self, one: &str, other: &str) -> Result<Option<String>, End> {
        let said = self.ask(&["merge-base", one, other])?;
        match said.code {
            Some(0) => Ok(Some(line(&said.out))),
            Some(1) => Ok(None),
            _ => Err(failed(&said)),
        }
    }
}

/// The full name of a local branch, which cannot be taken for a tag or anything else
pub fn local(branch: &OsStr) -> OsString {
    let mut name = OsString::from("refs/heads/");
    name.push(branch);
    name
}

/// What git has printed, if that is an ID or a number, and so a text
pub fn line(out: &[u8]) -> String {
    String::from_utf8_lossy(out).trim_end().into()
}

/// The last words of git are the reason.
fn failed(said: &Output) -> End {
    End::Broken(format!("git has failed: {}", said.err.trim_end()))
}

/// Inspect only objects already here. Ignore the working tree, grafts and replacement refs.
pub fn release_history() -> Git {
    let mut git = Git::of(".");
    git.set.push(("GIT_GRAFT_FILE", "/dev/null/none".into()));
    git.before
        .extend(["-c".into(), "core.commitGraph=false".into()]);
    git
}

impl Git {
    /// Did this integration land on the release line, with its changes still intact?
    /// Compare complete paths, including modes, additions and deletions. A later edit
    /// to any one of them leaves too little evidence for a public announcement.
    pub fn retained(&self, landed: &str, tag: &str) -> Result<bool, End> {
        use std::collections::HashSet;
        let parent = format!("{landed}^1");
        let range = format!("{parent}..{tag}");
        let chain = self.read(&["rev-list", "--first-parent", &range])?;
        if !chain.split(|b| *b == b'\n').any(|s| s == landed.as_bytes()) {
            return Ok(false);
        }
        let messages = self.read(&[
            "log",
            "--format=%B",
            "--no-show-signature",
            &format!("{landed}..{tag}"),
        ])?;
        if String::from_utf8_lossy(&messages).lines().any(|line| {
            line.trim()
                .starts_with(&format!("This reverts commit {landed}"))
        }) {
            return Ok(false);
        }
        let changed = |a: &str, b: &str| {
            self.read(&[
                "diff",
                "--no-relative",
                "--no-ext-diff",
                "--no-textconv",
                "--no-renames",
                "--ignore-submodules=none",
                "--name-only",
                "-z",
                a,
                b,
                "--",
            ])
        };
        let before = changed(&parent, landed)?;
        let after = changed(landed, tag)?;
        let later: HashSet<_> = after.split(|b| *b == 0).collect();
        let mut found = false;
        for path in before.split(|b| *b == 0) {
            if path.is_empty() || path == b"CHANGELOG.md" || path.starts_with(b"changelog.d/") {
                continue;
            }
            if later.contains(path) {
                return Ok(false);
            }
            found = true;
        }
        Ok(found)
    }
}

/// Landing uses the real index, even when the gate opened without a person.
/// Its Git diagnostics go straight to the caller except on the two writes.
pub struct Landing(Vec<(&'static str, OsString)>);

impl Landing {
    pub fn new(unattended: bool) -> Self {
        let mut set = vec![("LC_ALL", "C".into())];
        if unattended {
            set.push(("GIT_NO_REPLACE_OBJECTS", "1".into()));
        }
        Self(set)
    }

    pub fn quiet(&self, args: &[&OsStr]) -> Result<Output, End> {
        run::output_of(OsStr::new("git"), args, &self.0, b"")
            .map_err(|e| End::Broken(e.to_string()))
    }

    pub fn ask(&self, args: &[&OsStr]) -> Result<Output, End> {
        let mut out = Vec::new();
        let (status, _) = run::stream(OsStr::new("git"), args, &self.0, |input| {
            input.read_to_end(&mut out)
        })
        .map_err(|e| End::Broken(e.to_string()))?;
        Ok(Output {
            code: status.code(),
            out,
            err: String::new(),
            has_read_all: true,
        })
    }

    pub fn stream<T>(
        &self,
        args: &[&OsStr],
        read: impl FnOnce(&mut dyn std::io::Read) -> std::io::Result<T>,
    ) -> Result<T, End> {
        let (status, value) = run::stream(OsStr::new("git"), args, &self.0, read)
            .map_err(|e| End::Broken(e.to_string()))?;
        if !status.success() {
            return Err(End::No);
        }
        Ok(value)
    }

    pub fn change(&self, args: &[&OsStr], action: Option<OsString>) -> Result<Output, End> {
        let mut set = self.0.clone();
        if let Some(action) = action {
            set.push(("GIT_REFLOG_ACTION", action));
        }
        run::output_together(OsStr::new("git"), args, &[], &set)
            .map_err(|e| End::Broken(e.to_string()))
    }

    pub fn read(&self, args: &[&OsStr]) -> Result<Vec<u8>, End> {
        let output = self.ask(args)?;
        if !output.succeeded() {
            return Err(End::No);
        }
        Ok(output.out)
    }

    pub fn commit(&self, name: &OsStr) -> Result<Option<String>, End> {
        let mut rev = name.to_owned();
        rev.push("^{commit}");
        let out = self.ask(&[
            OsStr::new("rev-parse"),
            OsStr::new("-q"),
            OsStr::new("--verify"),
            &rev,
        ])?;
        Ok(out.succeeded().then(|| line(&out.out)))
    }

    pub fn contains(&self, tip: &str, ancestor: &str) -> Result<bool, End> {
        let args = ["merge-base", "--is-ancestor", ancestor, tip].map(OsStr::new);
        match self.ask(&args)?.code {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(End::No),
        }
    }
}
