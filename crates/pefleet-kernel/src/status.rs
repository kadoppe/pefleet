//! The state of a goal as a type. It is read from the flat form of `queue.json` (see [`crate::Goal::status`]).

/// Seconds since 1970
pub type Time = i64;
pub type Token = String;

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Pending,
    /// Under way, and waiting for its turn to resume
    Waiting {
        reserved: bool,
    },
    /// From the moment a goal gets its slot until the prompt has arrived
    Launching,
    Running {
        request: Request,
    },
    /// Not written to the queue yet. Checks run while the goal is `Running`.
    Verifying {
        request: Request,
        check: usize,
    },
    Gate {
        since: Option<Time>,
        errand: Option<Errand>,
    },
    Park {
        reason: Option<String>,
        by: ParkedBy,
        ready_at: Option<Time>,
    },
    /// Without a time if a person set it
    Done {
        at: Option<Time>,
        errand: Option<Errand>,
    },
    /// A state that this version does not know. Such a goal holds nothing and does not start.
    Other(String),
}

/// What a worker has been asked to do, as a step or as an errand
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub token: Option<Token>,
    pub delivery: Delivery,
    pub started_at: Option<Time>,
    pub nudged: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// The prompt may or may not have arrived. Only errands show this. A step that is being sent is `Launching`.
    Sending,
    Confirmed,
}

/// A request from a watcher while the goal is stopped at a gate, or done
#[derive(Clone, Debug, PartialEq)]
pub struct Errand {
    pub key: String,
    pub watcher: String,
    pub text: String,
    pub at: Time,
    /// The process that sends it
    pub sender: Option<u32>,
    pub request: Request,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParkedBy {
    /// A check. The declaration of the worker was in order then.
    Check,
    Other,
}
