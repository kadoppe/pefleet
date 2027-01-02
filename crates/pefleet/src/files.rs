//! The files that goals refer to by name, and where pefleet keeps those of a goal.

use std::fmt;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read};
use std::path::{Component, Path, PathBuf};

use pefleet_kernel::json::{get, items, text};
use pefleet_kernel::text::visible;
use pefleet_kernel::{Goal, Status};
use serde_json::Value;

use crate::drivers::program::{Program, quoted};
use crate::drivers::terminals;
use crate::project;
use crate::settings::{Settings, Setup};
use crate::store;

pub const KINDS: [&str; 3] = ["pipelines", "prompts", "extensions"];
/// What the person has written for the session that looks after the queue, and for no worker
pub const NOTES: &str = "orchestrator.md";
pub const WORKER_NOTES: &str = "notes.md";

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

/// Does this command go by what the daemon that runs has kept? A daemon may be older than this executable. What a
/// command does for a goal has to fit what the daemon does with it, so both use the same files. But `run` becomes the
/// next daemon, as what `start` starts does, and the one that still runs may be about to end. `allow` decides for the next one too.
/// And `extension` does nothing for a goal. It needs files that say what they change, and those of an older version do not.
pub fn go_with_daemon(command: Option<&str>) -> bool {
    !command.is_some_and(|command| ["run", "start", "allow", "extension"].contains(&command))
}

pub(crate) const MONITOR_READER: &str = "monitor-reader.json";

/// Copy the shipped files for this process, because an upgrade may remove them while it runs, and those of the
/// project, because the person may allow another version. The copy appears as a whole or not at all.
pub fn keep(settings: &Settings, reader: &Value) -> Result<PathBuf, String> {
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
        if let Some(repo) = &settings.project.repo {
            project::keep_repo(&unfinished, repo).map_err(|error| failed(&copies, error))?;
        }
    }
    let path = unfinished.join(MONITOR_READER);
    fs::write(&path, reader.to_string()).map_err(|error| failed(&path, error))?;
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

/// The file with the PID of the daemon, as long as it runs
pub fn pid_file(home: &Path) -> PathBuf {
    home.join("daemon.pid")
}

/// The file that the daemon keeps locked. [`crate::daemon`] says what both are for.
pub fn lock_file(home: &Path) -> PathBuf {
    home.join("daemon.lock")
}

/// The PID in a file. 0 and negative numbers stand for groups of processes, so they are none.
pub fn read_pid(path: &Path) -> Option<i32> {
    let pid = fs::read_to_string(path).ok()?;
    pid.trim().parse().ok().filter(|pid| *pid > 0)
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
    places_of(settings, kind, name).into_iter().next()
}

/// Every file with this name. The first one counts, in place of the others.
pub fn places_of(settings: &Settings, kind: &str, name: &str) -> Vec<PathBuf> {
    // `join` puts an absolute path in the place of everything before it.
    let places = places(settings).unwrap_or_default();
    let paths = places.iter().map(|place| place.join(kind).join(name));
    let mut paths: Vec<PathBuf> = paths.filter(|path| path.is_file()).collect();
    paths.dedup();
    paths
}

pub(crate) fn rule_names(step: &str) -> [String; 2] {
    ["all", step].map(|name| format!("{name}.md"))
}

