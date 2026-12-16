//! The command `allow`: it shows a person what the project brings for pefleet, asks them, and then takes a copy of it.
//! And what the other commands say and do as long as there is something to allow.
//!
//! What is shown is what will run. So nothing is read from git a second time: the files are read once, by the ID of
//! the version. They are written to a new directory, shown from memory, compared with that directory after the answer,
//! and then only its name changes.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, IsTerminal, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use pefleet_kernel::Time;

use crate::daemon;
use crate::drivers::Obstacle;
use crate::drivers::git::Repo;
use crate::drivers::include;
use crate::drivers::program::Program;
use crate::engine::{Engine, Failure, complain, local_time, now, say};
use crate::files;
use crate::project::{self, Allowed, File, Found, Look, Standing};
use crate::settings::Settings;
use crate::shown::{changes, folded, has_hidden, visible};

mod copy;

use copy::Copy;

type Done = Result<(), Failure>;

fn told<T>(why: impl Into<String>) -> Result<T, Failure> {
    Err(Failure::Told(why.into()))
}

/// What stands for the version if the directory is gone
const NOTHING: &str = "none";

// --- The other commands -----------------------------------------------------------

/// Before a command: stop it if it would start or judge work without what the project asks for, and otherwise say what
/// there is to know.
pub fn before(settings: &Settings, words: &[String]) -> Done {
    let Some(command) = words.first().map(String::as_str) else {
        return Ok(());
    };
    // These have to work in every state, because they repair it or name what is wrong.
    if !settings.project.on || ["init", "stop", "allow", "doctor"].contains(&command) {
        return Ok(());
    }
    if let Some(why) = broken(settings) {
        return told(why);
    }
    let works = ["add", "adopt", "start", "run", "tick", "continue", "accept"].contains(&command)
        // This copies steps like `add`. The other changes have to work, because they repair the queue.
        || command == "change" && words.iter().any(|word| word == "--pipeline");
    // A daemon goes on with what it has, and so do the commands beside it.
    let with_daemon = files::go_with_daemon(Some(command));
    let daemon = daemon::running(&settings.home).filter(|_| with_daemon);
    let about_worktrees = ["add", "start", "run", "check"].contains(&command);
    if let Some(note) = note(settings, &settings.standing())
        && (about_worktrees || !note.minor)
    {
        if note.stops && works && daemon.is_none() {
            return Err(Failure::Told(note.text));
        }
        complain(&format!("pefleet: {}", note.text));
    }
    if with_daemon && let Some(note) = daemon_note(settings) {
        complain(&format!("pefleet: {note}"));
    }
    if works && daemon.is_none() {
        // This process has chosen its files before. Meanwhile, a person can have allowed others, or a daemon has ended.
        let allowed = Allowed::read(&settings.home)?.and_then(|allowed| allowed.version);
        if version_of(settings.project.dir.as_deref()) != allowed.as_deref() {
            return told("the files of the project have just changed. Try again");
        }
    }
    Ok(())
}

fn version_of(dir: Option<&Path>) -> Option<&str> {
    dir?.file_name()?.to_str()
}

fn broken(settings: &Settings) -> Option<String> {
    let why = settings.project.broken.as_ref()?;
    Some(format!(
        "cannot use the files of the project:\n{why}\nTo get them again: {}\n{}",
        settings.command("allow"),
        without(settings)
    ))
}

/// Why [`before`] would let no goal start now. For `doctor`
pub fn stops(settings: &Settings) -> Option<Obstacle> {
    let why = broken(settings).or_else(|| {
        let note = note(settings, &settings.standing())?;
        (note.stops && daemon::running(&settings.home).is_none()).then_some(note.text)
    })?;
    let repair = settings.command("allow");
    Some(Obstacle { why, repair })
}

struct Note {
    text: String,
    /// Is it a reason not to begin any work?
    stops: bool,
    /// Does it matter only to somebody who wants more worktrees, or asks whether all is well?
    minor: bool,
}

