//! A maintainer invokes this directly, after publication. No goal, tracker or queue state is evidence.
use super::gh;
use crate::{
    answer::{Answer, End},
    git,
    state::Receipt,
    time,
    world::World,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path};

const QUERY: &str = r#"query receipt($owner:String!, $name:String!, $number:Int!, $tag:String!, $ref:String!, $cursor:String, $scan:Boolean!) {
 viewer { id login }
 repository(owner:$owner,name:$name) {
   databaseId nameWithOwner visibility
   release(tagName:$tag) { id tagName url publishedAt isDraft isPrerelease description }
   ref(qualifiedName:$ref) { target { __typename oid ... on Tag { target { __typename oid ... on Tag { target { __typename oid } } } } } }
   issue(number:$number) {
     id databaseId number url state locked updatedAt
     comments(first:100,after:$cursor) @include(if:$scan) {
       nodes { id author { ... on User { id } } body }
       pageInfo { hasNextPage endCursor }
     }
   }
 }
}"#;
const POST: &str = r#"mutation post($id:ID!, $body:String!) {
 addComment(input:{subjectId:$id, body:$body}) {
   commentEdge { node { id issue { id } author { ... on User { id } } body } }
 }
}"#;
pub(super) const CLOSE: &str = r#"mutation close($id:ID!) {
 closeIssue(input:{issueId:$id, stateReason:COMPLETED}) { issue { id state stateReason } }
}"#;

fn invalid() -> End {
    End::Broken("usage: release-receipt preview ISSUE TAG | post ISSUE TAG --approve-comment [--approve-close] --receipts DIR < preview.json".into())
}
fn person(reason: &str) -> End {
    End::Person(
        json!({"status":"blocked","reason":reason})
            .to_string()
            .into_bytes(),
    )
}
fn unavailable() -> End {
    End::Later(json!({"status":"unavailable"}).to_string())
}
fn answer(value: Value) -> Answer {
    Answer::Says(value.to_string().into_bytes())
}
fn nonempty(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.is_empty())
}
fn number(value: &Value) -> Option<u64> {
    value.as_u64().filter(|n| *n > 0)
}
pub(super) fn sha(text: &str) -> bool {
    text.len() == 40
        && text
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

struct Target<'a> {
    url: &'a str,
    owner: &'a str,
    name: &'a str,
    number: i32,
    tag: &'a str,
}
impl<'a> Target<'a> {
    fn parse(url: &'a str, tag: &'a str) -> Option<Self> {
        let full = url.strip_prefix("https://github.com/")?;
        let (owner, rest) = full.split_once('/')?;
        let (name, n) = rest.split_once("/issues/")?;
        for part in [owner, name] {
            if matches!(part, "" | "." | "..")
                || !part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            {
                return None;
            }
        }
        let number = n.parse::<i32>().ok()?;
        let version = tag.strip_prefix('v')?;
        if number <= 0
            || n != number.to_string()
            || version.split('.').count() != 3
            || version.split('.').any(|p| {
                p.parse::<u64>().is_err()
                    || p.starts_with('+')
                    || (p.starts_with('0') && p.len() > 1)
            })
        {
            return None;
        }
        Some(Self {
            url,
            owner,
            name,
            number,
            tag,
        })
    }
    fn page(&self, w: &World, scan: bool, cursor: Option<&str>) -> Result<Value, End> {
        api(
            w,
            QUERY,
            json!({"owner":self.owner,"name":self.name,"number":self.number,"tag":self.tag,
        "ref":format!("refs/tags/{}",self.tag),"scan":scan,"cursor":cursor}),
        )
    }
}

fn api(w: &World, query: &str, variables: Value) -> Result<Value, End> {
    let input = json!({"query":query,"variables":variables}).to_string();
    let response = gh::receipt_request(w, input.into_bytes()).map_err(|_| unavailable())?;
    if !response.succeeded() || !response.has_read_all {
        return Err(unavailable());
    }
    let mut v: Value = serde_json::from_slice(&response.out).map_err(|_| unavailable())?;
    if v.get("errors").is_some() || !v["data"].is_object() {
        return Err(unavailable());
    }
    Ok(v["data"].take())
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Preview {
    schema: u8,
    status: String,
    repository_id: u64,
    repository: String,
    issue_id: String,
    issue_database_id: u64,
    number: i32,
    url: String,
    state: String,
    updated: String,
    actor_id: String,
    login: String,
    release_id: String,
    published: String,
    tag: String,
    commit: String,
    release_url: String,
    landed: Vec<String>,
    completion: String,
    can_close: bool,
    body: String,
}

pub(super) fn evidence(url: &str, tag: &str, data: &Value) -> Option<Value> {
    let preview = Target::parse(url, tag)?.verify(data)?;
    Some(json!(preview))
}

struct Entry<'a> {
    text: &'a str,
    landed: Vec<String>,
    state: &'a str,
}

