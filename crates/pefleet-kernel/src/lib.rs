//! The kernel of pefleet: decides what happens to a queue of goals.
//!
//! [`decide`] takes the queue and one event, and returns the new queue and the things to do, or the reason
//! for a refusal. Nothing in this crate reads a file, a clock, the environment or a random number.
//!
//! The rules are those of `pefleet.sh`. Until that is gone, `tests/bash.rs` compares the two.

pub mod config;
mod decide;
pub mod effect;
pub mod event;
pub mod json;
pub mod problems;
pub mod queue;
pub mod rules;
pub mod status;
pub mod text;

pub use config::Config;
pub use decide::decide;
pub use effect::{Decision, Effect, Kind, Need, Refusal, What};
pub use event::{Answer, Event, Fact, Facts, Origin, Record, Screen, Transcript, Worker};
pub use queue::{Duty, Goal, Queue, Stamp, Step};
pub use status::{Status, Time};
