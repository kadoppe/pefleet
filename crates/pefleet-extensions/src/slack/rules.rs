//! v1. No clocks, storage, network or generated text in these decisions.
use super::*;

pub fn id(value: &str, prefix: &str) -> bool {
    (2..=32).contains(&value.len())
        && value.starts_with(|c| prefix.contains(c))
        && value
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}
fn time(s: &str) -> bool {
    s.len() == 17
        && s.as_bytes()[10] == b'.'
        && s.bytes()
            .enumerate()
            .all(|(i, b)| i == 10 || b.is_ascii_digit())
}
pub fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Source {
    pub channel: String,
    pub root: String,
    pub ts: String,
    pub author: String,
}
impl Source {
    pub fn key(&self) -> String {
        format!("{}-{}", self.channel, self.ts)
    }
}
fn human(c: &Config, m: &Value) -> bool {
    let who = field(m, "user");
    id(who, "UW")
        && who != c.user
        && who != c.bot
        && who != "USLACKBOT"
        && m["bot_id"].is_null()
        && m["bot_profile"].is_null()
        && m["app_id"].is_null()
        && matches!(field(m, "subtype"), "" | "thread_broadcast")
        && m["hidden"] != true
}
fn rich(v: &Value, user: &str) -> bool {
    match field(v, "type") {
        "user" => v["user_id"] == user && v["style"]["code"] != true,
        "rich_text" | "rich_text_section" | "rich_text_list" => v["elements"]
            .as_array()
            .is_some_and(|a| a.iter().any(|e| rich(e, user))),
        _ => false,
    }
}
fn direct(c: &Config, m: &Value) -> bool {
    let text = field(m, "text");
    let token = format!("<@{}>", c.user);
    if !text.contains(&token) {
        return false;
    }
    if let Some(blocks) = m["blocks"].as_array().filter(|b| !b.is_empty()) {
        return blocks.iter().any(|v| rich(v, &c.user));
    }
    !text.contains('`')
        && text.lines().any(|line| {
            let l = line.trim_start();
            !l.starts_with('>')
                && !l.starts_with("&gt;")
                && l.split(&token).next().is_some_and(|prefix| {
                    !prefix.rsplit('>').next().unwrap_or_default().contains('<')
                })
                && l.contains(&token)
        })
}

fn event<'a>(c: &Config, frame: &'a Value) -> Result<&'a Value, &'static str> {
    let p = &frame["payload"];
    let e = &p["event"];
    let channel = field(e, "channel");
    if frame["type"] != "events_api"
        || p["type"] != "event_callback"
        || p["team_id"] != c.team
        || p["api_app_id"] != c.app
        || p["is_ext_shared_channel"] == true
        || !c.channels.contains_key(channel)
        || e["type"] != "message"
        || e["channel_type"].as_str().is_some_and(|v| v != "channel")
    {
        return Err("scope.deny");
    }
    Ok(e)
}

// A delete need not include the old message. Only use the exact coordinate.
pub fn removal(c: &Config, frame: &Value) -> Option<(String, bool)> {
    let e = event(c, frame).ok()?;
    let deleted = e["subtype"] == "message_deleted";
    let ts = if deleted {
        field(e, "deleted_ts")
    } else if e["subtype"] == "message_changed" && !direct(c, &e["message"]) {
        field(&e["message"], "ts")
    } else {
        return None;
    };
    time(ts).then(|| (format!("{}-{ts}", field(e, "channel")), deleted))
}

pub fn hint(c: &Config, frame: &Value) -> Result<Source, &'static str> {
    let e = event(c, frame)?;
    let channel = field(e, "channel");
    let (m, ts) = match field(e, "subtype") {
        "message_changed" => (&e["message"], field(&e["message"], "ts")),
        _ if e["channel_type"] == "channel" => (e, field(e, "ts")),
        _ => return Err("channel.deny"),
    };
    let root = m["thread_ts"].as_str().unwrap_or(ts);
    if !time(ts) || !time(root) || root > ts {
        return Err("source.invalid");
    }
    if !human(c, m) || !direct(c, m) {
        return Err("mention.absent");
    }
    Ok(Source {
        channel: channel.into(),
        root: root.into(),
        ts: ts.into(),
        author: field(m, "user").into(),
    })
}

pub fn valid(c: &Config, s: &Source, m: &Value) -> bool {
    m["type"] == "message"
        && m["ts"] == s.ts
        && m["user"] == s.author
        && m["thread_ts"].as_str().unwrap_or(&s.ts) == s.root
        && m["channel"].as_str().is_none_or(|v| v == s.channel)
        && m["channel_type"].as_str().is_none_or(|v| v == "channel")
        && human(c, m)
        && direct(c, m)
}

