//! The extension tests run before review. The doctor tests also check the programs each file needs.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

pub fn check(root: &Path, dir: &str) -> Result<Vec<(PathBuf, String)>, String> {
    let mut found = Vec::new();
    let kinds = fs::read_dir(root.join(dir)).unwrap().flatten();
    // Beside them is a list of settings, and perhaps the .DS_Store of Finder.
    for kind in kinds.filter(|kind| kind.path().is_dir()) {
        for file in fs::read_dir(kind.path()).unwrap().flatten() {
            let about = file.metadata().unwrap();
            if !about.is_file() || about.permissions().mode() & 0o111 == 0 {
                // An example is there to be used, and nothing else is beside them but the .DS_Store of Finder.
                let is_hidden = file.file_name().as_encoded_bytes().starts_with(b".");
                let path = file.path();
                assert!(dir == "extensions" || is_hidden, "{}", path.display());
                continue;
            }
            let text = fs::read_to_string(file.path()).unwrap();
            let heading = text.lines().nth(1);
            let kinds = [
                "# Check: ",
                "# Watcher: ",
                "# A condition for a gate: ",
                "# Tracker: ",
                "# Check of an issue: ",
                "# Follower: ",
                "# For a person: ",
                "# Helper: ",
                "# Review tool: ",
            ];
            // What is in changes/ only helps conditions.
            let valid = heading.is_some_and(|line| {
                kind.file_name() == "changes" || kinds.iter().any(|kind| line.starts_with(kind))
            });
            if !valid {
                let path = file.path();
                let name = path.strip_prefix(root).unwrap().display();
                return Err(format!(
                    "{name}:2: describe the kind of extension on the second line, for example `# Check: the goal adds no TODO.`"
                ));
            }
            found.push((file.path(), text));
        }
    }
    assert!(!found.is_empty(), "there is nothing in {dir}");
    Ok(found)
}
