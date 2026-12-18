//! The files that a project brings for everybody who works on it: `.pefleet-project`, as committed on the base branch,
//! and `.worktreeinclude` beside it, which other tools read too. They are programs, instructions to agents, and names of
//! files that agents get to see. So pefleet uses only a copy that the person has allowed, until they allow another one.
//!
//! A version is the ID of the git tree, which changes with every byte, name and executable bit in the directory, and
//! that of the file, as in `TREE+BLOB`. What does not exist is left out. The copies are in `project/<version>/` in the directory of the queue, and `project/allowed.json` says which one counts.
//! To use it, git is not needed. Git only tells whether there is a new one.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io::{self, ErrorKind};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process;

use pefleet_kernel::Time;
use pefleet_kernel::json::{get, int};
use serde_json::{Value, json};

use crate::drivers::git::{Entry, Repo, is_outside};

/// In the repository
pub const DIR: &str = ".pefleet-project";
pub const SETTINGS: &str = "settings.conf";
pub const SETUP: &str = "setup";
/// At the top of the repository, and beside the others in a copy
pub const INCLUDE: &str = ".worktreeinclude";

/// In the directory of the queue, and in what a daemon keeps
const COPIES: &str = "project";
const RECORD: &str = "allowed.json";
/// Beside the copy that a daemon keeps: the repository for which it was allowed
const REPO: &str = "repo";

pub fn copies(home: &Path) -> PathBuf {
    home.join(COPIES)
}

/// The files of the project, as far as this process uses them
#[derive(Clone, Debug, Default)]
pub struct InUse {
    /// `PEFLEET_PROJECT`. If it is off, the project does not count at all.
    pub on: bool,
    /// The copy. Its name is the version.
    pub dir: Option<PathBuf>,
    /// The repository for which it was allowed, as in [`Allowed`]
    pub repo: Option<PathBuf>,
    /// Why there should be one, but cannot be used
    pub broken: Option<String>,
}

// --- What has been allowed --------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Allowed {
    /// `None` if the person has agreed that the project has no such files any more
    pub version: Option<String>,
    /// The base branch, as it was called then
    pub reference: String,
    pub commit: String,
    /// The directory that all working trees of the repository share
    pub repo: PathBuf,
    pub at: Time,
    /// What each file was like, to notice when a copy has been changed by mistake. It is no protection against
    /// somebody who wants to change one: they could change this record as well.
    pub files: BTreeMap<String, String>,
}

impl Allowed {
    /// `None` if nothing has been allowed yet
    pub fn read(home: &Path) -> Result<Option<Allowed>, String> {
        let path = copies(home).join(RECORD);
        let cannot = |why: String| format!("cannot read {}: {why}", path.display());
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(cannot(error.to_string())),
        };
        let json: Value =
            serde_json::from_slice(&bytes).map_err(|error| cannot(error.to_string()))?;
        Allowed::from_json(&json)
            .map(Some)
            .ok_or_else(|| cannot("something is missing in it".into()))
    }

    fn from_json(json: &Value) -> Option<Allowed> {
        let string = |key| get(json, key).as_str().map(String::from);
        // Without the key, nobody has said anything about the version. And it becomes part of a path.
        let version = match json.get("version")? {
            Value::Null => None,
            version => Some(version.as_str().filter(|text| is_version(text))?.into()),
        };
        let files = get(json, "files").as_object()?.iter();
        let files = files.map(|(path, print)| Some((path.clone(), print.as_str()?.into())));
        Some(Allowed {
            version,
            reference: string("ref")?,
            commit: string("commit")?,
            repo: string("repo")?.into(),
            at: int(get(json, "at")),
            files: files.collect::<Option<_>>()?,
        })
    }

    /// Replace the record as a whole.
    pub fn write(&self, home: &Path) -> Result<(), String> {
        let path = copies(home).join(RECORD);
        let json = json!({
            "version": self.version,
            "ref": self.reference,
            "commit": self.commit,
            "repo": self.repo.to_string_lossy(),
            "at": self.at,
            "files": self.files,
        });
        let new = path.with_extension(format!("json.{}", process::id()));
        let written = fs::write(&new, format!("{json:#}\n")).and_then(|()| fs::rename(&new, &path));
        written.map_err(|error| {
            let _ = fs::remove_file(&new);
            format!("cannot write {}: {error}", path.display())
        })
    }

    /// The copy, if it is still what was allowed
    pub fn copy(&self, home: &Path) -> Result<Option<PathBuf>, String> {
        let Some(version) = &self.version else {
            return Ok(None);
        };
        let dir = copies(home).join(version);
        unchanged(&dir, &self.files)?;
        Ok(Some(dir))
    }

    /// Or only the file beside it?
    fn has_dir(&self) -> bool {
        self.files.keys().any(|name| name != INCLUDE)
    }

    pub fn names(&self) -> Names {
        Names {
            dir: self.has_dir(),
            include: self.files.contains_key(INCLUDE),
        }
    }

    /// As JSON would give it back, for a path that is not UTF-8
    fn is_for(&self, repo: &Path) -> bool {
        self.repo.to_string_lossy() == repo.to_string_lossy()
    }
}

