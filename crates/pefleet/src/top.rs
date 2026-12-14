//! `top`: the queue on the whole screen. It shows an object again and again, which comes from the caller or from a file.
//! It only looks and changes nothing.
//!
//! Below the size of the full view, it is a small one with words. Both can open a goal, or the help.
//!
//! Of pefleet, this uses nothing but the screen. Whoever wants another view can build it from the same object.

mod choice;
mod details;
mod full;
mod object;
mod panels;
mod past;
mod pulse;
mod rows;
mod signs;
mod small;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::screen::{self, Depth, Grid, Key, Screen, Style};
use choice::{Page, Person, Picture};
use full::{BG, DIM, FIRST_SPAN, GREEN, INK, Look, SMALLEST, SPANS, block};
use signs::{SAMPLES, Signs};

/// Why the view has ended
#[derive(Debug, PartialEq)]
pub enum End {
    /// The person has left it, or the terminal is gone.
    Left,
    Signal,
}

/// Gives the object as it is now, with this many seconds of the past.
pub type Eyes = Box<dyn FnMut(i64) -> Value + Send>;

/// Where the object comes from
pub enum From {
    Look(Eyes),
    /// Somebody else writes it. Without `texts`, what the workers use their tools for is not shown.
    File {
        path: PathBuf,
        texts: bool,
    },
}

pub fn has_terminal() -> bool {
    screen::is_terminal(INPUT) && screen::is_terminal(OUTPUT)
}

const INPUT: i32 = 0;
const OUTPUT: i32 = 1;

/// What the person has asked for
#[derive(Default)]
pub struct Wishes {
    /// Without what moves only for decoration
    pub still: bool,
    /// Only with characters that every terminal has
    pub ascii: bool,
}

/// Show the object until the person leaves, and get it again each second. `local` is the time where the person is, as
/// `YYYY-MM-DD hh:mm:ss`.
pub fn run(from: From, wishes: &Wishes, local: fn(i64) -> String) -> Result<End, String> {
    let mut source = Source::open(from)?;
    let end = show(&mut source, wishes, local)?;
    match source.broken {
        Some(why) if end == End::Left => Err(format!("top could not look any more: {why}")),
        _ => Ok(end),
    }
}

/// The view for this size with what is open over it. `pages` are from the first that was opened to the last.
fn draw(object: &Value, look: &Look, pages: &[Page]) -> Picture {
    let (width, height) = look.size;
    if width < small::LEAST.0 || height < small::LEAST.1 {
        return Picture {
            grid: too_small(look.size),
            choices: Vec::new(),
        };
    }
    let mut below = pages.iter().rev();
    let alone = below.find_map(|page| match page {
        Page::Part(part) => Some(*part),
        _ => None,
    });
    let mut picture = match alone {
        Some(part) => small::alone(object, look, part),
        None if width < SMALLEST.0 || height < SMALLEST.1 => small::draw(object, look),
        None => full::draw(object, look),
    };
    if let Some(page @ (Page::Goal(_) | Page::Help)) = pages.last() {
        details::over(&mut picture.grid, object, look, page);
    }
    look.signs.replace(&mut picture.grid);
    picture
}

fn too_small((width, height): (usize, usize)) -> Grid {
    let mut grid = Grid::new(width, height, BG);
    let (least, lines) = small::LEAST;
    let y = height / 2;
    grid.put(1, y.saturating_sub(1), " pefleet ", block(GREEN));
    let text = format!("needs {least} x {lines}. This is {width} x {height}");
    grid.put(1, y, &text, INK);
    let x = grid.put(1, y + 1, "q", Style::bold(GREEN));
    grid.put(x + 1, y + 1, "quit", DIM);
    grid
}

/// What the terminal can show. This asks it, unless that is settled already.
fn signs(screen: &mut Screen, ascii: bool, env: impl Fn(&str) -> Option<String>) -> Signs {
    if ascii || !screen::is_utf8(env) {
        return Signs::ASCII;
    }
    Signs::of(screen.widths(&SAMPLES).as_deref())
}

