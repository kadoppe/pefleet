//! For a person: may a pull request of the goal be merged now, at which commit, and if not, why? It only reads from GitHub.
//!
//! The follower says first which pull request is next. GitHub is asked again about that one, for all that a permission rests
//! on, and git about what is here. The first condition that fits decides, as in `docs/OPERATING.md`. `github/merge` asks this
//! too, and merges only the commit that it names.

use std::ffi::OsString;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::gh::{self, Word};
use crate::answer::{Answer, End};
use crate::follow;
use crate::git::{Git, local};
use crate::json::{self, Object, given};
use crate::world::{Setting, World};
use crate::{run, state};

const BOTS: &str = "PEFLEET_GITHUB_MERGE_BOTS";
const METHOD: &str = "PEFLEET_GITHUB_MERGE_METHOD";
const UNCHECKED: &str = "PEFLEET_GITHUB_MERGE_UNCHECKED";
pub const RETRY_SECS: &str = "PEFLEET_GITHUB_RETRY_SECS";
pub const SETTINGS: &[Setting] = &[
    (BOTS, ""),
    (METHOD, ""),
    (UNCHECKED, "0"),
    (RETRY_SECS, "2"),
];

/// No name of a team: GitHub refuses the whole query if the login may not read it.
const QUERY: &str = "query mergeable($url: URI!) { resource(url: $url) { ... on PullRequest {
  id number state isDraft headRefName headRefOid baseRefName reviewDecision mergeable mergeStateStatus viewerDidAuthor isMergeQueueEnabled
  baseRepository { mergeCommitAllowed squashMergeAllowed rebaseMergeAllowed }
  reviewRequests(first: 20) { totalCount nodes { requestedReviewer { ... on User { login } ... on Bot { login } ... on Mannequin { login } } } }
  latestOpinionatedReviews(first: 100, writersOnly: true) { totalCount nodes { state submittedAt author { __typename login } commit { oid } } }
  commits(last: 1) { nodes { commit { oid statusCheckRollup { state } } } } } } }";

/// An older GitHub Enterprise does not know this field, and would refuse the whole query above.
const STACK: &str = "query stack($url: URI!) { resource(url: $url) { ... on PullRequest { stack { __typename } } } }";

/// pefleet ends this after `PEFLEET_EXTENSION_TIMEOUT_SECS`, and `github/merge` still has to merge within them.
const TRIES: u32 = 5;
const NO_TRY_AFTER_SECS: u64 = 25;

/// What it has found out
pub enum Looked {
    /// Everything is merged.
    Over,
    May(May),
}

/// A pull request that may be merged now
pub struct May {
    pub url: String,
    /// The ID of the pull request on GitHub
    pub id: String,
    pub number: u64,
    /// The commit that may be merged, and no other
    pub commit: String,
    /// MERGE, SQUASH or REBASE
    pub method: &'static str,
    /// Why, the reasons to hesitate, and the address, one in each line
    pub text: String,
    /// Is it in a stack on GitHub? Then only the asynchronous merge takes it.
    pub stacked: bool,
}

impl May {
    /// What `github/merge` needs as its permission
    pub fn key(&self) -> String {
        format!("{}@{}", self.number, self.commit)
    }
}

pub fn run(world: &World) -> Result<Answer, End> {
    let args = world.args();
    let json = match args.first().map(OsString::as_os_str) {
        None => false,
        Some(arg) if arg.is_empty() => false,
        Some(arg) if arg == "--json" => true,
        Some(_) => return Err(broken("usage: github/mergeable [--json]")),
    };
    answer(world, json)
}

/// The answer, as text or as JSON. Agents read all of this, so no title, description or comment is in it.
pub fn answer(world: &World, json: bool) -> Result<Answer, End> {
    let out = match (look(world)?, json) {
        (Looked::Over, false) => b"everything is merged".to_vec(),
        (Looked::Over, true) => {
            json::as_jq_writes(&json!({"key": null, "text": "everything is merged"}))
        }
        (Looked::May(may), json) => {
            let above = above(world, &may.url);
            let mut text = may.text.clone();
            if let Some(keys) = above.as_ref().filter(|keys| !keys.is_empty()) {
                // Before the address, which stays the last line
                let (why, address) = text.rsplit_once('\n').unwrap_or((&text, ""));
                let line = format!(
                    "Above it, to be merged after it at these commits: {}",
                    keys.join(", ")
                );
                text = format!("{why}\n{line}\n{address}");
            }
            match json {
                false => format!("may-merge: {}\n{text}", may.key()).into_bytes(),
                true => json::as_jq_writes(&Said {
                    key: may.key(),
                    url: &may.url,
                    id: &may.id,
                    number: may.number,
                    commit: &may.commit,
                    method: may.method,
                    text: &text,
                    above,
                }),
            }
        }
    };
    Ok(Answer::Says(out))
}

/// The answer with `--json`, with the keys in the order of the script
#[derive(Serialize)]
struct Said<'a> {
    key: String,
    url: &'a str,
    id: &'a str,
    number: u64,
    commit: &'a str,
    method: &'a str,
    text: &'a str,
    /// The pull requests above it that are open, as the permissions for them would be. `null` if GitHub did not say
    above: Option<Vec<String>>,
}

