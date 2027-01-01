//! A queue's request for a listener. Only the daemon reports transitions.
//! The record is independent of the position from which wait reads the log.

pub mod delivery;
pub mod wake;

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use pefleet_kernel::Queue;
use pefleet_kernel::monitor::{self, Listener, Notice, State};
use serde_json::json;

use crate::cards::{self, Cards, Place};
use crate::engine::{Engine, now};
use crate::flock;

/// Saved with the answer when the inbox takes responsibility for notification.
pub const FALLBACK: &str = "notified_without_daemon";

pub(crate) enum AnswerPosition {
    Committed,
    Offered,
    Neither,
}

/// An offer includes older keys from the committed position too.
pub(crate) fn answer_position(
    cursor: &(Option<delivery::Position>, delivery::Delivery),
    key: &str,
) -> AnswerPosition {
    let (position, delivery) = cursor;
    if position
        .as_ref()
        .is_some_and(|p| p.answers.contains_key(key))
    {
        AnswerPosition::Committed
    } else if delivery
        .pending
        .as_ref()
        .is_some_and(|p| p.next.answers.contains_key(key))
    {
        AnswerPosition::Offered
    } else {
        AnswerPosition::Neither
    }
}

fn outstanding(
    engine: &Engine,
    cursor: Option<&(Option<delivery::Position>, delivery::Delivery)>,
) -> Option<(Cards, pefleet_kernel::cards::Card)> {
    let cards = Cards::of(engine.settings.given.as_ref()).ok()?;
    let place = Place::of(&engine.settings).ok()?;
    let card = cards.all().into_iter().find(|card| {
        if !place.has(card) || card.to.is_some() {
            return false;
        }
        let Some(answer) = card.waiting_answer() else {
            return false;
        };
        if answer.rest.get(FALLBACK) == Some(&serde_json::Value::Bool(true)) {
            return false;
        }
        // The card still shows an untaken reply even if collection is unknown.
        let Some(cursor) = cursor else {
            return true;
        };
        matches!(
            answer_position(cursor, &cards::answer_key(card, answer)),
            AnswerPosition::Neither
        )
    })?;
    Some((cards, card))
}

/// Separate from wait.json, which is replaced on each save.
pub const WAITING: &str = "wait.lock";
const RECORD: &str = "monitor.json";

pub fn listener(home: &Path) -> Result<Listener, String> {
    let path = home.join(WAITING);
    match flock::probe(&path) {
        Ok(true) => Ok(Listener::Present),
        Ok(false) => Ok(Listener::Absent),
        Err(error) => Err(format!("cannot check {}: {error}", path.display())),
    }
}

pub fn listener_kind(home: &Path) -> Result<&'static str, String> {
    match listener(home)? {
        Listener::Present => {
            if flock::exclusive(&home.join(WAITING)).map_err(|e| e.to_string())? {
                Ok("follow")
            } else {
                Ok("ordinary")
            }
        }
        Listener::Absent => Ok("absent"),
        _ => Ok("unknown"),
    }
}

/// Queue evidence only. Reading it must never create a host binding.
pub struct Observation {
    pub state: State,
    pub epoch: Option<String>,
    pub listener: &'static str,
    pub delivery: delivery::Delivery,
    pub recent: Option<bool>,
}

pub fn observe(engine: &Engine) -> Result<Observation, String> {
    let home = &engine.settings.home;
    let sample = || -> Result<_, String> {
        let state = read(home)?;
        let epoch = if state == State::Off {
            None
        } else {
            saved_epoch(home)?
        };
        Ok((state, epoch))
    };
    let (state, epoch) = sample()?;
    let queue = engine.store.read()?;
    queue.check_usable()?;
    let listener = listener_kind(home).unwrap_or("unknown");
    let (_, delivery) = delivery::load(home)?;
    let recent = delivery.scan.map(|at| monitor::fresh(&queue, at, now()));
    if sample()? != (state, epoch.clone()) || engine.has_lost_its_home() {
        return Err("Monitoring changed. Check the original queue again".into());
    }
    Ok(Observation {
        state,
        epoch,
        listener,
        delivery,
        recent,
    })
}