fn show(source: &mut Source, wishes: &Wishes, local: fn(i64) -> String) -> Result<End, String> {
    let env = |name: &str| std::env::var(name).ok();
    let depth = Depth::of(env);
    // Over SSH, each byte has a longer way.
    let pace = match env("SSH_CONNECTION") {
        Some(_) => Duration::from_millis(250),
        None => Duration::from_millis(100),
    };
    let mut screen = Screen::open(INPUT, OUTPUT, depth)?;
    let signs = signs(&mut screen, wishes.ascii, env);
    let start = Instant::now();
    let (mut still, mut span) = (wishes.still, FIRST_SPAN);
    let mut person = Person::default();
    loop {
        let begun = Instant::now();
        if source.read_again() {
            screen.forget();
        }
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
            chosen: person.chosen.as_ref(),
            colors: depth != Depth::Plain,
            signs,
        };
        let Picture { grid, mut choices } = draw(&source.object, &look, &person.pages);
        if screen.show(grid).is_err() {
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
                Key::Char('q' | '\u{3}') => return Ok(End::Left),
                Key::Char('m') => still = !still,
                // Ctrl-L, as elsewhere: something has written over the view.
                Key::Char('\u{c}') => screen.forget(),
                Key::Char('t') => span = (span + 1) % SPANS.len(),
                Key::Char('T') => span = (span + SPANS.len() - 1) % SPANS.len(),
                key => {
                    let open = person.pages.len();
                    person.press(key, &choices);
                    // Nobody has seen yet what can be chosen now.
                    if person.pages.len() != open {
                        choices.clear();
                    }
                }
            }
        }
        source.want(SPANS[span].0);
    }
}

fn real_time() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_secs() as i64)
}

/// For how many seconds the view shows the queue as it was, when it cannot be read. Somebody may be writing it.
const MOMENT: i64 = 3;

/// The object, and where the next one comes from
struct Source {
    object: Value,
    /// How often the worker of each goal has written something, as far as anybody saw
    turns: BTreeMap<String, usize>,
    feed: Feed,
    /// Why no object comes any more
    broken: Option<String>,
}

enum Feed {
    File {
        path: PathBuf,
        texts: bool,
        bytes: Vec<u8>,
        read_at: Instant,
    },
    Thread(Beside),
}

/// A thread that looks, so that the view still answers when a look takes long. It ends when this is dropped, but nobody
/// waits for that: what it reads may never answer.
struct Beside {
    span: i64,
    spans: Sender<i64>,
    /// The latest object, until the view takes it. If the terminal takes nothing for a while, the older ones are gone.
    latest: Arc<Mutex<Option<Value>>>,
    thread: Option<JoinHandle<()>>,
}

