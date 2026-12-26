//! Terminal support for inbox. Each queue refreshes independently.
mod all;
mod field;
mod full;
mod inbox;
mod object;
mod rows;
mod signs;
use crate::screen::{self, Grid, Screen, Style};
use full::{BG, DIM, GREEN, INK, block};
pub use inbox::*;
use signs::{SAMPLES, Signs};
use std::path::Path;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

/// Why the view has ended
#[derive(Debug, PartialEq)]
pub enum End {
    /// The person has left it, or the terminal is gone.
    Left,
    Signal,
}

type Eyes = Box<dyn FnMut() -> Value + Send>;
/// One of several queues
pub struct Eye {
    /// Both as in the object, for as long as there is none
    pub name: String,
    pub home: String,
    pub look: Eyes,
}

const INPUT: i32 = 0;
const OUTPUT: i32 = 1;
/// Shows the person what has changed in a directory between two commits, such as `main...branch`, while the terminal is
/// as it was before the view. What it returns is for [`Screen::lend`].
pub type ShowDiff<'a> = &'a dyn Fn(&Path, &str) -> Option<String>;
pub const LEAST: (usize, usize) = (40, 8);
pub const DIFF: (&str, &str) = ("d", "diff");
fn too_small((width, height): (usize, usize)) -> Grid {
    let mut grid = Grid::new(width, height, BG);
    let (least, lines) = LEAST;
    let y = height / 2;
    grid.put(1, y.saturating_sub(1), " pefleet ", block(GREEN));
    let text = format!("needs {least} x {lines}. This is {width} x {height}");
    grid.put(1, y, &text, INK);
    let x = grid.put(1, y + 1, "q", Style::bold(GREEN));
    grid.put(x + 1, y + 1, "quit", DIM);
    grid
}

/// What the terminal can show. This asks it, unless that is settled already.
fn signs(screen: &mut Screen, env: impl Fn(&str) -> Option<String>) -> Signs {
    if !screen::is_utf8(env) {
        return Signs::ASCII;
    }
    Signs::of(screen.widths(&SAMPLES).as_deref())
}
fn why_gone(screen: &Screen) -> End {
    if screen.is_told_to_end() {
        End::Signal
    } else {
        End::Left
    }
}

fn real_time() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_secs() as i64)
}

/// For how many seconds the view shows the queue as it was, when it cannot be read. Somebody may be writing it.
const MOMENT: i64 = 3;

struct Source {
    queues: Vec<Value>,
    threads: Vec<Beside>,
    broken: Option<String>,
}

impl Source {
    fn open(eyes: Vec<Eye>) -> Self {
        let (queues, threads) = first_looks(eyes);
        Self {
            queues,
            threads,
            broken: None,
        }
    }

    fn read_again(&mut self) -> bool {
        let mut why = None;
        for (thread, shown) in self.threads.iter_mut().zip(&mut self.queues) {
            why = why.or(thread.end());
            if let Some(next) = thread.take()
                && !is_for_a_moment(shown, &next)
            {
                *shown = next;
            }
        }
        let failed = why.is_some();
        self.broken = self.broken.take().or(why);
        failed
    }

    fn shown(&self) -> impl Iterator<Item = &Value> {
        self.queues.iter().filter(|object| !object.is_null())
    }
}

struct Beside {
    // Dropping the sender wakes the reader without waiting for a slow disk.
    _stop: Sender<()>,
    latest: Arc<Mutex<Option<Value>>>,
    thread: Option<JoinHandle<()>>,
}

impl Beside {
    fn start(mut look: Eyes) -> Self {
        let (stop, done) = mpsc::channel();
        let latest: Arc<Mutex<Option<Value>>> = Arc::default();
        let to = Arc::clone(&latest);
        let thread = screen::beside(move || {
            loop {
                let begun = Instant::now();
                let value = look();
                *to.lock().unwrap_or_else(PoisonError::into_inner) = Some(value);
                let delay = until_the_next_second().max(begun.elapsed());
                if done.recv_timeout(delay) != Err(mpsc::RecvTimeoutError::Timeout) {
                    break;
                }
            }
        });
        Self {
            _stop: stop,
            latest,
            thread: Some(thread),
        }
    }
    fn take(&self) -> Option<Value> {
        let mut latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        latest.take()
    }

    fn is_over(&self) -> bool {
        let thread = self.thread.as_ref();
        thread.is_none_or(JoinHandle::is_finished)
    }

    /// Why the thread has ended, if it has. It only does by itself when something in it is broken.
    fn end(&mut self) -> Option<String> {
        let ended = self.thread.take_if(|thread| thread.is_finished())?;
        let why = ended.join().err()?;
        let text = why.downcast_ref::<String>().cloned();
        let text = text.or_else(|| why.downcast_ref::<&str>().map(|text| text.to_string()));
        Some(text.unwrap_or_default())
    }
}
fn until_the_next_second() -> Duration {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let passed = since.map_or(0, |since| since.subsec_millis());
    // A bit more, so that it is never too early
    Duration::from_millis(u64::from(1005 - passed))
}

const FIRST_WAIT: Duration = Duration::from_secs(3);

/// All at once, because one that gets no answer must not keep the others away. No view exists before this is over, so
/// Ctrl-C ends it as usual.
fn first_looks(eyes: Vec<Eye>) -> (Vec<Value>, Vec<Beside>) {
    let begun = Instant::now();
    let start = |eye: Eye| {
        let unknown = json!({"as_of": real_time(), "goals": [],
            "queue": {"name": eye.name, "home": eye.home, "problem": "no answer yet"}});
        (unknown, Beside::start(eye.look))
    };
    let looks = eyes.into_iter().map(start);
    let looks = looks.collect::<Vec<_>>().into_iter();
    looks
        .map(|(unknown, beside)| {
            let first = loop {
                // One that breaks says why later.
                let over = begun.elapsed() > FIRST_WAIT || beside.is_over();
                match beside.take() {
                    Some(first) => break Some(first),
                    None if over => break None,
                    None => thread::sleep(Duration::from_millis(5)),
                }
            };
            (first.unwrap_or(unknown), beside)
        })
        .unzip()
}

fn is_for_a_moment(shown: &Value, next: &Value) -> bool {
    let fails = |object: &Value| !object["queue"]["problem"].is_null();
    let at = |object| object::number(object, "as_of").unwrap_or(0);
    fails(next) && !fails(shown) && (0..MOMENT).contains(&(at(next) - at(shown)))
}
