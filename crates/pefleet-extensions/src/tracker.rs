//! Tracker: what GitHub knows about issues, for `pefleet issues` and `pefleet add --from`. It only asks, and judges nothing:
//! whose text may be used is up to pefleet. `docs/ISSUES.md` describes the questions and the answers.
//!
//! Strangers can have written the titles and texts. They are passed on as they are, and never become a word of a command.

mod comment;
pub(crate) mod planned;

use std::collections::BTreeSet;
use std::ffi::OsString;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::answer::{Answer, End};
use crate::github::gh;
use crate::json::{self, Object, given};
use crate::time;
use crate::world::{Setting, World};

const ISSUES: &str = "PEFLEET_GITHUB_ISSUES";
const ACCEPTED: &str = "PEFLEET_GITHUB_ACCEPTED";
const CONFIG: &str = "PEFLEET_GITHUB_CONFIG";
pub const SETTINGS: &[Setting] = &[(ISSUES, ""), (ACCEPTED, "accepted"), (CONFIG, "")];

const WHO: &str =
    "fragment who on Actor { __typename login ... on Node { id } ... on User { databaseId } }";
const OPEN: &str = "query($owner: String!, $name: String!, $page: String) {
  repository(owner: $owner, name: $name) { nameWithOwner
    issues(first: 100, after: $page, states: OPEN) { nodes { id author { ...who } } pageInfo { hasNextPage endCursor } } } }";

/// What a full query asks about an issue. The first page of everything has no cursors. The query `MORE` gets the next ones
/// of a single issue.
const ISSUE: &str = "
fragment issue on Issue { __typename id url state title body createdAt lastEditedAt
  repository { nameWithOwner } author { ...who } editor { ...who } labels(first: 100) { nodes { name } }
  userContentEdits(first: 50, after: $edits) { nodes { editedAt editor { ...who } } pageInfo { hasNextPage endCursor } }
  timelineItems(first: 50, after: $events, itemTypes: [LABELED_EVENT, RENAMED_TITLE_EVENT]) {
    nodes { __typename ... on LabeledEvent { createdAt label { name } actor { ...who } }
      ... on RenamedTitleEvent { createdAt actor { ...who } } }
    pageInfo { hasNextPage endCursor } } }";
const FIND: &str =
    "query($owner: String!, $name: String!, $number: Int!, $edits: String, $events: String) {
  repository(owner: $owner, name: $name) { nameWithOwner issue(number: $number) { ...issue } } }";
const ITEMS: &str = "query($owner: String!, $name: String!, $ids: [ID!]!, $edits: String, $events: String) {
  repository(owner: $owner, name: $name) { nameWithOwner } nodes(ids: $ids) { __typename ...issue } }";
const LABELED: &str = "query($owner: String!, $name: String!, $label: String!, $page: String, $edits: String, $events: String) {
  viewer { ...who } repository(owner: $owner, name: $name) { nameWithOwner
    issues(first: 50, after: $page, states: OPEN, labels: [$label]) { nodes { ...issue } pageInfo { hasNextPage endCursor } } } }";
const MORE: &str = "query($ids: [ID!]!, $edits: String, $events: String) { nodes(ids: $ids) { __typename ...issue } }";

/// So many issues are asked for at once
const BATCH: usize = 50;

/// Somebody, or something such as a bot, as GitHub knows them
#[derive(Deserialize)]
struct Actor {
    #[serde(rename = "__typename")]
    kind: String,
    login: String,
    /// What is no person has only this one.
    #[serde(default)]
    id: Option<String>,
    /// Only a person has this one, so that nothing else can have the ID of one.
    #[serde(default, rename = "databaseId")]
    number: Option<i64>,
}

#[derive(Deserialize)]
struct Label {
    name: String,
}

