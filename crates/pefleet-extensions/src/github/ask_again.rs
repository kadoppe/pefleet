//! Watcher: asks people for another review if their last one is for an older commit. A person says yes before, with a card
//! in `pefleet inbox`. Needs the `prs.json` of `github/pr`, and belongs at the end of `watch`.
//!
//! An agent can read what this prints, so it has only fixed sentences, numbers and logins.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use super::covers::{covers, is_commit};
use super::{ci, gh, open_comments};
use crate::answer::{Answer, End};
use crate::card;
use crate::git::{Git, line};
use crate::json;
use crate::state::{self, Asked, AskedAbout, AskedCard, Reviewer};
use crate::world::{Setting, World};

const ASK_AGAIN: &str = "PEFLEET_GITHUB_ASK_AGAIN";
pub const SETTINGS: &[Setting] = &[(ASK_AGAIN, "0"), open_comments::SETTINGS[0]];
pub const CHANGES: &str = "asks a person, and then asks for another review on GitHub";

/// What reads the answers of its cards
const PROGRAM: &str = "github/ask-again";

/// After this, the rest waits for the next look, so that pefleet does not end it in the middle.
const LONGEST: Duration = Duration::from_secs(40);

// latestOpinionatedReviews leaves out the reviews that were dismissed.
const QUERY: &str = "query behind($url: URI!) { viewer { login } resource(url: $url) { ... on PullRequest {
  id number state headRefOid mergeable baseRefName baseRef { target { oid } } author { login }
  reviewRequests(first: 100) { nodes { requestedReviewer { ... on User { login } } } }
  reviewThreads(last: 100) { nodes { isResolved start: comments(first: 1) { nodes { author { login } } } end: comments(last: 1) { nodes { author { login } } } } }
  reviews(last: 100, states: [APPROVED, CHANGES_REQUESTED, DISMISSED]) { nodes { state submittedAt authorCanPushToRepository
    author { __typename login ... on User { id } } commit { oid } } } } } }";

const AGAIN: &str = "mutation again($pr: ID!, $user: ID!) {
    requestReviews(input: {pullRequestId: $pr, userIds: [$user], union: true}) { pullRequest { id } } }";

/// The ways to end early: as an extension ends, or with 0 at once
enum Stop {
    End(End),
    Fine,
}

impl From<End> for Stop {
    fn from(end: End) -> Self {
        Stop::End(end)
    }
}

type Step<T> = Result<T, Stop>;

pub fn run(world: &World) -> Result<Answer, End> {
    match Asking::new(world)
        .map_err(Stop::End)
        .and_then(|mut asking| asking.run())
    {
        Ok(answer) => Ok(answer),
        Err(Stop::End(end)) => Err(end),
        Err(Stop::Fine) => Ok(Answer::Fine),
    }
}

// --- What GitHub says ----------------------------------------------------------------------------------------------------

/// A pull request when this has looked
enum Live {
    /// Closed or merged
    Over {
        url: String,
        number: u64,
    },
    Open(Open),
}

/// An open pull request, and those whose last review is for another commit and who were not asked again
struct Open {
    url: String,
    number: u64,
    id: String,
    head: String,
    base: String,
    conflicts: bool,
    /// The commit at its base, if GitHub has said it
    tip: String,
    people: Vec<Behind>,
}

/// Somebody whose last review is for another commit
#[derive(Clone, Debug, PartialEq)]
struct Behind {
    id: String,
    login: String,
    state: String,
    /// The day of the review
    at: String,
    /// What they have reviewed, if GitHub has said it
    commit: String,
    /// How many threads of theirs nobody has answered
    threads: usize,
    /// Is there nothing but the base on top of what they have read?
    covered: bool,
}

impl Live {
    fn url(&self) -> &str {
        match self {
            Live::Over { url, .. } => url,
            Live::Open(open) => &open.url,
        }
    }

    fn number(&self) -> u64 {
        match self {
            Live::Over { number, .. } => *number,
            Live::Open(open) => open.number,
        }
    }
}

static NULL: Value = Value::Null;

/// `.key` as jq takes it: of nothing, it is nothing. Of something else than an object, it is an error, which is `None`.
fn at<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Null => Some(&NULL),
        Value::Object(all) => Some(all.get(key).unwrap_or(&NULL)),
        _ => None,
    }
}

/// The same for a path of keys
fn path<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().try_fold(value, |value, key| at(value, key))
}

/// `.[0]` as jq takes it
fn first(value: &Value) -> Option<&Value> {
    match value {
        Value::Null => Some(&NULL),
        Value::Array(all) => Some(all.first().unwrap_or(&NULL)),
        _ => None,
    }
}

fn is_login(text: &str) -> bool {
    let bytes = text.as_bytes();
    let fine = |byte: &u8| byte.is_ascii_alphanumeric() || b"_-".contains(byte);
    (1..=39).contains(&bytes.len()) && bytes[0].is_ascii_alphanumeric() && bytes.iter().all(fine)
}

/// A whole commit, or else nothing
fn commit_or_nothing(value: &Value) -> String {
    match value.as_str() {
        Some(oid) if is_commit(oid) => oid.into(),
        _ => String::new(),
    }
}

