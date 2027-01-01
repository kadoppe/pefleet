//! One personal operator can catch up without permission to start a turn.
use super::{Engine, Path, Value, id, json, owner, previous, safe_directory};
use crate::monitor::{self, State, load, replace};
use serde::{Deserialize, Serialize};

pub(crate) const FILE: &str = "monitor-recovery.json";
const BLOCKED: &str = "Check recovery in the original chat. Preserve replies and monitor status";

#[derive(Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
enum Policy {
    Default,
    Restart {
        retired: String,
    },
    Activating {
        owner: String,
        retired: Option<String>,
    },
    Pending {
        owner: String,
        generation: String,
    },
    Attached {
        owner: String,
        epoch: String,
        retired: Option<String>,
    },
}

impl Policy {
    fn retired(&self) -> Option<&str> {
        match self {
            Self::Restart { retired } => Some(retired),
            Self::Attached { retired, .. } | Self::Activating { retired, .. } => retired.as_deref(),
            _ => None,
        }
    }
}

// Only an explicit off/on can mark an older grant as historical.
fn active(e: &Engine) -> Result<Option<super::Run>, String> {
    let retired = read(&e.settings.home)?;
    Ok(previous(e)?.filter(|run| retired.as_ref().and_then(Policy::retired) != Some(&run.run)))
}

fn read(home: &Path) -> Result<Option<Policy>, String> {
    load(home, FILE)?
        .map(|v| {
            if v["version"] != 1 {
                return Err(BLOCKED.into());
            }
            serde_json::from_value(v["policy"].clone()).map_err(|_| BLOCKED.into())
        })
        .transpose()
}

fn save(e: &Engine, policy: Policy) -> Result<(), String> {
    replace(e, FILE, &json!({"version":1,"policy":policy}), None)
}

pub fn init(e: &Engine) -> Result<(), String> {
    let _lock = e.lock()?;
    let home = &e.settings.home;
    if read(home)?.is_none()
        && load(home, monitor::RECORD)?.is_none()
        && load(home, super::FILE)?.is_none()
    {
        save(e, Policy::Default)?;
    }
    Ok(())
}

pub fn attach(e: &Engine, expected: &str, args: &[&str]) -> Result<Value, String> {
    let home = &e.settings.home;
    if home.canonicalize().map_err(|err| err.to_string())? != Path::new(expected) {
        return Err("Wrong monitoring directory".into());
    }
    safe_directory(home)?;
    let who = owner(e)?;
    let _lock = e.lock()?;
    let policy = read(home)?;
    let missing = load(home, monitor::RECORD)?.is_none();
    if !missing && monitor::read(home)? == State::Off {
        return Err("Monitoring is off".into());
    }
    let retired = policy.as_ref().and_then(Policy::retired).map(str::to_owned);
    let prior = active(e)?;
    if let Some(run) = prior {
        if !args.is_empty() || run.owner != who || run.revoked || !run.valid(e)? {
            return Err(BLOCKED.into());
        }
        guard(e)?;
        return Ok(
            json!({"mode":"bound","run":run.run,"generation":run.generation,
            "epoch":run.epoch,"transport":run.continuous.as_ref().map(|c|c.transport),
            "live":run.live(e),"suspended":run.continuous.as_ref().and_then(|c|c.suspended)}),
        );
    }
    if monitor::listener_kind(home)? != "absent" {
        return Err("Another listener owns collection".into());
    }
    if missing && monitor::saved_epoch(home)?.is_some() {
        return Err(BLOCKED.into());
    }
    match policy {
        None if missing && args.is_empty() => {
            let generation = id()?;
            save(
                e,
                Policy::Pending {
                    owner: who,
                    generation: generation.clone(),
                },
            )?;
            return Ok(json!({"mode":"confirm","generation":generation}));
        }
        Some(Policy::Pending { owner, generation }) if owner == who && missing => match args {
            [] => return Ok(json!({"mode":"pending","generation":generation})),
            [g, "yes"] if *g == generation => {}
            [g, "no"] if *g == generation => {
                monitor::save(e, State::Off)?;
                return Ok(json!({"mode":"off"}));
            }
            _ => return Err(BLOCKED.into()),
        },
        Some(Policy::Attached { owner, epoch, .. })
            if args.is_empty()
                && owner == who
                && !missing
                && monitor::epoch(home)?.as_ref() == Some(&epoch) =>
        {
            return Ok(json!({"mode":"foreground","epoch":epoch}));
        }
        Some(Policy::Activating { owner, .. }) if owner == who && args.is_empty() => {}
        Some(Policy::Restart { .. }) if !missing && args.is_empty() => {}
        Some(Policy::Default) | None if args.is_empty() => {}
        _ => return Err(BLOCKED.into()),
    }
    // Keep the owner if activation is interrupted between file replacements.
    save(
        e,
        Policy::Activating {
            owner: who.clone(),
            retired: retired.clone(),
        },
    )?;
    if missing {
        monitor::save(e, State::Ready)?;
    }
    let binding = monitor::binding_locked(e)?;
    let epoch = binding["epoch"].as_str().ok_or(BLOCKED)?.to_string();
    save(
        e,
        Policy::Attached {
            owner: who,
            epoch: epoch.clone(),
            retired,
        },
    )?;
    Ok(json!({"mode":"foreground","epoch":epoch}))
}