#[derive(Deserialize)]
#[serde(bound = "T: DeserializeOwned")]
struct Nodes<T> {
    nodes: Vec<Object<T>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageInfo {
    has_next_page: bool,
    #[serde(deserialize_with = "given")]
    end_cursor: Option<String>,
}

impl PageInfo {
    /// For each connection, require progress whenever another page is promised.
    fn check(&self, seen: &mut BTreeSet<String>) -> Result<(), End> {
        if self.has_next_page {
            let cursor = self.end_cursor.as_ref().ok_or_else(unexpected)?;
            if cursor.is_empty() || !seen.insert(cursor.clone()) {
                return Err(unexpected());
            }
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct Authorship {
    id: String,
    #[serde(deserialize_with = "given")]
    author: Option<Object<Actor>>,
}

/// A list with a part of what there is. A node that is `null` could hide something, so there is none.
#[derive(Deserialize)]
#[serde(bound = "T: DeserializeOwned", rename_all = "camelCase")]
struct Page<T> {
    nodes: Vec<Object<T>>,
    page_info: Object<PageInfo>,
}

impl<T> Page<T> {
    /// Take on the nodes of the next page.
    fn and_then(&mut self, next: Page<T>) {
        self.nodes.extend(next.nodes);
        let (info, next) = (&mut self.page_info.0, next.page_info.0);
        info.has_next_page = next.has_next_page;
        info.end_cursor = next.end_cursor.or(info.end_cursor.take());
    }
}

/// A change of the text
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Edit {
    edited_at: String,
    #[serde(deserialize_with = "given")]
    editor: Option<Object<Actor>>,
}

/// A label that was set, or a new title. The query asks for nothing else, and these are the fields of both.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Event {
    #[serde(rename = "__typename")]
    kind: String,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    label: Option<Object<Label>>,
    #[serde(default)]
    actor: Option<Object<Actor>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Issue {
    id: String,
    url: String,
    /// No enum: the script compared it with `OPEN` only.
    state: String,
    title: String,
    body: String,
    created_at: String,
    #[serde(deserialize_with = "given")]
    last_edited_at: Option<String>,
    #[serde(deserialize_with = "given")]
    author: Option<Object<Actor>>,
    #[serde(deserialize_with = "given")]
    editor: Option<Object<Actor>>,
    labels: Object<Nodes<Label>>,
    user_content_edits: Object<Page<Edit>>,
    timeline_items: Object<Page<Event>>,
}

/// The next pages of one issue
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct More {
    id: String,
    user_content_edits: Object<Page<Edit>>,
    timeline_items: Object<Page<Event>>,
}

/// Somebody, as `docs/ISSUES.md` describes them
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
struct Who {
    id: String,
    name: String,
}

#[derive(Serialize)]
struct Change {
    by: Who,
    at: i64,
}

/// An issue, as `docs/ISSUES.md` describes it
#[derive(Serialize)]
struct Shown<'a> {
    item: String,
    url: &'a str,
    open: bool,
    title: &'a str,
    text: &'a str,
    author: Who,
    edits: Vec<Change>,
    accepted: Option<Change>,
}

#[derive(Serialize)]
struct Looked<'a> {
    me: Who,
    issues: Vec<Shown<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    authored: Option<Vec<Shown<'a>>>,
}

/// The repository with the issues, and how to ask about it
pub(crate) struct Tracker<'a> {
    world: &'a World,
    host: String,
    owner: String,
    name: String,
    account: OsString,
}

pub fn run(world: &World) -> Result<Answer, End> {
    // pefleet takes no answer of a program that has not read everything.
    let question = world.input()?;
    let tracker = Tracker::of(world)?;
    let label = world.setting(ACCEPTED).to_string_lossy().into_owned();
    let wanted = label.to_ascii_lowercase();
    let usage = || {
        End::Broken("usage: github find|look, with the question as JSON on standard input".into())
    };
    let argument = world.args().into_iter().next().ok_or_else(usage)?;
    let written = match argument.to_str() {
        Some("comment") => comment::read_one(&tracker, &question)?,
        Some("planned") => planned::page(&tracker, &question)?,
        Some("find") if question_of(&question)?.contains_key("binding") => {
            planned::find(&tracker, &question, &wanted)?
        }
        Some("find") => {
            let mut issues = tracker.find(&question)?;
            tracker.complete(&mut issues)?;
            let [issue] = &issues[..] else {
                return Err(unexpected());
            };
            json::as_jq_writes(&shown(issue, &wanted)?)
        }
        Some("look") => {
            let question = question_of(&question)?;
            let authors: Option<BTreeSet<String>> = question
                .get("authors")
                .map(|value| {
                    serde_json::from_value(value.clone())
                        .map_err(|_| End::Broken("authors must be a list of IDs".into()))
                })
                .transpose()?;
            let (mut issues, me) = tracker.look(&question, &label)?;
            tracker.complete(&mut issues)?;
            let me: Option<Object<Actor>> = read(me)?;
            let extra = authors
                .as_ref()
                .map(|ids| tracker.authored(ids, &issues))
                .transpose()?;

            let looked = Looked {
                me: who(me.as_ref())?,
                issues: show_all(&issues, &wanted)?,
                authored: extra
                    .as_ref()
                    .map(|list| show_all(list, &wanted))
                    .transpose()?,
            };
            json::as_jq_writes(&looked)
        }
        _ => return Err(usage()),
    };
    Ok(Answer::Says(written))
}

impl<'a> Tracker<'a> {
    pub(crate) fn matches(&self, host: &str, repo: &str) -> bool {
        self.host == host && format!("{}/{}", self.owner, self.name) == repo
    }

