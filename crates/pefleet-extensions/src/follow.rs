//! Follower: who has the next move in the pull requests of goals that wait at a gate. It only reads from GitHub.
//!
//! The question names the goals, with the paths of their repositories and of their state. The pull requests are those in the
//! `prs.json` of `github/pr`. A goal without that file that reviews a pull request of somebody else names it in
//! `reviewing.json`, and `reviews` judges that one. A worker can write that file, so it only says where to look: only an address that leads to a
//! repository which is a remote here is asked about. The branches are those in `segments.json`, or that of the goal.
//!
//! A goal that cannot be judged now is left out, and the standard error says why. `github/mergeable` reads those lines too.
//! The texts never pass on what anybody has written on GitHub, because agents read them.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::answer::{Answer, End};
use crate::git::Git;
use crate::github::gh::{self, State};
use crate::json::{self, Object, given};
use crate::run;
use crate::state;
use crate::world::World;

mod reviews;

/// What is asked about each pull request. No name of a team: GitHub refuses the whole query if the login may not read it.
const FIELDS: &str = "fragment moves on PullRequest { number state isDraft headRefName headRefOid baseRefName additions deletions mergedAt reviewDecision mergeable mergeStateStatus
  isCrossRepository headRepositoryOwner { login } baseRepository { parent { nameWithOwner } } isInMergeQueue autoMergeRequest { enabledAt }
  reviewRequests(first: 20) { totalCount nodes { requestedReviewer { ... on User { login } ... on Bot { login } ... on Mannequin { login } } } }
  latestOpinionatedReviews(first: 20, writersOnly: true) { nodes { state submittedAt author { login } } }
  commits(last: 1) { nodes { commit { statusCheckRollup { state } } } } }";

/// GitHub ends a query that takes about 10 seconds, and 30 pull requests took more than 4.
const AT_ONCE: usize = 25;

/// More pull requests in `prs.json` are not what `github/pr` writes.
pub(crate) const MOST: usize = 100;

pub fn look(world: &World) -> Result<Answer, End> {
    if world
        .args()
        .first()
        .is_some_and(|arg| arg == "review-history")
    {
        let input = json::read(&world.input()?).unwrap_or_default();
        let result = input["state"]
            .as_str()
            .and_then(|s| state::Reviewing::of(Path::new(s)).history());
        return Ok(Answer::Partly(
            serde_json::json!(result).to_string().into_bytes(),
            String::new(),
        ));
    }
    if world.args().first().is_some_and(|arg| arg == "waits") {
        return waits(world);
    }
    if world.args().first().is_none_or(|first| first != "look") {
        let usage = "usage: github look, with the question as JSON on standard input";
        return Err(End::Broken(usage.into()));
    }
    let looked = follow(world, &world.input()?)?;
    let out = serde_json::to_string(&Answers {
        goals: looked.goals,
    });
    let out = out.map_err(|error| End::Broken(error.to_string()))?;
    // As jq writes it
    let out = out.replace('\u{7f}', "\\u007f");
    Ok(Answer::Partly(out.into_bytes(), looked.notes))
}

/// Batch card conditions separately so they cannot trigger gate approvals.
fn waits(world: &World) -> Result<Answer, End> {
    #[derive(Deserialize)]
    struct Batch {
        version: u8,
        repo: String,
        urls: Vec<String>,
    }
    let batch: Batch =
        serde_json::from_slice(&world.input()?).map_err(|e| End::Broken(e.to_string()))?;
    if batch.version != 1 {
        return Err(End::Broken("unknown waits version".into()));
    }
    let Some(repo) = Repo::of(&batch.repo)? else {
        return Err(End::Broken("unknown repository".into()));
    };
    let urls: BTreeSet<_> = batch
        .urls
        .into_iter()
        .filter(|url| pull_request(url).is_some_and(|place| repo.remotes.contains(&place)))
        .collect();
    let found: Vec<_> = urls
        .iter()
        .map(|url| {
            Found::Review(reviews::Asked {
                url: url.clone(),
                since: 0,
            })
        })
        .collect();
    let mut notes = String::new();
    let (_, seen) = ask_github(world, &found, &mut notes)?;
    let facts: Vec<_> = urls
        .iter()
        .filter_map(|url| reviews::facts(url, &seen))
        .collect();
    Ok(Answer::Partly(
        serde_json::json!({"version":1,"facts":facts})
            .to_string()
            .into_bytes(),
        notes,
    ))
}

/// What the follower has found out
pub struct Looked {
    pub goals: Vec<Said>,
    /// Why goals are left out, or why GitHub has not answered, one line each. A line about a goal begins with its ID and
    /// `: left out, `.
    pub notes: String,
}

/// Who has the next move in the goals of this question, which is the JSON that `look` reads. `github/mergeable` asks so.
pub fn follow(world: &World, question: &[u8]) -> Result<Looked, End> {
    let question = self::question(question)?;
    let mut notes = String::new();
    let mut repos = BTreeMap::new();
    for asked in &question {
        if !repos.contains_key(&asked.repo) {
            repos.insert(asked.repo.clone(), Repo::of(&asked.repo)?);
        }
    }
    let found: Vec<Found> = question
        .iter()
        .map(|asked| found(asked, &repos, &mut notes))
        .collect();
    let (described, reviewed) = ask_github(world, &found, &mut notes)?;
    // Before any answer, since a tool that was killed ends all of them
    let mut chosen = Vec::new();
    for found in &found {
        chosen.push(match found {
            Found::Goal(goal) => Some(choose(goal, &described)?),
            _ => None,
        });
    }

    let mut answers = Vec::new();
    for ((asked, found), chosen) in question.iter().zip(&found).zip(&chosen) {
        match (found, chosen) {
            (Found::Nothing, _) => answers.push(Said::nothing(&asked.goal)),
            (Found::Review(review), _) => match reviews::answer(&asked.goal, review, &reviewed) {
                Ok(said) => answers.push(said),
                Err(why) => notes += &format!("{}: left out, {why}\n", asked.goal),
            },
            (Found::Goal(goal), Some(chosen)) => match answer(&asked.goal, goal, chosen) {
                Ok(said) => answers.push(said),
                Err(why) => notes += &format!("{}: left out, {why}\n", asked.goal),
            },
            _ => {}
        }
    }
    Ok(Looked {
        goals: answers,
        notes,
    })
}

