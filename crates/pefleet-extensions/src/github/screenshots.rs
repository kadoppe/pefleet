//! Check: a pull request of the goal shows a picture if the goal changes certain files.

use std::ffi::{OsStr, OsString};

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
    let Some(start) = world.start() else {
        return Err(End::Broken("the goal has no base commit".into()));
    };
    let Some(pulls) = state::pull_requests(world)? else {
        let file = state::prs(world)?;
        let why = format!("there is no {} (run github/pr first)", file.display());
        return Err(End::Broken(why));
    };

    let branch = git::local(OsStr::new(&world.branch()?));
    let mut range = OsString::from(fork(world, &start.to_string_lossy(), &branch)?);
    range.push("...");
    range.push(branch);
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
    Ok(Answer::Fix(format!(
        "These files change what people see, but no pull request of this goal has a screenshot in its description:
{}
Take screenshots of the running application and upload them into the description.",
        files_to_show(&files)
    )))
}

fn files_to_show(files: &str) -> String {
    files.lines().take(10).collect::<Vec<_>>().join("\n")
}

/// Where the branch has left the branch that it is meant for, as its pull requests show it, so that what a merge of that
/// branch brings does not count. The local one and that of `origin` count, and the one that leaves the fewest commits wins.
/// Neither counts if it has no history in common with the goal or comes before its start, as for a goal on top of another.
/// A missing ref is skipped too, so git's failures only count where the goal started.
fn fork(world: &World, start: &str, branch: &OsStr) -> Result<String, End> {
    let git = Git::plain();
    let mut from = start.to_string();
    let Some(target) = world.target() else {
        return Ok(from);
    };
    let mut there = OsString::from("refs/remotes/origin/");
    there.push(&target);
    let mut fewest = None;
    for trunk in [git::local(&target), there] {
        let said = git.ask(&[OsStr::new("merge-base"), &trunk, branch])?;
        let fork = git::line(&said.out);
        if !said.succeeded() || !git.is_ancestor(start, &fork)? {
            continue;
        }
        let mut range = OsString::from(&fork);
        range.push("..");
        range.push(branch);
        let count =
            git::line(&git.read(&[OsStr::new("rev-list"), OsStr::new("--count"), &range])?);
        let count: u64 = count
            .parse()
            .map_err(|_| End::Broken(format!("git counts {count:?} commits")))?;
        if fewest.is_none_or(|fewest| count < fewest) {
            (fewest, from) = (Some(count), fork);
        }
    }
    Ok(from)
}

#[test]
fn github_screenshots_names_at_most_ten_files() {
    let first_ten = "ui/z\nui/a\nui/b\nui/c\nui/d\nui/e\nui/f\nui/g\nui/h\nui/i";
    let files = format!("{first_ten}\nui/j\nui/k\n");
    assert_eq!(files_to_show(&files), first_ten);
    assert_eq!(files_to_show("ui/z\nui/a\n"), "ui/z\nui/a");
}