pub fn read(home: &Path) -> Result<State, String> {
    let Some(mut record) = load(home, RECORD)? else {
        return Ok(State::Off);
    };
    let bad = |why: String| {
        format!(
            "cannot read {}: {why}. Check the file and its version before moving it aside",
            home.join(RECORD).display()
        )
    };

    if record["version"] != 1 {
        return Err(bad("expected version 1".into()));
    }
    record
        .as_object_mut()
        .expect("a version belongs to an object")
        .remove("version");
    let state = serde_json::from_value(record.clone()).map_err(|error| bad(error.to_string()))?;
    if json!(state) != record || record["since"].as_i64().is_some_and(|since| since < 0) {
        return Err(bad("invalid monitoring state".into()));
    }
    Ok(state)
}

fn load(home: &Path, name: &str) -> Result<Option<serde_json::Value>, String> {
    let path = home.join(name);
    let bad = |why: String| {
        format!(
            "cannot read {}: {why}. Preserve the file and check its version",
            path.display()
        )
    };
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path);
    let file = match file {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        result => result.map_err(|error| bad(error.to_string()))?,
    };
    let meta = file.metadata().map_err(|error| bad(error.to_string()))?;
    if !meta.is_file() {
        return Err(bad("expected a regular file".into()));
    }
    if name == wake::FILE || name == wake::recovery::FILE {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid has no preconditions.
        // A simultaneous atomic replacement can unlink the opened snapshot.
        if meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 || meta.nlink() > 1
        {
            return Err(bad("expected a private grant".into()));
        }
    }
    let record = serde_json::from_reader(std::io::BufReader::new(file))
        .map_err(|error| bad(error.to_string()))?;
    Ok(Some(record))
}

fn save(engine: &Engine, state: State) -> Result<(), String> {
    let mut record = json!(state);
    record["version"] = json!(1);
    replace(engine, RECORD, &record, None)
}

fn replace(
    engine: &Engine,
    name: &str,
    record: &serde_json::Value,
    reader: Option<&delivery::Reader>,
) -> Result<(), String> {
    let home = &engine.settings.home;
    let path = home.join(name);
    let failed = |error: std::io::Error| format!("cannot save {}: {error}", path.display());
    let pid = std::process::id();
    let mut temp = home.join(format!("{name}.{pid}.tmp"));
    let mut attempt = 0;
    let mut file = loop {
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)
        {
            // The previous owner of this PID may have died before the rename.
            Err(error) if error.kind() == ErrorKind::AlreadyExists && attempt < 10 => {
                attempt += 1;
                temp = home.join(format!("{name}.{pid}.{attempt}.tmp"));
            }
            result => break result.map_err(failed)?,
        }
    };
    let written = writeln!(file, "{record}");
    if engine.has_lost_its_home() {
        return Err("the queue directory changed while saving monitoring state".into());
    }
    if let Some(reader) = reader
        && let Err(why) = reader.verify(home)
    {
        let _ = fs::remove_file(&temp);
        return Err(why);
    }
    let durable = name == wake::FILE;
    written
        .and_then(|()| if durable { file.sync_all() } else { Ok(()) })
        .and_then(|()| fs::rename(&temp, path.as_path()))
        .and_then(|()| {
            if durable {
                fs::File::open(home)?.sync_all()
            } else {
                Ok(())
            }
        })
        .map_err(|error| {
            let _ = fs::remove_file(&temp);
            failed(error)
        })
}

// Unlike monitor.json, this stays put when the daemon notices a gap.
// Only hosts that ask for a binding need one.
const BINDING: &str = "monitor-binding.json";

fn epoch(home: &Path) -> Result<Option<String>, String> {
    if read(home)? == State::Off {
        return Err("Monitoring is off".into());
    }
    saved_epoch(home)
}

fn saved_epoch(home: &Path) -> Result<Option<String>, String> {
    load(home, BINDING)?
        .map(|value| {
            value
                .as_str()
                .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(String::from)
                .ok_or_else(|| "Invalid monitoring binding".into())
        })
        .transpose()
}

pub fn binding(engine: &Engine) -> Result<serde_json::Value, String> {
    let _lock = engine.lock()?;
    binding_locked(engine)
}

