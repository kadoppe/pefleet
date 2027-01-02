//! What can happen to a goal. In JSON, an event is an object with its name in `type`.

use crate::cards::Asks;
use crate::disk::Room;
use crate::effect::What;
use crate::follow::{self, Move};
use crate::json::Map;
use crate::queue::{Reading, Stamp};
use crate::review::Reviews;
use crate::status::{Time, Token};
use crate::usage::Answers;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// An event with `seen` answers a question that took time. `seen` is the stamp of the goal from when it was
/// asked. If the goal has moved on, the answer is refused as stale.
///
/// `token` is a new one, made by the caller. It is used only if the event leads to a new request.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Event {
    ProposeNoPr {
        goal: String,
        seen: Stamp,
        previous: Value,
        request: Value,
    },
    AnswerNoPr {
        goal: String,
        seen: Stamp,
        request: Value,
        since: Value,
        evidence: Value,
        feedback: Option<String>,
    },
    /// There may be room for a goal. Starts one at most.
    Start {},
    /// The machine has been asleep for so long since the caller last said so, or since it began. When exactly, it does
    /// not know.
    Slept {
        secs: i64,
    },
    /// Somebody has looked how much room there is. Each disk comes once, and one is
    /// missing if the system does not say.
    Disk {
        rooms: Vec<Room>,
    },
    /// It may be time to ask the follower who has the next move at the gates.
    Follow {},
    /// What the follower has said. It has no stamp: an entry counts if its goal is still at the stop that it was asked
    /// about.
    Followed {
        #[serde(default)]
        sample: Option<follow::Sample>,
        #[serde(default)]
        timed_out: bool,
        asked: Vec<follow::Asked>,
        /// The follower, for the record of a gate that it opens
        #[serde(default)]
        name: String,
        /// The answer, one entry for each goal that it could judge
        #[serde(default)]
        goals: Vec<Move>,
        /// The goals whose worker the terminal says is gone, of those for which the answer is `worker`
        #[serde(default)]
        gone: Vec<String>,
        /// With `follow_approves`: where the branch of each goal is for which the answer is `over`, looked up after the
        /// answer. Empty if there is no branch. A goal is missing if git does not say.
        #[serde(default)]
        tips: BTreeMap<String, String>,
        /// Why the follower is broken. Then there is no answer.
        #[serde(default)]
        broken: Option<String>,
    },

    // --- Launching ---
    /// Something that exists outside of the queue now. It stays true whatever a person does meanwhile, so
    /// this has no stamp.
    Learned {
        goal: String,
        fact: Fact,
    },
    /// The worker is there and accepts input. Of an errand that needed a new one, the token does not count.
    Launched {
        goal: String,
        seen: Stamp,
        token: Token,
    },
    LaunchFailed {
        goal: String,
        seen: Stamp,
        reason: String,
        /// Can the same start work in a moment? Then there is one more attempt.
        #[serde(default)]
        may_pass: bool,
    },
    /// The launch ended before the prompt was sent, for a reason that says nothing about the goal. It can begin again.
    LaunchPutOff {
        goal: String,
        seen: Stamp,
    },
    /// The prompt has arrived, after `sends` attempts.
    Delivered {
        goal: String,
        seen: Stamp,
        what: What,
        sends: u32,
    },
    /// The prompt could not be built, was not sent, or nobody knows whether it has arrived.
    NotDelivered {
        goal: String,
        seen: Stamp,
        what: What,
        reason: String,
    },
    /// Something that the last process left unfinished: a launch, or an errand that was being sent
    Recovered {
        goal: String,
        seen: Stamp,
        /// Is the process that sends the errand alive? False if it is the caller itself.
        #[serde(default)]
        sender_alive: bool,
        /// Does the worker show the prompt of the errand?
        #[serde(default)]
        arrived: Option<bool>,
    },

    // --- Rounds ---
    /// A look at the worker of a running or parked goal, or of an errand
    Observed {
        goal: String,
        seen: Stamp,
        facts: Facts,
        token: Token,
    },
    /// The check that a goal waits for can begin (see [`Queue::next_check`](crate::Queue::next_check)). The caller
    /// has drawn `run`, and has its lock file already: whoever sees the record must find the file locked.
    StartCheck {
        goal: String,
        run: String,
        /// The position of the check, if `accept` runs it for a parked goal. Only then, no record waits for it.
        #[serde(default)]
        accept: Option<usize>,
        #[serde(default)]
        facts: Facts,
    },
    /// This has no stamp. It counts if the goal still has the record of this run, and nobody has cancelled it.
    CheckAnswered {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        observation: Option<crate::times::ParkReason>,
        goal: String,
        run: String,
        answer: Answer,
        #[serde(default)]
        message: String,
        token: Token,
        /// The commit of the branch after the check, and the one of the worktree, or nothing
        #[serde(default)]
        commit: String,
        #[serde(default)]
        head: String,
        /// How many uncommitted changes there are after the check. 0 if they do not matter
        #[serde(default)]
        uncommitted: usize,
        #[serde(default)]
        facts: Facts,
    },
    /// The program of a check has ended without an answer that counts for a round, or does not end.
    CheckOver {
        goal: String,
        run: String,
        why: Over,
    },
    /// It may be time to run the watchers of a goal.
    Look {
        goal: String,
        seen: Stamp,
        facts: Facts,
    },
    WatchAnswered {
        goal: String,
        seen: Stamp,
        index: usize,
        name: String,
        /// From the effect: did an errand have to wait before?
        #[serde(default)]
        waited: bool,
        answer: Answer,
        #[serde(default)]
        message: String,
        /// For an answer that asks for a fix: why its prompt cannot be built
        #[serde(default)]
        body_error: Option<String>,
        facts: Facts,
        token: Token,
        /// The PID of the caller
        sender: u32,
    },

    /// The conditions of the gate at which a goal has just arrived are due. Only a round says this, because they take
    /// time.
    AskConditions {
        goal: String,
        seen: Stamp,
        /// The PID of the caller
        sender: u32,
        facts: Facts,
    },
    /// This has no stamp. It counts if the record of the goal is still the one of this stop and this sender.
    ConditionsAnswered {
        goal: String,
        gate: String,
        /// `gate_since` of the stop
        since: Value,
        sender: u32,
        /// In the order in which they ran. After one that does not agree, no other has to run. Without any answer, the
        /// gate is up to a person.
        #[serde(default)]
        answers: Vec<CheckResult>,
        /// The commit of the branch and the one of the worktree after the last condition, or nothing
        #[serde(default)]
        commit: String,
        #[serde(default)]
        head: String,
        /// How many uncommitted changes there are after that. `None` if git does not say
        #[serde(default)]
        uncommitted: Option<usize>,
    },

    /// There may be room to have the card written that somebody has asked for.
    WriteCard {
        goal: String,
        seen: Stamp,
        /// Is there a card by now that nobody wants to be replaced?
        has_card: bool,
        /// Why nobody can tell that now
        #[serde(default)]
        unknown: Option<String>,
        facts: Facts,
        token: Token,
        /// The PID of the caller
        sender: u32,
    },

    /// There may be room to ask the worker what somebody wants to know about its work.
    PutQuestion {
        goal: String,
        seen: Stamp,
        facts: Facts,
        token: Token,
        /// The PID of the caller
        sender: u32,
    },

    /// Where the branch is after an errand that only reads has failed
    CardLeft {
        goal: String,
        seen: Stamp,
        #[serde(default)]
        kind: Reading,
        commit: String,
    },

    // --- People ---
    /// A command needs `seen`, unless there is no such goal. A verdict needs `stop`, and nothing compares its `seen`.
    Approve {
        goal: String,
        #[serde(default)]
        seen: Option<Stamp>,
        by: Origin,
        /// What the worker gets with its next step, or nothing
        #[serde(default)]
        text: String,
        /// The stop that a verdict from outside is for
        #[serde(default)]
        stop: Option<Stop>,
        /// The commit of the branch now, or nothing
        #[serde(default)]
        commit: String,
        /// Only a gate that needs a review needs them.
        #[serde(default)]
        reviews: Option<Reviews>,
        /// Does the person say that it goes on without the review that the gate needs?
        #[serde(default)]
        without_review: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        whole_issue: Option<Value>,
    },
    Tell {
        goal: String,
        seen: Stamp,
        text: String,
        #[serde(default)]
        to: Option<String>,
        #[serde(default)]
        commit: String,
    },
    Reject {
        goal: String,
        text: String,
        /// The step to go back to. Without it, the last work step before the current one
        #[serde(default)]
        to: Option<String>,
        by: Origin,
        #[serde(default)]
        stop: Option<Stop>,
        /// The commit of the branch now, or nothing. A `stop` with a commit needs it.
        #[serde(default)]
        commit: String,
    },
    Continue {
        goal: String,
        #[serde(default)]
        text: String,
        /// Is the worker still there?
        alive: bool,
        token: Token,
    },
    /// A person confirms that no work from this request can still run.
    BackToGate {
        goal: String,
        request: String,
        seen: Option<Stamp>,
        facts: Facts,
    },
    /// `checks` are the answers of the checks so far, in order. `seen` is needed unless there is no such goal.
    Accept {
        goal: String,
        #[serde(default)]
        seen: Option<Stamp>,
        facts: Facts,
        #[serde(default)]
        checks: Vec<CheckResult>,
    },
    /// A person wants to decide at every gate of this goal.
    AskPerson {
        goal: String,
    },
    /// The goal is at a gate without a card, and its worker is to write one. `seen` is needed unless there is no such goal.
    AskCard {
        goal: String,
        #[serde(default)]
        seen: Option<Stamp>,
        /// Also if there is one about older work
        #[serde(default)]
        again: bool,
    },
    /// Somebody wants the worker of a goal at a gate to say something about its work, and to change nothing. A command needs
    /// `seen`, unless there is no such goal. A verdict needs `stop`.
    AskWorker {
        goal: String,
        #[serde(default)]
        seen: Option<Stamp>,
        text: String,
        by: Origin,
        #[serde(default)]
        stop: Option<Stop>,
    },
    Finish {
        goal: String,
    },
    Reset {
        goal: String,
        /// The commit of the branch now, or nothing
        #[serde(default)]
        commit: String,
    },
    /// Put a goal first in line, or no longer. Only a command of a person leads to this. It is about no state of the
    /// goal, so it has no stamp, and it makes no answer stale that is under way.
    Urgent {
        goal: String,
        on: bool,
    },
    /// Pause a goal at its gate, or end the pause. No watcher runs and no errand is sent meanwhile. Only a command of a person
    /// leads to this, so no program can pause a goal. With `stop`, it counts only if the goal is still at that stop.
    Pause {
        goal: String,
        on: bool,
        #[serde(default)]
        stop: Option<Stop>,
    },
    /// Which themes go first, in this order. This replaces the whole list, and without any, the order of the queue counts.
    /// Only a command of a person leads to this. It is about no goal, so it has no stamp.
    Focus {
        themes: Vec<String>,
    },

    // --- The queue ---
    Add {
        /// With `from`, it is made from an issue. [`admit`](crate::issues::admit) has allowed that.
        goal: Map,
        #[serde(default)]
        place: Option<Spot>,
        /// Make another goal from an issue that was taken before.
        #[serde(default)]
        again: bool,
        /// Also if an earlier goal from it only planned the work
        #[serde(default)]
        after_plan: bool,
    },
    /// A person changes a goal that is in the queue, all of it or nothing. It has no stamp: whoever gets the lock first
    /// wins, so a goal that is being launched by then refuses what comes too late.
    Change {
        goal: String,
        /// Entries for `after`. One for a goal that is there already takes the place of that entry.
        #[serde(default)]
        after: Vec<String>,
        /// Goals without a step. All entries for them go.
        #[serde(default)]
        not_after: Vec<String>,
        #[serde(default)]
        prompt: Option<String>,
        /// An empty one takes the theme away. It decides about the next steps too, so it can change until the goal is
        /// done.
        #[serde(default)]
        theme: Option<String>,
        #[serde(default)]
        place: Option<Spot>,
        /// A whole pipeline. The rules decide which of its steps the goal gets.
        #[serde(default)]
        steps: Option<Value>,
        /// What a person calls that pipeline
        #[serde(default)]
        pipeline: String,
    },
    Adopt {
        /// Without the keys that say where the goal is
        goal: Map,
        /// The position of the step
        at: usize,
        /// The commit of the branch
        commit: String,
        /// Park the goal there, for this reason
        #[serde(default)]
        park: Option<String>,
        /// What the person has to know who decides at the gate
        #[serde(default)]
        note: Option<String>,
        /// Errands that were tried before
        #[serde(default)]
        asked: Vec<Asked>,
        #[serde(default)]
        agent: Option<AdoptedAgent>,
        /// Another goal that will use the worktree
        #[serde(default)]
        uses_place: Option<String>,
        /// Another goal that uses the branch in the same repository
        #[serde(default)]
        uses_branch: Option<String>,
    },
    /// `seen` is needed unless there is no such goal.
    Remove {
        goal: String,
        #[serde(default)]
        seen: Option<Stamp>,
    },
    /// Remove the worktree of a done goal. A person says with it that the goal is over.
    Clean {
        goal: String,
        /// For cleaning up without a person, when the caller has found out that the work is merged. Only
        /// [`Next::Worktree`](crate::tidying::Next::Worktree) allows that.
        #[serde(default)]
        seen: Option<Stamp>,
    },
    /// What has become of the worktree. `seen` is the stamp after `Clean`.
    Cleaned {
        goal: String,
        seen: Stamp,
        removed: bool,
        /// Why it was kept, if nobody waits for the answer
        #[serde(default)]
        why: Option<String>,
    },
    /// Cleaning up could not go on, for a reason that a person has to know.
    Keep {
        goal: String,
        seen: Stamp,
        why: String,
    },
    /// Take a goal out of the queue that is over and has no worktree any more. Unlike `Remove`, this leaves its files.
    /// The caller deletes the branch and writes the entry down before the queue is written.
    Retire {
        goal: String,
        seen: Stamp,
    },
    /// What the requests of a done goal have used. It has no stamp: if there is a new request meanwhile, the
    /// answers lack it.
    Counted {
        goal: String,
        answers: Answers,
    },
}

