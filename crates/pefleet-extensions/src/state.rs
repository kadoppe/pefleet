//! The files in the state directory of a goal, as requests and extensions know them.

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::answer::End;
use crate::json::{self, Object};
use crate::world::World;

/// An entry of `prs.json`, as far as anybody here reads it: a pull request of the goal when `github/pr` has looked. They are
/// in the order in which they are stacked, the lowest first.
///
/// An older version can have written the file, and an older one or somebody's own extension can read it.
#[derive(Debug, Deserialize, PartialEq)]
pub struct PullRequest {
    pub url: String,
    pub branch: String,
    pub state: String,
    /// The commit that the branch had here
    #[serde(default, rename = "headRefOid", deserialize_with = "word")]
    pub commit: Option<String>,
}

/// The same entry with everything that `github/pr` writes into it
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewPullRequest {
    pub branch: String,
    pub url: String,
    pub state: String,
    pub is_draft: bool,
    /// The commit that the branch has here, also if GitHub has merged a later one
    pub head_ref_oid: String,
    pub base_ref_name: String,
}

/// The pull requests of the goal. `None` if `github/pr` has not written any file yet.
pub fn pull_requests(world: &World) -> Result<Option<Vec<Object<PullRequest>>>, End> {
    let path = prs(world)?;
    if !path.exists() {
        return Ok(None);
    }
    let found = fs::read(&path)
        .ok()
        .and_then(|text| serde_json::from_slice(&text).ok());
    let wrong = || End::Broken(format!("{} is not what github/pr writes", path.display()));
    found.map(Some).ok_or_else(wrong)
}

/// The pull requests that `github/pr` has found the last time. It is about to write the file again, so an empty one is none.
pub fn last_pull_requests(world: &World) -> Result<Vec<Object<PullRequest>>, End> {
    let text = fs::read(prs(world)?);
    if text.is_ok_and(|text| text.trim_ascii().is_empty()) {
        return Ok(vec![]);
    }
    Ok(pull_requests(world)?.unwrap_or_default())
}

/// Write `prs.json` as a whole, since somebody can read it at any time.
pub fn write_pull_requests(world: &World, found: &[NewPullRequest]) -> Result<(), End> {
    let path = prs(world)?;
    let new = path.with_extension("json.tmp");
    let write = || {
        fs::write(&new, serde_json::to_string(found)? + "\n")?;
        fs::rename(&new, &path)
    };
    write().map_err(|error| End::Broken(format!("cannot write {}: {error}", path.display())))
}

/// Where `prs.json` is
pub fn prs(world: &World) -> Result<PathBuf, End> {
    Ok(world.state()?.join("prs.json"))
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
    #[serde(default)]
    pub base: Base,
    /// Why this one can be released without those after it
    #[serde(default, deserialize_with = "word")]
    pub releasable_why: Option<String>,
}

/// What a segment says about its base
#[derive(Debug, Default, Deserialize, PartialEq)]
#[serde(from = "Value")]
pub enum Base {
    /// Nothing, `null` or an empty text
    #[default]
    Missing,
    Branch(String),
    /// Something else than a text, so nobody can compare it with a branch
    Wrong,
}

impl From<Value> for Base {
    fn from(value: Value) -> Self {
        match value {
            Value::Null => Base::Missing,
            Value::String(text) if text.is_empty() => Base::Missing,
            Value::String(text) => Base::Branch(text),
            _ => Base::Wrong,
        }
    }
}

impl Base {
    pub fn branch(&self) -> Option<&str> {
        match self {
            Base::Branch(name) => Some(name),
            Base::Missing | Base::Wrong => None,
        }
    }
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

/// Does this file in the directory of the goal, such as `before-merge.md`, say anything? One that is not there says nothing.
pub fn says_something(world: &World, name: &str) -> Result<bool, End> {
    let path = world.state()?.join(name);
    if !path.exists() {
        return Ok(false);
    }
    let cannot = |_| End::Broken(format!("cannot read {name} in the directory of the goal"));
    let text = fs::read(&path).map_err(cannot)?;
    Ok(text.iter().any(|byte| !b" \t\n\x0b\x0c\r".contains(byte)))
}

impl Split {
    /// What the last segment names as its branch, as jq gives it for `.segments[-1].branch`: `null` for nothing. `None` if the
    /// file is not there, or has nothing but blanks.
    pub fn last_branch(&self) -> Result<Option<String>, End> {
        if !self.0.exists() {
            return Ok(None);
        }
        let wrong = || End::Broken(format!("{} is not as expected", self.path()));
        let text = fs::read(&self.0).map_err(|_| wrong())?;
        if text.trim_ascii().is_empty() {
            return Ok(None);
        }
        let file = json::lossy(&text).ok_or_else(wrong)?;
        let last = match &file {
            Value::Null => &Value::Null,
            Value::Object(file) => match file.get("segments").unwrap_or(&Value::Null) {
                Value::Null => &Value::Null,
                Value::Array(segments) => match segments.last().unwrap_or(&Value::Null) {
                    Value::Null => &Value::Null,
                    Value::Object(segment) => segment.get("branch").unwrap_or(&Value::Null),
                    _ => return Err(wrong()),
                },
                _ => return Err(wrong()),
            },
            _ => return Err(wrong()),
        };
        let raw = match last {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        Ok(Some(raw.trim_end_matches('\n').to_string()))
    }
}

/// A text that is not empty, or else `None`
fn word<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::String(text) if !text.is_empty() => Some(text),
        _ => None,
    })
}
