//! Check: every branch of a goal has a pull request, and that one is up to date. This writes `prs.json`, which the others
//! read.
//!
//! While the goal waits at a gate, a person may close one of them. So during an errand, a closed pull request is fine: the
//! worker must not be told to open another one.
//!
//! If a person has named the pull request of the goal, only that one counts, whatever the worker has opened or written.

use std::ffi::OsStr;

use serde::Deserialize;

use super::gh::{self, State, Word};
use crate::answer::{Answer, End};
use crate::git::{self, Git};
use crate::json::{Object, given};
use crate::state::{self, Base, NewPullRequest, PullRequest, Split};
use crate::world::{Setting, World};

const CLOSE_STALE: &str = "PEFLEET_GITHUB_CLOSE_STALE";
pub const SETTINGS: &[Setting] = &[
    (CLOSE_STALE, "0"),
    (super::ci::IGNORE, ""),
    (super::ci::RETRY, ""),
];
pub const CHANGES: &str = "closes old draft pull requests if PEFLEET_GITHUB_CLOSE_STALE is 1 and retries explicitly allowed CI jobs";

/// A pull request as `gh pr list` describes it
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pull {
    #[serde(flatten)]
    diff: super::stack::Diff,
    url: Word,
    state: State,
    is_draft: bool,
    head_ref_oid: Word,
    base_ref_name: Word,
    is_cross_repository: bool,
    /// Nobody if the fork is gone
    #[serde(deserialize_with = "given")]
    head_repository_owner: Option<Object<Owner>>,
}

#[derive(Deserialize)]
struct Owner {
    login: String,
}

/// The same as `gh pr view` describes it
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Now {
    state: State,
    is_draft: bool,
}

/// A branch that needs a pull request, and the one into which that has to go, if anybody has said so
struct Branch {
    name: String,
    base: Option<String>,
}

/// The named pull request as the query [`NAMED`] describes it
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Named {
    #[serde(flatten)]
    pull: Pull,
    head_ref_name: Word,
}

/// A question about exactly one address. GitHub answers `null` for one that does not exist or that this login may not read,
/// and an object without these fields for something that is no pull request.
const NAMED: &str = "query pull($url: URI!) { resource(url: $url) { ... on PullRequest {
  url state isDraft headRefOid headRefName baseRefName isCrossRepository headRepositoryOwner { login } } } }";

pub fn run(world: &World) -> Result<Answer, End> {
    let result = check(world)?;
    if result == Answer::Fine && world.errand_key().starts_with("ci:") {
        return super::ci::retry::dispatch(world);
    }
    Ok(result)
}

fn check(world: &World) -> Result<Answer, End> {
    if let Some(url) = world.pull_request() {
        return named(world, &url);
    }
    let branches = match branches(world)? {
        Ok(branches) => branches,
        Err(why) => return Ok(Answer::Fix(why)),
    };
    let git = Git::plain();
    let owners = owners(&git.read(&["remote", "-v"])?);
    let before = state::last_pull_requests(world);

    let (mut found, mut problems) = (Vec::new(), String::new());
    for branch in &branches {
        let name = &branch.name;
        let Some(pull) = pull_of(world, name, &owners)? else {
            problems += &format!("\n- There is no pull request for the branch {name}.");
            continue;
        };
        let here = git.commit(&git::local(OsStr::new(name)))?;
        let before = before.as_deref().unwrap_or_default();
        let is_merged = here.as_deref().filter(|_| pull.state == State::Merged);
        let head = match is_merged {
            Some(here) if has_all_of(&git, &pull, here, before)? => here.to_string(),
            _ => pull.head_ref_oid.to_string(),
        };
        let is_complete = here.as_ref() == Some(&head);
        let mut entry = pull.listed(name, head);
        // A watch check after a merge must not make an inflated diff the new baseline.
        if found.iter().any(|(state, _)| *state == State::Merged)
            && let Some(old) = before
                .iter()
                .find(|old| old.url == entry.url && old.branch == *name)
            && let Some(lines) = old.diff_lines
            && (entry.diff_lines.is_none() || pull.diff.inflated(lines))
        {
            entry.diff_lines = old.diff_lines;
        }
        found.push((pull.state, entry));
        problems += &problems_of(&pull, branch, is_complete, &found);
    }
    if !problems.is_empty() {
        return Ok(Answer::Fix(format!(
            "The pull requests are not complete:{problems}"
        )));
    }

    let found: Vec<NewPullRequest> = found.into_iter().map(|(_, pull)| pull).collect();
    if world.setting(CLOSE_STALE) == "1" {
        close_stale(world, &before?, &found)?;
    }
    state::write_pull_requests(world, &found)?;
    Ok(Answer::Fine)
}

