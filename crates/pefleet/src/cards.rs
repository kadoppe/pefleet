//! The cards of this user: what a person has to decide, for all queues and for questions that belong to none. The command
//! `card` writes them, and `inbox` adds the answers of the person. Whether a card is still about its goal, and which
//! answers it can have, are questions for the kernel.
//!
//! What the workers of goals at a gate have answered to questions is here too, in a file for each goal.
//!
//! Everything in here is private, so nobody else can read it.

use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process;
use std::thread;
use std::time::{Duration, Instant};

use pefleet_kernel::card_times::{Kept, Record};
use pefleet_kernel::cards::{Answer, Card, End, Fit, Nothing, Text};
use pefleet_kernel::json::Map;
use pefleet_kernel::talks::{Said, Talk};
use pefleet_kernel::{Goal, Queue, Status, Time};
use serde_json::Value;

use crate::flock::{self, flock};
use crate::queues::{self, fingerprint};
use crate::screen::harmless;
use crate::settings::{Given, Settings};
use pefleet_kernel::card_times::clarification::Evidence;

pub(crate) fn instance(home: &Path) -> Option<String> {
    let m = fs::metadata(home).ok()?;
    Some(fingerprint(format!("{}-{}", m.dev(), m.ino()).as_bytes()))
}

/// Observe only a successfully applied inbox verdict on the displayed revision.
pub(crate) fn applied(settings: &Settings, goal: &str, revision: &str) {
    let Ok(place) = Place::of(settings) else {
        return;
    };
    let Ok(cards) = Cards::of(settings.given.as_ref()) else {
        return;
    };
    let Ok(lock) = cards.lock(|| true) else {
        return;
    };
    let Ok(mut card) = place.find(&cards, goal, true) else {
        return;
    };
    let Some(mut e) = Evidence::read(&card) else {
        return;
    };
    if e.revision != revision {
        return;
    }
    e.decided = true;
    e.save(&mut card);
    let _ = lock.write(&card);
}

/// How long a card stays that is over, in seconds
pub const KEPT: i64 = 30 * 86400;
/// How long an answer counts after somebody has taken it, in seconds. If nobody has closed the card by then, they have
/// forgotten it, and the question is open again.
const TAKEN: i64 = 86400;
/// How long another command may keep the lock
const PATIENCE: Duration = Duration::from_secs(10);
/// Locked by each view that takes answers. There is nothing in it.
const OPEN: &str = ".open";

pub struct Cards {
    dir: PathBuf,
    sandbox: bool,
}

/// What tells this text from any other one, also from an earlier one of the same name. An answer is for one of them.
pub fn id(card: &Card) -> String {
    let mut card = serde_json::to_value(card).unwrap_or_default();
    if let Some(card) = card.as_object_mut() {
        for key in [
            "answers",
            "report",
            "from",
            "by",
            "observation",
            "wait_scan",
            "wait_park",
            "wait_history",
            "clarification_v1",
            "operator_reconciliation",
        ] {
            card.shift_remove(key);
        }
    }
    fingerprint(card.to_string().as_bytes())
}

/// Why an agent does not get an answer. A card of a later version, or one that was edited, can name anything.
pub fn reads_itself(program: &str, name: &str) -> String {
    let program: String = harmless(program).collect();
    format!("{program} reads the answer to {name} itself")
}

/// Is this answer still what a card is about? If not, the person is asked again.
pub fn counts(answer: &Answer, now: Time) -> bool {
    answer.taken_at.is_none_or(|at| now - at < TAKEN)
}

/// For an open card in this queue. A receipt, a read and the age of
/// the answer say nothing about what the operator did. A taken reply
/// belongs to its original stop, never to the next one. Keep an unread
/// correction for judgment even if the goal moved in the meantime.
pub fn unresolved(card: &Card, queue: Option<&Queue>) -> bool {
    let Some(last) = card.answers.last() else {
        return false;
    };
    if card.to.is_some() {
        return false;
    }
    let Some(queue) = queue else { return true };
    let goal = card.about().and_then(|id| queue.goal(id));
    if card.end(goal).is_some() {
        return false;
    }
    if last.taken_at.is_none() || card.fit(goal, None, None) != Fit::Over {
        return true;
    }
    // A continuation changes the token before delivery. A failed or
    // interrupted send can park the goal again without a new start.
    // Equal timestamps cannot establish which came first.
    card.stop.as_ref().is_some_and(|stop| stop.why == "park")
        && goal.is_some_and(|goal| {
            matches!(goal.status(), Status::Launching | Status::Park { .. })
                && goal.int("started_at") <= last.at
        })
}

