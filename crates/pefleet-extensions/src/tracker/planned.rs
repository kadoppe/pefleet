//! Read board membership by ID. The issue number alone is local to a repository.
use super::*;

const BINDING: &str = "
 repository(owner:$owner,name:$name){id nameWithOwner}
 field: node(id:$field){ ... on ProjectV2SingleSelectField {
   id name project {id} options {id name}
 }}";
pub(crate) const ENTRY: &str = "
 id isArchived project {id}
 fieldValues(first:100,after:$fields){nodes{__typename ... on ProjectV2ItemFieldSingleSelectValue {
    field {... on ProjectV2SingleSelectField {id}} optionId
 }} pageInfo {hasNextPage endCursor}}";
const CONTENT: &str = "id number url repository{id nameWithOwner}";
const ARGS: &str = "$owner:String!, $name:String!, $field:ID!, $fields:String";

fn word(v: &Value) -> Result<&str, End> {
    v.as_str()
        .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_graphic()))
        .ok_or_else(unexpected)
}

pub(crate) fn bound(
    t: &Tracker,
    b: &Value,
    extra: &str,
    selection: &str,
    fragments: &str,
    mut vars: Value,
) -> Result<Value, End> {
    vars["owner"] = json!(t.owner);
    vars["name"] = json!(t.name);
    vars["field"] = json!(word(&b["field"])?);
    let query = format!("query({ARGS},{extra}){{ {BINDING} {selection} }} {fragments}");
    let data = t.document(&query, vars, false)?;
    let field = &data["field"];
    let options = field["options"].as_array().ok_or_else(unexpected)?;
    let option = word(&b["option"])?;
    if word(&data["repository"]["id"])? != word(&b["repository"])?
        || !word(&data["repository"]["nameWithOwner"])?
            .eq_ignore_ascii_case(&format!("{}/{}", t.owner, t.name))
        || field["id"] != b["field"]
        || word(&field["project"]["id"])? != word(&b["project"])?
        || options.iter().filter(|o| o["id"] == option).count() != 1
    {
        return Err(later("check the project, repository, field and option IDs"));
    }
    Ok(data)
}

/// A missing field means unset only if the connection is complete.
fn row(t: &Tracker, b: &Value, entry: &Value, all: bool) -> Result<Option<Value>, End> {
    let identity = if all {
        format!("content{{__typename ... on Issue {{ {CONTENT} state }} }}")
    } else {
        String::new()
    };
    with_content(t, b, entry, &identity)
}

/// Request the same content on each page so a change cannot hide between pages.
pub(crate) fn with_content(
    t: &Tracker,
    b: &Value,
    entry: &Value,
    identity: &str,
) -> Result<Option<Value>, End> {
    let all = !identity.is_empty();
    let id = word(&entry["id"])?;
    if entry["project"]["id"] != b["project"] {
        return Err(unexpected());
    }
    let mut values = entry["fieldValues"].clone();
    let mut seen = BTreeSet::new();
    let mut selected = None;
    loop {
        let info: Object<PageInfo> = read(values["pageInfo"].clone())?;
        info.check(&mut seen)?;
        for value in values["nodes"].as_array().ok_or_else(unexpected)? {
            if word(&value["__typename"])? != "ProjectV2ItemFieldSingleSelectValue" {
                continue;
            }
            if word(&value["field"]["id"])? == b["field"]
                && selected.replace(value["optionId"].clone()).is_some()
            {
                return Err(unexpected());
            }
            word(&value["optionId"])?;
        }
        if !info.has_next_page {
            break;
        }
        let query = format!(
            "query($id:ID!,$fields:String!){{ more:node(id:$id){{ ... on ProjectV2Item {{ {ENTRY} {identity} }} }} }}"
        );
        let data = t.document(&query, json!({"id":id,"fields":info.end_cursor}), false)?;
        let more = &data["more"];
        if more["id"] != id
            || more["project"] != entry["project"]
            || more["isArchived"] != entry["isArchived"]
            || (all && more["content"] != entry["content"])
        {
            return Err(unexpected());
        }
        values = more["fieldValues"].clone();
    }
    if !all && selected.as_ref() != Some(&b["option"]) {
        return Ok(None);
    }
    let content = &entry["content"];
    let mut result = json!({"entry":id,"item":"","url":"","state":"unknown"});
    let archived = entry["isArchived"].as_bool().ok_or_else(unexpected)?;
    match content["__typename"].as_str() {
        Some("Issue") => {
            let item = word(&content["id"])?;
            let url = word(&content["url"])?;
            let number = content["number"]
                .as_u64()
                .filter(|n| *n > 0)
                .ok_or_else(unexpected)?;
            let repo = word(&content["repository"]["nameWithOwner"])?;
            let address = format!("https://{}/{repo}/issues/{number}", t.host);
            if !address.eq_ignore_ascii_case(url) {
                return Err(unexpected());
            }
            result["item"] = json!(format!("github:{item}"));
            result["url"] = json!(url);
            result["state"] = json!(if word(&content["repository"]["id"])? != b["repository"]
                || !repo.eq_ignore_ascii_case(&format!("{}/{}", t.owner, t.name))
            {
                "foreign"
            } else {
                "issue"
            });
        }
        Some("PullRequest") => result["state"] = json!("pull request"),
        Some("DraftIssue") => result["state"] = json!("draft"),
        _ => {}
    }
    if archived {
        result["state"] = json!("archived");
    }
    if all {
        if result["state"] == "issue" {
            match content["state"].as_str() {
                Some("OPEN") => {}
                Some("CLOSED") => result["state"] = json!("closed"),
                _ => return Err(unexpected()),
            }
        }
        result["option"] = selected.unwrap_or_default();
    }
    Ok(Some(result))
}

