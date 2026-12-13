//! pefleet in Rust, as far as it exists: the drivers, the queue on disk, the commands that need no
//! worker, the requests and the extensions. The rounds are missing, so `pefleet.sh` is still the
//! version to use.

pub mod commands;
pub mod drivers;
pub mod engine;
pub mod extension;
pub mod files;
mod list;
pub mod request;
pub mod settings;
pub mod store;
mod worker;
