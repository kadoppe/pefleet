//! The files in the state directory of a goal, as requests and extensions know them.

use std::fs;

use serde::Deserialize;

use crate::answer::End;
use crate::json::Object;
use crate::world::World;

/// An entry of `prs.json`, as far as anybody here needs it: a pull request of the goal when `github/pr` has looked. They
/// are in the order in which they are stacked, the lowest first.
#[derive(Debug, Deserialize, PartialEq)]
pub struct PullRequest {
    pub url: String,
    pub branch: String,
    pub state: String,
}

/// The pull requests of the goal. `None` if `github/pr` has not written any file yet.
pub fn pull_requests(world: &World) -> Result<Option<Vec<Object<PullRequest>>>, End> {
    let path = world.state()?.join("prs.json");
    if !path.exists() {
        return Ok(None);
    }
    let found = fs::read(&path)
        .ok()
        .and_then(|text| serde_json::from_slice(&text).ok());
    let wrong = || End::Broken(format!("{} is not what github/pr writes", path.display()));
    found.map(Some).ok_or_else(wrong)
}

/// The path of `segments.json`, if the work of the goal was split
pub fn segments(world: &World) -> Result<Option<String>, End> {
    let path = world.state()?.join("segments.json");
    let has_text = fs::metadata(&path).is_ok_and(|about| about.len() > 0);
    Ok(has_text.then(|| path.display().to_string()))
}
