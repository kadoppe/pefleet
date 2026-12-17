//! Helper: the comments on a pull request, and which of them nobody has dealt with. It only asks.
//!
//! The texts in what it prints are those of the people who count, and of the answers of pefleet. Whatever others have
//! written is only counted, because an agent reads it.

use std::collections::BTreeMap;
use std::ffi::OsStr;

use serde::Deserialize;
use serde_json::{Map, Number, Value, json};

use super::gh;
use crate::answer::{Answer, End};
use crate::json::{self, Object};
use crate::time;
use crate::world::{Setting, World};

pub const PEOPLE: &str = "PEFLEET_GITHUB_COMMENT_PEOPLE";
pub const SETTINGS: &[Setting] = &[(PEOPLE, "")];

/// The most questions about one pull request
const CALLS: usize = 10;

const QUERY: &str = "query comments($url: URI!, $threads: String, $reviews: String, $talk: String) {
  viewer { id }
  resource(url: $url) { ... on PullRequest { id number state headRefName headRefOid baseRef { target { oid } } author { ...who }
    reviewRequests(first: 100) { nodes { requestedReviewer { ... on Node { id } } } }
    latestOpinionatedReviews(first: 100) { nodes { state submittedAt author { ...who } commit { oid } } }
    reviewThreads(first: 50, after: $threads) { pageInfo { hasNextPage endCursor }
      nodes { id isResolved path line originalLine comments(first: 100) { totalCount nodes { url state ...said } } } }
    reviews(first: 100, after: $reviews) { pageInfo { hasNextPage endCursor } nodes { url state submittedAt ...said } }
    comments(first: 100, after: $talk) { pageInfo { hasNextPage endCursor } nodes { url ...said } } } } }
fragment who on Actor { __typename login ... on Node { id } ... on User { databaseId } }
fragment said on Comment { id body createdAt lastEditedAt authorAssociation viewerDidAuthor author { ...who } editor { ...who }
  ... on Minimizable { isMinimized } ... on Reactable { reactionGroups { content viewerHasReacted } } }";

/// `github/open-comments URL`: one JSON object, or 20 if there is too much to read
pub fn run(world: &World) -> Result<Answer, End> {
    let args = world.args();
    let url = args
        .first()
        .and_then(|url| url.to_str())
        .unwrap_or_default();
    let comments = read(world, url)?;
    Ok(Answer::Says(json::as_jq_writes(&comments)))
}

/// The world in which another extension asks this one, with the settings of this one
pub fn world() -> World {
    World {
        needs: &["gh"],
        changes: None,
        settings: SETTINGS,
    }
}

/// What `github/open-comments` prints about the pull request at this URL
pub fn read(world: &World, url: &str) -> Result<Value, End> {
    let host = host(url).ok_or_else(|| End::Broken("usage: open-comments URL".into()))?;
    let people = people(world)?;
    let pages = pages(world, url, host)?;
    summary(url, &people, &pages).ok_or_else(|| gh::unexpected(url))
}

/// The host of an address of GitHub, if it is one
fn host(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://")?;
    let (host, path) = rest.split_once('/')?;
    let is_host = |byte: u8| byte.is_ascii_alphanumeric() || b".:-".contains(&byte);
    let is_fine = !host.is_empty()
        && host.bytes().all(is_host)
        && !path.is_empty()
        && path.bytes().all(|byte| (b'!'..=b'~').contains(&byte));
    is_fine.then_some(host)
}

/// The IDs of the people whose comments count
fn people(world: &World) -> Result<Vec<String>, End> {
    let setting = world.setting(PEOPLE);
    let setting = setting.to_string_lossy();
    let people: Vec<String> = setting.split_ascii_whitespace().map(String::from).collect();
    if people.is_empty() {
        let why = format!("{PEOPLE} is empty, so nobody's comments count");
        return Err(End::Broken(why));
    }
    let is_id = |id: &String| {
        let rest = id.strip_prefix("github:").unwrap_or_default();
        let is_fine = |byte: u8| byte.is_ascii_alphanumeric() || b"_=-".contains(&byte);
        !rest.is_empty() && rest.bytes().all(is_fine)
    };
    if !people.iter().all(is_id) {
        let why = format!("{PEOPLE} has to be IDs such as github:1001, with blanks between them");
        return Err(End::Broken(why));
    }
    Ok(people)
}

