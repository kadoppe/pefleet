//! Fast-forward a local trunk only to the tested work that was reviewed.

use crate::answer::{Answer, End};
use crate::git::{self, Landing};
use crate::state::LandingFiles;
use crate::world::World;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};

// Git arguments and messages can contain arbitrary path bytes.
macro_rules! args {
    ($($arg:expr),+ $(,)?)=>{ &[$(OsStr::new(&$arg)),+] };
}
macro_rules! message {
    ($($part:expr),+ $(,)?)=>{{
        let mut text=OsString::new();
        $(text.push($part);)+
        text.into_vec()
    }};
}

mod checkout;
mod conflicts;
mod history;

struct Land {
    git: Landing,
    files: LandingFiles,
    target: OsString,
    work: String,
    trunk: String,
    goal: OsString,
}

fn trim(mut bytes: &[u8]) -> &[u8] {
    while let Some(rest) = bytes.strip_suffix(b"\n") {
        bytes = rest;
    }
    bytes
}

fn lines(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes.split(|b| *b == b'\n').filter(|line| !line.is_empty())
}

fn some(items: &[&[u8]]) -> OsString {
    let mut list = items[..items.len().min(5)].join(&b", "[..]);
    if items.len() > 5 {
        list.extend(format!(" and {} more", items.len() - 5).bytes());
    }
    OsString::from_vec(list)
}

#[derive(Default)]
struct Look {
    message: Vec<u8>,
    reason: Option<&'static str>,
}

pub fn run(world: &World) -> Result<Answer, End> {
    let files = LandingFiles(world.state()?);
    let (Some(_), Some(branch)) = (world.worktree(), world.own_branch()) else {
        return Err(End::Person(
            b"Only a goal with a worktree can land.".to_vec(),
        ));
    };
    let target = world
        .target()
        .ok_or_else(|| End::Person(b"The goal has no branch to land on.".to_vec()))?;
    if target == branch {
        return Err(End::Person(message!(
            "The goal works on ",
            target,
            " itself, so there is nothing to land."
        )));
    }
    let reference = git::local(&target);
    let alias = Landing::new(false).ask(args!["symbolic-ref", "-q", reference])?;
    if alias.succeeded() {
        let name = trim(&alias.out);
        let real = OsStr::from_bytes(name.strip_prefix(b"refs/heads/").unwrap_or(name));
        return Err(End::Person(message!(
            target,
            " is only another name for ",
            real,
            ". Stop the daemon, set \"target\" of the goal in queue.json to that, start the daemon, and use accept."
        )));
    }
    let git = Landing::new(world.unattended());
    // From here on, branch names are never used to choose what to land.
    let work = git
        .commit(&git::local(&branch))?
        .ok_or_else(|| End::Broken(format!("cannot read {}", branch.display())))?;
    let Some(trunk) = git.commit(&reference)? else {
        return Err(End::Person(message!(
            "There is no local branch ",
            target,
            " to land on."
        )));
    };
    if git.contains(&trunk, &work)? {
        return Ok(Answer::Says(message!(target, " already contains the work")));
    }
    let land = Land {
        git,
        files,
        target,
        work,
        trunk,
        goal: world.goal().unwrap_or_default(),
    };
    if !land.git.contains(&land.work, &land.trunk)? {
        return Ok(land.moved());
    }
    if !land.tested()? {
        return Ok(Answer::FixBytes(message!(
            "There is no record that all tests passed on your last commit. Clear the old record and capture the clean branch tip before running all required checks. Respect retry limits and ask if blocked. Only after all pass, verify HEAD and the clean branch still match that commit, update the suite report and write the captured ID alone to \"",
            land.files.0.join("tested"),
            "\""
        )));
    }
    let mut look = Look::default();
    let conflicts = land.review(world, &mut look)?;
    land.history(world, look)?;
    world.may_change();
    land.land(&conflicts)
}

impl Land {
    fn moved(&self) -> Answer {
        Answer::FixBytes(message!(
            &self.target,
            " has moved. Merge refs/heads/",
            &self.target,
            " into your branch, and follow the request for this step from there."
        ))
    }