pub fn is_version(text: &str) -> bool {
    let is_id =
        |id: &str| [40, 64].contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit());
    text.split('+').count() <= 2 && text.split('+').all(is_id)
}

/// What a message is about: the directory, the file, or both
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Names {
    pub dir: bool,
    pub include: bool,
}

impl Names {
    /// With the verb after it
    pub fn with(self, one: &str, two: &str) -> String {
        let verb = if self.dir && self.include { two } else { one };
        format!("{self} {verb}")
    }
}

impl fmt::Display for Names {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match (self.dir, self.include) {
            (_, false) => write!(f, "{DIR}"),
            (false, true) => write!(f, "{INCLUDE}"),
            (true, true) => write!(f, "{DIR} and {INCLUDE}"),
        }
    }
}

/// The files to use: those of the daemon that runs, or else the allowed ones. `daemon` is what it keeps.
/// With the repository for which they were allowed
pub fn in_use(
    home: &Path,
    daemon: Option<&Path>,
) -> Result<(Option<PathBuf>, Option<PathBuf>), String> {
    if let Some(daemon) = daemon {
        return Ok((kept(daemon), kept_repo(daemon)));
    }
    match Allowed::read(home)? {
        Some(allowed) => Ok((allowed.copy(home)?, Some(allowed.repo))),
        None => Ok((None, None)),
    }
}

/// Note the repository in what a daemon keeps. The person may allow the files of another one while it runs.
pub fn keep_repo(daemon: &Path, repo: &Path) -> io::Result<()> {
    fs::write(daemon.join(COPIES).join(REPO), repo.as_os_str().as_bytes())
}

pub fn kept_repo(daemon: &Path) -> Option<PathBuf> {
    let repo = fs::read(daemon.join(COPIES).join(REPO)).ok()?;
    Some(OsString::from_vec(repo).into())
}

/// The copy of the project among the files that a daemon keeps
pub fn kept(daemon: &Path) -> Option<PathBuf> {
    let entries = fs::read_dir(daemon.join(COPIES)).ok()?;
    let mut names = entries.flatten().map(|entry| entry.file_name());
    let name = names.find(|name| name.to_str().is_some_and(is_version))?;
    Some(daemon.join(COPIES).join(name))
}

// --- The files of a copy ----------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    /// From the top of the directory
    pub path: String,
    pub executable: bool,
    pub content: Vec<u8>,
}

impl File {
    fn read(dir: &Path, path: &str) -> io::Result<File> {
        let place = dir.join(path);
        let about = fs::symlink_metadata(&place)?;
        if !about.is_file() {
            return Err(io::Error::other("it is no file"));
        }
        Ok(File {
            path: path.into(),
            executable: about.permissions().mode() & 0o100 != 0,
            content: fs::read(place)?,
        })
    }

