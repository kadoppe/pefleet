//! A single issue, explicitly reviewed against a live Project snapshot.
use super::release_receipt::{CLOSE, evidence, sha};
use crate::{
    answer::{Answer, End},
    git, state,
    tracker::{Tracker, planned},
    world::World,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn invalid() -> End {
    End::Broken("incomplete or changed Project issue".into())
}

fn word(v: &Value) -> Result<&str, End> {
    v.as_str().filter(|s| !s.is_empty()).ok_or_else(invalid)
}

fn inspect(t: &Tracker, row: &Value) -> Result<Value, End> {
    let grant = &row["binding"];
    let b = &grant["selection"];
    let policy = word(&row["policy"])?;
    let tag = !matches!(policy, "landed-only" | "release-required");
    let mut vars = json!({"entry":word(&row["entry"])?});
    let (args, release) = if tag {
        vars["tag"] = json!(policy);
        vars["ref"] = json!(format!("refs/tags/{policy}"));
        (
            "$entry:ID!,$tag:String!,$ref:String!",
            r#"
          databaseId visibility
          release(tagName:$tag){id tagName url publishedAt isDraft isPrerelease description}
          ref(qualifiedName:$ref){target{__typename oid ... on Tag {target{__typename oid ... on Tag {target{__typename oid}}}}}}"#,
        )
    } else {
        ("$entry:ID!", "")
    };
    let content = "content{__typename ... on Issue {
        id databaseId url number repository{id nameWithOwner} state title body updatedAt locked viewerCanClose
        timelineItems(first:1,itemTypes:[REOPENED_EVENT]){totalCount}
        subIssuesSummary{total completed}
        subIssues(first:100){totalCount nodes{id url state stateReason} pageInfo{hasNextPage}}
    }}";
    let selection = format!(
        r#"
        viewer{{id login}}
        repository(owner:$owner,name:$name){{defaultBranchRef{{target{{oid}}}} {release} }}
        entry:node(id:$entry){{... on ProjectV2Item {{
          {} {content}
        }} }}"#,
        planned::ENTRY
    );
    let mut data = planned::bound(t, b, args, &selection, "", vars)?;
    let entry = &data["entry"];
    let live = planned::with_content(t, b, entry, content)?.ok_or_else(invalid)?;
    if live["state"] != "issue"
        || live["option"] != grant["done"]
        || ["entry", "item", "url"].iter().any(|k| live[*k] != row[*k])
        || data["viewer"]["id"] != word(&grant["viewer"])?
        || data["field"]["options"]
            .as_array()
            .is_none_or(|a| a.iter().filter(|o| o["id"] == grant["done"]).count() != 1)
    {
        return Err(invalid());
    }
    let issue = entry["content"].clone();
    let children = &issue["subIssues"];
    let nodes = children["nodes"].as_array().ok_or_else(invalid)?;
    let mut seen = BTreeSet::new();
    let mut open = vec![];
    let mut reasons = vec![];
    if children["pageInfo"]["hasNextPage"] != false
        || children["totalCount"] != nodes.len()
        || issue["subIssuesSummary"]["total"] != nodes.len()
    {
        return Err(invalid());
    }
    for child in nodes {
        if !seen.insert(word(&child["id"])?) {
            return Err(invalid());
        }
        let url = word(&child["url"])?;
        match word(&child["state"])? {
            "OPEN" => open.push(url),
            "CLOSED" => {}
            _ => return Err(invalid()),
        }
    }
    if !open.is_empty() {
        reasons.push("open sub-issues")
    }
    if issue["subIssuesSummary"]["completed"] != nodes.len()
        || nodes
            .iter()
            .any(|n| n["state"] == "CLOSED" && n["stateReason"] != "COMPLETED")
    {
        reasons.push("sub-issues not confirmed complete")
    }
    if issue["timelineItems"]["totalCount"]
        .as_u64()
        .ok_or_else(invalid)?
        != 0
    {
        reasons.push("issue reopened")
    }
    if issue["viewerCanClose"] != true || issue["locked"] != false {
        reasons.push("locked or cannot close")
    }
    word(&issue["updatedAt"])?;
    word(&issue["title"])?;
    issue["body"].as_str().ok_or_else(invalid)?;
    let tip = word(&data["repository"]["defaultBranchRef"]["target"]["oid"])?.to_owned();
    let commit = row["work"]["evidence"]["whole"]["commit"]
        .as_str()
        .unwrap_or("");
    let git = git::release_history();
    let landed = sha(commit)
        && sha(&tip)
        && git
            .read(&["rev-parse", "--is-shallow-repository"])
            .is_ok_and(|v| v == b"false\n")
        && git.retained(commit, &tip).unwrap_or(false);
    if !landed {
        reasons.push("landing not verified on default branch")
    }
    let mut receipt = Value::Null;
    if tag {
        data["repository"]["issue"] = issue.clone();
        receipt = evidence(word(&row["url"])?, policy, &data).unwrap_or_default();
        if receipt["can_close"] != true
            || !receipt["landed"]
                .as_array()
                .is_some_and(|a| a.iter().any(|c| c == commit))
        {
            reasons.push("partial or unverified release")
        }
    } else if policy != "landed-only" {
        reasons.push("release required")
    }
    Ok(
        json!({"issue":issue,"open":open,"tip":tip,"landed":landed,"release":receipt,"missing":reasons}),
    )
}

pub fn run(w: &World) -> Result<Answer, End> {
    let q: Value = serde_json::from_slice(&w.input()?).map_err(|_| invalid())?;
    let row = &q["row"];
    let binding = &row["binding"];
    let t = Tracker::of(w)?;
    if w.goal().is_some()
        || binding["host"] != "github.com"
        || !t.matches("github.com", word(&binding["repo"])?)
    {
        return Err(invalid());
    }
    let now = inspect(&t, row)?;
    let answer = |v: Value| Ok(Answer::Says(v.to_string().into_bytes()));
    let args = w.args();
    let mode = args.first().and_then(|s| s.to_str());
    if mode == Some("inspect") {
        return answer(now);
    }
    let id = word(&now["issue"]["id"])?;
    if mode != Some("close")
        || !w.fixed_github_login()
        || !w.setting("PEFLEET_GITHUB_CONFIG").is_empty()
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
        || row["status"] != "ready"
        || row["work"]["target"] != "Done"
        || row["work"]["url"] != row["url"]
        || now != row["evidence"]
        || now["missing"] != json!([])
    {
        return answer(json!("refused before sending"));
    }
    w.may_change();
    state::reserve_close(w, row, &q["guard"], id).ok_or_else(invalid)?;
    let result = t.document(CLOSE, json!({"id":id}), false)?;
    let issue = &result["closeIssue"]["issue"];
    if issue["id"] != id || issue["state"] != "CLOSED" || issue["stateReason"] != "COMPLETED" {
        return Err(invalid());
    }
    answer(json!("closed"))
}
