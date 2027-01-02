//! Private authorization and recipient evidence for a bound queue listener.
//! wait.json remains the only cursor. A crash can cost a wake, never a receipt.
use super::{Engine, delivery, epoch, flock, load, now, replace};
pub(crate) use crate::queues::digest;
use pefleet_kernel::monitor::{Phase, Wake, WakeDecision};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{fs::File, io::Read, os::unix::fs::MetadataExt, path::Path};

mod continuous;
pub mod recovery;
use continuous::Continuous;
pub use continuous::{checkpoint, exclusive, overdue, recover, revisions, suspension};

pub(super) const FILE: &str = "monitor-wake.json";
const LIVE: &str = "monitor-wake.lock";
pub(super) fn bound(home: &Path) -> Result<bool, String> {
    flock::same_reader(&home.join(LIVE), true, true).map_err(|e| e.to_string())
}
const GAP: &str =
    "Wake unavailable. Check monitor inspect and reconcile in the original conversation";

pub(crate) fn id() -> Result<String, String> {
    let mut b = [0; 16];
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .map_err(|e| e.to_string())?;
    Ok(format!("{:032x}", u128::from_ne_bytes(b)))
}
fn identity(path: &Path) -> Result<(u64, u64), String> {
    let m = path.metadata().map_err(|e| e.to_string())?;
    Ok((m.dev(), m.ino()))
}
fn safe_directory(home: &Path) -> Result<(), String> {
    let meta = home.symlink_metadata().map_err(|e| e.to_string())?;
    // SAFETY: geteuid has no preconditions.
    if !meta.is_dir() || meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o022 != 0 {
        return Err("Continuous wake needs an owner-controlled queue directory".into());
    }
    Ok(())
}
fn owner(engine: &Engine) -> Result<String, String> {
    let ids = engine.askers();
    let [one] = ids.as_slice() else {
        return Err("Need exactly one original operator".into());
    };
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let home = &engine.settings.home;
    Ok(digest(format!(
        "{one:?} {cwd:?} {:?} {:?} {home:?} {:?}",
        identity(&cwd)?,
        identity(&exe)?,
        identity(home)?
    )))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Run {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    continuous: Option<Continuous>,
    version: u8,
    run: String,
    owner: String,
    epoch: String,
    generation: u64,
    client: bool,
    revoked: bool,
    remaining: u32,
    limit: u32,
    expires: i64,
    checked: i64,
    began_ms: u64,
    deadline_ms: u64,
    phase: Phase,
    batch: String,
    notice: String,
    covered: Vec<String>,
    token: String,
    sent: i64,
    turn: String,
    confirmed: String,
    records: std::collections::BTreeMap<String, Vec<String>>,
}

fn previous(engine: &Engine) -> Result<Option<Run>, String> {
    let home = &engine.settings.home;
    let Some(value) = load(home, FILE)? else {
        return Ok(None);
    };
    let meta = home
        .join(FILE)
        .symlink_metadata()
        .map_err(|e| e.to_string())?;
    let state: Run = serde_json::from_value(value).map_err(|_| "Invalid wake record format")?;
    if !meta.is_file()
        || meta.mode() & 0o077 != 0
        || meta.uid() != home.metadata().map_err(|e| e.to_string())?.uid()
        || match &state.continuous {
            None => {
                state.version != 1
                    || state.remaining > state.limit
                    || !(1..=100).contains(&state.limit)
            }
            Some(c) => !c.consistent(&state),
        }
    {
        return Err("Unsafe or inconsistent wake record".into());
    }
    Ok(Some(state))
}
fn current(engine: &Engine) -> Result<Run, String> {
    let state = previous(engine)?.ok_or(GAP)?;
    if state.owner != owner(engine)? {
        return Err("Wake owner or local identity changed".into());
    }
    Ok(state)
}
impl Run {
    fn save(&mut self, e: &Engine) -> Result<(), String> {
        if self.continuous.is_some() {
            safe_directory(&e.settings.home)?;
            if self.sent == 0 {
                self.deadline_ms = 0;
            } else if self.deadline_ms == 0 {
                self.deadline_ms = crate::asleep::sample()
                    .ok_or(GAP)?
                    .total
                    .saturating_add(600_000);
            }
        }
        self.checked = now();
        replace(e, FILE, &json!(self), None)
    }
    fn valid(&self, e: &Engine) -> Result<bool, String> {
        if self.continuous.is_some() {
            safe_directory(&e.settings.home)?;
            return Ok(!self.revoked && epoch(&e.settings.home)?.as_ref() == Some(&self.epoch));
        }
        Ok(!self.revoked
            && (self.began_ms..self.deadline_ms)
                .contains(&crate::asleep::sample().ok_or(GAP)?.total)
            && (self.checked..self.expires).contains(&now())
            && epoch(&e.settings.home)?.as_ref() == Some(&self.epoch))
    }
    fn live(&self, e: &Engine) -> bool {
        bound(&e.settings.home).unwrap_or(false)
    }
    fn check(&self, e: &Engine, run: &str) -> Result<(), String> {
        if self.run != run
            || !self.valid(e)?
            || !self.live(e)
            || self.phase == Phase::Uncertain
            || self
                .continuous
                .as_ref()
                .is_some_and(|c| c.suspended.is_some() || !c.hint() && c.overdue(self))
        {
            return Err(GAP.into());
        }
        Ok(())
    }
    fn require_offer(
        &self,
        e: &Engine,
        run: &str,
        notice: &str,
    ) -> Result<delivery::Offer, String> {
        if !self.continuous.as_ref().is_some_and(|c| c.reconciling) {
            self.check(e, run)?;
        } else if self.run != run || !self.valid(e)? || self.live(e) {
            return Err(GAP.into());
        }
        delivery::load(&e.settings.home)?
            .1
            .pending
            .filter(|p| p.id == self.batch && self.notice == notice)
            .ok_or(GAP.into())
    }
}

pub fn begin(e: &Engine, args: &[&str]) -> Result<(u128, File, bool, bool), String> {
    let home = &e.settings.home;
    let who = owner(e)?;
    let _lock = e.lock()?;
    recovery::guard(e)?;
    let prior = previous(e)?;
    let guard = flock::reader(&home.join(LIVE), true).map_err(|e| e.to_string())?;
    let mut state = match args {
        ["--continue", run, generation, "--if-on", binding] => {
            let mut s = prior.ok_or(GAP)?;
            if s.run != *run
                || s.generation.to_string() != *generation
                || s.epoch != *binding
                || s.owner != who
                || !s.valid(e)?
                || matches!(
                    s.phase,
                    Phase::Reserved | Phase::Accepted | Phase::Uncertain
                )
                || s.continuous.as_ref().is_some_and(|c| {
                    !matches!(s.phase, Phase::Offered | Phase::Quiet)
                        && !(c.hint() && s.phase == Phase::Sent)
                })
                || s.client && s.phase == Phase::Reading
            {
                return Err(GAP.into());
            }
            s.generation = s.generation.checked_add(1).ok_or(GAP)?;
            if let Some(c) = &mut s.continuous {
                c.restart()?;
                if c.hint() && s.phase == Phase::Sent {
                    s.notice.clear();
                }
            }
            s.token.clear();
            if s.phase == Phase::Offered {
                // Only a private client pipe was written. No reservation yet.
                s.phase = Phase::Quiet;
                s.batch.clear();
            }
            s
        }
        ["--bound", path, "--if-on", binding, options @ ..] => {
            let number = |n: &str, max: u32| {
                n.parse::<u32>()
                    .ok()
                    .filter(|i| (1..=max).contains(i) && i.to_string() == n)
                    .ok_or(GAP)
            };
            let (limit, duration, client, continuous) = match options {
                ["--max-attempts", count, "--minutes", minutes, rest @ ..]
                    if matches!(rest, [] | ["--client"]) =>
                {
                    (
                        number(count, 100)?,
                        number(minutes, 1440)?,
                        !rest.is_empty(),
                        None,
                    )
                }
                ["--continuous", rest @ ..] => {
                    safe_directory(home)?;
                    (0, 0, !rest.is_empty(), Some(Continuous::new(rest)?))
                }
                _ => return Err(GAP.into()),
            };
            if home.canonicalize().map_err(|e| e.to_string())? != Path::new(path)
                || epoch(home)?.as_deref() != Some(*binding)
            {
                return Err(GAP.into());
            }
            let pending = delivery::load(home)?.1.pending;
            if continuous.is_some() && pending.is_some() {
                return Err("Collect the existing offer before granting continuous wake".into());
            }
            if let Some(old) = &prior
                && (old.valid(e)?
                    || old.continuous.is_some() && old.revoked && old.epoch == *binding
                    || pending
                        .as_ref()
                        .is_some_and(|p| p.id == old.batch && old.phase != Phase::Offered))
            {
                return Err("Previous wake run needs reconciliation or revocation".into());
            }
            let began_ms = crate::asleep::sample().ok_or(GAP)?.total;
            Run {
                version: if continuous.as_ref().is_some_and(Continuous::hint) {
                    3
                } else if continuous.is_some() {
                    2
                } else {
                    1
                },
                continuous,
                run: id()?,
                owner: who,
                epoch: binding.to_string(),
                generation: 1,
                client,
                revoked: false,
                remaining: limit,
                limit,
                expires: now() + i64::from(duration) * 60,
                checked: now(),
                began_ms,
                deadline_ms: began_ms + u64::from(duration) * 60_000,
                phase: Phase::Quiet,
                batch: String::new(),
                notice: String::new(),
                covered: vec![],
                token: String::new(),
                sent: 0,
                turn: String::new(),
                confirmed: String::new(),
                records: prior
                    .map(|mut old| {
                        old.records
                            .retain(|_, items| items.iter().any(|i| i == "pending"));
                        old.records
                    })
                    .unwrap_or_default(),
            }
        }
        _ => return Err("Check monitor watch options".into()),
    };
    state.save(e)?;
    Ok((
        u128::from_str_radix(&state.run, 16).map_err(|_| GAP)?,
        guard,
        state.client && (state.continuous.is_some() || args.last() == Some(&"--client")),
        state.continuous.is_some(),
    ))
}

pub fn check(e: &Engine, run: u128) -> Result<(), String> {
    let s = current(e)?;
    s.check(e, &format!("{run:032x}"))?;
    if s.continuous.is_none() && s.remaining == 0 && s.phase == Phase::Quiet {
        return Err("Wake attempt limit reached".into());
    }
    Ok(())
}

/// Called with the exclusive listener lock and without the queue lock.
pub fn offer(
    e: &Engine,
    run: u128,
    batch: &str,
    keys: &[String],
) -> Result<Option<String>, String> {
    let _lock = e.lock()?;
    let mut s = current(e)?;
    s.check(e, &format!("{run:032x}"))?;
    let d = delivery::load(&e.settings.home)?.1;
    if d.pending.as_ref().is_none_or(|p| p.id != batch) {
        return Ok(None);
    }
    if s.continuous.is_some() && s.phase == Phase::Accepted && s.confirmed == s.batch {
        return Ok(None);
    }
    if s.batch != batch && s.phase != Phase::Quiet {
        return Err(GAP.into());
    }
    if s.phase == Phase::Sent
        && s.notice.is_empty()
        && s.continuous.as_ref().is_some_and(Continuous::hint)
    {
        // Repeat only the private pipe notification. Keep the dispatch budget.
        s.notice = id()?;
        s.save(e)?;
        return Ok(Some(format!("pefleet wake {} {}\n", s.run, s.notice)));
    }
    let new_work = s.batch != batch || keys.iter().any(|key| !s.covered.contains(key));
    let decision = Wake {
        valid: true,
        remaining: s.continuous.is_none().then_some(s.remaining),
        phase: s.phase,
        new_work,
    }
    .decide();
    match decision {
        WakeDecision::Stop => return Err(GAP.into()),
        WakeDecision::Wait => {
            if s.continuous.is_none() && s.sent != 0 && now() - s.sent >= 600 {
                return Err("Wake receipt overdue".into());
            }
            return Ok(None);
        }
        WakeDecision::Offer => {}
    }
    s.batch = batch.into();
    s.notice = id()?;
    s.token.clear();
    s.covered.extend(
        keys.iter()
            .filter(|key| !s.covered.contains(key))
            .cloned()
            .collect::<Vec<_>>(),
    );
    s.sent = if s.client && s.continuous.is_some() {
        0
    } else {
        now()
    };
    if s.client {
        s.phase = Phase::Offered
    } else {
        s.phase = Phase::Sent;
        if s.continuous.is_none() {
            s.remaining -= 1;
        }
    }
    s.save(e)?;
    Ok(Some(format!("pefleet wake {} {}\n", s.run, s.notice)))
}

pub fn inspect(e: &Engine) -> Result<Value, String> {
    let _lock = e.lock()?;
    let s = current(e)?;
    let live = s.live(e);
    let valid = s.valid(e).unwrap_or(false);
    let delivery = delivery::load(&e.settings.home)?.1;
    let matches = delivery.pending.as_ref().is_some_and(|p| p.id == s.batch)
        && delivery.collected.as_ref().is_none_or(|r| r.id != s.batch);
    let pending = delivery
        .pending
        .map(|p| json!({"id":p.id,"count":p.events.len()}));
    let c = s.continuous.as_ref();
    let hints = c.and_then(|c| c.hints.as_ref());
    Ok(
        json!({"run":s.run,"generation":s.generation,"live":live,"valid":valid,"phase":s.phase,
        "pending":pending,"records":s.records,
        "attempts":hints.map(|h|h.attempts),"stage":hints.and_then(|h|h.stage),
        "hint_due":matches && valid && live && c.is_some_and(|c|c.due(&s)),
        "hint_held":hints.is_some_and(|h|h.warned || h.manual || h.attempts >= 2),
        "collectible":valid && live && c.is_some_and(|c| c.hint() && c.suspended.is_none())
            && matches && !s.notice.is_empty() && s.phase != Phase::Uncertain,
        "mode":if c.is_some() {"continuous"} else {"finite"},
        "transport":c.map(|c| c.transport),"overdue":c.is_some_and(|c| c.overdue(&s)),
        "failures":c.map(|c| c.failures),"retry_at":c.and_then(|c| c.retry_at),
        "suspended":c.and_then(|c| c.suspended),"reconciling":c.is_some_and(|c| c.reconciling),
        "remaining":c.is_none().then_some(s.remaining),"expires":c.is_none().then_some(s.expires),"notice":s.notice,"batch":s.batch,"confirmed":s.confirmed,
        "gap":(!live||!valid||s.phase==Phase::Uncertain||c.is_some_and(|c| c.suspended.is_some())).then_some(GAP)}),
    )
}

pub fn revoke(e: &Engine, run: &str) -> Result<(), String> {
    let _lock = e.lock()?;
    let mut s = current(e)?;
    if s.run != run {
        return Err(GAP.into());
    }
    s.revoked = true;
    s.save(e)?;
    // An old helper command must not enroll itself again after revocation.
    if s.continuous.is_some() && super::saved_epoch(&e.settings.home)?.as_ref() == Some(&s.epoch) {
        std::fs::remove_file(e.settings.home.join(super::BINDING)).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn dispatch(
    e: &Engine,
    run: &str,
    notice: &str,
    action: &str,
    turn: &str,
) -> Result<(), String> {
    let _lock = e.lock()?;
    let mut s = current(e)?;
    if let Some(c) = &s.continuous {
        c.host_check()?;
        s.check(e, run)?;
        if s.notice != notice {
            return Err(GAP.into());
        }
        if action == "complete"
            && !c.hint()
            && s.phase == Phase::Accepted
            && s.turn == digest(turn)
            && s.confirmed == s.batch
        {
            s.progress();
            return s.save(e);
        }
        if c.hint()
            && !matches!(
                action,
                "reserve" | "submitted" | "uncertain" | "retry" | "unknown" | "verify"
            )
        {
            return Err(GAP.into());
        }
    }
    s.require_offer(e, run, notice)?;
    if !s.client {
        return Err(GAP.into());
    }
    match (s.phase, action) {
        (Phase::Offered, "reserve") if s.remaining > 0 || s.continuous.is_some() => {
            s.phase = Phase::Reserved;
            if s.continuous.is_none() {
                s.remaining -= 1;
            }
            s.sent = now();
            if let Some(h) = s.continuous.as_mut().and_then(|c| c.hints.as_mut()) {
                h.attempts = 1;
                h.exited = None;
            }
        }
        (Phase::Sent, "retry") if s.continuous.as_ref().is_some_and(|c| c.due(&s)) => {
            let h = s
                .continuous
                .as_mut()
                .and_then(|c| c.hints.as_mut())
                .ok_or(GAP)?;
            h.attempts = 2;
            h.exited = None;
            s.phase = Phase::Reserved;
        }
        (Phase::Reserved, "verify")
            if s.batch == turn
                && s.continuous.as_ref().is_some_and(|c| {
                    c.hints
                        .as_ref()
                        .is_some_and(|h| h.attempts == 2 && !h.warned)
                        && !c.overdue(&s)
                }) =>
        {
            return Ok(());
        }
        (Phase::Reserved, "submitted" | "unknown")
            if s.continuous.as_ref().is_some_and(Continuous::hint) =>
        {
            if let Some(h) = s.continuous.as_mut().and_then(|c| c.hints.as_mut()) {
                h.exited = crate::asleep::sample().map(|clock| (now(), clock.total));
                if action == "unknown" {
                    h.stage = Some(continuous::Stage::Submit);
                }
            }
            s.phase = Phase::Sent
        }
        (Phase::Reserved, "accepted") if !turn.is_empty() => {
            s.phase = Phase::Accepted;
            s.turn = digest(turn);
        }
        (Phase::Offered, "active") if !turn.is_empty() => {
            if s.continuous.is_some() {
                s.sent = now();
            }
            s.phase = Phase::Accepted;
            s.turn = digest(turn);
        }
        (Phase::Reserved | Phase::Accepted | Phase::Reading, "uncertain") => {
            s.phase = Phase::Uncertain
        }
        _ => return Err(GAP.into()),
    }
    s.save(e)
}

pub fn collect(e: &Engine, run: &str, notice: &str, batch: &str) -> Result<Value, String> {
    let _lock = e.lock()?;
    let mut s = current(e)?;
    let p = s.require_offer(e, run, notice)?;
    if p.id != batch
        || !(matches!(s.phase, Phase::Accepted | Phase::Sent | Phase::Reading)
            || s.continuous.as_ref().is_some_and(Continuous::hint)
                && matches!(s.phase, Phase::Offered | Phase::Reserved))
    {
        return Err(GAP.into());
    }
    if let Some(h) = s.continuous.as_mut().and_then(|c| c.hints.as_mut()) {
        h.exited = None;
    }
    s.token = id()?;
    if s.sent == 0 {
        s.sent = now();
    }
    s.phase = Phase::Reading;
    s.save(e)?;
    Ok(json!({"batch":p.id,"events":p.events,"count":p.events.len(),"token":s.token}))
}

pub fn finish(
    e: &Engine,
    run: &str,
    notice: &str,
    token: &str,
    outcomes: &[&str],
) -> Result<&'static str, String> {
    let _lock = e.lock()?;
    let mut s = current(e)?;
    let p = s.require_offer(e, run, notice)?;
    if s.phase != Phase::Reading
        || s.token.is_empty()
        || s.token != token
        || p.events.len() != outcomes.len()
        || outcomes
            .iter()
            .any(|o| !matches!(*o, "pending" | "handled" | "obsolete"))
    {
        return Err(GAP.into());
    }
    s.records.insert(
        p.id.clone(),
        outcomes.iter().map(|o| o.to_string()).collect(),
    );
    if let Some(c) = &mut s.continuous {
        c.revisions.extend(
            p.next
                .answers
                .keys()
                .filter(|key| key.contains(" revision "))
                .map(digest),
        );
    }
    s.save(e)?;
    let result = delivery::ack_locked(e, &p.id, Some(&s.epoch))?;
    s.confirmed = p.id;
    if s.continuous.is_some()
        && s.client
        && !s
            .continuous
            .as_ref()
            .is_some_and(|c| c.hint() || c.reconciling)
    {
        s.phase = Phase::Accepted;
    } else {
        s.progress();
    }
    s.covered.clear();
    s.token.clear();
    s.save(e)?;
    Ok(result)
}