/// Only an exact annotation on one self-contained bullet can select text.
fn entry(notes: &str, issue: i32) -> Option<Entry<'_>> {
    let mut selected = None;
    let mut assigned = HashSet::new();
    let mut issues = HashSet::new();
    let mut lines = notes.lines().peekable();
    while let Some(line) = lines.next() {
        if !line.contains("pefleet-receipt-") {
            continue;
        }
        let (text, meta) = line
            .strip_prefix("- ")?
            .split_once(" <!-- pefleet-receipt-v1 issue=")?;
        let (id, rest) = meta.split_once(" commits=")?;
        let (ids, state) = rest.strip_suffix(" -->")?.split_once(" state=")?;
        let n = id.parse::<i32>().ok()?;
        if n < 1
            || id != n.to_string()
            || !issues.insert(n)
            || !matches!(state, "partial" | "complete")
            || text.contains("pefleet-receipt-")
        {
            return None;
        }
        let mut landed = vec![];
        for id in ids.split(',') {
            if !sha(id) || !assigned.insert(id) {
                return None;
            }
            landed.push(id.to_owned());
        }
        if n == issue {
            if text.trim().is_empty()
                || text.len() > 8000
                || text.contains(['@', '<', '>'])
                || text.chars().any(char::is_control)
                || lines
                    .clone()
                    .find(|l| !l.trim().is_empty())
                    .is_some_and(|l| !l.starts_with("- ") && !l.starts_with("### "))
            {
                return None;
            }
            selected = Some(Entry {
                text,
                landed,
                state,
            });
        }
    }
    selected
}

fn section<'a>(log: &'a str, version: &str) -> Option<&'a str> {
    let mut found = None;
    for (i, part) in log.split("\n## ").enumerate() {
        let part = if i == 0 {
            let Some(first) = part.strip_prefix("## ") else {
                continue;
            };
            first
        } else {
            part
        };
        let (header, body) = part.split_once('\n').unwrap_or((part, ""));
        if header.split_whitespace().next() == Some(version)
            && found.replace(body.trim_matches('\n')).is_some()
        {
            return None;
        }
    }
    found
}