    /// FNV-1a over the content, after a letter for the executable bit
    pub fn print(&self) -> String {
        let hash = |hash: u64, byte: &u8| (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3);
        let hash = self.content.iter().fold(0xcbf2_9ce4_8422_2325, hash);
        let mark = if self.executable { 'x' } else { '-' };
        format!("{mark}{hash:016x}")
    }
}

/// The recorded files of a copy
pub fn files(dir: &Path, recorded: &BTreeMap<String, String>) -> Result<Vec<File>, String> {
    let read = |path: &String| {
        let failed = |error| format!("{} cannot be read: {error}", dir.join(path).display());
        File::read(dir, path).map_err(failed)
    };
    recorded.keys().map(read).collect()
}

/// Is the copy still what was allowed? More files matter if pefleet could use them, except for what Python and Finder
/// leave beside them.
pub fn unchanged(dir: &Path, recorded: &BTreeMap<String, String>) -> Result<(), String> {
    let files = files(dir, recorded)?;
    let wrong = |path: &str, why| Err(format!("{} {why}", dir.join(path).display()));
    let other = |file: &&File| recorded[&file.path] != file.print();
    if let Some(file) = files.iter().find(other) {
        return wrong(&file.path, "is not what you have allowed any more");
    }
    let single = [SETTINGS, SETUP, INCLUDE].map(String::from).into_iter();
    let mut names: Vec<String> = single.filter(|name| dir.join(name).exists()).collect();
    names.extend(DIRS.iter().flat_map(|kind| names_below(dir, kind)));
    let litter = |part: &str| ["__pycache__", ".DS_Store"].contains(&part);
    let more = |name: &&String| !recorded.contains_key(*name) && !name.split('/').any(litter);
    match names.iter().find(more) {
        Some(name) => wrong(name, "was not there when you allowed the files"),
        None => Ok(()),
    }
}

/// The directories in which pefleet looks for something
pub const DIRS: [&str; 4] = ["pipelines", "prompts", "extensions", "rules"];

/// The files in a directory of a copy and below, as paths from the top of the copy, in order
pub fn names_below(dir: &Path, name: &str) -> Vec<String> {
    let mut names = Vec::new();
    for entry in fs::read_dir(dir.join(name)).into_iter().flatten().flatten() {
        let name = format!("{name}/{}", entry.file_name().to_string_lossy());
        // A link is none of ours, wherever it leads.
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            names.extend(names_below(dir, &name));
        } else {
            names.push(name);
        }
    }
    names.sort();
    names
}

// --- Settings ---------------------------------------------------------------------

/// What a project may set of pefleet's own. It is a list of what is allowed, so a new setting stays with the person
/// until somebody decides otherwise. None of these may give access, or say which program runs or where something is on
/// the machine.
const NAMES: &[&str] = &[BASE, "PEFLEET_TIMEOUT_MIN", SETUP_LIMIT, EXTENSION_LIMIT];
pub const BASE: &str = "PEFLEET_BASE";
const SETUP_LIMIT: &str = "PEFLEET_SETUP_TIMEOUT_SECS";
const EXTENSION_LIMIT: &str = "PEFLEET_EXTENSION_TIMEOUT_SECS";

/// The same for the checks that come with pefleet. Only the file that comes with it counts. With its own, a project
/// could choose the programs that these checks call.
pub fn names_of_checks(shipped: &Path) -> BTreeSet<String> {
    let names = fs::read_to_string(shipped.join("extensions/project-settings"));
    let names = names.unwrap_or_default();
    let names = names.lines().map(str::trim);
    names
        .filter(|name| !name.is_empty() && !name.starts_with('#'))
        .map(String::from)
        .collect()
}

pub type Values = BTreeMap<String, OsString>;

/// The values in `settings.conf`, or what is wrong with it, one line each
pub fn settings(dir: &Path, names_of_checks: &BTreeSet<String>) -> Result<Values, Vec<String>> {
    let path = dir.join(SETTINGS);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Values::new()),
        Err(error) => return Err(vec![format!("cannot read {}: {error}", path.display())]),
    };
    read_settings(&bytes, names_of_checks)
}

