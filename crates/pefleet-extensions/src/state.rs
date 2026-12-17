//! The files in the state directory of a goal, as requests and extensions know them.

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Deserializer};
use serde_json::Value;

use crate::answer::End;
use crate::json::{self, Object};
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

/// `segments.json`, in which the worker says into which branches it has split the work of the goal
pub struct Split(PathBuf);

/// One of these branches. What is missing, empty or no text is `None`, so that a message can name all of it.
#[derive(Debug, Deserialize, PartialEq)]
pub struct Segment {
    #[serde(default, deserialize_with = "word")]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "word")]
    pub branch: Option<String>,
    /// The branch on which it builds, which is that of an earlier one or any other
    #[serde(default, deserialize_with = "word")]
    pub base: Option<String>,
    /// Why this one can be released without those after it
    #[serde(default, deserialize_with = "word")]
    pub releasable_why: Option<String>,
}

#[derive(Deserialize)]
struct Segments {
    segments: Vec<Object<Segment>>,
}

impl Split {
    pub fn of(world: &World) -> Result<Self, End> {
        Ok(Split(world.state()?.join("segments.json")))
    }

    /// Was the work split? An empty file counts as none.
    pub fn is_there(&self) -> bool {
        fs::metadata(&self.0).is_ok_and(|about| about.len() > 0)
    }

    /// The path, for a message
    pub fn path(&self) -> String {
        self.0.display().to_string()
    }

    /// The branches in their order, the lowest first. `None` if the file does not have the right form. One with nothing but
    /// blanks names no branch.
    pub fn segments(&self) -> Option<Vec<Object<Segment>>> {
        let text = fs::read(&self.0).ok()?;
        if text.trim_ascii().is_empty() {
            return Some(vec![]);
        }
        let read = serde_json::from_value::<Object<Segments>>(json::read(&text)?);
        Some(read.ok()?.0.segments)
    }
}

/// A text that is not empty, or else `None`
fn word<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::String(text) if !text.is_empty() => Some(text),
        _ => None,
    })
}
