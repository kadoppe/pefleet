//! The queues of this user. Each daemon leaves a note about its queue when it starts, so that one view can show all of
//! them. Nothing else depends on these notes: one that is missing or wrong only means that a queue is not shown.
//!
//! A note says where a queue is and not how it is. Whoever reads it finds the settings like a command that is called
//! there, with the same questions about whose files these are.

use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process;

use serde_json::{Value, json};

use crate::place::{self, is_same};
use crate::sandbox::{self, Sandbox};
use crate::settings::{self, Given, Kept, Settings, Stop};

/// Where pefleet keeps what belongs to this user and to no queue. In a sandbox, that is in there.
pub fn dir_of_user(given: &Given) -> Option<PathBuf> {
    match Sandbox::of(given) {
        Ok(Some(sandbox)) => Some(sandbox.state()),
        Ok(None) => ordinary_dir(given),
        // Never the real one
        Err(_) => None,
    }
}

/// The same without a look at the sandbox. A relative `XDG_STATE_HOME` does not count, as its
/// specification says.
pub fn ordinary_dir(given: &Given) -> Option<PathBuf> {
    let absolute = |name| {
        let path = given.variable(name).map(PathBuf::from);
        path.filter(|path| path.is_absolute())
    };
    let state = absolute("XDG_STATE_HOME");
    let state = state.or_else(|| Some(absolute("HOME")?.join(".local/state")));
    Some(state?.join("pefleet"))
}

/// Why there is no such directory
pub const NO_DIR: &str = "neither XDG_STATE_HOME nor HOME is an absolute path";

/// Where the notes are
fn dir(given: &Given) -> Option<PathBuf> {
    Some(dir_of_user(given)?.join("queues"))
}

/// FNV-1a with 64 bits, so that the same always has the same name, whichever version writes it
pub fn fingerprint(bytes: &[u8]) -> String {
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3)
    });
    format!("{hash:016x}")
}

/// Bind private queue receipts to the original bytes across processes.
pub(crate) fn digest(bytes: impl AsRef<[u8]>) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

/// Each home has one file.
fn name_of(home: &str) -> String {
    format!("{}.json", fingerprint(home.as_bytes()))
}

/// The directory with the state of a queue, with links resolved, so that it has one name whichever way leads there
pub fn home_of(settings: &Settings) -> Result<PathBuf, std::io::Error> {
    settings.cwd.join(&settings.home).canonicalize()
}

/// Leave the note about the queue of this daemon. Settings that were not loaded for a process leave none.
pub fn note(settings: &Settings) -> Result<(), String> {
    let Some(given) = &settings.given else {
        return Ok(());
    };
    let dir = dir(given).ok_or(NO_DIR)?;
    let failed = |error| format!("cannot write into {}: {error}", dir.display());
    let home = home_of(settings).map_err(failed)?;
    let text = |path: &Path| {
        let text = path.to_str().map(String::from);
        text.ok_or_else(|| format!("{} is not UTF-8", path.display()))
    };
    let home = text(&home)?;
    let named = settings.given_home().map(text).transpose()?;
    let note = json!({"home": home, "dir": text(&settings.cwd)?, "PEFLEET_HOME": named});
    // Only for this user, as the specification wants it: a note decides whose `pefleet.conf` runs.
    let mut private = DirBuilder::new();
    private.recursive(true).mode(0o700);
    private.create(&dir).map_err(failed)?;
    // Whoever reads it sees the old one or the new one. Only one daemon at a time has this home.
    let name = name_of(&home);
    let new = dir.join(format!(".{name}.{}", process::id()));
    let written =
        fs::write(&new, format!("{note}\n")).and_then(|()| fs::rename(&new, dir.join(name)));
    written.map_err(|error| {
        let _ = fs::remove_file(&new);
        failed(error)
    })
}

/// A queue that a daemon has noted
struct Note {
    home: PathBuf,
    /// Where pefleet works for this queue
    dir: PathBuf,
    /// The `PEFLEET_HOME` of that daemon
    named: Option<PathBuf>,
}

