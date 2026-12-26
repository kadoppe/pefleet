//! The committed wait cursor and the single offer that can replace it.
use crate::engine::{Engine, now};
use pefleet_kernel::Time;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

const FILE: &str = "wait.json";

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Position {
    /// Byte offset of the last complete line and its text, to detect log replacement.
    pub before: u64,
    pub last: String,
    pub gone_since: Option<Time>,
    #[serde(default)]
    pub told_gone: bool,
    #[serde(default)]
    /// The last announcement of each still waiting answer.
    pub answers: BTreeMap<String, Time>,
    // Keep the revision even while the issue is away from the selection.
    #[serde(default)]
    pub planned: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub conditions: BTreeMap<String, String>,
    pub version: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Offer {
    pub id: String,
    pub at: Time,
    pub events: Vec<Value>,
    pub next: Position,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub id: String,
    pub at: Time,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delivery {
    pub scan: Option<Time>,
    pub pending: Option<Offer>,
    pub collected: Option<Receipt>,
}

/// Replacing the cursor changes its inode. Check it again without decoding a
/// possibly large batch under the queue lock.
pub fn revision(home: &Path) -> Option<(u64, u64, i64, i64)> {
    use std::os::unix::fs::MetadataExt;
    let m = home.join(FILE).symlink_metadata().ok()?;
    Some((m.dev(), m.ino(), m.mtime(), m.mtime_nsec()))
}

pub fn load(home: &Path) -> Result<(Option<Position>, Delivery), String> {
    let Some(mut record) = super::load(home, FILE)? else {
        return Ok((None, Delivery::default()));
    };
    let bad = || {
        format!(
            "invalid {}. Check its version and preserve any uncollected events",
            home.join(FILE).display()
        )
    };
    let delivery =
        if let Some(mut value) = record.as_object_mut().and_then(|r| r.remove("delivery")) {
            if value["version"] != 1 {
                return Err(bad());
            }
            value.as_object_mut().ok_or_else(bad)?.remove("version");
            let d: Delivery = serde_json::from_value(value.clone()).map_err(|_| bad())?;
            let id_ok = |id: &str| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit());
            if d.scan.is_none_or(|at| at < 0)
                || value != json!(d)
                || d.pending
                    .as_ref()
                    .is_some_and(|p| !id_ok(&p.id) || p.events.is_empty() || p.at < 0)
                || d.collected
                    .as_ref()
                    .is_some_and(|r| !id_ok(&r.id) || r.at < 0)
            {
                return Err(bad());
            }
            d
        } else {
            Delivery::default()
        };
    let position = serde_json::from_value(record).map_err(|_| bad())?;
    Ok((Some(position), delivery))
}

pub fn save(engine: &Engine, position: &Position, delivery: &Delivery) -> Result<(), String> {
    let mut record = json!(position);
    if delivery.scan.is_some() || delivery.collected.is_some() || delivery.pending.is_some() {
        record["delivery"] = json!(delivery);
        record["delivery"]["version"] = json!(1);
    }
    super::replace(engine, FILE, &record)
}

pub fn ack(engine: &Engine, id: &str, binding: Option<&str>) -> Result<&'static str, String> {
    let _lock = engine.lock()?;
    if binding.is_some() && super::epoch(&engine.settings.home)?.as_deref() != binding {
        return Err("Monitoring binding changed".into());
    }
    let (_, mut d) = load(&engine.settings.home)?;
    if d.collected.as_ref().is_some_and(|r| r.id == id) {
        return Ok("Already collected");
    }
    let offer = d
        .pending
        .take()
        .filter(|p| p.id == id)
        .ok_or("No matching pending batch. Check monitor status")?;
    d.collected = Some(Receipt {
        id: offer.id,
        at: now(),
    });
    save(engine, &offer.next, &d)?;
    Ok("Collected")
}
