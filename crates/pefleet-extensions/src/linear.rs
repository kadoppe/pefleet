//! Linear cannot attest to every edit. Only expose identities, never an Issue.
use crate::answer::{Answer, End};
use crate::world::{Setting, World};
use crate::{json, run};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::PathBuf;

const KEY: &str = "PEFLEET_LINEAR_KEY_FILE";
pub const SETTINGS: &[Setting] = &[(KEY, "")];
const HISTORY: &str =
    "Linear cannot verify complete edit history. Use issues --planned for preview only";
const SCOPE: &str = "check the Linear workspace, team, workflow state and issue URL";
const QUERY: &str = r#"query Selection($state:String!, $after:String) {
 organization { id urlKey } viewer { id active }
 workflowState(id:$state) { id name archivedAt team { id name archivedAt }
   issues(first:50, after:$after) {
     nodes { id identifier archivedAt trashed team { id } state { id } }
     pageInfo { hasNextPage endCursor }
   }
 }
}"#;
const FIND: &str = r#"query Lookup($state:String!, $key:String!) {
 organization { id urlKey } viewer { id active }
 workflowState(id:$state) { id name archivedAt team { id name archivedAt } }
 issue(id:$key) { id identifier archivedAt trashed team { id } state { id } }
}"#;

fn incomplete() -> End {
    End::Unanswered(
        "incomplete Linear response, check visibility and retry the whole selection".into(),
    )
}
fn scope() -> End {
    End::Broken(SCOPE.into())
}
fn uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit() && !c.is_ascii_uppercase()
            }
        })
}
fn slug(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
}
fn identifier(s: &str) -> bool {
    s.rsplit_once('-').is_some_and(|(team, n)| {
        slug(team) && !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())
    })
}

fn header(world: &World) -> Result<String, End> {
    let bad = || {
        End::Broken("set PEFLEET_LINEAR_KEY_FILE to an absolute private file (mode 600) containing a Linear API key".into())
    };
    let path = PathBuf::from(world.setting(KEY));
    if !path.is_absolute() {
        return Err(bad());
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| bad())?;
    let meta = file.metadata().map_err(|_| bad())?;
    // SAFETY: geteuid takes no arguments and always returns the effective user ID.
    let uid = unsafe { libc::geteuid() };
    if !meta.is_file() || meta.mode() & 0o077 != 0 || meta.uid() != uid || meta.len() > 512 {
        return Err(bad());
    }
    let mut key = String::new();
    file.take(513).read_to_string(&mut key).map_err(|_| bad())?;
    let key = key.trim_end();
    if !key.starts_with("lin_api_")
        || !key
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
    {
        return Err(bad());
    }
    Ok(format!("Authorization: {key}\n"))
}

fn read(auth: &str, query: &str, variables: Value) -> Result<Value, End> {
    let body = json!({"query":query,"variables":variables}).to_string();
    let access =
        || End::Unanswered("check Linear key access and visibility of the entire team".into());
    let rate = || End::Unanswered("Linear rate limit reached, wait before retrying".into());
    // No curl configuration, proxies, redirects, or secrets in argv or diagnostics.
    let result = run::output_without(
        "curl".as_ref(),
        &[
            "-q",
            "--silent",
            "--noproxy",
            "*",
            "--proto",
            "=https",
            "--max-time",
            "15",
            "--max-filesize",
            "2097152",
            "--header",
            "@-",
            "--header",
            "Content-Type: application/json",
            "--data-binary",
            &body,
            "--write-out",
            "\n%{http_code}",
            "https://api.linear.app/graphql",
        ],
        &[
            "SSLKEYLOGFILE",
            "CURL_CA_BUNDLE",
            "SSL_CERT_FILE",
            "SSL_CERT_DIR",
        ],
        &[],
        auth.as_bytes(),
    )
    .map_err(|_| incomplete())?;
    if !result.succeeded() || !result.has_read_all {
        return Err(incomplete());
    }
    let (text, status) = std::str::from_utf8(&result.out)
        .ok()
        .and_then(|s| s.rsplit_once('\n'))
        .ok_or_else(incomplete)?;
    match status {
        "401" | "403" => return Err(access()),
        "429" => return Err(rate()),
        "200" | "400" => {}
        _ => return Err(incomplete()),
    }
    let response: Value = serde_json::from_str(text).map_err(|_| incomplete())?;
    if let Some(errors) = response.get("errors") {
        if errors.as_array().is_some_and(|list| {
            list.iter()
                .any(|e| e["extensions"]["code"] == "RATELIMITED")
        }) {
            return Err(rate());
        }
        return Err(End::Unanswered(
            "partial Linear answer, check access and retry".into(),
        ));
    }
    if status != "200" {
        return Err(incomplete());
    }
    Ok(response["data"].clone())
}

