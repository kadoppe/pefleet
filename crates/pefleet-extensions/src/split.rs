//! A goal whose work was split into several branches. `segments.json` says which: `split/check` wants them to show
//! everything that the branch of the goal has, and `split/parts` prints what each of them changes.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;

use serde_json::json;

use crate::answer::{Answer, End};
use crate::git::{self, Git};
use crate::state::{Segment, Split};
use crate::world::{Setting, World};

/// How many files a request names at most
const NAMED: usize = 20;

/// One of the branches, as it is in messages and in the questions to git
struct Part {
    name: String,
    branch: String,
    base: String,
}

impl Part {
    /// `None` if one of the three is missing
    fn of(segment: &Segment) -> Option<Self> {
        Some(Part {
            name: in_one_line(segment.name.as_deref()?),
            branch: in_one_line(segment.branch.as_deref()?),
            base: in_one_line(segment.base.branch()?),
        })
    }
}

/// The form in which `jq` prints a text with `@tsv`. pefleet refuses the name of a part that has the end of a line in it.
fn in_one_line(text: &str) -> String {
    let text = text.replace('\\', r"\\").replace('\t', r"\t");
    let text = text.replace('\n', r"\n").replace('\r', r"\r");
    text.replace('\0', r"\0")
}

fn local(branch: &str) -> String {
    format!("refs/heads/{branch}")
}

/// The commit of a branch that is not a part of the split. If it exists both here and on a remote, the one on the remote is
/// newer.
fn outside(git: &Git, branch: &str) -> Result<Option<String>, End> {
    let remotes = git.read(&["remote"])?;
    for remote in git::line(&remotes).lines() {
        let there = format!("refs/remotes/{remote}/{branch}");
        if let Some(commit) = git.commit(OsStr::new(&there))? {
            return Ok(Some(commit));
        }
    }
    git.commit(OsStr::new(&local(branch)))
}

// --- split/check --------------------------------------------------------------------

/// Why `split/check` does not agree
enum No {
    /// What the worker has to fix
    Fix(String),
    End(End),
}

impl From<End> for No {
    fn from(end: End) -> Self {
        No::End(end)
    }
}

fn fix<T>(text: String) -> Result<T, No> {
    Err(No::Fix(text))
}

/// `split/check`: each branch builds on the one before it, and nothing that is on the branch of the goal is missing from the
/// last one. That one may have more, such as a fix after a review.
pub fn check(world: &World) -> Result<Answer, End> {
    match agree(world) {
        Ok(()) => Ok(Answer::Fine),
        Err(No::Fix(text)) => Ok(Answer::Fix(text)),
        Err(No::End(end)) => Err(end),
    }
}

fn agree(world: &World) -> Result<(), No> {
    let parts = complete(&Split::of(world)?)?;
    let Some(last) = parts.last() else {
        return Ok(());
    };
    let git = Git::plain();
    let start = stacked(world, &git, &parts)?;
    let goal = world.own_branch().unwrap_or_default();
    let goal = goal.to_string_lossy();
    nothing_missing(&git, &start, &goal, &last.branch).map_err(|no| match no {
        No::End(End::Broken(why)) => {
            let last = &last.branch;
            No::End(End::Broken(format!(
                "cannot compare {goal} and {last}: {why}"
            )))
        }
        other => other,
    })
}

