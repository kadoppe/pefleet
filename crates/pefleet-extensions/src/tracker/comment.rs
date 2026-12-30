//! Read one permalink. The issue and the account come from local configuration.
use super::*;

const QUERY: &str = "query($owner:String!, $name:String!, $number:Int!, $before:String) {
  repository(owner:$owner,name:$name) { nameWithOwner issue(number:$number) { __typename id url
    comments(last:20,before:$before) {
      nodes { __typename id url body createdAt author { ...who } isMinimized lastEditedAt
              userContentEdits(first:1) { totalCount } }
      pageInfo { hasPreviousPage startCursor }
    }
  } }
}";

fn field<'a>(v: &'a Value, k: &str) -> Result<&'a str, End> {
    v[k].as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(unexpected)
}

pub(super) fn read_one(t: &Tracker<'_>, input: &[u8]) -> Result<Vec<u8>, End> {
    let question = Value::Object(question_of(input)?);
    let url = field(&question, "url")?;
    let link = field(&question, "comment_url")?;
    let item = field(&question, "item")?;
    let repo = format!("{}/{}", t.owner, t.name);
    let (base, num) = url.rsplit_once('/').ok_or_else(unexpected)?;
    let number = num.parse::<i32>().map_err(|_| unexpected())?;
    let suffix = link
        .strip_prefix(url)
        .and_then(|s| s.strip_prefix("#issuecomment-"))
        .ok_or_else(unexpected)?;
    if !base.eq_ignore_ascii_case(&format!("https://{}/{repo}/issues", t.host))
        || number <= 0
        || number.to_string() != num
        || suffix.is_empty()
        || suffix.starts_with('0')
        || !suffix.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(unexpected());
    }
    let mut before = None::<String>;
    let mut seen = BTreeSet::new();
    loop {
        let data = t
            .document(
                &format!("{QUERY} {WHO}"),
                json!({"owner":t.owner,"name":t.name,"number":number,"before":before}),
                false,
            )
            .map_err(|_| unexpected())?;
        let repository = &data["repository"];
        let issue = &repository["issue"];
        if !field(repository, "nameWithOwner")?.eq_ignore_ascii_case(&repo)
            || issue["__typename"] != "Issue"
            || issue["url"] != url
            || item != format!("github:{}", field(issue, "id")?)
        {
            return Err(unexpected());
        }
        let page = &issue["comments"];
        let nodes = page["nodes"].as_array().ok_or_else(unexpected)?;
        let mut matches = nodes.iter().filter(|c| c["url"] == link);
        if let Some(c) = matches.next() {
            if matches.next().is_some()
                || c["__typename"] != "IssueComment"
                || c["isMinimized"] != false
            {
                return Err(unexpected());
            }
            let actor: Object<Actor> = super::read(c["author"].clone())?;
            if actor.kind != "User" || actor.number.is_none_or(|id| id <= 0) {
                return Err(unexpected());
            }
            let edited = c["userContentEdits"]["totalCount"]
                .as_u64()
                .ok_or_else(unexpected)?
                != 0
                || !c.get("lastEditedAt").ok_or_else(unexpected)?.is_null();
            let created = time::seconds(field(c, "createdAt")?).ok_or_else(unexpected)?;
            let body = field(c, "body")?;
            if body.len() > 128 {
                return Err(unexpected());
            }
            return Ok(json::as_jq_writes(
                &json!({"item":item,"url":url,"comment_url":link,"id":field(c,"id")?,
                "author":who(Some(&actor))?,"human":true,"edited":edited,"created_at":created,"body":body}),
            ));
        }
        let info = &page["pageInfo"];
        let cursor = field(info, "startCursor")?;
        if info["hasPreviousPage"] != true || !seen.insert(cursor.to_owned()) {
            return Err(unexpected());
        }
        before = Some(cursor.to_owned());
    }
}