/// The files with rules for a step, those of the project and those of the user. All of them count.
pub fn rules(settings: &Settings, step: &str) -> Result<[Vec<PathBuf>; 2], String> {
    places(settings)?;
    let of = |place: Option<&Path>| {
        let paths = rule_names(step).map(|name| Some(place?.join("rules").join(name)));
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

/// The notes for whoever looks after the queue, if there are any. pefleet only says where they are, and the skills say who
/// reads them. A project cannot bring any: that session may approve and push, and takes them for the person's own words.
pub fn notes(settings: &Settings) -> Option<PathBuf> {
    Some(settings.home.join(NOTES)).filter(|path| path.is_file())
}

/// What the user has in the place of something of the project, or in addition to it, one line each
pub fn own_beside_project(settings: &Settings) -> Vec<String> {
    let Some(project) = &settings.project.dir else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    for kind in project::DIRS {
        let how = if kind == "rules" {
            "in addition to"
        } else {
            "in place of"
        };
        let names = project::names_below(project, kind).into_iter();
        let own = names.filter(|name| settings.home.join(name).is_file());
        lines.extend(own.map(|name| format!("yours {how} the project's: {name}")));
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

/// The JSON documents in a file. `None` if it cannot be read.
pub fn documents(file: &Path) -> Option<Vec<Value>> {
    let bytes = fs::read(file).ok()?;
    let documents = serde_json::Deserializer::from_slice(store::without_mark(&bytes)).into_iter();
    documents.collect::<Result<_, _>>().ok()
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
        .chain(items(get(step, "approve_if")))
        .map(|name| ("extensions", text(name)));
    prompts.into_iter().chain(extensions).collect()
}

/// What an extension says it needs, one word each: `# pefleet-needs: jq gh pefleet>=0.6`. [`Settings::tool`] knows what
/// a word means.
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

/// Something that a goal cannot use
pub struct Flaw {
    pub why: String,
    /// What a person can do about it, if there is one way
    pub repair: Option<String>,
}

impl fmt::Display for Flaw {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.why)?;
        match &self.repair {
            Some(repair) => write!(f, ". Repair: {repair}"),
            None => Ok(()),
        }
    }
}

/// The files and terminals that goals refer to and that do not exist, and extensions that cannot be executed. This is
/// checked when a goal is added, because otherwise it would come up hours later.
pub fn missing<'a>(settings: &Settings, goals: impl IntoIterator<Item = &'a Goal>) -> Vec<Flaw> {
    let mut missing = Vec::new();
    for goal in goals {
        // Also if it is done: its worker may still be there for its watchers.
        if let Some(name) = goal.text("backend")
            && terminals::find(name).is_none()
        {
            let (id, all) = (goal.id(), terminals::names(" "));
            missing.push(Flaw {
                why: format!("{id}: there is no terminal called {name} (use one of: {all})"),
                repair: None,
            });
        }
        if matches!(goal.status(), Status::Done { .. }) {
            continue;
        }
        for (kind, name) in items(goal.get("steps")).iter().flat_map(references) {
            let id = goal.id();
            let Some(path) = find(settings, kind, &name) else {
                let looked = looked(settings, kind, &name);
                missing.push(Flaw {
                    why: format!("{id}: no such file in {kind}: {}{looked}", visible(&name)),
                    repair: None,
                });
                continue;
            };
            if kind == "extensions" && !is_executable(&path) {
                missing.push(Flaw {
                    why: format!("{id}: not executable: {name}"),
                    repair: Some(make_executable(settings, &path)),
                });
            }
        }
    }
    missing
}

/// Where a file was looked for in vain, in brackets
fn looked(settings: &Settings, kind: &str, name: &str) -> String {
    if let Err(why) = places(settings) {
        return format!(" ({why})");
    }
    if Path::new(name).is_absolute() {
        return String::new();
    }
    let own = settings.home.join(kind);
    let project = match settings.project.dir {
        Some(_) => ", in those of the project",
        None => "",
    };
    format!(
        " (looked in {}{project} and in those that come with pefleet)",
        own.display()
    )
}

pub fn is_executable(path: &Path) -> bool {
    Program::new(path).find().is_some()
}

/// How a person can make an extension executable
pub fn make_executable(settings: &Settings, path: &Path) -> String {
    match origin(settings, "extensions", path) {
        // The copy has to stay as it was allowed.
        Some((Origin::Project, name)) => format!(
            "git update-index --chmod=+x {}/extensions/{}, commit that to the base branch, and use allow",
            project::DIR,
            name.display()
        ),
        _ => format!("chmod +x {}", quoted(path)),
    }
}

/// An extension as a message names it. Where the copies of pefleet are says nothing to a person.
pub fn called(settings: &Settings, path: &Path) -> String {
    let Some((origin, name)) = origin(settings, "extensions", path) else {
        return path.display().to_string();
    };
    let whose = match origin {
        Origin::Own => "",
        Origin::Project => " of the project",
        Origin::Shipped => " of pefleet",
    };
    format!("extensions/{}{whose}", name.display())
}

/// A file of any kind as a person knows it, with whose it is, such as `rules/all.md of the project`
pub fn described(settings: &Settings, kind: &str, path: &Path) -> String {
    let Some((origin, name)) = origin(settings, kind, path) else {
        return path.display().to_string();
    };
    let whose = match origin {
        Origin::Own => ", yours",
        Origin::Project => " of the project",
        Origin::Shipped => " of pefleet",
    };
    format!("{kind}/{}{whose}", name.display())
}

/// Whose file that is, as in "in place of pefleet's"
pub fn whose(settings: &Settings, kind: &str, path: &Path) -> &'static str {
    match origin(settings, kind, path) {
        Some((Origin::Project, _)) => "the project's",
        Some((Origin::Shipped, _)) => "pefleet's",
        Some((Origin::Own, _)) | None => "yours",
    }
}

/// Is this a file of the person's own, in `$PEFLEET_HOME`, and not of the project or of pefleet?
pub fn is_own(settings: &Settings, kind: &str, path: &Path) -> bool {
    matches!(origin(settings, kind, path), Some((Origin::Own, _)))
}