fn note(settings: &Settings, standing: &Standing) -> Option<Note> {
    let allow = settings.command("allow");
    let minor = matches!(standing, Standing::New(found) if found.dir.is_none());
    let (text, stops) = match standing {
        Standing::None | Standing::Same => return None,
        Standing::New(_) if minor => (
            format!(
                "new worktrees do not get the files that {} names, because you have not allowed it. Look at it with: {allow}\n{}",
                project::INCLUDE,
                without(settings)
            ),
            false,
        ),
        Standing::New(_) => (
            format!(
                "this project has settings, rules or programs for pefleet that you have not allowed. Look at them with: {allow}\n{}",
                without(settings)
            ),
            true,
        ),
        Standing::Elsewhere(repo) => (
            format!(
                "the files for pefleet that you have allowed belong to another repository: {}. If this one is meant, look at its files with: {allow}\n{}",
                repo.display(),
                without(settings)
            ),
            true,
        ),
        Standing::Changed(found, names) => (
            format!(
                "{} changed on {}. Still using the version{}. See what is new: {allow}",
                names.with("has", "have"),
                found.reference,
                of_day(settings)
            ),
            false,
        ),
        Standing::Gone(found, names) => (
            format!(
                "{} gone from {}. Still using the version{}. To go on without that: {allow}",
                names.with("is", "are"),
                found.reference,
                of_day(settings)
            ),
            false,
        ),
        Standing::Unknown(why) => (
            format!(
                "cannot tell whether the project has new files for pefleet: {}. To look more closely: {allow}",
                visible(why.lines().next().unwrap_or_default().as_bytes())
            ),
            false,
        ),
    };
    Some(Note { text, stops, minor })
}

fn without(settings: &Settings) -> String {
    let conf = settings.home.join("pefleet.conf");
    format!(
        "To work without them: PEFLEET_PROJECT=0 in {}",
        conf.display()
    )
}

fn of_day(settings: &Settings) -> String {
    let allowed = Allowed::read(&settings.home).ok().flatten();
    allowed.map_or_else(String::new, |allowed| format!(" of {}", day(allowed.at)))
}

fn day(at: Time) -> String {
    local_time(at).chars().take(10).collect()
}

/// For a person who has allowed another version, or the first one, since the daemon was started
fn daemon_note(settings: &Settings) -> Option<String> {
    let kept = daemon::kept(&settings.home)?;
    let allowed = Allowed::read(&settings.home).ok()??.version;
    let used = project::kept(&kept);
    (version_of(used.as_deref()) != allowed.as_deref()).then(|| {
        format!(
            "the daemon still works with what you had allowed when it started. To change over: {}, then {}. Workers stay",
            settings.command("stop"),
            settings.command("start")
        )
    })
}

// --- The command ------------------------------------------------------------------