pub fn read_settings(
    bytes: &[u8],
    names_of_checks: &BTreeSet<String>,
) -> Result<Values, Vec<String>> {
    match std::str::from_utf8(bytes) {
        Ok(text) => parse(text, names_of_checks),
        Err(_) => Err(vec![format!("{SETTINGS} is not UTF-8")]),
    }
}

fn parse(text: &str, names_of_checks: &BTreeSet<String>) -> Result<Values, Vec<String>> {
    let (mut values, mut wrong) = (Values::new(), Vec::new());
    for (number, line) in (1..).zip(text.split('\n')) {
        let line = line.trim_matches([' ', '\t']);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let found = assignment(line, names_of_checks).and_then(|(name, value)| {
            match values.insert(name.into(), value.into()) {
                None => Ok(()),
                Some(_) => Err(format!("{name} comes twice")),
            }
        });
        if let Err(why) = found {
            wrong.push(format!("{SETTINGS}, line {number}: {why}"));
        }
    }
    if wrong.is_empty() {
        Ok(values)
    } else {
        Err(wrong)
    }
}

/// One line. People copy from `pefleet.conf`, so what means something else there is refused.
fn assignment<'a>(
    line: &'a str,
    names_of_checks: &BTreeSet<String>,
) -> Result<(&'a str, &'a str), String> {
    if let Some(c) = line.chars().find(|c| c.is_control() && *c != '\t') {
        return Err(format!(
            "there is a control character: {}",
            c.escape_debug()
        ));
    }
    let Some((name, value)) = line.split_once('=') else {
        return Err("it has to be NAME=value".into());
    };
    if name.ends_with([' ', '\t']) {
        return Err("there must be no blank before the =".into());
    }
    if !NAMES.contains(&name) && !names_of_checks.contains(name) {
        return Err(format!(
            "a project cannot set {}, or this pefleet is too old for it",
            name.escape_debug()
        ));
    }
    let value = value.trim_matches([' ', '\t']);
    if value.is_empty() {
        return Err(format!("{name} has no value"));
    }
    if value.starts_with(['"', '\'']) {
        return Err("write the value without quotes. It is taken as it is".into());
    }
    if value.contains(" #") || value.contains("\t#") {
        return Err("a comment needs a line of its own".into());
    }
    // It goes to `git fetch REMOTE BRANCH`, where more characters have a meaning.
    let plain = |c: char| c.is_ascii_alphanumeric() || "._/-".contains(c);
    if name == BASE && (!value.chars().all(plain) || value.starts_with('-') || value.contains(".."))
    {
        return Err(format!("{name} has to be the name of a branch or a commit"));
    }
    // With this limit, no calculation with it can overflow.
    let number = value.bytes().all(|b| b.is_ascii_digit()) && value.parse::<u32>().is_ok();
    if NAMES.contains(&name) && name != BASE && !number {
        return Err(format!("{name} has to be a whole number, 0 or more"));
    }
    Ok((name, value))
}

// --- What the repository has now --------------------------------------------------

/// What is on the base branch
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// `None` if there is neither the directory nor the file
    pub version: Option<String>,
    /// The tree of the directory. `allow` says what is wrong if it is something else.
    pub dir: Option<String>,
    /// The content of the file
    pub include: Option<String>,
    /// Is there something else under the name of the file, such as a link? It is for other tools too, so that is no
    /// mistake. pefleet goes on without it.
    pub odd_include: bool,
    pub reference: String,
    pub commit: String,
}

impl Found {
    fn new(entries: Vec<Entry>, reference: &str, commit: String) -> Found {
        let (mut dir, mut include, mut odd_include) = (None, None, false);
        for Entry { mode, id, path } in entries {
            if path == Path::new(DIR) {
                dir = Some(id);
            } else if mode.starts_with("100") {
                include = Some(id);
            } else {
                odd_include = true;
            }
        }
        let ids: Vec<&str> = [&dir, &include]
            .into_iter()
            .flatten()
            .map(|id| &**id)
            .collect();
        Found {
            version: (!ids.is_empty()).then(|| ids.join("+")),
            dir,
            include,
            odd_include,
            reference: reference.into(),
            commit,
        }
    }