/// The name of the file of a card without its ending. Two projects can have the same names in them.
pub fn key(card: &Card) -> String {
    let place = card.home.as_deref().or(card.dir.as_deref());
    let kind = if card.goal.is_some() { "goal" } else { "card" };
    key_in(place.unwrap_or_default(), kind, &card.name)
}

/// The identity used by both the committed and the offered wait cursor.
pub fn answer_key(card: &Card, answer: &Answer) -> String {
    if let Some(id) = answer.rest.get("reply_id").and_then(|v| v.as_str()) {
        return format!("{} {} {id}", key(card), answer.at);
    }
    format!("{} {}", key(card), answer.at)
}

/// The same for the statement that nothing is open, which takes the place of the card of its goal
fn key_of_nothing(said: &Nothing) -> String {
    key_in(&said.home, "goal", &said.goal)
}

/// The same for what the worker of a goal has answered
fn key_of_talk(home: &str, goal: &str) -> String {
    key_in(home, "talk", goal)
}

fn of_talk(talk: &Talk) -> String {
    key_of_talk(&talk.home, &talk.goal)
}

fn key_in(place: &str, kind: &str, name: &str) -> String {
    format!("{}-{kind}-{name}", fingerprint(place.as_bytes()))
}

impl Cards {
    pub(crate) fn external_only(&self) -> bool {
        if !self.sandbox {
            return false;
        }
        let present = |path: PathBuf| !matches!(path.symlink_metadata(),Err(e) if e.kind()==ErrorKind::NotFound);
        present(self.dir.join(".pehq"))
            || self
                .dir
                .parent()
                .is_some_and(|state| present(state.join(".pehq-frozen")))
    }
    pub fn of(given: Option<&Given>) -> Result<Cards, String> {
        let dir = given.and_then(queues::dir_of_user).ok_or(queues::NO_DIR)?;
        Ok(Cards {
            dir: dir.join("cards"),
            sandbox: given.is_some_and(|g| {
                g.environment
                    .contains_key(std::ffi::OsStr::new(crate::sandbox::NAME))
            }),
        })
    }

    /// All that are open, the oldest first. What is no card is left out, such as a file that a later version keeps here.
    pub fn all(&self) -> Vec<Card> {
        self.open_in(None)
    }

    pub(crate) fn open_in(&self, home: Option<&str>) -> Vec<Card> {
        if self.external_only() {
            return Vec::new();
        }
        let prefix = home.map(|h| format!("{}-", fingerprint(h.as_bytes())));
        let files = fs::read_dir(&self.dir).into_iter().flatten().flatten();
        let cards = files.filter_map(|file| {
            let name = file.file_name().into_string().ok()?;
            if prefix.as_ref().is_some_and(|p| {
                !name.starts_with(p) || !file.file_type().is_ok_and(|t| t.is_file())
            }) {
                return None;
            }
            let card = read(&file.path())?;
            // Not a copy, and not one that is being written
            (name == format!("{}.json", key(&card))).then_some(card)
        });
        let mut cards: Vec<Card> = cards.collect();
        cards.sort_by(|one, other| (one.asked_at, &one.name).cmp(&(other.asked_at, &other.name)));
        cards
    }

    /// The open card with the same name and place as this one
    pub fn same(&self, card: &Card) -> Option<Card> {
        if self.external_only() {
            return None;
        }
        read(&self.path(&key(card)))
    }

    /// The same for a program, which would ask once more if there were no card. So a file that cannot be read is an error.
    pub fn look(&self, card: &Card) -> Result<Option<Card>, String> {
        if self.external_only() {
            return Err("Use pehq".into());
        }
        try_read(&self.path(&key(card)))
    }

    /// Whatever is in the place of this card, for the kernel to say what it means. Null if nothing can be read
    pub fn kept(&self, card: &Card) -> Value {
        if self.external_only() {
            return Value::Null;
        }
        let text = fs::read(self.path(&key(card))).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }

    /// The statements of workers that nothing is open
    fn nothings(&self) -> Vec<Nothing> {
        self.read_all(|text| serde_json::from_slice(text).ok(), key_of_nothing)
    }