/// From an answer to what matters here, if it is one
fn summary(out: &[u8], url: &str) -> Option<Live> {
    let answer: Value = serde_json::from_slice(out).ok()?;
    let answer = answer.as_object()?;
    // Only the name of a reviewer may be missing, because the login may not be allowed to read it.
    match answer.get("errors").unwrap_or(&NULL) {
        Value::Null => {}
        Value::Array(errors) => {
            for error in errors {
                let path = at(error, "path")?.as_array();
                if !path.is_some_and(|path| path.iter().any(|part| part == "requestedReviewer")) {
                    return None;
                }
            }
        }
        _ => return None,
    }
    let data = answer.get("data").unwrap_or(&NULL);
    let me = path(data, &["viewer", "login"])?;
    let pr = at(data, "resource")?;
    let number = at(pr, "number")?.as_u64()?;
    let state = at(pr, "state")?;
    if state == "CLOSED" || state == "MERGED" {
        let url = url.into();
        return Some(Live::Over { url, number });
    }
    let text = |key: &str| at(pr, key)?.as_str().map(String::from);
    let (id, head, base, me) = (
        text("id")?,
        text("headRefOid")?,
        text("baseRefName")?,
        me.as_str()?,
    );
    let mergeable = at(pr, "mergeable")?.as_str()?;
    let nodes = |key: &str| path(pr, &[key, "nodes"])?.as_array();
    let (requests, threads, reviews) = (
        nodes("reviewRequests")?,
        nodes("reviewThreads")?,
        nodes("reviews")?,
    );
    let is_fine = state == "OPEN"
        && is_commit(&head)
        && ["MERGEABLE", "CONFLICTING", "UNKNOWN"].contains(&mergeable)
        && reviews.iter().all(|review| {
            let text = |key| at(review, key).is_some_and(Value::is_string);
            text("state") && text("submittedAt")
        });
    if !is_fine {
        return None;
    }
    let mut asked = Vec::new();
    for request in requests {
        let reviewer = at(request, "requestedReviewer")?;
        if let Some(Value::String(login)) = reviewer.as_object().and_then(|it| it.get("login")) {
            asked.push(login.as_str());
        }
    }
    let mut unanswered = Vec::new();
    for thread in threads {
        if *at(thread, "isResolved")? != Value::Bool(false) {
            continue;
        }
        let login = |end| path(first(path(thread, &[end, "nodes"])?)?, &["author", "login"]);
        let (start, end) = (login("start")?, login("end")?);
        if start == end {
            unanswered.push(start);
        }
    }
    let author = path(pr, &["author", "login"])?;
    // Their reviews, by their logins
    let mut theirs: std::collections::BTreeMap<String, &Value> = std::collections::BTreeMap::new();
    for review in reviews {
        let who = at(review, "author")?;
        let (kind, who_id, login) = (at(who, "__typename")?, at(who, "id")?, at(who, "login")?);
        let Some(login) = login.as_str().filter(|login| is_login(login)) else {
            continue;
        };
        if kind != "User" || !who_id.is_string() {
            continue;
        }
        let at_time = |review: &Value| {
            review["submittedAt"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        };
        // The last of those that came latest
        match theirs.get(login) {
            Some(other) if at_time(other) > at_time(review) => {}
            _ => {
                theirs.insert(login.into(), review);
            }
        }
    }
    let mut people = Vec::new();
    for (login, review) in theirs {
        let oid = path(review, &["commit", "oid"])?;
        let is_asked = *author == *login || me == login || asked.contains(&login.as_str());
        if review["authorCanPushToRepository"] != true || *oid == *head || is_asked {
            continue;
        }
        let submitted = review["submittedAt"].as_str().unwrap_or_default();
        people.push(Behind {
            id: review["author"]["id"].as_str().unwrap_or_default().into(),
            state: review["state"].as_str().unwrap_or_default().into(),
            at: submitted.chars().take(10).collect(),
            commit: commit_or_nothing(oid),
            threads: unanswered.iter().filter(|one| ***one == *login).count(),
            covered: false,
            login,
        });
    }
    let tip = commit_or_nothing(path(pr, &["baseRef", "target", "oid"])?);
    Some(Live::Open(Open {
        url: url.into(),
        number,
        id,
        head,
        base,
        conflicts: mergeable == "CONFLICTING",
        tip,
        people,
    }))
}

/// What came of asking somebody on GitHub. Every error but a refusal, such as one about too many calls, is trouble at
/// GitHub.
#[derive(Debug, PartialEq)]
enum Asking1 {
    Asked,
    Refused,
    Unknown,
}

fn what_came_of(out: &[u8]) -> Asking1 {
    let came = || -> Option<Asking1> {
        let answer: Value = serde_json::from_slice(out).ok()?;
        answer.as_object()?;
        let errors = at(&answer, "errors")?;
        if let Value::Array(errors) = errors
            && !errors.is_empty()
        {
            let refusals = [
                "FORBIDDEN",
                "INSUFFICIENT_SCOPES",
                "NOT_FOUND",
                "UNPROCESSABLE",
            ];
            let mut all = true;
            for error in errors {
                let kind = at(error, "type")?;
                all &= kind.as_str().is_some_and(|kind| refusals.contains(&kind));
            }
            if all {
                return Some(Asking1::Refused);
            }
        }
        let id = path(&answer, &["data", "requestReviews", "pullRequest", "id"])?;
        Some(match errors.is_null() && id.is_string() {
            true => Asking1::Asked,
            false => Asking1::Unknown,
        })
    };
    came().unwrap_or(Asking1::Unknown)
}

// --- The texts -------------------------------------------------------------------------------------------------------------

/// The logins in a sentence
fn names(all: &[String]) -> String {
    match all {
        [] => String::new(),
        [one] => one.clone(),
        [before @ .., last] if all.len() <= 3 => format!("{} and {last}", before.join(", ")),
        [first, ..] => format!("{first} and {} others", all.len() - 1),
    }
}

/// The report that nobody was asked, with `why` behind it. An answer can take several looks, so somebody may have been
/// asked.
fn nobody(entry: Option<&Asked>, number: u64, why: &str) -> String {
    let (sent, denied) = entry.map_or((&[][..], &[][..]), |entry| {
        (&entry.sent[..], &entry.denied[..])
    });
    let asked = match sent {
        [] => "Asked nobody".to_string(),
        sent => format!(
            "Asked {} for another review of #{number}, and then nobody else",
            names(sent)
        ),
    };
    let denied = match denied {
        [] => String::new(),
        denied => format!(" GitHub did not let me ask {}.", names(denied)),
    };
    format!("{asked}{why}{denied}")
}

/// How many commits ago somebody reviewed, as far as git can tell
#[derive(Clone, Copy, Debug, PartialEq)]
enum Since {
    Unknown,
    Rewritten,
    Commits(u64),
}

/// What is known of the checks
#[derive(Clone, Copy, Debug, PartialEq)]
enum Checks {
    NotLooked,
    Fine,
    NotYet,
}

/// What the person is asked about some people on a pull request
struct Question<'a> {
    url: &'a str,
    number: u64,
    head: &'a str,
    people: &'a [Behind],
    facts: &'a [Since],
    /// What `git log` says about the commits since the newest review, the newest first
    commits: &'a str,
    checks: Checks,
    /// Does the person leave some checks out?
    ignores: bool,
    /// The commit that the last answer was about, if it was too late
    unused: &'a str,
}

