//! Which gates a person opens only after a look at the work, what they look at there, and whether a finished review in
//! their own tool has shown it to them. pefleet knows no such tool by name: a review has a tool and a commit.

use crate::config::Config;
use crate::event::{By, Origin, Stop};
use crate::json::{get, items};
use crate::queue::{Goal, Step};
use crate::status::Status;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The key of a gate that only a finished review opens
pub(crate) const NEEDS_REVIEW: &str = "needs_review";

/// What a person has to look at before they open a gate
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// The files that the last work step had to write, such as a design
    Files,
    /// What the branch has, or else the files
    Change,
    /// Only what the branch has. A parked step owes no files.
    Commits,
}

impl Goal {
    /// `None` if the goal is neither at a gate nor parked, or at a gate that needs no look at the work. A parked goal may have
    /// finished its work, and whoever accepts it can look at that first.
    pub fn wants_look(&self) -> Option<Look> {
        match self.status() {
            Status::Gate { .. } => {}
            Status::Park { .. } => return self.cur_step().map(|_| Look::Commits),
            _ => return None,
        }
        if self.cur_step()?.flag(NEEDS_REVIEW) {
            return Some(Look::Change);
        }
        // Whoever wrote the gate has said that a minute is enough.
        if self.needs_quick_decision() {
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
            let needs_none = *gate.get(NEEDS_REVIEW) == false;
            !gate.is_only_if_asked() && !gate.flag("quick_decision") && !by_itself && !needs_none
        };
        (!gates.into_iter().any(has_seen)).then_some(Look::Change)
    }

    /// Is the goal at a gate that only a finished review opens? The gate can say it either way. Where it says nothing, the
    /// setting counts, but only for gates at which a person has to look at a change.
    pub fn needs_review(&self, config: &Config) -> bool {
        let Some(gate) = self.cur_step().filter(Step::is_gate) else {
            return false;
        };
        if !matches!(self.status(), Status::Gate { .. }) {
            return false;
        }
        match gate.get(NEEDS_REVIEW) {
            Value::Bool(needs) => *needs,
            _ => config.needs_review && self.wants_look() == Some(Look::Change),
        }
    }

    /// The work step to which a no sends the goal back: the last one before where it is, as `reject` without `--to` does. A
    /// goal that is parked in its first work step has only that one, which has made what was reviewed.
    pub fn sent_back_to(&self) -> Option<usize> {
        let before = self.agent_idxs_before(self.step_idx()).pop();
        let is_parked = matches!(self.status(), Status::Park { .. });
        let own = self.cur_step().filter(|step| is_parked && step.is_work());
        before.or(own.map(|_| self.step_idx()))
    }

    /// Why the reviews do not open the gate yet, if it needs one. `tip` is where the branch is.
    pub fn review_missing(&self, config: &Config, reviews: &Reviews, tip: &str) -> Option<Missing> {
        let is_missing = self.needs_review(config) && !self.is_merged(config, tip);
        is_missing.then(|| reviews.judge(self.id(), tip).err())?
    }

    /// What opens the gate without a look at the reviews, so that nobody has to ask git for them
    pub(crate) fn passes_unseen(
        &self,
        config: &Config,
        by: &Origin,
        stop: Option<&Stop>,
        tip: &str,
    ) -> Option<Pass> {
        if !self.needs_review(config) || self.is_merged(config, tip) {
            return Some(Pass::Free);
        }
        // A verdict of another program is the review itself. Whether its commit is the one of now is known already.
        let commit = stop.and_then(|stop| stop.commit.clone())?;
        let is_review = is_foreign(by) && by.is_named();
        is_review.then(|| Pass::Reviewed {
            tool: by.source.clone(),
            commit,
        })
    }

    /// Has the follower said that the work at this commit is merged? Whoever has merged it has decided about it.
    fn is_merged(&self, config: &Config, tip: &str) -> bool {
        let is_over = |record: &&Value| {
            get(record, "next") == "over" && !tip.is_empty() && get(record, "commit") == tip
        };
        config.follows && self.next_move_record().filter(is_over).is_some()
    }
}

