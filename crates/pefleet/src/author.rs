//! The command `extension`, for somebody who writes a check or a watcher. `extension new` creates one that works at
//! once. `extension run` runs one here and now, for real, and says what pefleet would do with its answer. Nothing of
//! pefleet changes by a run: the extension gets a state directory and logs of its own, and the answer goes only to
//! [`crate::preview`].

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::SystemTime;

use pefleet_kernel::config::CHECK_WAITS_MAX;
use pefleet_kernel::json::{get, items, text};
use pefleet_kernel::{Answer, Goal, Queue, Status};
use serde_json::{Value, json};

use crate::commands::{Done, Options, need_queue, told};
use crate::drivers::git::Repo;
use crate::drivers::program::End;
use crate::engine::{Engine, Failure, now, say};
use crate::extension::{self, Outcome, Places};
use crate::place::logical;
use crate::preview::{AfterCheck, AfterWatcher, Answered, Before};
use crate::scratch::Scratch;
use crate::settings::Settings;
use crate::{files, stop};

const USAGE: &str = "usage: extension new NAME [--watch] [--python]
       extension run NAME|./FILE [--watch] [--goal ID] [--base REF] [--for-real]
`run` runs the program for real and without a sandbox";
/// The ID and the step of a goal that is made up
const TRY: &str = "try";

pub fn run(engine: &Engine, words: &[&str]) -> Done {
    match words {
        ["new", rest @ ..] => create(&engine.settings, rest),
        ["run", rest @ ..] => try_out(engine, &Wish::read(rest)?),
        _ => told(USAGE),
    }
}

// --- A new one -----------------------------------------------------------------------

fn create(settings: &Settings, words: &[&str]) -> Done {
    let mut options = Options::of(words);
    let (mut name, mut watch, mut python) = ("", false, false);
    while let Some(word) = options.pop() {
        match word {
            "--watch" => watch = options.flag(word)?,
            "--python" => python = options.flag(word)?,
            _ if word.starts_with('-') => return told(format!("unknown option: {word}")),
            _ if name.is_empty() => name = word,
            _ => return told(USAGE),
        }
    }
    if name.is_empty() {
        return told(USAGE);
    }
    if !is_good_name(name) {
        return told(format!(
            "not a good name: {name}. Use letters, digits and -, _ or ., and / for a directory. It would be created in {}",
            settings.home.join("extensions").display()
        ));
    }
    // There, 0 opens a gate without a person, and these templates say 0 whenever they find nothing.
    if name
        .split('/')
        .next()
        .is_some_and(|it| it.eq_ignore_ascii_case("gate"))
    {
        return told(
            "names that begin with gate/ are for conditions, which open a gate without you. There is no template for them",
        );
    }
    let path = settings.home.join("extensions").join(name);
    if let Some(other) = files::find(settings, "extensions", name).filter(|it| *it != path) {
        let other = files::called(settings, &other);
        return told(format!(
            "there is {other} already, and yours would take its place in every goal. Use another name"
        ));
    }
    let template = match (watch, python) {
        (false, false) => include_str!("templates/check.sh"),
        (false, true) => include_str!("templates/check.py"),
        (true, false) => include_str!("templates/watcher.sh"),
        (true, true) => include_str!("templates/watcher.py"),
    };
    files::create_dir(path.parent().unwrap_or(&path))?;
    write_program(&path, template).map_err(|error| match error.kind() {
        ErrorKind::AlreadyExists => format!("already exists: {}", path.display()),
        _ => format!("cannot create {}: {error}", path.display()),
    })?;

    let (does, option, place) = match watch {
        false => (
            "finds added lines with TODO",
            "",
            format!("\"checks\": [\"{name}\"] in a step"),
        ),
        true => (
            "notices when the branch that the goal is meant for has moved on",
            " --watch",
            format!("\"watch\": [\"{name}\"] in a gate"),
        ),
    };
    let file = shown(settings, &path);
    say(&format!(
        "Created {file}. It {does}. Change it to what you need."
    ));
    let try_it = settings.command(&format!("extension run {name}{option}"));
    say(&format!("Try it:  {try_it}"));
    say(&format!("Use it:  {place}"));
    let git = settings.git();
    let repo = Repo {
        git: &git,
        dir: &settings.cwd,
    };
    if repo.is_ignored(&path) == Some(false) {
        // As the file at the top of the repository has to say it, wherever the person is
        let home = settings.home.strip_prefix(&settings.cwd);
        say(&format!(
            "git does not ignore {}/ yet. Put it into .gitignore, so that it does not get into a commit by accident.",
            home.unwrap_or(&settings.home).display()
        ));
    }
    Ok(())
}

