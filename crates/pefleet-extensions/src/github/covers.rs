//! Helper: does what somebody has said about the commit A still hold for the later commit H, whose base is now at T? Yes, if
//! H has nothing but the base on top, and differs from a plain merge only in files with conflicts. Otherwise, and whenever
//! git cannot tell, no. So somebody may be asked once too often, and never too seldom.

use std::ffi::OsString;

use crate::answer::{Answer, End};
use crate::git::{Git, line};
use crate::world::World;

/// `github/covers A H T`, with whole commits, in the repository: 0 for yes, and 1 for no
pub fn run(world: &World) -> Result<Answer, End> {
    let args = world.args();
    let [said, head, tip] = &args[..] else {
        return Err(End::Broken("usage: covers A H T".into()));
    };
    let text = |arg: &OsString| arg.to_str().map(String::from);
    let (Some(said), Some(head), Some(tip)) = (text(said), text(head), text(tip)) else {
        return Err(End::No);
    };
    match covers(&said, &head, &tip) {
        true => Ok(Answer::Fine),
        false => Err(End::No),
    }
}

/// Does what was said about `said` still hold for `head`, whose base is at `tip` now?
pub fn covers(said: &str, head: &str, tip: &str) -> bool {
    if ![said, head, tip].iter().all(|commit| is_commit(commit)) {
        return false;
    }
    if said == head {
        return true;
    }
    holds(&Git::of("."), said, head, tip).unwrap_or(false)
}

/// `None` where git cannot tell
fn holds(git: &Git, said: &str, head: &str, tip: &str) -> Option<bool> {
    if !git.is_ancestor(said, head).ok()? {
        return Some(false);
    }
    let base = git.fork(head, tip).ok()??;
    let args = [
        "merge-tree",
        "--write-tree",
        "--name-only",
        "--no-messages",
        said,
        &base,
    ];
    let merged = git.ask(&args).ok()?;
    if !matches!(merged.code, Some(0 | 1)) {
        return None;
    }
    // The tree comes first, and then the files with conflicts, if there are some.
    let merged = trimmed(&merged.out);
    let end = merged.iter().position(|byte| *byte == b'\n');
    let (tree, conflicts) = match end {
        Some(end) => (&merged[..end], &merged[end + 1..]),
        None => (merged, &b""[..]),
    };
    let is_tree = (40..=64).contains(&tree.len()) && tree.iter().all(|byte| is_hex(*byte));
    if !is_tree {
        return None;
    }
    let tree = line(tree);
    let args = [
        "diff",
        "--name-only",
        "--no-renames",
        "--ignore-submodules=none",
        &tree,
        head,
        "--",
    ];
    let differ = git.read(&args).ok()?;
    let differ = trimmed(&differ);
    if differ.is_empty() {
        return Some(true);
    }
    if conflicts.is_empty() {
        return None;
    }
    // A file is in the list of git only once, and its name is written in the same way in both.
    let conflicts: Vec<&[u8]> = conflicts.split(|byte| *byte == b'\n').collect();
    let mut files = differ.split(|byte| *byte == b'\n');
    Some(files.all(|file| conflicts.contains(&file)))
}

/// What the shell keeps of an output: all but the line ends at its end
fn trimmed(out: &[u8]) -> &[u8] {
    let end = out
        .iter()
        .rposition(|byte| *byte != b'\n')
        .map_or(0, |at| at + 1);
    &out[..end]
}

fn is_hex(byte: u8) -> bool {
    matches!(byte, b'0'..=b'9' | b'a'..=b'f')
}

/// A whole ID of a commit, in small letters
pub fn is_commit(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(is_hex)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whole_commits_are_compared() {
        assert!(is_commit(&"a".repeat(40)));
        assert!(is_commit(&"0".repeat(64)));
        for wrong in [
            "",
            "main",
            &"A".repeat(40),
            &"a".repeat(41),
            &format!("{}\n", "a".repeat(40)),
        ] {
            assert!(!is_commit(wrong), "{wrong}");
            assert!(!covers(wrong, wrong, &"a".repeat(40)), "{wrong}");
        }
    }
}