impl Event {
    /// Does somebody who gave a command get the answer? Not if a file or a program has decided. Each new event has to be
    /// named here, because nobody hears again of what follows from a command of their own.
    pub(crate) fn is_command(&self) -> bool {
        match self {
            Event::Approve { by, .. } | Event::Reject { by, .. } | Event::AskWorker { by, .. } => {
                by.kind() == By::Person
            }
            // With a stamp, this is a round that cleans up.
            Event::Clean { seen, .. } => seen.is_none(),
            Event::ProposeNoPr { .. }
            | Event::Tell { .. }
            | Event::AnswerNoPr { .. }
            | Event::Continue { .. }
            | Event::BackToGate { .. }
            | Event::Accept { .. }
            | Event::AskPerson { .. }
            | Event::AskCard { .. }
            | Event::Finish { .. }
            | Event::Reset { .. }
            | Event::Urgent { .. }
            | Event::Pause { .. }
            | Event::Focus { .. }
            | Event::Add { .. }
            | Event::Change { .. }
            | Event::Adopt { .. }
            | Event::Remove { .. } => true,
            Event::Start {}
            | Event::Slept { .. }
            | Event::Disk { .. }
            | Event::Follow {}
            | Event::Followed { .. }
            | Event::Learned { .. }
            | Event::Launched { .. }
            | Event::LaunchFailed { .. }
            | Event::LaunchPutOff { .. }
            | Event::Delivered { .. }
            | Event::NotDelivered { .. }
            | Event::Recovered { .. }
            | Event::Observed { .. }
            | Event::StartCheck { .. }
            | Event::CheckAnswered { .. }
            | Event::CheckOver { .. }
            | Event::Look { .. }
            | Event::WriteCard { .. }
            | Event::CardLeft { .. }
            | Event::PutQuestion { .. }
            | Event::WatchAnswered { .. }
            | Event::AskConditions { .. }
            | Event::ConditionsAnswered { .. }
            | Event::Cleaned { .. }
            | Event::Keep { .. }
            | Event::Retire { .. }
            | Event::Counted { .. } => false,
        }
    }
}

