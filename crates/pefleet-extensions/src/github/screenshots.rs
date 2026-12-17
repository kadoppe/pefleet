//! Check: a pull request of the goal shows a picture if the goal changes certain files.

use std::ffi::OsStr;

use serde::Deserialize;

use super::gh;
use crate::answer::{Answer, End};
use crate::git::{self, Git};
use crate::grep::{self, Want};
use crate::state;
use crate::world::{Setting, World};

const PATHS: &str = "PEFLEET_SCREENSHOT_PATHS";
const IGNORE: &str = "PEFLEET_SCREENSHOT_IGNORE";
pub const SETTINGS: &[Setting] = &[(PATHS, ""), (IGNORE, "")];

/// This is where GitHub puts pictures that are uploaded into a description.
const PICTURE: &str = "github.com/user-attachments/assets/";

#[derive(Deserialize)]
struct Description {
    body: String,
}

pub fn run(world: &World) -> Result<Answer, End> {
    let paths = world.setting(PATHS);
    if paths.is_empty() {
        return Ok(Answer::Fine);
    }
    let Some(mut range) = world.start() else {
        return Err(End::Broken("the goal has no base commit".into()));
    };
    let Some(pulls) = state::pull_requests(world)? else {
        let file = state::prs(world)?;
        let why = format!("there is no {} (run github/pr first)", file.display());
        return Err(End::Broken(why));
    };

    range.push("...");
    range.push(git::local(OsStr::new(&world.branch()?)));
    // Without this setting, git puts names with other than ASCII letters in quotes.
    let names = ["-c", "core.quotePath=false", "diff", "--name-only"].map(OsStr::new);
    let files = Git::plain().read(&[&names[..], &[&range, OsStr::new("--")]].concat())?;
    let mut files = grep::lines_of_text(Want::Fitting, &paths, &files)?;
    let ignore = world.setting(IGNORE);
    if !ignore.is_empty() {
        files = grep::lines_of_text(Want::Others, &ignore, &files)?;
    }
    if files.is_empty() {
        return Ok(Answer::Fine);
    }

    for pull in &pulls {
        let view = ["pr", "view", &pull.url, "--json", "body"];
        let about: Description = gh::one(&gh::call(world, &view)?, &pull.url)?;
        if about.body.contains(PICTURE) {
            return Ok(Answer::Fine);
        }
    }
    let files = String::from_utf8_lossy(&files);
    let files: Vec<&str> = files.lines().take(10).collect();
    Ok(Answer::Fix(format!(
        "These files change what people see, but no pull request of this goal has a screenshot in its description:
{}
Take screenshots of the running application and upload them into the description.",
        files.join("\n")
    )))
}
