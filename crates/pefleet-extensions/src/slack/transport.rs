//! Provider I/O. A sandbox has no path to a live token or host.
use super::*;
use rules::{Source, field};
use std::io::{BufRead, BufReader, Write};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

impl Listener {
    fn api(&self, method: &str, fields: Value) -> ResultOf<Value> {
        let retry = self.dir.join("retry.json");
        if retry.exists() && local::load::<u64>(&retry)? > now() {
            return Err("rate");
        }
        if self.fixture.is_some() {
            let f: Value = local::load(&self.dir.join("fixture.json"))?;
            if f["error"] == "rate" {
                return Err("rate");
            }
            if f["error"] == "denied"
                || (fields["channel"].is_string() && f["deny_channel"] == fields["channel"])
            {
                return Err("access");
            }
            let c = &self.config;
            return Ok(match method {
                "auth.test" => json!({"user_id":c.bot,"team_id":c.team}),
                "conversations.info" => {
                    json!({"channel":{"id":fields["channel"],"is_member":true,"is_channel":true,"is_private":false,"is_archived":false,"is_shared":false}})
                }
                "chat.getPermalink" => {
                    json!({"permalink":format!("https://{}/archives/{}/p{}",c.host,field(&fields,"channel"),field(&fields,"message_ts").replace('.',""))})
                }
                _ if f["error"] == "deleted" => json!({"messages":[]}),
                _ if fields["oldest"] == fields["latest"] && fields["inclusive"] == "true" => {
                    let current = f["messages"]
                        .as_array()
                        .and_then(|a| {
                            a.iter().find(|m| {
                                m["channel"] == fields["channel"] && m["ts"] == fields["oldest"]
                            })
                        })
                        .unwrap_or(&f["current"]);
                    json!({"messages":[current]})
                }
                _ => return Err("unbounded read"),
            });
        }
        let app = method == "apps.connections.open";
        let token = local::read(&self.dir.join(if app { "app.token" } else { "bot.token" }))?;
        let token = std::str::from_utf8(&token)
            .map_err(|_| "token file")?
            .trim();
        if !token.starts_with(if app { "xapp-" } else { "xoxb-" })
            || token.contains(char::is_whitespace)
        {
            return Err("token file");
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
        if let Some(secs) = body["retry"].as_u64() {
            local::save(
                &self.dir.join("retry.json"),
                &now().saturating_add(secs.max(1)),
            )?;
            return Err("rate");
        }
        if body["ok"] != true {
            return Err("access");
        }
        Ok(body)
    }
    pub fn auth(&self) -> ResultOf<()> {
        let a = self.api("auth.test", json!({}))?;
        if a["team_id"] != self.config.team || a["user_id"] != self.config.bot {
            return Err("wrong installation");
        }
        Ok(())
    }
    pub fn member(&self, ch: &str) -> ResultOf<()> {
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
        Ok(())
    }
    pub fn fetch(&self, s: &Source) -> ResultOf<Option<Value>> {
        self.member(&s.channel)?;
        let mut fields =
            json!({"channel":s.channel,"oldest":s.ts,"latest":s.ts,"inclusive":"true","limit":"1"});
        let method = if s.root == s.ts {
            "conversations.history"
        } else {
            fields["ts"] = json!(s.root);
            fields["limit"] = json!("2");
            "conversations.replies"
        };
        let data = self.api(method, fields)?;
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

// The socket reader only stores minimal hints and acknowledges them. No tracker
// or card operation can hold up receipt. EOF on the private pipe ends the child.
pub fn listen(l: Arc<Listener>, stop: Arc<AtomicBool>) {
    let mut delay = 1;
    while !stop.load(Ordering::Relaxed) && l.active() {
        if let Ok(url) = l.api("apps.connections.open", json!({})) {
            let connected = now();
            let _ = session(&l, field(&url, "url"));
            if now().saturating_sub(connected) > 60 {
                delay = 1;
            }
        }
        let _ = local::save(&l.dir.join("gap.json"), &now());
        for _ in 0..delay {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            std::thread::sleep(Duration::from_secs(1))
        }
        delay = (delay * 2).min(60);
    }
}
fn session(l: &Listener, url: &str) -> ResultOf<()> {
    let mut child = run::socket(l.config.node.as_os_str(), include_str!("socket.js"))
        .map_err(|_| "check node")?;
    let mut stdin = child.stdin.take().ok_or("pipe")?;
    let stdout = child.stdout.take().ok_or("pipe")?;
    let receive = || -> ResultOf<()> {
        if url.contains(char::is_control) {
            return Err("socket");
        }
        writeln!(stdin, "{url}").map_err(|_| "socket")?;
        let mut hello = false;
        for line in BufReader::new(stdout).lines() {
            if !l.active() {
                break;
            }
            let frame: Value =
                serde_json::from_str(&line.map_err(|_| "socket")?).map_err(|_| "socket")?;
            match field(&frame, "type") {
                "hello" if frame["connection_info"]["app_id"] == l.config.app => {
                    hello = true;
                    local::save(&l.dir.join("connection.json"), &now())?;
                }
                "disconnect" => break,
                _ if hello && frame["envelope_id"].is_string() => {
                    if frame["payload"]["type"] == "app_rate_limited" {
                        local::save(&l.dir.join("gap.json"), &now())?;
                    }
                    l.receive(&frame)?;
                    writeln!(stdin, "{}", json!({"envelope_id":frame["envelope_id"]}))
                        .map_err(|_| "socket")?;
                }
                _ => break,
            }
        }
        Ok(())
    };
    let result = receive();
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
    result
}