pub fn run(engine: &mut Engine, words: &[&str]) -> Done {
    let wanted = match words {
        [] => None,
        [version] if !version.is_empty() && !version.starts_with('-') => Some(*version),
        _ => return told("usage: allow [VERSION]"),
    };
    let settings = &engine.settings;
    if let Some(sandbox) = settings.sandbox() {
        sandbox.need("the project", &settings.cwd)?;
        settings.need_repository_inside(&settings.git_for_project(), &settings.cwd)?;
    }
    // What cannot be read is as good as nothing. Then everything is shown.
    let record = Allowed::read(&settings.home).unwrap_or_else(|why| {
        complain(&format!("pefleet: {why}"));
        None
    });
    let recorded = record.as_ref().is_some_and(|it| it.version.is_some());
    let (allowed, repo, found) = find(settings, record)?;
    // If the other commands stop because of the record, a new one is needed, also if the project has nothing new.
    let sound = settings.project.broken.is_none() && !(recorded && allowed.is_none());
    let there = format!(
        "{} at {}",
        visible(found.reference.as_bytes()),
        short(&found.commit)
    );
    if found.odd_include {
        complain(&format!(
            "pefleet: {} of {there} is no regular file, so pefleet does without it",
            project::INCLUDE
        ));
    }
    let before = allowed.as_ref().and_then(|allowed| allowed.version.clone());
    let version = found.version.as_deref().unwrap_or(NOTHING);
    if let Some(wanted) = wanted.filter(|wanted| *wanted != version) {
        let wanted = visible(wanted.as_bytes());
        return told(format!(
            "{there} has another version than {wanted}: {version}. A version has to be named in full. To look at it: {}",
            settings.command("allow")
        ));
    }

    // With a damaged copy, there is nothing to compare with. Then everything is shown too.
    let old = allowed.as_ref().map(|allowed| {
        let dir = allowed.copy(&settings.home)?;
        let files = dir.map(|dir| project::files(&dir, &allowed.files));
        files.transpose().map(Option::unwrap_or_default)
    });
    let intact = !matches!(old, Some(Err(_)));
    if let Some(Err(why)) = &old {
        complain(&format!(
            "pefleet: {why}. So this shows all files, not only what is new"
        ));
    }
    let old: Vec<File> = old.and_then(Result::ok).unwrap_or_default();
    if before == found.version && intact && sound {
        say(&match &allowed {
            Some(allowed) if before.is_some() => format!(
                "Nothing is new: {} of {there} is what you have allowed on {}",
                found.names(),
                day(allowed.at)
            ),
            _ => format!(
                "There is nothing to allow: {there} has no {} and no {}. {} says which branch counts",
                project::DIR,
                project::INCLUDE,
                project::BASE
            ),
        });
        return Ok(());
    }

    let copy = match &found.version {
        Some(_) => Some(Copy::new(settings, &found)?),
        None => None,
    };
    let gone = allowed.as_ref().filter(|_| before.is_some());
    let gone = gone.map_or(found.names(), Allowed::names);
    let new = copy.as_ref().map_or(&[][..], |copy| &copy.files);
    let record = Allowed {
        version: found.version.clone(),
        reference: found.reference.clone(),
        commit: found.commit.clone(),
        repo,
        at: now(),
        files: prints(new),
    };
    if wanted.is_none() {
        let what = match &found.version {
            Some(_) => format!("{} of {there}", found.names()),
            None => format!("There is no {gone} in {there}"),
        };
        let text = text(settings, &old, new, copy.as_ref(), &what, &found.commit);
        let mut shown = folded(&text, width());
        if shown != text {
            shown += "A line that begins with ~ belongs to the one above it.\n";
        }
        if !agreed(settings, &shown, version)? {
            return Err(Failure::Exit(1));
        }
    }
    // While the person was reading, anything could have happened to the copy.
    if let Some(copy) = copy {
        copy.take(&settings.home, version, &record.files)?;
    }
    record.write(&settings.home)?;
    say(&match &found.version {
        Some(version) => format!("Allowed {} of {there} (version {version})", found.names()),
        None => format!("pefleet works without {gone} from now on"),
    });
    let dir = record.copy(&settings.home)?;
    afterwards(engine, dir);
    Ok(())
}

/// What is on the base branch. What was allowed for another repository does not count for this one.
fn find(
    settings: &Settings,
    allowed: Option<Allowed>,
) -> Result<(Option<Allowed>, PathBuf, Found), Failure> {
    let look = |allowed: Option<&Allowed>| -> Result<Look, Failure> {
        let base = settings.base_of_project(allowed);
        let look = project::look(repo(settings, &settings.git_for_project()), &base);
        let outside = || Failure::Told("there is no repository with files here".into());
        look?.ok_or_else(outside)
    };
    let first = look(allowed.as_ref())?;
    let ours = allowed.filter(|allowed| allowed.repo == first.repo);
    let look = if ours.is_none() {
        look(None)?
    } else if !first.has_commit && !settings.is_own(project::BASE) {
        // Without this, nobody could get away from a version that names a branch which is gone.
        let why = first.found.err().unwrap_or_default();
        complain(&format!("pefleet: {why} any more, so this is about HEAD"));
        look(None)?
    } else {
        first
    };
    Ok((ours, look.repo, look.found?))
}

fn repo<'a>(settings: &'a Settings, git: &'a Program) -> Repo<'a> {
    Repo {
        git,
        dir: &settings.cwd,
    }
}

fn prints(files: &[File]) -> BTreeMap<String, String> {
    let prints = files.iter().map(|file| (file.path.clone(), file.print()));
    prints.collect()
}

