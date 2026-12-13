//! The files that goals refer to by name, and where pefleet keeps those of a goal.

use std::fs;
use std::path::{Component, Path, PathBuf};

use pefleet_kernel::json::{get, items, text};
use pefleet_kernel::{Goal, Status};

use crate::settings::Settings;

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

/// Find a file by its name: first the user's own, then the one that comes with pefleet. An absolute path
/// stands for itself.
pub fn find(settings: &Settings, kind: &str, name: &str) -> Option<PathBuf> {
    // `join` puts an absolute path in the place of everything before it.
    let own = settings.home.join(kind).join(name);
    let ours = settings.dir.join(kind).join(name);
    [own, ours].into_iter().find(|path| path.is_file())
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
            for (kind, name) in prompts.into_iter().chain(extensions) {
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