    /// Everything that is open and has this form. The name of its file has to be the one that it would get.
    fn read_all<T>(&self, read: impl Fn(&[u8]) -> Option<T>, key: impl Fn(&T) -> String) -> Vec<T> {
        let files = files(&self.dir).ok().flatten().unwrap_or_default();
        let found = files.iter().filter_map(|file| {
            let one = read(&fs::read(file).ok()?)?;
            (*file == self.path(&key(&one))).then_some(one)
        });
        found.collect()
    }

    /// What the worker of a goal has answered at the gate where the goal is now. An error if nobody can read it
    pub fn talk(&self, home: &str, goal: &Goal) -> Result<Option<Talk>, String> {
        let talk = self.any_talk(home, goal.id())?;
        Ok(talk.filter(|talk| talk.holds_for(goal)))
    }

    /// The same, also from an earlier stop
    fn any_talk(&self, home: &str, goal: &str) -> Result<Option<Talk>, String> {
        let file = self.path(&key_of_talk(home, goal));
        let failed = |why: String| format!("cannot read the answers in {}: {why}", file.display());
        match fs::read(&file) {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(failed(error.to_string())),
            Ok(text) => {
                let talk = serde_json::from_slice(&text);
                talk.map(Some).map_err(|error| failed(error.to_string()))
            }
        }
    }