impl Beside {
    fn start(look: Eyes, span: i64) -> Beside {
        let (spans, wanted) = mpsc::channel();
        let latest = Arc::default();
        let to = Arc::clone(&latest);
        let thread = screen::beside(move || follow(look, span, &wanted, &to));
        Beside {
            span,
            spans,
            latest,
            thread: Some(thread),
        }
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

/// Look at the beginning of each second, so that the clock in the view goes evenly, and at once for another span.
fn follow(mut look: Eyes, mut span: i64, wanted: &Receiver<i64>, to: &Mutex<Option<Value>>) {
    loop {
        let wait = match wanted.try_recv() {
            Ok(new) => {
                span = new;
                continue;
            }
            Err(mpsc::TryRecvError::Disconnected) => return,
            Err(mpsc::TryRecvError::Empty) => {
                let begun = Instant::now();
                let object = look(span);
                *to.lock().unwrap_or_else(PoisonError::into_inner) = Some(object);
                // If a look takes long, at most half of the time goes into looking.
                until_the_next_second().max(begun.elapsed())
            }
        };
        match wanted.recv_timeout(wait) {
            Ok(new) => span = new,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn until_the_next_second() -> Duration {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let passed = since.map_or(0, |since| since.subsec_millis());
    // A bit more, so that it is never too early
    Duration::from_millis(u64::from(1005 - passed))
}

impl Source {
    fn open(from: From) -> Result<Source, String> {
        let (object, feed) = match from {
            From::Look(mut look) => {
                // The first time before there is a view, so that Ctrl-C ends it as usual.
                let span = SPANS[FIRST_SPAN].0;
                (look(span), Feed::Thread(Beside::start(look, span)))
            }
            From::File { path, texts } => {
                let (bytes, object) = whole_file(&path, texts)?;
                let read_at = Instant::now();
                let feed = Feed::File {
                    path,
                    texts,
                    bytes,
                    read_at,
                };
                (object, feed)
            }
        };
        Ok(Source {
            object,
            turns: BTreeMap::new(),
            feed,
            broken: None,
        })
    }

    /// Take the next object if there is one. Returns whether a message of this program may be in the view.
    fn read_again(&mut self) -> bool {
        let (next, why) = match &mut self.feed {
            Feed::File {
                path,
                texts,
                bytes,
                read_at,
            } => (changed_file(path, *texts, bytes, read_at), None),
            Feed::Thread(beside) => {
                let why = beside.end();
                let mut latest = beside.latest.lock().unwrap_or_else(PoisonError::into_inner);
                (latest.take(), why)
            }
        };
        if let Some(next) = next.filter(|next| !is_for_a_moment(&self.object, next)) {
            turn(&mut self.turns, &self.object, &next);
            self.object = next;
        }
        let is_new = why.is_some();
        self.broken = self.broken.take().or(why);
        is_new
    }

    /// From now on, with this many seconds of the past. Whoever writes a file decides that alone.
    fn want(&mut self, span: i64) {
        if let Feed::Thread(beside) = &mut self.feed
            && beside.span != span
        {
            beside.span = span;
            // If the thread has ended, `end` says why.
            let _ = beside.spans.send(span);
        }
    }
}

/// Could the queue be read until just now? Then the view stays, and the next object may be right again.
fn is_for_a_moment(shown: &Value, next: &Value) -> bool {
    let fails = |object: &Value| !object["queue"]["problem"].is_null();
    let at = |object| object::number(object, "as_of").unwrap_or(0);
    fails(next) && !fails(shown) && (0..MOMENT).contains(&(at(next) - at(shown)))
}

/// Somebody may be writing the file at this moment, so this waits a bit for the end of the object.
fn whole_file(path: &Path, texts: bool) -> Result<(Vec<u8>, Value), String> {
    let cannot = |why: String| format!("cannot read {}: {why}", path.display());
    let begun = Instant::now();
    loop {
        let bytes = fs::read(path).map_err(|error| cannot(error.to_string()))?;
        match parse(&bytes, texts) {
            Ok(object) => return Ok((bytes, object)),
            Err(_) if begun.elapsed() < Duration::from_secs(2) && is_file(path) => {
                thread::sleep(Duration::from_millis(50));
            }
            Err(why) => return Err(cannot(why)),
        }
    }
}

/// What is in the file now, once a second. Whoever writes the file may be in the middle of it. Then the last object that
/// was whole stays, and the view says how old it is.
fn changed_file(
    path: &Path,
    texts: bool,
    before: &mut Vec<u8>,
    read_at: &mut Instant,
) -> Option<Value> {
    if read_at.elapsed() < Duration::from_secs(1) {
        return None;
    }
    *read_at = Instant::now();
    if !is_file(path) {
        return None;
    }
    let bytes = fs::read(path).ok().filter(|bytes| bytes != before)?;
    let object = parse(&bytes, texts).ok()?;
    *before = bytes;
    Some(object)
}

/// Not a pipe: to open one again could wait forever.
fn is_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|file| file.is_file())
}

/// The first object in a text. There may be one line for each queue.
fn parse(text: &[u8], texts: bool) -> Result<Value, String> {
    let first = serde_json::Deserializer::from_slice(text)
        .into_iter()
        .next();
    match first {
        Some(Ok(mut object @ Value::Object(_))) if object["as_of"].is_i64() => {
            if !texts {
                without_texts(&mut object);
            }
            Ok(object)
        }
        Some(Err(error)) => Err(error.to_string()),
        _ => Err("this is not the state of a queue".into()),
    }
}

/// Take away what the workers use their tools for, as if the object had been made without it.
fn without_texts(object: &mut Value) {
    let mut clear = |list: &str, place: &str| {
        for one in object[list].as_array_mut().into_iter().flatten() {
            if let Some(text) = one.pointer_mut(place) {
                *text = Value::Null;
            }
        }
    };
    clear("goals", "/doing/text");
    clear("wire", "/text");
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