/// The check of a goal whose pull request a person has named. Nothing that the worker can write changes which one counts, and
/// `prs.json` gets that one only.
fn named(world: &World, url: &str) -> Result<Answer, End> {
    let split = Split::of(world)?;
    if split.is_there() {
        let file = split.path();
        return Ok(Answer::Fix(format!(
            "This goal works on the pull request {url} and must not be split. Remove {file}."
        )));
    }
    let branch = world.branch()?;
    if branch.is_empty() {
        return Err(End::Broken("the goal has no branch".into()));
    }
    // GitHub would not answer at all about something that is no address, and it would be asked again and again.
    if repository_of(url).is_none() {
        return Err(End::Person(
            format!("{url}, which the goal names, is no address of a pull request.").into_bytes(),
        ));
    }
    let git = Git::plain();
    let remotes = repositories(&git.read(&["remote", "-v"])?);
    let owners: Vec<String> = remotes.iter().map(|(owner, _)| owner.clone()).collect();
    let person = |why: String| Err(End::Person(why.into_bytes()));
    let Some(Named {
        pull,
        head_ref_name: head,
    }) = ask_named(world, url)?
    else {
        return person(format!(
            "The pull request {url} that the goal names does not exist, or this login may not read it."
        ));
    };
    // Everything that compares the address with the goal compares it as it is, so it has to be GitHub's own.
    if *pull.url != *url {
        let own = &pull.url;
        return person(format!(
            "The pull request {url} is at {own}. Add the goal again with --pr {own}."
        ));
    }
    let is_here = repository_of(url).is_some_and(|place| remotes.contains(&place));
    if !is_here || !pull.is_from(&owners) {
        return person(format!(
            "The pull request {url} is not in a repository that is a remote here."
        ));
    }
    if *head != *branch {
        return person(format!(
            "The pull request {url} is from the branch {head}, but the goal works on {branch}."
        ));
    }
    let base = &pull.base_ref_name;
    if let Some(target) = world
        .target()
        .map(|target| target.to_string_lossy().into_owned())
        && **base != *target
    {
        return person(format!(
            "The pull request {url} goes into {base}, but the goal's work is meant for {target}. Add the goal again with --base origin/{base}."
        ));
    }
    let here = git.commit(&git::local(OsStr::new(&branch)))?;
    let head = match (pull.state, here.as_deref()) {
        (State::Closed, _) if world.is_errand() => pull.head_ref_oid.to_string(),
        (State::Closed, _) => {
            return person(format!(
                "The pull request {url} that the goal names is closed."
            ));
        }
        // Only git counts here, and not prs.json, which the worker can write.
        (State::Merged, Some(here)) => {
            if !has_all_of(&git, &pull, here, &[])? {
                return person(format!(
                    "The pull request {url} was merged without the latest commits of {branch}. A goal that names its pull request opens no other one."
                ));
            }
            here.to_string()
        }
        _ => pull.head_ref_oid.to_string(),
    };
    if pull.state == State::Open && here.as_deref() != Some(&*head) {
        return Ok(Answer::Fix(format!(
            "The pull requests are not complete:\n- The branch {branch} here and its pull request {url} are at different commits. Push your commits, without force."
        )));
    }
    state::write_pull_requests(world, &[pull.listed(&branch, head)])?;
    Ok(Answer::Fine)
}

/// What GitHub says about the named address. `None` if there is no pull request there that this login may read.
fn ask_named(world: &World, url: &str) -> Result<Option<Named>, End> {
    let out = gh::graphql_call(world, url, NAMED)?;
    let answer: serde_json::Value = gh::one(&out, url)?;
    // An error means that a part may be missing, which says nothing about whether it is there.
    if answer.get("errors").is_some() {
        return Err(gh::unexpected(url));
    }
    let resource = answer
        .pointer("/data/resource")
        .ok_or_else(|| gh::unexpected(url))?;
    match resource {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::Object(fields) if fields.is_empty() => Ok(None),
        found => {
            let found = serde_json::from_value::<Object<Named>>(found.clone());
            found
                .map(|named| Some(named.0))
                .map_err(|_| gh::unexpected(url))
        }
    }
}

