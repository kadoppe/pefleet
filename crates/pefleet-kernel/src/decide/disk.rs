//! There is too little room on a disk, or there is enough again.

use super::Work;
use crate::disk::{Room, in_gb};
use crate::json::{get, int};
use crate::text::fmt_secs;
use serde_json::json;

/// Space can go up and down around the limit for hours. A person hears of another shortage only so many seconds after
/// the last time. The log has each of them.
const TELL_AGAIN_SECS: i64 = 3600;

impl Work<'_> {
    /// `least` is the disk with the least room, or nothing if nobody knows. Then goals start.
    pub fn look_at_disk(&mut self, least: Option<&Room>) {
        let (now, limit) = (self.now, self.config.min_free);
        let before = self.queue.shortage();
        let told_at = int(get(self.queue.disk(), "told_at"));
        // The clock can have been set back.
        let is_told = told_at > 0 && (0..TELL_AGAIN_SECS).contains(&(now - told_at));
        let short = least.filter(|room| self.queue.is_too_little(room.free, self.config));
        let record = |path: &str, since, told_at| json!({"path": path, "limit": limit, "since": since, "told_at": told_at});
        match (before, short) {
            (None, None) => {}
            (None, Some(Room { path, free })) => {
                let told_at = if is_told { told_at } else { now };
                self.queue.set_disk(Some(record(path, now, told_at)));
                let text = format!(
                    "only {} are free on the disk of {path}. No new goal starts until {} are, and those under way go on. {}",
                    in_gb(*free),
                    in_gb(self.queue.enough_room(self.config)),
                    self.queue.how_to_make_room()
                );
                let level = if is_told { "INFO" } else { "WARN" };
                self.log(format!("{level} little disk space is left: {text}"));
                if !is_told {
                    self.notify("pefleet: little disk space is left".into(), text);
                }
            }
            // Another disk, or another limit. A person sees that where the reason is shown.
            (Some(old), Some(Room { path, .. })) => {
                if old.path != *path || old.limit != limit {
                    self.queue.set_disk(Some(record(path, old.since, told_at)));
                }
            }
            (Some(old), None) => {
                self.queue.set_disk(Some(json!({"told_at": told_at})));
                let lasted = fmt_secs((now - old.since).max(0));
                self.log(format!(
                    "INFO new goals can start again after {lasted}, in which little disk space was left"
                ));
            }
        }
    }
}