/// The columns of the terminal, or 80 if the text goes elsewhere
fn width() -> usize {
    // SAFETY: winsize is a plain C structure, for which all zeros is a valid value.
    let mut size: libc::winsize = unsafe { std::mem::zeroed() };
    // SAFETY: the pointer is valid for the time of the call, and TIOCGWINSZ writes such a structure.
    let known = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut size) } == 0;
    let columns = usize::from(size.ws_col);
    if known && columns >= 20 { columns } else { 80 }
}

fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

/// Show all of it and ask. Without a terminal at both ends, nobody could have read it and answered.
fn agreed(settings: &Settings, text: &str, version: &str) -> Result<bool, Failure> {
    let asks = io::stdin().is_terminal() && io::stdout().is_terminal();
    let question = if asks {
        format!("Allow this version ({version})? [y/N] ")
    } else {
        let command = settings.command(&format!("allow {version}"));
        format!("To allow exactly this: {command}\n")
    };
    let mut out = io::stdout().lock();
    let shown = out
        .write_all(format!("{text}{question}").as_bytes())
        .and_then(|()| out.flush());
    if !asks {
        return Ok(false);
    }
    shown.map_err(|error| format!("cannot show it: {error}"))?;
    let mut answer = String::new();
    let read = io::stdin().read_line(&mut answer);
    read.map_err(|error| format!("cannot read the answer: {error}"))?;
    let yes = ["y", "Y"].contains(&answer.trim());
    if !yes {
        say("Nothing has changed");
    }
    Ok(yes)
}

/// What the person has to do now, and what may surprise them
fn afterwards(engine: &mut Engine, dir: Option<PathBuf>) {
    let settings = &mut engine.settings;
    if let Some(note) = daemon_note(settings) {
        say(&format!("{note}."));
    }
    settings.project.dir = dir;
    let queue = engine.store.path.is_file().then(|| engine.store.read());
    if let Some(Ok(queue)) = queue {
        for flaw in files::missing(&engine.settings, queue.goals()) {
            say(&flaw.to_string());
        }
    }
    for line in files::own_beside_project(&engine.settings) {
        say(&line);
    }
    if !engine.settings.project.on {
        say(
            "But PEFLEET_PROJECT is set to something else than 1, so pefleet does not use these files",
        );
    } else if let Some(note) = note(&engine.settings, &engine.settings.standing()) {
        // The version may name another base branch, with another version on it.
        say(&note.text);
    }
}

// --- What is shown ----------------------------------------------------------------

fn shown(name: &str) -> String {
    visible(name.as_bytes())
}

const OF_SETTINGS: &str = "Settings:";
const OTHER: &str = "Other files, which the programs may use:";
const INSTRUCTIONS: &str = "Instructions for the agents:";
const PROGRAMS: &str = "Runs on this machine, with your permissions:";
const COPIED: &str = "Ignored files that each new worktree gets. The agent can read them:";
/// What matters most is next to the question.
const GROUPS: &[&str] = &[OF_SETTINGS, OTHER, INSTRUCTIONS, COPIED, PROGRAMS];

fn group(path: &str) -> &'static str {
    let top = path.split('/').next().unwrap_or_default();
    match top {
        project::SETTINGS => OF_SETTINGS,
        project::INCLUDE => COPIED,
        "extensions" | project::SETUP => PROGRAMS,
        "rules" | "prompts" | "pipelines" => INSTRUCTIONS,
        _ => OTHER,
    }
}

