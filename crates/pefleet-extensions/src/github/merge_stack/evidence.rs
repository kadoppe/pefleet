//! GitHub evidence for one poll. Never infer consent from the follower's summary.
use super::{End, Head, World, gh, later, stop};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;

const QUERY: &str = r#"query stackReview($url: URI!) {
 people: nodes(ids: PEOPLE) { __typename id ... on User { login } }
 resource(url: $url) { ... on PullRequest {
 id number url state viewerDidAuthor author { ... on User { id } } isDraft isCrossRepository
 headRefName headRefOid baseRefName baseRefOid mergeCommit { oid } stack { __typename }
 baseRepository { id url mergeCommitAllowed squashMergeAllowed rebaseMergeAllowed defaultBranchRef { name target { oid } } }
 isInMergeQueue isMergeQueueEnabled autoMergeRequest { __typename } mergeable mergeStateStatus reviewDecision
 reviewRequests(first: 100) { totalCount pageInfo { hasNextPage } nodes { __typename } }
 writers: latestOpinionatedReviews(first: 100, writersOnly: true) { ...Opinions }
 allReviews: latestOpinionatedReviews(first: 100, writersOnly: false) { ...Opinions }
 commits(last: 1) { nodes { commit { oid statusCheckRollup {
 state contexts(first: 100) { totalCount pageInfo { hasNextPage } nodes {
 __typename ... on CheckRun { id status conclusion } ... on StatusContext { context state }
 } } } } } }
 } } }
 fragment Opinions on PullRequestReviewConnection {
 totalCount pageInfo { hasNextPage } nodes { state author { __typename login ... on User { id } ... on Bot { id } } commit { oid } }
 }"#;

pub(super) fn oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64)
        && s.bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

fn word(v: &Value) -> Result<&str, End> {
    v.as_str()
        .filter(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-=".contains(&c))
        })
        .ok_or_else(incomplete)
}