// --- The question ---------------------------------------------------------------------------------------------------

/// A goal as pefleet asks about it. Branch and target are checked later, so that a goal without them does not take the
/// others with it.
struct Asked {
    goal: String,
    state: String,
    repo: String,
    branch: Value,
    target: Value,
    /// The only pull request that counts, if a person has named one
    pull_request: Option<String>,
    /// Since when it is at its gate, in seconds
    since: Option<i64>,
}

fn question(input: &[u8]) -> Result<Vec<Asked>, End> {
    let wrong = || {
        let why =
            "the question has to be {\"goals\": [...]}, and each goal needs goal, state and repo";
        End::Broken(why.into())
    };
    let question = json::read(input).ok_or_else(wrong)?;
    let goals = question.get("goals").and_then(Value::as_array);
    let goals = goals.ok_or_else(wrong)?.iter().map(|goal| {
        let goal = goal.as_object()?;
        // Line by line is how the paths got into the script, so none of them may have a line break.
        let text = |key: &str| {
            let text = goal.get(key)?.as_str()?;
            let is_plain = !text.is_empty() && !text.chars().any(char::is_control);
            is_plain.then(|| text.to_string())
        };
        let value = |key: &str| goal.get(key).cloned().unwrap_or_default();
        // One that cannot be read must not let the others count.
        let pull_request = match goal.get("pull_request") {
            None | Some(Value::Null) => None,
            Some(_) => Some(text("pull_request")?),
        };
        Some(Asked {
            goal: text("goal")?,
            state: text("state")?,
            repo: text("repo")?,
            branch: value("branch"),
            target: value("target"),
            pull_request,
            since: goal.get("since").and_then(Value::as_i64),
        })
    });
    goals.collect::<Option<_>>().ok_or_else(wrong)
}

/// What git allows in a branch, roughly. A sentence is none, and agents read this name in the text.
fn name(value: &Value) -> Option<&str> {
    let name = value.as_str()?;
    let is_odd = |c: char| c.is_whitespace() || c.is_control() || "~^:?*[\\".contains(c);
    let length = name.chars().count();
    ((1..=200).contains(&length) && !name.chars().any(is_odd)).then_some(name)
}

// --- What is here ---------------------------------------------------------------------------------------------------

/// A repository of which goals are asked about. All later questions are about the commits that its branches have now, so it
/// does not matter if a branch moves meanwhile.
struct Repo {
    tips: BTreeMap<String, String>,
    /// Host and path of each remote, such as `github.com/o/r`, in small letters
    remotes: BTreeSet<String>,
}

impl Repo {
    /// `None` if git cannot read it
    fn of(path: &str) -> Result<Option<Self>, End> {
        let git = Git::of(path);
        let read = |args: &[&str]| {
            let said = git.ask(args).ok().filter(run::Output::succeeded);
            said.map(|said| String::from_utf8_lossy(&said.out).into_owned())
        };
        let format = "--format=%(objectname) %(refname)";
        let Some(tips) = read(&["for-each-ref", format, "refs/heads/"]) else {
            return Ok(None);
        };
        let Some(remotes) = read(&["remote", "-v"]) else {
            return Ok(None);
        };
        let tips = tips.lines().filter_map(|line| {
            let (oid, name) = line.split_once(' ')?;
            let name = name.strip_prefix("refs/heads/")?;
            Some((name.to_string(), oid.to_string()))
        });
        let names = ssh_names(&remotes)?;
        let remotes = remotes.lines().filter(|line| !line.is_empty());
        let remotes = remotes.filter_map(|line| remote(line, &names));
        Ok(Some(Repo {
            tips: tips.collect(),
            remotes: remotes.collect(),
        }))
    }

    /// The owners of the repositories that are remotes here
    fn owners(&self) -> BTreeSet<String> {
        let owner = |remote: &String| remote.split('/').nth(1).map(String::from);
        self.remotes.iter().filter_map(owner).collect()
    }
}

/// The host and the path of a remote, from its line in `git remote -v`. The host of an address for ssh can be a name from the
/// settings of ssh, which `names` has resolved.
fn remote(line: &str, names: &BTreeMap<String, String>) -> Option<String> {
    let address = line.split('\t').nth(1).unwrap_or_default();
    let address = without_kind(address).to_ascii_lowercase();
    let address = address.trim_end_matches('/');
    let address = address.strip_suffix(".git").unwrap_or(address);
    if let Some((host, path)) = web_address(address) {
        return Some(format!("{host}/{path}"));
    }
    let (host, path) = ssh_address(address)?;
    let host = names.get(host).map_or(host, String::as_str);
    Some(format!("{host}/{path}"))
}

/// The address without ` (fetch)` or ` (push)`, and what may follow that, such as ` [blob:none]`
fn without_kind(address: &str) -> &str {
    for (at, _) in address.match_indices(" (") {
        let rest = &address[at + 2..];
        let letters = rest.bytes().take_while(u8::is_ascii_lowercase).count();
        let Some(after) = rest[letters..].strip_prefix(')').filter(|_| letters > 0) else {
            continue;
        };
        let is_filter = after
            .strip_prefix(" [")
            .is_some_and(|after| after.ends_with(']'));
        if after.is_empty() || is_filter {
            return &address[..at];
        }
    }
    address
}

/// What follows `who@`, if the first `@` comes before any of `before`
fn without_user<'a>(address: &'a str, before: &str) -> Option<&'a str> {
    let at = address.find(|c: char| c == '@' || before.contains(c))?;
    address[at..].strip_prefix('@')
}

/// `https://[who@]host/owner/repo`
fn web_address(address: &str) -> Option<(&str, &str)> {
    let rest = address
        .strip_prefix("https://")
        .or_else(|| address.strip_prefix("http://"))?;
    [without_user(rest, "/"), Some(rest)]
        .into_iter()
        .flatten()
        .find_map(|rest| {
            let length = rest.find(['/', '@']).unwrap_or(rest.len());
            let (host, path) = rest.split_at(length);
            let path = path.strip_prefix('/')?;
            (!host.is_empty() && is_path(path)).then_some((host, path))
        })
}

