//! Persistent incident and restart state, independent of a listener's lifetime.
use super::{Engine, GAP, Phase, Run, current, delivery, digest, now, previous};
use pefleet_kernel::monitor::recovery_delay;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(super) enum Transport {
    Native,
    Hint,
    #[serde(rename = "shared_hint")]
    SharedHint,
    Client,
    Events,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Cause {
    Failures,
    Uncertain,
    Overdue,
    Unavailable,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Continuous {
    pub transport: Transport,
    host: String,
    pub failures: u8,
    pub retry_at: Option<i64>,
    pub suspended: Option<Cause>,
    pub reconciling: bool,
    healthy_since: Option<i64>,
    last_scan: Option<i64>,
    pub revisions: std::collections::BTreeSet<String>,
}

fn host(transport: Transport) -> Result<String, String> {
    if transport == Transport::Native {
        return Ok(String::new());
    }
    let value = std::env::var("PEFLEET_WAKE_HOST").map_err(|_| GAP)?;
    if value.len() != 64 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(GAP.into());
    }
    Ok(digest(value))
}

impl Continuous {
    pub fn new(options: &[&str]) -> Result<Self, String> {
        let transport = match options {
            [] => Transport::Native,
            ["--client"] => Transport::Client,
            ["--events"] => Transport::Events,
            ["--hint"] => Transport::Hint,
            ["--shared-hint"] => Transport::SharedHint,
            _ => return Err(GAP.into()),
        };
        Ok(Self {
            transport,
            host: host(transport)?,
            failures: 0,
            retry_at: None,
            suspended: None,
            reconciling: false,
            healthy_since: None,
            last_scan: None,
            revisions: Default::default(),
        })
    }

    pub fn consistent(&self, s: &Run) -> bool {
        s.client == (self.transport != Transport::Native)
            && s.limit == 0
            && s.remaining == 0
            && self.failures <= 3
            && (!self.reconciling || self.suspended.is_some())
            && s.generation > 0
            && s.run.len() == 32
            && s.epoch.len() == 32
            && s.owner.len() == 64
    }

    pub fn hint(&self) -> bool {
        matches!(self.transport, Transport::Hint | Transport::SharedHint)
    }

    pub fn host_check(&self) -> Result<(), String> {
        if host(self.transport)? != self.host {
            return Err(GAP.into());
        }
        Ok(())
    }

    pub fn restart(&mut self) -> Result<(), String> {
        self.host_check()?;
        if self.suspended.is_some() || self.retry_at.is_none_or(|at| now() < at) {
            return Err("Recovery not authorized or still backing off".into());
        }
        self.retry_at = None;
        self.last_scan = None;
        self.healthy_since = None;
        Ok(())
    }

    pub fn overdue(&self, s: &Run) -> bool {
        s.sent != 0
            && (!(s.sent..s.sent.saturating_add(600)).contains(&now())
                || crate::asleep::sample()
                    .is_none_or(|sample| !(s.began_ms..s.deadline_ms).contains(&sample.total)))
    }
}

impl Run {
    pub(super) fn progress(&mut self) {
        self.phase = Phase::Quiet;
        if let Some(c) = &mut self.continuous {
            self.sent = 0;
            self.turn.clear();
            c.reconciling = false;
            if c.suspended.is_none() {
                c.failures = 0;
            }
            self.records
                .retain(|id, items| id == &self.confirmed || items.iter().any(|x| x == "pending"));
        }
    }
}

pub fn exclusive(e: &Engine) -> Result<bool, String> {
    match previous(e)? {
        Some(s)
            if s.continuous.is_some()
                && super::super::read(&e.settings.home)? != pefleet_kernel::monitor::State::Off =>
        {
            s.valid(e)
        }
        _ => Ok(false),
    }
}

pub fn revisions(e: &Engine) -> Result<std::collections::BTreeSet<String>, String> {
    Ok(current(e)?.continuous.ok_or(GAP)?.revisions)
}

pub fn suspension(e: &Engine) -> Option<String> {
    let s = previous(e).ok()??;
    if !s.valid(e).ok()? {
        return None;
    }
    let cause = s.continuous?.suspended?;
    Some(serde_json::to_value(cause).ok()?.as_str()?.into())
}

// Called only for an actual quiet checkpoint, under the queue lock.
pub fn checkpoint(e: &Engine, run: u128) -> Result<(), String> {
    let mut s = current(e)?;
    if s.run != format!("{run:032x}") {
        return Err(GAP.into());
    }
    if let Some(c) = &mut s.continuous
        && c.failures > 0
        && s.phase == Phase::Quiet
    {
        let at = now();
        if c.last_scan
            .is_none_or(|last| !(last..=last + 45).contains(&at))
        {
            c.healthy_since = Some(at);
        }
        c.last_scan = Some(at);
        if c.healthy_since.is_some_and(|start| at - start >= 60) {
            c.failures = 0;
        }
        s.save(e)?;
    }
    Ok(())
}

fn alert(e: &Engine, cause: Cause) {
    let why = match cause {
        Cause::Failures => "Three consecutive listener failures",
        Cause::Uncertain => "Submission outcome unknown",
        Cause::Overdue => "No confirmed progress within 600 seconds",
        Cause::Unavailable => "Listener or host unavailable",
    };
    let message = format!(
        "{why}. Return to the original conversation. Check pefleet monitor status and pefleet inbox --here. Reconcile pending work before resuming or revoke the watch."
    );
    e.log(&format!("MONITOR {message}"));
    e.notify("pefleet: wake suspended", &message);
}

/// The daemon can stop overdue work but can never arm or submit for its owner.
/// Also used on listener exit when there may be no daemon.
pub fn overdue(e: &Engine) -> Result<(), String> {
    let due = |s: &Run| {
        s.continuous
            .as_ref()
            .is_some_and(|c| c.suspended.is_none() && c.overdue(s))
    };
    if !previous(e)?.as_ref().is_some_and(due) {
        return Ok(());
    }
    let lock = e.lock()?;
    let Some(mut s) = previous(e)? else {
        return Ok(());
    };
    if due(&s) && s.valid(e)? {
        s.continuous.as_mut().ok_or(GAP)?.suspended = Some(Cause::Overdue);
        s.save(e)?;
        drop(lock);
        alert(e, Cause::Overdue);
    }
    Ok(())
}

// The durable transition to suspended also claims the independent alert.
// Never issue a second one after a competing report or a daemon restart.
pub fn recover(e: &Engine, run: &str, generation: &str, action: &str) -> Result<(), String> {
    let lock = e.lock()?;
    let mut s = current(e)?;
    if s.run != run || s.generation.to_string() != generation || !s.valid(e)? {
        return Err(GAP.into());
    }
    let live = super::bound(&e.settings.home)?;
    let d = delivery::load(&e.settings.home)?.1;
    let elapsed = s.continuous.as_ref().ok_or(GAP)?.overdue(&s);
    let c = s.continuous.as_mut().ok_or(GAP)?;
    let mut cause = None;
    match action {
        "transient" if !live && c.suspended.is_none() && c.retry_at.is_none() => {
            c.host_check()?;
            if matches!(s.phase, Phase::Quiet | Phase::Offered) {
                c.failures += 1;
                if let Some(delay) = recovery_delay(c.failures) {
                    c.retry_at = Some(now() + delay);
                } else {
                    cause = Some(Cause::Failures);
                }
            } else {
                cause = Some(Cause::Uncertain);
            }
        }
        "suspend" if c.suspended.is_some() => return Ok(()),
        "suspend" => {
            cause = Some(if elapsed {
                Cause::Overdue
            } else if matches!(
                s.phase,
                Phase::Reserved | Phase::Accepted | Phase::Uncertain | Phase::Reading | Phase::Sent
            ) {
                Cause::Uncertain
            } else {
                Cause::Unavailable
            });
        }
        "reconcile" if !live && c.suspended.is_some() => {
            if let Some(p) = d.pending {
                if !s.batch.is_empty()
                    && s.batch != p.id
                    && s.phase != Phase::Quiet
                    && !(s.confirmed == s.batch && d.collected.is_some_and(|r| r.id == s.confirmed))
                {
                    return Err(GAP.into());
                }
                s.batch = p.id;
                s.notice = super::id()?;
                s.phase = Phase::Sent;
                s.token.clear();
                c.reconciling = true;
            } else if d.collected.is_some_and(|r| r.id == s.batch)
                && s.records.contains_key(&s.batch)
            {
                s.confirmed = s.batch.clone();
                s.progress();
            } else {
                return Err(GAP.into());
            }
        }
        "resume"
            if !live && c.suspended.is_some() && s.phase == Phase::Quiet && d.pending.is_none() =>
        {
            c.suspended = None;
            c.failures = 0;
            c.retry_at = Some(now());
        }
        _ => return Err(GAP.into()),
    }
    if let Some(reason) = cause {
        s.continuous.as_mut().ok_or(GAP)?.suspended = Some(reason);
        if matches!(reason, Cause::Uncertain) {
            s.phase = Phase::Uncertain;
        }
    }
    s.save(e)?;
    drop(lock);
    if let Some(reason) = cause {
        alert(e, reason);
    }
    Ok(())
}
