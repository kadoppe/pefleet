//! Is the work on a branch merged, and deleting such a branch, with git.
//!
//! A branch counts as merged only if its commit is in another branch. That is all that git can prove: after a squash
//! or a rebase, the commits of the target are other ones. Names are compared with the list of branches and never
//! given to `rev-parse`, because where the file system ignores case, git also finds `main` as `MAIN`, and would
//! delete it under that name.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::git::{Listed, Ref, Repo};
use super::program::End;
use super::{Landed, Probe, Proof, Work};

const LOCAL: &str = "refs/heads/";
const REMOTE: &str = "refs/remotes/";

/// For each call while a branch is deleted. The caller holds a lock that others wait for, up to 30 seconds.
pub const LIMIT: Duration = Duration::from_secs(10);

/// How often to look again if branches move or go while git is asked about them
const LOOKS: usize = 3;

/// The local branches of a repository now
struct Branches(Vec<Ref>);

/// Who works in a repository now
struct Users {
    worktrees: Vec<Listed>,
    rebasing: Vec<String>,
}

impl Branches {
    /// Also gives those of the `others` that are there, by their full names.
    fn ask(repo: &Repo, others: &[&str]) -> Result<(Branches, Vec<Ref>), String> {
        let names = [&["refs/heads"], others].concat();
        let failed = || format!("git does not list the branches of {}", repo.dir.display());
        let refs = repo.refs(&names).ok_or_else(failed)?.into_iter();
        let (branches, others) = refs.partition(|found| found.name.starts_with(LOCAL));
        Ok((Branches(branches), others))
    }

    fn branch(&self, name: &str) -> Option<&Ref> {
        let wanted = format!("{LOCAL}{name}");
        self.0.iter().find(|branch| branch.name == wanted)
    }

    /// The branch of a goal, if this is certainly a branch of its own. Otherwise the reason, and nothing if there is
    /// no such branch.
    fn own(&self, name: &str) -> Result<&Ref, Option<String>> {
        let found = self.branch(name).ok_or(None)?;
        let same = |other: &&Ref| other.name.eq_ignore_ascii_case(&found.name);
        if !found.symbolic.is_empty() {
            let why = format!("its branch is another name for {}", found.symbolic);
            return Err(Some(why));
        }
        if self.0.iter().filter(same).count() > 1 {
            let why = "another branch differs from its branch only in upper and lower case";
            return Err(Some(why.into()));
        }
        Ok(found)
    }
}

impl Users {
    fn ask(repo: &Repo) -> Result<Users, String> {
        let dir = repo.dir.display();
        let worktrees = repo.worktrees();
        // It has at least the main checkout.
        if worktrees.is_empty() {
            return Err(format!("git does not list the worktrees of {dir}"));
        }
        let rebasing = repo.rebasing();
        Ok(Users {
            worktrees,
            rebasing: rebasing.ok_or_else(|| format!("git does not answer about {dir}"))?,
        })
    }

    /// Who uses the branch at this moment. git would not notice if it was deleted meanwhile.
    fn in_use(&self, name: &str) -> Option<String> {
        let mut places = self.worktrees.iter();
        // Some file systems ignore case, and then another spelling is the same branch.
        let same = |branch: &str| branch.eq_ignore_ascii_case(name);
        let place = places.find(|place| place.branch.as_deref().is_some_and(same));
        let rebased = self.rebasing.iter().any(|branch| same(branch));
        place
            .map(|place| format!("it is checked out in {}", place.path.display()))
            .or_else(|| rebased.then(|| "it is in the middle of a rebase".into()))
    }

    fn head_of(&self, worktree: Option<&PathBuf>) -> Option<&str> {
        let real = |path: &Path| path.canonicalize().ok();
        let place = real(worktree?)?;
        let mut listed = self.worktrees.iter();
        let found = listed.find(|listed| real(&listed.path).as_ref() == Some(&place))?;
        found.head.as_deref()
    }
}

/// The name of a ref for people
fn short(name: &str) -> &str {
    let name = name.strip_prefix(LOCAL).unwrap_or(name);
    name.strip_prefix(REMOTE).unwrap_or(name)
}

fn target_of(work: &Work) -> Option<&str> {
    work.target.as_deref().filter(|target| !target.is_empty())
}

/// The base of the work, such as `origin/main`, with what would have to be the name of a remote, if that is where the
/// target branch is.
fn base_at_remote(work: &Work) -> Option<(&str, &str)> {
    let base = work.base.as_deref()?;
    let remote = base.strip_suffix(target_of(work)?)?.strip_suffix('/')?;
    (!remote.is_empty()).then_some((base, remote))
}