/// What somebody has found out about the reviews of a goal at its present stop. Nothing is judged here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reviews {
    pub change: Change,
    /// Has the person a tool to open a review in?
    #[serde(default)]
    pub has_tool: bool,
    /// The last finished review of the whole change
    #[serde(default)]
    pub whole: Option<Finished>,
    /// Those of a goal that was split, as far as somebody has looked for them
    #[serde(default)]
    pub parts: Vec<Part>,
    /// Is everything that is on the branch of the goal in the parts too?
    #[serde(default)]
    pub parts_show_all: bool,
}

/// Is there something to review?
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Some,
    /// Yes, but nobody knows what to compare it with.
    NoBase,
    Nothing,
    /// git does not answer.
    Silent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Finished {
    pub tool: String,
    /// The commit that was looked at
    pub commit: String,
    /// Has the person written something that nobody has dealt with?
    #[serde(default)]
    pub comments: bool,
    /// What it was compared with, if that is not the usual commit
    #[serde(default)]
    pub base: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub name: String,
    /// Where its branch is
    pub commit: String,
    /// The last finished review of it
    #[serde(default)]
    pub review: Option<Finished>,
}

/// Why a gate that needs a review stays closed
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Missing {
    pub state: State,
    /// Why, and what to do, for a person
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Nobody has finished one.
    Open,
    /// The work has changed since.
    Again,
    /// It has comments that nobody has dealt with.
    Comments,
    Silent,
}

/// Is it the verdict of another program?
fn is_foreign(by: &Origin) -> bool {
    matches!(by.kind(), By::Verdict(_)) && !by.is_inbox()
}

/// What opens a gate, as far as reviews are concerned
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Pass {
    /// Nothing needs a review here.
    Free,
    Reviewed {
        tool: String,
        commit: String,
    },
    /// A person has said that it goes on without one.
    Without,
}

impl Pass {
    /// What the record of the approval says about it
    pub fn record(&self) -> Value {
        match self {
            Pass::Free => Value::Null,
            Pass::Reviewed { tool, commit } => {
                json!({"reviewed": {"tool": tool, "commit": commit}})
            }
            Pass::Without => json!({"without_review": true}),
        }
    }
}

/// A commit as a person reads it
pub(crate) fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

impl Part {
    fn comments(&self) -> bool {
        let of_now = self.review.as_ref().filter(|it| it.commit == self.commit);
        of_now.is_some_and(|review| review.comments)
    }
    fn is_clean(&self) -> bool {
        let of_now = self.review.as_ref().filter(|it| it.commit == self.commit);
        of_now.is_some_and(|review| !review.comments)
    }
}