/// Nothing that leads out of the directory, that a shell or JSON reads as something else, or that looks like an option
fn is_good_name(name: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
    name.split('/')
        .all(|part| !part.is_empty() && !part.starts_with(['.', '-']) && part.chars().all(plain))
}

/// It becomes executable only once it is complete, because the beginning of a script can say that all is fine.
fn write_program(path: &Path, text: &str) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    let written = file.write_all(text.as_bytes()).and_then(|()| {
        let mut permissions = file.metadata()?.permissions();
        let mode = permissions.mode();
        permissions.set_mode(mode | (mode & 0o444) >> 2);
        file.set_permissions(permissions)
    });
    if written.is_err() {
        let _ = fs::remove_file(path);
    }
    written
}

/// What the person has typed
#[derive(Default)]
struct Wish<'a> {
    name: &'a str,
    watch: bool,
    for_real: bool,
    goal: Option<&'a str>,
    base: Option<&'a str>,
}

impl<'a> Wish<'a> {
    fn read(words: &[&'a str]) -> Result<Self, Failure> {
        let mut wish = Wish::default();
        let mut options = Options::of(words);
        while let Some(word) = options.pop() {
            match word {
                "--watch" => wish.watch = true,
                "--for-real" => wish.for_real = true,
                "--goal" => wish.goal = Some(options.value_of(word)?),
                "--base" => wish.base = Some(options.value_of(word)?),
                _ if word.starts_with('-') => return told(format!("unknown option: {word}")),
                _ if wish.name.is_empty() => wish.name = word,
                _ => return told(USAGE),
            }
        }
        if wish.name.is_empty() {
            return told(USAGE);
        }
        // `trunk/land` would take commits of another goal for those of this one.
        if wish.goal.is_some() && wish.base.is_some() {
            return told("a goal has its own base, so --base does not go with --goal");
        }
        Ok(wish)
    }
}

/// What an extension is tried on
struct Trial {
    /// As the extension sees it
    goal: Goal,
    watch: bool,
    /// Does the goal go on if this check fails?
    warns: bool,
    /// The keys that the goal has had errands for
    errands: Value,
    /// What the person has to know about it, as "a goal made up for this run"
    about: String,
    /// What the base is called, if it has a name
    origin: String,
    /// Why something else may be at work in the same place
    company: Option<String>,
    /// What is different from a run in the goal
    notes: Vec<String>,
}

fn try_out(engine: &Engine, wish: &Wish) -> Done {
    let settings = &engine.settings;
    let name = wish.name;
    let path = find(settings, name)?;
    let trial = match wish.goal {
        Some(id) => of_goal(engine, wish, id, &path)?,
        None => made_up(settings, wish)?,
    };
    let changes = files::declared(&path, "changes")
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    if !changes.is_empty() && !wish.for_real {
        let changes = changes.join(" ");
        let changes = match changes.trim() {
            "" => "changes something",
            changes => changes,
        };
        let unasked = wish
            .goal
            .map(|id| format!(", also if nobody has approved {id}"));
        let unasked = unasked.unwrap_or_default();
        return told(format!(
            "{name} {changes}. To let it do that now{unasked}: --for-real"
        ));
    }

    if let Some(needs) = extension::lacks(settings, &path) {
        return told(format!("{name} cannot run here: {needs}"));
    }

    let scratch = Scratch::new("extension")?;
    let places = Places {
        state: scratch.path().join("state"),
        out: scratch.path().join("out"),
        err: scratch.path().join("err"),
    };
    files::create_dir(&places.state)?;
    if let Some(id) = wish.goal {
        files::copy_goal_state(settings, id, &places.state)?;
    }
    let stopped = || match settings.stopped() {
        true => Err(Failure::Exit(stop::exit_code())),
        false => Ok(()),
    };
    stopped()?;
    let state = content(&places.state);

    let dir = extension::dir(settings, &trial.goal);
    let git = settings.git();
    let repo = Repo {
        git: &git,
        dir: &dir,
    };
    let before = Sight::of(&repo);
    let kind = if trial.watch { "watcher" } else { "check" };
    say(&format!(
        "Running {} in {}, as a {kind} of {}",
        shown(settings, &path),
        dir.display(),
        trial.about
    ));
    for line in compared(&trial, &repo, &before) {
        say(&format!("  {line}"));
    }

    static NEVER: AtomicBool = AtomicBool::new(false);
    let job = extension::prepare_in(settings, &trial.goal, path, places.clone());
    let outcome = job.outcome(settings.stop.unwrap_or(&NEVER))?;
    // What was cut off is no answer.
    stopped()?;
    let after = Sight::of(&repo);

    let report = Report {
        settings,
        name,
        trial: &trial,
        outcome: &outcome,
        places: &places,
        commits: [&before.head, &after.head],
    };
    say(&format!("\n{}", report.ending()));
    for line in changed(&repo, &before, &after, &trial) {
        say(&line);
    }
    let (next, broken) = report.next()?;
    say(&format!("\nWhat pefleet would do: {next}"));
    let mut last = String::from("Nothing in pefleet has changed.");
    if !changes.is_empty() {
        last += &format!(" What {name} changes itself was for real.");
    }
    if !trial.watch && settings.require_commit && !before.status.is_empty() {
        last += " In a goal, everything would be committed before the check runs.";
    }
    say(&last);
    if content(&places.state) != state {
        say(&format!(
            "It has changed files in its state directory. This one was only for this run: {}",
            places.state.display()
        ));
        scratch.keep();
    }
    match outcome.answer {
        _ if broken => Err(Failure::Exit(1)),
        Answer::Fine => Ok(()),
        Answer::Fix => Err(Failure::Exit(10)),
        Answer::Person => Err(Failure::Exit(20)),
        Answer::Later => Err(Failure::Exit(30)),
        Answer::Broken => Err(Failure::Exit(1)),
    }
}

/// A name means the same as in a step. What begins like a path is a file, from where the person is.
fn find(settings: &Settings, name: &str) -> Result<PathBuf, Failure> {
    let is_path = ["/", "./", "../"]
        .iter()
        .any(|start| name.starts_with(start));
    let path = if is_path {
        let path = logical(&settings.here.join(name));
        if !path.is_file() {
            return told(format!("there is no file {}", path.display()));
        }
        path
    } else {
        let Some(path) = files::find(settings, "extensions", name) else {
            let own = settings.home.join("extensions");
            return told(format!(
                "there is no extension {name} in {}, and none with this name comes with pefleet. For any other file, use a path that begins with ./",
                own.display()
            ));
        };
        path
    };
    if !files::is_executable(&path) {
        let repair = files::make_executable(settings, &path);
        let path = path.display();
        return told(format!("not executable: {path}. Repair: {repair}"));
    }
    Ok(path)
}

// --- What it is tried on -------------------------------------------------------------

fn goal_from(value: Value) -> Result<Goal, String> {
    let queue = Queue::from_json(json!({"goals": [value]}))?;
    Ok(queue.goals()[0].clone())
}

/// A goal for the repository and the branch of the current directory. It needs no queue.
fn made_up(settings: &Settings, wish: &Wish) -> Result<Trial, Failure> {
    let git = settings.git();
    let mut goal = json!({
        "id": TRY, "prompt": "", "step": 0, "step_started_at": now(),
        "status": if wish.watch { "gate" } else { "running" },
        "steps": [match wish.watch {
            true => json!({"name": TRY, "type": "gate", "watch": [wish.name]}),
            false => json!({"name": TRY, "prompt": "", "checks": [wish.name]}),
        }],
    });
    let here = Repo {
        git: &git,
        dir: &settings.here,
    };
    let mut origin = String::new();
    if let Some(top) = here.toplevel() {
        let repo = Repo {
            git: &git,
            dir: &top,
        };
        let main = repo.main_checkout().unwrap_or_else(|| top.clone());
        let branch = repo.current_branch();
        let start = Start::of(settings, &repo, &main, wish.base)?;
        origin = start.name;
        goal["workdir"] = json!(top.to_string_lossy());
        goal["worktree"] = goal["workdir"].clone();
        goal["repo"] = json!(main.to_string_lossy());
        goal["branch"] = json!(branch);
        goal["base_commit"] = start.commit.into();
        goal["target"] = json!(start.target);
    } else if wish.base.is_some() {
        let here = settings.here.display();
        return told(format!(
            "--base needs a git repository, and {here} is in none"
        ));
    } else {
        goal["workdir"] = json!(settings.here.to_string_lossy());
    }
    Ok(Trial {
        goal: goal_from(goal)?,
        watch: wish.watch,
        warns: false,
        errands: json!([]),
        about: "a goal made up for this run".into(),
        origin,
        company: None,
        notes: Vec::new(),
    })
}

/// Where the branch in a directory has begun
struct Start {
    commit: String,
    name: String,
    target: Option<String>,
}

impl Start {
    /// Without a wish, this is where the branch has left the one that the work is meant for.
    fn of(
        settings: &Settings,
        repo: &Repo,
        main: &Path,
        wish: Option<&str>,
    ) -> Result<Start, Failure> {
        let place = repo.dir.display();
        if repo.commit("HEAD").is_none() {
            return told(format!(
                "nothing has been committed in {place}, so there is nothing to compare with"
            ));
        }
        let main = Repo {
            git: repo.git,
            dir: main,
        };
        let usual = main.target_from(&settings.base);
        let (other, name, target) = match wish {
            Some(wish) => {
                let Some(commit) = repo.commit(wish) else {
                    return told(format!("there is no commit {wish} in {place}"));
                };
                let own = repo.current_branch();
                let target = repo.target_from(wish).filter(|it| Some(it) != own.as_ref());
                (commit, wish.to_string(), target.or(usual))
            }
            None => {
                let base = &settings.base;
                let Some(commit) = main.commit(base) else {
                    let main = main.dir.display();
                    return told(format!(
                        "there is no {base} in {main} to compare with. Name another commit or branch: --base REF"
                    ));
                };
                let name = match &usual {
                    Some(branch) if base == "HEAD" => branch,
                    _ => base,
                };
                (commit, name.clone(), usual)
            }
        };
        let Some(commit) = repo.merge_base("HEAD", &other) else {
            return told(format!(
                "{name} and HEAD have no commit in common. Name another commit or branch: --base REF"
            ));
        };
        Ok(Start {
            commit,
            name,
            target,
        })
    }
}

/// A goal of the queue, as a check or a watcher would see it now
fn of_goal(engine: &Engine, wish: &Wish, id: &str, path: &Path) -> Result<Trial, Failure> {
    let settings = &engine.settings;
    need_queue(engine)?;
    let queue = engine.store.read()?;
    queue
        .check_usable()
        .map_err(|why| format!("cannot read queue.json: {why}"))?;
    let Some(goal) = queue.goal(id) else {
        return told(format!("no such goal: {id}"));
    };
    if goal.text("workdir").is_none() {
        return told(format!(
            "{id} has no directory to work in. It has not been started yet, or clean has removed its worktree"
        ));
    }
    let dir = extension::dir(settings, goal);
    if !dir.is_dir() {
        return told(format!("the directory of {id} is gone: {}", dir.display()));
    }

    // A path can lead to an extension that the goal knows by its name.
    let uses = uses(goal, &|name| {
        name == wish.name || files::find(settings, "extensions", name).is_some_and(|it| it == path)
    });
    let watch = wish.watch || !uses.watched.is_empty() && uses.checks.is_empty();
    let last = goal.step_count() - 1;
    let here = goal.step_idx().min(last);
    let is_gate = |at: &usize| goal.step(*at).is_some_and(|step| step.is_gate());
    let step = if watch {
        // A goal that is done is watched as at its last gate. If that one does not name it, take one that does.
        let gate = (0..=here).rev().find(is_gate);
        let named = gate.filter(|at| uses.watched.contains(at));
        let other = uses.watched.first().copied();
        named.or(other).or(gate).unwrap_or(here)
    } else {
        here
    };
    let mut seen = goal.json().clone();
    // Never `park`. A check may take that for a person who has looked and used `accept`.
    let status = if watch { "gate" } else { "running" };
    seen.insert("status".into(), status.into());
    seen.insert("step".into(), step.into());
    for key in ["errand", "check_run"] {
        seen.shift_remove(key);
    }
    let company = if let Some(check) = goal.running_check() {
        let name = check.name;
        Some(format!(
            "pefleet is running the check {name} there as well, so the two may disturb each other"
        ))
    } else if goal.has_errand() || matches!(goal.status(), Status::Running { .. }) {
        Some(format!(
            "the worker of {id} may still be busy, so its work may be half done"
        ))
    } else {
        None
    };
    let goal = goal_from(seen.into())?;
    let step = text(&goal.duty().name);
    Ok(Trial {
        watch,
        warns: uses.checks.first().is_some_and(|it| it.warns),
        errands: goal.get("errands").clone(),
        about: format!("{id}, at {step}"),
        origin: "its base".into(),
        company,
        notes: uses.notes(goal.step_idx(), &step, watch),
        goal,
    })
}

/// How the steps of a goal use an extension. The current step comes first.
struct Uses {
    checks: Vec<Check>,
    /// The positions of the gates that name it as a watcher
    watched: Vec<usize>,
}

struct Check {
    /// The position of the step
    at: usize,
    /// Does the goal go on if it fails?
    warns: bool,
    /// Is it one of those that run after an errand?
    errand: bool,
}

impl Uses {
    /// What a trial at this step cannot show
    fn notes(&self, at: usize, step: &str, watch: bool) -> Vec<String> {
        if watch || self.checks.is_empty() {
            return Vec::new();
        }
        let mut notes = Vec::new();
        if self.checks.iter().all(|it| it.errand) {
            notes.push(
                "The goal has this check for its errands (`watch_checks`). Here it runs as a check of a step, so PEFLEET_ERRAND_KEY is empty. What follows after an errand is different, and this trial does not show it"
                    .into(),
            );
        } else if !self.checks.iter().any(|it| it.at == at) {
            notes.push(format!(
                "The step {step} does not have this check, but another one does. What the check learns about its step is about {step}"
            ));
        }
        notes
    }
}

fn uses(goal: &Goal, is_it: &dyn Fn(&str) -> bool) -> Uses {
    let here = goal.step_idx();
    let others = (0..goal.step_count()).filter(|at| *at != here);
    let mut uses = Uses {
        checks: Vec::new(),
        watched: Vec::new(),
    };
    for at in [here].into_iter().chain(others) {
        let Some(step) = goal.step(at) else { continue };
        for key in ["checks", "watch_checks"] {
            for check in items(step.get(key)) {
                let name = check.as_str().or_else(|| get(check, "run").as_str());
                if name.is_some_and(is_it) {
                    uses.checks.push(Check {
                        at,
                        warns: get(check, "on_fail") == "warn",
                        errand: key == "watch_checks",
                    });
                }
            }
        }
        let mut watchers = items(step.get("watch")).iter().filter_map(Value::as_str);
        if watchers.any(is_it) {
            uses.watched.push(at);
        }
    }
    uses
}

// --- What it did ---------------------------------------------------------------------

/// What git says about a directory
struct Sight {
    head: String,
    status: Vec<String>,
}

impl Sight {
    fn of(repo: &Repo) -> Sight {
        Sight {
            head: repo.commit("HEAD").unwrap_or_default(),
            status: repo.status(),
        }
    }