fn binding_locked(engine: &Engine) -> Result<serde_json::Value, String> {
    let home = &engine.settings.home;
    let id = match epoch(home)? {
        Some(id) => id,
        None => {
            let mut bytes = [0; 16];
            fs::File::open("/dev/urandom")
                .and_then(|mut f| f.read_exact(&mut bytes))
                .map_err(|e| e.to_string())?;
            let id = format!("{:032x}", u128::from_ne_bytes(bytes));
            replace(engine, BINDING, &json!(id), None)?;
            id
        }
    };
    Ok(json!({"state": home.to_str().ok_or("Non-UTF8 queue directory")?, "epoch": id}))
}

pub fn set(engine: &Engine, enabled: bool) -> Result<State, String> {
    let _lock = engine.lock()?;
    let before = read(&engine.settings.home)?;
    let after = match (enabled, before) {
        (false, _) => State::Off,
        (true, State::Off) => State::Ready,
        (true, state) => state,
    };
    if after != before || !enabled {
        // Off already excludes guarded receipts. Discard the previous
        // epoch before re-enabling so even a damaged file cannot block off.
        if enabled && saved_epoch(&engine.settings.home)?.is_some() {
            if engine.has_lost_its_home() {
                return Err("The queue directory changed".into());
            }
            fs::remove_file(engine.settings.home.join(BINDING))
                .map_err(|error| format!("Cannot invalidate monitoring binding: {error}"))?;
        }
        if enabled {
            wake::recovery::reset(engine)?;
        }
        save(engine, after)?;
    }
    Ok(after)
}

#[derive(Default)]
pub struct Monitor {
    continuous: bool,
    warning: Option<String>,
    pending: Option<String>,
}

impl Monitor {
    pub fn interrupted(&mut self) {
        self.continuous = false;
    }

    pub fn check(&mut self, engine: &Engine, queue: &Queue) {
        let mut warning = None;
        match self.sample(engine, queue, &mut warning) {
            Ok(notice) => report(engine, notice),
            Err(error) => {
                self.interrupted();
                warning = Some(error);
            }
        }
        if !engine.is_over() && warning != self.warning {
            if let Some(why) = &warning {
                engine.log(&format!("MONITOR {why}"));
            }
            self.warning = warning;
        }
    }