/// The parts, of which there is at least one, if the worker has written down all that has to be there
fn complete(split: &Split) -> Result<Vec<Part>, No> {
    let file = split.path();
    if !split.is_there() {
        return fix(format!(
            "There is no {file}. Write it as described in the request."
        ));
    }
    let segments = split.segments().filter(|segments| !segments.is_empty());
    let Some(segments) = segments else {
        return fix(format!(
            "{file} has to be a JSON object with a non-empty array \"segments\"."
        ));
    };

    let (mut parts, mut gaps) = (Vec::new(), String::new());
    for (n, segment) in segments.iter().enumerate() {
        for (key, value) in [
            ("name", segment.name.as_deref()),
            ("branch", segment.branch.as_deref()),
            ("base", segment.base.branch()),
            ("releasable_why", segment.releasable_why.as_deref()),
        ] {
            if value.is_none() {
                gaps += &format!("\nsegments[{n}] has no {key}");
            }
        }
        parts.extend(Part::of(segment));
    }
    if !gaps.is_empty() {
        return fix(format!("{file} is incomplete:{gaps}"));
    }

    let mut branches: Vec<&str> = parts.iter().map(|part| &*part.branch).collect();
    branches.sort_unstable();
    let twice = branches.chunk_by(|one, next| one == next);
    let twice: Vec<&str> = twice.filter(|same| same.len() > 1).map(|s| s[0]).collect();
    if !twice.is_empty() {
        let twice = twice.join("\n");
        return fix(format!("Several segments use the branch {twice}."));
    }
    Ok(parts)
}

/// Does each part build on an earlier one or on a branch that is not a part of the split, and change something? If so, this
/// is the commit at which the first one begins.
fn stacked(world: &World, git: &Git, parts: &[Part]) -> Result<String, No> {
    let started = world.start();
    let started = started.map(|commit| commit.to_string_lossy().into_owned());
    let mut start = None;
    for (n, Part { name, branch, base }) in parts.iter().enumerate() {
        let tip = local(branch);
        if git.commit(OsStr::new(&tip))?.is_none() {
            return fix(format!("Segment {name}: there is no branch {branch}."));
        }
        let is_base = |part: &Part| part.branch == *base;
        let from = if parts[..n].iter().any(is_base) {
            let below = local(base);
            if !git.is_ancestor(&below, &tip)? {
                return fix(format!(
                    "Segment {name}: {branch} does not contain the latest commits of {base}. Merge {base} into it."
                ));
            }
            below
        } else {
            if parts[n..].iter().any(is_base) {
                return fix(format!(
                    "Segment {name} builds on {base}, which comes later. List the segments in the order in which they can be merged."
                ));
            }
            let Some(below) = outside(git, base)? else {
                return fix(format!(
                    "Segment {name}: the base {base} is neither an earlier segment nor an existing branch. If it exists on the remote, run git fetch."
                ));
            };
            if git.fork(&below, &tip)?.is_none() {
                return fix(format!(
                    "Segment {name}: {branch} and {base} have no common history."
                ));
            }
            // Once a segment is merged, it no longer differs from its base.
            let from = started.clone().unwrap_or(below);
            start.get_or_insert_with(|| from.clone());
            from
        };
        // Without an answer, this goes on: whether something is missing is asked later, and that needs its answers.
        let said = git.ask(&["diff", "--quiet", &format!("{from}...{tip}"), "--"])?;
        if said.succeeded() {
            return fix(format!(
                "Segment {name} is empty: {base} and {branch} do not differ."
            ));
        }
    }
    // The first part never builds on an earlier one.
    start.ok_or_else(|| No::End(End::Broken("no segment has a base".into())))
}