/// Where a goal is put in the queue. The order of all others stays. In JSON: `"first"` or `{"ahead_of": "b"}`
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Spot {
    /// Directly in front of the first one that is not done
    First,
    AheadOf(String),
}

/// What has become of the program of a check
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Over {
    /// `accept` has its answer.
    Answered {
        answer: Answer,
        message: String,
        /// The commit of the branch after the check, or nothing
        #[serde(default)]
        commit: String,
    },
    /// pefleet was told to end, and has ended it.
    Stopped,
    /// It has lost its pefleet, and has ended since.
    Crashed,
    /// It has lost its pefleet, and still runs long after its time. The number is that of its process group.
    Stuck(Option<i32>),
}

/// What a launch finds out or prepares
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Fact {
    /// What the branch starts from
    Base {
        commit: String,
        #[serde(default, rename = "ref")]
        from: Option<String>,
    },
    /// The branch that the work is meant for. Empty if there is none
    Target(String),
    Copied {
        copied: Vec<String>,
        skipped: Vec<Value>,
    },
    Worktree {
        worktree: String,
        branch: String,
        repo: String,
        fresh: bool,
    },
    /// The record of the setup command
    Setup(Map),
    Place {
        workdir: String,
        backend: String,
        /// The kind of agent that is started. Empty in events from before it was known
        #[serde(default)]
        agent_kind: String,
    },
    Opened {
        pane: String,
        workspace: Value,
    },
    /// The place that was opened is closed again, because its agent did not start. Only if the goal still names it
    Closed {
        workspace: String,
    },
}