    fn sample(
        &mut self,
        engine: &Engine,
        queue: &Queue,
        warning: &mut Option<String>,
    ) -> Result<Notice, String> {
        let home = &engine.settings.home;
        let before = read(home)?;
        if before == State::Off {
            return Ok(Notice::None);
        }
        if engine.need_own_home().is_err() || engine.is_over() {
            self.interrupted();
            return Ok(Notice::None);
        }
        if let Err(error) = wake::overdue(engine) {
            *warning = Some(error);
        }
        let revision = delivery::revision(home);
        let cursor = delivery::load(home);
        let evidence = |d: &delivery::Delivery| -> Result<_, String> {
            let live = listener(home)?;
            let follow = live == Listener::Present
                && flock::exclusive(&home.join(WAITING)).map_err(|e| e.to_string())?;
            let seen = if let Some(p) = &d.pending {
                if let Some(receipt) = &d.collected
                    && follow
                    && self.pending.as_ref() != Some(&p.id)
                {
                    Listener::Next {
                        offered: p.at,
                        collected: receipt.at,
                        previous: self.pending.as_ref() == Some(&receipt.id),
                    }
                } else {
                    Listener::Pending(p.at)
                }
            } else if follow {
                d.scan.map_or(Listener::Broken, Listener::Scan)
            } else {
                live
            };
            Ok((
                seen,
                d.pending.as_ref().map(|p| p.id.clone()),
                Some((live == Listener::Present, follow)),
            ))
        };
        let (seen, pending, reader) = match &cursor {
            Ok((_, d)) => evidence(d).unwrap_or_else(|why| {
                *warning = Some(why);
                (Listener::Broken, None, None)
            }),
            Err(why) => {
                *warning = Some(why.clone());
                (Listener::CursorUnavailable, None, None)
            }
        };
        let reply = if matches!(before, State::Alerted { replies: false, .. })
            && !matches!(
                seen,
                Listener::Present | Listener::Unknown | Listener::Broken
            ) {
            outstanding(engine, cursor.as_ref().ok())
        } else {
            None
        };
        let prior = if self.continuous {
            before
        } else {
            before.interrupted()
        };
        self.continuous = true;
        let at = now();
        // Next is seen only once. Even if the offer looks too old to
        // restore monitoring, check it against the latest sleep record
        // before remembering its ID and treating it as merely pending.
        if !matches!(seen, Listener::Next { .. })
            && monitor::observe(queue, prior, seen, at, reply.is_some()).0 == before
        {
            self.pending = pending;
            return Ok(Notice::None);
        }
        // A person may have turned monitoring off or finished the last goal during the probe.
        let lock = engine.lock()?;
        if engine.is_over() || read(home)? != before {
            return Ok(Notice::None);
        }
        if revision != delivery::revision(home)
            || reader.is_some_and(|(present, follow)| {
                !flock::same_reader(&home.join(WAITING), present, follow).unwrap_or(false)
            })
        {
            return Ok(Notice::None);
        }
        // The machine can sleep after the round started. As for a queue
        // decision, sample the time first and account for sleep under the
        // same lock before charging any of that time to the listener.
        engine.write_sleep_in(&lock).map_err(|why| {
            why.outage()
                .map_or_else(|| "cannot record sleep".to_owned(), |fault| fault.why)
        })?;
        self.pending = pending;
        let current = lock.read()?;
        current.check_usable()?;
        // The owner may have taken it, or the person withdrawn it, while
        // we waited for the queue lock. Recheck just the candidate.
        let unread = reply.is_some_and(|(cards, card)| cards.same(&card).as_ref() == Some(&card));
        let (after, notice) = monitor::observe(&current, prior, seen, at, unread);
        if before != after {
            save(engine, after)?;
        }
        if matches!(notice, Notice::Loss | Notice::Stalled | Notice::Uncollected)
            && wake::suspension(engine).is_some()
        {
            return Ok(Notice::None);
        }
        Ok(notice)
    }
}

/// The decision is durable and the queue lock is gone before the notifier runs.
fn report(engine: &Engine, notice: Notice) {
    let command = |words| engine.settings.command(words);
    let (title, body) = match notice {
        Notice::None => return,
        Notice::Replies | Notice::CollectionUnknown => {
            let (title, body) = if notice == Notice::CollectionUnknown {
                (
                    "pefleet: check inbox replies",
                    "Collection is unknown. Return to the original conversation and check pefleet inbox --here. Reconcile earlier actions before acting.",
                )
            } else {
                (
                    "pefleet: unread inbox replies",
                    "Return to the original conversation. Check pefleet monitor status and pefleet inbox --here.",
                )
            };
            engine.log(&format!("MONITOR {title}: {body}"));
            engine.notify(title, body);
            return;
        }
        Notice::Ended => {
            engine.log("MONITOR no unfinished goals remain");
            return;
        }
        Notice::Loss | Notice::Stalled | Notice::Uncollected => (
            match notice {
                Notice::Loss => "pefleet: no queue wait",
                Notice::Uncollected => "pefleet: uncollected queue events",
                _ => "pefleet: stalled queue listener",
            },
            format!(
                "No confirmed queue monitoring for at least {} awake seconds. Check {} and {}. In the owning session collect any pending batch, reconnect one host with {} or resume ordinary wait. Do not start a second listener. To end monitoring run {}.",
                monitor::GRACE,
                command("monitor status"),
                command("list"),
                command("wait --follow --json"),
                command("monitor off")
            ),
        ),
        Notice::Recovery => (
            "pefleet: queue wait resumed",
            format!(
                "Observed {} again. Check monitor status for actual collection.",
                command("wait")
            ),
        ),
    };
    let project = pefleet_kernel::text::visible(engine.settings.project_name());
    let title = format!("{title} ({project})");
    engine.log(&format!(
        "MONITOR {title}: {}",
        pefleet_kernel::text::visible(&body)
    ));
    engine.notify(&title, &body);
}
