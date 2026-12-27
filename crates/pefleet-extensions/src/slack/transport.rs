//! Provider I/O. A sandbox has no path to a live token or host.
use super::*;
use rules::{Source, field};
const SCOPES: &str = "channels:history,channels:read,search:read";
impl Listener {
    pub(super) fn api(&self, method: &str, fields: Value) -> ResultOf<Value> {
        if self.stop.load(Ordering::Relaxed)
            || (!self.generation.is_empty() && self.start != 0 && !self.active())
        {
            return Err("disabled");
        }
        let retry = self.dir.join(format!("retry-{method}.json"));
        if retry.exists() && local::load::<u64>(&retry)? > self.clock() {
            return Err("rate");
        }
        let body = if self.fixture {
            self.simulate(method, &fields)?
        } else {
            self.request(method, fields)?
        };
        if let Some(secs) = body["retry"].as_u64() {
            local::save(&retry, &self.clock().saturating_add(secs.max(1)))?;
            return Err("rate");
        }
        if body["ok"] != true {
            return Err(match field(&body, "error") {
                "message_not_found" | "thread_not_found" => "missing",
                "invalid_cursor" => "scan.partial",
                "invalid_auth" | "token_revoked" | "not_authed" | "account_inactive"
                | "token_expired" | "missing_scope" => "wrong installation",
                "channel_not_found" | "not_in_channel" | "no_permission" => "access",
                _ => "unavailable",
            });
        }
        Ok(body)
    }
    fn simulate(&self, method: &str, fields: &Value) -> ResultOf<Value> {
        let f: Value = local::load(&self.dir.join("fixture.json"))?;
        if f["error"] == "rate" {
            return Ok(json!({"retry":30}));
        }
        if f["error"] == "denied"
            || (fields["channel"].is_string() && f["deny_channel"] == fields["channel"])
        {
            return Err("access");
        }
        if (method == "conversations.replies" && f["one_read"] == true)
            || (method == "search.messages" && f["one_search"] == true)
        {
            let path = self.dir.join(format!("fixture-{method}.json"));
            if local::load::<u64>(&path).ok() == Some(self.clock()) {
                return Ok(json!({"retry":30}));
            }
            local::save(&path, &self.clock())?;
        }
        let c = &self.config;
        Ok(match method {
            "auth.test" => {
                json!({"ok":true,"team_id":c.team,"user_id":c.user,"url":format!("https://{}/",c.host),"scopes":f["scopes"].as_str().unwrap_or(SCOPES)})
            }
            "conversations.info" => {
                json!({"ok":true,"channel":{"name":field(fields,"channel").to_lowercase(),"id":fields["channel"],"is_member":true,"is_channel":true,"is_private":false,"is_archived":false,"is_shared":false}})
            }
            "chat.getPermalink" => {
                json!({"ok":true,"permalink":format!("https://{}/archives/{}/p{}",c.host,field(fields,"channel"),field(fields,"message_ts").replace('.',""))})
            }
            "search.messages" => {
                let q = field(fields, "query");
                if !q.starts_with("in:#")
                    || !fields["after"].is_u64()
                    || fields["sort"] != "timestamp"
                {
                    return Err("unbounded read");
                }
                let threaded = q.ends_with(" is:thread");
                let first = fields["cursor"] == "*";
                let rows = if !threaded {
                    &f["hits"]
                } else if first {
                    &Value::Null
                } else {
                    &f["thread_page"]
                };
                let hits: Vec<_> = rows
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|m| json!({"channel":{"id":m["channel"]},"ts":m["ts"],"text":m["text"]}))
                    .collect();
                let next = if f["loop_cursor"] == true
                    || threaded && first && f["thread_page"].is_array()
                {
                    "more"
                } else {
                    ""
                };
                json!({"ok":true,"messages":{"matches":hits},"response_metadata":{"next_cursor":next}})
            }
            "conversations.replies"
                if fields["ts"] == fields["oldest"]
                    && fields["ts"] == fields["latest"]
                    && fields["inclusive"] == "true"
                    && fields["limit"] == "2" =>
            {
                let rows: Vec<_> = f["messages"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|m| {
                        f["error"] != "deleted"
                            && m["channel"] == fields["channel"]
                            && m["ts"] == fields["ts"]
                    })
                    .collect();
                json!({"ok":true,"messages":rows})
            }
            _ => return Err("unbounded read"),
        })
    }
    fn request(&self, method: &str, fields: Value) -> ResultOf<Value> {
        let bytes = local::read(&self.dir.join("user.token"))?;
        let token = std::str::from_utf8(&bytes)
            .map_err(|_| "token file")?
            .trim();
        if !token.starts_with("xoxp-") || token.contains(char::is_whitespace) {
            return Err("token file");
        }
        let digest = Sha256::digest(token).to_vec();
        if method != "auth.test" && *self.token.borrow() != digest {
            return Err("wrong installation");
        }
        let input = json!({"token":token,"method":method,"fields":fields});
        let output = run::transport(
            self.config.node.as_os_str(),
            include_str!("api.js"),
            input.to_string().into_bytes(),
        )
        .map_err(|_| "check node")?;
        if !output.succeeded() {
            return Err("unavailable");
        }
        let body: Value = serde_json::from_slice(&output.out).map_err(|_| "unavailable")?;
        if method == "auth.test" && body["ok"] == true {
            self.validate_auth(&body)?;
            self.token.replace(digest);
        }
        Ok(body)
    }
    pub fn auth(&self) -> ResultOf<()> {
        self.token.borrow_mut().clear();
        let a = self.api("auth.test", json!({}))?;
        self.validate_auth(&a)
    }
    fn validate_auth(&self, a: &Value) -> ResultOf<()> {
        let mut scopes: Vec<_> = field(a, "scopes").split(',').map(str::trim).collect();
        scopes.sort_unstable();
        if scopes.join(",") != SCOPES
            || a["url"] != format!("https://{}/", self.config.host)
            || !a["bot_id"].is_null()
            || a["team_id"] != self.config.team
            || a["user_id"] != self.config.user
        {
            return Err("wrong installation");
        }
        Ok(())
    }
    pub fn member(&self, ch: &str) -> ResultOf<String> {
        let info = self.api("conversations.info", json!({"channel":ch}))?;
        let c = &info["channel"];
        if c["id"] != ch
            || c["is_member"] != true
            || c["is_channel"] != true
            || c["is_private"] != false
            || c["is_archived"] != false
            || c["is_shared"] != false
            || c["is_ext_shared"] == true
            || c["is_org_shared"] == true
        {
            return Err("access");
        }
        let name = field(c, "name");
        if name.is_empty()
            || name.len() > 80
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-".contains(&b))
            || c["context_team_id"]
                .as_str()
                .is_some_and(|t| t != self.config.team)
        {
            return Err("access");
        }
        Ok(name.into())
    }
    pub fn fetch(&self, s: &Source) -> ResultOf<Option<Value>> {
        self.member(&s.channel)?;
        let fields = json!({"channel":s.channel,"ts":s.ts,"oldest":s.ts,"latest":s.ts,"inclusive":"true","limit":"2"});
        let data = match self.api("conversations.replies", fields) {
            Err("missing") => return Ok(None),
            other => other?,
        };
        if data["has_more"] == true || !field(&data["response_metadata"], "next_cursor").is_empty()
        {
            return Err("partial");
        }
        let rows = data["messages"].as_array().ok_or("partial")?;
        let mut matches = rows.iter().filter(|m| m["ts"] == s.ts);
        let Some(m) = matches.next() else {
            return Ok(None);
        };
        if matches.next().is_some() {
            return Err("partial");
        }
        Ok(rules::valid(&self.config, s, m).then(|| m.clone()))
    }
    pub fn link(&self, s: &Source) -> ResultOf<String> {
        let result = self.api(
            "chat.getPermalink",
            json!({"channel":s.channel,"message_ts":s.ts}),
        )?;
        let base = format!(
            "https://{}/archives/{}/p{}",
            self.config.host,
            s.channel,
            s.ts.replace('.', "")
        );
        let thread = format!("{base}?thread_ts={}&cid={}", s.root, s.channel);
        match field(&result, "permalink") {
            v if v == base || v == thread => Ok(if s.ts == s.root { base } else { thread }),
            _ => Err("bad permalink"),
        }
    }
}
