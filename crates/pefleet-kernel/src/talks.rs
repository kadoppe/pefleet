//! What the worker of a goal was asked at a gate, and what it has answered. Like a card, this is for the person and kept
//! outside of the queue, because nothing is decided by it.

use serde::{Deserialize, Serialize};

use crate::cards::Stop;
use crate::json::Map;
use crate::queue::Goal;
use crate::status::Time;

/// The questions at one stop of a goal, with the answers
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Talk {
    /// Always true. It tells the file from a card.
    pub talk: bool,
    pub goal: String,
    /// The directory with the state of its queue
    pub home: String,
    pub stop: Stop,
    /// The oldest first
    pub said: Vec<Said>,
    /// What a later version has added
    #[serde(flatten)]
    pub rest: Map,
}

/// One question and the answer of the worker
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Said {
    /// The key of the errand for it. Two questions can have the same words.
    pub errand: String,
    pub question: String,
    pub asked_at: Time,
    pub answer: String,
    pub answered_at: Time,
    /// Where the branch was then, if somebody knows
    pub commit: Option<String>,
    /// The session of the agent that has answered
    pub by: Option<String>,
    #[serde(flatten)]
    pub rest: Map,
}

impl Talk {
    /// One without any answers. `None` if the goal is not at a gate.
    pub fn at(goal: &Goal, home: String) -> Option<Talk> {
        let stop = Stop::of(goal).filter(|stop| stop.gate.is_some())?;
        Some(Talk {
            talk: true,
            goal: goal.id().into(),
            home,
            stop,
            said: Vec::new(),
            rest: Map::new(),
        })
    }

    /// Is the goal still at the stop that this is about?
    pub fn holds_for(&self, goal: &Goal) -> bool {
        self.goal == goal.id() && Stop::of(goal).as_ref() == Some(&self.stop)
    }

    /// What was said on the errand with this key
    pub fn answer_to(&self, errand: &str) -> Option<&Said> {
        self.said.iter().find(|said| said.errand == errand)
    }

    /// Add an answer, or put it in the place of an earlier one to the same question.
    pub fn put(&mut self, new: Said) {
        match self.said.iter_mut().find(|said| said.errand == new.errand) {
            Some(said) => *said = new,
            None => self.said.push(new),
        }
    }
}
