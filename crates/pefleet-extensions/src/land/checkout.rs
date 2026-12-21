//! Moving the ref alone would make the old files look like edits that undo the landing.
use super::{Land, lines, some, trim};
use crate::answer::{Answer, End};
use crate::git;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

impl Land {
    /// Only the main checkout can be updated. A linked worktree may belong to a different goal.
    fn find(&self) -> Result<Option<PathBuf>, End> {
        let list = self.git.read(args!["worktree", "list", "--porcelain"])?;
        let ignore = trim(
            &self
                .git
                .ask(args!["config", "--type=bool", "core.ignorecase"])?
                .out,
        ) == b"true";
        let mut first = None;
        let mut place = Path::new("");
        let mut here = None;
        for line in lines(&list) {
            if let Some(path) = line.strip_prefix(b"worktree ") {
                place = Path::new(OsStr::from_bytes(path));
                first.get_or_insert(place);
            }
            if let Some(name) = line.strip_prefix(b"branch refs/heads/") {
                let target = &self.target;
                if name != target.as_bytes() {
                    if ignore && name.eq_ignore_ascii_case(target.as_bytes()) {
                        return Err(End::Person(message!(
                            "The branch to land on is called ",
                            target,
                            ", but ",
                            place,
                            " has it checked out as ",
                            OsStr::from_bytes(name),
                            ". Switch that to the right spelling, then use accept."
                        )));
                    }
                    continue;
                }
                if first != Some(place) {
                    return Err(End::Person(message!(
                        target,
                        " is checked out in the worktree ",
                        place,
                        ". Switch that to another branch, then use accept."
                    )));
                }
                here = Some(place.to_owned());
            }
        }
        Ok(here)
    }

    /// A rebase or bisect can detach HEAD, hiding the branch from worktree list.
    fn detached(&self) -> Result<(), End> {
        let common = self.git.read(args![
            "rev-parse",
            "--path-format=absolute",
            "--git-common-dir"
        ])?;
        let common = Path::new(OsStr::from_bytes(trim(&common)));
        let mut dirs = Vec::new();
        if let Ok(entries) = fs::read_dir(common.join("worktrees")) {
            for entry in entries {
                let entry = entry.map_err(|e| End::Broken(e.to_string()))?;
                if !entry.file_name().as_bytes().starts_with(b".") {
                    dirs.push(entry.path());
                }
            }
            dirs.sort();
        }
        let reference = git::local(&self.target);
        for dir in std::iter::once(common).chain(dirs.iter().map(PathBuf::as_path)) {
            let has = |name: &str, value: &OsStr| {
                fs::read(dir.join(name))
                    .is_ok_and(|bytes| lines(&bytes).any(|line| line == value.as_bytes()))
            };
            if [
                "rebase-merge/head-name",
                "rebase-merge/update-refs",
                "rebase-apply/head-name",
            ]
            .iter()
            .any(|name| has(name, &reference))
                || has("BISECT_START", &self.target)
            {
                return Err(End::Person(message!(
                    "A rebase or bisect of ",
                    &self.target,
                    " is under way (see ",
                    dir,
                    "). End it, then use accept."
                )));
            }
        }
        Ok(())
    }

    pub(super) fn land(&self, conflicts: &[u8]) -> Result<Answer, End> {
        let here = self.find()?;
        self.detached()?;
        let mut result = message!(
            &self.target,
            format!(" moved from {:.12} to {:.12}", self.trunk, self.work)
        );
        if !conflicts.is_empty() {
            result.extend(message!(
                ". Conflicts were resolved in ",
                some(&lines(conflicts).collect::<Vec<_>>())
            ));
        }
        let action = OsString::from_vec(message!("pefleet: land ", &self.goal));
        match here {
            None => self.move_ref(action, result),
            Some(path) => self.merge(&path, action, result),
        }
    }

    fn move_ref(&self, action: OsString, result: Vec<u8>) -> Result<Answer, End> {
        let reference = git::local(&self.target);
        let out = self.git.change(
            args![
                "-c",
                "core.hooksPath=/dev/null",
                "update-ref",
                "-m",
                action,
                reference,
                self.work,
                self.trunk
            ],
            None,
        )?;
        if !out.succeeded() {
            if self.git.commit(&reference)?.as_ref() != Some(&self.trunk) {
                return Ok(self.moved());
            }
            return Err(End::Person(message!(
                "git cannot move ",
                &self.target,
                ": ",
                OsStr::from_bytes(trim(&out.out))
            )));
        }
        if let Some(path) = self.find()? {
            return Err(End::Person(message!(
                OsStr::from_bytes(&result),
                ", but somebody checked it out in ",
                path,
                " at the same moment. The files there may be older than the branch. Compare them with git status, then use accept."
            )));
        }
        Ok(Answer::Says(result))
    }

    fn merge(&self, here: &Path, action: OsString, result: Vec<u8>) -> Result<Answer, End> {
        let target = &self.target;
        if trim(
            &self
                .git
                .quiet(args!["-C", here, "rev-parse", "--is-inside-work-tree"])?
                .out,
        ) != b"true"
        {
            return Err(End::Person(message!(
                target,
                " is checked out, but git does not say where its files are (only ",
                here,
                "). Switch to another branch there, then use accept."
            )));
        }
        let own = self
            .git
            .read(args!["-C", here, "rev-parse", "--absolute-git-dir"])?;
        let own = Path::new(OsStr::from_bytes(trim(&own)));
        for name in [
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "BISECT_START",
            "rebase-merge",
            "rebase-apply",
            "sequencer",
        ] {
            if own.join(name).exists() {
                return Err(End::Person(message!(
                    target,
                    " is checked out in ",
                    here,
                    ", and git is in the middle of something there (",
                    name,
                    "). End it, then use accept."
                )));
            }
        }
        let busy = || {
            let lock = own.join("index.lock");
            if lock.exists() {
                return Some(Answer::LaterBytes(message!(
                    "another git command is at work in ",
                    here,
                    ". If there is none, remove ",
                    lock
                )));
            }
            None
        };
        if let Some(answer) = busy() {
            return Ok(answer);
        }
        let reference = git::local(target);
        let out = self.git.change(
            args![
                "-C",
                here,
                "-c",
                "core.hooksPath=/dev/null",
                "merge",
                "--ff-only",
                "--no-squash",
                "--no-autostash",
                "--no-overwrite-ignore",
                self.work
            ],
            Some(action),
        )?;
        if !out.succeeded() {
            if self.git.commit(&reference)?.as_ref() != Some(&self.trunk) {
                return Ok(self.moved());
            }
            if let Some(answer) = busy() {
                return Ok(answer);
            }
            return Err(End::Person(message!(
                "git cannot update the files in ",
                here,
                ", where ",
                target,
                " is checked out. Move or stash what is in the way, then use accept. If you commit it to ",
                target,
                ", use continue. ",
                OsStr::from_bytes(trim(&out.out))
            )));
        }
        let head = self
            .git
            .ask(args!["-C", here, "symbolic-ref", "-q", "HEAD"])?;
        if !head.succeeded()
            || trim(&head.out) != reference.as_bytes()
            || self.git.commit(&reference)?.as_ref() != Some(&self.work)
        {
            return Err(End::Person(message!(
                "Somebody switched branches in ",
                here,
                " or moved ",
                target,
                " at the same moment, so the work of this goal may be on another branch now. Look at git status and git reflog there. ",
                target,
                " was at ",
                &self.trunk,
                ", and the work is ",
                &self.work,
                "."
            )));
        }
        Ok(Answer::Says(result))
    }
}
