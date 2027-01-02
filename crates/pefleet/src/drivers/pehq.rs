//! Private client. Only the administrator's launchers can supply FD 3.
use super::Registration;
use super::exchange::{Answer, Card, Event, INVALID, LIMIT, id, number, text};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const UNAVAILABLE: &str =
    "Card exchange unavailable. Restore the same launcher and retry unchanged";
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
enum Reply {
    Registered {
        v: u64,
        producer: String,
        #[serde(rename = "cardId")]
        card_id: String,
        revision: u64,
        status: String,
    },
    Batch {
        v: u64,
        producer: String,
        events: Vec<Event>,
        next: String,
    },
    Error {
        v: u64,
        code: String,
        detail: String,
    },
}
fn call(dir: &Path, op: &str, input: Value) -> Result<Vec<u8>, String> {
    let mut child = Command::new(dir.join(op))
        .current_dir(dir)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| UNAVAILABLE)?;
    let mut stdin = child.stdin.take().expect("piped input");
    let stdout = child.stdout.take().expect("piped output");
    let io = thread::spawn(move || {
        stdin.write_all(input.to_string().as_bytes())?;
        drop(stdin);
        let mut bytes = Vec::new();
        stdout.take(LIMIT + 1).read_to_end(&mut bytes)?;
        Ok::<_, std::io::Error>(bytes)
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if !status.success() => return Err(UNAVAILABLE.into()),
            Ok(Some(_)) if io.is_finished() => break,
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(UNAVAILABLE.into());
            }
            _ => (),
        }
        if start.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(UNAVAILABLE.into());
        }
        thread::sleep(Duration::from_millis(5));
    }
    let bytes = io.join().ok().and_then(Result::ok).ok_or(UNAVAILABLE)?;
    if bytes.len() > LIMIT as usize {
        return Err(INVALID.into());
    }
    Ok(bytes)
}
fn exchange(dir: &Path, op: &str, input: Value) -> Result<Reply, String> {
    let bytes = call(dir, op, input)?;
    let reply = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
    if let Reply::Error { v, code, detail } = &reply {
        if *v != 1 || !text(detail) {
            return Err(INVALID.into());
        }
        return Err(match code.as_str() {
            "cursor_expired" if op == "subscribe" => "cursor_expired",
            "history_unavailable" if op == "subscribe" => {
                "Answer history unavailable. Stop and reconcile"
            }
            "revision_conflict" if op == "register" => {
                "Revision conflict. Reconcile with the writer"
            }
            "needs_changes" | "invalid" if op == "register" => return Ok(reply),
            "unavailable" => UNAVAILABLE,
            "forbidden" => "Check launcher permissions and producer",
            "unsupported_version" => "Check the server version",
            _ => INVALID,
        }
        .into());
    }
    Ok(reply)
}
pub(crate) struct Local(pub PathBuf);
impl super::CardExchange for Local {
    fn facts(&self) -> Result<Vec<u8>, String> {
        use sha2::{Digest, Sha256};
        let bytes = call(&self.0, "facts", Value::Null)?;
        let seal = call(&self.0, "seal", Value::Null)?;
        if seal != format!("{:x}", Sha256::digest(&bytes)).as_bytes() {
            return Err("Incomplete timeline source. Reconcile the original records".into());
        }
        Ok(bytes)
    }
    fn append(&self, event: Value) -> Result<(), String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Receipt {
            status: String,
        }
        let bytes = call(&self.0, "append", event)?;
        if let Ok(r) = serde_json::from_slice::<Receipt>(&bytes)
            && matches!(r.status.as_str(), "appended" | "duplicate")
        {
            return Ok(());
        }
        Err("Timeline append unconfirmed. Check authority and reconcile before retry".into())
    }
    fn register(&self, alias: &str, card: &Card) -> Result<Registration, String> {
        let request = json!({"v":1,"type":"register","producer":alias,"card":card});
        match exchange(&self.0, "register", request)? {
            Reply::Error { code, detail, .. } => {
                Ok(Registration::Returned(format!("{code} {detail:?}")))
            }
            Reply::Registered {
                v: 1,
                producer,
                card_id,
                revision,
                status,
            } if producer == alias
                && card_id == card.id
                && revision == card.revision
                && matches!(status.as_str(), "accepted" | "duplicate") =>
            {
                Ok(Registration::Stored(status))
            }
            _ => Err(INVALID.into()),
        }
    }
    fn subscribe(&self, alias: &str, after: Option<&str>) -> Result<(Vec<Event>, String), String> {
        let request = json!({"v":1,"type":"subscribe","producer":alias,"after":after});
        let Reply::Batch {
            v: 1,
            producer,
            events,
            next,
        } = exchange(&self.0, "subscribe", request)?
        else {
            return Err(INVALID.into());
        };
        if producer != alias || events.len() > 100 || !id(&next) {
            return Err(INVALID.into());
        }
        for e in &events {
            if e.v != 1
                || e.kind != "answered"
                || e.producer != alias
                || !id(&e.card_id)
                || !id(&e.event_id)
                || !number(e.revision)
                || !number(e.sequence)
                || !match &e.answer {
                    Answer::Text { text: s } => text(s),
                    Answer::Decision { decision } => {
                        matches!(decision.as_str(), "approve" | "decline")
                    }
                }
            {
                return Err(INVALID.into());
            }
        }
        Ok((events, next))
    }
}