    /// The one with the same name and place that was closed last, as long as it is kept
    pub fn last_closed(&self, card: &Card) -> Result<Option<Card>, String> {
        let dir = self.dir.join("closed");
        let failed = |error: io::Error| format!("cannot read {}: {error}", dir.display());
        let files = match fs::read_dir(&dir) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            files => files.map_err(failed)?,
        };
        let start = format!("{}.", key(card));
        let mut last = None;
        for file in files {
            let file = file.map_err(failed)?;
            let name = file.file_name();
            let name = name.to_string_lossy();
            if name.starts_with(&start) && !self.still_open(&file.path(), &key(card)) {
                last = last.max(closed_at(&name));
            }
        }
        match last {
            Some(at) => try_read(&dir.join(format!("{start}{at}.json"))),
            None => Ok(None),
        }
    }

    // A replacement interrupted after linking its predecessor has not
    // closed it. The open path is authoritative until the rename.
    fn still_open(&self, file: &Path, key: &str) -> bool {
        fs::symlink_metadata(file).is_ok_and(|m| {
            m.nlink() > 1
                && fs::symlink_metadata(self.path(key))
                    .is_ok_and(|open| open.dev() == m.dev() && open.ino() == m.ino())
        })
    }

    fn path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.json"))
    }

    /// Those that were closed with a report after this time, and when
    pub fn closed_since(&self, since: Time) -> Vec<(Time, Card)> {
        let files = fs::read_dir(self.dir.join("closed"));
        let files = files.into_iter().flatten().flatten();
        let cards = files.filter_map(|file| {
            // The time is in the name, so most files are not opened.
            let at = closed_at(&file.file_name().to_string_lossy()).filter(|at| *at > since)?;
            let card = read(&file.path())?;
            if self.still_open(&file.path(), &key(&card)) {
                return None;
            }
            (card.report.is_some() || card.has_park_report()).then_some((at, card))
        });
        cards.collect()
    }

    /// All that there is about the queue with this home, also what is over. This changes nothing.
    pub fn record(&self, home: &Path, now: Time) -> Result<Record, String> {
        let current = instance(home);
        let is_own = |card: &Card| {
            card.home.as_deref().map(Path::new) == Some(home)
                && Evidence::read(card).is_none_or(|e| Some(e.instance) == current)
        };
        let prefix = fingerprint(home.as_os_str().as_encoded_bytes());
        let damaged = std::cell::Cell::new(false);
        let checked = |file: &Path| {
            let name = file.file_name()?.to_str()?;
            if !name.ends_with(".json")
                || !name
                    .strip_prefix(&prefix)
                    .is_some_and(|s| s.starts_with("-card-") || s.starts_with("-goal-"))
            {
                return None;
            }
            if file.is_symlink() {
                damaged.set(true);
                return None;
            }
            match try_read(file) {
                Ok(card) => card.filter(is_own),
                Err(_) => {
                    damaged.set(true);
                    None
                }
            }
        };
        // Read these first: a card that is closed in between is found twice then, and not missed.
        let open = files(&self.dir)?.unwrap_or_default();
        let open = open.iter().filter_map(|file| {
            // Not a copy, and not one that is being written
            checked(file).filter(|card| *file == self.path(&key(card)))
        });
        let open: Vec<Card> = open.collect();
        let over = files(&self.dir.join("closed"))?;
        let closed = over.iter().flatten().filter_map(|file| {
            let closed_at = closed_at(&file.file_name()?.to_string_lossy())?;
            let card = checked(file)?;
            if self.still_open(file, &key(&card)) {
                return None;
            }
            Some(Kept {
                card,
                closed_at: Some(closed_at),
            })
        });
        let mut cards: Vec<Kept> = closed.collect();
        let identity = |card: &Card| {
            Evidence::read(card)
                .map(|e| e.revision)
                .unwrap_or_else(|| id(card))
        };
        let closed: Vec<String> = cards.iter().map(|kept| identity(&kept.card)).collect();
        let open = open
            .into_iter()
            .filter(|card| !closed.contains(&identity(card)));
        cards.extend(open.map(|card| Kept {
            card,
            closed_at: None,
        }));
        if damaged.get() {
            return Err("cannot verify the retained cards in this queue".into());
        }
        Ok(Record {
            // Without the directory, nobody has ever closed one.
            since: over.map(|_| now - KEPT),
            pending: Vec::new(),
            cards,
        })
    }

    fn create_dirs(&self) -> Result<(), String> {
        let mut private = DirBuilder::new();
        private.recursive(true).mode(0o700);
        private
            .create(self.dir.join("closed"))
            // Somebody may have made it before, for everybody.
            .and_then(|()| fs::set_permissions(&self.dir, Permissions::from_mode(0o700)))
            .map_err(|error| self.failed(error))
    }

    fn failed(&self, error: io::Error) -> String {
        format!("cannot write into {}: {error}", self.dir.display())
    }

    fn open_path(&self, home: Option<&str>) -> PathBuf {
        match home {
            None => self.dir.join(OPEN),
            Some(home) => self
                .dir
                .join(format!("{OPEN}-{}", fingerprint(home.as_bytes()))),
        }
    }

    /// Say that a view is open in which the person can answer, for as long as the file exists that this returns. The system
    /// ends it too, however the view ends. `None` if that does not work, and then `card` says that there is none.
    pub fn hold_open(&self, home: Option<&str>) -> Option<File> {
        self.create_dirs().ok()?;
        flock::hold(&self.open_path(home)).ok()
    }

    /// Is there such a view? That does not mean that somebody looks at it.
    pub fn is_one_open(&self, home: Option<&str>) -> bool {
        flock::is_held(&self.open_path(None))
            || home.is_some() && flock::is_held(&self.open_path(home))
    }

    /// For whoever changes something. Two sessions can do that at the same moment, and tidying moves the cards of others.
    /// Whoever only looks does not wait for this, because each file is there as a whole.
    /// Nobody keeps it for long, so waiting ends after a while, or once `stopped` says so.
    pub fn lock(&self, stopped: impl Fn() -> bool) -> Result<Locked<'_>, String> {
        let failed = |error| self.failed(error);
        self.create_dirs()?;
        let mut file = OpenOptions::new();
        let file = file.create(true).append(true).mode(0o600);
        let file = file.open(self.dir.join(".lock")).map_err(failed)?;
        let begun = Instant::now();
        while let Err(error) = flock(&file, libc::LOCK_EX | libc::LOCK_NB) {
            if error.kind() != ErrorKind::WouldBlock || stopped() || begun.elapsed() > PATIENCE {
                return Err(failed(error));
            }
            thread::sleep(Duration::from_millis(20));
        }
        if self.external_only() {
            return Err("Use pehq".into());
        }
        Ok(Locked {
            cards: self,
            _lock: file,
        })
    }
}

/// Does the queue or the directory of a card not exist any more? Then nobody can go there to close it.
pub fn place_is_gone(card: &Card) -> bool {
    let place = card.home.as_ref().or(card.dir.as_ref());
    place.is_some_and(|place| is_gone(place))
}

fn is_gone(place: &str) -> bool {
    let found = fs::metadata(place);
    found.is_err_and(|error| error.kind() == ErrorKind::NotFound)
}

