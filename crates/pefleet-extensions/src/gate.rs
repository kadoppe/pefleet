//! The conditions for gates: each agrees with a change, or leaves the gate to a person.
//!
//! Nobody reads what passes here. So every end but the last one of a function says no, and whatever cannot be found out is
//! an error and no yes.

use std::os::unix::ffi::OsStrExt;

use crate::answer::{Answer, End};
use crate::changes::{self, Change, PROTECTED, about_path};
use crate::grep::{self, Want};
use crate::world::{Setting, World};

const DOCS: &str = "PEFLEET_GATE_DOCS";
const LINES: &str = "PEFLEET_GATE_LINES";
pub const SETTINGS_OF_DOCS: &[Setting] = &[(DOCS, r"\.(md|markdown|rst|adoc)$"), PROTECTED];
pub const SETTINGS_OF_SMALL: &[Setting] = &[PROTECTED, (LINES, "50")];

/// How many characters an added line may have. A longer one is small only for those who count lines.
const LONGEST: usize = 500;

/// `gate/docs`: the goal changes nothing but documents, and none that is protected. It cannot know whether one is right.
pub fn docs(world: &World) -> Result<Answer, End> {
    let documents = world.setting(DOCS);
    // grep would take each line for an expression of its own, and an empty one fits everything.
    if documents.as_bytes().contains(&b'\n') {
        return Err(End::Broken(format!("{DOCS} has more than one line")));
    }
    let changes = some_changes(world)?;
    let paths = changes::paths(&changes);
    let others = grep::lines(Want::Others, &[&documents], &paths)?;
    if let Some(other) = first(&others) {
        return Err(about_path("", other, " is no document"));
    }
    if let Some(program) = changes.iter().find(|one| one.is_program) {
        return Err(about_path("", &program.path, " can be run as a program"));
    }
    nothing_protected(world, &paths)?;
    Ok(Answer::Says(sum(&changes, "document").1.into()))
}

/// `gate/small`: the goal changes few lines, and no file that is protected. Small is not harmless: one line can switch off a
/// login.
pub fn small(world: &World) -> Result<Answer, End> {
    // Nobody else knows where a project keeps its login, its migrations or its dependencies.
    if world.setting(PROTECTED.0).is_empty() {
        let name = PROTECTED.0;
        let why = format!("{name} has to name the paths that a person has to see");
        return Err(End::Broken(why));
    }
    let setting = world.setting(LINES);
    let allowed = setting.display();
    let Some(most) = number(setting.as_bytes()) else {
        return Err(End::Broken(format!("{LINES} is not a number: {allowed}")));
    };
    let changes = some_changes(world)?;
    nothing_protected(world, &changes::paths(&changes))?;
    if let Some(long) = changes.iter().find(|one| one.longest > LONGEST) {
        let why = format!(" has a new line of more than {LONGEST} characters");
        return Err(about_path("", &long.path, &why));
    }
    let (lines, size) = sum(&changes, "file");
    if lines > most {
        let why = format!("{size}, and {allowed} are allowed");
        return Err(End::Person(why.into()));
    }
    Ok(Answer::Says(size.into()))
}

fn some_changes(world: &World) -> Result<Vec<Change>, End> {
    let changes = changes::of(world)?;
    if changes.is_empty() {
        return Err(End::Person("there is no change".into()));
    }
    Ok(changes)
}

fn nothing_protected(world: &World, paths: &[u8]) -> Result<(), End> {
    let protected = changes::protected_in(world, paths)?;
    match first(&protected) {
        Some(path) => Err(about_path("", path, " is protected")),
        None => Ok(()),
    }
}

/// The first of the lines, if there is any
fn first(lines: &[u8]) -> Option<&[u8]> {
    let line = lines.split(|byte| *byte == b'\n').next();
    line.filter(|_| !lines.is_empty())
}

/// How many lines the changes have, and that in words
fn sum(changes: &[Change], what: &str) -> (u64, String) {
    let lines = changes.iter().map(|one| one.added + one.deleted).sum();
    let many = |count, what| format!("{count} {what}{}", if count == 1 { "" } else { "s" });
    let files = many(changes.len() as u64, what);
    (lines, format!("{} in {files}", many(lines, "line")))
}

/// A number of at most nine digits. `parse` alone would also take one with a sign.
fn number(text: &[u8]) -> Option<u64> {
    let is_number = (1..=9).contains(&text.len()) && text.iter().all(u8::is_ascii_digit);
    let text = std::str::from_utf8(text).ok().filter(|_| is_number)?;
    text.parse().ok()
}