/// Has the last part everything that the goal has? The branches can share no commit with that of the goal, so files are
/// compared, and not commits.
fn nothing_missing(git: &Git, start: &str, goal: &str, last: &str) -> Result<(), No> {
    let known = |found: Option<String>, what: &str| {
        found.ok_or_else(|| End::Broken(format!("cannot read {what}")))
    };
    let tip_of = |branch: &str| known(git.commit(OsStr::new(&local(branch)))?, branch);
    let tree_of = |commit: &str| known(git.tree(OsStr::new(commit))?, commit);
    let (now, tip) = (tip_of(goal)?, tip_of(last)?);
    let tree = tree_of(&now)?;
    if tree == tree_of(&tip)? {
        return Ok(());
    }
    let differ = |why: String| {
        fix(format!(
            "{why}

Both branches need the same files now:
1. If {last} lacks work, bring it into the segment where it belongs, and merge that one into the later ones. Keep the fixes that only the segments have.
2. Merge {last} into {goal}. Remove there too what was taken out of the segments on purpose.
3. This has to show nothing: git diff {goal} {last} --"
        ))
    };
    let start = known(git.fork(start, &now)?, "where the goal began")?;

    // Fixes may have come on top. So it is enough if the last segment has once had exactly the files of the goal. A commit
    // that only came in with a merge of the goal proves nothing, because that merge can have dropped its changes.
    let (since_start, not_goal) = (format!("{start}..{tip}"), format!("^{now}"));
    let format = "--format=%H %T";
    let own = git.read(&["log", "--first-parent", format, &since_start])?;
    let merged = git.read(&["log", format, &since_start, &not_goal])?;
    let states = git::line(&[own, merged].concat());
    let mut states = states.lines().filter_map(|line| line.split_once(' '));
    let Some((had, _)) = states.find(|(_, files)| *files == tree) else {
        let changed = git.read(&["diff", "--stat", &now, &tip, "--"])?;
        let changed = first(lines(&changed));
        return differ(format!(
            "The last segment ({last}) has never had the same files as {goal}, so something may be missing. They differ:\n{changed}"
        ));
    };

    // The goal can have gone back to an older state. The states in between must not have come to the segment after that one.
    let old = git.read(&[
        "log",
        "--first-parent",
        "--format=%T",
        &format!("{start}..{now}"),
    ])?;
    let after_had = format!("{had}..{tip}");
    let since = git.read(&["log", "--ancestry-path", "--format=%T", &after_had])?;
    let old: Vec<&[u8]> = lines(&old).collect();
    let is_now = |files: &&[u8]| *files == tree.as_bytes();
    let oldest = old.iter().rposition(is_now).unwrap_or(0);
    let between: HashSet<&[u8]> = old[..oldest].iter().copied().collect();
    if lines(&since).any(|files| !is_now(&files) && between.contains(files)) {
        return differ(format!(
            "{goal} has taken something back, and the last segment ({last}) has not been in that state since."
        ));
    }

    // A merge that went wrong can drop a file. The goal has changed it, but in the last segment it is as it was before the
    // goal. Not if a fix has only renamed it. In these lists, git quotes a name with a tab.
    let changed = |to: &str| {
        let args = ["diff-tree", "-r", "--no-renames", "--name-only", &start, to];
        git.read(&args)
    };
    let (by_goal, by_last) = (changed(&now)?, changed(&tip)?);
    let renamed = git.read(&[
        "diff-tree",
        "-r",
        "-M",
        "--diff-filter=R",
        "--name-status",
        &now,
        &tip,
    ])?;
    let before = |line| <[u8]>::split(line, |byte| *byte == b'\t').nth(1);
    let renamed = lines(&renamed).filter_map(before);
    let kept: HashSet<&[u8]> = lines(&by_last).chain(renamed).collect();
    let mut lost = lines(&by_goal)
        .filter(|name| !kept.contains(name))
        .peekable();
    if lost.peek().is_some() {
        let lost = first(lost);
        return differ(format!(
            "The last segment ({last}) has lost what {goal} has changed in these files:\n{lost}"
        ));
    }
    Ok(())
}

fn lines(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    let lines = text.split(|byte| *byte == b'\n');
    lines.filter(|line| !line.is_empty())
}

/// The first of these lines, for a message
fn first<'a>(lines: impl Iterator<Item = &'a [u8]>) -> String {
    let lines: Vec<&[u8]> = lines.take(NAMED).collect();
    String::from_utf8_lossy(&lines.join(&b'\n')).into()
}

// --- split/parts --------------------------------------------------------------------

fn listed(split: &Split) -> Result<Vec<Part>, End> {
    let segments = split.segments();
    let parts = segments.and_then(|all| all.iter().map(|one| Part::of(one)).collect());
    let wrong = || {
        let file = split.path();
        End::Broken(format!("{file} does not say which parts there are."))
    };
    parts.ok_or_else(wrong)
}