/// What is in a directory. `None` if it does not exist
fn files(dir: &Path) -> Result<Option<Vec<PathBuf>>, String> {
    let failed = |error| format!("cannot read {}: {error}", dir.display());
    match fs::read_dir(dir) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(failed(error)),
        Ok(files) => {
            let paths = files.map(|file| file.map(|file| file.path()));
            paths.collect::<io::Result<_>>().map(Some).map_err(failed)
        }
    }
}

/// `None` if this is no card, or cannot be read
fn read(file: &Path) -> Option<Card> {
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

/// `None` only if there is no such file, or if it says that nothing is open
fn try_read(file: &Path) -> Result<Option<Card>, String> {
    let failed = |why: String| format!("cannot read the card {}: {why}", file.display());
    match fs::read(file) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(failed(error.to_string())),
        Ok(text) => {
            let card = serde_json::from_slice(&text);
            if card.is_err() && serde_json::from_slice::<Nothing>(&text).is_ok() {
                return Ok(None);
            }
            card.map(Some).map_err(|error| failed(error.to_string()))
        }
    }
}

/// When the card in a file with this name was closed
fn closed_at(name: &str) -> Option<Time> {
    let (_, at) = name.strip_suffix(".json")?.rsplit_once('.')?;
    at.parse().ok()
}

/// The cards, while nobody else changes them. The system gives the lock back, however this process ends.
pub struct Locked<'a> {
    cards: &'a Cards,
    _lock: File,
}

