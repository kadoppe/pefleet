use super::object::text;
use serde_json::Value;
use std::path::{Path, PathBuf};
/// How the view calls each goal of a queue
pub fn in_queue(queue: &str, goal: &str) -> String {
    format!("{queue}/{goal}")
}
fn is_alone(name: &str, all: &[String]) -> bool {
    all.iter().filter(|other| *other == name).count() == 1
}

/// A name for each queue: that of its project. If several have the same one, as much of the path before it as it takes
/// comes first, and of two queues in one project, the one at an unusual place has that place behind it.
pub fn whole_names(objects: &[&Value]) -> Vec<String> {
    let name = |at: usize| text(&objects[at]["queue"], "name");
    let home = |at: usize| text(&objects[at]["queue"], "home");
    let all = 0..objects.len();
    let places: Vec<(PathBuf, String)> = all.clone().map(|at| place(name(at), home(at))).collect();
    let longer = |at: usize, parts: usize| -> PathBuf {
        let dir: Vec<_> = places[at].0.iter().collect();
        dir[dir.len().saturating_sub(parts)..].iter().collect()
    };
    let told_apart = |at: usize| {
        let same = all.clone();
        let same = same.filter(|other| *other != at && name(*other) == name(at));
        let (beside, elsewhere): (Vec<usize>, Vec<usize>) =
            same.partition(|other| places[*other].0 == places[at].0);
        let is_enough = |parts: &usize| {
            let own = longer(at, *parts);
            elsewhere.iter().all(|other| longer(*other, *parts) != own)
        };
        let most = home(at).matches('/').count() + 1;
        let mut long = match (2..=most).find(is_enough) {
            _ if elsewhere.is_empty() => name(at).to_string(),
            Some(parts) => longer(at, parts).to_string_lossy().into_owned(),
            None => home(at).to_string(),
        };
        let rest = &places[at].1;
        if !beside.is_empty() && !rest.is_empty() {
            long = format!("{long}/{rest}");
        }
        long
    };
    let long: Vec<String> = all.clone().map(told_apart).collect();
    all.map(|at| match is_alone(&long[at], &long) {
        true => long[at].clone(),
        // Nothing but the path is left, if the object has one.
        false if home(at).is_empty() => long[at].clone(),
        false => home(at).into(),
    })
    .collect()
}

/// The directory of the project of this name, and where the queue is in there. That is empty for the usual place.
fn place(name: &str, home: &str) -> (PathBuf, String) {
    let home = Path::new(home);
    let is_hidden = |dir: &Path| {
        let name = dir.file_name().unwrap_or_default();
        name.to_string_lossy().starts_with('.')
    };
    let mut dirs = home.ancestors().filter(|dir| dir.ends_with(name));
    let nearest = dirs.clone().next();
    // In `pefleet/.local/pefleet`, the project is the first one.
    let dir = dirs.find(|dir| !dir.parent().is_some_and(is_hidden));
    let Some(dir) = dir.or(nearest).filter(|_| !name.is_empty()) else {
        // The queue is kept outside of its project.
        let last = home.file_name().unwrap_or_default();
        return (name.into(), last.to_string_lossy().into_owned());
    };
    let rest = home.strip_prefix(dir).unwrap_or(home);
    let above = rest.parent().filter(|above| *above != Path::new(""));
    let rest = match above {
        _ if rest == Path::new(".pefleet") => Path::new(""),
        Some(above) if rest.ends_with("pefleet") => above,
        _ => rest,
    };
    (dir.into(), rest.to_string_lossy().into_owned())
}
