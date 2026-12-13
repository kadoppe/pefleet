//! Everything around the kernel. The kernel decides, the drivers act, and [`chain`] is between them.

mod adopt;
mod author;
pub mod chain;
pub mod checks;
pub mod commands;
pub mod doctor;
pub mod drivers;
pub mod engine;
pub mod extension;
pub mod facts;
pub mod files;
mod launch;
mod list;
mod orchestrate;
mod place;
pub mod preview;
mod queue_check;
pub mod request;
pub mod rounds;
mod scratch;
pub mod settings;
mod setup;
pub mod stop;
pub mod store;
mod times;
mod verdicts;
mod wait;