impl Target<'_> {
    fn verify(&self, data: &Value) -> Option<Preview> {
        let viewer = &data["viewer"];
        let repo = &data["repository"];
        let issue = &repo["issue"];
        let release = &repo["release"];
        let repository = format!("{}/{}", self.owner, self.name);
        let release_url = format!("https://github.com/{repository}/releases/tag/{}", self.tag);
        if repo["nameWithOwner"] != repository
            || repo["visibility"] != "PUBLIC"
            || issue["number"] != self.number
            || issue["url"] != self.url
            || issue["locked"] != false
            || !matches!(issue["state"].as_str()?, "OPEN" | "CLOSED")
            || release["tagName"] != self.tag
            || release["url"] != release_url
            || release["isDraft"] != false
            || release["isPrerelease"] != false
        {
            return None;
        }
        let published = nonempty(&release["publishedAt"])?;
        let updated = nonempty(&issue["updatedAt"])?;
        time::seconds(published)?;
        time::seconds(updated)?;
        let mut object = &repo["ref"]["target"];
        while object["__typename"] == "Tag" {
            object = object.get("target")?;
        }
        let commit = nonempty(&object["oid"])?;
        if object["__typename"] != "Commit" || !sha(commit) {
            return None;
        }
        let git = git::release_history();
        if git.read(&["rev-parse", "--is-shallow-repository"]).ok()? != b"false\n" {
            return None;
        }
        let log = String::from_utf8(
            git.read(&["cat-file", "blob", &format!("{commit}:CHANGELOG.md")])
                .ok()?,
        )
        .ok()?
        .replace("\r\n", "\n");
        let notes = nonempty(&release["description"])?.replace("\r\n", "\n");
        if section(&log, &self.tag[1..])? != notes.trim_end_matches('\n') {
            return None;
        }
        let entry = entry(&notes, self.number)?;
        for id in &entry.landed {
            if !git.retained(id, commit).ok()? {
                return None;
            }
        }
        let repository_id = number(&repo["databaseId"])?;
        let issue_database_id = number(&issue["databaseId"])?;
        let marker = format!(
            "<!-- pefleet-release-v1 {repository_id} {issue_database_id} {} -->",
            self.tag
        );
        let partial = if entry.state == "partial" {
            "\nPart of this issue shipped."
        } else {
            ""
        };
        let longest = entry
            .text
            .split(|c| c != '`')
            .map(str::len)
            .max()
            .unwrap_or(0);
        let fence = "`".repeat(3.max(longest + 1));
        let body = format!(
            "Included in [{}]({release_url}).{partial}\n\n{fence}\n{}\n{fence}\n\n{marker}",
            self.tag, entry.text
        );
        Some(Preview {
            schema: 1,
            status: "ready".into(),
            repository_id,
            repository,
            issue_id: nonempty(&issue["id"])?.into(),
            issue_database_id,
            number: self.number,
            url: self.url.into(),
            state: issue["state"].as_str()?.into(),
            updated: updated.into(),
            actor_id: nonempty(&viewer["id"])?.into(),
            login: nonempty(&viewer["login"])?.into(),
            release_id: nonempty(&release["id"])?.into(),
            published: published.into(),
            tag: self.tag.into(),
            commit: commit.into(),
            release_url,
            landed: entry.landed,
            completion: entry.state.into(),
            can_close: entry.state == "complete" && issue["state"] == "OPEN",
            body,
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    schema: u8,
    issue: String,
    repo: u64,
    tag: String,
    actor: String,
    release: String,
    commit: String,
    phase: Phase,
}
#[derive(Serialize, Deserialize)]
enum Phase {
    CommentPending,
    Commented(String),
    ClosePending(String),
    Closed(String),
}

fn conflict() -> End {
    person("comment conflict")
}
fn uncertain() -> End {
    person("comment uncertain")
}
fn close_uncertain() -> End {
    person("comment posted, close uncertain")
}
fn stale() -> End {
    person("stale preview")
}

impl Preview {
    fn matches_comment(&self, node: &Value) -> bool {
        node["author"]["id"] == self.actor_id && node["body"] == self.body
    }
    fn outcome(&self, status: &str, id: &str) -> Answer {
        answer(json!({"status":status,"issue":self.issue_id,"comment":id}))
    }
    fn record(&self) -> Record {
        Record {
            schema: 1,
            issue: self.issue_id.clone(),
            repo: self.repository_id,
            tag: self.tag.clone(),
            actor: self.actor_id.clone(),
            release: self.release_id.clone(),
            commit: self.commit.clone(),
            phase: Phase::CommentPending,
        }
    }
}

impl Target<'_> {
    /// Compare every page to the first snapshot. Never infer absence from a failed read.
    fn scan(&self, w: &World) -> Result<(Preview, Option<String>), End> {
        let mut cursor = None;
        let mut seen = HashSet::new();
        let mut found = None;
        let mut snapshot = None;
        loop {
            let mut page = self.page(w, true, cursor.as_deref())?;
            let comments = page
                .pointer_mut("/repository/issue/comments")
                .ok_or_else(unavailable)?
                .take();
            if snapshot.as_ref().is_some_and(|s| s != &page) {
                return Err(stale());
            }
            let current = snapshot.get_or_insert(page);
            let issue = &current["repository"]["issue"];
            let marker = format!(
                "<!-- pefleet-release-v1 {} {} {} -->",
                current["repository"]["databaseId"], issue["databaseId"], self.tag
            );
            for node in comments["nodes"].as_array().ok_or_else(unavailable)? {
                if node["body"]
                    .as_str()
                    .ok_or_else(unavailable)?
                    .contains(&marker)
                    && found.replace(node.clone()).is_some()
                {
                    return Err(conflict());
                }
            }
            let info = &comments["pageInfo"];
            if !info["hasNextPage"].as_bool().ok_or_else(unavailable)? {
                let preview = self.verify(current).ok_or_else(stale)?;
                let id = match found {
                    None => None,
                    Some(node) if preview.matches_comment(&node) => {
                        Some(nonempty(&node["id"]).ok_or_else(conflict)?.to_owned())
                    }
                    _ => return Err(conflict()),
                };
                return Ok((preview, id));
            }
            let next = nonempty(&info["endCursor"])
                .ok_or_else(unavailable)?
                .to_owned();
            if !seen.insert(next.clone()) {
                return Err(unavailable());
            }
            cursor = Some(next);
        }
    }

    fn post(
        &self,
        w: &World,
        dir: &Path,
        close: bool,
        mut approved: Preview,
    ) -> Result<Answer, End> {
        if approved.url != self.url || approved.tag != self.tag {
            return Err(stale());
        }
        let git = git::release_history();
        let root = git
            .read(&["rev-parse", "--show-toplevel"])
            .map_err(|_| invalid())?;
        let root = Path::new(
            std::str::from_utf8(&root)
                .map_err(|_| invalid())?
                .strip_suffix('\n')
                .ok_or_else(invalid)?,
        );
        let key = format!(
            "{}-{}-{}",
            approved.repository_id, approved.issue_database_id, self.tag
        );
        let storage = || person("check the private receipt directory");
        let file = Receipt::lock(dir, root, w.sandbox(), &key).map_err(|_| storage())?;
        let (now, existing) = self.scan(w)?;
        let fresh = approved == now;
        // Our own successful write may advance the issue. Only reconcile in that case.
        approved.updated.clone_from(&now.updated);
        approved.state.clone_from(&now.state);
        approved.can_close = now.can_close;
        if approved != now {
            return Err(stale());
        }
        if close && now.completion != "complete" {
            return Err(person("partial issue"));
        }
        let saved: Option<Record> = file.read().map_err(|_| storage())?;
        let mut record = now.record();
        if let Some(old) = saved {
            if old.schema != 1
                || old.repo != record.repo
                || old.tag != record.tag
                || old.issue != record.issue
                || old.actor != record.actor
                || old.release != record.release
                || old.commit != record.commit
            {
                return Err(conflict());
            }
            match old.phase {
                Phase::CommentPending if existing.is_none() => return Err(uncertain()),
                Phase::CommentPending => {}
                Phase::Commented(ref id) | Phase::ClosePending(ref id) | Phase::Closed(ref id)
                    if existing.as_ref() != Some(id) =>
                {
                    return Err(conflict());
                }
                Phase::Closed(_) if now.state == "OPEN" => return Err(person("issue reopened")),
                Phase::ClosePending(_) if now.state == "OPEN" => return Err(close_uncertain()),
                Phase::Closed(id) | Phase::ClosePending(id) => {
                    record.phase = Phase::Closed(id.clone());
                    file.save(&record).map_err(|_| close_uncertain())?;
                    return Ok(now.outcome("already_closed", &id));
                }
                Phase::Commented(_) => {}
            }
        }
        let (id, status) = if let Some(id) = existing {
            (id, "already_posted")
        } else {
            if !fresh || now.state != "OPEN" {
                return Err(stale());
            }
            if self.verify(&self.page(w, false, None)?).as_ref() != Some(&now) {
                return Err(stale());
            }
            file.save(&record).map_err(|_| storage())?;
            let reply = api(w, POST, json!({"id":now.issue_id,"body":now.body}))
                .map_err(|_| uncertain())?;
            let node = &reply["addComment"]["commentEdge"]["node"];
            if !now.matches_comment(node) || node["issue"]["id"] != now.issue_id {
                return Err(uncertain());
            }
            (
                nonempty(&node["id"]).ok_or_else(uncertain)?.to_owned(),
                "posted",
            )
        };
        record.phase = if now.state == "CLOSED" {
            Phase::Closed(id.clone())
        } else {
            Phase::Commented(id.clone())
        };
        file.save(&record).map_err(|_| uncertain())?;
        if !close {
            return Ok(now.outcome(status, &id));
        }
        if now.state == "CLOSED" {
            return Ok(now.outcome("already_closed", &id));
        }
        if !fresh || !now.can_close {
            return Err(stale());
        }
        // Never guess whether an updatedAt change came from our own comment.
        let (checked, comment) = self
            .scan(w)
            .map_err(|_| person("comment posted, check before closing"))?;
        if checked != now || comment.as_ref() != Some(&id) {
            return Err(person("comment posted, preview again before closing"));
        }
        record.phase = Phase::ClosePending(id.clone());
        file.save(&record).map_err(|_| storage())?;
        let reply = api(w, CLOSE, json!({"id":now.issue_id})).map_err(|_| close_uncertain())?;
        let issue = &reply["closeIssue"]["issue"];
        if issue["id"] != now.issue_id
            || issue["state"] != "CLOSED"
            || issue["stateReason"] != "COMPLETED"
        {
            return Err(close_uncertain());
        }
        record.phase = Phase::Closed(id.clone());
        file.save(&record).map_err(|_| close_uncertain())?;
        Ok(now.outcome("closed", &id))
    }
}

pub fn run(w: &World) -> Result<Answer, End> {
    let args = w.args();
    let words: Vec<_> = args
        .iter()
        .map(|s| s.to_str().ok_or_else(invalid))
        .collect::<Result<_, _>>()?;
    let [mode, url, tag, rest @ ..] = words.as_slice() else {
        return Err(invalid());
    };
    let target = Target::parse(url, tag).ok_or_else(invalid)?;
    if *mode == "preview" && rest.is_empty() {
        return Ok(match target.verify(&target.page(w, false, None)?) {
            Some(preview) => answer(json!(preview)),
            None => answer(json!({"status":"skipped","reason":"no verified public entry"})),
        });
    }
    if *mode != "post" {
        return Err(invalid());
    }
    let (close, path) = match rest {
        ["--approve-comment", "--receipts", dir] => (false, dir),
        ["--approve-comment", "--approve-close", "--receipts", dir] => (true, dir),
        _ => return Err(invalid()),
    };
    let approved = serde_json::from_slice(&w.input()?).map_err(|_| invalid())?;
    if !w.fixed_github_login() {
        return Err(person("use a fixed GH_TOKEN or GITHUB_TOKEN for posting"));
    }
    w.may_change();
    target.post(w, Path::new(path), close, approved)
}
