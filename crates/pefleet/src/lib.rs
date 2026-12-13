//! Everything around the kernel. The kernel decides, the drivers act, and [`chain`] is between them.

mod adopt;
pub mod chain;
pub mod checks;
pub mod commands;
pub mod daemon;
pub mod doctor;
pub mod drivers;
pub mod engine;
pub mod extension;
pub mod facts;
pub mod files;
pub mod flock;
mod launch;
mod list;
mod orchestrate;
mod own;
mod place;
mod queue_check;
pub mod request;
pub mod rounds;
pub mod settings;
mod setup;
pub mod stop;
pub mod store;
mod times;
mod verdicts;
mod wait;