/// Facts about a worker and its work. One that has not been looked up is absent. The kernel asks for it
/// ([`crate::Need`]) if it makes a difference.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Facts {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repair: Option<RepairFacts>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_pr: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker: Option<Worker>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub record: Option<Record>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screen: Option<Screen>,
    /// The completion conditions that are not met, one per line
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unmet: Option<Vec<String>>,
    /// git did not answer whether the work is finished. Nothing follows from that, whatever `unmet`, `commit` and
    /// `uncommitted` say.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub git_silent: bool,
    /// Is a process alive that the agent started? False if unknown
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commands: Option<bool>,
    /// The commit of the branch of the goal. Empty if there is none
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// The commit that is checked out in the worktree of the goal. Empty if there is none
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// How many uncommitted changes are in the worktree of the goal. 0 if they do not matter
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uncommitted: Option<usize>,
    /// The branch that the worktree is on, if the request lets it be another one than that of the goal. It comes with
    /// `unmet`, so the kernel does not ask for it. Absent if unknown
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Is the directory there in which the extensions of the goal run?
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dir: Option<bool>,
    /// Does the worker ask something at the gate after its step? Only a gate with `only_if_asked` needs it
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asks: Option<Asks>,
}

/// What the terminal says about the agent
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Worker {
    /// There is none, and the terminal says so.
    Gone,
    /// The terminal did not say whether there is one. Nothing follows from that.
    NoAnswer,
    Idle,
    Done,
    Working,
    /// At a question or an approval
    Blocked,
    #[serde(untagged)]
    Other(String),
}