    pub(crate) fn of(world: &'a World) -> Result<Self, End> {
        let setting = world.setting(ISSUES);
        let wrong = || {
            let setting = setting.to_string_lossy();
            End::Broken(format!(
                "{ISSUES} has to be owner/repository, and is: {setting}"
            ))
        };
        let text = setting.to_str().ok_or_else(wrong)?;
        let full = match text.matches('/').count() {
            0 | 1 => format!("github.com/{text}"),
            _ => text.to_string(),
        };
        let fits = |part: &str, more: &str| {
            !part.is_empty()
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-".contains(c) || more.contains(c))
        };
        let [host, owner, name] = full.split('/').collect::<Vec<_>>()[..] else {
            return Err(wrong());
        };
        if !fits(host, ".:") || !fits(owner, "_") || !fits(name, "._") {
            return Err(wrong());
        }
        Ok(Tracker {
            world,
            host: host.into(),
            owner: owner.into(),
            name: name.into(),
            account: world.setting(CONFIG),
        })
    }

    /// The issue at the address in the question
    fn find(&self, question: &[u8]) -> Result<Vec<Issue>, End> {
        let question = question_of(question)?;
        let url = question.get("url").and_then(Value::as_str).unwrap_or("");
        // The shell left out the line ends at the end.
        let url = url.trim_end_matches('\n');
        let (front, number) = url.rsplit_once('/').unwrap_or((url, url));
        // The address decides which host is asked, so only the one from the settings counts.
        let (host, owner, name) = (&self.host, &self.owner, &self.name);
        let issues = format!("https://{host}/{owner}/{name}/issues");
        let is_number = number.len() <= 9
            && number.starts_with(|c: char| ('1'..='9').contains(&c))
            && number.bytes().all(|b| b.is_ascii_digit());
        if !front.eq_ignore_ascii_case(&issues) || !is_number {
            return Err(End::Broken(format!(
                "this is no issue of {owner}/{name}, whose addresses look like {issues}/1: {url}"
            )));
        }
        let number: u32 = number.parse().map_err(|_| unexpected())?;
        let data = self.ask(
            FIND,
            json!({"owner": owner, "name": name, "number": number}),
        )?;
        let mut issues = vec![];
        self.keep(&data, &["repository", "issue"], false, &mut issues)?;
        if issues.is_empty() {
            return Err(End::Broken(format!(
                "there is no issue at {url}, or this account cannot see it"
            )));
        }
        Ok(issues)
    }

    /// The issues that the question names, and with `accepted` also those with the label. Then who asks.
    fn look(
        &self,
        question: &serde_json::Map<String, Value>,
        label: &str,
    ) -> Result<(Vec<Issue>, Value), End> {
        let items = match question.get("items") {
            None | Some(Value::Null) => &vec![],
            Some(Value::Array(items)) => items,
            Some(_) => return Err(End::Broken("the items of the question are no list".into())),
        };
        let ids = items.iter().filter_map(Value::as_str);
        let ids: Vec<&str> = ids
            .filter_map(|item| item.strip_prefix("github:"))
            .collect();
        let (owner, name) = (&self.owner, &self.name);
        let mut issues = vec![];
        for ids in ids.chunks(BATCH) {
            let data = self.ask(ITEMS, json!({"owner": owner, "name": name, "ids": ids}))?;
            self.keep(&data, &["nodes"], true, &mut issues)?;
        }
        let accepted = question.get("accepted") == Some(&Value::Bool(true));
        let expanded = question.contains_key("authors");
        let mut seen = BTreeSet::new();
        let mut page = Value::Null;
        loop {
            let variables = json!({"owner": owner, "name": name, "label": label, "page": page});
            let mut data = self.query(LABELED, variables, !expanded)?;
            if !accepted {
                return Ok((issues, data["viewer"].take()));
            }
            let before = issues.len();
            self.keep(&data, &["repository", "issues", "nodes"], true, &mut issues)?;
            // A named issue may be gone. Every entry on a labeled page must be accounted for.
            if expanded {
                let nodes = data["repository"]["issues"]["nodes"]
                    .as_array()
                    .ok_or_else(unexpected)?;
                if issues.len() - before != nodes.len() {
                    return Err(unexpected());
                }
            }
            let info = at(&data, &["repository", "issues", "pageInfo"])?;
            let info: Object<PageInfo> = read(info.clone())?;
            info.check(&mut seen)?;
            if !info.has_next_page {
                return Ok((issues, data["viewer"].take()));
            }
            page = Value::String(info.0.end_cursor.ok_or_else(unexpected)?);
        }
    }

