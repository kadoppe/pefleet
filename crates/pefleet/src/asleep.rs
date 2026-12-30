//! How long the machine has been asleep. Nobody has to ask the system whether it slept: one of its clocks goes on
//! during sleep, another one stands still, and nothing else makes a difference between the two.
//!
//! So a round that takes long is no sleep, and neither is a wall clock that somebody sets. macOS and Linux have both
//! clocks, but `CLOCK_MONOTONIC` goes on during sleep on macOS and stands still on Linux.
//!
//! [`std::time::Instant`] stands still on both, so the time limits of programs need nothing of this.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

#[cfg(target_vendor = "apple")]
const CLOCKS: [libc::clockid_t; 2] = [libc::CLOCK_UPTIME_RAW, libc::CLOCK_MONOTONIC_RAW];
#[cfg(not(target_vendor = "apple"))]
const CLOCKS: [libc::clockid_t; 2] = [libc::CLOCK_MONOTONIC, libc::CLOCK_BOOTTIME];

/// Readers can see a wake before the daemon writes it down.
pub fn moment(wall: i64) -> pefleet_kernel::follow::Moment {
    pefleet_kernel::follow::Moment {
        wall,
        sample: sample(),
    }
}

pub fn sample() -> Option<pefleet_kernel::follow::Sample> {
    let [awake, all] = CLOCKS.map(read);
    let total = all?;
    Some(pefleet_kernel::follow::Sample {
        total: total.as_millis().try_into().ok()?,
        sleep: total.saturating_sub(awake?).as_millis().try_into().ok()?,
    })
}

/// Since the machine was started. Zero if the system does not say.
fn in_total() -> Duration {
    let [awake, all] = CLOCKS.map(read);
    let both = awake.zip(all);
    both.map_or(Duration::ZERO, |(awake, all)| all.saturating_sub(awake))
}

fn read(clock: libc::clockid_t) -> Option<Duration> {
    // SAFETY: timespec is a plain C structure, for which all zeros is a valid value.
    let mut time: libc::timespec = unsafe { std::mem::zeroed() };
    // SAFETY: `time` is a valid place to write to for the time of the call.
    let result = unsafe { libc::clock_gettime(clock, &mut time) };
    let secs = u64::try_from(time.tv_sec).ok()?;
    let nanos = u32::try_from(time.tv_nsec).ok()?;
    (result == 0).then(|| Duration::new(secs, nanos))
}

/// Notices sleep from the moment when this was made
pub struct Sleeper {
    /// What [`in_total`] said when the last sleep was written down
    known: Mutex<Duration>,
}

/// Sleep that is not written down yet
pub struct News {
    pub secs: i64,
    total: Duration,
}

impl Sleeper {
    pub fn new() -> Self {
        Sleeper {
            known: Mutex::new(in_total()),
        }
    }

    pub fn news(&self) -> Option<News> {
        let total = in_total();
        let known = *self.known.lock().unwrap_or_else(PoisonError::into_inner);
        let new = total.saturating_sub(known);
        // The two clocks are not read at the same moment.
        (new >= Duration::from_secs(1)).then(|| News {
            // Rather a second too many, since the times in the queue are whole seconds too
            secs: new.as_secs() as i64 + i64::from(new.subsec_nanos() > 0),
            total,
        })
    }

    pub fn is_written(&self, news: &News) {
        *self.known.lock().unwrap_or_else(PoisonError::into_inner) = news.total;
    }
}