/// The names of the refs that the work is meant for, the local branch first
fn candidates(branches: &Branches, remotes: &[String], work: &Work, target: &str) -> Vec<String> {
    let mut names = Vec::new();
    if let Some(local) = branches.branch(target) {
        names.push(local.name.clone());
        names.push(local.upstream.clone());
    }
    let base = base_at_remote(work).filter(|(_, at)| remotes.iter().any(|remote| remote == at));
    names.extend(base.map(|(base, _)| format!("{REMOTE}{base}")));
    // What was only pushed is not merged.
    let pushed = format!("/{}", work.branch).to_ascii_lowercase();
    names.retain(|name| {
        let remote = name.starts_with(REMOTE) && !name.to_ascii_lowercase().ends_with(&pushed);
        remote || *name == format!("{LOCAL}{target}")
    });
    names
}

/// Is what a worktree has checked out in this commit? If the work was divided into several branches, the worktree can be
/// on the last one, which has other commits and the same files. `None` if git does not say.
fn has_no_more(repo: &Repo, commit: &str, head: &str) -> Option<bool> {
    Some(repo.contains(commit, head)? || repo.same_files(commit, head)?)
}

/// See [`super::Workspace::landed`].
pub fn landed(repo: &Repo, works: &[Work]) -> Result<Vec<Result<Landed, String>>, String> {
    let mut answers = look(repo, works)?;
    for _ in 1..LOOKS {
        if answers.iter().all(Result::is_ok) {
            break;
        }
        answers = look(repo, works)?;
    }
    Ok(answers)
}

/// One look, which takes several calls of git. If a branch has moved or gone in between, as when another pefleet cleans
/// up, the answers about it are from different moments and say nothing together. Then nobody can tell about this one.
///
/// Every round looks, and most of the time nothing is merged. So git is asked the rest only if something is.
fn look(repo: &Repo, works: &[Work]) -> Result<Vec<Result<Landed, String>>, String> {
    let failed = || format!("git does not answer about {}", repo.dir.display());
    let mut asked: Vec<String> = works
        .iter()
        .filter_map(|work| Some(format!("{REMOTE}{}", base_at_remote(work)?.0)))
        .collect();
    asked.sort_unstable();
    asked.dedup();
    let others: Vec<&str> = asked.iter().map(String::as_str).collect();
    let (branches, others) = Branches::ask(repo, &others)?;
    let remotes = match asked.is_empty() {
        true => Vec::new(),
        false => repo.known_remotes().ok_or_else(failed)?,
    };
    let wanted: Vec<Vec<String>> = works
        .iter()
        .map(|work| {
            target_of(work).map_or(Vec::new(), |target| {
                candidates(&branches, &remotes, work, target)
            })
        })
        .collect();
    // The upstream of a target can be another one.
    let mut remote: Vec<&str> = wanted.iter().flatten().map(String::as_str).collect();
    remote.retain(|name| name.starts_with(REMOTE) && !asked.iter().any(|asked| asked == name));
    remote.sort_unstable();
    remote.dedup();
    let mut refs = branches.0.clone();
    refs.extend(others);
    if !remote.is_empty() {
        refs.extend(repo.refs(&remote).ok_or_else(failed)?);
    }
    let names: Vec<String> = works
        .iter()
        .map(|work| format!("{LOCAL}{}", work.branch))
        .collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();

    // Many goals have the same target, so git is asked once for each commit and not for each goal.
    // For each, the branches that it does not contain, and those that it contains.
    let mut outside: HashMap<&str, BTreeSet<(String, String)>> = HashMap::new();
    let mut inside: HashMap<&str, BTreeSet<(String, String)>> = HashMap::new();
    let mut users = None;
    let mut answers = Vec::new();
    for ((work, wanted), name) in works.iter().zip(&wanted).zip(&names) {
        let own = match branches.own(&work.branch) {
            Ok(own) => own,
            Err(why) => {
                answers.push(Ok(why.map_or(Landed::NoBranch, Landed::Unknown)));
                continue;
            }
        };
        let Some(target) = target_of(work) else {
            answers.push(Ok(Landed::Unknown("it has no target branch".into())));
            continue;
        };
        if target.eq_ignore_ascii_case(&work.branch) {
            let why = format!("it works on its target branch {target} itself");
            answers.push(Ok(Landed::Unknown(why)));
            continue;
        }
        // One that only stands for another branch can be moved to anything, also to the work itself.
        let targets = wanted.iter().filter_map(|name| {
            let found = refs.iter().find(|found| found.name == *name)?;
            found.symbolic.is_empty().then_some(found)
        });
        let targets: Vec<&Ref> = targets.collect();
        if targets.is_empty() {
            let why = format!("its target branch {target} does not exist");
            answers.push(Ok(Landed::Unknown(why)));
            continue;
        }
        let into = target.into();
        let mut answer = Ok(Landed::NotYet { into });
        let unclear = |what| Err(format!("git does not say whether {what}"));
        for found in targets {
            let commit = &*found.commit;
            let seen = ((*name).to_string(), own.commit.clone());
            let ask = |contained| repo.merged_into(commit, &names, contained);
            if !outside.contains_key(commit) {
                outside.insert(commit, ask(false).ok_or_else(failed)?);
            }
            if outside[commit].contains(&seen) {
                continue;
            }
            // That it is not among those is no proof: it may not be there any more.
            if !inside.contains_key(commit) {
                inside.insert(commit, ask(true).ok_or_else(failed)?);
            }
            if !inside[commit].contains(&seen) {
                answer = unclear("its branch is merged");
                continue;
            }
            let users = match &mut users {
                Some(users) => users,
                none => none.insert(Users::ask(repo)?),
            };
            // The worktree can have another branch, with work that nobody has merged.
            let head = users.head_of(work.worktree.as_ref());
            let head = head.filter(|head| *head != own.commit);
            let head_too = head.map_or(Some(true), |head| repo.contains(commit, head));
            let Some(head_too) = head_too else {
                answer = unclear("what its worktree has checked out is merged");
                continue;
            };
            if head_too {
                let start = work.started.as_ref();
                let has_moved =
                    start.is_some_and(|start| !start.is_empty() && *start != own.commit);
                let has_commits = match has_moved {
                    true => repo.has_commits_since(&work.branch, work.since),
                    false => Some(false),
                };
                let Some(has_commits) = has_commits else {
                    answer = unclear("it has commits");
                    break;
                };
                answer = Ok(Landed::In(Proof {
                    branch: work.branch.clone(),
                    commit: own.commit.clone(),
                    target: found.name.clone(),
                    target_commit: found.commit.clone(),
                    into: short(&found.name).into(),
                    has_commits,
                    in_use: users.in_use(&work.branch),
                }));
                break;
            }
        }
        let merged = work.merged.as_ref() == Some(&own.commit);
        if merged && matches!(answer, Ok(Landed::NotYet { .. })) {
            let users = match &mut users {
                Some(users) => users,
                none => none.insert(Users::ask(repo)?),
            };
            let head = users.head_of(work.worktree.as_ref());
            match head.map_or(Some(true), |head| has_no_more(repo, &own.commit, head)) {
                Some(true) => {
                    answer = Ok(Landed::Said {
                        into: target.into(),
                    })
                }
                Some(false) => {}
                None => answer = unclear("what its worktree has checked out is merged"),
            }
        }
        answers.push(answer);
    }
    Ok(answers)
}