    /// Scan only IDs and authors. Fetch full histories only for matches missing from the ordinary listing.
    fn authored(&self, authors: &BTreeSet<String>, known: &[Issue]) -> Result<Vec<Issue>, End> {
        if authors.is_empty() {
            return Ok(vec![]);
        }
        let known: BTreeSet<_> = known.iter().map(|one| &one.id).collect();
        let mut ids = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut page = None;
        loop {
            let variables = json!({"owner": self.owner, "name": self.name, "page": page});
            let data = self.query(OPEN, variables, false)?;
            let repository = &data["repository"];
            let name = repository["nameWithOwner"]
                .as_str()
                .ok_or_else(unexpected)?;
            if !name.eq_ignore_ascii_case(&format!("{}/{}", self.owner, self.name)) {
                return Err(unexpected());
            }
            let found: Object<Page<Authorship>> = read(repository["issues"].clone())?;
            for one in found.0.nodes {
                if one.id.is_empty() {
                    return Err(unexpected());
                }
                if !known.contains(&one.id) && authors.contains(&who(one.author.as_ref())?.id) {
                    ids.insert(one.0.id);
                }
            }
            let info = found.0.page_info.0;
            info.check(&mut seen)?;
            if !info.has_next_page {
                break;
            }
            page = info.end_cursor;
        }
        let ids: Vec<_> = ids.into_iter().collect();
        let mut issues = vec![];
        for batch in ids.chunks(BATCH) {
            let variables = json!({"owner":self.owner,"name":self.name,"ids":batch});
            let data = self.query(ITEMS, variables, false)?;
            self.keep(&data, &["nodes"], true, &mut issues)?;
        }
        self.complete(&mut issues)?;
        // Missing, transferred or changed between the scan and the detail request.
        if issues.iter().map(|one| &one.id).ne(&ids) {
            return Err(unexpected());
        }
        for issue in &issues {
            if issue.state != "OPEN" || !authors.contains(&who(issue.author.as_ref())?.id) {
                return Err(unexpected());
            }
        }
        Ok(issues)
    }

    /// The data of the answer to a query with these variables. An issue that is gone is no failure: it is `null`, and then
    /// gh fails although there is an answer.
    fn ask(&self, query: &str, variables: Value) -> Result<Value, End> {
        self.query(query, variables, true)
    }

    fn query(&self, query: &str, variables: Value, allow_gone: bool) -> Result<Value, End> {
        let issue = if query == OPEN { "" } else { ISSUE };
        self.document(&format!("{query} {WHO} {issue}"), variables, allow_gone)
    }

    pub(crate) fn document(
        &self,
        query: &str,
        variables: Value,
        allow_gone: bool,
    ) -> Result<Value, End> {
        let body = json!({"query": query, "variables": variables});
        let args = [
            "api",
            "graphql",
            "--hostname",
            &self.host,
            // Without it, old issues have IDs of another form, until GitHub changes them.
            "-H",
            "X-Github-Next-Global-ID: 1",
            "--input",
            "-",
        ];
        let said = gh::output(
            self.world,
            &args,
            &self.account,
            body.to_string().as_bytes(),
        );
        let said = said.map_err(aside)?;
        let answer = json::lossy(&said.out);
        let data = answer.as_ref().and_then(|answer| answer.get("data"));
        let data = data.filter(|data| data.is_object());
        if !said.succeeded() {
            let errors = answer.as_ref().and_then(|answer| answer.get("errors"));
            let errors = errors.and_then(Value::as_array);
            let not_found = |error: &Value| error.get("type") == Some(&json!("NOT_FOUND"));
            let only_gone = errors.is_some_and(|errors| errors.iter().all(not_found));
            if !allow_gone || data.is_none() || !only_gone {
                return Err(later(gh::reason(&said.err)));
            }
        }
        if !allow_gone && answer.as_ref().is_some_and(|a| a.get("errors").is_some()) {
            return Err(unexpected());
        }
        data.cloned().ok_or_else(unexpected)
    }

