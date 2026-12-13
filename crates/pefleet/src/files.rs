//! The files that goals refer to by name, and where pefleet keeps those of a goal.

use std::fs;
use std::path::{Component, Path, PathBuf};

use pefleet_kernel::json::{get, items, text};
use pefleet_kernel::{Goal, Status};
use serde_json::Value;

use crate::project;
use crate::settings::{Settings, Setup};
use crate::store;

pub const KINDS: [&str; 3] = ["pipelines", "prompts", "extensions"];

/// Where the files are that come with pefleet: next to the executable, after links. A build has none of
/// them there. For that, it is the nearest directory above that has all three, so that some other
/// `prompts/` further up is never taken for ours.
pub fn shipped(executable: &Path) -> PathBuf {
    let executable = executable.canonicalize();
    let executable = executable.as_deref().unwrap_or(Path::new("/"));
    let place = executable.parent().unwrap_or(executable);
    let has = |dir: &Path, kind: &&str| dir.join(kind).is_dir();
    if KINDS.iter().any(|kind| has(place, kind)) {
        return place.into();
    }
    let above = place.ancestors().skip(1);
    let mut complete = above.filter(|dir| KINDS.iter().all(|kind| has(dir, kind)));
    complete.next().unwrap_or(place).into()
}

/// Where a daemon keeps its copy of the shipped files. The PID is part of it, so that nobody takes the copy of
/// another daemon for that of the one that runs.
pub fn kept(home: &Path, pid: i32) -> PathBuf {
    home.join(KEPT).join(pid.to_string())
}

const KEPT: &str = "shipped";

/// The file with the PID of the daemon, as long as one runs
pub const PID_FILE: &str = "daemon.pid";

/// The PID of the daemon, if one is running
pub fn daemon(home: &Path) -> Option<i32> {
    read_pid(&home.join(PID_FILE)).filter(|pid| store::is_alive(*pid))
}

/// What the daemon that runs has kept. `None` without a daemon, and while it starts.
pub fn of_daemon(home: &Path) -> Option<PathBuf> {
    let kept = kept(home, daemon(home)?);
    kept.is_dir().then_some(kept)
}

/// The PID in a file. 0 and negative numbers stand for groups of processes, so they are none.
pub fn read_pid(path: &Path) -> Option<i32> {
    let pid = fs::read_to_string(path).ok()?;
    pid.trim().parse().ok().filter(|pid| *pid > 0)
}

/// Copy the shipped files for this process, because an upgrade may remove them while it runs, and those of the
/// project, because the person may allow another version. The copy appears as a whole or not at all.
pub fn keep(settings: &Settings) -> Result<PathBuf, String> {
    forget(&settings.home);
    let copy = kept(&settings.home, std::process::id().cast_signed());
    let unfinished = copy.with_extension("new");
    let failed = |path: &Path, error| format!("cannot create {}: {error}", path.display());
    fs::create_dir_all(&unfinished).map_err(|error| failed(&unfinished, error))?;
    for kind in KINDS {
        let from = settings.dir.join(kind);
        // An executable without its files does what it can.
        if from.is_dir() {
            copy_dir(&from, &unfinished.join(kind))?;
        }
    }
    if let Some((dir, version)) = settings
        .project
        .dir
        .as_ref()
        .and_then(|dir| Some((dir, dir.file_name()?)))
    {
        let copies = project::copies(&unfinished);
        fs::create_dir(&copies).map_err(|error| failed(&copies, error))?;
        copy_dir(dir, &copies.join(version))?;
    }
    fs::rename(&unfinished, &copy).map_err(|error| failed(&copy, error))?;
    Ok(copy)
}

/// The files can be read-only, as Homebrew makes them, and stay so. The directories are new ones, so that
/// [`forget`] can remove it all. What is neither of them is left out, such as the link to nowhere with which
/// an editor marks a file.
fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    let failed = |path: &Path, error| format!("cannot copy {}: {error}", path.display());
    fs::create_dir(to).map_err(|error| failed(from, error))?;
    for entry in fs::read_dir(from).map_err(|error| failed(from, error))? {
        let entry = entry.map_err(|error| failed(from, error))?;
        let (path, copy) = (entry.path(), to.join(entry.file_name()));
        if path.is_dir() {
            copy_dir(&path, &copy)?;
        } else if path.is_file() {
            fs::copy(&path, &copy).map_err(|error| failed(&path, error))?;
        }
    }
    Ok(())
}