fn plural(n: usize, one: &str, more: &str) -> String {
    match n {
        1 => format!("1 {one}"),
        _ => format!("{n} {more}"),
    }
}

fn first_chars(text: &str, most: usize) -> String {
    text.chars().take(most).collect()
}

impl Question<'_> {
    fn text(&self) -> Map<String, Value> {
        let n = format!("#{}", self.number);
        let people = self.people;
        let logins: Vec<String> = people.iter().map(|one| one.login.clone()).collect();
        let who = names(&logins);
        let open: Vec<&Behind> = people.iter().filter(|one| one.threads > 0).collect();
        let with = |state: &str| -> Vec<String> {
            let these = people.iter().filter(|one| one.state == state);
            these.map(|one| one.login.clone()).collect()
        };
        let (want, stands) = (with("CHANGES_REQUESTED"), with("APPROVED"));
        let have = if people.len() == 1 { "has" } else { "have" };
        let mut threads: Vec<String> = open
            .iter()
            .map(|one| {
                let has = if one.threads == 1 { "has" } else { "have" };
                let threads = plural(one.threads, "thread", "threads");
                format!("{threads} of {} {has} no answer yet.", one.login)
            })
            .collect();
        if threads.len() > 5 {
            threads.truncate(5);
            threads.push("There are more of others.".into());
        }
        let threads = threads.join(" ");
        let named = match logins.len() {
            2 => who.clone(),
            1 => logins[0].clone(),
            n => format!("{} and {} others", logins[0], n - 1),
        };
        let mut title = format!("Ask {named} again to review {n}?");
        if title.chars().count() > 100 {
            title = format!("Ask {} and 1 other again to review {n}?", logins[0]);
        }

        let mut about = vec![self.url.to_string(), String::new()];
        for (one, since) in people.iter().zip(self.facts).take(8) {
            let at = match one.commit.as_str() {
                "" => "an older commit".to_string(),
                commit => first_chars(commit, 7),
            };
            let said = match one.state.as_str() {
                "APPROVED" => format!("{} approved {at}", one.login),
                "DISMISSED" => format!("{} has a review of {at} that was dismissed,", one.login),
                _ => format!("{} wanted changes at {at}", one.login),
            };
            let since = match since {
                Since::Rewritten => ". The branch was rewritten since then.".to_string(),
                Since::Unknown => ", an unknown number of commits ago.".to_string(),
                Since::Commits(count) => {
                    format!(", {} ago.", plural(*count as usize, "commit", "commits"))
                }
            };
            let covered = if one.covered {
                " Since then, only the base was brought in."
            } else {
                ""
            };
            about.push(format!("{said} on {}{since}{covered}", one.at));
        }
        if people.len() > 8 {
            about.push(format!("And {} more.", people.len() - 8));
        }
        let commits: Vec<&str> = self
            .commits
            .split('\n')
            .filter(|line| !line.is_empty())
            .collect();
        if !commits.is_empty() {
            about.extend([
                String::new(),
                "Commits since then, the newest first:".into(),
            ]);
            for commit in commits {
                let plain: String = commit
                    .chars()
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .collect();
                about.push(format!("- {}", first_chars(&plain, 80)));
            }
        }
        if !self.unused.is_empty() {
            let last = format!(
                "Your last answer was about {}, so it was not used.",
                self.unused
            );
            about.extend([String::new(), last]);
        }

        let mut decide = format!(
            "y asks {who} for another review of {n} at {}, on GitHub and with your login. n asks nobody until there is another commit. A text asks nobody either.",
            first_chars(self.head, 7)
        );
        if !stands.is_empty() {
            decide += &format!(
                " After a y, github/mergeable says no to a merge until {who} {have} answered."
            );
        }
        let recommend = if !want.is_empty() {
            format!(
                "No opinion: only you know whether the commits do what {} wanted.",
                names(&want)
            )
        } else if !open.is_empty() {
            format!("No opinion: {threads}")
        } else if !stands.is_empty() {
            format!(
                "No opinion: the approval of {} still stands on GitHub, but not for what came after it. Ask if they should see that before the merge.",
                names(&stands)
            )
        } else {
            format!(
                "Yes. What {who} said does not count any more, and nothing on GitHub asks for a new review."
            )
        };
        let checked = match (self.checks, self.ignores) {
            (Checks::NotLooked | Checks::NotYet, _) => {
                "The checks were not looked at again for this text, and no"
            }
            (Checks::Fine, true) => {
                "Apart from those that PEFLEET_GITHUB_CI_IGNORE leaves out, no check has failed or is running, but no"
            }
            (Checks::Fine, false) => "No check has failed or is running, but no",
        };
        let mut unsure =
            format!("{checked} program has read whether the commits deal with the review.");
        if !open.is_empty() {
            unsure += &format!(" {threads}");
        }
        let text = json!({"title": title, "about": about.join("\n"), "decide": decide, "recommend": recommend, "unsure": unsure});
        match text {
            Value::Object(text) => text,
            _ => unreachable!("an object"),
        }
    }
}