    fn tested(&self) -> Result<bool, End> {
        let Some(id) = self.files.tested() else {
            return Ok(false);
        };
        // A tree or tag can also resolve to the right tree, but names no tested commit directly.
        let commit = self.git.quiet(args![
            "rev-parse",
            "-q",
            "--verify",
            format!("{id}^{{commit}}")
        ])?;
        if !commit.succeeded() || trim(&commit.out) != id.as_bytes() {
            return Ok(false);
        }
        let tested = self.git.ask(args![
            "rev-parse",
            "-q",
            "--verify",
            format!("{id}^{{tree}}")
        ])?;
        let work = self
            .git
            .read(args!["rev-parse", format!("{}^{{tree}}", self.work)])?;
        Ok(tested.succeeded() && !work.is_empty() && tested.out == work)
    }

    fn diff(&self, from: &str) -> Result<std::path::PathBuf, End> {
        let (path, mut file) = self.files.diff()?;
        self.git.stream(
            args![
                "diff",
                "--no-ext-diff",
                "--ignore-submodules=none",
                from,
                self.work,
                "--"
            ],
            |input| std::io::copy(input, &mut file),
        )?;
        Ok(path)
    }

    /// Repeat the merge independently. Only paths that Git could not merge
    /// are left to the worker, and even those need proof after an automatic gate.
    fn review(&self, world: &World, look: &mut Look) -> Result<Vec<u8>, End> {
        let approved = self.git.commit(&world.step_commit().unwrap_or_default())?;
        let mut expected = self.trunk.clone();
        let mut conflicts = Vec::new();
        let mut known = None;
        if let Some(id) = approved
            && self.git.contains(&self.work, &id)?
        {
            let merged = self.git.ask(args![
                "-c",
                "core.quotePath=false",
                "merge-tree",
                "--write-tree",
                "--name-only",
                "--no-messages",
                id,
                self.trunk
            ])?;
            let mut parts = trim(&merged.out).splitn(2, |b| *b == b'\n');
            let tree = parts.next().unwrap_or_default();
            if !matches!(merged.code, Some(0 | 1)) || tree.is_empty() {
                return Err(End::Broken(format!(
                    "cannot merge the approved commit and {} once more (this needs git 2.38)",
                    self.target.display()
                )));
            }
            expected = String::from_utf8(tree.to_vec()).map_err(|_| End::No)?;
            conflicts = parts.next().unwrap_or_default().to_vec();
            known = Some(id);
        }
        let changed = self.git.read(args![
            "-c",
            "core.quotePath=false",
            "diff",
            "--name-only",
            "--no-renames",
            "--ignore-submodules=none",
            expected,
            self.work,
            "--"
        ])?;
        let names: std::collections::HashSet<_> = lines(&conflicts).collect();
        let others: Vec<_> = lines(&changed)
            .filter(|file| !names.contains(file))
            .collect();
        if !others.is_empty() {
            let path = self.diff(&expected)?;
            if known.is_some() {
                look.reason = Some("changes_after_approval");
                look.message.extend(message!(
                    " After the approval, the worker changed more than the conflicts: ",
                    some(&others),
                    ". See ",
                    path,
                    "."
                ));
            } else {
                look.reason = Some("approval_unknown");
                look.message.extend(message!(
                    " It is not known which commit was approved. See ",
                    path,
                    " for all that would land."
                ));
            }
        }
        if world.unattended()
            && !conflicts.is_empty()
            && let Some(id) = known
        {
            let fresh = self.unproven(&id, &conflicts)?;
            if !fresh.is_empty() {
                let path = self.diff(&self.trunk)?;
                look.reason.get_or_insert("conflict_resolution_unproven");
                look.message.extend(message!(" Nobody has looked at this work, and the worker resolved conflicts in another way than by keeping what both sides did: ",some(&fresh),". See ",path," for all that would land."));
            }
        }
        Ok(conflicts)
    }
}
