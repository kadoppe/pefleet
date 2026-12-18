//! The copy of a version of the project's files, from git to the place where it is used.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};
use std::process;

use pefleet_kernel::json::items;
use pefleet_kernel::problems::unknown_keys;

use super::{Done, shown, told};
use crate::drivers::git::{Entry, Repo};
use crate::engine::Failure;
use crate::project::{self, File, Found};
use crate::settings::Settings;
use crate::{files, store};

/// A new copy of a version. It goes away unless it is taken.
pub struct Copy {
    dir: PathBuf,
    pub files: Vec<File>,
    /// Those in its `settings.conf`
    pub values: project::Values,
}

impl Copy {
    /// Read the files of a version and write them down. Fails with everything that is wrong with them.
    pub fn new(settings: &Settings, found: &Found) -> Result<Copy, Failure> {
        let git = settings.git_for_project();
        let repo = Repo {
            git: &git,
            dir: &settings.cwd,
        };
        let mut files = match &found.dir {
            Some(tree) => read(repo, tree)?,
            None => Vec::new(),
        };
        if let Some(blob) = &found.include {
            files.push(File {
                path: project::INCLUDE.into(),
                // The version does not say whether it is.
                executable: false,
                content: repo.blob(blob)?,
            });
        }
        let copies = project::copies(&settings.home);
        sweep(&copies);
        let mut copy = Copy {
            dir: copies.join(format!("new-{}", process::id())),
            files,
            values: project::Values::new(),
        };
        fs::create_dir_all(&copy.dir)
            .map_err(|error| format!("cannot create {}: {error}", copy.dir.display()))?;
        let mut wrong = copy.write()?;
        if wrong.is_empty() {
            match settings.values_of_project(&copy.dir) {
                Ok(values) => {
                    wrong.extend(no_such_base(settings, repo, &values));
                    copy.values = values;
                }
                Err(lines) => wrong.extend(lines),
            }
            wrong.extend(copy.problems());
        }
        if wrong.is_empty() {
            return Ok(copy);
        }
        refused(&wrong)
    }

    /// The file with the patterns, if there is one
    pub fn include(&self) -> Option<PathBuf> {
        let path = self.dir.join(project::INCLUDE);
        path.is_file().then_some(path)
    }

    /// Returns what this file system cannot hold as it is.
    fn write(&self) -> Result<Vec<String>, Failure> {
        let mut wrong = Vec::new();
        let mut made = BTreeSet::new();
        let twice = |path: &Path| {
            format!(
                "{}: this file system takes the name for that of another file",
                shown(&path.to_string_lossy())
            )
        };
        for file in &self.files {
            let path = Path::new(&file.path);
            let above: Vec<&Path> = path.ancestors().skip(1).collect();
            for dir in above.into_iter().rev().filter(|dir| *dir != Path::new("")) {
                if made.insert(dir.to_path_buf()) {
                    match fs::create_dir(self.dir.join(dir)) {
                        Ok(()) => {}
                        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                            wrong.push(twice(dir));
                        }
                        Err(error) => return cannot_write(path, &error),
                    }
                }
            }
            // Nobody should edit it by mistake. The directories stay as usual, or removing them would be a trouble.
            let mode = if file.executable { 0o555 } else { 0o444 };
            let mut options = OpenOptions::new();
            options.write(true).create_new(true).mode(mode);
            let written = options.open(self.dir.join(path));
            match written.and_then(|mut to| to.write_all(&file.content)) {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::AlreadyExists => wrong.push(twice(path)),
                Err(error) => return cannot_write(path, &error),
            }
        }
        Ok(wrong)
    }

    /// What pefleet would do wrong, or would do with something that nobody could see from the names
    fn problems(&self) -> Vec<String> {
        let mut wrong = Vec::new();
        let tops = self
            .files
            .iter()
            .filter_map(|file| file.path.split('/').next());
        let tops: BTreeSet<&str> = tops.collect();
        let single = [project::SETTINGS, project::SETUP, project::INCLUDE];
        for name in single.into_iter().chain(project::DIRS) {
            // On macOS, `Setup` would be used as `setup`, but be listed under another heading.
            if self.dir.join(name).exists() && !tops.contains(name) {
                wrong.push(format!("{name}: it has to be written exactly like this"));
            }
        }
        for name in single {
            if self.dir.join(name).is_dir() {
                wrong.push(format!("{name}: it has to be a file"));
            }
        }
        for file in &self.files {
            if file.path == project::SETUP && !file.executable {
                wrong.push(format!(
                    "{0}: it has to be executable (git update-index --chmod=+x {1}/{0})",
                    project::SETUP,
                    project::DIR
                ));
            }
            let Some(name) = file.path.strip_prefix("pipelines/") else {
                continue;
            };
            // Any other name that could be found under that of a pipeline
            if let Some(name) = name
                .strip_suffix(".json")
                .filter(|name| files::is_pipeline_name(name))
            {
                wrong.extend(self.pipeline_problems(name));
            } else if !name.is_ascii() || name.to_ascii_lowercase().ends_with(".json") {
                wrong.push(format!(
                    "{}: the name of a pipeline has only small letters, digits and -",
                    shown(&file.path)
                ));
            }
        }
        wrong
    }

    fn pipeline_problems(&self, name: &str) -> Vec<String> {
        let path = format!("pipelines/{name}.json");
        let documents = files::documents(&self.dir.join(&path)).unwrap_or_default();
        let [steps] = &documents[..] else {
            return vec![format!("{path}: it cannot be read as JSON")];
        };
        if steps.is_object() {
            // Its steps would change with the pefleet of each person, without another allow.
            return vec![format!(
                "{path}: only a pipeline of your own can have a base. One of the project has to be a list of all of its steps"
            )];
        }
        if !steps.is_array() {
            return vec![format!("{path}: it has to be a list of steps")];
        }
        // Such a name would lead to a file that is not among those that are shown.
        let outside = |name: &String| {
            let mut parts = Path::new(name).components();
            parts.any(|part| !matches!(part, Component::Normal(_) | Component::CurDir))
        };
        let names = items(steps).iter().flat_map(files::references);
        let names = names.filter(|(_, name)| outside(name));
        let outside = names
            .map(|(_, name)| format!("{path}: a file outside of the directory: {}", shown(&name)));
        // `add` would refuse the pipeline, and then everybody would hear of it only after allowing it.
        let unknown = unknown_keys(steps).into_iter().map(|why| {
            let why = shown(&why);
            format!("{path}: {why}. Such a key is misspelled, or needs a newer pefleet")
        });
        outside.chain(unknown).collect()
    }

    /// Give it the name under which it is used.
    pub fn take(self, home: &Path, version: &str, expected: &BTreeMap<String, String>) -> Done {
        exactly(&self.dir, expected)?;
        let place = project::copies(home).join(version);
        // The same version with other files, which somebody has changed since
        if exactly(&place, expected).is_ok() {
            return Ok(());
        }
        let failed = |error| format!("cannot replace {}: {error}", place.display());
        let old = self.dir.with_extension("old");
        match fs::rename(&place, &old) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(failed(error).into()),
            _ => {}
        }
        fs::rename(&self.dir, &place).map_err(failed)?;
        let _ = fs::remove_dir_all(&old);
        Ok(())
    }
}

