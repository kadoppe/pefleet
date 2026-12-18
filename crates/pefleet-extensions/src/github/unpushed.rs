//! Watcher: has the branch of the goal commits that none of its pull requests has? It compares with the heads in
//! `prs.json` and with the remote branches that git knows here. It asks GitHub nothing and fetches nothing.
//!
//! It never asks the worker to push, because the rules of the goal may forbid that. It tells a person instead.

use std::collections::HashSet;
use std::ffi::OsStr;

use crate::answer::{Answer, End};
use crate::git::{self, Git};
use crate::state::{self, PullRequest};
use crate::world::World;

pub fn run(world: &World) -> Result<Answer, End> {
    let Some(goal) = world.own_branch().filter(|branch| !branch.is_empty()) else {
        return Ok(Answer::Fine);
    };
    let goal = goal.to_string_lossy().into_owned();
    // Neither GitHub nor a promisor remote is asked for a commit that is missing here.
    let git = Git::of(".");
    if git.commit(&git::local(OsStr::new(&goal)))?.is_none() {
        return Ok(Answer::Fine);
    }
    let pulls = state::pull_requests(world)?.unwrap_or_default();
    let pulls: Vec<&PullRequest> = pulls
        .iter()
        .map(|pull| &pull.0)
        .filter(|pull| counts(pull))
        .collect();
    if pulls.is_empty() {
        return Ok(Answer::Fine);
    }
    let remotes = git.read(&["remote"])?;
    let remotes: Vec<String> = git::line(&remotes).lines().map(String::from).collect();

    let mut heads = Vec::new();
    for pull in &pulls {
        if let Some(commit) = pull.commit.as_deref()
            && let Some(commit) = git.commit(OsStr::new(commit))?
        {
            heads.push(commit);
        }
        for remote in &remotes {
            let there = format!("refs/remotes/{remote}/{}", pull.branch);
            heads.extend(git.commit(OsStr::new(&there))?);
        }
    }
    heads.sort();
    heads.dedup();
    if heads.is_empty() {
        return Err(End::Later(
            "git knows none of the commits of the pull requests here".into(),
        ));
    }

    // The branch of the goal first, then the local branches of its pull requests
    let mut sources = vec![goal.clone()];
    for pull in &pulls {
        let name = pull.branch.clone();
        let is_there = git.commit(&git::local(OsStr::new(&name)))?.is_some();
        if is_there && !sources.contains(&name) {
            sources.push(name);
        }
    }
    let refs: Vec<String> = sources
        .iter()
        .map(|name| format!("refs/heads/{name}"))
        .collect();

    let mut all_in = true;
    for source in &refs {
        if !on_some(&git, source, &heads)? {
            all_in = false;
            break;
        }
    }
    if all_in {
        return Ok(Answer::Fine);
    }

    let mut floor = floor(world, &git, &remotes)?;
    if floor.is_empty() {
        floor.extend(git.fork(&refs[0], &heads[0])?);
    }
    let mut not: Vec<String> = heads
        .iter()
        .chain(&floor)
        .map(|it| format!("^{it}"))
        .collect();
    // The heads are looked at back to where the goal began. Once its pull requests are merged, the target has their
    // commits, and the floor would hide the states in which a segment had the files of the goal.
    let start = match world.start().filter(|start| !start.is_empty()) {
        Some(start) => git.commit(&start)?,
        None => None,
    };
    let start = match start {
        Some(start) => Some(start),
        None => git.fork(&refs[0], &heads[0])?,
    };
    if let Some(covered) = covered(&git, &refs[0], &heads, start.as_deref(), &floor)? {
        not.push(format!("^{covered}"));
    }

    let count = |from: &[String]| -> Result<usize, End> {
        let mut args = vec!["rev-list".to_string(), "--count".into()];
        args.extend(from.iter().cloned());
        args.extend(not.iter().cloned());
        args.push("--".into());
        let said = git.read(&args)?;
        git::line(&said)
            .parse()
            .map_err(|_| End::Broken("git rev-list --count gave no number".into()))
    };
    let total = count(&refs)?;
    if total == 0 {
        return Ok(Answer::Fine);
    }
    let mut each = Vec::new();
    for (name, source) in sources.iter().zip(&refs) {
        let n = count(std::slice::from_ref(source))?;
        if n > 0 {
            each.push((name.as_str(), n));
        }
    }

    // pefleet puts all of it into NOTE on one line, so it stays short.
    let text = format!("{}. pefleet has pushed nothing.", first_line(total, &each));
    Err(End::Person(text.into_bytes()))
}