/// Where a person can correct a pipeline
pub fn correct_pipeline(settings: &Settings, path: &Path) -> String {
    match origin(settings, "pipelines", path) {
        // The copy has to stay as it was allowed.
        Some((Origin::Project, name)) => format!(
            "in {}/pipelines/{}, commit that to the base branch, and use allow",
            project::DIR,
            name.display()
        ),
        _ => "in the file".into(),
    }
}

/// Who a file comes from
enum Origin {
    Own,
    Project,
    Shipped,
}

/// The name that goals use comes with it. `None` for a file that is in none of the places.
fn origin<'a>(settings: &Settings, kind: &str, path: &'a Path) -> Option<(Origin, &'a Path)> {
    let below = |dir: &Path| path.strip_prefix(dir.join(kind)).ok();
    let project = settings.project.dir.as_deref().and_then(below);
    let project = project.map(|name| (Origin::Project, name));
    let own = || below(&settings.home).map(|name| (Origin::Own, name));
    let shipped = || below(&settings.dir).map(|name| (Origin::Shipped, name));
    project.or_else(own).or_else(shipped)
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

/// The same for the kernel, which puts in the ID
pub fn goal_state_pattern(home: &Path) -> String {
    let dir = home.join("goals").join("{{id}}");
    dir.to_string_lossy().into_owned()
}

/// The same, and it exists.
pub fn goal_state(settings: &Settings, id: &str) -> Result<PathBuf, String> {
    let dir = goal_state_path(settings, id)?;
    create_dir(&dir)?;
    Ok(dir)
}

/// Keep the instruction even if the sender dies or the terminal gives no answer.
/// Hold the file until delivery ends so two senders cannot paste into the same input line.
pub fn record_instruction(settings: &Settings, goal: &Goal, text: &str) -> Result<File, String> {
    use std::io::Write;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    let dir = goal_state_path(settings, goal.id())?;
    let path = dir.join(WORKER_NOTES);
    let append = || -> io::Result<File> {
        for parent in [settings.home.join("goals"), dir] {
            match fs::create_dir(&parent) {
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                    if !parent.symlink_metadata()?.is_dir() {
                        return Err(io::Error::other("expected a directory without links"));
                    }
                }
                result => result?,
            }
        }
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&path)?;
        let info = file.metadata()?;
        if !info.is_file() || info.nlink() != 1 {
            return Err(io::Error::other("expected a regular file without links"));
        }
        crate::flock::flock(&file, libc::LOCK_EX | libc::LOCK_NB).map_err(|error| {
            if error.kind() == ErrorKind::WouldBlock {
                io::Error::other(
                    "another sender is using the notes. Try again when it has finished",
                )
            } else {
                error
            }
        })?;
        let step = goal.step_name();
        file.write_all(
            format!("\n\nAdditional instructions for {step} (delivery requested)\n\n{text}\n")
                .as_bytes(),
        )?;
        Ok(file)
    };
    append().map_err(|e| format!("cannot append to {}: {e}", path.display()))
}

/// What is left of a goal in the directory with its files, after it has left the queue
enum Left {
    Nothing,
    /// The entry of the goal, as pefleet has written it down
    Entry(PathBuf, Option<i64>),
    /// A file of that name that is not from pefleet
    Other(PathBuf),
}

fn left_of(settings: &Settings, id: &str) -> Left {
    let Some(dir) = state_path(settings, id) else {
        return Left::Nothing;
    };
    let file = dir.join("goal.json");
    let found = match fs::read(&file) {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes).unwrap_or_default(),
        // A file that cannot be read is there.
        Err(error) if error.kind() != ErrorKind::NotFound => Value::Null,
        Err(_) => return Left::Nothing,
    };
    if found["id"] == id && found["status"] == "done" {
        Left::Entry(
            file,
            found["done_at"]
                .as_i64()
                .max(found["marked_by_human_at"].as_i64()),
        )
    } else {
        Left::Other(file)
    }
}

/// The directory with the files of a goal that has left the queue after it was over, if there is one
pub fn left_behind(settings: &Settings, id: &str) -> Option<PathBuf> {
    match left_of(settings, id) {
        Left::Entry(file, _) => file.parent().map(Path::to_path_buf),
        Left::Nothing | Left::Other(_) => None,
    }
}

/// A saved result can belong to an earlier goal of the same name.
pub fn saved_result(settings: &Settings, id: &str, at: i64) -> Option<PathBuf> {
    match left_of(settings, id) {
        Left::Entry(file, Some(done)) if done == at => Some(file),
        _ => None,
    }
}

