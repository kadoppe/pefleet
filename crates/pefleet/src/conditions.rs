//! Ask the conditions of the gates: programs of the user that can open a gate in the place of a person. The kernel
//! says when to ask and what the answers mean. This runs the programs and looks at git again after them.

use std::collections::HashSet;
use std::process;

use pefleet_kernel::event::CheckResult;
use pefleet_kernel::json::text;
use pefleet_kernel::{Answer, Conditions, Event, Goal, Queue};
use serde_json::Value;

use crate::chain::{Chain, Halt, Work, contain, goal_in};
use crate::checks::Locks;
use crate::engine::Engine;
use crate::{extension, facts};

/// One stop of a goal at a gate
struct Stop<'a> {
    id: &'a str,
    gate: String,
    since: &'a Value,
    /// The process that asks
    sender: u32,
}

/// The lock that the process holds while it asks. A PID alone can belong to another program by now.
fn lock_name(goal: &Goal, sender: u32) -> String {
    let since = text(goal.get("gate_since"));
    format!("conditions.{}.{since}.{sender}", goal.id())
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
        while !self.is_over() {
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
        let goal = goal_in(&queue, id)?;
        let seen = goal.stamp();
        self.need_own_home()?;
        // Before anybody can learn that they are asked. Should this fail, another round can take them for lost, and
        // then a person decides.
        let name = lock_name(goal, process::id());
        let _held = Locks::new(&self.settings.home).hold(&name);
        self.answer(queue, id, &|known| Event::AskConditions {
            goal: id.into(),
            seen: seen.clone(),
            sender: process::id(),
            facts: known.facts.clone(),
        })?;
        Ok(())
    }

    /// A process that is gone gives no answer any more. Nobody knows what its conditions would have said, so a person
    /// decides.
    fn recover_conditions(&self, id: &str) -> Chain<()> {
        let queue = self.store.read()?;
        let Some(goal) = queue.goal(id) else {
            return Ok(());
        };
        let Some(Conditions::Asking { sender, .. }) = goal.conditions() else {
            return Ok(());
        };
        let (locks, name) = (Locks::new(&self.settings.home), lock_name(goal, sender));
        let held = locks.is_held(&name);
        if held.map_err(|error| format!("cannot tell whether somebody asks them: {error}"))? {
            return Ok(());
        }
        locks.forget(&name);
        let stop = Stop {
            id,
            gate: goal.step_name(),
            since: goal.get("gate_since"),
            sender,
        };
        self.conditions_answered(queue.clone(), stop, &[])?;
        Ok(())
    }

    /// Run the conditions one after the other, until one does not agree. If pefleet is told to end meanwhile, a
    /// person hears of the gate at once, because nobody knows when the next pefleet starts.
    pub(crate) fn run_conditions(&self, queue: Queue, id: &str, names: &[String]) -> Chain<Queue> {
        let goal = goal_in(&queue, id)?;
        let stop = Stop {
            id,
            gate: goal.step_name(),
            since: goal.get("gate_since"),
            sender: process::id(),
        };
        let mut answers = Vec::new();
        for name in names {
            let answer = self.need_own_home().and_then(|()| {
                let job = extension::prepare(&self.settings, goal, name, None);
                self.wait_for(&job)
            });
            let (answer, message) = match answer {
                Err(Halt::Stopped) => {
                    self.conditions_answered(queue.clone(), stop, &[])?;
                    return Err(Halt::Stopped);
                }
                answer => answer?,
            };
            answers.push(CheckResult {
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
        self.conditions_answered(queue.clone(), stop, &answers)
    }

    /// Without any answers, the gate is up to a person. With them, this looks at the work after the conditions, because
    /// they can take long, and somebody may work on the branch meanwhile.
    fn conditions_answered(
        &self,
        queue: Queue,
        stop: Stop,
        answers: &[CheckResult],
    ) -> Chain<Queue> {
        let looked_at = queue.clone();
        let goal = looked_at.goal(stop.id).filter(|_| !answers.is_empty());
        let look = || Work {
            commit: goal.map_or_else(String::new, |goal| facts::branch_tip(&self.settings, goal)),
            head: goal.map_or_else(String::new, |goal| facts::head(&self.settings, goal)),
            uncommitted: goal.and_then(|goal| facts::changes(&self.settings, goal)),
        };
        self.answer(queue, stop.id, &|known| {
            let work = known.work(look);
            Event::ConditionsAnswered {
                goal: stop.id.into(),
                gate: stop.gate.clone(),
                since: stop.since.clone(),
                sender: stop.sender,
                answers: answers.to_vec(),
                commit: work.commit,
                head: work.head,
                uncommitted: work.uncommitted,
            }
        })
    }
}