/// One that is open above the pull request that is next
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Above {
    number: u64,
    state: gh::State,
    head_ref_oid: Oid,
}

const ABOVE: &str = "query above($url: URI!) { resource(url: $url) { ... on PullRequest { number state headRefOid } } }";

/// The pull requests of the goal above the one at this address that are still open, each as the permission for it would
/// be, lowest first. They are merged after it, one by one, and each only at this commit. `None` if GitHub does not say
/// it for each: this is only shown, and changes nothing about the one that is next.
fn above(world: &World, url: &str) -> Option<Vec<String>> {
    let all = state::pull_requests(world).ok()??;
    let at = all.iter().position(|one| one.url == url)?;
    let mut keys = vec![];
    for one in &all[at + 1..] {
        let said = gh::graphql_output(world, &one.url, ABOVE, &[("url", &one.url)]);
        let answer: Value = serde_json::from_slice(&said.out).ok()?;
        if !answer.get("errors").unwrap_or(&Value::Null).is_null() {
            return None;
        }
        let pull = answer.get("data")?.get("resource")?.clone();
        let pull = serde_json::from_value::<Object<Above>>(pull).ok()?.0;
        match pull.state {
            gh::State::Open => keys.push(format!("{}@{}", pull.number, pull.head_ref_oid.0)),
            gh::State::Merged => {}
            // Its work would be missing, and the list would not show it. The follower says so before this, as things are.
            gh::State::Closed => return None,
        }
    }
    Some(keys)
}

/// May a pull request of the goal be merged now?
pub fn look(world: &World) -> Result<Looked, End> {
    let rules = Rules::read(world)?;
    let (Some(repo), Some(branch)) = (world.repo(), world.own_branch()) else {
        return Err(person(
            "only a goal with a branch of its own has something to merge",
        ));
    };
    // With a guessed one, the answer could be wrong without an error.
    let Some(target) = world.target() else {
        return Err(person(
            "pefleet has not noted which branch the work of this goal goes into",
        ));
    };
    let (repo, branch) = (repo.to_string_lossy(), branch.to_string_lossy());
    let target = target.to_string_lossy();
    let question = question(world, &repo, &branch, &target);

    let start = Instant::now();
    let mut computing = None;
    let mut found = None;
    for n in 1..=TRIES {
        if n > 1 {
            if start.elapsed().as_secs() >= NO_TRY_AFTER_SECS {
                break;
            }
            run::sleep(&world.setting(RETRY_SECS));
        }
        computing = None;
        let url = match follow_up(world, &question)? {
            Next::Over => return Ok(Looked::Over),
            Next::Computing(text) => {
                computing = Some(text);
                continue;
            }
            Next::Pull(url) => url,
        };
        match ask_github(world, &url)? {
            Described::Computing(text) => computing = Some(text),
            Described::Ready(pull, stacked) => {
                found = Some((url, pull, stacked));
                break;
            }
        }
    }
    let Some((url, pull, stacked)) = found.filter(|_| computing.is_none()) else {
        return Err(End::Later(computing.unwrap_or_default()));
    };

    let git = Git::of(&repo);
    let here = compare(&git, &pull)?;
    let yes = judge(&pull, here, &target, &rules)?;
    let head = &pull.head_ref_oid.0;
    let mut text = yes.text;
    if stacked {
        text += "\nIt is in a stack on GitHub, so GitHub merges it in the background.";
    }
    if let Some((login, commit)) = yes.approval {
        text += "\n";
        text += &since(&git, login, commit, head);
    }
    // A fix may have gone only into the last segment, so this is nothing but a reason to look.
    if state::Split::of(world)?.last_branch()?.as_deref() == Some(&*pull.head_ref_name) {
        let all = local(OsString::from(&*branch).as_os_str());
        let all = all.to_string_lossy();
        let args = ["diff", "--quiet", "--no-ext-diff", &all, head, "--"];
        match git.ask(&args).ok().and_then(|said| said.code) {
            Some(0) => {}
            Some(1) => {
                text += &format!(
                    "\n{branch} has other files than this last pull request. Look whether something is missing."
                )
            }
            _ => {
                text += &format!(
                    "\nNobody can tell whether this last pull request has everything that is on {branch}."
                )
            }
        }
    }
    text += "\n";
    text += &url;
    Ok(Looked::May(May {
        url,
        id: pull.id.to_string(),
        number: pull.number,
        commit: head.clone(),
        method: yes.method,
        text,
        stacked,
    }))
}

fn person(text: &str) -> End {
    End::Person(text.as_bytes().to_vec())
}

fn broken(text: &str) -> End {
    End::Broken(text.into())
}

// --- The settings ---------------------------------------------------------------------------------------------------

struct Rules {
    /// The bots whose approval counts, in small letters and without `[bot]`
    named: Vec<String>,
    /// The way to merge that the person has chosen
    method: Option<&'static str>,
    /// May a pull request without any checks be merged?
    unchecked: bool,
}