#[derive(Deserialize)]
struct Document {
    data: Object<Data>,
    /// An answer with errors is none.
    #[serde(default)]
    errors: Option<Value>,
}

#[derive(Deserialize)]
struct Data {
    viewer: Object<Viewer>,
    resource: Object<Page>,
}

#[derive(Deserialize)]
struct Viewer {
    id: String,
}

/// What GitHub says about the pull request, with one page of each kind of comment
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    #[serde(skip)]
    me: String,
    id: String,
    number: u64,
    state: String,
    head_ref_name: String,
    head_ref_oid: String,
    #[serde(default)]
    base_ref: Option<Object<BaseRef>>,
    #[serde(default)]
    author: Option<Object<Who>>,
    #[serde(default)]
    review_requests: Option<Object<Requests>>,
    #[serde(default)]
    latest_opinionated_reviews: Option<Object<Opinions>>,
    review_threads: Object<Connection<Thread>>,
    reviews: Object<Connection<Said>>,
    comments: Object<Connection<Said>>,
}

#[derive(Deserialize)]
struct BaseRef {
    #[serde(default)]
    target: Option<Object<Target>>,
}

#[derive(Deserialize)]
struct Target {
    #[serde(default)]
    oid: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", bound = "T: serde::de::DeserializeOwned")]
struct Connection<T> {
    nodes: Vec<Object<T>>,
    page_info: Object<PageInfo>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageInfo {
    has_next_page: bool,
    #[serde(default)]
    end_cursor: Option<String>,
}

/// Who has written something. Only a person has a number.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Who {
    #[serde(default, rename = "__typename")]
    typename: Option<String>,
    #[serde(default)]
    login: Option<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    database_id: Option<u64>,
}

#[derive(Deserialize)]
struct Requests {
    #[serde(default)]
    nodes: Option<Vec<Option<Object<Request>>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Request {
    #[serde(default)]
    requested_reviewer: Option<Map<String, Value>>,
}

#[derive(Deserialize)]
struct Opinions {
    #[serde(default)]
    nodes: Option<Vec<Object<Opinion>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Opinion {
    #[serde(default)]
    state: Value,
    #[serde(default)]
    submitted_at: Option<String>,
    #[serde(default)]
    author: Option<Object<Who>>,
    #[serde(default)]
    commit: Option<Object<Commit>>,
}

#[derive(Deserialize)]
struct Commit {
    #[serde(default)]
    oid: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Thread {
    id: String,
    #[serde(default)]
    is_resolved: Option<bool>,
    #[serde(default)]
    path: Value,
    #[serde(default)]
    line: Value,
    #[serde(default)]
    original_line: Value,
    comments: Object<Comments>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Comments {
    total_count: u64,
    nodes: Vec<Object<Said>>,
}

/// A comment, a review, or a comment in the conversation
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Said {
    id: String,
    url: String,
    #[serde(default)]
    state: Option<String>,
    body: String,
    created_at: String,
    #[serde(default)]
    last_edited_at: Option<String>,
    #[serde(default)]
    author_association: Option<String>,
    #[serde(default)]
    viewer_did_author: Option<bool>,
    #[serde(default)]
    author: Option<Object<Who>>,
    #[serde(default)]
    editor: Option<Object<Who>>,
    #[serde(default)]
    is_minimized: Option<bool>,
    #[serde(default)]
    reaction_groups: Option<Vec<Object<Group>>>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Group {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    viewer_has_reacted: Option<bool>,
}

/// Where the next page of each kind begins. A kind that has ended keeps its cursor, so it is empty from then on.
#[derive(Default)]
struct Cursors {
    threads: Option<String>,
    reviews: Option<String>,
    talk: Option<String>,
}

/// All pages, as long as there are more and it is not too much
fn pages(world: &World, url: &str, host: &str) -> Result<Vec<Page>, End> {
    let mut next: Option<Cursors> = None;
    let mut pages: Vec<Page> = Vec::new();
    for _ in 0..CALLS {
        let variables = match &next {
            None => json!({"url": url}),
            Some(at) => {
                json!({"url": url, "threads": at.threads, "reviews": at.reviews, "talk": at.talk})
            }
        };
        let input = json!({"query": QUERY, "variables": variables}).to_string();
        // Without the header, old comments have another ID, until GitHub changes that. An answer with errors makes gh fail.
        let args = ["api", "graphql", "--hostname", host];
        let args = [
            &args[..],
            &["-H", "X-Github-Next-Global-ID: 1", "--input", "-"],
        ]
        .concat();
        let said = gh::output(world, &args, OsStr::new(""), input.as_bytes())?;
        if !said.succeeded() {
            return Err(gh::no_answer(gh::reason(&said.err)));
        }
        let page = page(&said.out).ok_or_else(|| gh::unexpected(url))?;
        let head = pages
            .first()
            .map_or(&page.head_ref_oid, |first| &first.head_ref_oid);
        if *head != page.head_ref_oid {
            return Err(gh::no_answer(&format!("somebody pushed to {url} just now")));
        }
        let all = [
            &page.review_threads.page_info,
            &page.reviews.page_info,
            &page.comments.page_info,
        ];
        let more = all.iter().any(|info| info.has_next_page);
        let before = next.take().unwrap_or_default();
        let cursor = |info: &PageInfo, before: Option<String>| info.end_cursor.clone().or(before);
        next = more.then(|| Cursors {
            threads: cursor(all[0], before.threads),
            reviews: cursor(all[1], before.reviews),
            talk: cursor(all[2], before.talk),
        });
        pages.push(page);
        if next.is_none() {
            let unread = pages.iter().flat_map(|page| &page.review_threads.nodes);
            let mut unread = unread.filter(|thread| thread.is_resolved != Some(true));
            if unread.any(|thread| thread.comments.total_count > thread.comments.nodes.len() as u64)
            {
                return Err(too_much(&pages));
            }
            return Ok(pages);
        }
    }
    Err(too_much(&pages))
}

fn too_much(pages: &[Page]) -> End {
    let number = pages.first().map_or(0, |page| page.number);
    End::Person(format!("#{number} has too many comments to read. Look yourself").into_bytes())
}

/// One page, if the answer is one
fn page(out: &[u8]) -> Option<Page> {
    let document: Document = serde_json::from_slice::<Object<Document>>(out).ok()?.0;
    if document.errors.is_some() {
        return None;
    }
    let data = document.data.0;
    let mut page = data.resource.0;
    page.me = data.viewer.0.id;
    Some(page)
}

/// Each one once, ordered by its ID, as jq's `unique_by(.id)` gives them
fn unique<T: Clone>(all: impl Iterator<Item = T>, id: impl Fn(&T) -> &str) -> Vec<T> {
    let mut found: BTreeMap<String, T> = BTreeMap::new();
    for one in all {
        found.entry(id(&one).to_string()).or_insert(one);
    }
    found.into_values().collect()
}

impl Who {
    /// Who has deleted their account is nobody.
    fn person(who: Option<&Object<Who>>) -> String {
        match who.map(|who| &who.0) {
            Some(Who {
                typename: Some(kind),
                database_id: Some(number),
                ..
            }) if kind == "User" => {
                format!("github:{number}")
            }
            Some(Who {
                typename,
                id: Some(id),
                ..
            }) if typename.as_deref() != Some("User") => format!("github:{id}"),
            _ => "nobody".into(),
        }
    }

    fn login(who: Option<&Object<Who>>) -> String {
        let login = who.and_then(|who| who.login.clone());
        login.unwrap_or_else(|| "ghost".into())
    }
}

impl Said {
    fn time(&self) -> &str {
        self.last_edited_at.as_deref().unwrap_or(&self.created_at)
    }

    /// Has pefleet said with 👀 that it has seen it?
    fn is_seen(&self) -> bool {
        let groups = self.reaction_groups.iter().flatten();
        let mut groups = groups.map(|group| &group.0);
        groups.any(|group| {
            group.content.as_deref() == Some("EYES") && group.viewer_has_reacted == Some(true)
        })
    }

    /// The answer of pefleet that it is: the thread and the time of the decision. Anybody can write such a mark, and a
    /// maintainer of the repository can edit what I have written.
    fn answer(&self, me: &str) -> Option<(String, Value)> {
        let edited_by_me = self.editor.as_ref().and_then(|editor| editor.id.as_deref()) == Some(me);
        let is_mine =
            self.viewer_did_author == Some(true) && (self.last_edited_at.is_none() || edited_by_me);
        is_mine.then(|| marker(&self.body)).flatten()
    }
}

/// The mark at the end of an answer of pefleet: `<!-- pefleet:answer THREAD AT -->`
fn marker(body: &str) -> Option<(String, Value)> {
    const START: &str = "<!-- pefleet:answer ";
    let mut from = 0;
    while let Some(at) = body[from..].find(START) {
        let start = from + at;
        if let Some(found) = marker_at(&body[start + START.len()..]) {
            return Some(found);
        }
        from = start + 1;
    }
    None
}

fn marker_at(rest: &str) -> Option<(String, Value)> {
    let length = rest
        .bytes()
        .take_while(|byte| (b'!'..=b'~').contains(byte))
        .count();
    let (thread, rest) = rest.split_at(length);
    let rest = rest.strip_prefix(' ').filter(|_| length > 0)?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let (at, rest) = rest.split_at(digits);
    let rest = rest.strip_prefix(" -->").filter(|_| digits > 0)?;
    if !rest.chars().all(char::is_whitespace) {
        return None;
    }
    let at = match at.parse::<u64>() {
        Ok(at) => Value::from(at),
        Err(_) => Value::from(Number::from_f64(at.parse().ok()?)?),
    };
    Some((thread.into(), at))
}

/// A comment as it is printed, and whether it is shown
struct Told {
    value: Value,
    counts: bool,
    shown: bool,
    at: String,
    id: String,
}

/// What jq's `.. // null` gives for a text that may be missing
fn or_null(text: Option<&str>) -> Value {
    text.map_or(Value::Null, Value::from)
}

fn summary(url: &str, people: &[String], pages: &[Page]) -> Option<Value> {
    let pr = pages.first()?;
    let me = pr.me.as_str();
    let listed = |who: Option<&Object<Who>>| people.contains(&Who::person(who));
    let heard = |said: &Said| {
        listed(said.author.as_ref())
            && (said.last_edited_at.is_none() || listed(said.editor.as_ref()))
            && said.is_minimized != Some(true)
    };
    let told = |said: &Said| {
        let answer = said.answer(me);
        let heard = heard(said);
        let counts = heard && answer.is_none() && !said.is_seen();
        let author = said.author.as_ref();
        let value = json!({
            "id": said.id, "url": said.url, "person": Who::person(author),
            "node": or_null(author.and_then(|who| who.id.as_deref())), "login": Who::login(author),
            "is_user": author.and_then(|who| who.typename.as_deref()) == Some("User"),
            "text": said.body, "at": said.time(), "is_answer": answer.is_some(), "counts": counts,
        });
        Told {
            value,
            counts,
            shown: heard || answer.is_some(),
            at: said.time().into(),
            id: said.id.clone(),
        }
    };
    let thread = |kind: &str,
                  path: &Value,
                  line: &Value,
                  resolved: Option<bool>,
                  comments: &[&Said]| {
        let all: Vec<Told> = comments.iter().map(|said| told(said)).collect();
        let open: Vec<&Told> = all.iter().filter(|said| said.counts).collect();
        let times: Option<Vec<i64>> = open.iter().map(|said| time::seconds(&said.at)).collect();
        let newest = times?.into_iter().max();
        Some(json!({
            "kind": kind, "path": path, "line": line, "open": resolved != Some(true) && !open.is_empty(),
            "newest": newest, "version": open.iter().map(|said| format!("{}@{}", said.id, said.at)).collect::<Vec<_>>(),
            "left_out": all.iter().filter(|said| !said.shown).count(),
            "comments": all.iter().filter(|said| said.shown).map(|said| said.value.clone()).collect::<Vec<_>>(),
        }))
    };

    let threads = pages
        .iter()
        .flat_map(|page| page.review_threads.nodes.iter().map(|thread| &thread.0));
    let threads = unique(threads, |thread| &thread.id);
    let threads: Vec<(&Thread, Vec<&Said>)> = threads
        .into_iter()
        .map(|thread| {
            let nodes = thread.comments.nodes.iter().map(|said| &said.0);
            let nodes = nodes.filter(|said| said.state.as_deref() != Some("PENDING"));
            (thread, nodes.collect::<Vec<_>>())
        })
        .filter(|(_, comments)| !comments.is_empty())
        .collect();
    let reviews = pages
        .iter()
        .flat_map(|page| page.reviews.nodes.iter().map(|said| &said.0));
    let reviews = unique(reviews, |said| &said.id);
    let submitted: Vec<&Said> = reviews
        .iter()
        .copied()
        .filter(|said| said.state.as_deref() != Some("PENDING"))
        .collect();
    let talk = pages
        .iter()
        .flat_map(|page| page.comments.nodes.iter().map(|said| &said.0));
    let talk = unique(talk, |said| &said.id);
    let bodies: Vec<&Said> = submitted
        .iter()
        .copied()
        .filter(|said| said.body.chars().any(|c| !c.is_whitespace()))
        .collect();
    // Each with whether its thread is resolved
    let mut all: Vec<(&Said, Option<bool>)> = Vec::new();
    for (thread, comments) in &threads {
        all.extend(comments.iter().map(|said| (*said, thread.is_resolved)));
    }
    all.extend(bodies.iter().map(|said| (*said, None)));
    all.extend(talk.iter().map(|said| (*said, None)));

    let opinions = pr
        .latest_opinionated_reviews
        .iter()
        .flat_map(|all| all.nodes.iter().flatten());
    let opinions: Vec<&Opinion> = opinions.map(|opinion| &opinion.0).collect();
    let approvals = opinions
        .iter()
        .filter(|opinion| opinion.state == "APPROVED");
    let approved = approvals
        .filter_map(|opinion| opinion.submitted_at.as_deref())
        .max();

    let requests = pr
        .review_requests
        .iter()
        .flat_map(|all| all.nodes.iter().flatten().flatten());
    let requests =
        requests.filter_map(|request| request.requested_reviewer.as_ref()?.get("id")?.as_str());
    let requested: Vec<&str> = requests.collect();

    let authors = submitted
        .iter()
        .filter_map(|said| said.author.as_ref().filter(|who| who.id.is_some()));
    let reviewers = unique(authors.map(|who| &who.0), |who| {
        who.id.as_deref().unwrap_or_default()
    });
    let reviewers: Vec<Value> = reviewers
        .into_iter()
        .map(|who| {
            let mut theirs = opinions.iter().filter(|opinion| opinion.author.as_ref().and_then(|author| author.id.as_ref()) == who.id.as_ref());
            let opinion = theirs.next_back().map(|opinion| {
                let commit = opinion.commit.as_ref().map_or(Value::Null, |commit| commit.oid.clone());
                json!({"state": opinion.state, "commit": commit, "at": or_null(opinion.submitted_at.as_deref())})
            });
            json!({"id": who.id, "login": who.login, "is_bot": who.typename.as_deref() != Some("User"), "opinion": opinion})
        })
        .collect();

    let mut shown = Vec::new();
    for (one, comments) in &threads {
        let line = match &one.line {
            Value::Null | Value::Bool(false) => &one.original_line,
            line => line,
        };
        let told = thread("thread", &one.path, line, one.is_resolved, comments)?;
        shown.push((one.id.as_str(), comments[0].url.as_str(), told));
    }
    for (kind, all) in [("review", &bodies), ("comment", &talk)] {
        for said in all.iter() {
            let told = thread(kind, &Value::Null, &Value::Null, Some(false), &[said])?;
            shown.push((said.id.as_str(), said.url.as_str(), told));
        }
    }
    let threads: Vec<Value> = shown
        .into_iter()
        .filter(|(_, _, told)| {
            told["comments"]
                .as_array()
                .is_some_and(|all| !all.is_empty())
        })
        .map(|(id, url, told)| {
            let mut entry = json!({"id": id, "url": url});
            entry.as_object_mut()?.extend(told.as_object()?.clone());
            Some(entry)
        })
        .collect::<Option<_>>()?;

    let markers: Vec<Value> = all
        .iter()
        .filter_map(|(said, _)| {
            let (thread, decided) = said.answer(me)?;
            Some(json!({"thread": thread, "decided": decided, "url": said.url}))
        })
        .collect();
    let unheard: Vec<Value> = all
        .iter()
        .filter(|(said, over)| {
            let unlisted = !listed(said.author.as_ref()) || (said.last_edited_at.is_some() && !listed(said.editor.as_ref()));
            let dealt_with = said.viewer_did_author == Some(true) || said.is_minimized == Some(true) || *over == Some(true) || said.is_seen();
            let association = said.author_association.as_deref();
            let is_close = matches!(association, Some("OWNER" | "MEMBER" | "COLLABORATOR"));
            let is_late = approved.is_none_or(|approved| said.time() > approved);
            unlisted && !dealt_with && is_close && is_late
        })
        .map(|(said, _)| json!({"url": said.url, "login": Who::login(said.author.as_ref()), "at": said.time()}))
        .collect();

    let base = pr
        .base_ref
        .as_ref()
        .and_then(|base| base.target.as_ref())
        .and_then(|target| target.oid.as_deref());
    Some(json!({
        "url": url, "number": pr.number, "id": pr.id, "state": pr.state,
        "author": or_null(pr.author.as_ref().and_then(|who| who.id.as_deref())),
        "branch": pr.head_ref_name, "head": pr.head_ref_oid, "base": or_null(base), "me": me,
        "draft_review": reviews.iter().any(|said| said.state.as_deref() == Some("PENDING") && said.viewer_did_author == Some(true)),
        "requested": requested, "reviewers": reviewers, "threads": threads, "markers": markers, "unheard": unheard,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_address_of_github_is_asked() {
        assert_eq!(host("https://github.com/o/r/pull/1"), Some("github.com"));
        assert_eq!(
            host("https://git.example.com:8443/x"),
            Some("git.example.com:8443")
        );
        for wrong in [
            "",
            "http://github.com/o",
            "https://github.com/",
            "https://github.com",
            "https://a b/c",
            "https://a/b c",
            "https://a/b\n",
        ] {
            assert_eq!(host(wrong), None, "{wrong:?}");
        }
    }

    #[test]
    fn the_mark_of_an_answer_is_at_its_end() {
        let at = |text: &str| marker(text).map(|(thread, at)| format!("{thread} {at}"));
        assert_eq!(
            at("Done. <!-- pefleet:answer T9 5 -->").as_deref(),
            Some("T9 5")
        );
        assert_eq!(
            at("x <!-- pefleet:answer T 5 --> \n\t").as_deref(),
            Some("T 5")
        );
        assert_eq!(
            at("<!-- pefleet:answer A 1 --> <!-- pefleet:answer B 2 -->").as_deref(),
            Some("B 2")
        );
        assert_eq!(at("<!-- pefleet:answer T 007 -->").as_deref(), Some("T 7"));
        for none in [
            "<!-- pefleet:answer T 5 --> more",
            "<!-- pefleet:answer  5 -->",
            "<!-- pefleet:answer T x -->",
            "<!-- pefleet:answer Tä 5 -->",
            "<!-- pefleet:answer T 5-->",
        ] {
            assert_eq!(at(none), None, "{none}");
        }
    }
}
