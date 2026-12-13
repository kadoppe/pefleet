//! The files that goals refer to by name, and where pefleet keeps those of a goal.

use std::fs::{self, File};
use std::io::{self, ErrorKind, Read};
use std::path::{Component, Path, PathBuf};

use pefleet_kernel::json::{get, items, text};
use pefleet_kernel::{Goal, Status};
use serde_json::Value;

use crate::settings::Settings;
use crate::store;

const KINDS: [&str; 3] = ["pipelines", "prompts", "extensions"];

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

/// Copy the shipped files for this process, because an upgrade may remove them while it runs. The copy
/// appears as a whole or not at all.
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

/// Find a file by its name: first the user's own, then the one that comes with pefleet. An absolute path
/// stands for itself.
pub fn find(settings: &Settings, kind: &str, name: &str) -> Option<PathBuf> {
    // `join` puts an absolute path in the place of everything before it.
    let own = settings.home.join(kind).join(name);
    let ours = settings.dir.join(kind).join(name);
    [own, ours].into_iter().find(|path| path.is_file())
}

/// The files that a step names, each with the directory it belongs in
pub fn references(step: &Value) -> Vec<(&'static str, String)> {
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

/// The programs that an extension says it needs: `# pefleet-needs: jq gh`
pub fn needs(extension: &Path) -> Vec<String> {
    let lines = declared(extension, "needs").unwrap_or_default();
    let words = lines.iter().flat_map(|line| line.split_whitespace());
    words.map(String::from).collect()
}

/// What an extension says about itself in comments near its beginning, such as `# pefleet-changes: ...`. It is
/// never run to find out, because one that does not know the question would do its work instead.
pub fn declared(extension: &Path, what: &str) -> io::Result<Vec<String>> {
    let mut start = Vec::new();
    File::open(extension)?.take(4096).read_to_end(&mut start)?;
    let start = String::from_utf8_lossy(&start);
    let sign = format!("pefleet-{what}:");
    let comments = start
        .lines()
        .filter_map(|line| line.trim().strip_prefix('#'));
    let lines = comments.filter_map(|line| line.trim_start().strip_prefix(&sign));
    Ok(lines.map(|line| line.trim().into()).collect())
}

/// The user's own pipelines: their names and steps. One that cannot be read is left out, `add` says why.
pub fn own_pipelines(settings: &Settings) -> Vec<(String, Value)> {
    let files = fs::read_dir(settings.home.join("pipelines"));
    let mut files: Vec<PathBuf> = files
        .into_iter()
        .flatten()
        .flatten()
        .map(|file| file.path())
        .collect();
    files.sort();
    let files = files
        .iter()
        .filter(|file| file.extension().is_some_and(|it| it == "json"));
    files
        .filter_map(|file| {
            let name = file.file_stem()?.to_string_lossy().into_owned();
            let steps = serde_json::from_slice(store::without_mark(&fs::read(file).ok()?)).ok()?;
            Some((name, steps))
        })
        .collect()
}

pub fn is_pipeline_name(name: &str) -> bool {
    let good = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    !name.is_empty() && name.bytes().all(good)
}

/// The names of all pipelines, the user's own and those that come with pefleet
pub fn pipelines(settings: &Settings) -> Vec<String> {
    let places = [&settings.home, &settings.dir].map(|place| place.join("pipelines"));
    let files = places.iter().filter_map(|place| fs::read_dir(place).ok());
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

/// The files that goals refer to and that do not exist, one line each. This is checked when a goal is
/// added, because otherwise it would come up hours later.
pub fn missing<'a>(settings: &Settings, goals: impl IntoIterator<Item = &'a Goal>) -> Vec<String> {
    let mut missing = Vec::new();
    for goal in goals {
        if matches!(goal.status(), Status::Done { .. }) {
            continue;
        }
        for (kind, name) in items(goal.get("steps")).iter().flat_map(references) {
            if find(settings, kind, &name).is_none() {
                let id = goal.id();
                missing.push(format!("{id}: no such file in {kind}: {name}"));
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

/// The directory where the worker and the checks of a goal keep files that do not belong in the repository. It may
/// not exist yet.
pub fn goal_state_path(settings: &Settings, id: &str) -> Result<PathBuf, String> {
    state_path(settings, id).ok_or_else(|| format!("malformed ID: {id}"))
}

/// The same, and it exists.
pub fn goal_state(settings: &Settings, id: &str) -> Result<PathBuf, String> {
    let dir = goal_state_path(settings, id)?;
    create_dir(&dir)?;
    Ok(dir)
}

pub fn create_dir(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|error| format!("cannot create {}: {error}", dir.display()))
}

/// Copy what a goal keeps there into a directory that exists. Nothing in the copy leads back to the original: what
/// a link stands for is copied too. The worker may be writing meanwhile, so a file that goes away is left out.
pub fn copy_goal_state(settings: &Settings, id: &str, to: &Path) -> Result<(), String> {
    let from = goal_state_path(settings, id)?;
    copy_content(&from, to, &mut Vec::new(), &|| settings.stopped())
}

/// `above` has the directories that this is in, because a link can lead back to one of them.
fn copy_content(
    from: &Path,
    to: &Path,
    above: &mut Vec<PathBuf>,
    stopped: &dyn Fn() -> bool,
) -> Result<(), String> {
    let failed = |path: &Path, error: io::Error| match error.kind() {
        ErrorKind::NotFound => Ok(()),
        _ => Err(format!("cannot copy {}: {error}", path.display())),
    };
    let (real, entries) = match from
        .canonicalize()
        .and_then(|real| Ok((real, fs::read_dir(from)?)))
    {
        Ok(found) => found,
        Err(error) => return failed(from, error),
    };
    if above.contains(&real) {
        return Ok(());
    }
    above.push(real);
    for entry in entries {
        if stopped() {
            break;
        }
        let entry = entry.map_err(|error| format!("cannot read {}: {error}", from.display()))?;
        let (path, copy) = (entry.path(), to.join(entry.file_name()));
        if path.is_dir() {
            create_dir(&copy)?;
            copy_content(&path, &copy, above, stopped)?;
        } else if path.is_file() {
            fs::copy(&path, &copy)
                .map(drop)
                .or_else(|error| failed(&path, error))?;
        }
    }
    above.pop();
    Ok(())
}

pub fn remove_goal_state(settings: &Settings, id: &str) {
    if let Some(dir) = state_path(settings, id) {
        let _ = fs::remove_dir_all(dir);
    }
}
