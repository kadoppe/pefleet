//! When a queue needs a listener again.

use crate::{Queue, Time};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "phase", rename_all = "lowercase", deny_unknown_fields)]
pub enum State {
    Off,
    Ready,
    Missing {
        since: Time,
    },
    Alerted {
        since: Time,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        replies: bool,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Listener {
    Present,
    Absent,
    Unknown,
    Scan(Time),
    Pending(Time),
    /// A live subscription has offered another batch. The last receipt
    /// may be for the batch seen last round or for a later one.
    Next {
        offered: Time,
        collected: Time,
        previous: bool,
    },
    Broken,
    CursorUnavailable,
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
    Replies,
    CollectionUnknown,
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

pub fn observe(
    queue: &Queue,
    state: State,
    listener: Listener,
    now: Time,
    unread: bool,
) -> (State, Notice) {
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
        Listener::Next {
            offered,
            collected,
            previous,
        } => {
            // After a restart there is no previous sample. An older receipt
            // cannot clear this gap just because the listener reconnected.
            let during_gap = match state {
                Missing { since } | Alerted { since, .. } => {
                    since < collected && collected <= offered
                }
                _ => false,
            };
            if (previous || during_gap) && fresh(queue, offered, now) {
                return (Missing { since: offered }, recovered);
            }
            (offered, Notice::Uncollected)
        }
        Listener::Scan(at) if fresh(queue, at, now) => return (Ready, recovered),
        Listener::Scan(at) => (at, Notice::Stalled),
        Listener::Pending(at) => (at, Notice::Uncollected),
        Listener::Broken | Listener::CursorUnavailable => (now, Notice::Stalled),
        Absent => (now, Notice::Loss),
    };
    let since = since.min(now);
    let since = match state {
        Alerted {
            since,
            replies: false,
        } if unread && listener != Listener::Broken => {
            return (
                Alerted {
                    since,
                    replies: true,
                },
                if listener == Listener::CursorUnavailable {
                    Notice::CollectionUnknown
                } else {
                    Notice::Replies
                },
            );
        }
        Alerted { .. } => return (state, Notice::None),
        Missing { since: old } if old <= now => old.min(since),
        _ => since,
    };
    if queue.sleeps().awake(since, now) >= GRACE {
        (
            Alerted {
                since,
                replies: false,
            },
            loss,
        )
    } else {
        (Missing { since }, Notice::None)
    }
}

/// Allow three missed 15-second checkpoints before questioning an idle listener.
pub fn fresh(queue: &Queue, at: Time, now: Time) -> bool {
    at <= now && queue.sleeps().awake(at, now) <= 45
}

/// A client can serialize input before sending. A native source can only
/// report that it emitted a line. Neither fact is a receipt.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Quiet,
    Offered,
    Reserved,
    Accepted,
    Sent,
    Reading,
    Uncertain,
}

#[derive(Debug, Deserialize)]
pub struct Wake {
    pub valid: bool,
    /// None only for an explicitly continuous grant.
    pub remaining: Option<u32>,
    pub phase: Phase,
    pub new_work: bool,
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WakeDecision {
    Stop,
    Offer,
    Wait,
}

impl Wake {
    pub fn decide(&self) -> WakeDecision {
        use WakeDecision::*;
        if !self.valid
            || self.phase == Phase::Uncertain
            || (self.remaining == Some(0) && self.phase == Phase::Quiet)
        {
            Stop
        } else if self.remaining != Some(0)
            && self.new_work
            && (self.phase == Phase::Quiet || self.remaining.is_some() && self.phase == Phase::Sent)
        {
            Offer
        } else {
            Wait
        }
    }
}

/// Backoff after a proven pre-submission loss. Only a receipt or sustained
/// healthy scans start a fresh streak. None means suspend.
pub fn recovery_delay(failures: u8) -> Option<i64> {
    match failures {
        1 => Some(5),
        2 => Some(15),
        _ => None,
    }
}
