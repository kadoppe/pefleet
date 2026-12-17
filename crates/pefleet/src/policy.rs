//! The policy for new goals in `policy.md`, and the reasons why goals fit it in `fits.jsonl`. Both are in the home and
//! belong to the person. Whether a goal may be added without a reason is up to the commands, because nothing in the
//! queue depends on it.

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;

use pefleet_kernel::Time;
use serde_json::json;

use crate::settings::Settings;

/// The file with the policy. Without it, a goal needs no reason.
pub const POLICY: &str = "policy.md";

/// The reasons that goals were added with, one JSON object a line. Nothing reads it, and nothing shortens it.
pub const LOG: &str = "fits.jsonl";

/// The policy that is in force
pub struct Policy {
    pub path: PathBuf,
    pub text: String,
}

/// The policy, if the file is there. One that is there but cannot be read is an error: the person has switched it on,
/// so the doubt goes against the goal.
pub fn read(settings: &Settings) -> Result<Option<Policy>, String> {
    let path = settings.home.join(POLICY);
    match fs::read(&path) {
        Ok(bytes) => Ok(Some(Policy {
            text: String::from_utf8_lossy(&bytes).into_owned(),
            path,
        })),
        // A link that leads nowhere is there all the same.
        Err(error)
            if error.kind() == ErrorKind::NotFound && fs::symlink_metadata(&path).is_err() =>
        {
            Ok(None)
        }
        Err(error) => Err(format!(
            "cannot read the policy for new goals at {}: {error}",
            path.display()
        )),
    }
}

/// Where the reasons go
pub fn log(settings: &Settings) -> PathBuf {
    settings.home.join(LOG)
}

/// Keep the reason of a goal: add its line with one write, so that those of two processes do not mix. A line that an
/// earlier write left unfinished does not spoil this one, because it begins on a line of its own then. `command` is
/// `add` or `adopt`, and `policy` says whether one was in force.
pub fn keep(
    settings: &Settings,
    goal: &str,
    reason: &str,
    policy: bool,
    command: &str,
    at: Time,
) -> Result<(), String> {
    let line =
        json!({"at": at, "goal": goal, "command": command, "policy": policy, "fits": reason});
    let path = log(settings);
    let add = || {
        let mut options = OpenOptions::new();
        let mut file = options.create(true).read(true).append(true).open(&path)?;
        let mut text = String::new();
        if file.seek(SeekFrom::End(0))? > 0 {
            let mut last = [0];
            file.seek(SeekFrom::End(-1))?;
            file.read_exact(&mut last)?;
            if last != *b"\n" {
                text.push('\n');
            }
        }
        text += &format!("{line}\n");
        file.write_all(text.as_bytes())
    };
    add().map_err(|error| format!("the reason was not written to {}: {error}", path.display()))
}
