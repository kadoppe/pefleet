//! Ask the conditions of the gates: programs of the user that can open a gate in the place of a person. The kernel
//! says when to ask and what the answers mean. This runs the programs and looks at git again after them.

use std::collections::HashSet;
use std::process;

use pefleet_kernel::event::CheckResult;
use pefleet_kernel::{Answer, Conditions, Event, Goal, Queue};
use serde_json::Value;

use crate::chain::{Chain, contain, goal_in};
use crate::engine::{Engine, now};
use crate::{extension, facts, store};

/// For how many seconds after their limit the conditions of a gate may go on before a person hears of it
const OVERTIME_SECS: i64 = 60;

/// One stop of a goal at a gate
struct Stop<'a> {
    id: &'a str,
    gate: String,
    since: &'a Value,
    /// The process that asks
    sender: u32,
}

/// What has been found out. Without any of it, the gate is up to a person.
#[derive(Default)]
struct Found {
    answers: Vec<CheckResult>,
    commit: String,
    head: String,
    uncommitted: Option<usize>,
}

impl Engine {
    /// Ask the conditions of every gate that has some. If one opens and the next step is a gate too, that one is
    /// asked in the same round.
    pub fn ask_conditions(&self) {
        self.each(Goal::asks_conditions, "recovering the conditions", |id| {
            self.recover_conditions(id)
        });
        // Each gate once. If the record could not be written, trying again at once would fail again.
        let mut tried = HashSet::new();
        while !self.settings.stopped() {
            let queue = self.look();
            let goals = queue.as_ref().map_or(&[][..], Queue::goals).iter();
            let mut due = goals.filter(|goal| goal.conditions() == Some(Conditions::Due));
            let Some(goal) =
                due.find(|goal| tried.insert((goal.id().to_string(), goal.step_idx())))
            else {
                return;
            };
            let id = goal.id();
            let what = format!("{id}: asking the conditions");
            self.end(&what, contain(|| self.ask_those_of(id)));
        }
    }

    fn ask_those_of(&self, id: &str) -> Chain<()> {
        let queue = self.store.read()?;
        let seen = goal_in(&queue, id)?.stamp();
        self.answer(queue, id, &|known| Event::AskConditions {
            goal: id.into(),
            seen: seen.clone(),
            sender: process::id(),
            facts: known.facts.clone(),
        })?;
        Ok(())
    }

    /// A process that is gone gives no answer any more. The same goes for this one, which waits for the conditions
    /// that it asks. Nobody knows what they would have said, so a person decides.
    fn recover_conditions(&self, id: &str) -> Chain<()> {
        let queue = self.store.read()?;
        let Some(goal) = queue.goal(id) else {
            return Ok(());
        };
        let Some(Conditions::Asking { sender, at, .. }) = goal.conditions() else {
            return Ok(());
        };
        // The number may belong to another program by now.
        let limit = i64::try_from(self.settings.extension_limit.as_secs()).unwrap_or(i64::MAX);
        let count = i64::try_from(goal.approve_if().len()).unwrap_or(i64::MAX);
        let at_most = limit.saturating_mul(count).saturating_add(OVERTIME_SECS);
        let overdue = limit > 0 && now().saturating_sub(at) > at_most;
        let asks = |pid: u32| {
            pid != process::id()
                && i32::try_from(pid).is_ok_and(|pid| pid > 0 && store::is_alive(pid))
        };
        if asks(sender) && !overdue {
            return Ok(());
        }
        let stop = Stop {
            id,
            gate: goal.step_name(),
            since: goal.get("gate_since"),
            sender,
        };
        self.conditions_answered(queue.clone(), stop, &Found::default())?;
        Ok(())
    }

    /// Run the conditions one after the other, until one does not agree. If pefleet is told to end meanwhile, there
    /// is no answer, and the next pefleet leaves the gate to a person.
    pub(crate) fn run_conditions(&self, queue: Queue, id: &str, names: &[String]) -> Chain<Queue> {
        let goal = goal_in(&queue, id)?;
        let mut found = Found::default();
        for name in names {
            let job = extension::prepare(&self.settings, goal, name, None);
            let (answer, message) = self.wait_for(&job)?;
            found.answers.push(CheckResult {
                name: name.clone(),
                answer,
                message,
                commit: String::new(),
                head: String::new(),
            });
            if answer != Answer::Fine {
                break;
            }
        }
        // After them, because they can take long, and somebody may work on the branch meanwhile.
        found.commit = facts::branch_tip(&self.settings, goal);
        found.head = facts::head(&self.settings, goal);
        found.uncommitted = facts::changes(&self.settings, goal);
        let stop = Stop {
            id,
            gate: goal.step_name(),
            since: goal.get("gate_since"),
            sender: process::id(),
        };
        self.conditions_answered(queue.clone(), stop, &found)
    }

    fn conditions_answered(&self, queue: Queue, stop: Stop, found: &Found) -> Chain<Queue> {
        self.answer(queue, stop.id, &|_| Event::ConditionsAnswered {
            goal: stop.id.into(),
            gate: stop.gate.clone(),
            since: stop.since.clone(),
            sender: stop.sender,
            answers: found.answers.clone(),
            commit: found.commit.clone(),
            head: found.head.clone(),
            uncommitted: found.uncommitted,
        })
    }
}