fn incomplete() -> End {
    later("incomplete GitHub evidence")
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Pull {
    pub id: String,
    number: u64,
    url: String,
    pub state: String,
    viewer_did_author: bool,
    author: Value,
    is_draft: bool,
    is_cross_repository: bool,
    head_ref_name: String,
    head_ref_oid: String,
    pub base_ref_name: String,
    pub base_ref_oid: String,
    merge_commit: Value,
    stack: Value,
    base_repository: Value,
    is_in_merge_queue: bool,
    is_merge_queue_enabled: bool,
    auto_merge_request: Value,
    mergeable: String,
    merge_state_status: String,
    review_decision: Value,
    review_requests: Value,
    writers: Value,
    all_reviews: Value,
    commits: Value,
}

#[derive(Deserialize)]
struct Data {
    people: Vec<Value>,
    resource: Pull,
}

pub(super) fn read(w: &World, head: &Head, ids: &[String]) -> Result<(Pull, Vec<String>), End> {
    let query = QUERY.replace("PEOPLE", &serde_json::json!(ids).to_string());
    let out = gh::graphql_output(w, &head.url, &query, &[("url", &head.url)]);
    if !out.succeeded() {
        return Err(later("GitHub did not answer"));
    }
    let doc: Value = serde_json::from_slice(&out.out).map_err(|_| incomplete())?;
    if doc.get("errors").is_some() || !doc["data"]["resource"].is_object() {
        return Err(incomplete());
    }
    let Data {
        people,
        resource: p,
    } = serde_json::from_value(doc["data"].clone()).map_err(|_| incomplete())?;
    if people.len() != ids.len() {
        return Err(incomplete());
    }
    let mut logins = vec![];
    for (user, id) in people.iter().zip(ids) {
        if user["__typename"] != "User" || user["id"] != *id {
            return Err(stop("check the registered reviewer IDs"));
        }
        logins.push(format!("{} ({id})", word(&user["login"])?));
    }
    if p.url != head.url
        || p.number != head.number
        || p.head_ref_name != head.branch
        || p.head_ref_oid != head.sha
        || p.is_cross_repository
        || !p.viewer_did_author
        || p.id.is_empty()
        || p.base_repository["url"] != head.url.split("/pull/").next().unwrap_or_default()
    {
        return Err(stop(&format!(
            "#{} changed identity, owner or head",
            head.number
        )));
    }
    Ok((p, logins))
}

fn complete(page: &Value) -> Result<&[Value], End> {
    let nodes = page["nodes"].as_array().ok_or_else(incomplete)?;
    if page["totalCount"].as_u64() != Some(nodes.len() as u64)
        || nodes.len() > 100
        || page["pageInfo"]["hasNextPage"] != false
    {
        return Err(incomplete());
    }
    Ok(nodes)
}

impl Pull {
    pub fn repo(&self) -> Result<&str, End> {
        word(&self.base_repository["id"])
    }
    pub fn method(&self, chosen: &str) -> Result<&'static str, End> {
        let mut ways = vec![];
        for (key, name) in [
            ("mergeCommitAllowed", "MERGE"),
            ("squashMergeAllowed", "SQUASH"),
            ("rebaseMergeAllowed", "REBASE"),
        ] {
            if self.base_repository[key].as_bool().ok_or_else(incomplete)?
                && (chosen.is_empty() || chosen == name.to_ascii_lowercase())
            {
                ways.push(name);
            }
        }
        match ways.as_slice() {
            [one] => Ok(one),
            _ => Err(stop("choose an allowed PEFLEET_GITHUB_MERGE_METHOD")),
        }
    }
    pub fn merged(&self, target: &str) -> Result<String, End> {
        let sha = word(&self.merge_commit["oid"])?;
        if self.state != "MERGED" || self.base_ref_name != target || !oid(sha) {
            return Err(stop("unexpected merge result"));
        }
        Ok(sha.into())
    }
    pub fn stacked(&self) -> Result<bool, End> {
        if self.stack.is_null() {
            Ok(false)
        } else if matches!(
            self.stack["__typename"].as_str(),
            Some("Stack" | "PullRequestStack")
        ) {
            Ok(true)
        } else {
            Err(incomplete())
        }
    }

    fn approved(&self, ids: &[String]) -> Result<bool, End> {
        let author = word(&self.author["id"])?;
        let all = complete(&self.all_reviews)?;
        let writers = complete(&self.writers)?;
        let mut yes = false;
        for list in [all, writers] {
            let mut seen = HashSet::new();
            for review in list {
                if review["state"] == "CHANGES_REQUESTED" {
                    return Err(stop("a reviewer requested changes"));
                }
                let user = &review["author"];
                let id = word(&user["id"])?;
                if !seen.insert(id)
                    || review["state"] != "APPROVED"
                    || !matches!(user["__typename"].as_str(), Some("User" | "Bot"))
                    || !oid(word(&review["commit"]["oid"])?)
                {
                    return Err(incomplete());
                }
            }
        }
        for review in writers {
            if !all.contains(review) {
                return Err(incomplete());
            }
            let user = &review["author"];
            if user["__typename"] == "User"
                && user["id"] != author
                && ids.iter().any(|id| user["id"] == *id)
                && review["commit"]["oid"] == self.head_ref_oid
            {
                yes = true
            }
        }
        match self.review_decision.as_str() {
            Some("CHANGES_REQUESTED") => Err(stop("changes requested")),
            Some("APPROVED" | "REVIEW_REQUIRED") => Ok(complete(&self.review_requests)?.is_empty()
                && self.review_decision == "APPROVED"
                && yes),
            _ => Err(incomplete()),
        }
    }

    fn green(&self) -> Result<bool, End> {
        let nodes = self.commits["nodes"].as_array().ok_or_else(incomplete)?;
        if nodes.len() != 1 || nodes[0]["commit"]["oid"] != self.head_ref_oid {
            return Err(incomplete());
        }
        let roll = &nodes[0]["commit"]["statusCheckRollup"];
        let mut done = match roll["state"].as_str() {
            Some("SUCCESS") => true,
            Some("PENDING" | "EXPECTED") => false,
            Some("ERROR" | "FAILURE") => return Err(stop("a check failed")),
            _ => return Err(incomplete()),
        };
        let contexts = complete(&roll["contexts"])?;
        if contexts.is_empty() {
            return Err(stop("no checks"));
        }
        let mut seen = HashSet::new();
        for item in contexts {
            let (key, result) =
                match item["__typename"].as_str() {
                    Some("CheckRun") => (
                        &item["id"],
                        match item["status"].as_str() {
                            Some("COMPLETED") => item["conclusion"].as_str(),
                            Some(
                                "IN_PROGRESS" | "QUEUED" | "WAITING" | "PENDING" | "REQUESTED",
                            ) if item.get("conclusion") == Some(&Value::Null) => Some("PENDING"),
                            _ => None,
                        },
                    ),
                    Some("StatusContext") => (&item["context"], item["state"].as_str()),
                    _ => return Err(incomplete()),
                };
            if !seen.insert(
                key.as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(incomplete)?,
            ) {
                return Err(incomplete());
            }
            match result {
                Some("SUCCESS") => (),
                Some("PENDING" | "EXPECTED") => done = false,
                Some(_) => return Err(stop("a check did not pass")),
                None => return Err(incomplete()),
            }
        }
        Ok(done)
    }

    /// A known blocker wins over a wait. Only None permits the next verification.
    pub fn waiting(&self, target: &str, ids: &[String]) -> Result<Option<&'static str>, End> {
        if self.state != "OPEN"
            || !self.merge_commit.is_null()
            || self.is_in_merge_queue
            || self.is_merge_queue_enabled
            || !self.auto_merge_request.is_null()
        {
            return Err(stop("not open for a direct merge"));
        }
        let default = &self.base_repository["defaultBranchRef"];
        if default["name"] != target {
            return Err(stop("target is not the default branch"));
        }
        let approved = self.approved(ids);
        let green = self.green();
        // Even when one response is partial, report a definite veto from the other.
        if let Err(e @ End::Person(_)) = green {
            return Err(e);
        }
        let approved = approved?;
        let green = green?;
        if self.mergeable == "CONFLICTING" || self.merge_state_status == "DIRTY" {
            return Err(stop("merge conflict"));
        }
        if self.base_ref_name != target {
            return Err(later("waiting for the new base"));
        }
        if !oid(&self.base_ref_oid) || default["target"]["oid"] != self.base_ref_oid {
            return Err(later("base tip is changing"));
        }
        if self.is_draft {
            return Ok(Some("draft"));
        }
        if !approved {
            return Ok(Some("waiting for a human approval of this commit"));
        }
        if !green {
            return Ok(Some("checks pending"));
        }
        if self.mergeable == "UNKNOWN" || self.merge_state_status == "UNKNOWN" {
            return Err(later("GitHub is computing mergeability"));
        }
        if self.mergeable != "MERGEABLE" || self.merge_state_status != "CLEAN" {
            return Err(stop("GitHub does not report a clean merge"));
        }
        Ok(None)
    }
}
