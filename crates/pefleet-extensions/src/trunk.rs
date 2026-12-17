//! Check: the branch of the goal contains the branch it is meant for, the trunk. That one can move at any time.

use crate::answer::{Answer, End};
use crate::git::{self, Git};
use crate::world::World;

/// This check is apart from `trunk/land` so that merging the trunk once more does not use up the fix for other problems.
pub fn merged(world: &World) -> Result<Answer, End> {
    let person = |why: String| End::Person(why.into());
    let (Some(_), Some(branch)) = (world.worktree(), world.own_branch()) else {
        return Err(person("Only a goal with a worktree can land.".into()));
    };
    let Some(target) = world.target() else {
        return Err(person("The goal has no branch to land on. Stop the daemon, set \"target\" of the goal in queue.json, start the daemon, and use continue.".into()));
    };
    let git = Git::plain();
    let work = git.commit(&git::local(&branch))?;
    let work = work.ok_or_else(|| End::Broken(format!("cannot read {}", branch.display())))?;
    let trunk = git.commit(&git::local(&target))?;
    let target = target.display();
    let no_trunk =
        || format!("There is no local branch {target} to land on. Create it, then use accept.");
    let trunk = trunk.ok_or_else(|| person(no_trunk()))?;

    // Either it is still to land, or it has landed and this is asked once more.
    if git.is_ancestor(&trunk, &work)? || git.is_ancestor(&work, &trunk)? {
        return Ok(Answer::Fine);
    }
    Ok(Answer::Fix(format!(
        "Your branch does not contain the latest commits of {target}. It may have moved while you worked. Merge refs/heads/{target} into your branch, and follow the request for this step from there: if that changes any file, run all tests again and record the commit."
    )))
}
