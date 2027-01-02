//! pefleet as a person sees it: its commands, its files and its processes, with stand-ins for the terminals and the
//! workers. `scene.rs` has what a test can do. "Writing a test from outside" in CONTRIBUTING.md says what belongs
//! here, and which tests run on every terminal.

#[path = "../common/mod.rs"]
mod common;
mod scene;
mod space;

mod adopt;
mod agents;
mod ask_again;
mod card_errands;
mod change;
mod comments;
mod compare_tokens;
mod daemon;
mod daily;
mod errands;
mod extensions;
mod follow;
mod gates;
mod goals;
mod guide;
mod inbox;
mod insights;
mod issues;
mod judge;
mod landing;
mod limits;
mod mentions;
mod orca;
mod orchestrate;
mod pilot;
mod pipelines;
mod policy;
mod promised;
mod questions;
mod real_run;
mod recap;
mod retro;
mod review_tools;
mod reviews;
mod sent;
mod state_stream;
mod trials;
mod update;
mod wait;
mod worktrees;