/// `[ssh://][who@]host[:port]:owner/repo`, with `:` or `/` before the path
fn ssh_address(address: &str) -> Option<(&str, &str)> {
    let without_scheme = address.strip_prefix("ssh://");
    let path = |rest: &str| -> Option<usize> {
        let path = rest.strip_prefix('/').unwrap_or(rest);
        is_path(path).then_some(rest.len() - path.len())
    };
    let after_host = |rest: &str| -> Option<usize> {
        // With a port first, then without one
        let digits = rest
            .strip_prefix(':')
            .map(|after| after.bytes().take_while(u8::is_ascii_digit).count());
        let with_port = digits.filter(|digits| *digits > 0).and_then(|digits| {
            let after = rest[1 + digits..].strip_prefix([':', '/'])?;
            Some(2 + digits + path(after)?)
        });
        with_port.or_else(|| Some(1 + path(rest.strip_prefix([':', '/'])?)?))
    };
    [without_scheme, Some(address)]
        .into_iter()
        .flatten()
        .flat_map(|rest| [without_user(rest, "/"), Some(rest)])
        .flatten()
        .find_map(|rest| {
            let length = rest.find(['/', '@', ':']).unwrap_or(rest.len());
            let (host, after) = rest.split_at(length);
            let skip = after_host(after).filter(|_| !host.is_empty())?;
            Some((host, &after[skip..]))
        })
}

/// `owner/repo`
fn is_path(path: &str) -> bool {
    let mut parts = path.split('/');
    let (Some(owner), Some(repo), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !owner.is_empty() && !repo.is_empty()
}

/// For each host of an address for ssh, the host that ssh connects to, both in small letters. gh looks it up in the same way.
fn ssh_names(remotes: &str) -> Result<BTreeMap<String, String>, End> {
    let hosts: BTreeSet<&str> = remotes.lines().filter_map(ssh_host).collect();
    let mut names = BTreeMap::new();
    for host in hosts {
        let name = match run::output("ssh".as_ref(), &["-G", host]) {
            // A tool that was killed has said neither yes nor no.
            Ok(said) if said.code.is_none_or(|code| code > 128) => return Err(killed()),
            Ok(said) => {
                let out = String::from_utf8_lossy(&said.out).into_owned();
                let name = out.lines().find_map(|line| line.strip_prefix("hostname "));
                name.filter(|name| !name.is_empty())
                    .unwrap_or(host)
                    .to_string()
            }
            Err(_) => host.to_string(),
        };
        let name = name.to_ascii_lowercase();
        let name = match name.as_str() {
            "ssh.github.com" => "github.com".to_string(),
            _ => name,
        };
        names.insert(host.to_ascii_lowercase(), name);
    }
    Ok(names)
}

/// The host in a line of `git remote -v`, if the address is one for ssh
fn ssh_host(line: &str) -> Option<&str> {
    let rest = line.trim_start_matches(|c: char| !c.is_ascii_whitespace());
    let address = rest.trim_start_matches(|c: char| c.is_ascii_whitespace());
    if rest.len() == line.len() || address.len() == rest.len() {
        return None;
    }
    fn host<'a>(rest: &'a str, user_ends: &str, fits: &dyn Fn(&str) -> bool) -> Option<&'a str> {
        let is_host = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
        let tries = [without_user(rest, user_ends), Some(rest)];
        tries.into_iter().flatten().find_map(|rest| {
            let length = rest.find(|c| !is_host(c)).unwrap_or(rest.len());
            let (host, after) = rest.split_at(length);
            let starts = host.starts_with(|c: char| c.is_ascii_alphanumeric());
            (starts && fits(after)).then_some(host)
        })
    }
    if let Some(rest) = address.strip_prefix("ssh://")
        && let Some(found) = host(rest, "/", &|after| after.starts_with([':', '/']))
    {
        return Some(found);
    }
    let path_follows = |after: &str| {
        let mut chars = after.chars();
        chars.next() == Some(':') && chars.next().is_some_and(|c| c != '/')
    };
    host(address, "/:", &path_follows)
}

fn killed() -> End {
    End::Broken("a tool was killed".into())
}

// --- What a goal has ------------------------------------------------------------------------------------------------

enum Found {
    /// It has no `prs.json`, so there is nothing to follow.
    Nothing,
    LeftOut,
    Goal(Goal),
    /// It has no `prs.json`, and reviews a pull request of somebody else.
    Review(reviews::Asked),
}

/// A goal that can be asked about
struct Goal {
    branch: String,
    target: String,
    repo: String,
    split: bool,
    /// The branches of its pull requests: those of the segments, or that of the goal
    branches: Vec<String>,
    tips: BTreeMap<String, String>,
    remotes: BTreeSet<String>,
    owners: BTreeSet<String>,
    /// The addresses in `prs.json` that lead to a repository which is a remote here
    urls: BTreeSet<String>,
    diff_lines: BTreeMap<String, u64>,
}

fn found(asked: &Asked, repos: &BTreeMap<String, Option<Repo>>, notes: &mut String) -> Found {
    let prs = format!("{}/prs.json", asked.state);
    let segments = format!("{}/segments.json", asked.state);
    if !Path::new(&prs).exists() {
        return reviewing(asked, repos, notes);
    }
    let is_file = |path: &str| fs::metadata(path).is_ok_and(|about| about.is_file());
    // A goal with a named pull request is never split, whatever the worker has written.
    let split = asked.pull_request.is_none() && Path::new(&segments).exists();
    // Neither may make this wait, as a pipe would.
    if !is_file(&prs) || (split && !is_file(&segments)) {
        let why = format!("because {prs} or segments.json is no file");
        *notes += &format!("{}: left out, {why}\n", asked.goal);
        return Found::LeftOut;
    }
    match goal(asked, repos, &prs, split.then_some(&*segments)) {
        // Until github/pr has written it, there is nothing to follow.
        Some(goal)
            if asked
                .pull_request
                .as_ref()
                .is_some_and(|url| !goal.urls.contains(url)) =>
        {
            Found::Nothing
        }
        Some(goal) => Found::Goal(goal),
        None => {
            let why = format!(
                "because it has no target, {prs} or segments.json is not as expected, or its repository cannot be read"
            );
            *notes += &format!("{}: left out, {why}\n", asked.goal);
            Found::LeftOut
        }
    }
}