/// Does a pull request count? One that was closed without a merge has nothing of the goal on it.
fn counts(pull: &PullRequest) -> bool {
    matches!(pull.state.as_str(), "OPEN" | "MERGED")
}

/// Is this commit in the history of one of the heads?
fn on_some(git: &Git, source: &str, heads: &[String]) -> Result<bool, End> {
    for head in heads {
        if git.is_ancestor(source, head)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// What is never counted: where the goal started, and the branch that its work is meant for, here and on the remotes.
fn floor(world: &World, git: &Git, remotes: &[String]) -> Result<Vec<String>, End> {
    let mut floor = Vec::new();
    if let Some(start) = world.start().filter(|start| !start.is_empty()) {
        floor.extend(git.commit(&start)?);
    }
    if let Some(target) = world.target().filter(|target| !target.is_empty()) {
        let target = target.to_string_lossy();
        floor.extend(git.commit(&git::local(OsStr::new(&*target)))?);
        for remote in remotes {
            let there = format!("refs/remotes/{remote}/{target}");
            floor.extend(git.commit(OsStr::new(&there))?);
        }
    }
    floor.sort();
    floor.dedup();
    Ok(floor)
}

/// The newest commit of the goal's branch, along its first parents, whose files one of the heads has had. In a split, the
/// segments share no commit with the branch of the goal, so their files are compared, as `split/check` does.
fn covered(
    git: &Git,
    goal: &str,
    heads: &[String],
    start: Option<&str>,
    floor: &[String],
) -> Result<Option<String>, End> {
    let below: Vec<String> = floor.iter().map(|it| format!("^{it}")).collect();
    let mut args = vec!["log".to_string(), "--format=%H %T".into()];
    args.extend(heads.iter().cloned());
    args.extend(start.map(|start| format!("^{start}")));
    args.push("--".into());
    let had = git.read(&args)?;
    let had = git::line(&had);
    let (mut commits, mut trees) = (HashSet::new(), HashSet::new());
    for (commit, tree) in had.lines().filter_map(|line| line.split_once(' ')) {
        commits.insert(commit.to_string());
        trees.insert(tree.to_string());
    }
    // The tips of the heads too, if the start has hidden them
    for head in heads {
        trees.extend(git.tree(OsStr::new(head))?);
    }

    let mut args = vec![
        "log".to_string(),
        "--first-parent".into(),
        "--format=%H %T".into(),
        goal.into(),
    ];
    args.extend(below);
    args.push("--".into());
    let own = git.read(&args)?;
    let own = git::line(&own);
    let found = own
        .lines()
        .filter_map(|line| line.split_once(' '))
        .find(|(commit, tree)| commits.contains(*commit) || trees.contains(*tree));
    Ok(found.map(|(commit, _)| commit.to_string()))
}

/// What NOTE in `list` shows
fn first_line(total: usize, each: &[(&str, usize)]) -> String {
    let commits = |n: usize| match n {
        1 => "1 commit".to_string(),
        n => format!("{n} commits"),
    };
    match each {
        [(branch, n)] => {
            let verb = if *n == 1 { "is" } else { "are" };
            format!(
                "{} on {branch} {verb} on none of the goal's pull requests",
                commits(*n)
            )
        }
        _ => {
            // A branch can have the commits of another one, so the numbers of the branches need not add up.
            let verb = if total == 1 { "is" } else { "are" };
            let branches: Vec<&str> = each.iter().map(|(branch, _)| *branch).collect();
            format!(
                "{} {verb} on none of the goal's pull requests, on {}",
                commits(total),
                branches.join(", ")
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_line_says_how_many_and_where() {
        assert_eq!(
            first_line(1, &[("pefleet/a", 1)]),
            "1 commit on pefleet/a is on none of the goal's pull requests"
        );
        assert_eq!(
            first_line(3, &[("pefleet/a", 3)]),
            "3 commits on pefleet/a are on none of the goal's pull requests"
        );
        assert_eq!(
            first_line(3, &[("pefleet/a", 2), ("pefleet/a-1", 1)]),
            "3 commits are on none of the goal's pull requests, on pefleet/a, pefleet/a-1"
        );
    }
}