impl Locked<'_> {
    /// The open card with the same name and place as this one
    pub fn same(&self, card: &Card) -> Option<Card> {
        self.cards.same(card)
    }

    fn recover(&self, key: &str) -> Result<(), String> {
        if fs::symlink_metadata(self.cards.path(key)).is_ok_and(|m| m.nlink() > 1) {
            for path in files(&self.cards.dir.join("closed"))?.into_iter().flatten() {
                if path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|name| {
                        name.starts_with(&format!("{key}.")) && closed_at(name).is_some()
                    })
                    && self.cards.still_open(&path, key)
                {
                    fs::remove_file(path).map_err(|e| self.cards.failed(e))?;
                }
            }
        }
        Ok(())
    }

    pub fn write(&self, card: &Card) -> Result<(), String> {
        self.recover(&key(card))?;
        self.put(&key(card), serde_json::to_string_pretty(card))
    }

    /// Take the place of the card with the statement that nothing is open.
    pub fn write_nothing(&self, said: &Nothing) -> Result<(), String> {
        self.put(&key_of_nothing(said), serde_json::to_string_pretty(said))
    }

    /// Add an answer of the worker of this goal. What it has said at an earlier stop is over.
    pub fn add_answer(&self, home: &str, goal: &Goal, said: Said, now: Time) -> Result<(), String> {
        let before = self.cards.any_talk(home, goal.id())?;
        let key = key_of_talk(home, goal.id());
        let talk = match before {
            Some(talk) if talk.holds_for(goal) => Some(talk),
            Some(_) => {
                self.move_to_closed(&key, now)?;
                Talk::at(goal, home.into())
            }
            None => Talk::at(goal, home.into()),
        };
        let mut talk = talk.ok_or_else(|| format!("{} is not at a gate any more", goal.id()))?;
        let replaced = talk.said.iter().position(|s| s.errand == said.errand);
        talk.put(said);
        self.put(&key, serde_json::to_string_pretty(&talk))?;
        if goal.get("errand")["inbox_question"] != true {
            return Ok(());
        }
        if let Some(mut card) =
            read(&self.cards.path(&key_in(home, "goal", goal.id()))).filter(|c| {
                c.home.as_deref() == Some(home)
                    && c.goal.as_deref() == Some(goal.id())
                    && c.fit(Some(goal), None, None) != pefleet_kernel::cards::Fit::Over
            })
            && let Some(mut e) = Evidence::read(&card)
        {
            if let Some(i) = replaced {
                e.replies.retain(|n| *n != i);
                e.incomplete = true;
            } else if e.questions <= e.replies.len() || talk.said.len() > 32 {
                e.incomplete = true;
            } else {
                e.replies.push(talk.said.len() - 1);
            }
            e.save(&mut card);
            let _ = self.write(&card);
        }
        Ok(())
    }

    /// Whoever reads the file sees what was there or what is new.
    fn put(&self, key: &str, text: serde_json::Result<String>) -> Result<(), String> {
        let text = text.map_err(|error| error.to_string())?;
        let new = self.cards.dir.join(format!(".{key}.{}", process::id()));
        let write = || {
            let mut file = OpenOptions::new();
            let file = file.create(true).write(true).truncate(true).mode(0o600);
            file.open(&new)?.write_all(format!("{text}\n").as_bytes())?;
            fs::rename(&new, self.cards.path(key))
        };
        write().map_err(|error| {
            let _ = fs::remove_file(&new);
            format!("cannot write {}: {error}", self.cards.path(key).display())
        })
    }

    /// Publish the successor only after the predecessor is safe. Readers can
    /// still open the old card until put replaces it in a single rename.
    pub fn replace_park(
        &self,
        old: &Card,
        text: serde_json::Result<String>,
        now: Time,
    ) -> Result<(), String> {
        let key = key(old);
        self.recover(&key)?;
        let path = self.cards.path(&key);
        let closed = self.cards.dir.join("closed");
        let mut to = closed.join(format!("{key}.{now}.json"));
        if to.exists() {
            let revision = Evidence::read(old)
                .map(|e| e.revision)
                .unwrap_or_else(|| id(old));
            to = closed.join(format!("{key}.{revision}.{now}.json"));
        }
        fs::hard_link(&path, &to).map_err(|error| self.cards.failed(error))?;
        self.put(&key, text).inspect_err(|_| {
            let _ = fs::remove_file(&to);
        })
    }

    /// Take a card away from those that are open. The time is in its new name, so that tidying knows it. With a report, the
    /// person sees it for another while.
    pub fn close(&self, card: &Card, report: Option<&str>, now: Time) -> Result<(), String> {
        self.recover(&key(card))?;
        if let Some(report) = report {
            self.write(&Card {
                report: Some(report.into()),
                ..card.clone()
            })?;
        }
        let key = key(card);
        let closed = self.cards.dir.join("closed");
        let to = closed.join(format!("{key}.{now}.json"));
        if to.is_file()
            && let Some(e) = Evidence::read(card)
        {
            let _ = fs::hard_link(&to, closed.join(format!("{key}.{}.{now}.json", e.revision)));
        }
        self.move_to_closed(&key, now)
    }

    fn move_to_closed(&self, key: &str, now: Time) -> Result<(), String> {
        let closed = self.cards.dir.join("closed");
        let to = closed.join(format!("{key}.{now}.json"));
        fs::rename(self.cards.path(key), to)
            .map_err(|error| format!("cannot move {}: {error}", self.cards.path(key).display()))
    }

    /// Close the cards with an answer whose goal has ended, each with a report that says how. The card is over, but whoever
    /// reads it later still finds the answer, and what came of it, also one that nobody has read: `card --close` keeps such a
    /// card for an agent, but nothing can come of an answer about a goal that has ended. `queue` is the one of this place,
    /// as it is while this is locked. This is only tidying, so nothing depends on whether it works.
    pub fn close_ended(&self, place: &Place, queue: Option<&Queue>, now: Time) {
        for card in self
            .cards
            .all()
            .into_iter()
            .filter(|card| place.may_end(card))
        {
            if let Some(end) = place.end(&card, queue) {
                let _ = self.close(&card, Some(&ending(&card, end)), now);
            }
        }
    }

    /// Close what is over, and forget what has been closed for long. `queue` is the one of this place, as it is while this is
    /// locked. A card whose queue or directory does not exist any more goes when it is as old as that. One with an answer
    /// stays also when it is over, as long as its goal is in the queue: somebody may still read that, or say what they have
    /// done. Once the goal has ended, it goes with a report. This is only tidying, so nothing depends on whether it works.
    pub fn tidy(&self, place: &Place, queue: Option<&Queue>, now: Time) {
        self.close_ended(place, queue, now);
        for card in self.cards.all() {
            let is_old = now - card.asked_at > KEPT;
            let answer = card.answers.last();
            // Keep a failed handoff after a take. Unread replies at a
            // previous stop still expire after the usual retention period.
            let is_needed = answer.is_some_and(|last| {
                (counts(last, now) && now - last.at <= KEPT)
                    || (last.taken_at.is_some() && place.has(&card) && unresolved(&card, queue))
            });
            if (place.is_over(&card, queue) && !is_needed && !place.is_asked(&card, queue))
                || (is_old && place_is_gone(&card))
            {
                let _ = self.close(&card, None, now);
            }
        }
        // Nobody reads these later.
        for said in self.cards.nothings() {
            let is_old = now - said.said_at > KEPT;
            if place.is_past(&said, queue) || (is_old && is_gone(&said.home)) {
                let _ = fs::remove_file(self.cards.path(&key_of_nothing(&said)));
            }
        }
        let read = |text: &[u8]| serde_json::from_slice(text).ok();
        for talk in self.cards.read_all(read, of_talk) {
            let last = talk.said.last().map_or(0, |said| said.answered_at);
            if place.has_left(&talk, queue) || (now - last > KEPT && is_gone(&talk.home)) {
                let _ = self.move_to_closed(&of_talk(&talk), now);
            }
        }
        let closed = fs::read_dir(self.cards.dir.join("closed"));
        for file in closed.into_iter().flatten().flatten() {
            let at = closed_at(&file.file_name().to_string_lossy());
            if at.is_some_and(|at| now - at > KEPT) {
                let _ = fs::remove_file(file.path());
            }
        }
    }
}

