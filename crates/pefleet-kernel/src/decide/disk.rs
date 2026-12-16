//! There is too little room on a disk, or there is enough again.

use super::Work;
use crate::disk::{Room, enough, in_gb};
use crate::json::{get, int};
use crate::status::Time;
use crate::text::fmt_secs;
use serde_json::json;

/// Space can go up and down around the limit for hours. A person hears of another shortage only so many seconds after
/// the last time. The log has each of them.
const TELL_AGAIN_SECS: i64 = 3600;

impl Work<'_> {
    /// Of a disk that is missing, nobody knows how much is free. It keeps no goal from starting.
    pub fn look_at_disks(&mut self, rooms: &[Room]) {
        let (now, limit) = (self.now, self.config.min_free);
        let before = self.queue.shortage();
        let told_at = int(get(self.queue.disk(), "told_at"));
        // The clock can have been set back.
        let is_told = told_at > 0 && (0..TELL_AGAIN_SECS).contains(&(now - told_at));
        match (before, self.queue.short_of(rooms, self.config)) {
            (None, None) => {}
            (Some(old), None) => {
                self.queue.set_disk(Some(json!({"told_at": told_at})));
                let lasted = fmt_secs((now - old.since).max(0));
                self.log(format!(
                    "INFO new goals can start again after {lasted}, in which little disk space was left"
                ));
            }
            (Some(old), Some(room)) if old.path == room.path => {
                // It came too soon after another one for a notice, and has lasted since.
                if told_at < old.since && !is_told {
                    self.short_of_space(room, old.since, now);
                    self.tell_of(room);
                } else if old.limit != limit {
                    self.short_of_space(room, old.since, told_at);
                }
            }
            // Also if it was another disk until now: what a person has done about that one does not help here.
            (_, Some(room)) if is_told => {
                self.short_of_space(room, now, told_at);
                let text = self.about(room);
                self.log(format!("INFO little disk space is left: {text}"));
            }
            (_, Some(room)) => {
                self.short_of_space(room, now, now);
                self.tell_of(room);
            }
        }
    }

    fn short_of_space(&mut self, room: &Room, since: Time, told_at: Time) {
        self.queue.set_disk(Some(json!({
            "path": room.path, "limit": self.config.min_free, "since": since, "told_at": told_at
        })));
    }

    fn tell_of(&mut self, room: &Room) {
        let text = self.about(room);
        self.log(format!("WARN {}{text}", crate::text::SHORT_OF_SPACE));
        self.notify("pefleet: little disk space is left".into(), text);
    }

    fn about(&self, Room { path, free }: &Room) -> String {
        format!(
            "only {} are free on the disk of {path}. No new goal starts until {} are, and those under way go on. {}",
            in_gb(*free),
            in_gb(enough(self.config.min_free)),
            self.queue.how_to_make_room()
        )
    }
}