// --- One pull request after the other --------------------------------------------------------------------------------------

/// A pull request while it is looked at: its card, and what is kept about it
struct Here {
    url: String,
    number: u64,
    /// The name of its card
    name: String,
    /// The state of the card: none, open, answered, taken or closed
    state: String,
    entry: Option<Asked>,
}

struct Asking<'w> {
    world: &'w World,
    /// Ask without a card?
    without_card: bool,
    notes: AskedAbout,
    git: Git,
    started: Instant,
    checks: Checks,
    /// Why somebody could not be asked, if that is so
    trouble: Option<String>,
}

impl<'w> Asking<'w> {
    fn new(world: &'w World) -> Result<Self, End> {
        let without_card = match world.setting(ASK_AGAIN).as_bytes() {
            b"0" => false,
            b"1" => true,
            _ => return Err(End::Broken(format!("{ASK_AGAIN} has to be 0 or 1"))),
        };
        Ok(Asking {
            world,
            without_card,
            notes: vec![],
            // git would fetch a commit that is missing in a partial clone. And refs/replace can give a commit other parents.
            git: Git::of("."),
            started: Instant::now(),
            checks: Checks::NotLooked,
            trouble: None,
        })
    }

    fn run(&mut self) -> Step<Answer> {
        let Some(prs) = state::pull_requests(self.world)? else {
            return Ok(Answer::Fine);
        };
        self.notes = state::asked(self.world)?;

        // The card of a goal that is done is over, and pefleet takes no new one.
        if self.world.status().is_some_and(|status| status == "done") {
            for (url, entry) in self.notes.clone() {
                if entry.card.is_none() {
                    continue;
                }
                let name = self.name_of(&url, entry.number)?;
                let state = self.look(&name)?.0;
                let mut here = Here {
                    url,
                    number: entry.number,
                    name,
                    state,
                    entry: Some(entry),
                };
                if matches!(here.state.as_str(), "answered" | "taken") {
                    self.take(&mut here)?;
                    let report = nobody(
                        here.entry.as_ref(),
                        here.number,
                        ", because the goal is done.",
                    );
                    self.close(&mut here, &report)?;
                    self.note(&mut here, |entry| entry.card = None)?;
                }
            }
            return Ok(Answer::Fine);
        }

        // What GitHub says
        let urls: BTreeSet<&str> = prs
            .iter()
            .filter(|pr| pr.state != "MERGED")
            .map(|pr| pr.url.as_str())
            .collect();
        let mut live = Vec::new();
        for url in urls {
            let said = gh::graphql_output(self.world, url, QUERY, &[("url", url)]);
            match summary(&said.out, url) {
                Some(pr) => live.push(pr),
                None if !said.succeeded() => {
                    return Err(gh::no_answer(gh::reason(&said.err)).into());
                }
                None => return Err(gh::unexpected(url).into()),
            }
        }

        let mut all: BTreeSet<String> = live
            .iter()
            .filter(|pr| matches!(pr, Live::Open(_)))
            .map(|pr| pr.url().to_string())
            .collect();
        all.extend(self.notes.iter().map(|(url, _)| url.clone()));
        let mut waits = Vec::new();
        for url in all {
            let pr = live.iter().find(|pr| pr.url() == url);
            if self.one(&url, pr)? {
                let number = pr
                    .map(Live::number)
                    .or_else(|| self.entry(&url).map(|entry| entry.number));
                waits.push(format!("#{}", number.unwrap_or_default()));
            }
        }

        if !waits.is_empty() {
            if self.notes.iter().any(|(_, entry)| entry.ready) {
                self.notes
                    .iter_mut()
                    .for_each(|(_, entry)| entry.ready = false);
                self.save()?;
            }
            let said = format!(
                "The question whether to ask for another review of {} waits in pefleet inbox",
                names(&waits)
            );
            return Err(End::Person(said.into_bytes()).into());
        }
        if let Some(trouble) = self.trouble.take() {
            return Err(End::Later(trouble).into());
        }
        // pefleet passes on a 20 only once until there was a 0, and the question was one. So what GitHub has refused comes
        // a look later.
        if self.notes.iter().all(|(_, entry)| entry.refused.is_empty()) {
            return Ok(Answer::Fine);
        }
        if self
            .notes
            .iter()
            .all(|(_, entry)| entry.refused.is_empty() || entry.ready)
        {
            let mut said = Vec::new();
            for (_, entry) in &self.notes {
                for login in &entry.refused {
                    said.push(format!(
                        "GitHub did not let me ask {login} again on #{}. Ask there yourself",
                        entry.number
                    ));
                }
            }
            for (_, entry) in self.notes.iter_mut() {
                entry.refused.clear();
                entry.ready = false;
            }
            self.save()?;
            return Err(End::Person(said.join("\n").into_bytes()).into());
        }
        for (_, entry) in self.notes.iter_mut() {
            entry.ready = !entry.refused.is_empty();
        }
        self.save()?;
        Ok(Answer::Fine)
    }