/// What the agent itself has recorded
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Record {
    /// There is no transcript with the token of the request, or it has no times.
    None,
    #[serde(untagged)]
    Found(Transcript),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transcript {
    pub path: String,
    /// The time of the last entry
    pub last: Time,
    /// The names of tool calls without a result, separated by commas
    #[serde(default)]
    pub tools: String,
    /// Does a command run in the background?
    #[serde(default)]
    pub background: bool,
    /// Declaration in the last finished reply while a command runs in the background.
    #[serde(default)]
    pub finished: Option<Screen>,
    /// Does an agent run in the background?
    #[serde(default)]
    pub agents: bool,
    /// Has the worker asked its model for something, without an answer so far?
    #[serde(default)]
    pub model: bool,
    /// What its model has said last, if the agent shows that
    #[serde(default)]
    pub said: Option<Said>,
}

/// What the model of a worker has said last
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Said {
    Answer {
        at: Time,
    },
    /// Nothing, because a usage limit is reached, and nobody has asked again since.
    Limit {
        at: Time,
        /// When it ends, if the agent says so
        #[serde(default)]
        until: Option<Time>,
    },
}

/// What the worker has written in the agreed format, with the token of its current request. The last line counts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Screen {
    Nothing,
    Done,
    Repair,
    #[serde(untagged)]
    Human {
        /// The reason why it needs a person
        human: String,
        /// Had it declared completion before that?
        #[serde(default)]
        after_done: bool,
    },
}