/// The repository that the address of a pull request is in, as `owner/repo` in small letters
fn repository_of(url: &str) -> Option<(String, String)> {
    let url = url.to_ascii_lowercase();
    let (_, rest) = url.split_once("://")?;
    let mut parts = rest.split('/').skip(1);
    let (owner, repo) = (parts.next()?, parts.next()?);
    let is_pull = parts.next() == Some("pull") && parts.next().is_some_and(|n| !n.is_empty());
    (is_pull && !owner.is_empty() && !repo.is_empty()).then(|| (owner.into(), repo.into()))
}

/// The branches in `segments.json`, or that of the goal if there is no such file. `Err` is for the worker, who has written it.
fn branches(world: &World) -> Result<Result<Vec<Branch>, String>, End> {
    let split = Split::of(world)?;
    if !split.is_there() {
        let name = world.branch()?;
        // gh does not filter by an empty name, and would answer with the pull requests of others.
        if name.is_empty() {
            return Err(End::Broken("the goal has no branch".into()));
        }
        return Ok(Ok(vec![Branch { name, base: None }]));
    }
    let segments = split.segments().unwrap_or_default().into_iter();
    let branches = segments.map(|segment| {
        Some(Branch {
            name: segment.0.branch?,
            base: match segment.0.base {
                Base::Missing => None,
                Base::Branch(name) => Some(name),
                Base::Wrong => return None,
            },
        })
    });
    let branches: Option<Vec<Branch>> = branches.collect();
    let branches = branches.filter(|branches| !branches.is_empty());
    Ok(branches.ok_or_else(|| {
        let file = split.path();
        format!(
            "{file} has to be a JSON object with a non-empty array \"segments\", and each segment needs a \"branch\"."
        )
    }))
}

/// The owners of the repositories that are a remote here, from what `git remote -v` prints
fn owners(remotes: &[u8]) -> Vec<String> {
    let remotes = String::from_utf8_lossy(remotes).to_ascii_lowercase();
    let owner = |line: &str| {
        let (before, _) = line.rsplit_once('/')?;
        let (_, owner) = before.rsplit_once(['/', ':'])?;
        Some(owner.to_string()).filter(|owner| !owner.is_empty())
    };
    remotes.lines().filter_map(owner).collect()
}

/// The same with the name of each repository, as `owner/repo` without `.git`
fn repositories(remotes: &[u8]) -> Vec<(String, String)> {
    let remotes = String::from_utf8_lossy(remotes).to_ascii_lowercase();
    let repository = |line: &str| {
        let address = line.split('\t').nth(1)?.split(' ').next()?;
        let address = address.trim_end_matches('/');
        let (before, repo) = address.rsplit_once('/')?;
        let repo = repo.strip_suffix(".git").unwrap_or(repo);
        let (_, owner) = before.rsplit_once(['/', ':'])?;
        let is_some = !owner.is_empty() && !repo.is_empty();
        is_some.then(|| (owner.to_string(), repo.to_string()))
    };
    remotes.lines().filter_map(repository).collect()
}

/// The pull request that counts for a branch, if there is one
fn pull_of(world: &World, branch: &str, owners: &[String]) -> Result<Option<Pull>, End> {
    let fields = "url,state,isDraft,headRefOid,baseRefName,isCrossRepository,headRepositoryOwner,additions,deletions";
    let list = [
        "pr", "list", "--head", branch, "--state", "all", "--json", fields,
    ];
    // Without any pull request, gh prints an empty list. If it prints nothing, that is no answer.
    let pulls: Vec<Pull> = gh::list(&gh::call(world, &list)?, &format!("the branch {branch}"))?;
    let counts =
        |pull: &Pull| pull.is_from(owners) && (pull.state != State::Closed || world.is_errand());
    // An open one is more interesting than a merged one, and both are more interesting than a closed one. Of several, this
    // takes the first in the list, which is the newest.
    Ok(pulls
        .into_iter()
        .filter(counts)
        .min_by_key(|pull| match pull.state {
            State::Open => 0,
            State::Merged => 1,
            State::Closed => 2,
        }))
}

impl Pull {
    /// Does it come from this repository, or from a fork of one of these owners? Anybody can open one from a fork whose branch
    /// has the same name.
    fn is_from(&self, owners: &[String]) -> bool {
        let owner = self.head_repository_owner.as_ref();
        let login = owner.map(|owner| owner.login.to_ascii_lowercase());
        !self.is_cross_repository || login.is_some_and(|login| owners.contains(&login))
    }

