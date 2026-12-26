//! Whether there is too little room on a disk to start goals. One that has not started would get a worktree, and those
//! under way need what is left. They go on, because only that frees space again.
//!
//! The queue has it in the key `disk`, so that everybody who reads the queue knows why no goal starts, and a person
//! hears of it once, whichever process looks next.

use crate::config::Config;
use crate::queue::{Goal, Queue};
use crate::status::{Status, Time};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// How much is free on the disk where this path is
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Room {
    pub path: String,
    /// In bytes
    pub free: u64,
}

/// There has been too little room since then.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Shortage {
    pub path: String,
    /// `min_free` of the settings by which this was found, in bytes
    pub limit: u64,
    pub since: Time,
}

/// How much a disk needs that has been short. With only the limit, the first new goal could bring the next shortage.
pub fn enough(limit: u64) -> u64 {
    limit.saturating_add(limit / 5)
}

/// Rounded down, so that it never looks like the limit while it is less
pub fn in_gb(bytes: u64) -> String {
    let tenths = bytes / 100_000_000;
    match tenths % 10 {
        0 => format!("{} GB", tenths / 10),
        rest => format!("{}.{rest} GB", tenths / 10),
    }
}

impl Shortage {
    /// So many bytes have to be free before goals start again.
    pub fn needed(&self) -> u64 {
        enough(self.limit)
    }

    pub fn in_words(&self) -> String {
        let needed = in_gb(self.needed());
        format!(
            "no new goal starts until {needed} are free on the disk of {}",
            self.path
        )
    }
}

impl Queue {
    /// Why no new goal starts, if the last look at the disks has found too little room
    pub fn shortage(&self) -> Option<Shortage> {
        // Without `since`, this is only about when a person was told.
        Shortage::deserialize(self.disk()).ok()
    }

    /// The disk that keeps new goals from starting, if any of these does. One that has been short stays so until there is
    /// a fifth more. For all others the limit counts, and for that one too if a person has changed it.
    pub fn short_of<'a>(&self, rooms: &'a [Room], config: &Config) -> Option<&'a Room> {
        let limit = config.min_free;
        let old = self.shortage().filter(|old| old.limit == limit);
        let is_old = |room: &&Room| old.as_ref().is_some_and(|old| old.path == room.path);
        let same = rooms.iter().find(is_old);
        let same = same.filter(|room| room.free < enough(limit));
        let least = rooms.iter().min_by_key(|room| room.free);
        same.or(least.filter(|room| room.free < limit))
    }

    /// The same queue with enough room
    pub(crate) fn with_room(&self) -> Queue {
        let mut queue = self.clone();
        queue.set_disk(None);
        queue
    }

    /// A recorded path says nothing about whether the worktree can go.
    pub fn done_worktrees(&self) -> impl Iterator<Item = &Goal> {
        self.goals().iter().filter(|goal| {
            matches!(goal.status(), Status::Done { .. }) && goal.text("worktree").is_some()
        })
    }

    pub fn worktree_hint(&self) -> Option<String> {
        let count = match self.done_worktrees().count() {
            0 => return None,
            1 => "1 done goal has a worktree recorded".into(),
            n => format!("{n} done goals have worktrees recorded"),
        };
        Some(format!(
            "{count}. See `pefleet list` for cleanup candidates and reasons to keep worktrees"
        ))
    }

    pub fn how_to_make_room(&self) -> String {
        let hint = self
            .worktree_hint()
            .map_or(String::new(), |text| format!("{text}. "));
        format!("{hint}{}", Self::DISK_LIMIT_HINT)
    }

    pub const DISK_LIMIT_HINT: &str =
        "PEFLEET_MIN_FREE_GB sets another limit, and 0 switches this off";
}

/// The key of the queue, if it has one
const KEY: &str = "disk";

impl Queue {
    pub(crate) fn disk(&self) -> &Value {
        self.top(KEY)
    }

    pub(crate) fn set_disk(&mut self, record: Option<Value>) {
        self.set_top(KEY, record);
    }
}