/// Write down the entry of a goal that leaves the queue. Readers never see half of it.
pub fn keep_entry(settings: &Settings, goal: &Goal) -> Result<(), String> {
    let id = goal.id();
    if let Left::Other(file) = left_of(settings, id) {
        return Err(format!("{} is not from pefleet", file.display()));
    }
    let file = goal_state(settings, id)?.join("goal.json");
    let new = file.with_extension(format!("json.tmp.{}", std::process::id()));
    let text = serde_json::to_string_pretty(goal.json()).map_err(|error| error.to_string())?;
    fs::write(&new, format!("{text}\n"))
        .and_then(|()| fs::rename(&new, &file))
        .map_err(|error| {
            let _ = fs::remove_file(&new);
            format!("cannot write {}: {error}", file.display())
        })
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

/// The files of a goal itself. What its workers have reported is for [`remove_reports`], because some terminals find a
/// worker by that.
pub fn remove_goal_state(settings: &Settings, id: &str) {
    if let Some(dir) = state_path(settings, id) {
        let _ = fs::remove_dir_all(dir);
    }
}

/// Where the reviews of a goal are written down that a person has opened
pub fn reviews_path(settings: &Settings, id: &str) -> Result<PathBuf, String> {
    goal_state_path(settings, id)?;
    Ok(settings.home.join("reviews").join(id))
}

/// Not together with the files of the goal, which belong to its worker. A review that is still open ends by itself.
pub fn remove_reviews(settings: &Settings, id: &str) {
    if let Ok(dir) = reviews_path(settings, id) {
        let _ = fs::remove_dir_all(dir);
    }
}

/// What the workers of a goal have reported. One that still runs goes on without it.
pub fn remove_reports(settings: &Settings, id: &str) {
    if state_path(settings, id).is_some() {
        let _ = fs::remove_dir_all(settings.workers().join(id));
    }
}

pub(crate) const TAKING: &str = ".taking.";

/// Which process has this file, and its name before that. `None` if it is no claim.
pub(crate) fn claimed_by(file: &str) -> Option<(u32, &str)> {
    let (pid, name) = file.strip_prefix(TAKING)?.split_once('.')?;
    let pid = pid.parse().ok().filter(|pid| *pid > 0)?;
    (name.ends_with(".json") && !name.starts_with('.')).then_some((pid, name))
}

pub(crate) fn inbox_verdict(goal: &str, since: i64) -> String {
    format!("inbox-{goal}-{since}.json")
}

/// Only the round holding this claim can associate a direct verdict with
/// the displayed revision. Never consult the next file at the same stop.
pub(crate) fn claimed_answer(
    dir: &Path,
    event: &pefleet_kernel::Event,
    at: i64,
) -> Option<(String, String)> {
    use pefleet_kernel::Event;
    let (goal, stop, by, approve) = match event {
        Event::Approve {
            goal,
            stop: Some(stop),
            by,
            ..
        } => (goal, stop, by, true),
        Event::Reject {
            goal,
            stop: Some(stop),
            by,
            ..
        } => (goal, stop, by, false),
        _ => return None,
    };
    let name = inbox_verdict(goal, stop.since.as_i64()?);
    if by.via != format!("verdict:{name}") {
        return None;
    }
    let path = dir.join(format!("{TAKING}{}.{name}", std::process::id()));
    let metadata = path.symlink_metadata().ok()?;
    if !metadata.is_file() || metadata.len() > 2 * 1024 * 1024 {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let v: Value = serde_json::from_slice(&bytes).ok()?;
    if !matches!(
        (approve, v["verdict"].as_str()),
        (true, Some("approve" | "proposal-approve")) | (false, Some("reject" | "proposal-reject"))
    ) || v["source"] != pefleet_kernel::event::INBOX
        || v["goal"] != *goal
        || v["gate"] != stop.gate
        || v["since"] != stop.since
        || v["inbox_saved_at"] != at
        || v["inbox_text"].is_string()
    {
        return None;
    }
    Some((
        crate::queues::digest(bytes),
        v["card_revision"].as_str()?.to_owned(),
    ))
}

/// Under the cards lock a new inbox verdict cannot appear. A round
/// may still rename an existing one, so check both names.
pub(crate) fn has_verdict(dir: &Path, goal: &str, since: i64) -> io::Result<bool> {
    let name = inbox_verdict(goal, since);
    let path = dir.join(&name);
    if path.try_exists()? {
        return Ok(true);
    }
    let entries = match fs::read_dir(dir) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        other => other?,
    };
    for entry in entries {
        if claimed_by(&entry?.file_name().to_string_lossy()).is_some_and(|(_, n)| n == name) {
            return Ok(true);
        }
    }
    path.try_exists()
}