    /// Look at one pull request. Does a question about it wait for the person?
    fn one(&mut self, url: &str, pr: Option<&Live>) -> Step<bool> {
        let entry = self.entry(url).cloned();
        let number = pr
            .map(Live::number)
            .or(entry.as_ref().map(|entry| entry.number))
            .unwrap_or_default();
        let mine = self.name_of(url, number)?;
        let name = entry
            .as_ref()
            .map(|entry| entry.name.clone())
            .unwrap_or_default();
        let mut entry = entry;
        if name != mine {
            // The goal has begun again, and its old question is over. A worker can write the note, so it may name no card
            // of another goal.
            if is_card_name(&name) {
                let (state, with) = self.look(&name)?;
                let goal = self.world.goal().unwrap_or_default();
                if with.as_bytes() == goal.as_bytes() {
                    let mut old = Here {
                        url: url.into(),
                        number,
                        name: name.clone(),
                        state,
                        entry: entry.clone(),
                    };
                    match old.state.as_str() {
                        "answered" | "taken" => {
                            self.take(&mut old)?;
                            let report = nobody(
                                old.entry.as_ref(),
                                number,
                                ", because the goal has begun again.",
                            );
                            self.close(&mut old, &report)?;
                        }
                        "open" => self.close(&mut old, "")?,
                        _ => {}
                    }
                }
            }
            if entry.is_some() {
                self.forget(url)?;
                entry = None;
            }
        }
        let state = self.look(&mine)?.0;
        let mut here = Here {
            url: url.into(),
            number,
            name: mine,
            state,
            entry,
        };

        let Some(Live::Open(pr)) = pr else {
            match here.state.as_str() {
                "answered" | "taken" => {
                    self.take(&mut here)?;
                    let report = nobody(
                        here.entry.as_ref(),
                        number,
                        &format!(", because #{number} is not open any more."),
                    );
                    self.close(&mut here, &report)?;
                }
                "open" => self.close(&mut here, "")?,
                _ => {}
            }
            self.forget(url)?;
            return Ok(false);
        };
        let head = pr.head.as_str();
        let is_new = here.entry.as_ref().is_none_or(|entry| entry.head != head);
        if is_new {
            let old = here.entry.take();
            let new = Asked {
                number,
                name: here.name.clone(),
                head: head.into(),
                handled: vec![],
                sent: old.as_ref().map(|old| old.sent.clone()).unwrap_or_default(),
                denied: old
                    .as_ref()
                    .map(|old| old.denied.clone())
                    .unwrap_or_default(),
                refused: old
                    .as_ref()
                    .map(|old| old.refused.clone())
                    .unwrap_or_default(),
                ready: old.as_ref().is_some_and(|old| old.ready),
                unused: old
                    .as_ref()
                    .map(|old| old.unused.clone())
                    .unwrap_or_default(),
                card: old.and_then(|old| old.card),
            };
            here.entry = Some(new.clone());
            self.set(url, new)?;
        }
        let mut people = self.left_behind(pr)?;
        drop_handled(&mut people, &here);
        if matches!(here.state.as_str(), "answered" | "taken")
            && !self.answer(&mut here, pr, &people)?
        {
            return Ok(false);
        }
        // Only now, because a yes that the person has given stands.
        self.leave_to_comments(url, &mut people)?;
        let entry = here.entry.clone().expect("noted above");
        if here.state == "open" {
            // A yes to this card would be about something else.
            let fits = entry
                .card
                .as_ref()
                .is_some_and(|card| card.head == entry.head);
            if people.is_empty() || !fits {
                // If this ends between the two, the closed card must not look like one that the person has closed.
                self.note(&mut here, |entry| {
                    if let Some(card) = &mut entry.card {
                        card.asked = false;
                    }
                })?;
                self.close(&mut here, "")?;
                self.note(&mut here, |entry| entry.card = None)?;
            }
        } else if let Some(card) = &entry.card {
            // Somebody has closed it, and that is no yes. If it was never asked, it is asked below.
            if card.head != entry.head {
                self.note(&mut here, |entry| entry.card = None)?;
            } else if card.asked {
                self.note(&mut here, |entry| {
                    let card = entry.card.take().expect("there is one");
                    entry
                        .handled
                        .extend(card.people.into_iter().map(|one| one.0.id));
                })?;
            }
        }
        drop_handled(&mut people, &here);
        if people.is_empty() {
            return Ok(false);
        }
        let may = if here.state == "open" {
            self.without_card && self.may_ask(is_new, pr)?
        } else {
            if !self.may_ask(is_new, pr)? {
                return Ok(false);
            }
            true
        };
        if may && self.without_card {
            let mut unsure = false;
            for one in people.iter().filter(|one| one.threads == 0) {
                unsure |= !self.ask(&mut here, pr, &one.id, &one.login)?;
            }
            if unsure {
                return Ok(false);
            }
            drop_handled(&mut people, &here);
            if people.is_empty() {
                if here.state == "open" {
                    self.close(&mut here, "")?;
                    self.note(&mut here, |entry| entry.card = None)?;
                }
                return Ok(false);
            }
        }
        let card = here.entry.as_ref().and_then(|entry| entry.card.as_ref());
        let ids = |all: &mut dyn Iterator<Item = &str>| -> Vec<String> {
            let mut ids: Vec<String> = all.map(String::from).collect();
            ids.sort();
            ids
        };
        let is_same = card.is_some_and(|card| {
            let asked = ids(&mut card.people.iter().map(|one| one.id.as_str()));
            card.asked && asked == ids(&mut people.iter().map(|one| one.id.as_str()))
        });
        if here.state != "open" || !is_same {
            self.write_card(&mut here, pr, &people)?;
        }
        Ok(true)
    }

    fn entry(&self, url: &str) -> Option<&Asked> {
        self.notes
            .iter()
            .find(|(one, _)| one == url)
            .map(|(_, entry)| entry)
    }

    // --- What is kept ---

    fn save(&self) -> Result<(), End> {
        state::write_asked(self.world, &self.notes)
    }

    /// Keep this about the pull request at url.
    fn set(&mut self, url: &str, entry: Asked) -> Result<(), End> {
        match self.notes.iter_mut().find(|(one, _)| one == url) {
            Some((_, kept)) => *kept = entry,
            None => self.notes.push((url.into(), entry)),
        }
        self.save()
    }

    /// Change what is kept about the pull request.
    fn note(&mut self, here: &mut Here, change: impl FnOnce(&mut Asked)) -> Result<(), End> {
        let entry = here.entry.as_mut().expect("something is kept about it");
        change(entry);
        let entry = entry.clone();
        self.set(&here.url, entry)
    }

    fn forget(&mut self, url: &str) -> Result<(), End> {
        self.notes.retain(|(one, _)| one != url);
        self.save()
    }