    /// The files that git has never been told about
    fn unknown(&self) -> Vec<&str> {
        let lines = self.status.iter();
        lines.filter_map(|line| line.strip_prefix("?? ")).collect()
    }
}

/// The first names, and how many more there are
fn some(names: &[&str]) -> String {
    let first = names[..names.len().min(5)].join(", ");
    match names.len().saturating_sub(5) {
        0 => first,
        more => format!("{first} and {more} more"),
    }
}

fn count(number: usize, what: &str) -> String {
    let ending = if number == 1 { "" } else { "s" };
    format!("{number} {what}{ending}")
}

fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

/// What the extension gets to see, one line each
fn compared(trial: &Trial, repo: &Repo, sight: &Sight) -> Vec<String> {
    let mut lines = Vec::new();
    if sight.head.is_empty() {
        lines.push("git knows no commit here, so there is no base and no branch".into());
    } else {
        let branch = match repo.current_branch() {
            Some(branch) => format!("branch {branch}"),
            None => format!("no branch, but {}", short(&sight.head)),
        };
        let files = count(sight.status.len(), "file");
        match trial.goal.text("base_commit") {
            Some(base) => {
                let name = match &*trial.origin {
                    "" => String::new(),
                    origin => format!("{origin} at "),
                };
                let Some(commits) = repo.commits_since(base) else {
                    let base = short(base);
                    lines.push(format!(
                        "{branch}, but git cannot compare it with {name}{base}"
                    ));
                    return lines;
                };
                lines.push(format!(
                    "{branch}, compared with {name}{}: {}, {files} not committed",
                    short(base),
                    count(commits, "commit")
                ));
                let itself = repo.current_branch().is_some_and(|it| it == trial.origin);
                let other = "To compare with something else: --base REF";
                if commits == 0 && sight.status.is_empty() {
                    lines.push(format!(
                        "There is no difference at all, and most checks pass then. {other}"
                    ));
                } else if commits == 0 && itself {
                    lines.push(format!(
                        "This is the branch itself, so a check sees nothing of what is committed. {other}"
                    ));
                }
            }
            None => lines.push(format!("{branch}, without a base: {files} not committed")),
        }
    }
    let unknown = sight.unknown();
    if !unknown.is_empty() {
        lines.push(format!(
            "git does not know these yet, so `git diff` does not show them: {}",
            some(&unknown)
        ));
    }
    lines.extend(trial.company.clone());
    lines.extend(trial.notes.iter().cloned());
    lines
}

/// What is different in the working tree afterwards, one line each
fn changed(repo: &Repo, before: &Sight, after: &Sight, trial: &Trial) -> Vec<String> {
    let mut lines = Vec::new();
    let who = match trial.company {
        Some(_) => "It, or the worker,",
        None => "It",
    };
    if before.head != after.head {
        let rule = match trial.watch {
            true => "",
            false => " A check must not do that: pefleet would begin again.",
        };
        let did = match repo.is_ancestor(&before.head, &after.head) {
            true => "made a commit",
            false => "checked out another commit",
        };
        lines.push(format!("{who} {did}.{rule}"));
    }
    let is_new = |line: &&String| !before.status.contains(line);
    let new = after.status.iter().filter(is_new);
    let new: Vec<&str> = new.filter_map(|line| line.get(3..)).collect();
    if !new.is_empty() {
        let files = some(&new);
        lines.push(format!(
            "{who} changed files that git does not ignore: {files}"
        ));
    }
    lines
}

/// Every file of a directory, so that a change can be noticed
fn content(dir: &Path) -> BTreeMap<PathBuf, (u64, Option<SystemTime>)> {
    let mut all = BTreeMap::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(about) = entry.metadata() else {
            continue;
        };
        if about.is_dir() {
            all.extend(content(&entry.path()));
            all.insert(entry.path(), (0, None));
        } else {
            all.insert(entry.path(), (about.len(), about.modified().ok()));
        }
    }
    all
}