/// Called while holding the listener or queue lock.
pub fn guard(e: &Engine) -> Result<Option<String>, String> {
    let home = &e.settings.home;
    match read(home)? {
        Some(Policy::Attached {
            owner: who, epoch, ..
        }) => {
            safe_directory(home)?;
            if owner(e)? != who || monitor::epoch(home)?.as_ref() != Some(&epoch) {
                return Err(BLOCKED.into());
            }
            Ok(Some(epoch))
        }
        Some(Policy::Pending { .. } | Policy::Activating { .. }) => Err(BLOCKED.into()),
        _ => Ok(None),
    }
}

pub(crate) fn reset(e: &Engine) -> Result<(), String> {
    let policy = match previous(e)? {
        Some(run) => Policy::Restart { retired: run.run },
        None => Policy::Default,
    };
    save(e, policy)
}

pub fn foreground(e: &Engine) -> Result<Option<String>, String> {
    let epoch = guard(e)?;
    if epoch.is_some() && active(e)?.is_some() {
        return Err(BLOCKED.into());
    }
    Ok(epoch)
}

pub fn description(home: &Path) -> Result<String, String> {
    let policy = read(home)?;
    if load(home, monitor::RECORD)?.is_some() && monitor::read(home)? == State::Off {
        return Ok("Monitoring off. Leave replies saved until explicitly enabled.".into());
    }
    if let Some(v) = load(home, super::FILE)?
        && (v["run"].as_str().is_none()
            || v["run"].as_str() != policy.as_ref().and_then(Policy::retired))
    {
        let run: super::Run = serde_json::from_value(v).map_err(|_| BLOCKED)?;
        if run.revoked {
            return Ok("Wake revoked. Reconcile in the original chat before a new grant.".into());
        }
        if monitor::epoch(home)?.as_ref() != Some(&run.epoch) {
            return Ok("Grant expired. Check the original chat before any new grant.".into());
        }
        if run.continuous.is_none() && (run.remaining == 0 || super::now() >= run.expires) {
            return Ok(
                "Automatic start limit reached. Reconcile in the original chat. No automatic renewal."
                    .into(),
            );
        }
        if let Some(c) = run.continuous {
            if c.suspended.is_some() || run.phase == super::Phase::Uncertain {
                return Ok(
                    "Suspended. Check delivery in the original chat before resuming.".into(),
                );
            }
            if let Some(at) = c.retry_at {
                return Ok(format!(
                    "Original host can reconnect after {at}. Check its access."
                ));
            }
            if c.transport == super::continuous::Transport::Hint {
                return Ok("Exclusive input required. No shared chat with hints.".into());
            }
            if c.hint() && super::bound(home)? {
                return Ok("Shared hints on. Check collection in the original chat.".into());
            }
        }
        return Ok(if super::bound(home)? {
            "Listener present. Check receipt in the original chat."
        } else {
            "Listener absent. Restore original host access and check monitor inspect."
        }
        .into());
    }
    Ok(match policy {
        Some(Policy::Default) => "Recovery on. Set up the operator in the original chat.",
        Some(Policy::Attached { epoch, .. }) if monitor::epoch(home)?.as_ref() == Some(&epoch) => {
            "Automatic on return to original chat. No automatic starts without separate consent."
        }
        Some(Policy::Pending { .. }) | None if load(home, monitor::RECORD)?.is_none() => {
            "Previous setting unknown. Confirm recovery once in the original chat."
        }
        _ => "Check operator access in the original chat before collection.",
    }
    .into())
}

pub(crate) fn recipient(e: &Engine) -> Result<String, String> {
    let epoch = guard(e)?;
    if let Some(run) = active(e)? {
        if run.owner != owner(e)?
            || !run.valid(e)?
            || !run.live(e)
            || run.phase == super::Phase::Uncertain
            || run
                .continuous
                .as_ref()
                .is_some_and(|c| c.suspended.is_some())
        {
            return Err(BLOCKED.into());
        }
        return Ok(super::digest(format!("{} {}", run.owner, run.epoch)));
    }
    Ok(super::digest(format!(
        "{} {}",
        owner(e)?,
        epoch.ok_or(BLOCKED)?
    )))
}