/// `split/parts`: one JSON object on each line, with the name, the branch, and the two commits between which its change is.
/// One that does not differ from its base any more, for example because it is merged, is left out.
pub fn parts(world: &World) -> Result<Answer, End> {
    let split = Split::of(world)?;
    if !split.is_there() {
        return Ok(Answer::Fine);
    }
    let parts = listed(&split)?;
    let git = Git::plain();
    let mut found = Vec::new();
    for (n, Part { name, branch, base }) in parts.iter().enumerate() {
        // Somebody has tidied it away.
        let Some(to) = git.commit(OsStr::new(&local(branch)))? else {
            continue;
        };
        let is_earlier = parts[..n].iter().any(|part| part.branch == *base);
        let here = match is_earlier {
            true => git.commit(OsStr::new(&local(base)))?,
            false => None,
        };
        let start = match here {
            Some(start) => Some(start),
            None => outside(&git, base)?,
        };
        let no_base = || {
            End::Broken(format!(
                "There is no branch {base}, on which {name} builds."
            ))
        };
        let start = start.ok_or_else(no_base)?;
        let apart = || End::Broken(format!("{branch} and {base} have no common history."));
        let from = git.fork(&start, &to)?.ok_or_else(apart)?;
        let said = git.ask(&["diff", "--quiet", &from, &to, "--"])?;
        match said.code {
            Some(0) => {}
            Some(1) => found
                .push(json!({"name": name, "branch": branch, "from": from, "to": to}).to_string()),
            _ => {
                return Err(End::Broken(format!(
                    "git cannot compare {base} and {branch}."
                )));
            }
        }
    }
    Ok(match found.is_empty() {
        true => Answer::Fine,
        false => Answer::Says(found.join("\n").into()),
    })
}

// --- split/size ---------------------------------------------------------------------

const LIMIT: &str = "PEFLEET_PR_LINES";
const DELETED: &str = "PEFLEET_PR_DELETED";
const IGNORE: &str = "PEFLEET_PR_IGNORE";
pub const SIZE_SETTINGS: &[Setting] = &[
    (LIMIT, "500"),
    (DELETED, "0"),
    (
        IGNORE,
        "**/tests/**,**/test/**,**/generated/**,**/docs/**,**/*.md,**/*.lock,**/package-lock.json",
    ),
];