/// The answer of a check, a watcher or a condition
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Fine,
    /// The worker has something to fix. The message says what.
    Fix,
    /// A person has to decide. The message says why.
    Person,
    /// It cannot tell yet.
    Later,
    /// It did not work. The message says how.
    Broken,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckResult {
    pub name: String,
    pub answer: Answer,
    #[serde(default)]
    pub message: String,
    /// As in `CheckAnswered`
    #[serde(default)]
    pub commit: String,
    #[serde(default)]
    pub head: String,
}

/// Who approved or rejected, for the record
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Origin {
    pub source: String,
    /// `cli`, `verdict:FILE`, `conditions`, or `follower`
    pub via: String,
}

/// Who it was that approved or rejected
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By<'a> {
    Person,
    /// A verdict from outside, with the name of its file
    Verdict(&'a str),
    /// The conditions of the gate
    Conditions,
    /// The follower, which has found that everything is merged
    Follower,
}

impl Event {
    /// Does this tell of something that has happened outside of the queue, and that nobody can find out again? If it
    /// gets lost, a goal stays where it is without end, or a worker gets something twice. The other events come from
    /// a person, or the next round asks again.
    pub fn is_answer(&self) -> bool {
        match self {
            Event::Learned { .. }
            | Event::Launched { .. }
            | Event::LaunchFailed { .. }
            | Event::LaunchPutOff { .. }
            | Event::Delivered { .. }
            | Event::NotDelivered { .. }
            // Only the start of a daemon looks for launches that were interrupted.
            | Event::Recovered { .. }
            | Event::CheckAnswered { .. }
            | Event::WatchAnswered { .. }
            | Event::ConditionsAnswered { .. }
            | Event::Cleaned { .. } => true,
            Event::CheckOver { why, .. } => !matches!(why, Over::Crashed | Over::Stuck(_)),
            Event::Start { .. }
            | Event::Slept { .. }
            | Event::Disk { .. }
            | Event::Follow { .. }
            | Event::Followed { .. }
            | Event::Observed { .. }
            | Event::StartCheck { .. }
            | Event::Look { .. }
            | Event::WriteCard { .. }
            | Event::CardLeft { .. }
            | Event::PutQuestion { .. }
            | Event::AskConditions { .. }
            | Event::ProposeNoPr {..} | Event::AnswerNoPr {..}
            | Event::Approve { .. }
            | Event::Reject { .. }
            | Event::Tell { .. }
            | Event::Continue { .. }
            | Event::BackToGate { .. }
            | Event::Accept { .. }
            | Event::AskPerson { .. }
            | Event::AskWorker { .. }
            | Event::AskCard { .. }
            | Event::Finish { .. }
            | Event::Reset { .. }
            | Event::Urgent { .. }
            | Event::Pause { .. }
            | Event::Focus { .. }
            | Event::Change { .. }
            | Event::Add { .. }
            | Event::Adopt { .. }
            | Event::Remove { .. }
            | Event::Clean { .. }
            | Event::Keep { .. }
            | Event::Retire { .. }
            | Event::Counted { .. } => false,
        }
    }
}

