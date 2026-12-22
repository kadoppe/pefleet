//! Offline comparison for the two tasks in docs/REPORTS.md.
mod accounting;

use std::io::{self, Read};
use std::path::PathBuf;

fn main() -> Result<(), String> {
    let paths: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [projects, dir] = paths.as_slice() else {
        return Err("usage: compare_tokens PROJECTS DIRECTOR_DIR < times.jsonl".into());
    };
    if !projects.is_absolute() || !dir.is_absolute() {
        return Err("use absolute paths".into());
    }
    let mut report = String::new();
    io::stdin()
        .read_to_string(&mut report)
        .map_err(|e| e.to_string())?;
    println!("{}", accounting::compare(&report, projects, dir));
    Ok(())
}
