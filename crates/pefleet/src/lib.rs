//! pefleet in Rust: everything around the kernel. The kernel decides, the drivers act, and [`chain`] is
//! between them. `pefleet.sh` is still the version that people use.

mod adopt;
pub mod chain;
pub mod commands;
pub mod drivers;
pub mod engine;
pub mod extension;
pub mod facts;
pub mod files;
mod launch;
mod list;
pub mod request;
pub mod rounds;
pub mod settings;
mod setup;
pub mod stop;
pub mod store;
mod verdicts;