    /// The same question has the same name each time, and no other goal has it.
    fn name_of(&self, url: &str, number: u64) -> Result<String, End> {
        let mut input = self.world.goal().unwrap_or_default().into_vec();
        input.push(b'\n');
        input.extend(self.world.start().unwrap_or_default().as_bytes());
        input.push(b'\n');
        input.extend(url.as_bytes());
        input.push(b'\n');
        let hash = self.git.hash(&input)?;
        Ok(format!("ask{number}-{}", first_chars(&hash, 8)))
    }

    // --- The card ---

    /// Ask pefleet about cards.
    fn card(&self, args: &[&OsStr], input: &[u8]) -> card::Said {
        let program = self
            .world
            .program()
            .map_err(|_| "PEFLEET_PROGRAM is not set".to_string())?;
        card::card(&program, args, input)
    }

    /// The state of a card, and the goal that it is about
    fn look(&self, name: &str) -> Result<(String, String), End> {
        let args = [OsStr::new("--state"), OsStr::new(name)];
        let said = self.card(&args, b"");
        let broken = |why: &str| End::Broken(format!("pefleet card does not work: {why}"));
        let said = said.map_err(|why| broken(&why))?;
        let said: Value = serde_json::from_slice(&said).map_err(|_| broken("no answer"))?;
        let raw = |value: &Value| match value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        let with = match said.get("with") {
            None | Some(Value::Null | Value::Bool(false)) => String::new(),
            Some(with) => raw(with),
        };
        match said.get("state") {
            None | Some(Value::Null | Value::Bool(false)) => Err(broken("no answer")),
            Some(state) => Ok((raw(state), with)),
        }
    }

    /// The answer. The program gets the same one each time.
    fn take(&self, here: &mut Here) -> Step<Value> {
        let args = ["--take", &here.name, "--to", PROGRAM].map(OsStr::new);
        let said = self.card(&args, b"").map_err(|why| {
            End::Later(format!(
                "the answer about #{} cannot be read now: {why}",
                here.number
            ))
        })?;
        here.state = "taken".into();
        Ok(serde_json::from_slice(&said).unwrap_or(Value::Null))
    }

    /// Close the card, and say what came of it, if anything.
    fn close(&self, here: &mut Here, report: &str) -> Step<()> {
        let mut args = vec![OsStr::new("--close"), OsStr::new(&here.name)];
        if !report.is_empty() {
            args.extend([OsStr::new("--say"), OsStr::new(report)]);
        }
        if let Err(why) = self.card(&args, b"") {
            here.state = self.look(&here.name)?.0;
            match here.state.as_str() {
                "answered" => return Err(newer(here).into()),
                "none" | "closed" => {}
                _ => {
                    return Err(
                        End::Broken(format!("cannot close the card {}: {why}", here.name)).into(),
                    );
                }
            }
        }
        here.state = "closed".into();
        Ok(())
    }

    /// Ask the person about people. A card that is there gets the new text.
    fn write_card(&mut self, here: &mut Here, pr: &Open, people: &[Behind]) -> Step<()> {
        let head = pr.head.as_str();
        let mut facts = Vec::new();
        let (mut newest, mut from) = (None, None);
        for one in people {
            let mut since = Since::Unknown;
            if self.has_commit(&one.commit)? && self.has_commit(head)? {
                let said = self
                    .git
                    .ask(&["merge-base", "--is-ancestor", &one.commit, head])?;
                since = match said.code {
                    Some(0) => {
                        let range = format!("{}..{head}", one.commit);
                        let count =
                            self.git
                                .read(&["rev-list", "--count", "--first-parent", &range, "--"]);
                        let count = count
                            .ok()
                            .and_then(|count| line(&count).parse::<u64>().ok());
                        let count =
                            count.ok_or_else(|| End::Broken("git cannot count commits".into()))?;
                        if newest.is_none_or(|newest| count > newest) {
                            (newest, from) = (Some(count), Some(one.commit.clone()));
                        }
                        Since::Commits(count)
                    }
                    Some(1) => Since::Rewritten,
                    _ => return Err(End::Broken("git cannot compare two commits".into()).into()),
                };
            }
            facts.push(since);
        }
        let mut commits = String::new();
        if let Some(from) = from {
            let range = format!("{from}..{head}");
            let args = [
                "-c",
                "log.showSignature=false",
                "log",
                "-10",
                "--first-parent",
                "--no-decorate",
                "--no-color",
            ];
            let args = [&args[..], &["--format=%h %s", &range, "--"]].concat();
            let said = self
                .git
                .read(&args)
                .map_err(|_| End::Broken("git cannot list commits".into()))?;
            commits = String::from_utf8_lossy(&said).into();
        }
        let ci = ci_world();
        let entry = here.entry.clone().expect("something is kept about it");
        let text = Question {
            url: &here.url,
            number: here.number,
            head,
            people,
            facts: &facts,
            commits: &commits,
            checks: self.checks,
            ignores: !ci.setting(ci::SETTINGS[0].0).is_empty(),
            unused: &entry.unused,
        }
        .text();
        let before = entry.card.clone();
        let asked: Vec<_> = people
            .iter()
            .map(|one| {
                json::Object(Reviewer {
                    id: one.id.clone(),
                    login: one.login.clone(),
                })
            })
            .collect();
        self.note(here, |entry| {
            let head = entry.head.clone();
            entry.card = Some(AskedCard {
                asked: false,
                head,
                people: asked,
                text: text.clone(),
            });
            entry.sent.clear();
            entry.denied.clear();
        })?;
        let goal = self.world.goal().unwrap_or_default();
        let name = OsStr::new(&here.name);
        let args = [
            name,
            OsStr::new("--to"),
            OsStr::new(PROGRAM),
            OsStr::new("--with"),
            &goal,
            OsStr::new("--from"),
            &goal,
            OsStr::new("-"),
        ];
        let mut input = json::as_jq_writes(&text);
        input.push(b'\n');
        if let Err(why) = self.card(&args, &input) {
            here.state = self.look(&here.name)?.0;
            // They have answered the one before in this moment.
            if here.state == "answered" {
                self.note(here, |entry| entry.card = before)?;
                return Err(newer(here).into());
            }
            return Err(End::Broken(format!("cannot write the card {}: {why}", here.name)).into());
        }
        self.note(here, |entry| {
            if let Some(card) = &mut entry.card {
                card.asked = true;
            }
            entry.unused.clear();
        })?;
        here.state = "open".into();
        Ok(())
    }