#[derive(serde::Deserialize)]
struct Binding {
    project: String,
    repository: String,
    field: String,
    option: String,
}
impl Binding {
    fn key<'a>(&self, url: &'a str) -> Result<&'a str, End> {
        let path = url.strip_prefix("https://linear.app/").ok_or_else(scope)?;
        let parts: Vec<_> = path.split('/').collect();
        match parts.as_slice() {
            [workspace, "issue", key, ..]
                if *workspace == self.field
                    && identifier(key)
                    && (parts.len() == 3
                        || parts.len() == 4
                            && !matches!(
                                parts[3].to_ascii_lowercase().replace("%2e", ".").as_str(),
                                "." | ".."
                            )
                            && parts[3]
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b"-_%.".contains(&b))) =>
            {
                Ok(key)
            }
            _ => Err(scope()),
        }
    }
    fn row(&self, node: &Value) -> Result<Value, End> {
        let id = node["id"]
            .as_str()
            .filter(|id| uuid(id))
            .ok_or_else(incomplete)?;
        let key = node["identifier"]
            .as_str()
            .filter(|key| identifier(key))
            .ok_or_else(incomplete)?;
        if node["team"]["id"] != self.repository
            || node["state"]["id"] != self.option
            || node.get("archivedAt") != Some(&Value::Null)
            || !matches!(node.get("trashed"), Some(Value::Null | Value::Bool(false)))
        {
            return Err(scope());
        }
        let item = format!("linear:{id}");
        Ok(
            json!({"item":item,"entry":item,"state":"unverified","url":format!("https://linear.app/{}/issue/{key}",self.field)}),
        )
    }
    fn selection(&self, data: &Value) -> Result<Value, End> {
        let state = &data["workflowState"];
        let team = &state["team"];
        let viewer = &data["viewer"];
        if data["organization"]["id"] != self.project
            || data["organization"]["urlKey"] != self.field
            || team["id"] != self.repository
            || state["id"] != self.option
            || viewer["active"] != true
            || !viewer["id"].as_str().is_some_and(uuid)
            || [state, team].iter().any(|v| {
                v.get("archivedAt") != Some(&Value::Null)
                    || v["name"].as_str().is_none_or(|s| s.trim().is_empty())
            })
        {
            return Err(scope());
        }
        Ok(json!({"field":team["name"],"option":state["name"],"viewer":viewer["id"]}))
    }
}

pub fn run(world: &World) -> Result<Answer, End> {
    let q: Value = serde_json::from_slice(&world.input()?).map_err(|_| scope())?;
    let (binding, url) = match world.args().first().and_then(|s| s.to_str()) {
        Some("planned") if q.get("cursor") == Some(&Value::Null) => (&q["binding"], None),
        Some("find") if q["preview"].is_object() => {
            (&q["preview"], Some(q["url"].as_str().ok_or_else(scope)?))
        }
        _ => return Err(End::Broken(HISTORY.into())),
    };
    let b: Binding = serde_json::from_value(binding.clone()).map_err(|_| scope())?;
    if !slug(&b.field)
        || ![&b.project, &b.repository, &b.option]
            .iter()
            .all(|s| uuid(s))
    {
        return Err(scope());
    }
    if let Some(url) = url {
        let key = b.key(url)?;
        let data = read(&header(world)?, FIND, json!({"key":key,"state":b.option}))?;
        b.selection(&data)?;
        let row = b.row(&data["issue"])?;
        if data["issue"]["identifier"] != key {
            return Err(scope());
        }
        return Ok(Answer::Says(json::as_jq_writes(&row)));
    }
    let auth = header(world)?;
    let mut rows = vec![];
    let mut seen = BTreeSet::new();
    let mut ids = BTreeSet::new();
    let mut urls = BTreeSet::new();
    let mut after = Value::Null;
    let mut names = Value::Null;
    loop {
        let data = read(&auth, QUERY, json!({"state":b.option,"after":after}))?;
        let selection = b.selection(&data)?;
        if !names.is_null() && names != selection {
            return Err(scope());
        }
        names = selection;
        let issues = &data["workflowState"]["issues"];
        let nodes = issues["nodes"].as_array().ok_or_else(incomplete)?;
        for node in nodes {
            let row = b.row(node)?;
            if !urls.insert(row["url"].as_str().ok_or_else(incomplete)?.to_owned())
                || !ids.insert(row["item"].as_str().ok_or_else(incomplete)?.to_owned())
            {
                return Err(incomplete());
            }
            rows.push(row);
        }
        let info = &issues["pageInfo"];
        let cursor = info.get("endCursor").ok_or_else(incomplete)?;
        let more = info["hasNextPage"].as_bool().ok_or_else(incomplete)?;
        if nodes.is_empty() {
            if more || !cursor.is_null() || !after.is_null() {
                return Err(incomplete());
            }
            break;
        }
        let end = cursor
            .as_str()
            .filter(|s| !s.is_empty() && s.len() < 4096)
            .ok_or_else(incomplete)?;
        if !seen.insert(end.to_owned()) {
            return Err(incomplete());
        }
        if !more {
            break;
        }
        after = cursor.clone();
    }
    Ok(Answer::Says(json::as_jq_writes(
        &json!({"rows":rows,"next":null,"field":names["field"],"option":names["option"],"preview_only":true}),
    )))
}