/// What a card that was closed because its goal has ended says about that
fn ending(card: &Card, end: End) -> String {
    let goal: String = harmless(card.goal.as_deref().unwrap_or_default()).collect();
    match end {
        End::Done => format!("{goal} is done, so this card is over."),
        End::Left => format!(
            "{goal} has left the queue, so this card is over. It was taken out, or cleaned up after it was done."
        ),
    }
}

/// Where a card belongs: to the queue that is found from here, or else to this directory
pub struct Place {
    pub home: Option<String>,
    pub dir: Option<String>,
    /// This directory, whether or not there is a queue
    here: Option<String>,
    /// What people call it
    pub called: String,
}

impl Place {
    pub fn of(settings: &Settings) -> Result<Place, String> {
        let utf8 = |path: &Path| {
            let text = path.to_str().map(String::from);
            text.ok_or_else(|| format!("{} is not UTF-8", path.display()))
        };
        let here = settings.here.canonicalize();
        if settings.queue.is_file() {
            let home = queues::home_of(settings);
            let home =
                home.map_err(|error| format!("cannot find {}: {error}", settings.home.display()))?;
            return Ok(Place {
                home: Some(utf8(&home)?),
                dir: None,
                here: here.ok().and_then(|here| utf8(&here).ok()),
                called: settings.project_name().into(),
            });
        }
        let here = here.map_err(|error| format!("cannot find the current directory: {error}"))?;
        let called = here.file_name().unwrap_or(here.as_os_str());
        let dir = Some(utf8(&here)?);
        Ok(Place {
            home: None,
            called: called.to_string_lossy().into_owned(),
            here: dir.clone(),
            dir,
        })
    }

    /// A card of this place without anything in it
    pub fn card(&self, name: &str, about_goal: bool, now: Time) -> Card {
        let nothing = String::new;
        Card {
            name: name.into(),
            text: Text {
                title: nothing(),
                about: nothing(),
                decide: nothing(),
                recommend: nothing(),
                unsure: nothing(),
                blocks: None,
                more: Vec::new(),
                options: Vec::new(),
                yes: None,
                purpose: None,
                progress: None,
                obstacle: None,
                reason: None,
                waits: None,
                pick: None,
                wait_only: None,
            },
            goal: about_goal.then(|| name.into()),
            stop: None,
            commit: None,
            files: None,
            home: self.home.clone(),
            dir: self.dir.clone(),
            from: nothing(),
            by: None,
            asked_at: now,
            worker: None,
            to: None,
            with: None,
            answers: Vec::new(),
            report: None,
            rest: Map::new(),
        }
    }

    pub fn has(&self, card: &Card) -> bool {
        card.home == self.home && card.dir == self.dir
    }

    /// The open card of this name that somebody means who is here
    pub fn find(&self, cards: &Cards, name: &str, about_goal: bool) -> Result<Card, String> {
        let same = |other: &Card| other.name == name && other.goal.is_some() == about_goal;
        let others = || cards.all().into_iter().filter(same);
        // A question can be from before there was a queue here, or from a place to which nobody can go any more.
        let is_here = |other: &Card| other.dir.is_some() && other.dir == self.here;
        let card = cards.same(&self.card(name, about_goal, 0));
        let card = card.or_else(|| others().find(|other| is_here(other) || place_is_gone(other)));
        card.ok_or_else(|| self.nothing(cards, name, about_goal))
    }