impl Origin {
    pub(crate) fn conditions(names: &[String]) -> Origin {
        Origin {
            source: names.join(", "),
            via: CONDITIONS.into(),
        }
    }

    /// `name` is the program that has said so.
    pub(crate) fn follower(name: &str) -> Origin {
        let source = if name.is_empty() { FOLLOWER } else { name };
        Origin {
            source: source.into(),
            via: FOLLOWER.into(),
        }
    }

    pub fn kind(&self) -> By<'_> {
        By::of(&self.via)
    }

    /// Has the person said it in the view of pefleet? That is no review tool.
    pub(crate) fn is_inbox(&self) -> bool {
        self.source == INBOX
    }

    /// Does the verdict say where it is from?
    pub(crate) fn is_named(&self) -> bool {
        !matches!(self.source.trim(), "" | UNKNOWN)
    }
}

/// The `source` of what a person answers in `pefleet inbox`
pub const INBOX: &str = "inbox";
/// The `source` of a verdict that names none
pub const UNKNOWN: &str = "unknown";

const CONDITIONS: &str = "conditions";
const FOLLOWER: &str = "follower";

impl By<'_> {
    /// `via` of an [`Origin`], or of a record that was made from one. `source` does not count, because the file of a
    /// verdict can name any.
    pub fn of(via: &str) -> By<'_> {
        match via.strip_prefix("verdict:") {
            Some(file) => By::Verdict(file),
            None if via == CONDITIONS => By::Conditions,
            None if via == FOLLOWER => By::Follower,
            None => By::Person,
        }
    }

    /// Has the gate opened by itself, without a person and without a verdict?
    pub(crate) fn is_nobody(self) -> bool {
        matches!(self, By::Conditions | By::Follower)
    }
}

/// A stop at a gate
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stop {
    pub gate: String,
    pub since: Value,
    /// The commit that was looked at. The answer does not count for any other. Without it, it counts for whatever is
    /// there when it arrives.
    #[serde(default)]
    pub commit: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Asked {
    pub watcher: String,
    pub key: String,
}

/// An agent that was started without pefleet. The caller gives it the name that pefleet looks for, between the
/// decision and the write.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdoptedAgent {
    pub pane: String,
    pub workdir: String,
    #[serde(default)]
    pub old_name: Option<String>,
}

/// What a person allows for a goal from an issue that was taken before
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Again {
    /// Another goal from it
    pub again: bool,
    /// Also if an earlier goal from it only planned the work
    pub after_plan: bool,
}

/// The worker's report is data. The destination comes only from the pipeline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepairReport {
    pub version: u8,
    pub goal: String,
    pub step: String,
    pub token: String,
    pub approved: String,
    pub head: String,
    pub target: String,
    pub kind: String,
    pub check: String,
    pub expected: String,
    pub actual: String,
    pub reproduction: String,
}

/// A missing observation cannot authorize a rewind or prove progress.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RepairFacts {
    pub report: Option<RepairReport>,
    pub head: String,
    pub tree: String,
    pub target: String,
    pub integrated: bool,
    pub cleared: bool,
    pub commands: Option<bool>,
    pub declaration: Option<Screen>,
    pub worker: Option<Worker>,
}
