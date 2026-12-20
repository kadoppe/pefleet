//! When a queue needs a listener again.

use crate::{Queue, Time};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "phase", rename_all = "lowercase", deny_unknown_fields)]
pub enum State {
    Off,
    Ready,
    Missing { since: Time },
    Alerted { since: Time },
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Listener {
    Present,
    Absent,
    Unknown,
    Scan(Time),
    Pending(Time),
    Progress(Time),
    Broken,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Notice {
    None,
    Loss,
    Recovery,
    Ended,
    Uncollected,
    Stalled,
}

/// Time for the owner to handle news before waiting again, in awake seconds.
pub const GRACE: Time = 120;

impl Queue {
    pub fn has_unfinished_goals(&self) -> bool {
        self.goals()
            .iter()
            .any(|goal| !matches!(goal.status(), crate::Status::Done { .. }))
    }
}

impl State {
    /// A new daemon or an unreadable queue breaks the evidence of absence.
    pub fn interrupted(self) -> Self {
        match self {
            Self::Missing { .. } => Self::Ready,
            other => other,
        }
    }
}

pub fn observe(queue: &Queue, state: State, listener: Listener, now: Time) -> (State, Notice) {
    use Listener::{Absent, Present, Unknown};
    use State::{Alerted, Missing, Off, Ready};

    if state == Off {
        return (Off, Notice::None);
    }
    if !queue.has_unfinished_goals() {
        let notice = match state {
            Alerted { .. } => Notice::Ended,
            _ => Notice::None,
        };
        return (Ready, notice);
    }
    let recovered = if matches!(state, Alerted { .. }) {
        Notice::Recovery
    } else {
        Notice::None
    };
    let (since, loss) = match listener {
        Unknown => return (state.interrupted(), Notice::None),
        Present => return (Ready, recovered),
        Listener::Progress(at) => return (Missing { since: at.min(now) }, recovered),
        Listener::Scan(at) if fresh(queue, at, now) => return (Ready, recovered),
        Listener::Scan(at) => (at, Notice::Stalled),
        Listener::Pending(at) => (at, Notice::Uncollected),
        Listener::Broken => (now, Notice::Stalled),
        Absent => (now, Notice::Loss),
    };
    let since = since.min(now);
    let since = match state {
        Alerted { .. } => return (state, Notice::None),
        Missing { since: old } if old <= now => old.min(since),
        _ => since,
    };
    if queue.sleeps().awake(since, now) >= GRACE {
        (Alerted { since }, loss)
    } else {
        (Missing { since }, Notice::None)
    }
}

/// Allow three missed 15-second checkpoints before questioning an idle listener.
pub fn fresh(queue: &Queue, at: Time, now: Time) -> bool {
    at <= now && queue.sleeps().awake(at, now) <= 45
}