impl Reviews {
    fn judge(&self, id: &str, tip: &str) -> Result<Pass, Missing> {
        match self.change {
            Change::Nothing => return Ok(Pass::Free),
            Change::Silent => {
                return Err(Missing {
                    state: State::Silent,
                    text: format!(
                        "{id} needs a finished review, and git does not say what there is to review. Try again"
                    ),
                });
            }
            Change::Some | Change::NoBase => {}
        }
        let whole = self.whole.as_ref();
        let commented = self.parts.iter().find(|part| part.comments());
        let of_now = whole.filter(|review| review.commit == tip && !tip.is_empty());
        let reviewed = |tool: &str| Pass::Reviewed {
            tool: tool.into(),
            commit: tip.into(),
        };
        if let Some(review) = of_now.filter(|it| !it.comments && commented.is_none()) {
            return Ok(reviewed(&review.tool));
        }
        let has_whole_comments = of_now.is_some_and(|review| review.comments);
        let are_clean = !self.parts.is_empty() && self.parts.iter().all(Part::is_clean);
        if !has_whole_comments
            && are_clean
            && self.parts_show_all
            && let Some(review) = self.parts.first().and_then(|part| part.review.as_ref())
        {
            return Ok(reviewed(&review.tool));
        }
        let open = |option: &str| {
            let tool = match self.has_tool {
                true => "",
                false => ", once PEFLEET_REVIEW_TOOL names a review tool",
            };
            format!("with review {id}{option}{tool}")
        };
        // The one with the comments has to be opened again, and not another one.
        let commented = match (of_now.filter(|_| has_whole_comments), commented) {
            (Some(review), _) => {
                let base = review.base.as_deref().map(short);
                let option = base.map(|base| format!(" --base {base}"));
                Some((&review.tool, option.unwrap_or_default()))
            }
            (None, Some(part)) => {
                let review = part.review.as_ref();
                review.map(|review| (&review.tool, format!(" --part {}", part.name)))
            }
            (None, None) => None,
        };
        let whole_now = open(match self.change {
            Change::NoBase => " --base REF",
            _ => "",
        });
        let (state, why) = if let Some((tool, option)) = commented {
            let why = format!(
                "the review in {tool} has comments that nobody has dealt with. Send them back with n in inbox, or open it again {}",
                open(&option)
            );
            (State::Comments, why)
        } else if are_clean {
            let why = format!(
                "those of its parts do not show everything that is on its branch at {}. Open the whole {whole_now}",
                short(tip)
            );
            (State::Again, why)
        } else if self.parts.iter().any(Part::is_clean) {
            let left = self.parts.iter().filter(|part| !part.is_clean());
            let left: Vec<&str> = left.map(|part| part.name.as_str()).collect();
            let why = format!(
                "these parts have none: {}. Open each {}, or the whole {whole_now}",
                left.join(", "),
                open(" --part NAME")
            );
            (State::Open, why)
        } else if let Some(review) = whole.filter(|_| of_now.is_none()) {
            let why = format!(
                "the review in {} was of {}, and the branch is at {}, so it has to be looked at again. Open it {whole_now}",
                review.tool,
                short(&review.commit),
                short(tip)
            );
            (State::Again, why)
        } else {
            let why = format!(
                "nobody has finished one of {}. Open it {whole_now}",
                short(tip)
            );
            (State::Open, why)
        };
        // Without the name of the program, because only the caller knows how a command reaches this queue.
        Err(Missing {
            state,
            text: format!(
                "{id} needs a finished review: {why}. To approve without one, use approve {id} --without-review"
            ),
        })
    }

    /// May this approval open the gate? Fails with the reason and what to do.
    pub(crate) fn allow(
        &self,
        id: &str,
        by: &Origin,
        tip: &str,
        without: bool,
    ) -> Result<Pass, Missing> {
        let is_foreign = is_foreign(by);
        match self.judge(id, tip) {
            Err(_) if without && by.kind() == By::Person => Ok(Pass::Without),
            Err(missing) if is_foreign && missing.state != State::Silent => Err(Missing {
                text: format!(
                    "the gate needs a finished review, and the verdict does not name both its source and the commit that was reviewed. {}",
                    missing.text
                ),
                ..missing
            }),
            judged => judged,
        }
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
    fn a_parked_goal_offers_its_commits_and_goes_back_to_the_step_before() {
        let parked = |step: usize| {
            let steps = json!([{"name": "design", "prompt": "D"}, {"name": "impl", "prompt": "I"}]);
            let queue = json!({"goals": [{"id": "a", "status": "park", "parked_at": 5, "step": step, "steps": steps}]});
            Queue::from_json(queue).unwrap()
        };
        let queue = parked(1);
        let goal = queue.goal("a").unwrap();
        assert_eq!(goal.wants_look(), Some(Look::Commits));
        assert_eq!(goal.sent_back_to(), Some(0));
        // Nothing comes before the first step but itself.
        assert_eq!(parked(0).goal("a").unwrap().sent_back_to(), Some(0));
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
        let unseen = json!({"name": "look", "type": "gate", "needs_review": false});
        assert_eq!(at_last(&[work(), unseen, gate("")]), Some(Look::Change));
        for other in ["quick_decision", "only_if_asked", "approve_if"] {
            assert_eq!(
                at_last(&[work(), gate(other), gate("")]),
                Some(Look::Change),
                "{other}"
            );
        }
    }
}