impl Note {
    /// `None` if this is no note, or one of a later version that says it in another way
    fn read(file: &Path) -> Option<Note> {
        let note: Value = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
        let path = |key: &str| {
            let path = note[key].as_str().map(PathBuf::from);
            path.filter(|path| path.is_absolute())
        };
        Some(Note {
            home: path("home")?,
            dir: path("dir")?,
            named: path("PEFLEET_HOME"),
        })
    }

    /// Who names a home with `PEFLEET_HOME` takes it as it is, for that command. The note lasts longer, and nobody
    /// looks at the files again before each view of all queues. So here, git is asked about this one too.
    fn ask_git(&self, caller: &Given) -> Result<(), String> {
        let mut given = self.given(caller);
        if let Some(sandbox) = Sandbox::of(caller)? {
            let (name, value) = sandbox.for_git(None);
            given.environment.insert(name, value);
        }
        for name in ["PEFLEET_HOME", sandbox::NAME] {
            given.environment.remove(OsStr::new(name));
        }
        given
            .environment
            .insert("PWD".into(), self.home.clone().into());
        given.dir.clone_from(&self.home);
        let mut place = place::find(&given)?;
        place.home.clone_from(&self.home);
        place.refuse_tracked()
    }

    /// What a command gets that is called there. The settings of the caller are about another queue.
    fn given(&self, caller: &Given) -> Given {
        let of_caller = caller.environment.iter();
        let mut environment: std::collections::BTreeMap<OsString, OsString> = of_caller
            .filter(|(name, _)| {
                // Who sees only the queues of a sandbox stays in there.
                let name = name.to_string_lossy();
                name == sandbox::NAME || !name.starts_with("PEFLEET_")
            })
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        environment.insert("PWD".into(), self.dir.clone().into());
        if let Some(named) = &self.named {
            environment.insert("PEFLEET_HOME".into(), named.into());
        }
        Given {
            environment,
            executable: caller.executable.clone(),
            arguments: vec!["state".into()],
            dir: self.dir.canonicalize().unwrap_or_else(|_| self.dir.clone()),
        }
    }
}

/// The settings of the noted queues that still exist, without that of `own`. The second list says for the person which
/// of them cannot be shown, and why.
pub fn others(own: &Settings, kept: Kept) -> (Vec<Settings>, Vec<String>) {
    let (mut found, mut refused) = (Vec::<Settings>::new(), Vec::new());
    let Some(given) = &own.given else {
        return (found, refused);
    };
    let files = dir(given).and_then(|dir| fs::read_dir(dir).ok());
    let files = files
        .into_iter()
        .flatten()
        .flatten()
        .map(|file| file.path());
    // Not one that is being written
    let files = files.filter(|file| file.extension().is_some_and(|end| end == "json"));
    let mut notes: Vec<Note> = files.filter_map(|file| Note::read(&file)).collect();
    notes.sort_by(|one, other| one.home.cmp(&other.home));
    let own = own.cwd.join(&own.home);
    for note in notes {
        let known = found.iter().map(|known| &known.home).chain([&own]);
        if !note.home.is_dir() || known.into_iter().any(|known| is_same(known, &note.home)) {
            continue;
        }
        match load(&note, given, kept) {
            Ok(settings) => found.extend(settings),
            Err(why) => refused.push(format!(
                "the queue in {} is not shown: {why}",
                note.home.display()
            )),
        }
    }
    (found, refused)
}

/// `None` if a command in that directory would use another queue by now, or if there is none any more.
fn load(note: &Note, caller: &Given, kept: Kept) -> Result<Option<Settings>, String> {
    if !note.dir.is_dir() {
        return Err(format!("there is no {} any more", note.dir.display()));
    }
    if let Some(sandbox) = Sandbox::of(caller)? {
        sandbox.need("its directory", &note.home)?;
    }
    if note.named.is_some() {
        note.ask_git(caller)?;
    }
    let loaded = settings::load(&note.given(caller), kept).map_err(|stop| match stop {
        Stop::Failure(why) => why,
        Stop::Exit(code) => format!("its pefleet.conf has ended with {code}"),
    })?;
    let mut settings = loaded.settings;
    settings.look_from(caller);
    let is_there = is_same(&settings.home, &note.home) && settings.queue.is_file();
    Ok(is_there.then_some(settings))
}