impl Rules {
    fn read(world: &World) -> Result<Self, End> {
        let method = match world.setting(METHOD).to_str() {
            Some("") => None,
            Some("merge") => Some("merge"),
            Some("squash") => Some("squash"),
            Some("rebase") => Some("rebase"),
            _ => {
                return Err(broken(
                    "PEFLEET_GITHUB_MERGE_METHOD has to be merge, squash, rebase or empty",
                ));
            }
        };
        let bots = world.setting(BOTS);
        let named = bots.to_string_lossy().split_whitespace().map(bot).collect();
        Ok(Rules {
            named,
            method,
            unchecked: world.setting(UNCHECKED) == "1",
        })
    }

    fn names(&self, login: &str) -> bool {
        self.named.contains(&bot(login))
    }
}

/// The name of a bot, as GitHub writes it in one place and people in another
fn bot(name: &str) -> String {
    let name = name.to_ascii_lowercase();
    name.strip_suffix("[bot]").unwrap_or(&name).to_string()
}

// --- The follower ---------------------------------------------------------------------------------------------------

/// The goal as the follower is asked about it, in the form of the script: a variable that is not set is `null`.
pub(super) fn question(world: &World, repo: &str, branch: &str, target: &str) -> Vec<u8> {
    let text = |value: Option<OsString>| value.map(|value| value.to_string_lossy().into_owned());
    let state = world
        .state()
        .ok()
        .map(|state| state.to_string_lossy().into_owned());
    let goal = json!({"goal": text(world.goal()), "gate": text(world.step()), "since": 0, "branch": branch,
        "target": target, "repo": repo, "worktree": text(world.worktree()), "state": state,
        "pull_request": world.pull_request()});
    json!({ "goals": [goal] }).to_string().into_bytes()
}

/// What the follower says about the goal
pub(super) enum Next {
    Over,
    /// This pull request is next, and only its merge is missing.
    Pull(String),
    /// GitHub has not computed yet whether it can be merged.
    Computing(String),
}

/// Ask the follower first. It knows which pull requests belong to the goal, and which one is next. Every other answer is the
/// end.
pub(super) fn follow_up(world: &World, question: &[u8]) -> Result<Next, End> {
    let looked = match follow::follow(world, question) {
        Ok(looked) => looked,
        Err(End::Unanswered(why)) => return Err(End::Later(last_line(&why).into())),
        Err(End::Broken(why)) => {
            let why = format!("follow/github is broken: {}", last_line(&why));
            return Err(End::Broken(why));
        }
        Err(other) => return Err(other),
    };
    let said = looked.goals.first();
    let next = said.map_or("unknown", |said| said.next.unwrap_or("nothing"));
    if next == "over" {
        return Ok(Next::Over);
    }
    if state::says_something(world, "before-merge.md")? {
        return Err(person(
            "before-merge.md in the directory of the goal says what a person has to do first. Remove it when that is done",
        ));
    }
    let Some(said) = said else {
        let text = left_out(&looked.notes);
        if text.contains("GitHub is still computing") {
            return Ok(Next::Computing(text));
        }
        let text = Some(text).filter(|text| !text.is_empty());
        return Err(End::Later(text.unwrap_or_else(|| "cannot tell now".into())));
    };
    match next {
        "merge" => match said.url.as_deref().filter(|url| !url.is_empty()) {
            Some(url) => Ok(Next::Pull(url.into())),
            None => Err(broken("follow/github names no pull request")),
        },
        "nothing" => Err(person(
            "there is nothing to merge, because the goal has no prs.json",
        )),
        "you" => Err(person(&said.text)),
        "worker" | "others" => Err(End::Later(said.text.clone())),
        other => Err(End::Broken(format!(
            "follow/github has an unknown answer: {other}"
        ))),
    }
}

/// The last line, as `tail -1` gives it
fn last_line(text: &str) -> &str {
    text.lines().last().unwrap_or_default()
}

/// Why the goal was left out, from the last line about a goal in the notes of the follower
fn left_out(notes: &str) -> String {
    let mut why = notes.lines().filter_map(|line| {
        let first = line.find(' ')?;
        line[..first].strip_suffix(':')?;
        line[first - 1..].strip_prefix(": left out, ")
    });
    why.next_back()
        .map(|why| format!("cannot tell now, {why}"))
        .unwrap_or_default()
}

// --- GitHub ---------------------------------------------------------------------------------------------------------

/// The ID of a commit, as GitHub writes it
#[derive(Deserialize)]
#[serde(try_from = "String")]
struct Oid(String);

impl TryFrom<String> for Oid {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let is_hex = text.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'));
        match is_hex && [40, 64].contains(&text.len()) {
            true => Ok(Oid(text)),
            false => Err("no ID of a commit"),
        }
    }
}

