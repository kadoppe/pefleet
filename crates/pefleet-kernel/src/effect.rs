//! What comes out of a decision

use crate::follow::Asked;
use crate::queue::Queue;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The new queue, and what to do once it has been written, in this order
#[derive(Clone, Debug, PartialEq)]
pub struct Decision {
    /// Only for history, consumed with this decision.
    pub parks: std::collections::BTreeMap<String, crate::times::ParkReason>,
    pub queue: Queue,
    pub effects: Vec<Effect>,
    /// This answers a command. Whoever gave it gets to read what goes into the log.
    pub own: bool,
}

/// In JSON, an effect is an object with its name as the only key.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Effect {
    /// Prepare the place of the worker and start it, or find it, for a step or for an errand. Answered by any number of `Learned`, and then
    /// by `Launched`, `LaunchFailed` or `LaunchPutOff`.
    Launch { goal: String },
    /// Record and send a person's addition to a running request. No change to the step.
    Instruct { goal: String, text: String },
    /// Build a prompt and send it. Answered by `Delivered` or `NotDelivered`, which repeat `what`, or by
    /// `LaunchPutOff`.
    Send {
        goal: String,
        what: What,
        text: String,
    },
    /// Answered by `CheckAnswered` or `CheckOver`, which repeat `run`
    RunCheck {
        goal: String,
        run: String,
        name: String,
    },
    /// Answered by `WatchAnswered`, which repeats `waited`
    RunWatcher {
        goal: String,
        index: usize,
        name: String,
        waited: bool,
    },
    /// Run the conditions of the gate at which a goal is, in this order, until one does not agree. Answered by
    /// `ConditionsAnswered`
    RunConditions { goal: String, names: Vec<String> },
    /// Ask the follower who has the next move at these gates. Answered by `Followed`, which repeats `goals`, or by nothing
    /// if it cannot tell now
    AskFollower { goals: Vec<Asked> },
    /// Tell a person
    Notify { title: String, body: String },
    /// A line for the log, without the time
    Log(String),
    /// A line for whoever gave the command
    Reply(String),
    /// Remove the worktree of a goal, and then close the place of its worker. Answered by `Cleaned`
    RemoveWorktree {
        goal: String,
        worktree: String,
        repo: Value,
        workspace: Value,
        /// Nobody has asked for it, so a worktree that stays is no failure. `Cleaned` says why.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        tidying: bool,
    },
    /// Remove the directory in which a goal keeps its files
    RemoveState { goal: String },
}

/// What is sent to a worker, and so how the text of [`Effect::Send`] becomes a prompt
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    /// The request for the current step, then the text as additional instructions (if any), then the ground rules
    Step,
    /// The same, because a person resumed the goal
    ResumedStep,
    /// The text and the ground rules. A person resumed the goal, and the worker knows the step. The text is what they
    /// said, or the kernel's own if [`Goal::pending_instructions`](crate::Goal::pending_instructions) is empty.
    CarryOn,
    /// The text alone. The token stays the same.
    Nudge,
    /// The text and the ground rules. The worker declared completion without meeting the conditions.
    DeclareAgain,
    /// The text and the ground rules. A check found something to fix.
    Fix,
    /// The text as an errand, and the ground rules
    Errand,
}

/// Nothing was decided, and the queue stays as it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Refusal {
    pub kind: Kind,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The rules do not allow it. The text says why.
    No,
    /// The new goal would be a problem. The text has the problems, one per line.
    Problems,
    /// The rules cannot read the queue, or two goals have one ID. The text says where. Ask again when that is repaired.
    Damaged,
    /// The goal has moved on since the question was asked, or is gone. The answer does not count any more.
    Stale,
    /// Not now. Keep the verdict and try again later.
    Wait,
    /// Ask again with this fact.
    Need(Need),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// [`crate::Facts::worker`]
    Worker,
    /// [`crate::Facts::record`]
    Record,
    /// [`crate::Facts::screen`]
    Screen,
    /// [`crate::Facts::unmet`]
    Unmet,
    /// [`crate::Facts::commands`]
    Commands,
    /// A fresh process list and worktree status. Unknown is an error here.
    Quiescence,
    Repair,
    /// [`crate::Facts::commit`]
    Commit,
    /// [`crate::Facts::head`]
    Head,
    /// [`crate::Facts::uncommitted`]
    Uncommitted,
    /// [`crate::Facts::dir`]
    Dir,
    /// [`crate::Facts::asks`]
    Asks,
    /// The answer of the check at this position
    Check(usize),
    /// `arrived` of [`crate::Event::Recovered`]
    Arrival,
    /// `reviews` of [`crate::Event::Approve`]
    Reviews,
}

impl Refusal {
    pub(crate) fn no(text: impl Into<String>) -> Refusal {
        Refusal {
            kind: Kind::No,
            text: text.into(),
        }
    }
    pub(crate) fn damaged(text: String) -> Refusal {
        Refusal {
            kind: Kind::Damaged,
            text,
        }
    }
    pub(crate) fn problems(problems: &[String]) -> Refusal {
        Refusal {
            kind: Kind::Problems,
            text: problems.join("\n"),
        }
    }
    pub(crate) fn need(need: Need) -> Refusal {
        Refusal {
            kind: Kind::Need(need),
            text: format!("{need:?} is missing"),
        }
    }
}
