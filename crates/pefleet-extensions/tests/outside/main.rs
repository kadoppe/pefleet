//! The extensions that come with pefleet, started as pefleet starts them, with stand-ins for GitHub and for pefleet
//! itself. What pefleet does with their answers is tested in `crates/pefleet`.

mod ask_again;
mod changes;
mod ci;
mod comments;
mod conflicts;
mod covers;
mod crit;
#[path = "../../../../tests/extension_headings.rs"]
mod extension_headings;
mod follow;
mod form;
mod gate;
mod land;
mod linear;
mod merge;
mod open_comments;
mod pr;
mod private_history;
mod release_receipt;
mod review;
mod scene;
mod screenshots;
mod split;
mod start;
mod suite;
mod tracker;
mod trunk;
mod tuicr;
mod unpushed;

#[test]
fn the_shipped_extensions_say_what_they_are() {
    extension_headings::check(&scene::root(), "extensions").unwrap_or_else(|why| panic!("{why}"));
}