/// The pull request of somebody else that a goal without `prs.json` reviews, if it names one in `reviewing.json`
fn reviewing(asked: &Asked, repos: &BTreeMap<String, Option<Repo>>, notes: &mut String) -> Found {
    let file = state::Reviewing::of(Path::new(&asked.state));
    if !file.is_there() {
        return Found::Nothing;
    }
    let mut left_out = |why: String| {
        *notes += &format!("{}: left out, {why}\n", asked.goal);
        Found::LeftOut
    };
    let Some(url) = file.url() else {
        return left_out(format!("because {} is not as expected", file.path()));
    };
    let Some(Some(repo)) = repos.get(&asked.repo) else {
        return left_out("because its repository cannot be read".into());
    };
    // A worker can write the file, so only a repository that is a remote here is asked about.
    if !pull_request(&url).is_some_and(|place| repo.remotes.contains(&place)) {
        let why = format!(
            "because the pull request in {} is in no repository that is a remote here",
            file.path()
        );
        return left_out(why);
    }
    let Some(since) = asked.since else {
        return left_out("because the question does not say since when it is at its gate".into());
    };
    Found::Review(reviews::Asked { url, since })
}

fn goal(
    asked: &Asked,
    repos: &BTreeMap<String, Option<Repo>>,
    prs: &str,
    segments: Option<&str>,
) -> Option<Goal> {
    let repo = repos.get(&asked.repo)?.as_ref()?;
    let read = |path: &str| json::read(&fs::read(path).ok()?);
    let branches: Vec<Value> = match segments {
        None => vec![asked.branch.clone()],
        Some(segments) => {
            let segments = read(segments)?;
            let segments = segments.get("segments")?.as_array()?;
            let branch = |segment: &Value| {
                Some(
                    segment
                        .as_object()?
                        .get("branch")
                        .cloned()
                        .unwrap_or_default(),
                )
            };
            segments.iter().map(branch).collect::<Option<_>>()?
        }
    };
    let branches: Vec<String> = branches
        .iter()
        .map(|branch| name(branch).map(String::from))
        .collect::<Option<_>>()?;
    if branches.is_empty() {
        return None;
    }
    let (branch, target) = (name(&asked.branch)?, name(&asked.target)?);

    let prs = read(prs)?;
    let prs = prs.as_array()?;
    let urls: BTreeSet<&str> = prs
        .iter()
        .map(|one| one.get("url")?.as_str())
        .collect::<Option<_>>()?;
    if prs.len() > MOST {
        return None;
    }
    let is_remote =
        |url: &&str| pull_request(url).is_some_and(|place| repo.remotes.contains(&place));
    let is_named = |url: &&str| {
        asked
            .pull_request
            .as_deref()
            .is_none_or(|named| *url == named)
    };
    let urls = urls
        .into_iter()
        .filter(is_remote)
        .filter(is_named)
        .map(String::from);
    Some(Goal {
        branch: branch.into(),
        target: target.into(),
        repo: asked.repo.clone(),
        split: segments.is_some(),
        branches,
        tips: repo.tips.clone(),
        remotes: repo.remotes.clone(),
        owners: repo.owners(),
        urls: urls.collect(),
        diff_lines: prs
            .iter()
            .filter_map(|one| {
                Some((
                    one.get("url")?.as_str()?.into(),
                    one.get("diffLines")?.as_u64()?,
                ))
            })
            .collect(),
    })
}

/// Of `https://host/owner/repo/pull/N`: host, owner and repo, in small letters
pub(crate) fn stack_remote(repo: &str, url: &str) -> Result<Option<String>, End> {
    let Some(here) = Repo::of(repo)? else {
        return Ok(None);
    };
    Ok(pull_request(url).filter(|place| here.remotes.contains(place)))
}

pub(crate) fn pull_request(url: &str) -> Option<String> {
    if url.chars().any(char::is_whitespace) {
        return None;
    }
    let rest = url.strip_prefix("https://")?;
    let run_of =
        |text: &str, allowed: fn(u8) -> bool| text.bytes().take_while(|c| allowed(*c)).count();
    let mut length = run_of(rest, |c| {
        c.is_ascii_alphanumeric() || c == b'.' || c == b'-'
    });
    if length == 0 {
        return None;
    }
    if let Some(after) = rest[length..].strip_prefix(':') {
        let digits = run_of(after, |c| c.is_ascii_digit());
        if digits == 0 {
            return None;
        }
        length += 1 + digits;
    }
    let (host, rest) = rest.split_at(length);
    let rest = rest.strip_prefix('/')?;
    let owner = run_of(rest, |c| {
        c.is_ascii_alphanumeric() || c == b'_' || c == b'-'
    });
    let after_owner = rest[owner..].strip_prefix('/').filter(|_| owner > 0)?;
    let repo = run_of(after_owner, |c| {
        c.is_ascii_alphanumeric() || b"._-".contains(&c)
    });
    let number = after_owner[repo..]
        .strip_prefix("/pull/")
        .filter(|_| repo > 0)?;
    let is_number = number.starts_with(|c: char| ('1'..='9').contains(&c))
        && number.len() <= 9
        && number.bytes().all(|c| c.is_ascii_digit());
    let place = format!("{host}/{}/{}", &rest[..owner], &after_owner[..repo]);
    is_number.then(|| place.to_ascii_lowercase())
}

// --- What GitHub says -----------------------------------------------------------------------------------------------

/// A pull request as the query describes it. What an open one has besides is in `Open`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pull {
    number: u64,
    state: State,
    is_draft: bool,
    head_ref_name: String,
    head_ref_oid: Oid,
    base_ref_name: String,
    merge_state_status: String,
    /// A text, which is compared as a text
    #[serde(deserialize_with = "given")]
    merged_at: Option<String>,
    is_cross_repository: bool,
    /// Nobody if the fork is gone
    #[serde(deserialize_with = "given")]
    head_repository_owner: Option<Object<Login>>,
    #[serde(deserialize_with = "given")]
    base_repository: Option<Object<Repository>>,
}