/// Remove the copies of daemons that are gone, and nothing else that may be there. One that cannot be removed
/// is in nobody's way.
fn forget(home: &Path) {
    for entry in fs::read_dir(home.join(KEPT))
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        let pid = name.strip_suffix(".new").unwrap_or(&name).parse::<i32>();
        let ours = |pid: i32| pid.unsigned_abs() == std::process::id();
        if pid.is_ok_and(|pid| pid > 0 && (ours(pid) || !store::is_alive(pid))) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// Where files are looked for: first the user's own, then those of the project, then those that come with pefleet.
/// Fails if the copy of the project has gone. Without it, another file would silently take the place of one in there.
fn places(settings: &Settings) -> Result<Vec<&Path>, String> {
    let project = settings.project.dir.as_deref();
    if let Some(dir) = project.filter(|dir| !dir.is_dir()) {
        return Err(format!(
            "the files of the project are gone: {}",
            dir.display()
        ));
    }
    let own = [Some(&*settings.home), project, Some(&*settings.dir)];
    Ok(own.into_iter().flatten().collect())
}

/// Find a file by its name. An absolute path stands for itself.
pub fn find(settings: &Settings, kind: &str, name: &str) -> Option<PathBuf> {
    // `join` puts an absolute path in the place of everything before it.
    let paths = places(settings).ok()?;
    let mut paths = paths.iter().map(|place| place.join(kind).join(name));
    paths.find(|path| path.is_file())
}

/// The files with rules for a step, those of the project and those of the user. All of them count.
pub fn rules(settings: &Settings, step: &str) -> Result<[Vec<PathBuf>; 2], String> {
    places(settings)?;
    let of = |place: Option<&Path>| {
        let paths = ["all", step].map(|name| Some(place?.join("rules").join(format!("{name}.md"))));
        paths
            .into_iter()
            .flatten()
            .filter(|path| path.is_file())
            .collect()
    };
    Ok([
        of(settings.project.dir.as_deref()),
        of(Some(&settings.home)),
    ])
}

/// What the user has in the place of something of the project, or in addition to it, one line each
pub fn own_beside_project(settings: &Settings) -> Vec<String> {
    let Some(project) = &settings.project.dir else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    for kind in KINDS.iter().chain(&["rules"]) {
        let how = if *kind == "rules" {
            "in addition to"
        } else {
            "in place of"
        };
        let mut names = Vec::new();
        names_below(&project.join(kind), Path::new(kind), &mut names);
        names.sort();
        let own = names
            .iter()
            .filter(|name| settings.home.join(name).is_file());
        lines.extend(own.map(|name| format!("yours {how} the project's: {}", name.display())));
    }
    if project.join(project::SETUP).is_file() && !matches!(settings.setup(), Setup::Project(_)) {
        let setup = project::SETUP;
        lines.push(format!(
            "yours in place of the project's: {setup} (PEFLEET_WORKTREE_SETUP)"
        ));
    }
    let names = settings.names_of_project(project).into_iter();
    let own = names.filter(|name| settings.is_own(name));
    lines.extend(own.map(|name| format!("yours in place of the project's: {name}")));
    lines
}

fn names_below(dir: &Path, name: &Path, names: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let (path, name) = (entry.path(), name.join(entry.file_name()));
        if path.is_dir() {
            names_below(&path, &name, names);
        } else {
            names.push(name);
        }
    }
}

/// The JSON documents in a file. `None` if it cannot be read.
pub fn documents(file: &Path) -> Option<Vec<Value>> {
    let bytes = fs::read(file).ok()?;
    let documents = serde_json::Deserializer::from_slice(store::without_mark(&bytes)).into_iter();
    documents.collect::<Result<_, _>>().ok()
}

pub fn is_pipeline_name(name: &str) -> bool {
    let good = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    !name.is_empty() && name.bytes().all(good)
}

/// The names of all pipelines, wherever they come from
pub fn pipelines(settings: &Settings) -> Vec<String> {
    let places = places(settings).unwrap_or_default();
    let places = places.iter().map(|place| place.join("pipelines"));
    let files = places.filter_map(|place| fs::read_dir(place).ok());
    let mut names: Vec<String> = files
        .flatten()
        .flatten()
        .filter(|entry| entry.path().is_file())
        .filter_map(|entry| Some(entry.file_name().to_str()?.strip_suffix(".json")?.into()))
        .filter(|name: &String| is_pipeline_name(name))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The files that a step names, with the directory in which each is looked for
pub fn named(step: &Value) -> Vec<(&'static str, String)> {
    let prompt = Some(get(step, "prompt_file")).filter(|file| !file.is_null());
    let prompts = prompt.map(|file| ("prompts", text(file)));
    let watchers = items(get(step, "watch")).iter();
    let checks = [get(step, "checks"), get(step, "watch_checks")];
    let checks = checks.into_iter().flat_map(items);
    let checks = checks.map(|check| {
        if check.is_string() {
            check
        } else {
            get(check, "run")
        }
    });
    let extensions = watchers
        .chain(checks)
        .map(|name| ("extensions", text(name)));
    prompts.into_iter().chain(extensions).collect()
}

/// The files that goals refer to and that do not exist, one line each. This is checked when a goal is
/// added, because otherwise it would come up hours later.
pub fn missing<'a>(settings: &Settings, goals: impl IntoIterator<Item = &'a Goal>) -> Vec<String> {
    let mut missing = Vec::new();
    for goal in goals {
        if matches!(goal.status(), Status::Done { .. }) {
            continue;
        }
        for step in items(goal.get("steps")) {
            for (kind, name) in named(step) {
                if find(settings, kind, &name).is_none() {
                    let id = goal.id();
                    missing.push(format!("{id}: no such file in {kind}: {name}"));
                }
            }
        }
    }
    missing
}

fn state_path(settings: &Settings, id: &str) -> Option<PathBuf> {
    // The ID comes from a file that people edit, and this directory gets removed.
    let mut parts = Path::new(id).components();
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(name)), None) if name == id => {
            Some(settings.home.join("goals").join(id))
        }
        _ => None,
    }
}

/// The directory where the worker and the checks of a goal keep files that do not belong in the repository
pub fn goal_state(settings: &Settings, id: &str) -> Result<PathBuf, String> {
    let dir = state_path(settings, id).ok_or_else(|| format!("malformed ID: {id}"))?;
    fs::create_dir_all(&dir)
        .map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
    Ok(dir)
}

pub fn remove_goal_state(settings: &Settings, id: &str) {
    if let Some(dir) = state_path(settings, id) {
        let _ = fs::remove_dir_all(dir);
    }
}
