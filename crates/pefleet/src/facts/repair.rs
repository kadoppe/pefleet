//! Observe a worker's bounded report and the clean integrated revision outside the queue lock.
use super::{Goal, Path, Repo, Settings, files, fs};
use pefleet_kernel::event::{RepairFacts, RepairReport};
use std::io::{ErrorKind, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

fn report(dir: &Path) -> Option<RepairReport> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join("repair.json"))
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.nlink() != 1 {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(4097).read_to_end(&mut bytes).ok()?;
    if bytes.len() > 4096 {
        return None;
    }
    // Serde also accepts positional arrays for structs. Require field names.
    if bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

pub(super) fn observe(settings: &Settings, goal: &Goal) -> Option<RepairFacts> {
    let repo = Repo {
        git: &settings.git_for_questions(),
        dir: Path::new(goal.text("worktree")?),
    };
    let branch = goal.text("branch")?;
    let head = repo.branch_tip(branch)?;
    let clean = || {
        Some(
            repo.current_branch()? == branch
                && repo.commit("HEAD")? == head
                && repo.branch_tip(branch)? == head
                && repo.changes()? == 0,
        )
    };
    if !clean()? {
        return None;
    }
    let mut facts = RepairFacts {
        tree: repo.settled_tree(&head)?,
        head: head.clone(),
        ..Default::default()
    };
    if let Some((_, file, approved)) = goal.repair_request() {
        let dir = files::goal_state_path(settings, goal.id()).ok()?;
        if !dir.parent()?.symlink_metadata().ok()?.is_dir()
            || !dir.symlink_metadata().ok()?.is_dir()
            || !crate::drivers::git::is_full(approved)
        {
            return None;
        }
        facts.report = report(&dir);
        let cleared = || match dir.join(file).symlink_metadata() {
            Ok(meta) => meta.is_file() && meta.nlink() == 1 && meta.len() == 0,
            Err(err) => err.kind() == ErrorKind::NotFound,
        };
        facts.cleared = cleared();
        facts.target = repo.branch_tip(goal.text("target")?)?;
        facts.integrated = repo.contains(&facts.head, approved)?
            && repo.contains(&facts.head, &facts.target)?
            && !repo.contains(&facts.target, approved)?;
        facts.commands = super::verified_commands(settings, goal);
        facts.declaration = super::screen(settings, goal);
        facts.worker = Some(super::state(super::presence(settings, goal)));
        // Terminal and process probes can take time. Reject changed observations.
        facts.integrated &=
            repo.branch_tip(goal.text("target")?)? == facts.target && report(&dir) == facts.report;
        facts.cleared &= cleared();
    }
    (clean()? && repo.settled_tree(&head)? == facts.tree).then_some(facts)
}
