//! The committed wait cursor and the single offer that can replace it.
use crate::engine::{Engine, now};
use crate::{
    daemon::{self, Instance},
    files, history,
};
use pefleet_kernel::Time;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

const FILE: &str = "wait.json";

const BASE: &str = "delivery-v1";
const RESULTS: &str = "next-results";
const CONDITIONS: &str = "next-conditions";

pub(crate) fn reader() -> Value {
    json!({"schema":1, "pid":std::process::id(), "version":env!("CARGO_PKG_VERSION"),
        "features":[BASE, CONDITIONS, RESULTS]})
}

struct Support {
    version: String,
    base: bool,
    conditions: bool,
    results: bool,
}

fn support(home: &Path, pid: i32, announced: i64) -> Option<Support> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let path = files::kept(home, pid).join(files::MONITOR_READER);
    match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let version = history::legacy_version(home, pid, announced)?;
            let conditions = match version.as_str() {
                "0.20.0" | "0.21.0" | "0.22.0" => false,
                "0.23.0" => true,
                _ => return None,
            };
            Some(Support {
                version,
                base: true,
                conditions,
                results: false,
            })
        }
        Ok(file) if file.metadata().ok()?.is_file() => {
            #[derive(Deserialize)]
            struct Description {
                schema: u32,
                pid: i32,
                version: String,
                features: Vec<String>,
            }
            let mut bytes = Vec::new();
            file.take(4097).read_to_end(&mut bytes).ok()?;
            if bytes.len() > 4096 {
                return None;
            }
            let d: Description = serde_json::from_slice(&bytes).ok()?;
            if d.schema != 1
                || d.pid != pid
                || d.version.is_empty()
                || !d
                    .version
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b))
            {
                return None;
            }
            let has = |name| d.features.iter().any(|f| f == name);
            Some(Support {
                version: d.version,
                base: has(BASE),
                conditions: has(CONDITIONS),
                results: has(RESULTS),
            })
        }
        _ => None,
    }
}

pub(crate) struct Reader {
    instance: Instance,
    support: Option<Support>,
}

impl Reader {
    pub(crate) fn observe(home: &Path) -> Self {
        let instance = daemon::instance(home);
        let support = match instance {
            Instance::Running { pid, announced, .. } => support(home, pid, announced),
            _ => None,
        };
        Self { instance, support }
    }

    fn missing(&self, conditions: bool, results: bool) -> Option<&'static str> {
        match &self.support {
            _ if self.instance == Instance::Stopped => None,
            Some(s) if !s.base => Some(BASE),
            support if conditions && !support.as_ref().is_some_and(|s| s.conditions) => {
                Some(CONDITIONS)
            }
            support if results && !support.as_ref().is_some_and(|s| s.results) => Some(RESULTS),
            _ => None,
        }
    }

    pub(crate) fn status(&self, engine: &Engine, pending: Option<&Offer>) -> String {
        let client = format!(
            "Monitor client: {} {}",
            engine.settings.executable.display(),
            env!("CARGO_PKG_VERSION")
        );
        let pid = match self.instance {
            Instance::Stopped => return client,
            Instance::Running { pid, .. } => pid.to_string(),
            Instance::Uncertain => "unknown".into(),
        };
        let version = self.support.as_ref().map_or("unknown", |s| &s.version);
        let mut line = format!("{client}. Daemon reader: PID {pid}, version {version}");
        if let Some(feature) = self.missing(true, pending.is_some_and(|p| p.next.has_results())) {
            if pending.is_some_and(|p| {
                self.missing(!p.next.conditions.is_empty(), p.next.has_results())
                    .is_some()
            }) {
                line.push_str(". Pending batch may be unreadable by this daemon");
            }
            line += &format!(
                ". Cannot verify {feature}. Preserve wait.json and pending events. Check the queue launcher, --version and check (STATE). Coordinate an update and restart with the owner, then reconnect one listener"
            );
        } else {
            line += &format!(" ({BASE}, {CONDITIONS})");
        }
        line
    }

    /// Check again under the queue lock after preparing the offer outside it.
    pub(super) fn verify(&self, home: &Path) -> Result<(), String> {
        if daemon::instance(home) != self.instance {
            return Err(
                "Daemon changed. Check monitor status and retry with the queue launcher".into(),
            );
        }
        Ok(())
    }

    fn check(&self, engine: &Engine, offer: &Offer) -> Result<(), String> {
        if self
            .missing(!offer.next.conditions.is_empty(), offer.next.has_results())
            .is_some()
        {
            return Err(format!(
                "Batch not saved. {}",
                self.status(engine, Some(offer))
            ));
        }
        Ok(())
    }
}

fn zero(n: &usize) -> bool {
    *n == 0
}

impl Position {
    fn has_results(&self) -> bool {
        self.confirmed_results != 0 || self.printed_results != 0
    }
}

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
    // Ordinary output cannot acknowledge a result for the original operator.
    #[serde(default, skip_serializing_if = "zero")]
    pub confirmed_results: usize,
    #[serde(default, skip_serializing_if = "zero")]
    pub printed_results: usize,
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
    save_checked(engine, position, delivery, None)
}

pub(crate) fn save_checked(
    engine: &Engine,
    position: &Position,
    delivery: &Delivery,
    reader: Option<&Reader>,
) -> Result<(), String> {
    if let Some(offer) = &delivery.pending {
        reader
            .ok_or("Missing daemon reader check")?
            .check(engine, offer)?;
    }
    let mut record = json!(position);
    if delivery.scan.is_some() || delivery.collected.is_some() || delivery.pending.is_some() {
        record["delivery"] = json!(delivery);
        record["delivery"]["version"] = json!(1);
    }
    super::replace(engine, FILE, &record, reader)
}

pub fn ack(engine: &Engine, id: &str, binding: Option<&str>) -> Result<&'static str, String> {
    let _lock = engine.lock()?;
    if let Some(epoch) = super::wake::recovery::foreground(engine)?
        && Some(epoch.as_str()) != binding
    {
        return Err("Use the original operator's guarded receipt".into());
    }
    if super::wake::bound(&engine.settings.home)? || super::wake::exclusive(engine)? {
        return Err("The bound listener needs monitor collect and finish".into());
    }
    ack_locked(engine, id, binding)
}

pub(super) fn ack_locked(
    engine: &Engine,
    id: &str,
    binding: Option<&str>,
) -> Result<&'static str, String> {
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
