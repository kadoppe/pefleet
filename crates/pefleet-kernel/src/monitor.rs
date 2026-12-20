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
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Notice {
    None,
    Loss,
    Recovery,
    Ended,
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
    match (listener, state) {
        (Unknown, _) => (state.interrupted(), Notice::None),
        (Present, Alerted { .. }) => (Ready, Notice::Recovery),
        (Present, _) => (Ready, Notice::None),
        (Absent, Alerted { .. }) => (state, Notice::None),
        (Absent, Missing { since }) if now >= since => {
            if queue.sleeps().awake(since, now) >= GRACE {
                (Alerted { since }, Notice::Loss)
            } else {
                (state, Notice::None)
            }
        }
        (Absent, _) => (Missing { since: now }, Notice::None),
    }
}
