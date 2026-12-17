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

/// The start of a worker that has failed for a reason that may pass. It stays with the goal until the worker is there, or
/// nobody starts it any more. As long as it is there, the next failure is the last one.
#[derive(Clone, Debug, PartialEq)]
pub struct FailedStart {
    /// When the other attempt may begin. `None` once it has
    pub again_at: Option<Time>,
    pub why: String,
}

/// Where the checks of a goal are, between the declaration of its worker and the last answer. This is a record next
/// to the status, because the program can outlive whatever a person does to the goal. It stays until the program
/// has really ended, and keeps what the goal held until then.
#[derive(Clone, Debug, PartialEq)]
pub struct CheckRun {
    pub phase: Phase,
    /// The position of the check in the duty of the goal, and its name
    pub index: usize,
    pub name: String,
    /// When the first check of this pass was due
    pub since: Time,
    /// The branch of the goal and the HEAD of its worktree at that time. This is what the answers stand for.
    pub commit: String,
    pub head: String,
    /// The name of its lock file. Like the next three, only for a program that runs
    pub run: String,
    pub started_at: Time,
    pub holds: Vec<String>,
    /// Nobody wants the answer any more.
    pub cancelled: bool,
    /// How often this check has lost its pefleet
    pub lost: i64,
    /// A person knows that it runs on without its pefleet, long after its time.
    pub stuck: bool,
    /// The gate after the step, if the worker had said when the checks began that nothing is open there
    pub nothing_open: Option<String>,
    /// The exclusive name of the check, as it was when its program began. Only for a program that runs
    pub exclusive: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// It can begin.
    Queued,
    /// The program runs, or its pefleet is gone and nobody has noticed yet.
    Running,
    /// It could not answer yet. The next round asks it again.
    Later,
}

/// Where the conditions of a gate are, for the present stop of a goal. Without a record, the gate is up to a person.
#[derive(Clone, Debug, PartialEq)]
pub enum Conditions {
    /// The next round asks them. No person has heard of the stop yet.
    Due,
    /// The programs run, or their pefleet is gone.
    Asking {
        /// The branch of the goal and the HEAD of its worktree. This is what the answers stand for.
        commit: String,
        head: String,
        /// The process that runs them, and since when. 0 if nobody knows which one
        sender: u32,
        at: Time,
    },
    /// They do not open the gate. If one of them said so, this has its name.
    Person { name: Option<String>, why: String },
}

impl Conditions {
    /// Why the gate is up to a person, for a text
    pub fn reason(&self) -> Option<String> {
        match self {
            Conditions::Person {
                name: Some(name),
                why,
            } => Some(format!("{name}: {why}")),
            Conditions::Person { name: None, why } => Some(why.clone()),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParkedBy {
    /// A check. The declaration of the worker was in order then.
    Check,
    Other,
}