/// See [`super::Workspace::delete_branch`].
pub fn delete_branch(repo: &Repo, proof: &Proof, note: &str) -> Result<bool, String> {
    let is_as_proved = || -> Result<bool, String> {
        let (branches, _) = Branches::ask(repo, &[])?;
        let users = Users::ask(repo)?;
        let own = branches.own(&proof.branch);
        let target = repo.refs(&[&proof.target]);
        let target = target
            .iter()
            .flatten()
            .find(|found| found.name == proof.target);
        Ok(own.is_ok_and(|own| own.commit == proof.commit)
            && target.is_some_and(|found| {
                found.commit == proof.target_commit && found.symbolic.is_empty()
            })
            && users.in_use(&proof.branch).is_none())
    };
    if !is_as_proved()? {
        return Ok(false);
    }
    // One transaction, so that nothing is deleted if one of the two has moved since. Without hooks, because the
    // caller holds a lock. Without --no-deref, git would follow a symbolic ref and delete what it stands for.
    let change = format!(
        "verify {} {}\ndelete {LOCAL}{} {}\n",
        proof.target, proof.target_commit, proof.branch, proof.commit
    );
    let update = ["update-ref", "--no-deref", "-m", note, "--stdin"];
    // It waits longer than usual for another git that is packing the refs.
    let settings = [
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "core.packedRefsTimeout=5000",
    ];
    let update = [&settings[..], &update].concat();
    let probe = Probe {
        // Nothing is written there, because nobody reads the output.
        scratch: repo.dir,
        limit: LIMIT,
        stop: None,
    };
    if repo.git.feed(&repo.args(&update), &change, &probe) != End::Exited(0) {
        return match is_as_proved()? {
            false => Ok(false),
            true => Err(format!("git does not delete the branch {}", proof.branch)),
        };
    }
    // What git remembers about the branch, such as its upstream. There may be nothing.
    let section = format!("branch.{}", proof.branch);
    let forget = ["config", "--local", "--remove-section", &section];
    repo.git.succeeds(&repo.args(&forget));
    Ok(true)
}
