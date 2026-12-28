//! The checks whose programs run in threads of this process, beside the rounds of the daemon.
//!
//! A thread only runs the program. Beginning the check, writing its answer and following what comes of it stay
//! with the thread of the rounds, so that this process still does one thing at a time with the queue and the
//! terminal. `recover` in the rounds relies on that.

use std::any::Any;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};

use pefleet_kernel::Queue;

use crate::checks::Held;
use crate::extension::{CheckAnswer, Job};
use crate::stop;

/// A check that has begun, as the queue says. Its lock file goes away with this, so drop it only after the answer is
/// written: whoever finds the lock free then finds the record gone.
pub struct Begun {
    /// The queue right after that
    pub queue: Queue,
    pub run: String,
    pub name: String,
    pub held: io::Result<Held>,
}

/// A check whose program has ended in a thread of this process
pub struct Landed {
    pub id: String,
    pub begun: Begun,
    /// The answer, or what a panic in the thread left
    pub ended: Result<CheckAnswer, Box<dyn Any + Send>>,
}

struct Flight {
    id: String,
    begun: Begun,
    thread: JoinHandle<CheckAnswer>,
    stop: &'static AtomicBool,
}

impl Flight {
    fn land(self) -> Landed {
        Landed {
            id: self.id,
            begun: self.begun,
            ended: self.thread.join(),
        }
    }
}

/// The checks that run beside. Only the thread of the rounds uses this.
#[derive(Default)]
pub struct Beside {
    flights: Mutex<Vec<Flight>>,
}

impl Beside {
    fn flights(&self) -> MutexGuard<'_, Vec<Flight>> {
        // A panic in between cannot leave the list half changed.
        self.flights.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Run the program of a check in a thread. Signals stay with the other threads. If `stop` is set, the program
    /// is cut off, and what it answers is no answer. Gives the check back if there is no thread for it.
    pub fn start(
        &self,
        id: &str,
        begun: Begun,
        job: Job,
        stop: &'static AtomicBool,
    ) -> Result<(), Box<(Begun, io::Error)>> {
        let name = format!("check {id}");
        let run = begun.run.clone();
        let spawned = stop::without_signals(|| {
            thread::Builder::new()
                .name(name)
                .spawn(move || job.run_check(&run, stop))
        });
        match spawned {
            Ok(thread) => {
                let id = id.into();
                let flight = Flight {
                    id,
                    begun,
                    thread,
                    stop,
                };
                self.flights().push(flight);
                Ok(())
            }
            Err(error) => Err(Box::new((begun, error))),
        }
    }

    /// Is this run one of ours, whose answer has not been taken yet? Then nobody else may judge its lock file. The
    /// thread of the rounds writes the answer of a run that it takes before it asks this again.
    pub fn owns(&self, run: &str) -> bool {
        self.flights().iter().any(|flight| flight.begun.run == run)
    }

    pub fn is_empty(&self) -> bool {
        self.flights().is_empty()
    }

    /// Has the program of one of them ended?
    pub fn any_finished(&self) -> bool {
        self.flights()
            .iter()
            .any(|flight| flight.thread.is_finished())
    }

    /// Take those whose program has ended.
    pub fn take_finished(&self) -> Vec<Landed> {
        let finished = {
            let mut flights = self.flights();
            let (finished, running) = flights
                .drain(..)
                .partition(|flight: &Flight| flight.thread.is_finished());
            *flights = running;
            finished
        };
        finished.into_iter().map(Flight::land).collect()
    }

    /// Wait for all of them, and take them. A program ends by its time limit, or at once if its `stop` is set.
    pub fn take_all(&self) -> Vec<Landed> {
        let flights = std::mem::take(&mut *self.flights());
        flights.into_iter().map(Flight::land).collect()
    }
}

impl Drop for Beside {
    /// Only after a panic is anything left here. Then the programs end before their lock files go, so that nobody
    /// takes a check for over while its program still works in the worktree. The records say `running`, and the
    /// next daemon runs the checks again.
    fn drop(&mut self) {
        for flight in std::mem::take(&mut *self.flights()) {
            flight.stop.store(true, Ordering::Relaxed);
            drop(flight.land());
        }
    }
}