/// A path as a person would type it
fn shown(settings: &Settings, path: &Path) -> String {
    let path = path.strip_prefix(&settings.here).unwrap_or(path);
    path.display().to_string()
}

/// A text of somebody else, set apart
fn quoted(text: &str) -> String {
    let lines = text.lines().map(|line| format!("\n  | {line}"));
    lines.map(|line| line.trim_end().to_string()).collect()
}

struct Report<'a> {
    settings: &'a Settings,
    name: &'a str,
    trial: &'a Trial,
    outcome: &'a Outcome,
    places: &'a Places,
    commits: [&'a str; 2],
}

impl Report<'_> {
    /// How it ended, and what it wrote
    fn ending(&self) -> String {
        let outcome = self.outcome;
        let kind = if self.trial.watch { "watcher" } else { "check" };
        let meaning = match outcome.answer {
            Answer::Fine => "all is fine".into(),
            Answer::Fix => "the worker has something to fix".into(),
            Answer::Person if self.trial.watch => "a person has to look".into(),
            Answer::Person => "a person has to decide".into(),
            Answer::Later => "it cannot tell yet".into(),
            Answer::Broken if outcome.end == End::Exited(10) => {
                "the worker has something to fix, but there is no text that says what".into()
            }
            Answer::Broken => {
                // Beyond 125, the code comes from a shell or a signal, and not from the author.
                let hint = match outcome.end {
                    End::Exited(1..=125) => ". If the worker has to fix this, end with 10",
                    _ => "",
                };
                format!("the {kind} itself is broken. An answer is 0, 10, 20 or 30{hint}")
            }
        };
        let secs = outcome.took.as_secs_f64();
        let mut lines = vec![match outcome.end {
            End::TimedOut => format!(
                "It was stopped after {}s (PEFLEET_EXTENSION_TIMEOUT_SECS). That counts as 30: {meaning}.",
                self.settings.extension_limit.as_secs()
            ),
            end => format!("It ended with {} after {secs:.1}s: {meaning}.", end.code()),
        }];
        // Of an answer, only so much counts. For any other end, nobody else gets this.
        let said = match (outcome.answer, outcome.end) {
            (Answer::Broken, _) | (_, End::TimedOut) => extension::written(&self.places.out),
            _ => outcome.message.clone(),
        };
        if !said.is_empty() {
            lines.push(said.clone());
        }
        if matches!(outcome.answer, Answer::Fix | Answer::Person)
            && said.len() < extension::written(&self.places.out).len()
        {
            lines.push(
                "(The rest is cut off. Nobody gets more than the first 4000 characters.)".into(),
            );
        }
        let state = self.places.state.display().to_string();
        if said.contains(&state) {
            lines.push(format!(
                "({state} is only for this run. In a goal, this is the state directory of the goal.)"
            ));
        }
        let errors = extension::written(&self.places.err);
        if !errors.is_empty() {
            lines.push(format!("\nStandard error:{}", quoted(&errors)));
            if outcome.answer == Answer::Fine {
                lines.push("It passed, but it also wrote errors. Is this really fine?".into());
            }
        }
        lines.join("\n")
    }

    /// What follows, and whether it is because the extension cannot be used
    fn next(&self) -> Result<(String, bool), String> {
        let answered = Answered {
            id: self.trial.goal.id(),
            name: self.name,
            answer: self.outcome.answer,
            message: &self.outcome.message,
            config: &self.settings.kernel,
        };
        if self.trial.watch {
            return self.after_watcher(&answered);
        }
        let ask = |before| answered.by_check(self.trial.warns, before, self.commits);
        let mut text = in_words(&ask(Before::Nothing)?);
        let again = match self.outcome.answer {
            Answer::Fix => Some((Before::Fix, "If the next answer is 10 again".to_string())),
            Answer::Later => Some((
                Before::Later,
                format!("If it cannot tell {CHECK_WAITS_MAX} times in a row"),
            )),
            _ => None,
        };
        // After a commit, the answer does not matter.
        if let Some((before, when)) = again.filter(|_| self.commits[0] == self.commits[1]) {
            let then = match ask(before)? {
                AfterCheck::Park { .. } => "park the goal.".into(),
                next => in_words(&next),
            };
            text += &format!("\n{when}: {then}");
        }
        Ok((text, false))
    }

    fn after_watcher(&self, answered: &Answered) -> Result<(String, bool), String> {
        let had = |key: &str| self.trial.goal.key_seen(key);
        let key = answered.message.lines().next().unwrap_or_default().trim();
        let repeated = self.outcome.answer == Answer::Fix && had(key);
        let secs = self.settings.kernel.watch_secs;
        let text = match answered.by_watcher(&self.trial.errands)? {
            AfterWatcher::Nothing if repeated => format!(
                "nothing. The goal has had an errand for the key {key}, and you have been told that it did not help."
            ),
            AfterWatcher::Nothing => {
                format!("nothing, and run it again after {secs}s (PEFLEET_WATCH_SECS).")
            }
            AfterWatcher::Errand { key, request } => format!(
                "send the worker this errand, and the ground rules{}\nIts key is: {key}\nA goal never gets an errand for this key twice.",
                quoted(&request)
            ),
            AfterWatcher::Wait if self.settings.kernel.max_errands == 0 => {
                "nothing, because errands are switched off (PEFLEET_MAX_ERRANDS is 0).".into()
            }
            AfterWatcher::Wait => {
                "wait with the errand until there is room for it (PEFLEET_MAX_ERRANDS).".into()
            }
            AfterWatcher::Tell {
                title,
                body,
                broken,
            } => {
                let why = match repeated {
                    true => format!(
                        "The goal has had an errand for the key {key}, so it gets no other one.\n"
                    ),
                    false => String::new(),
                };
                let text = quoted(&format!("{title}\n{body}"));
                return Ok((
                    format!("tell you this, once{text}\n{why}")
                        .trim_end()
                        .into(),
                    broken,
                ));
            }
        };
        Ok((text, false))
    }
}

fn in_words(next: &AfterCheck) -> String {
    match next {
        AfterCheck::GoOn { warned: false } => "go on.".into(),
        AfterCheck::GoOn { warned: true } => "go on, with a warning.".into(),
        AfterCheck::Send(text) => {
            format!("send the worker this, and the ground rules{}", quoted(text))
        }
        AfterCheck::AskAgain => "ask this check again in the next round.".into(),
        AfterCheck::BeginAgain => {
            "run all checks of the step again, because the work has changed meanwhile.".into()
        }
        AfterCheck::Park { reason } => {
            format!("park the goal, and tell you this{}", quoted(reason))
        }
    }
}
