//! Everything around the kernel. The kernel decides, the drivers act, and [`chain`] is between them.

mod adopt;
mod allow;
pub mod chain;
pub mod checks;
pub mod commands;
pub mod drivers;
pub mod engine;
pub mod extension;
pub mod facts;
pub mod files;
mod launch;
mod list;
mod orchestrate;
mod place;
mod project;
pub mod request;
pub mod rounds;
pub mod settings;
mod setup;
mod shown;
pub mod stop;
pub mod store;
mod times;
mod verdicts;
mod wait;
