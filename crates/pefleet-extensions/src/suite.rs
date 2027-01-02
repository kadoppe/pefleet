//! Check: all tests have passed on what the goal has now.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;

use crate::answer::{Answer, End};
use crate::git::{self, Git};
use crate::world::World;

/// Whoever runs the tests writes the commit to the file `tested`. The files are compared and not the commits, so a merge
/// that changes nothing needs no new run.
pub fn ran(world: &World) -> Result<Answer, End> {
    let branch = match world.own_branch() {
        Some(branch) => git::local(&branch),
        None => "HEAD".into(),
    };
    let git = Git::plain();
    let Some(now) = git.tree(&branch)? else {
        let branch = branch.display();
        return Err(End::Broken(format!("cannot read {branch}")));
    };
    let file = world.state()?.join("tested");
    // A file that nobody can read is no record either.
    let text = fs::read(&file).unwrap_or_default();
    if let Some(tested) = commit_in(&text)
        && git.commit(tested)?.as_deref().map(OsStr::new) == Some(tested)
        && (!world.checking_repair()
            || git.commit(&branch)?.as_deref().map(OsStr::new) == Some(tested))
        && git.tree(tested)? == Some(now)
    {
        return Ok(Answer::Fine);
    }
    Ok(Answer::Fix(format!(
        "There is no record that all tests passed on your last commit. Clear the old record and capture the clean branch tip before running all required checks. Respect retry limits and ask if blocked. Only after all pass, verify HEAD and the clean branch still match that commit, update the suite report and write the captured ID alone to \"{}\"",
        file.display()
    )))
}

/// The commit that a file names, with its whole ID and nothing beside it. Anything else could lead to a commit that nobody
/// has tested, such as `HEAD`.
fn commit_in(text: &[u8]) -> Option<&OsStr> {
    let ends = text.iter().rev().take_while(|byte| **byte == b'\n').count();
    let id = &text[..text.len() - ends];
    let is_digit = |byte: &u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    let is_id = (40..=64).contains(&id.len()) && id.iter().all(is_digit);
    is_id.then(|| OsStr::from_bytes(id))
}
