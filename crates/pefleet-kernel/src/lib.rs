//! The kernel of pefleet: decides what happens to a queue of goals.
//!
//! [`decide`] takes the queue and one event, and returns the new queue and the things to do, or the reason
//! for a refusal. Nothing in this crate reads a file, a clock, the environment or a random number.
//!
//! `spec/` at the top of the repository describes the rules as data, and `tests/spec.rs` runs that.

#![forbid(unsafe_code)]
// Not in the tests, where a panic is the right end. `expect` is fine, because it says what was expected.
#![cfg_attr(not(test), warn(clippy::unwrap_used))]

pub mod card_times;
pub mod cards;
pub mod compare;
pub mod config;
mod decide;
pub mod disk;
pub mod effect;
pub mod event;
pub mod follow;
pub mod for_person;
pub mod insights;
pub mod issues;
pub mod json;
pub mod limit;
mod line;
pub mod monitor;
pub mod past;
pub mod pipelines;
pub mod problems;
pub mod queue;
pub mod review;
pub mod rules;
pub mod sleeps;
pub mod status;
pub mod talks;
pub mod text;
pub mod themes;
pub mod tidying;
pub mod times;
pub mod usage;
pub mod waits;

pub use config::Config;
pub use decide::decide;
pub use effect::{Decision, Effect, Kind, Need, Refusal, What};
pub use event::{
    Answer, By, Event, Fact, Facts, Origin, Over, Record, Said, Screen, Spot, Transcript, Worker,
};
pub use for_person::{AtGate, ForPerson, ForWhat, OnErrand};
pub use queue::{Check, Duty, Goal, Queue, Reading, Stamp, Step};
pub use rules::Opening;
pub use status::{CheckRun, Conditions, Phase, Status, Time};