    /// Add the issues at this place of the data. Those of another repository, or what is no issue, do not count.
    fn keep(
        &self,
        data: &Value,
        place: &[&str],
        many: bool,
        issues: &mut Vec<Issue>,
    ) -> Result<(), End> {
        let here = at(data, &["repository", "nameWithOwner"]).ok();
        let Some(here) = here.and_then(Value::as_str) else {
            let (owner, name, host) = (&self.owner, &self.name, &self.host);
            return Err(End::Broken(format!(
                "there is no repository {owner}/{name} on {host}, or this account cannot see it"
            )));
        };
        let found = at(data, place)?;
        let nodes = match (many, found) {
            (false, one) => std::slice::from_ref(one),
            (true, Value::Array(all)) => all,
            (true, _) => return Err(unexpected()),
        };
        for node in nodes {
            if node.is_null() || at(node, &["__typename"])? != "Issue" {
                continue;
            }
            if at(node, &["repository", "nameWithOwner"])? == here {
                issues.push(read::<Object<Issue>>(node.clone())?.0);
            }
        }
        Ok(())
    }

    /// Get every edit and event. One that is left out here could not be noticed later. An issue can come twice: because it
    /// was asked for, and because it has the label.
    fn complete(&self, issues: &mut Vec<Issue>) -> Result<(), End> {
        issues.sort_by(|one, other| one.id.cmp(&other.id));
        issues.dedup_by(|one, other| one.id == other.id);
        for issue in issues {
            let mut edits = BTreeSet::new();
            let mut events = BTreeSet::new();
            while issue.user_content_edits.page_info.has_next_page
                || issue.timeline_items.page_info.has_next_page
            {
                issue.user_content_edits.page_info.check(&mut edits)?;
                issue.timeline_items.page_info.check(&mut events)?;
                let variables = json!({
                    "ids": [issue.id],
                    "edits": issue.user_content_edits.page_info.end_cursor,
                    "events": issue.timeline_items.page_info.end_cursor,
                });
                let data = self.query(MORE, variables, false)?;
                let more: Object<More> = read(data["nodes"][0].clone())?;
                if issue.id != more.id {
                    return Err(unexpected());
                }
                issue
                    .user_content_edits
                    .0
                    .and_then(more.0.user_content_edits.0);
                issue.timeline_items.0.and_then(more.0.timeline_items.0);
            }
        }
        Ok(())
    }
}

fn show_all<'a>(issues: &'a [Issue], wanted: &str) -> Result<Vec<Shown<'a>>, End> {
    issues.iter().map(|issue| shown(issue, wanted)).collect()
}

/// The issue as pefleet gets it. `wanted` is the label in lower case.
fn shown<'a>(issue: &'a Issue, wanted: &str) -> Result<Shown<'a>, End> {
    let mut edits = vec![];
    for edit in &issue.user_content_edits.nodes {
        if edit.edited_at != issue.created_at {
            edits.push((seconds(Some(&edit.edited_at))?, who(edit.editor.as_ref())?));
        }
    }
    // Besides the edits, the history has the first version of the text, as soon as there is a second one.
    if let Some(time) = &issue.last_edited_at {
        edits.push((seconds(Some(time))?, who(issue.editor.as_ref())?));
    }
    for event in &issue.timeline_items.nodes {
        if event.kind == "RenamedTitleEvent" {
            edits.push((
                seconds(event.created_at.as_ref())?,
                who(event.actor.as_ref())?,
            ));
        }
    }
    edits.sort();
    edits.dedup();

    let is_wanted = |name: &str| name.to_ascii_lowercase() == wanted;
    let mut accepted = None;
    if issue
        .labels
        .nodes
        .iter()
        .any(|label| is_wanted(&label.name))
    {
        let mut last: Option<&Event> = None;
        for event in &issue.timeline_items.nodes {
            if event.kind != "LabeledEvent" {
                continue;
            }
            let label = event.label.as_ref().ok_or_else(unexpected)?;
            // Of several at the same time, the last one counts.
            if is_wanted(&label.name) && last.is_none_or(|last| event.created_at >= last.created_at)
            {
                last = Some(event);
            }
        }
        if let Some(event) = last {
            let at = seconds(event.created_at.as_ref())?;
            accepted = Some(Change {
                by: who(event.actor.as_ref())?,
                at,
            });
        }
    }
    Ok(Shown {
        item: format!("github:{}", issue.id),
        url: &issue.url,
        open: issue.state == "OPEN",
        title: &issue.title,
        text: &issue.body,
        author: who(issue.author.as_ref())?,
        edits: edits
            .into_iter()
            .map(|(at, by)| Change { by, at })
            .collect(),
        accepted,
    })
}