    pub fn names(&self) -> Names {
        Names {
            dir: self.dir.is_some(),
            include: self.include.is_some(),
        }
    }

    /// What is different from the version that has been allowed
    fn changes(&self, allowed: &Allowed) -> Names {
        let ids: Vec<&str> = allowed
            .version
            .iter()
            .flat_map(|it| it.split('+'))
            .collect();
        let before = allowed.names();
        let differs = |now: &Option<String>, before: bool| match now {
            Some(id) => !ids.contains(&&**id),
            None => before,
        };
        Names {
            dir: differs(&self.dir, before.dir),
            include: differs(&self.include, before.include),
        }
    }
}

#[derive(Debug)]
pub struct Look {
    /// The directory that all working trees of the repository share
    pub repo: PathBuf,
    /// Does the base branch exist?
    pub has_commit: bool,
    /// Or why git cannot tell
    pub found: Result<Found, String>,
}

/// Look for the files on the base branch. `None` outside of a repository.
pub fn look(repo: Repo, base: &str) -> Result<Option<Look>, String> {
    let Some(lead) = repo.lead(base)? else {
        return Ok(None);
    };
    let has_commit = lead.commit.is_some();
    let found = lead
        .commit
        .ok_or_else(|| format!("there is no commit {base}"))
        .and_then(|commit| {
            let entries = repo.at_top(&commit, &[DIR, INCLUDE])?;
            Ok(Found::new(entries, base, commit))
        });
    Ok(Some(Look {
        repo: lead.common,
        has_commit,
        found,
    }))
}

/// How what has been allowed compares with what the repository has
#[derive(Debug)]
pub enum Standing {
    /// The project has no such files.
    None,
    Same,
    /// Nothing has been allowed yet, or not more than the file beside the directory. Without the directory, nobody has
    /// to do anything: then there is only that file, which may be there for other tools.
    New(Found),
    /// Another version has been allowed. With what is different
    Changed(Found, Names),
    /// All of it is gone. With what it was
    Gone(Found, Names),
    /// What has been allowed belongs to this other repository.
    Elsewhere(PathBuf),
    /// Git cannot tell.
    Unknown(String),
}

