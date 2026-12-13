//! `top`: the queue on the whole screen. So far, it shows an object that another program has written to a file. It
//! only looks and changes nothing.
//!
//! Of pefleet, this uses nothing but the screen. Whoever wants another view can build it from the same object.

mod full;
mod object;
mod panels;
mod past;
mod pulse;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::screen::{Depth, Screen};
use full::{FIRST_SPAN, Look, SPANS};

/// Why the view has ended
#[derive(Debug, PartialEq)]
pub enum End {
    /// The person has left it, or the terminal is gone.
    Left,
    Signal,
}

/// Show the object in this file until the person leaves, and read it again each second. `local` is the time where the
/// person is, as `YYYY-MM-DD hh:mm:ss`.
pub fn run(from: &Path, still: bool, local: fn(i64) -> String) -> Result<End, String> {
    let mut source = Source::open(from)?;
    let env = |name| std::env::var(name).ok();
    let depth = Depth::of(env("COLORTERM").as_deref());
    // Over SSH, each byte has a longer way.
    let pace = match env("SSH_CONNECTION") {
        Some(_) => Duration::from_millis(250),
        None => Duration::from_millis(100),
    };
    let mut screen = Screen::open(0, 1, depth)?;
    let start = Instant::now();
    let (mut still, mut span) = (still, FIRST_SPAN);
    loop {
        let begun = Instant::now();
        source.read_again();
        let now = source.object["as_of"].as_i64().unwrap_or(0);
        let look = Look {
            size: screen.size(),
            now,
            age: real_time() - now,
            clock: start.elapsed().as_secs_f64(),
            still,
            span,
            tint: depth == Depth::Full,
            turns: &source.turns,
            local,
        };
        if screen.show(full::draw(&source.object, &look)).is_err() {
            return Ok(if screen.is_told_to_end() {
                End::Signal
            } else {
                End::Left
            });
        }
        // What is left until the next picture. If this one took longer, the next one shows how things are by then.
        let pace = if still {
            pace.max(Duration::from_millis(250))
        } else {
            pace
        };
        let wait = pace.saturating_sub(begun.elapsed()).as_millis();
        let keys = screen.keys(wait.max(1) as u64);
        if screen.is_told_to_end() {
            return Ok(End::Signal);
        }
        let Some(keys) = keys else {
            return Ok(End::Left);
        };
        for key in keys {
            match key {
                'q' | '\u{3}' => return Ok(End::Left),
                'm' => still = !still,
                // Ctrl-L, as elsewhere: something has written over the view.
                '\u{c}' => screen.forget(),
                't' => span = (span + 1) % SPANS.len(),
                'T' => span = (span + SPANS.len() - 1) % SPANS.len(),
                _ => {}
            }
        }
    }
}

fn real_time() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_secs() as i64)
}

/// The file with the object
struct Source<'a> {
    path: &'a Path,
    text: Vec<u8>,
    object: Value,
    read_at: Instant,
    /// How often the worker of each goal has written something, as far as anybody saw
    turns: BTreeMap<String, usize>,
}

impl Source<'_> {
    fn open(path: &Path) -> Result<Source<'_>, String> {
        let cannot = |why: String| format!("cannot read {}: {why}", path.display());
        let begun = Instant::now();
        let (text, object) = loop {
            let text = fs::read(path).map_err(|error| cannot(error.to_string()))?;
            match parse(&text) {
                Ok(object) => break (text, object),
                // Somebody may be writing it at this moment.
                Err(_) if begun.elapsed() < Duration::from_secs(2) && is_file(path) => {
                    thread::sleep(Duration::from_millis(50));
                }
                Err(why) => return Err(cannot(why)),
            }
        };
        Ok(Source {
            path,
            object,
            text,
            read_at: Instant::now(),
            turns: BTreeMap::new(),
        })
    }

    /// Whoever writes the file may be in the middle of it. Then the last object that was whole stays, and the view says
    /// how old it is.
    fn read_again(&mut self) {
        if self.read_at.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.read_at = Instant::now();
        if !is_file(self.path) {
            return;
        }
        let Ok(text) = fs::read(self.path) else {
            return;
        };
        if text == self.text {
            return;
        }
        if let Ok(object) = parse(&text) {
            turn(&mut self.turns, &self.object, &object);
            (self.text, self.object) = (text, object);
        }
    }
}

/// Not a pipe: to open one again could wait forever.
fn is_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|file| file.is_file())
}

/// The first object in a text. There may be one line for each queue.
fn parse(text: &[u8]) -> Result<Value, String> {
    let first = serde_json::Deserializer::from_slice(text)
        .into_iter()
        .next();
    match first {
        Some(Ok(object @ Value::Object(_))) if object["as_of"].is_i64() => Ok(object),
        Some(Err(error)) => Err(error.to_string()),
        _ => Err("this is not the state of a queue".into()),
    }
}

/// Count each goal whose worker has written something between these two.
fn turn(turns: &mut BTreeMap<String, usize>, before: &Value, after: &Value) {
    let records = |object: &Value| -> BTreeMap<String, i64> {
        let goals = object::list(object, "goals").iter();
        goals
            .filter_map(|goal| {
                let name = object::text(goal, "goal").to_string();
                object::number(goal, "record_at").map(|at| (name, at))
            })
            .collect()
    };
    let before = records(before);
    for (goal, at) in records(after) {
        if before.get(&goal) != Some(&at) {
            *turns.entry(goal).or_default() += 1;
        }
    }
}

#[cfg(test)]
mod tests;