/// Who has deleted their account is nobody.
fn who(actor: Option<&Object<Actor>>) -> Result<Who, End> {
    let Some(actor) = actor else {
        return Ok(Who {
            id: "github:deleted".into(),
            name: "ghost".into(),
        });
    };
    let id = match actor.kind.as_str() {
        "User" => actor.number.map(|number| number.to_string()),
        _ => actor.id.clone(),
    };
    let id = id.ok_or_else(unexpected)?;
    Ok(Who {
        id: format!("github:{id}"),
        name: actor.login.clone(),
    })
}

fn seconds(time: Option<&String>) -> Result<i64, End> {
    time.and_then(|time| time::seconds(time))
        .ok_or_else(unexpected)
}

/// The question, which is an object
fn question_of(question: &[u8]) -> Result<serde_json::Map<String, Value>, End> {
    match json::lossy(question) {
        Some(Value::Object(question)) => Ok(question),
        _ => Err(End::Broken("the question is no JSON object".into())),
    }
}

/// What is at this place of a value, as jq finds it: in `null`, everything is `null`, and in what is no object, nothing
fn at<'v>(value: &'v Value, place: &[&str]) -> Result<&'v Value, End> {
    const NULL: &Value = &Value::Null;
    let mut here = value;
    for key in place {
        here = match here {
            Value::Null => NULL,
            Value::Object(object) => object.get(*key).unwrap_or(NULL),
            _ => return Err(unexpected()),
        };
    }
    Ok(here)
}

fn read<T: DeserializeOwned>(value: Value) -> Result<T, End> {
    serde_json::from_value(value).map_err(|_| unexpected())
}

fn later(why: &str) -> End {
    End::Unanswered(format!("cannot ask GitHub: {why}\n"))
}

fn unexpected() -> End {
    later("unexpected answer")
}

/// The standard output of a tracker is its answer, so a reason to ask later goes to the standard error.
fn aside(end: End) -> End {
    match end {
        End::Later(why) => End::Unanswered(format!("{why}\n")),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn actor(value: Value) -> Result<Who, End> {
        let actor: Object<Actor> = read(value)?;
        who(Some(&actor))
    }

    #[test]
    fn only_a_person_has_an_id_that_is_a_number() {
        let person = json!({"__typename": "User", "login": "ada", "id": "U_1", "databaseId": 1});
        assert_eq!(actor(person).unwrap().id, "github:1");
        let bot = json!({"__typename": "Bot", "login": "b", "id": "B_1", "databaseId": 2});
        assert_eq!(actor(bot).unwrap().id, "github:B_1");
        for nobody in [
            json!({"__typename": "User", "login": "ada", "id": "U_1"}),
            json!({"__typename": "User", "login": "ada", "databaseId": 1.5}),
            json!({"__typename": "Bot", "login": "b", "databaseId": 2}),
            json!({"__typename": "Bot", "login": "b", "id": null}),
            json!({"__typename": "Bot", "id": "B_1"}),
            json!(["Bot", "b", "B_1"]),
        ] {
            assert!(actor(nobody.clone()).is_err(), "{nobody}");
        }
        assert_eq!(who(None).unwrap().id, "github:deleted");
    }

    #[test]
    fn a_place_is_found_as_jq_finds_it() {
        let value = json!({"a": {"b": 1}, "n": null, "s": "x"});
        assert_eq!(at(&value, &["a", "b"]).unwrap(), &json!(1));
        assert_eq!(at(&value, &["n", "b", "c"]).unwrap(), &Value::Null);
        assert_eq!(at(&value, &["z", "b"]).unwrap(), &Value::Null);
        assert!(at(&value, &["s", "b"]).is_err());
        assert!(at(&value, &["a", "b", "c"]).is_err());
    }
}