pub fn standing(repo: Repo, base: &str, allowed: Option<&Allowed>) -> Standing {
    // To have agreed that there is nothing is not to have allowed what comes later.
    let allowed = allowed.filter(|allowed| allowed.version.is_some());
    // Most projects bring nothing. If nobody has allowed anything either, this one question is enough.
    // Otherwise the answer below has to be about one commit, so git is asked for everything again.
    if allowed.is_none() {
        match repo.at_top(&format!("{base}^{{commit}}"), &[DIR, INCLUDE]) {
            Ok(entries) if entries.is_empty() => return Standing::None,
            Err(why) if is_outside(&why) => return Standing::None,
            _ => {}
        }
    }
    let look = match look(repo, base) {
        Ok(Some(look)) => look,
        Ok(None) if allowed.is_none() => return Standing::None,
        Ok(None) => return Standing::Unknown("there is no repository here, or no git".into()),
        Err(why) => return Standing::Unknown(why),
    };
    let elsewhere = allowed.filter(|allowed| !allowed.is_for(&look.repo));
    if let Some(allowed) = elsewhere.filter(|allowed| allowed.has_dir()) {
        return Standing::Elsewhere(allowed.repo.clone());
    }
    // Patterns alone stop nobody, and they are not used in another repository.
    let allowed = allowed.filter(|_| elsewhere.is_none());
    let found = match look.found {
        Ok(found) => found,
        // As without a project. Whatever needs the branch says that it is not there.
        Err(_) if allowed.is_none() && !look.has_commit => return Standing::None,
        Err(why) => return Standing::Unknown(why),
    };
    let Some(allowed) = allowed else {
        return match found.version {
            None => Standing::None,
            Some(_) => Standing::New(found),
        };
    };
    if found.version == allowed.version {
        return Standing::Same;
    }
    let names = found.changes(allowed);
    match &found.version {
        None => Standing::Gone(found, names),
        // The checks of the team must not be missing without anybody noticing.
        Some(_) if found.dir.is_some() && !allowed.has_dir() => Standing::New(found),
        Some(_) => Standing::Changed(found, names),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(text: &str) -> Result<Values, Vec<String>> {
        let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        parse(text, &names_of_checks(&shipped))
    }

    #[test]
    fn values_are_taken_as_they_are() {
        let text = "# a comment\n\n  # another\nPEFLEET_BASE=origin/main\n";
        assert_eq!(parsed(text).unwrap()["PEFLEET_BASE"], "origin/main");
        let values = parsed(
            "PEFLEET_BASE=origin/release-1.x\n  PEFLEET_TIMEOUT_MIN= 150\t\nPEFLEET_SCREENSHOT_PATHS=^a\\.b#(c|\"d\" 'e')=$HOME$",
        );
        let expected = [
            ("PEFLEET_BASE", "origin/release-1.x"),
            ("PEFLEET_SCREENSHOT_PATHS", "^a\\.b#(c|\"d\" 'e')=$HOME$"),
            ("PEFLEET_TIMEOUT_MIN", "150"),
        ];
        let expected = expected.map(|(name, value)| (name.to_string(), value.into()));
        assert_eq!(values, Ok(Values::from(expected)));
    }

    #[test]
    fn a_version_has_one_or_two_ids() {
        let id = "0123456789abcdef0123456789abcdef01234567";
        assert!(is_version(id) && is_version(&format!("{id}+{id}")));
        for wrong in [
            "",
            "+",
            "..",
            &id[1..],
            &format!("{id}+"),
            &format!("+{id}"),
        ] {
            assert!(!is_version(wrong), "{wrong}");
        }
        assert!(!is_version(&format!("{id}+{id}+{id}")));
    }

    #[test]
    fn what_means_something_else_in_a_script_is_refused() {
        for (line, why) in [
            ("PEFLEET_BASE", "it has to be NAME=value"),
            ("PEFLEET_BASE = main", "no blank before the ="),
            ("export PEFLEET_BASE=main", "cannot set export PEFLEET_BASE"),
            ("PEFLEET_GH=./gh", "cannot set PEFLEET_GH, or this pefleet"),
            ("PATH=/x", "cannot set PATH,"),
            ("PEFLEET_BASE=", "has no value"),
            ("PEFLEET_BASE=\"main\"", "without quotes"),
            ("PEFLEET_REVIEW_AGENT='x'", "without quotes"),
            ("PEFLEET_BASE=main # x", "a line of its own"),
            ("PEFLEET_BASE=main\r", "control character: \\r"),
            (
                "PEFLEET_REVIEW_AGENT=a\u{1b}[8mb",
                "control character: \\u{1b}",
            ),
            ("PEFLEET_BASE=-x", "name of a branch"),
            ("PEFLEET_BASE=+main:main", "name of a branch"),
            ("PEFLEET_BASE=a..b", "name of a branch"),
            ("PEFLEET_TIMEOUT_MIN=1.5", "whole number"),
            ("PEFLEET_TIMEOUT_MIN=-1", "whole number"),
            ("PEFLEET_SETUP_TIMEOUT_SECS=99999999999", "whole number"),
            ("PEFLEET_EXTENSION_TIMEOUT_SECS=1m", "whole number"),
        ] {
            let wrong = parsed(&format!("# x\n{line}\n")).unwrap_err();
            assert_eq!(wrong.len(), 1, "{line}");
            assert!(wrong[0].starts_with("settings.conf, line 2: "), "{line}");
            assert!(wrong[0].contains(why), "{line}: {}", wrong[0]);
        }
        let twice = "PEFLEET_BASE=a\nPEFLEET_BASE=b\nx";
        let wrong = parsed(twice).unwrap_err();
        assert_eq!(wrong.len(), 2, "{wrong:?}");
        assert!(wrong[0].contains("line 2: PEFLEET_BASE comes twice"));
    }
}