pub(super) fn page(t: &Tracker, input: &[u8]) -> Result<Vec<u8>, End> {
    let q = question_of(input)?;
    let b = q.get("binding").ok_or_else(unexpected)?;
    let selection = format!("project:node(id:$project){{... on ProjectV2 {{id items(first:100,after:$cursor){{
       nodes{{ {ENTRY} content{{__typename ... on Issue {{ {CONTENT} }} }} }} pageInfo{{hasNextPage endCursor}}
    }} }} }}");
    let data = bound(
        t,
        b,
        "$project:ID!,$cursor:String",
        &selection,
        "",
        json!({"project":word(&b["project"])?,"cursor":q.get("cursor")}),
    )?;
    if data["project"]["id"] != b["project"] {
        return Err(unexpected());
    }
    let items = &data["project"]["items"];
    let info: Object<PageInfo> = read(items["pageInfo"].clone())?;
    info.check(&mut BTreeSet::new())?;
    let next = if info.has_next_page {
        info.0.end_cursor
    } else {
        None
    };
    let mut rows = vec![];
    for entry in items["nodes"].as_array().ok_or_else(unexpected)? {
        if let Some(found) = row(t, b, entry, false)? {
            rows.push(found);
        }
    }
    let field = &data["field"];
    let option = field["options"]
        .as_array()
        .and_then(|options| options.iter().find(|o| o["id"] == b["option"]))
        .ok_or_else(unexpected)?;
    Ok(json::as_jq_writes(
        &json!({"rows":rows,"next":next,"field":field["name"],"option":option["name"]}),
    ))
}

pub(super) fn find(t: &Tracker, input: &[u8], wanted: &str) -> Result<Vec<u8>, End> {
    let q = question_of(input)?;
    let b = q.get("binding").ok_or_else(unexpected)?;
    let expected = q.get("row").ok_or_else(unexpected)?;
    let selection = format!("entry:node(id:$entry){{... on ProjectV2Item {{
        {ENTRY} content{{ __typename ... on Issue {{ {CONTENT} ...issue labels(first:100){{pageInfo{{hasNextPage}}}} }} }}
    }} }}");
    let fetch = || {
        bound(
            t,
            b,
            "$entry:ID!,$edits:String,$events:String",
            &selection,
            &format!("{WHO} {ISSUE}"),
            json!({"entry":word(&expected["entry"])?}),
        )
    };
    let data = fetch()?;
    let entry = &data["entry"];
    if row(t, b, entry, false)?.as_ref() != Some(expected)
        || expected["state"] != "issue"
        || q.get("url") != expected.get("url")
    {
        return Err(later("the entry has moved or changed"));
    }
    if entry["content"]["labels"]["pageInfo"]["hasNextPage"] != false {
        return Err(later("incomplete issue labels"));
    }
    let mut issues = vec![];
    t.keep(&data, &["entry", "content"], false, &mut issues)?;
    let [issue] = &mut issues[..] else {
        return Err(unexpected());
    };
    if issue.user_content_edits.page_info.has_next_page
        || issue.timeline_items.page_info.has_next_page
    {
        t.complete(&mut issues)?;
        if fetch()?["entry"] != *entry {
            return Err(later("the issue changed during the read"));
        }
    }
    Ok(json::as_jq_writes(
        &json!({"row":expected,"issue":shown(&issues[0],wanted)?}),
    ))
}

/// Read all statuses for the companion, never through a tracker write verb.
pub(crate) fn inventory(
    t: &Tracker,
    b: &Value,
    viewer: &str,
    options: &[&str],
    cursor: &Value,
    entry: Option<&str>,
) -> Result<Value, End> {
    let fields = format!("{ENTRY} content{{__typename ... on Issue {{ {CONTENT} state }} }}");
    let (args, selection, vars) = if let Some(id) = entry {
        (
            "$entry:ID!",
            format!("entry:node(id:$entry){{... on ProjectV2Item {{ {fields} }} }}"),
            json!({"entry":id}),
        )
    } else {
        (
            "$project:ID!,$cursor:String",
            format!(
                "project:node(id:$project){{ ... on ProjectV2 {{id items(first:100,after:$cursor){{nodes{{ {fields} }} pageInfo{{hasNextPage endCursor}} }} }} }}"
            ),
            json!({"project":word(&b["project"])?,"cursor":cursor}),
        )
    };
    let data = bound(t, b, args, &format!("viewer{{id}} {selection}"), "", vars)?;
    if data["viewer"]["id"] != viewer {
        return Err(unexpected());
    }
    let mut names = json!({});
    for option in data["field"]["options"].as_array().ok_or_else(unexpected)? {
        let key = word(&option["id"])?;
        if names.get(key).is_some() {
            return Err(unexpected());
        }
        names[key] = json!(option["name"].as_str().ok_or_else(unexpected)?);
    }
    if options.iter().any(|id| names.get(id).is_none()) {
        return Err(unexpected());
    }
    let mut rows = vec![];
    let mut next = None;
    if let Some(id) = entry {
        if data["entry"]["id"] != id {
            return Err(unexpected());
        }
        rows.push(row(t, b, &data["entry"], true)?.ok_or_else(unexpected)?);
    } else {
        if data["project"]["id"] != b["project"] {
            return Err(unexpected());
        }
        let items = &data["project"]["items"];
        let info: Object<PageInfo> = read(items["pageInfo"].clone())?;
        info.check(&mut BTreeSet::new())?;
        if info.has_next_page {
            next = info.0.end_cursor;
        }
        for e in items["nodes"].as_array().ok_or_else(unexpected)? {
            rows.push(row(t, b, e, true)?.ok_or_else(unexpected)?);
        }
    }
    Ok(json!({"rows":rows,"next":next,"names":names,"field":data["field"]["name"]}))
}