pub fn safe(s: &str) -> bool {
    let lower = s.to_lowercase();
    !s.is_empty()
        && s.chars().count() <= 56
        && s.chars()
            .all(|ch| ch.is_alphanumeric() || " ._-+/".contains(ch))
        && ![
            "token",
            "secret",
            "password",
            "ignore",
            "instruction",
            "system",
            "http",
            "xox",
            "xapp",
            "ghp",
            "github_pat",
            "sk-",
            "pefleet ",
            "sudo",
            "curl",
            "command",
            "approve",
            "permission",
        ]
        .iter()
        .any(|w| lower.contains(w))
        && s.split_whitespace().all(|w| !w.is_ascii() || w.len() <= 20)
        && !s.contains('_')
}
#[derive(Debug, PartialEq)]
pub struct Request {
    pub outcome: String,
    pub url: Option<String>,
    pub material: String,
    pub reason: &'static str,
}

fn link(repo: &str, value: &str) -> Option<String> {
    let actual = value
        .strip_prefix('<')
        .and_then(|v| v.strip_suffix('>'))
        .unwrap_or(value);
    let n = actual.strip_prefix(&format!("https://github.com/{repo}/issues/"))?;
    if n.len() > 9 || n.starts_with('0') || n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(actual.into())
}

pub fn requests(c: &Config, q: &Route, m: &Value) -> Vec<Request> {
    let body = field(m, "text").replace(&format!("<@{}>", c.user), " ");
    let mut result = Vec::new();
    for part in body.split(['\n', ';']) {
        let cleaned = part.trim().trim_start_matches(['-', '*', '•']).trim();
        let cleaned = cleaned
            .split_once(". ")
            .filter(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            .map_or(cleaned, |(_, v)| v);
        let words = cleaned
            .trim_matches([' ', ',', '!', '.'])
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let words = words
            .strip_prefix("Please ")
            .or_else(|| words.strip_prefix("please "))
            .unwrap_or(&words);
        let lower = words.to_lowercase();
        if matches!(
            lower.as_str(),
            "" | "thanks" | "thank you" | "ok" | "ack" | "fyi"
        ) || !words.chars().any(char::is_alphanumeric)
            || words.starts_with(':') && words.ends_with(':')
        {
            continue;
        }
        let (verb, object) = words.split_once(' ').unwrap_or(("", words));
        let action = matches!(
            verb.to_ascii_lowercase().as_str(),
            "implement"
                | "fix"
                | "add"
                | "support"
                | "update"
                | "restore"
                | "handle"
                | "resolve"
                | "review"
        );
        let mut links = words
            .split_whitespace()
            .filter_map(|v| Some((v, link(q.repository.as_deref()?, v)?)));
        let single = links.next().filter(|_| links.next().is_none());
        let phrase = single
            .as_ref()
            .map(|(v, _)| words.replace(v, ""))
            .unwrap_or_else(|| words.into());
        let phrase = phrase.trim();
        let url = single.map(|(_, v)| v);
        let (outcome, reason) = if url.is_some()
            && q.repository.as_deref().and_then(|repo| link(repo, object)) == url
            && action
            && matches!(
                verb.to_ascii_lowercase().as_str(),
                "implement" | "fix" | "resolve"
            ) {
            let n = url
                .as_deref()
                .unwrap_or_default()
                .rsplit('/')
                .next()
                .unwrap_or_default();
            (format!("Check issue #{n}"), "issue.explicit")
        } else if action && phrase.is_ascii() && safe(phrase) {
            (phrase.to_string(), "request.action")
        } else {
            (String::new(), "request.clarify")
        };
        let material = if reason == "issue.explicit" {
            url.clone().unwrap_or_default()
        } else {
            words.into()
        };
        result.push(Request {
            outcome,
            url,
            material,
            reason,
        });
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_clauses_and_direct_mentions() {
        let c:Config=serde_json::from_value(json!({"team":"T1","app":"A1","bot":"U2","user":"U1","host":"example.slack.com","channels":{"C1":{"queue":"tools","cwd":"/","home":"/"}}})).unwrap();
        let m = json!({"user":"U3","text":"<@U1> fix CSV export\n- add JSON import"});
        let ask = || requests(&c, &c.channels["C1"], &m);
        assert_eq!(ask(), ask());
        assert_eq!(ask().len(), 2);
        assert!(direct(&c, &m));
        for t in ["<@U11>", "&lt;@U1&gt;", "`<@U1>`", "> <@U1>", "<!here>"] {
            assert!(!direct(&c, &json!({"text":t})))
        }
        for user in ["U1", "U2", "USLACKBOT", ""] {
            assert!(!human(&c, &json!({"user":user})))
        }
        assert!(!human(&c, &json!({"user":"U3","bot_id":"B1"})));
        assert_eq!(hint(&c, &Value::Null), Err("scope.deny"));
    }
}