    // --- Who is left behind, and whether to ask about them ---

    fn has_commit(&self, commit: &str) -> Result<bool, End> {
        Ok(self
            .git
            .ask(&["cat-file", "-e", &format!("{commit}^{{commit}}")])?
            .succeeded())
    }

    /// Those of the pull request who are left behind, with whether there is nothing but the base on top of what they have
    /// read
    fn left_behind(&self, pr: &Open) -> Result<Vec<Behind>, End> {
        // Nothing is fetched here, so the commit at the base can be missing. What the worker has merged is in the branch of
        // the remote.
        let mut tip = pr.tip.clone();
        if tip.is_empty() || !self.has_commit(&tip)? {
            let refs = format!("refs/remotes/*/{}", pr.base);
            let said = self
                .git
                .read(&["for-each-ref", "--format=%(objectname)", &refs]);
            let said = said.map_err(|_| End::Broken("git cannot read its references".into()))?;
            tip = String::from_utf8_lossy(&said).trim_end_matches('\n').into();
        }
        let mut people = pr.people.clone();
        for one in &mut people {
            one.covered = !one.id.is_empty() && covers(&one.commit, &pr.head, &tip);
        }
        people.retain(|one| !(one.state == "APPROVED" && one.covered));
        Ok(people)
    }

    /// Take those out of people who have comments that are still open for `github/comments`, also if it has given up on
    /// one and told the person. They are not noted as handled, so they come back after that. Nothing tells an extension
    /// what else is at its gate, but `github/comments` keeps a note about each goal that it has looked at.
    fn leave_to_comments(&self, url: &str, people: &mut Vec<Behind>) -> Result<(), End> {
        let listed = self.world.setting(open_comments::PEOPLE);
        if people.is_empty() || !listed.to_string_lossy().chars().any(|c| !c.is_whitespace()) {
            return Ok(());
        }
        let mut seen = self.world.home().unwrap_or_default();
        seen.push("/proposals/goals/");
        seen.push(self.world.goal().unwrap_or_default());
        seen.push(".json");
        let Ok(text) = fs::read(&seen) else {
            return Ok(());
        };
        // An earlier goal can have had the same ID.
        let base = self.world.start().unwrap_or_default();
        let base = Value::from(base.to_string_lossy());
        if json::lossy(&text)
            .as_ref()
            .and_then(|seen| seen.get("base"))
            != Some(&base)
        {
            return Ok(());
        }
        let said = match open_comments::read(self.world, url) {
            Ok(said) => said,
            // Too much to read, also for github/comments, which tells the person
            Err(End::Person(_)) => return Ok(()),
            Err(End::Later(why)) => return Err(End::Later(why)),
            Err(End::Broken(why)) => {
                let why = why
                    .lines()
                    .rfind(|line| !line.is_empty())
                    .unwrap_or("no answer");
                return Err(End::Broken(format!(
                    "github/open-comments is broken: {why}"
                )));
            }
            Err(other) => {
                return Err(End::Broken(format!(
                    "github/open-comments is broken: {other:?}"
                )));
            }
        };
        // The logins and not the IDs, because open-comments asks GitHub for IDs of another form.
        let mut logins = Vec::new();
        for thread in said["threads"].as_array().into_iter().flatten() {
            if thread["open"] != true {
                continue;
            }
            for comment in thread["comments"].as_array().into_iter().flatten() {
                if comment["counts"] == true {
                    logins.push(comment["login"].clone());
                }
            }
        }
        people.retain(|one| !logins.contains(&Value::from(one.login.as_str())));
        Ok(())
    }

    /// Is now a good time for a new question? Not right after a push, when GitHub may have no checks yet, and not if
    /// another commit has to come. `github/ci` looks at all pull requests of the goal, because a fix in one gets into those
    /// above it.
    fn may_ask(&mut self, is_new: bool, pr: &Open) -> Result<bool, End> {
        if is_new || pr.conflicts {
            return Ok(false);
        }
        if self.checks == Checks::NotLooked {
            self.checks = match ci::read_only(&ci_world()) {
                Ok(Answer::Fix(_)) => Checks::NotYet,
                Ok(_) => Checks::Fine,
                Err(End::Later(_) | End::Unanswered(_)) => Checks::NotYet,
                Err(End::Person(text)) => {
                    let text = String::from_utf8_lossy(&text);
                    return Err(End::Broken(format!("github/ci is broken: {text}")));
                }
                Err(End::Broken(why)) => {
                    return Err(End::Broken(format!("github/ci is broken: {why}")));
                }
                Err(End::No) => return Err(End::Broken("github/ci is broken: ".into())),
            };
        }
        Ok(self.checks == Checks::Fine)
    }

