//! The cards of this user: what a person has to decide, for all queues and for questions that belong to none. Only the
//! command `card` writes them. Whether a card is still about its goal is a question for the kernel.
//!
//! Everything in here is private, so nobody else can read it.

use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process;

use pefleet_kernel::Time;
use pefleet_kernel::cards::Card;

use crate::flock::flock;
use crate::queues::{self, fingerprint};
use crate::settings::Given;

/// How long a card stays that is over, in seconds
const KEPT: i64 = 30 * 86400;

pub struct Cards {
    dir: PathBuf,
}

/// The name of the file of a card without its ending. Two projects can have the same names in them.
fn key(card: &Card) -> String {
    let place = card.home.as_deref().or(card.dir.as_deref());
    let kind = if card.goal.is_some() { "goal" } else { "card" };
    let hash = fingerprint(place.unwrap_or_default().as_bytes());
    format!("{hash}-{kind}-{}", card.name)
}

impl Cards {
    pub fn of(given: Option<&Given>) -> Result<Cards, String> {
        let dir = given.and_then(queues::dir_of_user).ok_or(queues::NO_DIR)?;
        Ok(Cards {
            dir: dir.join("cards"),
        })
    }

    /// All that are open, the oldest first. What is no card is left out, such as a file that a later version keeps here.
    pub fn all(&self) -> Vec<Card> {
        let files = fs::read_dir(&self.dir).into_iter().flatten().flatten();
        let cards = files.filter_map(|file| {
            let name = file.file_name().into_string().ok()?;
            let card = read(&file.path())?;
            // Not a copy, and not one that is being written
            (name == format!("{}.json", key(&card))).then_some(card)
        });
        let mut cards: Vec<Card> = cards.collect();
        cards.sort_by(|one, other| (one.asked_at, &one.name).cmp(&(other.asked_at, &other.name)));
        cards
    }

    /// For whoever changes something. Two sessions can do that at the same moment, and tidying moves the cards of others.
    /// Whoever only looks does not wait for this, because each file is there as a whole.
    pub fn lock(&self) -> Result<Locked<'_>, String> {
        let failed = |error| format!("cannot write into {}: {error}", self.dir.display());
        let mut private = DirBuilder::new();
        private.recursive(true).mode(0o700);
        private.create(self.dir.join("closed")).map_err(failed)?;
        // Somebody may have made it before, for everybody.
        fs::set_permissions(&self.dir, Permissions::from_mode(0o700)).map_err(failed)?;
        let mut file = OpenOptions::new();
        let file = file.create(true).append(true).mode(0o600);
        let file = file.open(self.dir.join(".lock")).map_err(failed)?;
        flock(&file, libc::LOCK_EX).map_err(failed)?;
        Ok(Locked {
            cards: self,
            _lock: file,
        })
    }
}

/// `None` if this is no card, or cannot be read
fn read(file: &Path) -> Option<Card> {
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

/// The cards, while nobody else changes them. The system gives the lock back, however this process ends.
pub struct Locked<'a> {
    cards: &'a Cards,
    _lock: File,
}

impl Locked<'_> {
    fn path(&self, key: &str) -> PathBuf {
        self.cards.dir.join(format!("{key}.json"))
    }

    /// The open card with the same name and place as this one
    pub fn same(&self, card: &Card) -> Option<Card> {
        read(&self.path(&key(card)))
    }

    /// Whoever reads the file sees the old card or the new one.
    pub fn write(&self, card: &Card) -> Result<(), String> {
        let key = key(card);
        let text = serde_json::to_string_pretty(card).map_err(|error| error.to_string())?;
        let new = self.cards.dir.join(format!(".{key}.{}", process::id()));
        let write = || {
            let mut file = OpenOptions::new();
            let file = file.create(true).write(true).truncate(true).mode(0o600);
            file.open(&new)?.write_all(format!("{text}\n").as_bytes())?;
            fs::rename(&new, self.path(&key))
        };
        write().map_err(|error| {
            let _ = fs::remove_file(&new);
            format!("cannot write {}: {error}", self.path(&key).display())
        })
    }

    /// Take a card away from those that are open. The time is in its new name, so that tidying knows it.
    pub fn close(&self, card: &Card, now: Time) -> Result<(), String> {
        let key = key(card);
        let closed = self.cards.dir.join("closed");
        let to = closed.join(format!("{key}.{now}.json"));
        fs::rename(self.path(&key), to)
            .map_err(|error| format!("cannot move {}: {error}", self.path(&key).display()))
    }

    /// Close what is over, and forget what has been closed for long. `is_over` is asked about every open card. One whose
    /// queue does not exist any more goes when it is as old as that. This is only tidying, so nothing depends on
    /// whether it works.
    pub fn tidy(&self, is_over: impl Fn(&Card) -> bool, now: Time) {
        for card in self.cards.all() {
            let is_gone = |home: &String| {
                let found = fs::metadata(home);
                found.is_err_and(|error| error.kind() == ErrorKind::NotFound)
            };
            let is_old = now - card.asked_at > KEPT;
            if is_over(&card) || (is_old && card.home.as_ref().is_some_and(is_gone)) {
                let _ = self.close(&card, now);
            }
        }
        let closed = fs::read_dir(self.cards.dir.join("closed"));
        for file in closed.into_iter().flatten().flatten() {
            let name = file.file_name().to_string_lossy().into_owned();
            let at = name.strip_suffix(".json").and_then(|name| {
                let (_, at) = name.rsplit_once('.')?;
                at.parse::<Time>().ok()
            });
            if at.is_some_and(|at| now - at > KEPT) {
                let _ = fs::remove_file(file.path());
            }
        }
    }
}