    fn listed(&self, branch: &str, head_ref_oid: String) -> NewPullRequest {
        let state = match self.state {
            State::Open => "OPEN",
            State::Closed => "CLOSED",
            State::Merged => "MERGED",
        };
        NewPullRequest {
            branch: branch.into(),
            url: self.url.to_string(),
            state: state.into(),
            is_draft: self.is_draft,
            head_ref_oid,
            base_ref_name: self.base_ref_name.to_string(),
            diff_lines: self.diff.lines(),
        }
    }
}

/// Has this merge brought everything that the branch has here? Somebody else may have added commits before it. Nothing is
/// missing then if the branch is part of what was merged, or has not changed since the last time.
fn has_all_of(
    git: &Git,
    pull: &Pull,
    here: &str,
    before: &[Object<PullRequest>],
) -> Result<bool, End> {
    let head: &str = &pull.head_ref_oid;
    // The commits of somebody else need not be here.
    if git.commit(OsStr::new(head))?.is_some() && git.is_ancestor(here, head)? {
        return Ok(true);
    }
    let is_known =
        |one: &Object<PullRequest>| one.url == *pull.url && one.commit.as_deref() == Some(here);
    Ok(before.iter().any(is_known))
}

/// What the worker has to do about a pull request, with a line for each. `found` are those that are known until now, with this
/// one.
fn problems_of(
    pull: &Pull,
    branch: &Branch,
    is_complete: bool,
    found: &[(State, NewPullRequest)],
) -> String {
    let (name, url, to) = (&branch.name, &pull.url, &pull.base_ref_name);
    let mut problems = String::new();
    match pull.state {
        State::Open if !is_complete => {
            problems += &format!(
                "\n- The branch {name} here and its pull request {url} are at different commits. Push your commits, without force."
            );
        }
        State::Merged if !is_complete => {
            problems += &format!(
                "\n- The pull request {url} was merged without the latest commits of {name}. Push them and open another pull request."
            );
        }
        _ => {}
    }
    // GitHub changes the base of a pull request when the one below it is merged. A person who closes the one below it has to
    // change it too.
    let is_over = |base: &str| {
        let mut found = found.iter();
        found.any(|(state, one)| one.branch == base && *state != State::Open)
    };
    if let Some(base) = &branch.base
        && pull.state == State::Open
        && **to != *base
        && !is_over(base)
    {
        problems += &format!(
            "\n- The pull request {url} goes to {to}, but segments.json says {base}. Change one of them."
        );
    }
    problems
}

/// Close the drafts of this goal that a new split has left behind. If something is in the way, `prs.json` has to stay as it
/// is, or nobody would ask about these again.
fn close_stale(
    world: &World,
    before: &[Object<PullRequest>],
    found: &[NewPullRequest],
) -> Result<(), End> {
    let now: Vec<&str> = found.iter().map(|one| &*one.url).collect();
    let comment = format!(
        "Closed because this work was split differently. It is now in {}",
        now.join(" ")
    );
    for PullRequest { url, .. } in before.iter().map(|one| &one.0) {
        if now.contains(&&**url) {
            continue;
        }
        let view = ["pr", "view", url, "--json", "state,isDraft"];
        let old: Now = gh::one(&gh::call(world, &view)?, url)?;
        // One that is ready for review is left to a person.
        if old.state == State::Open && old.is_draft {
            world.may_change();
            gh::call(world, &["pr", "close", url, "--comment", &comment])?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_owner_is_in_the_address_of_a_remote() {
        let remotes = "a\thttps://github.invalid/Me/repo.git (fetch)
b\tgit@github.invalid:you/repo.git (push) [blob:none]
c\tssh://git@github.invalid:22/they/repo (fetch)
d\tfile:///repo (fetch)
e\trepo (fetch)
f\t../repo (fetch)
";
        assert_eq!(owners(remotes.as_bytes()), ["me", "you", "they"]);
    }

    #[test]
    fn a_named_pull_request_is_in_a_repository_that_a_remote_names() {
        let remotes = "a\thttps://github.invalid/Me/repo.git (fetch)
b\tgit@github.invalid:you/other (push)
c\t../repo (fetch)
";
        let pair = |owner: &str, repo: &str| (owner.to_string(), repo.to_string());
        assert_eq!(
            repositories(remotes.as_bytes()),
            [pair("me", "repo"), pair("you", "other")]
        );
        let of = repository_of;
        assert_eq!(
            of("https://github.invalid/Me/Repo/pull/3"),
            Some(pair("me", "repo"))
        );
        assert_eq!(of("https://github.invalid/me/repo/issues/3"), None);
        assert_eq!(of("https://github.invalid/pull/3"), None);
        assert_eq!(of("https://github.invalid/me/repo/pull/"), None);
    }
}