/// Everything that is new, and at the end, next to the question, a summary
fn text(
    settings: &Settings,
    old: &[File],
    new: &[File],
    copy: Option<&Copy>,
    what: &str,
    commit: &str,
) -> String {
    let by_path = |files: &[File]| -> BTreeMap<String, File> {
        let files = files.iter().map(|file| (file.path.clone(), file.clone()));
        files.collect()
    };
    let (old, new) = (by_path(old), by_path(new));
    let paths: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    let mut text = String::new();
    let mut groups: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut hidden = false;
    for path in paths {
        let name = shown(path);
        let (before, after) = (old.get(path), new.get(path));
        if before == after {
            continue;
        }
        let was = before.is_some_and(|file| file.executable);
        let (what, body, bit) = match (before, after) {
            (before, Some(file)) => {
                let content = before.map_or(&[][..], |file| &file.content);
                let bit = match (was, file.executable) {
                    (false, true) => " (executable)",
                    (true, false) => " (not executable any more)",
                    _ => "",
                };
                let what = if before.is_some() { "changed" } else { "new" };
                hidden |= has_hidden(&file.content);
                (what, changes(content, &file.content), bit)
            }
            (_, None) => ("removed", String::new(), ""),
        };
        hidden |= name != *path;
        text += &format!("=== {what}: {name}{bit}\n{body}\n");
        let kind = path.split('/').next().unwrap_or_default();
        let replaces =
            what == "new" && files::KINDS.contains(&kind) && settings.dir.join(path).is_file();
        let replaces = if replaces {
            ", instead of pefleet's"
        } else {
            ""
        };
        let lines = groups.entry(group(path)).or_default();
        // So that a person notices if the beginning is out of sight
        let count = match body.lines().count() {
            0 => String::new(),
            1 => ", 1 line".into(),
            count => format!(", {count} lines"),
        };
        lines.push(format!("  {what:<8} {name}{bit}{count}{replaces}\n"));
    }

    text += what;
    let git = settings.git_for_project();
    if let Some(subject) = repo(settings, &git).subject(commit) {
        let subject: String = subject.chars().take(100).collect();
        text += &format!(", \"{}\"", shown(&subject));
    }
    text.push('\n');
    if hidden {
        text += "Characters that a terminal does not show are written like \\u{1b}, \\r or \\xff above.\n";
    }
    if groups.contains_key(OF_SETTINGS) {
        let values = copy.map(|copy| copy.values.clone()).unwrap_or_default();
        let before = old.get(project::SETTINGS);
        let before = before.map(|file| settings.values_in(&file.content));
        let lines = settings_lines(&before.unwrap_or_default(), &values);
        let lines = if lines.is_empty() {
            vec!["  only comments are different\n".into()]
        } else {
            lines
        };
        groups.insert(OF_SETTINGS, lines);
    }
    if let Some(lines) = groups.get_mut(COPIED)
        && let Some(patterns) = copy.and_then(Copy::include)
    {
        lines.push(format!("  now: {}\n", named_now(settings, &patterns)));
    }
    for name in GROUPS {
        if let Some(lines) = groups.get(name) {
            text += &format!("{name}\n{}", lines.concat());
        }
    }
    text
}

/// What a new worktree would get at this moment. A pattern alone does not tell whether it matches a secret, or nothing.
fn named_now(settings: &Settings, patterns: &Path) -> String {
    const MOST: usize = 10;
    let git = settings.git_for_project();
    let top = repo(settings, &git).toplevel();
    let top = top.unwrap_or_else(|| settings.cwd.clone());
    let repo = Repo {
        git: &git,
        dir: &top,
    };
    let names = match include::to_copy(repo, patterns, &settings.home) {
        Ok(names) if names.is_empty() => return "nothing".into(),
        Ok(names) => names,
        Err(why) => {
            let why = why.lines().next().unwrap_or_default();
            return format!("git cannot tell ({})", shown(why));
        }
    };
    let first = names.iter().take(MOST);
    let first: Vec<String> = first
        .map(|name| visible(name.as_os_str().as_bytes()))
        .collect();
    let more = match names.len().saturating_sub(MOST) {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    first.join(", ") + &more
}

fn settings_lines(before: &project::Values, after: &project::Values) -> Vec<String> {
    let names: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    let value = |values: &project::Values, name: &String| {
        values
            .get(name)
            .map(|value| shown(&value.to_string_lossy()))
    };
    let line = |name: &String| {
        let (before, after) = (value(before, name), value(after, name));
        let what = match (&before, &after) {
            (before, after) if before == after => return None,
            (None, Some(after)) => after.clone(),
            (Some(before), Some(after)) => format!("{before} -> {after}"),
            (Some(before), None) => format!("{before} -> not set"),
            (None, None) => return None,
        };
        Some(format!("  {name}  {what}\n"))
    };
    names.into_iter().filter_map(line).collect()
}