/// Count a branch once, at the same commit when it is the base of another part.
pub fn size(world: &World) -> Result<Answer, End> {
    let number = |key: &str| {
        world
            .setting(key)
            .to_str()
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or_else(|| End::Broken(format!("{key} must be a non-negative integer")))
    };
    let limit = number(LIMIT)?;
    let weight = number(DELETED)?;
    if weight > 100 {
        return Err(End::Broken(format!("{DELETED} must be between 0 and 100")));
    }
    let ignore = world.setting(IGNORE);
    let ignore = ignore
        .to_str()
        .ok_or_else(|| End::Broken(format!("cannot read {IGNORE}")))?;
    let mut paths = Vec::new();
    if ignore != "-" {
        for glob in ignore.split(',') {
            if glob.is_empty() {
                return Err(End::Broken(format!("empty pattern in {IGNORE}")));
            }
            paths.push(format!(":(top,glob,exclude){glob}"));
        }
    }

    let git = Git::of(".");
    let start = world
        .start()
        .ok_or_else(|| End::Broken("missing PEFLEET_GOAL_BASE".into()))?;
    let start = git
        .commit(&start)?
        .ok_or_else(|| End::Broken("cannot read PEFLEET_GOAL_BASE".into()))?;
    let split = Split::of(world)?;
    let branches = if split.is_there() {
        let parts = listed(&split)?;
        if parts.is_empty() {
            return Err(End::Broken(format!("no parts in {}", split.path())));
        }
        parts
            .into_iter()
            .map(|part| (part.branch, part.base))
            .collect()
    } else {
        vec![(world.branch()?, String::new())]
    };

    // Pin every part before reading targets. A concurrent fetch and merge
    // must not pair a new part with the target from before the fetch.
    let mut tips = HashMap::new();
    for (branch, _) in &branches {
        let tip = git
            .commit(OsStr::new(&local(branch)))?
            .ok_or_else(|| End::Broken(format!("cannot read branch {branch}")))?;
        tips.insert(branch, tip);
    }
    let target = world.target().and_then(|name| name.into_string().ok());
    let mut targets = HashMap::new();
    for name in branches.iter().map(|(_, base)| base).chain(target.iter()) {
        if !name.is_empty() && !tips.contains_key(name) && !targets.contains_key(name) {
            targets.insert(name, git.branch_tips(name)?);
        }
    }
    let mut roots = HashMap::new();
    let mut large = Vec::new();
    for (branch, base) in &branches {
        let tip = &tips[branch];
        // Like split/check, start at the goal's original commit for an external base.
        let (below, external) = roots
            .get(base)
            .map_or((&start, base), |root| (&tips[base], *root));
        roots.insert(branch, external);
        let from = git
            .fork(below, tip)?
            .ok_or_else(|| End::Broken(format!("no common history for {branch} and {below}")))?;
        let refs = [Some(external), target.as_ref()]
            .into_iter()
            .flatten()
            .filter_map(|name| targets.get(name))
            .flatten()
            .collect::<HashSet<_>>();
        let from = comparison(&git, branch, tip, from, refs)?;
        let (added, deleted) = counts(&git, &from, tip, &paths)?;
        if added * 100 + deleted * u128::from(weight) > u128::from(limit) * 100 {
            large.push(format!("{branch}: {added} added, {deleted} deleted"));
        }
    }
    if large.is_empty() {
        return Ok(Answer::Fine);
    }
    Ok(Answer::Fix(format!(
        "Over the review limit of {limit} lines (counting {weight}% of deletions): {}\nConsider splitting the work if each part can ship on its own.",
        large.join(", ")
    )))
}

/// Add only target history already present in this part to the inherited work.
/// Before landing, a tip already on the target can be a pure fast-forward.
fn comparison(
    git: &Git,
    branch: &str,
    tip: &str,
    from: String,
    refs: HashSet<&String>,
) -> Result<String, End> {
    let mut merged = Vec::new();
    for target in refs {
        if let Some(point) = git.fork(tip, target)?
            && point != from
            && !git.is_ancestor(&point, &from)?
        {
            merged.push(point);
        }
    }
    if merged.is_empty() {
        return Ok(from);
    }
    let Some(newest) = git.newest(&merged)? else {
        return Err(End::Broken(format!(
            "multiple merged targets for {branch}. Check the local and remote-tracking branches."
        )));
    };
    if git.is_ancestor(&from, &newest)? {
        Ok(newest)
    } else {
        git.merged_tree(&from, &newest)
    }
}

/// Git quotes newlines in paths. Only the two numbers before the path matter, and binary files have neither.
fn counts(git: &Git, from: &str, to: &str, paths: &[String]) -> Result<(u128, u128), End> {
    let mut args = vec![
        "diff",
        "--numstat",
        "--find-renames",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        from,
        to,
        "--",
    ];
    args.extend(paths.iter().map(String::as_str));
    let stats = git.read(&args)?;
    let mut total = (0, 0);
    for line in lines(&stats) {
        let mut fields = line.split(|b| *b == b'\t');
        let (added, deleted) = (fields.next(), fields.next());
        if (added, deleted) == (Some(&b"-"[..]), Some(&b"-"[..])) {
            continue;
        }
        let count = |field: Option<&[u8]>| {
            field
                .and_then(|n| std::str::from_utf8(n).ok())
                .and_then(|n| n.parse::<u64>().ok())
                .map(u128::from)
                .ok_or_else(|| End::Broken("cannot read git diff --numstat".into()))
        };
        total.0 += count(added)?;
        total.1 += count(deleted)?;
    }
    Ok(total)
}