/// Are these the files, and no others at all?
fn exactly(dir: &Path, expected: &BTreeMap<String, String>) -> Result<(), String> {
    project::unchanged(dir, expected)?;
    let names = project::names_below(dir, ".");
    let mut names = names.iter().filter_map(|name| name.strip_prefix("./"));
    match names.find(|name| !expected.contains_key(*name)) {
        Some(name) => {
            let path = dir.join(name);
            Err(format!(
                "{} has come into the copy. Try again",
                path.display()
            ))
        }
        None => Ok(()),
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// With a base that does not exist, nobody would ever hear of the next version.
fn no_such_base(settings: &Settings, repo: Repo, values: &project::Values) -> Option<String> {
    let base = values.get(project::BASE)?.to_string_lossy();
    if settings.is_own(project::BASE) || repo.lead(&base).ok()??.commit.is_some() {
        return None;
    }
    Some(format!(
        "{}: there is no {base} in this repository. Fetch it, or set {} in {} if it has another name here",
        project::SETTINGS,
        project::BASE,
        settings.home.join("pefleet.conf").display()
    ))
}

fn cannot_write<T>(path: &Path, error: &io::Error) -> Result<T, Failure> {
    told(format!(
        "cannot write a copy of {}: {error}",
        path.display()
    ))
}

fn refused<T>(wrong: &[String]) -> Result<T, Failure> {
    let wrong = wrong.join("\n  ");
    told(format!(
        "this version of {} cannot be used, so it cannot be allowed:\n  {wrong}",
        project::DIR
    ))
}

/// Remove what an `allow` has left that was ended before its answer.
fn sweep(copies: &Path) {
    for entry in fs::read_dir(copies).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let pid = name
            .strip_prefix("new-")
            .map(|name| name.trim_end_matches(".old"));
        let pid = pid.and_then(|pid| pid.parse::<i32>().ok());
        let ours = |pid: i32| pid.unsigned_abs() == process::id();
        if pid.is_some_and(|pid| pid > 0 && (ours(pid) || !store::is_alive(pid))) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// The files of the directory, as they were committed
fn read(repo: Repo, tree: &str) -> Result<Vec<File>, Failure> {
    let cannot = |why| format!("cannot read {} as a directory:\n{why}", project::DIR);
    let entries = repo.tree_files(tree).map_err(cannot)?;
    let mut wrong = Vec::new();
    let mut files = Vec::new();
    for Entry { mode, id, path } in entries {
        let name = path.to_string_lossy().into_owned();
        let plain =
            path.to_str().is_some() && name.split('/').all(|part| !["", ".", ".."].contains(&part));
        let executable = match &*mode {
            "100644" | "100664" => false,
            "100755" => true,
            _ => {
                wrong.push(format!(
                    "{}: links and submodules do not work here",
                    shown(&name)
                ));
                continue;
            }
        };
        if name.split('/').next() == Some(project::INCLUDE) {
            wrong.push(format!(
                "{0}: it belongs to the top of the repository, not into {1}",
                project::INCLUDE,
                project::DIR
            ));
            continue;
        }
        if !plain {
            wrong.push(format!("{}: malformed name", shown(&name)));
            continue;
        }
        files.push(File {
            path: name,
            executable,
            content: repo.blob(&id)?,
        });
    }
    if wrong.is_empty() {
        Ok(files)
    } else {
        refused(&wrong)
    }
}
