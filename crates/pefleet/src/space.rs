//! How much room there is on the disks that goals use. Whether that is enough is a rule of the kernel.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use pefleet_kernel::disk::Room;
use pefleet_kernel::{Queue, Status};

use crate::settings::Settings;

/// The disk with the least room. `None` if the person does not want to know, or if the system does not say.
pub fn least(settings: &Settings, queue: &Queue) -> Option<Room> {
    if settings.kernel.min_free == 0 {
        return None;
    }
    // Most are on the same disk, whose free space changes while this asks. So only the first one of each disk counts.
    let mut known = BTreeSet::new();
    let spaces = places(settings, queue).into_iter().filter_map(|path| {
        let space = settings.disk.space(&path)?;
        known.insert(space.disk).then(|| Room {
            path: path.to_string_lossy().into_owned(),
            free: space.free,
        })
    });
    spaces.min_by_key(|room| room.free)
}

/// Where the queue is, and where the goals work that are not done. Not the directory for temporary files: it is often
/// on the same disk, and otherwise small on purpose, so that the limit would not fit it.
fn places(settings: &Settings, queue: &Queue) -> Vec<PathBuf> {
    let absolute = |path: &Path| settings.cwd.join(path);
    let workspace = settings.workspace();
    let mut places = vec![absolute(&settings.home)];
    places.extend(settings.queue.parent().map(absolute));
    places.push(absolute(&workspace.root(&settings.cwd)));
    let open = queue.goals().iter();
    let open = open.filter(|goal| !matches!(goal.status(), Status::Done { .. }));
    places.extend(open.map(|goal| match goal.text("worktree") {
        Some(worktree) => absolute(Path::new(worktree)),
        None => absolute(&workspace.root(&absolute(Path::new(goal.text("cwd").unwrap_or("."))))),
    }));
    let mut seen = BTreeSet::new();
    places.retain(|place| seen.insert(place.clone()));
    places
}