/// The ID of a commit, as GitHub writes it
#[derive(Deserialize)]
#[serde(try_from = "String")]
struct Oid(String);

impl TryFrom<String> for Oid {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let is_hex = text.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'));
        match is_hex && (40..=64).contains(&text.len()) {
            true => Ok(Oid(text)),
            false => Err("no ID of a commit"),
        }
    }
}

#[derive(Deserialize)]
struct Login {
    login: String,
}

#[derive(Deserialize)]
struct Repository {
    #[serde(deserialize_with = "given")]
    parent: Option<Object<Parent>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Parent {
    name_with_owner: String,
}

/// What only an open pull request has to have. Where GitHub could add a word to a list, it is a text, and only the words
/// of the list count.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Open {
    #[serde(flatten)]
    diff: crate::github::stack::Diff,
    #[serde(deserialize_with = "given")]
    review_decision: Option<String>,
    mergeable: String,
    is_in_merge_queue: bool,
    #[serde(deserialize_with = "given")]
    auto_merge_request: Option<Map<String, Value>>,
    review_requests: Object<Requests>,
    latest_opinionated_reviews: Object<Reviews>,
    commits: Object<Commits>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Requests {
    total_count: u64,
    nodes: Vec<Option<Object<Request>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Request {
    /// `null` if GitHub could not give it, and then with an error beside it
    #[serde(deserialize_with = "given")]
    requested_reviewer: Option<Object<Reviewer>>,
}

/// A team has no login here.
#[derive(Deserialize)]
struct Reviewer {
    #[serde(default)]
    login: Option<String>,
}

#[derive(Deserialize)]
struct Reviews {
    nodes: Vec<Option<Object<Review>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Review {
    state: String,
    #[serde(deserialize_with = "given")]
    submitted_at: Option<String>,
    /// Nobody if the account is gone
    #[serde(deserialize_with = "given")]
    author: Option<Object<Login>>,
}

#[derive(Deserialize)]
struct Commits {
    nodes: Vec<Option<Object<Node>>>,
}

#[derive(Deserialize)]
struct Node {
    #[serde(deserialize_with = "given")]
    commit: Option<Object<Commit>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Commit {
    #[serde(deserialize_with = "given")]
    status_check_rollup: Option<Object<Rollup>>,
}

#[derive(Deserialize)]
struct Rollup {
    state: String,
}

/// A pull request that GitHub has described, with its address in `prs.json`
struct Described {
    url: String,
    pull: Pull,
    open: Option<Open>,
}

impl Described {
    /// It, if it is what the query asks for. If GitHub could not give a part of it, such as its checks, that would look like
    /// there being none, so then the whole pull request does not count.
    fn read(url: &str, value: &Value) -> Option<Self> {
        let pull = serde_json::from_value::<Object<Pull>>(value.clone())
            .ok()?
            .0;
        let open = match pull.state {
            State::Open => {
                let open = serde_json::from_value::<Object<Open>>(value.clone())
                    .ok()?
                    .0;
                let can_be = ["MERGEABLE", "CONFLICTING", "UNKNOWN"].contains(&&*open.mergeable);
                let decisions = ["APPROVED", "REVIEW_REQUIRED", "CHANGES_REQUESTED"];
                let decision = open.review_decision.as_deref();
                let is_decision = decision.is_none_or(|decision| decisions.contains(&decision));
                let has_commit =
                    matches!(&open.commits.nodes[..], [Some(node)] if node.commit.is_some());
                Some((can_be && is_decision && has_commit).then_some(open)?)
            }
            State::Merged => {
                pull.merged_at.as_ref()?;
                None
            }
            State::Closed => None,
        };
        Some(Described {
            url: url.into(),
            pull,
            open,
        })
    }

    /// Host, owner and repository, in small letters
    fn place(&self) -> String {
        let parts: Vec<&str> = self.url.split('/').skip(2).take(3).collect();
        parts.join("/").to_ascii_lowercase()
    }

    fn host(&self) -> &str {
        self.url.split('/').nth(2).unwrap_or_default()
    }
}

/// Ask GitHub about the pull requests of all goals at once, with a query for each host and 25 of them, and the same for
/// those that goals review
fn ask_github(
    world: &World,
    found: &[Found],
    notes: &mut String,
) -> Result<(Vec<Described>, Vec<reviews::Described>), End> {
    let goals = found.iter().filter_map(|found| match found {
        Found::Goal(goal) => Some(goal),
        _ => None,
    });
    let urls: BTreeSet<&str> = goals
        .flat_map(|goal| goal.urls.iter().map(String::as_str))
        .collect();
    let reviewed: BTreeSet<&str> = found
        .iter()
        .filter_map(|found| match found {
            Found::Review(review) => Some(review.url.as_str()),
            _ => None,
        })
        .collect();
    let mut queries: Vec<(bool, Vec<&str>, Vec<String>)> = Vec::new();
    for (is_review, urls) in [(false, urls), (true, reviewed)] {
        let mut hosts: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for url in urls {
            let host = url.split('/').nth(2).unwrap_or_default();
            hosts.entry(host).or_default().push(url);
        }
        for (host, urls) in &hosts {
            for urls in urls.chunks(AT_ONCE) {
                let call = match is_review {
                    false => query(host, urls),
                    true => reviews::query(host, urls),
                };
                queries.push((is_review, urls.to_vec(), call));
            }
        }
    }
    if queries.is_empty() {
        return Ok((vec![], vec![]));
    }
    let calls: Vec<Vec<String>> = queries.iter().map(|(_, _, call)| call.clone()).collect();
    let (mut described, mut reviewed) = (Vec::new(), Vec::new());
    // Whether GitHub has answered a query about pull requests of goals, and one about those that goals review
    let mut answered = [false, false];
    for ((is_review, urls, _), printed) in queries.iter().zip(gh::all_at_once(world, &calls)) {
        let answer = serde_json::from_slice::<Value>(&printed.out).ok();
        let answer = answer.filter(|answer| answer.get("data").is_some_and(Value::is_object));
        let Some(answer) = answer else {
            *notes += &format!("cannot ask GitHub: {}\n", printed.reason);
            continue;
        };
        answered[usize::from(*is_review)] = true;
        let read = match is_review {
            false => pulls_in(&answer, urls).map(|pulls| described.extend(pulls)),
            true => reviews::pulls_in(&answer, urls).map(|pulls| reviewed.extend(pulls)),
        };
        if read.is_none() {
            *notes += "cannot ask GitHub: unexpected answer\n";
        }
    }
    // As before the reviews: if nothing about the pull requests of goals has come, it cannot tell now.
    let asked_moves = queries.iter().any(|(is_review, _, _)| !is_review);
    if (asked_moves && !answered[0]) || !answered.iter().any(|one| *one) {
        return Err(End::Unanswered(notes.clone()));
    }
    Ok((described, reviewed))
}

/// The arguments of gh for one query, with an alias for each pull request
fn query(host: &str, urls: &[&str]) -> Vec<String> {
    let (mut variables, mut aliases) = (String::new(), String::new());
    let mut values = Vec::new();
    for (n, url) in urls.iter().enumerate() {
        variables += &format!(" $u{n}: URI!");
        aliases += &format!(" p{n}: resource(url: $u{n}) {{ ...moves }}");
        values.extend(["-f".to_string(), format!("u{n}={url}")]);
    }
    let query = format!("query=query moves({variables}) {{{aliases} }} {FIELDS}");
    let call = ["api", "graphql", "--hostname", host, "-f", &query].map(String::from);
    call.into_iter().chain(values).collect()
}

/// The pull requests in an answer that can be read. `None` if the answer is not what a query gets.
fn pulls_in(answer: &Value, urls: &[&str]) -> Option<Vec<Described>> {
    let unread = unread(answer.get("errors"))?;
    let data = answer.get("data")?.as_object()?;
    let pulls = urls.iter().enumerate().filter_map(|(n, url)| {
        let alias = format!("p{n}");
        let is_bad = |place: &Option<Value>| place.as_ref().is_none_or(|place| *place == *alias);
        if unread.iter().any(is_bad) {
            return None;
        }
        Described::read(url, data.get(&alias)?)
    });
    Some(pulls.collect())
}

/// The aliases that GitHub could not give in full, from the errors in its answer. `None` stands for an error that names no
/// place, and so can be about any of them. Only the name of a reviewer may be missing.
fn unread(errors: Option<&Value>) -> Option<Vec<Option<Value>>> {
    let errors = match errors {
        None | Some(Value::Null) => return Some(vec![]),
        Some(errors) => errors.as_array()?,
    };
    let mut unread = Vec::new();
    for error in errors {
        let path = match error {
            Value::Null => &Value::Null,
            Value::Object(error) => error.get("path").unwrap_or(&Value::Null),
            _ => return None,
        };
        match path {
            Value::Null => unread.push(None),
            Value::Array(path) if path.iter().any(|part| part == "requestedReviewer") => {}
            Value::Array(path) => {
                unread.push(path.first().filter(|first| !first.is_null()).cloned())
            }
            _ => return None,
        }
    }
    Some(unread)
}

// --- Both together --------------------------------------------------------------------------------------------------

/// What is known of a goal once GitHub has answered
struct Chosen<'a> {
    /// The first address that GitHub has not described
    unread: Option<&'a str>,
    /// The pull request of each branch, if it has one
    pulls: Vec<(&'a str, Option<&'a Described>)>,
    /// Was merged what the branch has here? For each of them
    same: Vec<bool>,
    /// Does the last segment have the same files as the branch of the goal? `None` if git cannot tell.
    whole: Option<bool>,
}

fn choose<'a>(goal: &'a Goal, described: &'a [Described]) -> Result<Chosen<'a>, End> {
    let ours: Vec<&Described> = described
        .iter()
        .filter(|one| goal.urls.contains(&one.url))
        .collect();
    let unread = goal
        .urls
        .iter()
        .find(|url| !ours.iter().any(|one| one.url == **url));
    // An open one counts more than a merged one, and that more than a closed one, as for github/pr. One from the fork of a
    // stranger can have a branch of the same name.
    let pull_of = |branch: &str| {
        let is_ours = |one: &&&Described| {
            let owner = one.pull.head_repository_owner.as_ref();
            let owner = owner
                .map(|owner| owner.login.to_ascii_lowercase())
                .unwrap_or_default();
            one.pull.head_ref_name == branch
                && (!one.pull.is_cross_repository || goal.owners.contains(&owner))
        };
        let rank = |one: &&&Described| {
            let state = match one.pull.state {
                State::Open => 0,
                State::Merged => 1,
                State::Closed => 2,
            };
            (state, std::cmp::Reverse(one.pull.number))
        };
        ours.iter().filter(is_ours).min_by_key(rank).copied()
    };
    let pulls: Vec<(&str, Option<&Described>)> = goal
        .branches
        .iter()
        .map(|branch| (&**branch, pull_of(branch)))
        .collect();
    let mut chosen = Chosen {
        unread: unread.map(String::as_str),
        same: vec![false; pulls.len()],
        whole: Some(false),
        pulls,
    };
    if chosen.unread.is_some() {
        return Ok(chosen);
    }
    // A commit that is not here proves nothing.
    let git = Git::of(&goal.repo);
    for (n, (branch, pull)) in chosen.pulls.iter().enumerate() {
        let Some(pull) = pull.filter(|pull| pull.pull.state == State::Merged) else {
            continue;
        };
        let Some(tip) = goal.tips.get(*branch) else {
            continue;
        };
        let head = &pull.pull.head_ref_oid.0;
        chosen.same[n] = tip == head || {
            let said = git.ask(&["merge-base", "--is-ancestor", tip, head])?;
            match said.code {
                None => return Err(killed()),
                Some(code) if code > 128 => return Err(killed()),
                Some(code) => code == 0,
            }
        };
    }
    let last = chosen.pulls.last().and_then(|(_, pull)| *pull);
    if goal.split && last.is_some_and(|last| last.pull.state == State::Merged) {
        let tips = (
            goal.tips.get(&goal.branch),
            goal.branches.last().and_then(|last| goal.tips.get(last)),
        );
        if let (Some(all), Some(last)) = tips {
            let tree = |tip: &String| git.tree(tip.as_ref()).ok().flatten();
            chosen.whole = match (tree(all), tree(last)) {
                (Some(all), Some(last)) => Some(all == last),
                _ => None,
            };
        }
    }
    Ok(chosen)
}

// --- Who has the next move ------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Next {
    /// Whoever runs the queue has to do something other than the merge.
    You,
    /// Only the merge is missing.
    Merge,
    /// Something is broken that the worker can repair.
    Worker,
    /// Somebody else has to do something, or a machine.
    Others,
    /// Everything is merged, and it is what the goal has here.
    Over,
    /// GitHub is still computing whether it can be merged.
    Unknown,
}

impl Next {
    fn word(self) -> &'static str {
        match self {
            Next::You => "you",
            Next::Merge => "merge",
            Next::Worker => "worker",
            Next::Others => "others",
            Next::Over => "over",
            Next::Unknown => "unknown",
        }
    }
}

/// The next move in one pull request
struct Move {
    next: Next,
    /// A name for what is new in it. The same thing has the same name each time.
    news: Option<String>,
    text: String,
}

fn moved(next: Next, news: impl Into<Option<String>>, text: String) -> Move {
    let news = news.into();
    Move { next, news, text }
}

/// Who has the next move in a goal. `Err` says why it is left out.
fn answer(name: &str, goal: &Goal, chosen: &Chosen) -> Result<Said, String> {
    if let Some(url) = chosen.unread {
        return Err(format!("because {url} cannot be read"));
    }
    if chosen.whole.is_none() {
        return Err("because git cannot read its branches".into());
    }
    let each: Vec<(Option<&str>, Move)> = (0..chosen.pulls.len())
        .map(|n| {
            (
                chosen.pulls[n].1.map(|one| &*one.url),
                judged(goal, chosen, n),
            )
        })
        .collect();
    if each.iter().any(|(_, one)| one.next == Next::Unknown) {
        return Err(
            "because GitHub is still computing whether a pull request can be merged".into(),
        );
    }
    let order = [
        Next::You,
        Next::Merge,
        Next::Worker,
        Next::Others,
        Next::Over,
    ];
    let next = order
        .into_iter()
        .find(|next| each.iter().any(|(_, one)| one.next == *next));
    let next = next.ok_or("because nobody has a move")?;
    let those: Vec<&(Option<&str>, Move)> =
        each.iter().filter(|(_, one)| one.next == next).collect();
    let n = each.len();
    let text = if n == 1 {
        those[0].1.text.clone()
    } else if next == Next::Over {
        format!("all {n} are merged")
    } else {
        let merged = chosen
            .pulls
            .iter()
            .filter(|(_, pull)| pull.is_some_and(|pull| pull.pull.state == State::Merged));
        let texts: Vec<&str> = those.iter().map(|(_, one)| &*one.text).collect();
        format!("{} of {n} merged; {}", merged.count(), texts.join("; "))
    };
    let commit = match next {
        Next::Over => Some(
            goal.tips
                .get(&goal.branch)
                .ok_or("because its branch is not here")?
                .clone(),
        ),
        _ => None,
    };
    Ok(Said {
        goal: name.into(),
        next: Some(next.word()),
        text,
        url: those.iter().find_map(|(url, _)| *url).map(String::from),
        news: those
            .iter()
            .filter_map(|(_, one)| one.news.clone())
            .collect(),
        commit,
    })
}

/// The first condition that fits decides about a pull request. Those about a merged one need the others of the goal.
fn judged(goal: &Goal, chosen: &Chosen, n: usize) -> Move {
    let (branch, pull) = chosen.pulls[n];
    let Some(one) = pull else {
        let text = format!("{branch} has no pull request that belongs to a remote here");
        return moved(Next::You, format!("missing:{branch}"), text);
    };
    let pr = &one.pull;
    let number = pr.number;
    // What it goes into, if that is the branch of another one of the goal
    let base = chosen.pulls.iter().find_map(|(other, pull)| {
        let pull = pull.filter(|_| *other != branch && *other == pr.base_ref_name)?;
        (!pull.pull.is_cross_repository && pull.place() == one.place()).then_some(pull)
    });
    match pr.state {
        State::Closed => {
            let text = format!("#{number} was closed without a merge");
            return moved(Next::You, format!("closed:{number}"), text);
        }
        State::Open => {
            let below = base.filter(|base| base.pull.state == State::Open);
            let open = one
                .open
                .as_ref()
                .expect("an open one has what an open one has");
            if let Some(old) = base.filter(|base| base.pull.state == State::Merged) {
                let merged = old.pull.number;
                return moved(
                    Next::You,
                    format!("base:{number}@{merged}"),
                    format!(
                        "#{number} still targets the branch of merged #{merged}. Check its base before merging"
                    ),
                );
            }
            let merged_below = chosen.pulls[..n].iter().rev().find_map(|(_, lower)| {
                lower.filter(|lower| {
                    lower.pull.state == State::Merged && lower.place() == one.place()
                })
            });
            if let Some(lower) = merged_below
                && let Some(text) = open
                    .diff
                    .warning(number, goal.diff_lines.get(&one.url).copied())
            {
                return moved(
                    Next::You,
                    format!("diff:{number}@{}", lower.pull.number),
                    text,
                );
            }
            let next = open_move(pr, open, below.map(|below| below.pull.number), &goal.target);
            // Waiting for a reviewer should not hide a conflict after a merge.
            if merged_below.is_some()
                && open.mergeable == "CONFLICTING"
                && next.next == Next::Others
            {
                return conflict(number);
            }
            return next;
        }
        State::Merged => {}
    }
    // Somebody can have a fork of their own as a remote, beside the repository that the work is meant for.
    let parent = pr
        .base_repository
        .as_ref()
        .and_then(|repository| repository.parent.as_ref());
    let parent = parent
        .map(|parent| &*parent.name_with_owner)
        .filter(|name| !name.is_empty());
    if parent.is_some_and(|parent| {
        goal.remotes
            .contains(&format!("{}/{parent}", one.host()).to_ascii_lowercase())
    }) {
        let text = format!("#{number} was merged, but only into a fork");
        return moved(Next::You, format!("stray:{number}"), text);
    }
    // What went into the branch of another one gets further only if that one was merged after it, or still can be.
    let is_before =
        |base: &Described| base.pull.state == State::Merged && base.pull.merged_at < pr.merged_at;
    if pr.base_ref_name != goal.target && base.is_none_or(is_before) {
        let text = format!(
            "#{number} was merged, but that did not bring it to {}",
            goal.target
        );
        return moved(Next::You, format!("stray:{number}"), text);
    }
    let is_last = n == chosen.pulls.len() - 1;
    if !chosen.same[n] || (goal.split && is_last && chosen.whole != Some(true)) {
        let text = format!("#{number} was merged, but not with what is here");
        return moved(Next::You, format!("left:{number}"), text);
    }
    moved(
        Next::Over,
        format!("over:{number}"),
        format!("#{number} is merged"),
    )
}

fn conflict(number: u64) -> Move {
    moved(
        Next::Worker,
        format!("conflict:{number}"),
        format!("#{number} conflicts with its base"),
    )
}

fn open_move(pr: &Pull, open: &Open, below: Option<u64>, target: &str) -> Move {
    let number = pr.number;
    let n = format!("#{number}");
    let requests = &open.review_requests;
    let asked: Vec<&str> = requests
        .nodes
        .iter()
        .flatten()
        .filter_map(|node| node.requested_reviewer.as_ref()?.login.as_deref())
        .collect();
    let total = i128::from(requests.total_count);
    let reviews = open.latest_opinionated_reviews.nodes.iter().flatten();
    let said: Vec<(&Review, &str)> = reviews
        .filter_map(|review| Some((&review.0, &*review.author.as_ref()?.login)))
        .collect();
    let wants: Vec<&(&Review, &str)> = said
        .iter()
        .filter(|(review, login)| review.state == "CHANGES_REQUESTED" && !asked.contains(login))
        .collect();
    let approved = said.iter().any(|(review, _)| review.state == "APPROVED");
    let node = open.commits.nodes[0]
        .as_ref()
        .and_then(|node| node.commit.as_ref());
    let checks = node
        .and_then(|commit| commit.status_check_rollup.as_ref())
        .map(|rollup| &*rollup.state);
    let decision = open.review_decision.as_deref();
    let needs_review = matches!(decision, Some("REVIEW_REQUIRED" | "CHANGES_REQUESTED"));

    if !wants.is_empty() {
        let latest = wants
            .iter()
            .map(|(review, _)| review.submitted_at.as_deref())
            .max()
            .flatten();
        let names: Vec<&str> = wants.iter().map(|(_, login)| *login).collect();
        let verb = if wants.len() == 1 { "wants" } else { "want" };
        let text = format!("{} {verb} changes on {n}", who(&names, names.len() as i128));
        return moved(
            Next::You,
            format!("changes:{number}@{}", latest.unwrap_or("null")),
            text,
        );
    }
    if pr.is_draft {
        return moved(
            Next::You,
            format!("draft:{number}"),
            format!("{n} is a draft"),
        );
    }
    if needs_review && total == 0 {
        let text = format!("{n} needs a review, and nobody is asked for one");
        return moved(Next::You, format!("unasked:{number}"), text);
    }
    if needs_review || (decision.is_none() && total > 0 && !approved) {
        let text = format!("{n} waits for a review by {}", who(&asked, total));
        return moved(Next::Others, None, text);
    }
    if open.is_in_merge_queue {
        return moved(Next::Others, None, format!("{n} merges by itself"));
    }
    if open.mergeable == "CONFLICTING" {
        return conflict(number);
    }
    if matches!(checks, Some("FAILURE" | "ERROR")) {
        return moved(
            Next::Worker,
            format!("checks:{number}"),
            format!("checks fail on {n}"),
        );
    }
    if open.auto_merge_request.is_some() {
        return moved(Next::Others, None, format!("{n} merges by itself"));
    }
    if matches!(checks, Some("PENDING" | "EXPECTED")) {
        return moved(Next::Others, None, format!("checks run on {n}"));
    }
    let status = &*pr.merge_state_status;
    if ["CLEAN", "HAS_HOOKS", "UNSTABLE"].contains(&status) {
        if let Some(below) = below {
            return moved(Next::Others, None, format!("{n} comes after #{below}"));
        }
        if pr.base_ref_name != target {
            let text = format!("{n} can be merged, but that would not bring it to {target}");
            return moved(Next::You, format!("base:{number}"), text);
        }
        let yet = match total {
            0 => String::new(),
            1 => format!(", but {} has not reviewed it yet", who(&asked, total)),
            _ => format!(", but {} have not reviewed it yet", who(&asked, total)),
        };
        return moved(
            Next::Merge,
            format!("merge:{number}"),
            format!("{n} can be merged{yet}"),
        );
    }
    if status == "UNKNOWN" {
        return moved(Next::Unknown, None, String::new());
    }
    let status = status
        .to_ascii_lowercase()
        .replace(|c: char| !c.is_ascii_lowercase() && c != '_', "");
    let text = format!("GitHub does not let {n} be merged yet ({status})");
    moved(Next::You, format!("blocked:{number}"), text)
}

/// Who they are, of `total`. The others are teams, which have no name here.
fn who(names: &[&str], total: i128) -> String {
    let first = names.first().copied();
    if total == 1 {
        first.unwrap_or("a team").to_string()
    } else if names.is_empty() {
        format!("{total} teams")
    } else if total == 2 {
        let second = names.get(1).copied().unwrap_or("a team");
        format!("{} and {second}", names[0])
    } else {
        format!("{} and {} others", names[0], total - 1)
    }
}

// --- The answer -----------------------------------------------------------------------------------------------------

#[derive(Serialize)]
struct Answers {
    goals: Vec<Said>,
}

/// What is said about a goal, with the keys in the order of the script
#[derive(Serialize)]
pub struct Said {
    goal: String,
    /// `None` if there is nothing to follow, because the goal has no `prs.json`
    pub next: Option<&'static str>,
    /// Why, in one line
    pub text: String,
    /// Where that is to be done
    pub url: Option<String>,
    news: Vec<String>,
    /// With over, the commit of the goal's branch that was found to be merged
    commit: Option<String>,
}

impl Said {
    fn nothing(goal: &str) -> Self {
        Said {
            goal: goal.into(),
            next: None,
            text: String::new(),
            url: None,
            news: vec![],
            commit: None,
        }
    }
}
