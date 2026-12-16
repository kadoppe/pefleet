//! Which gates a person opens only after a look at the work, and what they look at there.

use crate::json::items;
use crate::queue::{Goal, Step};
use crate::status::Status;

/// What a person has to look at before they open a gate
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// The files that the last work step had to write, such as a design
    Files,
    Change,
}

impl Goal {
    /// `None` if the goal is at no gate, or at one that needs no look at the work
    pub fn wants_look(&self) -> Option<Look> {
        // Whoever wrote the gate has said that a minute is enough.
        if !matches!(self.status(), Status::Gate { .. }) || self.needs_quick_decision() {
            return None;
        }
        if self.cur_step()?.is_only_if_asked() {
            return Some(Look::Files);
        }
        let before = (0..self.step_idx()).rev().map_while(|at| self.step(at));
        let gates = before.take_while(|step| !step.is_work());
        // There, a person has seen this work already. This one asks something else, such as whether it is released.
        let has_seen = |gate: Step| {
            let by_itself = !items(gate.get("approve_if")).is_empty();
            !gate.is_only_if_asked() && !gate.flag("quick_decision") && !by_itself
        };
        (!gates.into_iter().any(has_seen)).then_some(Look::Change)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::Look;
    use crate::Queue;

    /// What the last of these steps offers while the goal waits there
    fn at_last(steps: &[Value]) -> Option<Look> {
        let queue = json!({"goals": [{"id": "a", "status": "gate", "step": steps.len() - 1, "steps": steps}]});
        let queue = Queue::from_json(queue).unwrap();
        queue.goal("a").unwrap().wants_look()
    }

    #[test]
    fn only_a_gate_with_new_work_offers_a_look() {
        let work = || json!({"name": "impl", "prompt": "I"});
        let gate = |more: &str| {
            let mut gate = json!({"name": "look", "type": "gate"});
            match more {
                "" => {}
                "approve_if" => gate[more] = json!(["gate/docs"]),
                _ => gate[more] = true.into(),
            }
            gate
        };
        assert_eq!(at_last(&[work(), gate("")]), Some(Look::Change));
        assert_eq!(at_last(&[work(), gate("quick_decision")]), None);
        assert_eq!(at_last(&[work(), gate("only_if_asked")]), Some(Look::Files));
        // The person has seen this work at the first gate, if somebody had to look there.
        assert_eq!(at_last(&[work(), gate(""), gate("")]), None);
        assert_eq!(
            at_last(&[work(), gate(""), work(), gate("")]),
            Some(Look::Change)
        );
        for other in ["quick_decision", "only_if_asked", "approve_if"] {
            assert_eq!(
                at_last(&[work(), gate(other), gate("")]),
                Some(Look::Change),
                "{other}"
            );
        }
    }
}