/// What GitHub says about the pull request. Where the script has a closed list of words, so has a type here.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pull {
    id: Word,
    number: u64,
    state: Word,
    is_draft: bool,
    head_ref_name: Word,
    head_ref_oid: Oid,
    base_ref_name: Word,
    /// `None` if no review is required
    #[serde(deserialize_with = "given")]
    review_decision: Option<Decision>,
    mergeable: Merge,
    /// No list: GitHub adds words, and a new one is a reason to say no, with its name
    merge_state_status: Word,
    viewer_did_author: bool,
    is_merge_queue_enabled: bool,
    base_repository: Object<Ways>,
    review_requests: Object<Requests>,
    latest_opinionated_reviews: Object<Reviews>,
    commits: Object<Commits>,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Decision {
    Approved,
    ReviewRequired,
    ChangesRequested,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Merge {
    Mergeable,
    Conflicting,
    /// GitHub computes the answer only when it is asked.
    Unknown,
}

/// Which ways to merge the repository allows
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Ways {
    merge_commit_allowed: bool,
    squash_merge_allowed: bool,
    rebase_merge_allowed: bool,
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
    /// `null` if the login may not read it, and then with an error beside it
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
#[serde(rename_all = "camelCase")]
struct Reviews {
    total_count: u64,
    nodes: Vec<Object<Review>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Review {
    state: Word,
    submitted_at: Word,
    /// Nobody if the account is gone
    #[serde(deserialize_with = "given")]
    author: Option<Object<Author>>,
    #[serde(deserialize_with = "given")]
    commit: Option<Object<Reviewed>>,
}

#[derive(Deserialize)]
struct Author {
    /// User, Bot, Mannequin and so on
    #[serde(rename = "__typename")]
    kind: Word,
    login: String,
}

#[derive(Deserialize)]
struct Reviewed {
    oid: String,
}

#[derive(Deserialize)]
struct Commits {
    nodes: Vec<Object<Node>>,
}

#[derive(Deserialize)]
struct Node {
    commit: Object<Last>,
}

/// The last commit of the pull request
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Last {
    oid: Word,
    /// `None` if it has no checks
    #[serde(deserialize_with = "given")]
    status_check_rollup: Option<Object<Rollup>>,
}

/// No list: GitHub adds states.
#[derive(Deserialize)]
struct Rollup {
    state: String,
}

/// What GitHub has said about the pull request
enum Described {
    /// It, and whether it is in a stack on GitHub
    Ready(Box<Pull>, bool),
    /// GitHub has not computed yet whether it can be merged.
    Computing(String),
}

/// Ask GitHub about the pull request at this address. gh also fails if only a part of the answer is missing, so what it has
/// printed decides.
fn ask_github(world: &World, url: &str) -> Result<Described, End> {
    let said = gh::graphql_output(world, url, QUERY, &[("url", url)]);
    let pull = read_pull(&said.out).ok_or_else(|| unanswered(&said.err, url))?;
    if pull.mergeable == Merge::Unknown || &*pull.merge_state_status == "UNKNOWN" {
        let text = format!("GitHub is still computing whether {url} can be merged");
        return Ok(Described::Computing(text));
    }
    let said = gh::graphql_output(world, url, STACK, &[("url", url)]);
    let stacked = read_stack(&said.out).ok_or_else(|| unanswered(&said.err, url))?;
    Ok(Described::Ready(Box::new(pull), stacked))
}

/// No answer, for the reason that gh gives
fn unanswered(err: &str, url: &str) -> End {
    let why = gh::said_why(err).map(String::from);
    let why = why.unwrap_or_else(|| format!("unexpected answer about {url}"));
    End::Later(format!("cannot ask GitHub: {why}"))
}

/// The pull request in the answer. Only the name of a reviewer may be missing, because the login may not be allowed to read
/// it. Everything else has to be there.
fn read_pull(out: &[u8]) -> Option<Pull> {
    let answer: Value = serde_json::from_slice(out).ok()?;
    let answer = answer.as_object()?;
    let is_about_a_reviewer = |error: &Value| {
        let path = error.as_object().and_then(|error| error.get("path"));
        let path = path.and_then(Value::as_array);
        path.is_some_and(|path| path.iter().any(|part| part == "requestedReviewer"))
    };
    match answer.get("errors") {
        None | Some(Value::Null) => {}
        Some(Value::Array(errors)) if errors.iter().all(is_about_a_reviewer) => {}
        Some(_) => return None,
    }
    let pull = answer.get("data")?.get("resource")?.clone();
    let pull = serde_json::from_value::<Object<Pull>>(pull).ok()?.0;
    (pull.commits.nodes.len() == 1).then_some(pull)
}

/// Is the pull request in a stack on GitHub? A GitHub that does not know the field says so, and that means no.
fn read_stack(out: &[u8]) -> Option<bool> {
    let answer: Value = serde_json::from_slice(out).ok()?;
    let errors = answer.get("errors").unwrap_or(&Value::Null);
    let is_unknown = |error: &Value| {
        let about = error.get("extensions");
        let is =
            |key: &str, word: &str| about.and_then(|about| about.get(key)) == Some(&json!(word));
        is("code", "undefinedField") && is("fieldName", "stack")
    };
    if let Value::Array(errors) = errors
        && !errors.is_empty()
        && errors.iter().all(is_unknown)
    {
        return Some(false);
    }
    if !errors.is_null() {
        return None;
    }
    let resource = answer.get("data")?.get("resource")?.as_object()?;
    Some(!resource.get("stack")?.is_null())
}

// --- What is here ---------------------------------------------------------------------------------------------------

/// Does the pull request have everything that its branch has here?
#[derive(Clone, Copy, Debug, PartialEq)]
enum Here {
    All,
    /// The branch is not here any more.
    Gone,
    /// The pull request has a commit that is not here, which proves nothing.
    Unknown,
    /// The branch has commits that the pull request lacks.
    Ahead,
}

fn compare(git: &Git, pull: &Pull) -> Result<Here, End> {
    let (branch, head) = (&*pull.head_ref_name, &*pull.head_ref_oid.0);
    let Some(tip) = git.commit(local(OsString::from(branch).as_os_str()).as_os_str())? else {
        return Ok(Here::Gone);
    };
    if tip == head {
        return Ok(Here::All);
    }
    let is_here = git.ask(&["cat-file", "-e", &format!("{head}^{{commit}}")])?;
    if !is_here.succeeded() {
        return Ok(Here::Unknown);
    }
    let said = git.ask(&["merge-base", "--is-ancestor", &tip, head])?;
    match said.code {
        Some(0) => Ok(Here::All),
        Some(1) => Ok(Here::Ahead),
        _ => Err(End::Broken(format!(
            "git cannot compare {branch} with its pull request"
        ))),
    }
}

/// How many commits came after the approval that counts
fn since(git: &Git, login: &str, commit: &str, head: &str) -> String {
    let count = Some(commit)
        .filter(|commit| !commit.is_empty())
        .and_then(|commit| {
            let said = git.ask(&["rev-list", "--count", &format!("{commit}..{head}"), "--"]);
            let said = said.ok().filter(run::Output::succeeded)?;
            Some(
                String::from_utf8_lossy(&said.out)
                    .trim_end_matches('\n')
                    .to_string(),
            )
        });
    match count.as_deref() {
        None => format!("An unknown number of commits came after the approval of {login}."),
        Some("0") => format!("{login} has approved another commit, which has more than this one."),
        Some("1") => format!("1 commit came after the approval of {login}."),
        Some(count) => format!("{count} commits came after the approval of {login}."),
    }
}

// --- The decision ---------------------------------------------------------------------------------------------------

/// Why it may be merged
#[derive(Debug, PartialEq)]
struct Yes<'a> {
    /// MERGE, SQUASH or REBASE
    method: &'static str,
    text: String,
    /// Login and commit of the last approval that counts, unless somebody has approved just this commit. The commit is
    /// empty if GitHub does not name it.
    approval: Option<(&'a str, &'a str)>,
}

/// The first condition that fits decides. Without one, it may be merged.
fn judge<'a>(pull: &'a Pull, here: Here, target: &str, rules: &Rules) -> Result<Yes<'a>, End> {
    let n = format!("#{}", pull.number);
    let (branch, base) = (&*pull.head_ref_name, &*pull.base_ref_name);
    let head = &*pull.head_ref_oid.0;
    let last = &pull.commits.nodes[0].commit;
    let person = |text: String| Err(End::Person(text.into_bytes()));
    let later = |text: String| Err(End::Later(text));

    let requests = &pull.review_requests;
    let asked: Vec<&str> = requests
        .nodes
        .iter()
        .flatten()
        .filter_map(|node| node.requested_reviewer.as_ref()?.login.as_deref())
        .collect();
    let total = requests.total_count;
    let said = &pull.latest_opinionated_reviews.nodes;
    let author = |review: &'a Object<Review>| review.author.as_ref().map(|author| &author.0);
    let wants: Vec<&str> = said
        .iter()
        .filter(|review| &*review.state == "CHANGES_REQUESTED")
        .map(|review| author(review).map_or("somebody", |author| &author.login))
        .collect();
    let yes: Vec<(&Review, &Author)> = said
        .iter()
        .filter(|review| &*review.state == "APPROVED")
        .filter_map(|review| Some((&review.0, author(review)?)))
        .collect();
    let counts: Vec<&(&Review, &Author)> = yes
        .iter()
        .filter(|(_, author)| match &*author.kind {
            "User" => true,
            "Bot" => rules.names(&author.login),
            _ => false,
        })
        .collect();
    let robots: Vec<&str> = yes
        .iter()
        .filter(|(_, author)| &*author.kind == "Bot")
        .map(|(_, author)| &*author.login)
        .collect();
    let checks = last
        .status_check_rollup
        .as_ref()
        .map(|rollup| &*rollup.state);
    let ways = &pull.base_repository;
    let ways: Vec<&'static str> = [
        (ways.merge_commit_allowed, "merge"),
        (ways.squash_merge_allowed, "squash"),
        (ways.rebase_merge_allowed, "rebase"),
    ]
    .into_iter()
    .filter_map(|(allowed, way)| allowed.then_some(way))
    .collect();
    let one = |list: &[&str], singular: &'static str, plural: &'static str| match list.len() {
        1 => singular,
        _ => plural,
    };

    // These were different a moment ago, when the follower looked.
    if &*pull.state != "OPEN" || pull.is_draft || base != target || *last.oid != *head {
        return later(format!("{n} is changing at this moment. Ask again"));
    }
    if !pull.viewer_did_author {
        return person(format!("{n} is not yours"));
    }
    match here {
        Here::All => {}
        Here::Gone => {
            return person(format!(
                "{branch} is not here any more, so nobody can tell whether {n} has all of it"
            ));
        }
        Here::Unknown => {
            return person(format!(
                "{n} has commits that are not here. Fetch them, and ask again"
            ));
        }
        Here::Ahead => return person(format!("{n} lacks commits of {branch}")),
    }
    if pull.is_merge_queue_enabled {
        return person(format!(
            "{n} goes through a merge queue. Add it there yourself"
        ));
    }
    if total != 0 {
        let verb = match total {
            1 => "was asked and has",
            _ => "were asked and have",
        };
        return person(format!("{n}: {} {verb} not answered", who(&asked, total)));
    }
    if pull.latest_opinionated_reviews.total_count > said.len() as u64 {
        return person(format!(
            "{n} has too many reviews to read them all. Merge it yourself"
        ));
    }
    if !wants.is_empty() {
        let verb = one(&wants, "wants", "want");
        return person(format!("{n}: {} {verb} changes", listed(&wants)));
    }
    if pull
        .review_decision
        .as_ref()
        .is_some_and(|decision| *decision != Decision::Approved)
    {
        return person(format!("{n} is not approved"));
    }
    if counts.is_empty() && !robots.is_empty() {
        let (has, it) = (one(&robots, "has", "have"), one(&robots, "it", "them"));
        return person(format!(
            "{n}: only {} {has} approved, and PEFLEET_GITHUB_MERGE_BOTS does not name {it}",
            listed(&robots)
        ));
    }
    if counts.is_empty() {
        return person(format!("nobody has approved {n}"));
    }
    match checks {
        Some("PENDING" | "EXPECTED") => return later(format!("checks run on {n}")),
        Some(state) if state != "SUCCESS" => return person(format!("a check failed on {n}")),
        None if !rules.unchecked => return person(format!("{n} has no checks")),
        _ => {}
    }
    let status = &*pull.merge_state_status;
    if !["CLEAN", "HAS_HOOKS"].contains(&status) {
        let status = status.to_ascii_lowercase();
        let status: String = status
            .chars()
            .filter(|c| c.is_ascii_lowercase() || *c == '_')
            .collect();
        return person(format!("GitHub does not let {n} be merged ({status})"));
    }
    let way = match rules.method {
        _ if ways.is_empty() => {
            return person(format!("{base} allows no way to merge that is known here"));
        }
        Some(method) if !ways.contains(&method) => {
            return person(format!(
                "{base} does not allow {method}, which PEFLEET_GITHUB_MERGE_METHOD names, but {}",
                listed(&ways)
            ));
        }
        None if ways.len() > 1 => {
            return person(format!(
                "{base} allows {}. Choose with PEFLEET_GITHUB_MERGE_METHOD",
                listed(&ways)
            ));
        }
        Some(method) => method,
        None => ways[0],
    };
    let logins: Vec<&str> = counts.iter().map(|(_, author)| &*author.login).collect();
    let checked = match checks {
        None => "It has no checks.",
        Some(_) => "All checks passed.",
    };
    let reviewed = |review: &'a Review| review.commit.as_ref().map(|commit| &*commit.oid);
    let approval = match counts
        .iter()
        .any(|(review, _)| reviewed(review) == Some(head))
    {
        true => None,
        // The last of those that came last
        false => counts
            .iter()
            .max_by(|one, other| one.0.submitted_at.cmp(&other.0.submitted_at))
            .map(|(review, author)| (&*author.login, reviewed(review).unwrap_or_default())),
    };
    Ok(Yes {
        method: match way {
            "merge" => "MERGE",
            "squash" => "SQUASH",
            _ => "REBASE",
        },
        text: format!(
            "{n} can be merged into {base} ({way}). Approved by {}. {checked}",
            listed(&logins)
        ),
        approval,
    })
}