    /// That there is no such card here, for whoever has asked for it
    pub fn nothing(&self, cards: &Cards, name: &str, about_goal: bool) -> String {
        let same = |other: &Card| other.name == name && other.goal.is_some() == about_goal;
        let others = || cards.all().into_iter().filter(same);
        let what = if about_goal { "about " } else { "" };
        let other = others().next().and_then(|other| other.home.or(other.dir));
        let other = other.map(|place| format!(". There is one in {place}"));
        format!(
            "there is no open card {what}{name} {}{}",
            self.in_words(),
            other.unwrap_or_default()
        )
    }

    /// Nobody knows this of another queue without its settings.
    pub fn is_over(&self, card: &Card, queue: Option<&Queue>) -> bool {
        let Some(queue) = queue.filter(|_| self.has(card)) else {
            return false;
        };
        let goal = card.about().and_then(|id| queue.goal(id));
        card.fit(goal, None, None) == Fit::Over
    }

    /// Can a card of this place go once its goal has ended? Without an answer, tidying closes it anyway.
    pub fn may_end(&self, card: &Card) -> bool {
        self.has(card) && card.goal.is_some() && !card.answers.is_empty()
    }

    /// How the goal of a card has ended, if this place has its queue and it has
    fn end(&self, card: &Card, queue: Option<&Queue>) -> Option<End> {
        let queue = queue.filter(|_| self.has(card))?;
        card.end(card.goal.as_deref().and_then(|id| queue.goal(id)))
    }

    /// Has the worker of a goal asked this before its goal was parked? Then it counts as soon as the goal goes on.
    fn is_asked(&self, card: &Card, queue: Option<&Queue>) -> bool {
        let goal = card.goal.as_deref().filter(|_| self.has(card));
        let goal = goal.and_then(|id| queue?.goal(id));
        goal.is_some_and(|goal| card.asks_ahead(goal))
    }

    /// The same as `is_over` for the statement that nothing is open
    fn is_past(&self, said: &Nothing, queue: Option<&Queue>) -> bool {
        let Some(queue) = queue.filter(|_| self.home.as_deref() == Some(&said.home)) else {
            return false;
        };
        let goal = queue.goal(&said.goal);
        !goal.is_some_and(|goal| said.is_about(goal))
    }

    /// The same for what a worker has answered
    fn has_left(&self, talk: &Talk, queue: Option<&Queue>) -> bool {
        let Some(queue) = queue.filter(|_| self.home.as_deref() == Some(&talk.home)) else {
            return false;
        };
        let goal = queue.goal(&talk.goal);
        !goal.is_some_and(|goal| talk.holds_for(goal))
    }

    pub fn in_words(&self) -> &'static str {
        match self.home {
            Some(_) => "in this queue",
            None => "in this directory",
        }
    }
}

/// One snapshot of recorded conditions. Do not mix questions from different homes.
pub fn waiting(
    settings: &Settings,
    queue: &Queue,
    now: Time,
) -> Vec<(Card, pefleet_kernel::cards::until::View)> {
    let (Ok(cards), Ok(place)) = (Cards::of(settings.given.as_ref()), Place::of(settings)) else {
        return vec![];
    };
    let all = cards.all();
    all.iter()
        .filter(|c| place.has(c))
        .filter_map(|c| {
            if c.park_report().is_some() && answer_ref(c, settings).is_none() {
                return None;
            }
            let view = c.view(
                Some(queue),
                &all,
                now,
                &settings.follow,
                settings.kernel.watch_secs,
            )?;
            Some((c.clone(), view))
        })
        .collect()
}

/// Reuse the revision and per-answer identity used for clarification.
pub(crate) fn answer_ref(card: &Card, settings: &Settings) -> Option<String> {
    let e = Evidence::read(card)?;
    let last = card.answers.last()?;
    last.taken_at?;
    last.rest.get("taken_stop")?;
    (card.goal.is_some() && instance(&settings.home)? == e.instance)
        .then(|| e.answer(card, card.answers.len() - 1))
}