    /// Ask one person on GitHub. `false` if nobody knows what came of it. Then it is tried again at the next look. The card
    /// has to be as it was: the person can write "stop" at any moment.
    fn ask(&mut self, here: &mut Here, pr: &Open, id: &str, login: &str) -> Step<bool> {
        let before = here.state.clone();
        if self.started.elapsed() >= LONGEST {
            return Err(End::Later(format!(
                "the rest of #{} comes at the next look",
                here.number
            ))
            .into());
        }
        here.state = self.look(&here.name)?.0;
        if here.state != before {
            return Err(newer(here).into());
        }
        self.world.may_change();
        let said = gh::graphql_output(
            self.world,
            &here.url,
            AGAIN,
            &[("pr", &pr.id), ("user", id)],
        );
        match what_came_of(&said.out) {
            Asking1::Asked => self.note(here, |entry| {
                entry.handled.push(id.into());
                entry.sent.push(login.into());
            })?,
            Asking1::Refused => self.note(here, |entry| {
                entry.handled.push(id.into());
                entry.denied.push(login.into());
                entry.refused.push(login.into());
                entry.ready = false;
            })?,
            Asking1::Unknown => {
                self.trouble = Some(format!("cannot ask GitHub: {}", gh::reason(&said.err)));
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Do what the person has answered. `false` if that is not finished
    fn answer(&mut self, here: &mut Here, pr: &Open, people: &[Behind]) -> Step<bool> {
        let said = self.take(here)?;
        let number = here.number;
        match said.get("fit").and_then(Value::as_str) {
            Some("now") => {}
            Some("over") => {
                let report = nobody(here.entry.as_ref(), number, ", because the goal is done.");
                self.close(here, &report)?;
                self.note(here, |entry| entry.card = None)?;
                return Err(Stop::Fine);
            }
            _ => return Err(End::Later("the queue cannot be read now".into()).into()),
        }
        let entry = here.entry.clone().expect("something is kept about it");
        // Only what they have read counts.
        let read = said.get("card");
        let keys = ["title", "about", "decide", "recommend", "unsure"];
        let read: Option<Map<String, Value>> = match read {
            None | Some(Value::Null) => Some(
                keys.iter()
                    .map(|key| (key.to_string(), Value::Null))
                    .collect(),
            ),
            Some(Value::Object(card)) => Some(
                keys.iter()
                    .map(|key| {
                        (
                            key.to_string(),
                            card.get(*key).cloned().unwrap_or(Value::Null),
                        )
                    })
                    .collect(),
            ),
            // The old script ended with 1 here, too.
            Some(_) => {
                let why = "pefleet card has answered in an unexpected form";
                return Err(End::Broken(why.into()).into());
            }
        };
        let fits = entry
            .card
            .as_ref()
            .is_some_and(|card| Some(&card.text) == read.as_ref() && card.head == pr.head);
        let answer = said.get("answer").and_then(Value::as_str);
        let report = if !fits {
            let mut report = ", because the notes about this question are gone.".to_string();
            if entry.card.as_ref().is_some_and(|card| card.head != pr.head) {
                report = format!(": #{number} has other commits than the question.");
                self.note(here, |entry| {
                    if entry.sent.is_empty() {
                        let head = entry.card.as_ref().map(|card| first_chars(&card.head, 7));
                        entry.unused = head.unwrap_or_default();
                    }
                })?;
            }
            if !people.is_empty() {
                report += " There will be a new one.";
            }
            nobody(here.entry.as_ref(), number, &report)
        } else if answer == Some("yes") {
            let mut others = Vec::new();
            let mut unsure = false;
            let asked = entry
                .card
                .as_ref()
                .map(|card| card.people.clone())
                .unwrap_or_default();
            for one in asked {
                let Reviewer { id, login } = one.0;
                if id.is_empty() {
                    continue;
                }
                if people.iter().any(|other| other.id == id) {
                    unsure |= !self.ask(here, pr, &id, &login)?;
                } else {
                    let now = here.entry.as_ref().expect("kept");
                    if !now.sent.contains(&login) && !now.denied.contains(&login) {
                        others.push(login);
                    }
                }
            }
            if unsure {
                return Ok(false);
            }
            let now = here.entry.as_ref().expect("kept");
            let mut report = Vec::new();
            if !now.sent.is_empty() {
                report.push(format!(
                    "Asked {} for another review of #{number}.",
                    names(&now.sent)
                ));
            }
            if !now.denied.is_empty() {
                report.push(format!("GitHub did not let me ask {}.", names(&now.denied)));
            }
            if !others.is_empty() {
                let (was, has) = if others.len() == 1 {
                    ("was", "has")
                } else {
                    ("were", "have")
                };
                report.push(format!(
                    "{} {was} asked or {has} answered already.",
                    names(&others)
                ));
            }
            report.join(" ")
        } else {
            let why = match answer {
                Some("no") => {
                    format!(". The next question comes with another commit on #{number}.")
                }
                _ => format!(
                    ": I understand only y and n. Ask on GitHub, or wait for another commit on #{number}."
                ),
            };
            let report = nobody(here.entry.as_ref(), number, &why);
            self.note(here, |entry| {
                let ids = entry
                    .card
                    .iter()
                    .flat_map(|card| &card.people)
                    .map(|one| one.id.clone());
                let ids: Vec<String> = ids.collect();
                entry.handled.extend(ids);
            })?;
            report
        };
        self.close(here, &report)?;
        self.note(here, |entry| entry.card = None)?;
        Ok(true)
    }
}

/// The world of `github/ci`, which this asks whether the checks are done
fn ci_world() -> World {
    World {
        needs: &["gh"],
        changes: None,
        settings: ci::SETTINGS,
    }
}

fn newer(here: &Here) -> End {
    End::Later(format!("there is a newer answer about #{}", here.number))
}

/// Take those out of people who were asked, or about whom the person has decided.
fn drop_handled(people: &mut Vec<Behind>, here: &Here) {
    let handled = here
        .entry
        .as_ref()
        .map(|entry| &entry.handled[..])
        .unwrap_or_default();
    people.retain(|one| !handled.contains(&one.id));
}

/// Is this the name of a card of this watcher?
fn is_card_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("ask") else {
        return false;
    };
    let Some((number, hash)) = rest.split_once('-') else {
        return false;
    };
    !number.is_empty()
        && number.bytes().all(|byte| byte.is_ascii_digit())
        && hash.len() == 8
        && hash
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}