/// `a`, `a and b`, `a, b and c`
fn listed(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => one.to_string(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// Who they are, of `total`. The login may not be allowed to read all the names, and a team has none here.
fn who(names: &[&str], total: u64) -> String {
    if total == 1 {
        names.first().copied().unwrap_or("a team").to_string()
    } else if names.is_empty() {
        format!("{total} reviewers")
    } else if names.len() as u64 == total {
        listed(names)
    } else {
        format!("{} and {} others", names[0], total - 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pull request that alice has approved, and that can be merged by squash, with this changed
    fn pull(change: impl FnOnce(&mut Value)) -> Pull {
        let head = "a".repeat(40);
        let mut pull = json!({
            "id": "PR_12", "number": 12, "state": "OPEN", "isDraft": false, "headRefName": "pefleet/a", "headRefOid": head,
            "baseRefName": "main", "reviewDecision": "APPROVED", "mergeable": "MERGEABLE", "mergeStateStatus": "CLEAN",
            "viewerDidAuthor": true, "isMergeQueueEnabled": false,
            "baseRepository": {"mergeCommitAllowed": false, "squashMergeAllowed": true, "rebaseMergeAllowed": false},
            "reviewRequests": {"totalCount": 0, "nodes": []},
            "latestOpinionatedReviews": {"totalCount": 1, "nodes": [{"state": "APPROVED", "submittedAt": "2026-01-01T00:00:00Z",
                "author": {"__typename": "User", "login": "alice"}, "commit": {"oid": head}}]},
            "commits": {"nodes": [{"commit": {"oid": head, "statusCheckRollup": {"state": "SUCCESS"}}}]},
        });
        change(&mut pull);
        serde_json::from_value::<Object<Pull>>(pull).unwrap().0
    }

    fn rules(named: &[&str], method: Option<&'static str>, unchecked: bool) -> Rules {
        let named = named.iter().map(|name| bot(name)).collect();
        Rules {
            named,
            method,
            unchecked,
        }
    }

    /// What the decision is for this pull request: 0 and the text, or the code and the reason
    fn judged(pull: &Pull, here: Here, rules: &Rules) -> (i32, String) {
        match judge(pull, here, "main", rules) {
            Ok(yes) => (0, format!("{} {}", yes.method, yes.text)),
            Err(End::Person(text)) => (20, String::from_utf8(text).unwrap()),
            Err(End::Later(text)) => (30, text),
            Err(other) => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_pull_request_that_is_approved_and_checked_may_be_merged() {
        let said = judged(&pull(|_| {}), Here::All, &rules(&[], None, false));
        let text =
            "SQUASH #12 can be merged into main (squash). Approved by alice. All checks passed.";
        assert_eq!(said, (0, text.into()));
    }

    #[test]
    fn the_first_condition_that_fits_decides() {
        let none = rules(&[], None, false);
        for (change, here, code, text) in [
            (
                json!({"viewerDidAuthor": false, "isDraft": true}),
                Here::All,
                30,
                "#12 is changing at this moment. Ask again",
            ),
            (
                json!({"viewerDidAuthor": false}),
                Here::Gone,
                20,
                "#12 is not yours",
            ),
            (
                json!({"isMergeQueueEnabled": true}),
                Here::Gone,
                20,
                "pefleet/a is not here any more, so nobody can tell whether #12 has all of it",
            ),
            (
                json!({"isMergeQueueEnabled": true}),
                Here::Unknown,
                20,
                "#12 has commits that are not here. Fetch them, and ask again",
            ),
            (
                json!({"isMergeQueueEnabled": true}),
                Here::Ahead,
                20,
                "#12 lacks commits of pefleet/a",
            ),
            (
                json!({"isMergeQueueEnabled": true}),
                Here::All,
                20,
                "#12 goes through a merge queue. Add it there yourself",
            ),
            (
                json!({"reviewDecision": "CHANGES_REQUESTED", "reviewRequests": {"totalCount": 4, "nodes": [{"requestedReviewer": {"login": "bob"}}]}}),
                Here::All,
                20,
                "#12: bob and 3 others were asked and have not answered",
            ),
            (
                json!({"reviewDecision": "REVIEW_REQUIRED", "mergeStateStatus": "DIRTY"}),
                Here::All,
                20,
                "#12 is not approved",
            ),
            (
                json!({"mergeStateStatus": "DIRTY", "commits": {"nodes": [{"commit": {"oid": "a".repeat(40), "statusCheckRollup": null}}]}}),
                Here::All,
                20,
                "#12 has no checks",
            ),
            (
                json!({"mergeStateStatus": "DRAFT-1é"}),
                Here::All,
                20,
                "GitHub does not let #12 be merged (draft)",
            ),
            (
                json!({"baseRepository": {"mergeCommitAllowed": false, "squashMergeAllowed": false, "rebaseMergeAllowed": false}}),
                Here::All,
                20,
                "main allows no way to merge that is known here",
            ),
            (
                json!({"baseRepository": {"mergeCommitAllowed": true, "squashMergeAllowed": true, "rebaseMergeAllowed": true}}),
                Here::All,
                20,
                "main allows merge, squash and rebase. Choose with PEFLEET_GITHUB_MERGE_METHOD",
            ),
        ] {
            let pull = pull(|pull| {
                for (key, value) in change.as_object().unwrap() {
                    pull[key] = value.clone();
                }
            });
            assert_eq!(
                judged(&pull, here, &none),
                (code, text.to_string()),
                "{change}"
            );
        }
    }

    #[test]
    fn only_a_named_bot_counts_beside_people() {
        let bot = |pull: &mut Value| {
            pull["latestOpinionatedReviews"]["nodes"][0]["author"] =
                json!({"__typename": "Bot", "login": "Claude[bot]"});
        };
        let said = judged(&pull(bot), Here::All, &rules(&[], None, false));
        let text =
            "#12: only Claude[bot] has approved, and PEFLEET_GITHUB_MERGE_BOTS does not name it";
        assert_eq!(said, (20, text.into()));
        let said = judged(&pull(bot), Here::All, &rules(&["CLAUDE"], None, false));
        assert_eq!(said.0, 0, "{said:?}");
        let other = |pull: &mut Value| {
            pull["latestOpinionatedReviews"]["nodes"][0]["author"]["__typename"] =
                json!("EnterpriseUserAccount");
        };
        let said = judged(&pull(other), Here::All, &rules(&["alice"], None, false));
        assert_eq!(said, (20, "nobody has approved #12".into()));
    }

    #[test]
    fn a_pull_request_without_checks_needs_a_permission() {
        let unchecked = |pull: &mut Value| {
            pull["commits"]["nodes"][0]["commit"]["statusCheckRollup"] = json!(null);
        };
        let said = judged(
            &pull(unchecked),
            Here::All,
            &rules(&[], Some("squash"), true),
        );
        let text =
            "SQUASH #12 can be merged into main (squash). Approved by alice. It has no checks.";
        assert_eq!(said, (0, text.into()));
        for state in ["PENDING", "EXPECTED"] {
            let pending = |pull: &mut Value| {
                pull["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["state"] = json!(state);
            };
            let said = judged(&pull(pending), Here::All, &rules(&[], None, true));
            assert_eq!(said, (30, "checks run on #12".into()));
        }
    }

    #[test]
    fn the_last_approval_counts_unless_this_commit_was_approved() {
        fn approvals(commits: [&str; 3]) -> impl FnOnce(&mut Value) + '_ {
            move |pull: &mut Value| {
                let people = ["alice", "bob", "carol"].iter().zip(commits).zip([1, 2, 2]);
                let nodes: Vec<Value> = people.map(|((login, oid), day)| {
                    json!({"state": "APPROVED", "submittedAt": format!("2026-01-0{day}T00:00:00Z"),
                        "author": {"__typename": "User", "login": login}, "commit": {"oid": oid}})
                }).collect();
                pull["latestOpinionatedReviews"] = json!({"totalCount": 3, "nodes": nodes});
            }
        }
        let pull = pull(approvals(["b", "c", "d"]));
        let yes = judge(&pull, Here::All, "main", &rules(&[], None, false)).unwrap();
        assert_eq!(yes.approval, Some(("carol", "d")));
        let head = "a".repeat(40);
        let pull = super::tests::pull(approvals([&head, "c", "d"]));
        let yes = judge(&pull, Here::All, "main", &rules(&[], None, false)).unwrap();
        assert_eq!(yes.approval, None);
    }

    #[test]
    fn names_are_listed() {
        assert_eq!(listed(&[]), "");
        assert_eq!(listed(&["a"]), "a");
        assert_eq!(listed(&["a", "b", "c"]), "a, b and c");
        assert_eq!(who(&[], 1), "a team");
        assert_eq!(who(&[], 2), "2 reviewers");
        assert_eq!(who(&["a", "b"], 2), "a and b");
        assert_eq!(who(&["a"], 3), "a and 2 others");
        assert_eq!(bot("Dependabot[BOT]"), "dependabot");
        assert_eq!(bot("a[bot][bot]"), "a[bot]");
    }

    #[test]
    fn the_follower_says_why_a_goal_is_left_out() {
        let notes = "cannot ask GitHub: x\na: left out, because one\nb c: left out, because two\nlonger-id: left out, because three\n";
        assert_eq!(left_out(notes), "cannot tell now, because three");
        assert_eq!(left_out("a: left out,because\n"), "");
        assert_eq!(last_line("a\nb\n"), "b");
        assert_eq!(last_line("a\n\n"), "");
    }

    #[test]
    fn only_the_name_of_a_reviewer_may_be_missing() {
        let answer = |errors: Value| {
            let pull = json!({"id": "x"});
            json!({"data": {"resource": pull}, "errors": errors}).to_string()
        };
        // The pull request is not whole here, so each is no answer. What matters is that the errors come first.
        assert!(
            read_pull(answer(json!([{"path": ["a", "requestedReviewer"]}])).as_bytes()).is_none()
        );
        for answer in [
            r#"{"errors": [{"path": ["x"]}]}"#,
            r#"{"errors": {}}"#,
            r#"{"errors": "x"}"#,
            "[]",
            "{} {}",
        ] {
            assert!(read_pull(answer.as_bytes()).is_none(), "{answer}");
        }
        assert_eq!(
            read_stack(br#"{"data":{"resource":{"stack":null}}}"#),
            Some(false)
        );
        assert_eq!(
            read_stack(br#"{"data":{"resource":{"stack":{}}}}"#),
            Some(true)
        );
        let unknown =
            r#"{"errors":[{"extensions":{"code":"undefinedField","fieldName":"stack"}}]}"#;
        assert_eq!(read_stack(unknown.as_bytes()), Some(false));
        for answer in [
            r#"{"data":{"resource":{}}}"#,
            r#"{"errors":[],"data":{"resource":{"stack":null}}}"#,
            r#"{"errors":["x"]}"#,
        ] {
            assert_eq!(read_stack(answer.as_bytes()), None, "{answer}");
        }
    }
}
