//! The terminal of the person, as a grid of cells: what has changed since the last picture, the keys, and giving
//! everything back at the end.

use std::ffi::CStr;
use std::fmt::Write;
use std::io;
use std::mem;
use std::os::fd::RawFd;
use std::panic;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, Once, PoisonError};
use std::thread::{self, JoinHandle, ThreadId};
use std::time::{Duration, Instant};

use crate::stop;

pub type Color = [u8; 3];

/// Between `a` (0) and `b` (1)
pub fn mix(a: Color, b: Color, part: f64) -> Color {
    let part = part.clamp(0.0, 1.0);
    let mut mixed = a;
    for (from, to) in mixed.iter_mut().zip(b) {
        *from = (f64::from(*from) + (f64::from(to) - f64::from(*from)) * part).round() as u8;
    }
    mixed
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    /// [`COVERED`] if the wide character in the cell before needs this one too
    pub ch: char,
    pub fg: Color,
    pub bg: Color,
    pub bold: bool,
}

const COVERED: char = '\0';

#[derive(Clone)]
pub struct Grid {
    pub width: usize,
    pub height: usize,
    cells: Vec<Cell>,
    /// The terminal counts some characters in another way than [`width`] does. Then only ASCII is certain.
    doubtful: bool,
    /// Where the person writes, as column and line. An input method shows there what is not finished yet. Without it, the
    /// cursor is hidden.
    pub cursor: Option<(usize, usize)>,
}

impl Grid {
    pub fn new(width: usize, height: usize, bg: Color) -> Grid {
        let blank = Cell {
            ch: ' ',
            fg: bg,
            bg,
            bold: false,
        };
        Grid {
            width,
            height,
            cells: vec![blank; width * height],
            doubtful: false,
            cursor: None,
        }
    }

    pub fn cell(&self, x: usize, y: usize) -> Option<&Cell> {
        self.at(x, y).map(|at| &self.cells[at])
    }

    fn at(&self, x: usize, y: usize) -> Option<usize> {
        (x < self.width && y < self.height).then(|| y * self.width + x)
    }

    /// Put one character there. Without a background, the one that is there stays.
    pub fn set(&mut self, x: usize, y: usize, ch: char, fg: Color, bg: Option<Color>, bold: bool) {
        let Some(at) = self.at(x, y) else { return };
        let wide = width(ch) == 2;
        if wide && x + 1 >= self.width {
            return;
        }
        // Half of a wide character cannot stay.
        if self.cells[at].ch == COVERED && x > 0 {
            self.cells[at - 1].ch = ' ';
        }
        let last = at + usize::from(wide);
        if x + usize::from(wide) + 1 < self.width && self.cells[last + 1].ch == COVERED {
            self.cells[last + 1].ch = ' ';
        }
        for (at, ch) in (at..=last).zip([ch, COVERED]) {
            let bg = bg.unwrap_or(self.cells[at].bg);
            self.cells[at] = Cell { ch, fg, bg, bold };
        }
    }

    /// Put a text there, and return the column after it. What does not fit into the line is left out.
    pub fn put(&mut self, x: usize, y: usize, text: &str, style: impl Into<Style>) -> usize {
        let Style { fg, bg, bold } = style.into();
        let mut x = x;
        for ch in harmless(text) {
            self.set(x, y, ch, fg, bg, bold);
            x += width(ch);
        }
        x
    }

    /// Show others in place of some characters, for a terminal that cannot show them as they are meant.
    pub fn replace(&mut self, other: impl Fn(char) -> char) {
        self.doubtful = true;
        for cell in &mut self.cells {
            cell.ch = other(cell.ch);
        }
    }

    /// The characters alone, one line for each row
    pub fn text(&self) -> String {
        let mut text = String::new();
        for row in self.cells.chunks(self.width.max(1)) {
            let line: String = row.iter().map(|c| c.ch).filter(|c| *c != COVERED).collect();
            text.push_str(line.trim_end());
            text.push('\n');
        }
        text
    }
}

/// The characters of a line, as they can be shown. A text can come from anywhere, and nothing in it may steer the terminal.
pub fn harmless(text: &str) -> impl Iterator<Item = char> {
    let shown = text.chars();
    let shown = shown.map(|ch| if ch.is_control() { ' ' } else { ch });
    shown.filter(|ch| width(*ch) > 0)
}

#[derive(Clone, Copy)]
pub struct Style {
    pub fg: Color,
    pub bg: Option<Color>,
    pub bold: bool,
}

impl From<Color> for Style {
    fn from(fg: Color) -> Style {
        Style {
            fg,
            bg: None,
            bold: false,
        }
    }
}

impl Style {
    pub fn bold(fg: Color) -> Style {
        Style {
            bold: true,
            ..fg.into()
        }
    }

    pub fn on(self, bg: Color) -> Style {
        Style {
            bg: Some(bg),
            ..self
        }
    }
}

/// How many columns a character takes. Those that are "ambiguous" in Unicode count as one.
pub fn width(ch: char) -> usize {
    const NONE: [(u32, u32); 15] = [
        (0x0300, 0x036f),
        (0x0483, 0x0489),
        (0x0591, 0x05bd),
        (0x064b, 0x065f),
        (0x0e31, 0x0e31),
        (0x0e34, 0x0e3a),
        (0x0e47, 0x0e4e),
        (0x0eb1, 0x0ebc),
        (0x200b, 0x200f),
        (0x202a, 0x202e),
        (0x2060, 0x206f),
        (0x20d0, 0x20ff),
        (0x3099, 0x309a),
        (0xfe00, 0xfe0f),
        (0xe0000, 0xe01ef),
    ];
    const TWO: [(u32, u32); 80] = [
        (0x1100, 0x115f),
        (0x231a, 0x231b),
        (0x2329, 0x232a),
        (0x23e9, 0x23ec),
        (0x23f0, 0x23f0),
        (0x23f3, 0x23f3),
        (0x25fd, 0x25fe),
        (0x2614, 0x2615),
        (0x2648, 0x2653),
        (0x267f, 0x267f),
        (0x2693, 0x2693),
        (0x26a1, 0x26a1),
        (0x26aa, 0x26ab),
        (0x26bd, 0x26be),
        (0x26c4, 0x26c5),
        (0x26ce, 0x26ce),
        (0x26d4, 0x26d4),
        (0x26ea, 0x26ea),
        (0x26f2, 0x26f3),
        (0x26f5, 0x26f5),
        (0x26fa, 0x26fa),
        (0x26fd, 0x26fd),
        (0x2705, 0x2705),
        (0x270a, 0x270b),
        (0x2728, 0x2728),
        (0x274c, 0x274c),
        (0x274e, 0x274e),
        (0x2753, 0x2755),
        (0x2757, 0x2757),
        (0x2795, 0x2797),
        (0x27b0, 0x27b0),
        (0x27bf, 0x27bf),
        (0x2b1b, 0x2b1c),
        (0x2b50, 0x2b50),
        (0x2b55, 0x2b55),
        (0x2e80, 0x303e),
        (0x3041, 0x3247),
        (0x3250, 0x4dbf),
        (0x4e00, 0xa4c6),
        (0xa960, 0xa97c),
        (0xac00, 0xd7a3),
        (0xf900, 0xfaff),
        (0xfe10, 0xfe6b),
        (0xff01, 0xff60),
        (0xffe0, 0xffe6),
        (0x16fe0, 0x18d08),
        (0x1aff0, 0x1b2fb),
        (0x1f004, 0x1f004),
        (0x1f0cf, 0x1f0cf),
        (0x1f18e, 0x1f18e),
        (0x1f191, 0x1f19a),
        (0x1f200, 0x1f320),
        (0x1f32d, 0x1f335),
        (0x1f337, 0x1f37c),
        (0x1f37e, 0x1f393),
        (0x1f3a0, 0x1f3ca),
        (0x1f3cf, 0x1f3d3),
        (0x1f3e0, 0x1f3f0),
        (0x1f3f4, 0x1f3f4),
        (0x1f3f8, 0x1f43e),
        (0x1f440, 0x1f440),
        (0x1f442, 0x1f4fc),
        (0x1f4ff, 0x1f53d),
        (0x1f54b, 0x1f54e),
        (0x1f550, 0x1f567),
        (0x1f57a, 0x1f57a),
        (0x1f595, 0x1f596),
        (0x1f5a4, 0x1f5a4),
        (0x1f5fb, 0x1f64f),
        (0x1f680, 0x1f6c5),
        (0x1f6cc, 0x1f6cc),
        (0x1f6d0, 0x1f6d2),
        (0x1f6d5, 0x1f6df),
        (0x1f6eb, 0x1f6ec),
        (0x1f6f4, 0x1f6fc),
        (0x1f7e0, 0x1f7f0),
        (0x1f90c, 0x1f93a),
        (0x1f93c, 0x1f945),
        (0x1f947, 0x1f9ff),
        (0x1fa70, 0x1faf8),
    ];
    let code = ch as u32;
    let within = |ranges: &[(u32, u32)]| ranges.iter().any(|(a, b)| (*a..=*b).contains(&code));
    match code {
        0..0x300 => 1,
        _ if within(&NONE) => 0,
        _ if within(&TWO) || (0x20000..=0x3fffd).contains(&code) => 2,
        _ => 1,
    }
}

/// Do all terminals agree on the width of this character? Of the others, some are newer than the terminal.
fn is_certain(ch: char) -> bool {
    matches!(ch as u32,
        0..0x300 | 0x2010..0x2027 | 0x2500..0x25fd | 0x2800..0x2900 | 0x3041..0x3097 | 0x30a0..0x3100
        | 0x4e00..0xa000 | 0xac00..0xd7a4 | 0xff01..0xff61)
}

pub fn columns(text: &str) -> usize {
    text.chars().map(width).sum()
}

/// Shorten a text to this many columns, with `…` at the end.
pub fn cut(text: &str, room: usize) -> String {
    if columns(text) <= room {
        return text.into();
    }
    let (mut short, mut used) = (String::new(), 1);
    for ch in text.chars() {
        used += width(ch);
        if used > room {
            break;
        }
        short.push(ch);
    }
    if room > 0 {
        short.push('…');
    }
    short
}

/// What a terminal does with a character: its color, the one behind it, and whether it is bold
type Ink = (Color, Color, bool);

/// How a color is said to the terminal
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Depth {
    /// 24 bits
    Full,
    /// The nearest of the 256
    Indexed,
    /// In the scheme that the person has chosen for the terminal. It has no shades, see [`Shade`].
    Scheme,
    /// Not at all: what is dark is dim, and dark on bright is reversed.
    Plain,
}

impl Depth {
    /// From the environment
    pub fn of(variable: impl Fn(&str) -> Option<String>) -> Depth {
        let unwanted = variable("NO_COLOR").is_some_and(|value| !value.is_empty());
        if unwanted || variable("TERM").as_deref() == Some("linux") {
            return Depth::Plain;
        }
        match variable("COLORTERM").as_deref() {
            Some("truecolor" | "24bit") => Depth::Full,
            _ => Depth::Indexed,
        }
    }

    /// The same in the scheme of the terminal. Who wants no colors still gets none.
    pub fn in_scheme(self) -> Depth {
        match self {
            Depth::Plain => Depth::Plain,
            _ => Depth::Scheme,
        }
    }

    /// `kind` is 38 for the character and 48 for what is behind it.
    fn say(self, kind: u8, color: Color, out: &mut String) {
        let [r, g, b] = color;
        let _ = match self {
            Depth::Full => write!(out, ";{kind};2;{r};{g};{b}"),
            _ => write!(out, ";{kind};5;{}", nearest(color)),
        };
    }

    fn same_color(self, a: Color, b: Color) -> bool {
        a == b || (self == Depth::Indexed && nearest(a) == nearest(b))
    }

    /// Does a character look the same with both? Of a blank, only what is behind it can be seen.
    fn same(self, a: Ink, b: Ink, ch: char) -> bool {
        if self == Depth::Plain {
            let (a, b) = (attributes(a), attributes(b));
            return a.reverse == b.reverse && (ch == ' ' || a == b);
        }
        if self == Depth::Scheme {
            let (a, b) = (in_scheme(a), in_scheme(b));
            return if ch == ' ' {
                a.behind() == b.behind()
            } else {
                a == b
            };
        }
        self.same_color(a.1, b.1) && (ch == ' ' || (self.same_color(a.0, b.0) && a.2 == b.2))
    }

    /// What to send so that the next characters get this ink. `before` is what they would get now.
    fn change(self, before: Option<Ink>, ink: Ink) -> String {
        if self == Depth::Plain {
            let Attributes { bold, dim, reverse } = attributes(ink);
            let codes = [(bold, ";1"), (dim, ";2"), (reverse, ";7")];
            let codes = codes.iter().filter(|(on, _)| *on).map(|(_, code)| *code);
            return format!("\x1b[0{}m", codes.collect::<String>());
        }
        if self == Depth::Scheme {
            return in_scheme(ink).say();
        }
        let (fg, bg, bold) = ink;
        let same = before.map_or((false, false, false), |before| {
            let same = |a, b| self.same_color(a, b);
            (same(before.0, fg), same(before.1, bg), before.2 == bold)
        });
        let mut codes = String::new();
        if !same.2 {
            codes.push_str(if bold { ";1" } else { ";22" });
        }
        if !same.0 {
            self.say(38, fg, &mut codes);
        }
        if !same.1 {
            self.say(48, bg, &mut codes);
        }
        format!("\x1b[{}m", &codes[1..])
    }
}

/// What is left of an [`Ink`] without colors
#[derive(PartialEq)]
struct Attributes {
    bold: bool,
    dim: bool,
    reverse: bool,
}

fn attributes((fg, bg, bold): Ink) -> Attributes {
    // As bright as the eye takes it, from 0 to 255
    let light =
        |[r, g, b]: Color| (299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b)) / 1000;
    let (front, behind) = (light(fg), light(bg));
    // The tint of a panel is darker than this, and what stands on it brighter than the tint.
    let reverse = behind > 60 && behind > front;
    let dim = !bold && !reverse && front < 110;
    Attributes { bold, dim, reverse }
}

/// What a color is in the scheme of the terminal
#[derive(Clone, Copy, PartialEq)]
enum Hue {
    /// The background of the terminal, whatever it is
    Ground,
    /// The color of its text
    Text,
    /// One of its palette, by its number
    Palette(u8),
}

/// A palette has no shades. All that is left of them is that what is dark is faint.
#[derive(Clone, Copy, PartialEq)]
struct Shade {
    hue: Hue,
    faint: bool,
}

/// By its hue and saturation, as in HSV. The quiet colors of text are greens without much saturation, so they become
/// the color of text. So does the gray of an area, which is not faint, because it can be behind another color. Of the
/// palette, only `1` to `6` are used: in some schemes, one of the others is the background.
fn shade(color: Color) -> Shade {
    let [r, g, b] = color.map(f64::from);
    let (most, least) = (r.max(g).max(b), r.min(g).min(b));
    let range = most - least;
    let saturation = if most > 0.0 { range / most } else { 0.0 };
    // In degrees
    let hue = if range == 0.0 {
        0.0
    } else if most == r {
        (60.0 * (g - b) / range).rem_euclid(360.0)
    } else if most == g {
        60.0 * (b - r) / range + 120.0
    } else {
        60.0 * (r - g) / range + 240.0
    };
    let (hue, faint) = match hue {
        _ if most < 30.0 => (Hue::Ground, false),
        _ if saturation < 0.4 && most < 100.0 => (Hue::Text, false),
        _ if saturation < 0.48 => (Hue::Text, most < 200.0),
        100.0..160.0 if saturation < 0.76 => (Hue::Text, most < 200.0),
        13.0..100.0 => (Hue::Palette(3), most < 135.0),
        100.0..160.0 => (Hue::Palette(2), most < 135.0),
        160.0..198.0 => (Hue::Palette(6), most < 135.0),
        198.0..280.0 => (Hue::Palette(4), most < 135.0),
        280.0..347.0 => (Hue::Palette(5), most < 135.0),
        _ => (Hue::Palette(1), most < 135.0),
    };
    Shade { hue, faint }
}

/// An [`Ink`] in the scheme of the terminal
#[derive(PartialEq)]
struct Codes {
    bold: bool,
    faint: bool,
    /// What is behind the character has the color `fg` then, and the character `bg`.
    reverse: bool,
    /// Numbers of the palette. Without one, it is the usual color of the terminal.
    fg: Option<u8>,
    bg: Option<u8>,
}

fn in_scheme((fg, bg, bold): Ink) -> Codes {
    let (front, behind) = (shade(fg), shade(bg));
    let number = |hue| match hue {
        Hue::Palette(number) => Some(number),
        _ => None,
    };
    let (front_number, behind_number) = (number(front.hue), number(behind.hue));
    let (reverse, fg, bg) = match (front.hue, behind.hue) {
        (_, Hue::Ground) => (false, front_number, None),
        // No code says "the background of the terminal" for a character, so the two change places.
        (Hue::Ground, _) => (true, behind_number, None),
        (_, Hue::Text) => (true, None, front_number),
        _ => (false, front_number, behind_number),
    };
    // Many terminals cannot show both, and that something is over or old counts more.
    let faint = front.faint && behind.hue == Hue::Ground;
    Codes {
        bold: bold && !faint,
        faint,
        reverse,
        fg,
        bg,
    }
}

impl Codes {
    /// What can be seen of a blank
    fn behind(&self) -> (bool, Option<u8>) {
        (self.reverse, if self.reverse { self.fg } else { self.bg })
    }

    fn say(&self) -> String {
        let mut out = String::from("\x1b[0");
        let attributes = [(self.bold, ";1"), (self.faint, ";2"), (self.reverse, ";7")];
        out.extend(
            attributes
                .iter()
                .filter(|(on, _)| *on)
                .map(|(_, code)| *code),
        );
        for (number, first) in [(self.fg, 30), (self.bg, 40)] {
            if let Some(number) = number {
                let _ = write!(out, ";{}", first + number);
            }
        }
        out.push('m');
        out
    }
}

/// The nearest of the 240 colors that are the same everywhere. The first 16 are up to the person.
fn nearest(color: Color) -> u8 {
    const STEPS: [i32; 6] = [0, 95, 135, 175, 215, 255];
    let far = |other: [i32; 3]| -> i32 {
        let parts = color.iter().zip(other);
        parts.map(|(a, b)| (i32::from(*a) - b).pow(2)).sum()
    };
    let cube = color.map(|part| {
        let near = |step: &usize| (STEPS[*step] - i32::from(part)).abs();
        (0..6).min_by_key(near).unwrap_or(0)
    });
    let gray = color.iter().map(|part| i32::from(*part)).sum::<i32>() / 3;
    let gray = ((gray - 3) / 10).clamp(0, 23);
    if far([8 + 10 * gray; 3]) < far(cube.map(|step| STEPS[step])) {
        232 + gray as u8
    } else {
        (16 + 36 * cube[0] + 6 * cube[1] + cube[2]) as u8
    }
}

/// What to send so that the terminal shows `new` where it shows `old` now. Without `old`, everything.
pub fn changes(old: Option<&Grid>, new: &Grid, depth: Depth) -> String {
    let old = old.filter(|old| (old.width, old.height) == (new.width, new.height));
    let mut out = String::new();
    if old.is_none() {
        out.push_str("\x1b[0m\x1b[2J");
    }
    // What the terminal does now with a character that it gets
    let mut style: Option<Ink> = None;
    let ink = |cell: &Cell| (cell.fg, cell.bg, cell.bold);
    let fits = |style: &Option<Ink>, cell: &Cell| {
        style.is_some_and(|style| depth.same(style, ink(cell), cell.ch))
    };
    let same = |a: &Cell, b: &Cell| a.ch == b.ch && depth.same(ink(a), ink(b), a.ch);
    let certain = |ch: char| ch.is_ascii() || (!new.doubtful && is_certain(ch));
    for y in 0..new.height {
        let row = &new.cells[y * new.width..][..new.width];
        let before = old.map(|old| &old.cells[y * new.width..][..new.width]);
        // Where the terminal writes next in this line
        let mut cursor = None;
        for (x, cell) in row.iter().enumerate() {
            if cell.ch == COVERED || before.is_some_and(|before| same(&before[x], cell)) {
                continue;
            }
            if cursor != Some(x) {
                let between = cursor.map_or(&[][..], |from: usize| &row[from..x]);
                // To write a few characters again is shorter than to go over them.
                let again = |cell: &Cell| cell.ch.is_ascii() && fits(&style, cell);
                if (1..5).contains(&between.len()) && between.iter().all(again) {
                    out.extend(between.iter().map(|cell| cell.ch));
                } else if cursor.is_some() {
                    let _ = write!(out, "\x1b[{}C", between.len());
                } else {
                    let _ = write!(out, "\x1b[{};{}H", y + 1, x + 1);
                }
            }
            if !fits(&style, cell) {
                out.push_str(&depth.change(style, ink(cell)));
                style = Some(ink(cell));
            }
            out.push(cell.ch);
            // If the terminal counts in another way, the rest of the line must not move.
            cursor = certain(cell.ch).then(|| x + width(cell.ch));
        }
    }
    out
}

/// What to send after the changes so that the cursor is where the new picture has it
fn cursor(old: Option<(usize, usize)>, new: &Grid, is_changed: bool) -> String {
    match new.cursor {
        Some((x, y)) if is_changed || old != new.cursor => {
            format!("\x1b[{};{}H\x1b[?25h", y + 1, x + 1)
        }
        None if old.is_some() => "\x1b[?25l".into(),
        _ => String::new(),
    }
}

/// What has to be undone, and whose panic undoes it. At most one screen is open at a time.
static OPEN: Mutex<Option<Open>> = Mutex::new(None);

struct Open {
    input: RawFd,
    output: RawFd,
    before: libc::termios,
    thread: ThreadId,
}

pub fn is_terminal(file: RawFd) -> bool {
    // SAFETY: isatty looks at any number, also at one that is no open file.
    unsafe { libc::isatty(file) == 1 }
}

pub fn has_terminal() -> bool {
    is_terminal(libc::STDIN_FILENO) && is_terminal(libc::STDOUT_FILENO)
}

/// What the system calls the terminal, such as `ttys004`
pub fn name_of(file: RawFd) -> Option<String> {
    let mut name = [0u8; 256];
    // SAFETY: the buffer is as long as the call is told, and is only read if the call has filled it in.
    if unsafe { libc::ttyname_r(file, name.as_mut_ptr().cast(), name.len()) } != 0 {
        return None;
    }
    let name = CStr::from_bytes_until_nul(&name).ok()?.to_str().ok()?;
    Some(name.strip_prefix("/dev/").unwrap_or(name).into())
}

/// Start a thread next to the one that has the screen. All signals go to that one: while it writes to a terminal that
/// takes nothing, only a signal can end that.
pub fn beside<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> JoinHandle<T> {
    stop::without_signals(|| thread::spawn(work))
}

/// The second screen of a terminal, for as long as this exists
pub struct Screen {
    input: RawFd,
    output: RawFd,
    /// How the terminal was before all of this
    before: libc::termios,
    depth: Depth,
    shown: Option<Grid>,
    stop: &'static AtomicBool,
    /// What has come from the terminal and is not read yet, such as the beginning of a key
    typed: Vec<u8>,
    /// When something came last
    heard: Instant,
    /// Where the cursor is, if it can be seen
    cursor: Option<(usize, usize)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Key {
    Char(char),
    /// A character of a text that was pasted. A line ends with `\n`. It is no key, so a paste can press none.
    Pasted(char),
    Up,
    Down,
    Left,
    Right,
    Enter,
    /// Ctrl-J, or enter together with alt
    NewLine,
    Backspace,
    Escape,
}

/// How long the terminal may take to say where the cursor is
const ANSWER: Duration = Duration::from_millis(200);

/// After this time, an escape is a key of its own and not the beginning of another one, in milliseconds.
const SEQUENCE: u64 = 50;

/// Between these two comes what was pasted, if the terminal knows that.
const PASTE: &[u8] = b"\x1b[200~";
const PASTED: &[u8] = b"\x1b[201~";
/// How long the rest of a paste may take. Without an end, nobody could press a key any more.
const REST: Duration = Duration::from_secs(2);

impl Screen {
    /// Both have to be the terminal and stay open. The reason if they are none is for the person.
    pub fn open(input: RawFd, output: RawFd, depth: Depth) -> Result<Screen, String> {
        let terminals = is_terminal(input) && is_terminal(output);
        // `select` cannot wait for higher numbers.
        if !terminals || input >= libc::FD_SETSIZE as RawFd {
            return Err("this needs a terminal to show something in".into());
        }
        let cannot = |what| format!("cannot {what} the terminal: {}", io::Error::last_os_error());
        // SAFETY: termios is a plain C structure, for which all zeros is a valid value.
        let mut before: libc::termios = unsafe { mem::zeroed() };
        // SAFETY: the pointer is valid for the time of the call.
        if unsafe { libc::tcgetattr(input, &mut before) } != 0 {
            return Err(cannot("read the settings of"));
        }
        // Whoever ends this from outside must not find a changed terminal, so this comes first.
        let stop = stop::listen_all();
        give_back_on_panic();
        Self::start(input, output, before, depth, stop)
    }

    fn start(
        input: RawFd,
        output: RawFd,
        before: libc::termios,
        depth: Depth,
        stop: &'static AtomicBool,
    ) -> Result<Screen, String> {
        let screen = Screen {
            input,
            output,
            before,
            depth,
            shown: None,
            stop,
            typed: Vec::new(),
            heard: Instant::now(),
            cursor: None,
        };
        screen.take_keys_at_once()?;
        screen.begin()?;
        Ok(screen)
    }

    /// From now on, the terminal has to be given back.
    fn take_keys_at_once(&self) -> Result<(), String> {
        *open() = Some(Open {
            input: self.input,
            output: self.output,
            before: self.before,
            thread: thread::current().id(),
        });
        let mut raw = self.before;
        // No echo, no waiting for the end of a line. Ctrl-C and the like come as keys.
        raw.c_lflag &= !(libc::ECHO | libc::ICANON | libc::ISIG | libc::IEXTEN);
        raw.c_iflag &= !(libc::IXON | libc::ICRNL);
        raw.c_cc[libc::VMIN] = 1;
        raw.c_cc[libc::VTIME] = 0;
        // SAFETY: the pointer is valid for the time of the call.
        if unsafe { libc::tcsetattr(self.input, libc::TCSANOW, &raw) } != 0 {
            let error = io::Error::last_os_error();
            return Err(format!("cannot set up the terminal: {error}"));
        }
        Ok(())
    }

    /// The second screen, without a cursor and without a break at the end of a line. What is pasted comes with marks.
    fn begin(&self) -> Result<(), String> {
        self.write("\x1b[?1049h\x1b[?25l\x1b[?7l\x1b[?2004h")
    }

    fn write(&self, text: &str) -> Result<(), String> {
        send(self.output, text, Some(self.stop))
            .map_err(|error| format!("cannot write to the terminal: {error}"))
    }

    /// Give the terminal back for as long as `work` takes, for a program that the person wants to see, and then take it
    /// again. If `work` returns a text, it goes below what the program has left there, and the person presses a key when
    /// they have read it. What was typed before that counts for nobody.
    ///
    /// The program may leave the terminal in any state. A signal to end is noticed when `work` is over.
    pub fn lend(&mut self, work: impl FnOnce() -> Option<String>) -> Result<(), String> {
        let deaf = stop::Deaf::to_keys();
        give_back();
        let text = work();
        // Somebody has stopped this together with the program, and has ended both from the shell. The terminal is that of
        // the shell then, and to touch it would stop this again.
        if self.is_told_to_end() && !self.is_in_front() {
            return Err("told to end".into());
        }
        self.take_keys_at_once()?;
        drop(deaf);
        // SAFETY: this takes plain numbers.
        unsafe { libc::tcflush(self.input, libc::TCIFLUSH) };
        self.typed.clear();
        (self.shown, self.cursor) = (None, None);
        self.write(USUAL)?;
        if let Some(text) = text {
            let text = text.replace(char::is_control, " ");
            let between = if text.is_empty() { "" } else { "\r\n" };
            self.write(&format!(
                "\r\n{text}{between}\x1b[7mPress any key to go back\x1b[0m"
            ))?;
            while self.typed.is_empty() {
                if self.is_told_to_end() || self.read(1000).is_none() {
                    return Err("the terminal is gone".into());
                }
            }
            self.typed.clear();
            self.write("\r\n")?;
        }
        self.begin()
    }

    /// Columns and lines, as they are now
    pub fn size(&self) -> (usize, usize) {
        // SAFETY: winsize is a plain C structure, for which all zeros is a valid value.
        let mut size: libc::winsize = unsafe { mem::zeroed() };
        // SAFETY: the pointer is valid for the time of the call.
        unsafe { libc::ioctl(self.output, libc::TIOCGWINSZ, &mut size) };
        (size.ws_col.into(), size.ws_row.into())
    }

    /// Show this picture. Returns how many bytes that took.
    pub fn show(&mut self, grid: Grid) -> io::Result<usize> {
        let changes = changes(self.shown.as_ref(), &grid, self.depth);
        let cursor = cursor(self.cursor, &grid, !changes.is_empty());
        self.cursor = grid.cursor;
        self.shown = Some(grid);
        if changes.is_empty() && cursor.is_empty() {
            return Ok(0);
        }
        // Between these two, a terminal that knows them shows nothing half done.
        let text = format!("\x1b[?2026h{changes}{cursor}\x1b[?2026l");
        send(self.output, &text, Some(self.stop))?;
        Ok(text.len())
    }

    /// Send everything with the next picture, because something else has written to the terminal.
    pub fn forget(&mut self) {
        self.shown = None;
    }

    /// How many columns the terminal gives to each of these characters. `None` if it does not say so in time. This
    /// writes over what is shown, so it belongs before the first picture.
    pub fn widths(&mut self, characters: &[char]) -> Option<Vec<usize>> {
        let ask = characters.iter().map(|ch| format!("\r{ch}\x1b[6n"));
        let ask: String = ask.collect();
        send(self.output, &format!("\x1b[H{ask}"), Some(self.stop)).ok()?;
        let end = Instant::now() + ANSWER;
        let mut columns = Vec::new();
        while columns.len() < characters.len() {
            while let Some(column) = take_position(&mut self.typed) {
                // The cursor is in the column after the character, and the first one is 1.
                columns.push(column.saturating_sub(1));
            }
            let left = end.saturating_duration_since(Instant::now());
            if columns.len() < characters.len()
                && (left.is_zero()
                    || self.is_told_to_end()
                    || self.read(left.as_millis() as u64).is_none())
            {
                return None;
            }
        }
        Some(columns)
    }

    /// The keys that come within this time. `None` if the terminal is gone.
    pub fn keys(&mut self, millis: u64) -> Option<Vec<Key>> {
        self.input_keys(millis).map(|(keys, _)| keys)
    }

    /// The flag means the read was incomplete. An interrupted wait or part of a
    /// character cannot establish that Enter came alone, even with no decoded keys.
    pub(crate) fn input_keys(&mut self, millis: u64) -> Option<(Vec<Key>, bool)> {
        let keys = take_keys(&mut self.typed, false);
        if !keys.is_empty() {
            return Some((keys, !self.typed.is_empty()));
        }
        // The mark itself can come in parts. No key begins like this and ends before it.
        let pasting = self.typed.starts_with(PASTE)
            || (self.typed.len() > 2 && PASTE.starts_with(&self.typed));
        if pasting && self.heard.elapsed() > REST {
            self.typed.clear();
        }
        // Half a character is the beginning of nothing else, so there is no hurry.
        let begun = !pasting && self.typed.first() == Some(&0x1b);
        let wait = if begun { millis.min(SEQUENCE) } else { millis };
        let quiet = self.read(wait)?;
        let keys = take_keys(&mut self.typed, begun && quiet);
        let incomplete = !quiet && (keys.is_empty() || !self.typed.is_empty());
        Some((keys, incomplete))
    }

    /// True only for a timeout. None if the terminal is gone.
    fn read(&mut self, millis: u64) -> Option<bool> {
        let mut wait = libc::timeval {
            tv_sec: (millis / 1000) as libc::time_t,
            tv_usec: (millis % 1000 * 1000) as libc::suseconds_t,
        };
        // Not `poll`, which says nothing useful about /dev/tty on macOS.
        // SAFETY: fd_set is a plain C structure, for which all zeros is a valid value. `open` has made sure that the
        // number fits into it, and the pointers are valid for the time of the calls.
        let ready = unsafe {
            let mut set: libc::fd_set = mem::zeroed();
            libc::FD_SET(self.input, &mut set);
            let none = ptr::null_mut();
            libc::select(self.input + 1, &mut set, none, none, &mut wait)
        };
        if ready <= 0 {
            // Nothing has come, or a signal was faster.
            return Some(ready == 0);
        }
        let mut bytes = [0u8; 4096];
        // SAFETY: the buffer is as long as the call is told.
        let read = unsafe { libc::read(self.input, bytes.as_mut_ptr().cast(), bytes.len()) };
        match usize::try_from(read) {
            Ok(0) => None,
            Ok(read) => {
                self.typed.extend(&bytes[..read]);
                self.heard = Instant::now();
                Some(false)
            }
            Err(_) => {
                (io::Error::last_os_error().kind() == io::ErrorKind::Interrupted).then_some(false)
            }
        }
    }

    /// Does the terminal listen to this process, and not to another job of the shell? Also true if the shell has no jobs.
    fn is_in_front(&self) -> bool {
        // SAFETY: both only return a number.
        let (front, own) = unsafe { (libc::tcgetpgrp(self.input), libc::getpgrp()) };
        front == -1 || front == own
    }

    /// Has a signal told pefleet to end?
    pub fn is_told_to_end(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        give_back();
    }
}

/// Does the person's environment say that text is in UTF-8?
pub fn is_utf8(variable: impl Fn(&str) -> Option<String>) -> bool {
    let names = ["LC_ALL", "LC_CTYPE", "LANG"].into_iter();
    let locale = names.filter_map(variable).find(|value| !value.is_empty());
    let locale = locale.unwrap_or_default().to_lowercase();
    locale.contains("utf-8") || locale.contains("utf8")
}

/// The end of a sequence that begins here, such as `ESC [ A` for an arrow, if all of it is there
fn end_of_sequence(bytes: &[u8]) -> Option<usize> {
    let end = bytes[2..].iter().position(|b| (0x40..=0x7e).contains(b));
    end.map(|end| end + 3)
}

/// Take the keys out of what the terminal has sent. What may be the beginning of one stays. If a sequence is `over`, it
/// was none. The beginning of a character always stays, because it can be nothing else.
fn take_keys(typed: &mut Vec<u8>, over: bool) -> Vec<Key> {
    let (mut keys, mut at) = (Vec::new(), 0);
    while at < typed.len() {
        let rest = &typed[at..];
        let (key, length) = match rest {
            _ if rest.starts_with(PASTE) => {
                let inside = &rest[PASTE.len()..];
                let mut ends = inside.windows(PASTED.len());
                let Some(end) = ends.position(|part| part == PASTED) else {
                    break;
                };
                keys.extend(pasted(&inside[..end]));
                (None, PASTE.len() + end + PASTED.len())
            }
            [0x1b, b'[' | b'O', ..] => match end_of_sequence(rest) {
                Some(end) => (arrow(&rest[..end]), end),
                None if over => (None, rest.len()),
                None => break,
            },
            [0x1b] if !over => break,
            [0x1b, b'\r', ..] => (Some(Key::NewLine), 2),
            [0x1b, ..] => (Some(Key::Escape), 1),
            [b'\r', ..] => (Some(Key::Enter), 1),
            [b'\n', ..] => (Some(Key::NewLine), 1),
            [0x7f | 0x08, ..] => (Some(Key::Backspace), 1),
            _ => match first_char(rest) {
                Ok(ch) => (Some(Key::Char(ch)), ch.len_utf8()),
                // A character can come in two parts.
                Err(None) => break,
                Err(Some(broken)) => (None, broken),
            },
        };
        keys.extend(key);
        at += length;
    }
    typed.drain(..at);
    keys
}

fn arrow(sequence: &[u8]) -> Option<Key> {
    match sequence {
        [.., b'A'] => Some(Key::Up),
        [.., b'B'] => Some(Key::Down),
        // With shift and the like, these mean something else.
        [_, _, b'C'] => Some(Key::Right),
        [_, _, b'D'] => Some(Key::Left),
        _ => None,
    }
}

/// The error is how many bytes belong to no character, or `None` if the rest of one is missing.
fn first_char(bytes: &[u8]) -> Result<char, Option<usize>> {
    let bytes = &bytes[..bytes.len().min(4)];
    let text = match str::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) if error.valid_up_to() == 0 => return Err(error.error_len()),
        Err(error) => str::from_utf8(&bytes[..error.valid_up_to()]).unwrap_or_default(),
    };
    text.chars().next().ok_or(None)
}

/// What was pasted, without anything that could steer a terminal
fn pasted(bytes: &[u8]) -> Vec<Key> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let text = text.replace('\t', " ");
    let mut characters: Vec<char> = text.chars().collect();
    characters.retain(|ch| *ch == '\n' || !ch.is_control());
    characters.into_iter().map(Key::Pasted).collect()
}

/// Take the first answer about the place of the cursor, `ESC [ line ; column R`, and return the column.
fn take_position(typed: &mut Vec<u8>) -> Option<usize> {
    for start in 0..typed.len() {
        if !typed[start..].starts_with(b"\x1b[") {
            continue;
        }
        let end = start + end_of_sequence(&typed[start..])?;
        let inside = &typed[start + 2..end - 1];
        let column = std::str::from_utf8(inside).ok();
        let column = column.and_then(|text| text.split_once(';')?.1.parse().ok());
        if let Some(column) = column.filter(|_| typed[end - 1] == b'R') {
            typed.drain(start..end);
            return Some(column);
        }
    }
    None
}

fn open() -> std::sync::MutexGuard<'static, Option<Open>> {
    OPEN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Takes back what this or a pager that was killed has changed: colors, the keys, the mouse, pasting, the end of a line, the
/// cursor
const USUAL: &str = "\x1b[?2004l\x1b[0m\x1b[?1l\x1b>\x1b[?1000l\x1b[?1006l\x1b[?7h\x1b[?25h";

/// Make the terminal as it was. Does nothing the second time.
fn give_back() {
    let Some(open) = open().take() else { return };
    // SAFETY: these take plain numbers. If the terminal does not take what is still on its way to it, that has to go, or
    // the next lines would wait for it forever.
    unsafe { libc::tcflush(open.output, libc::TCOFLUSH) };
    let end = format!("\x1b[?2026l{USUAL}\x1b[?1049l");
    let _ = send(open.output, &end, None);
    // What was typed and not read goes away, so that it does not end up in the shell.
    // SAFETY: the pointer is valid for the time of the call, and the system has filled in what is behind it.
    unsafe {
        libc::tcflush(open.input, libc::TCIFLUSH);
        libc::tcsetattr(open.input, libc::TCSANOW, &open.before);
    }
}

/// The message of a panic has to come after the screen is back, or nobody would see it.
fn give_back_on_panic() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let before = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            let mine = open()
                .as_ref()
                .is_some_and(|open| open.thread == thread::current().id());
            if mine {
                give_back();
            }
            before(info);
        }));
    });
}

/// With `stop`, a signal ends this also when the terminal takes nothing.
pub(crate) fn send(output: RawFd, text: &str, stop: Option<&AtomicBool>) -> io::Result<()> {
    let mut rest = text.as_bytes();
    while !rest.is_empty() {
        if stop.is_some_and(|stop| stop.load(Ordering::Relaxed)) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        // SAFETY: the pointer and the length are those of a slice.
        let written = unsafe { libc::write(output, rest.as_ptr().cast(), rest.len()) };
        match usize::try_from(written) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(written) => rest = &rest[written..],
            Err(_) => {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::Interrupted {
                    return Err(error);
                }
            }
        }
    }
    Ok(())
}

/// Drive separate reads on a real terminal without installing signal handlers in the test runner.
#[cfg(test)]
pub(crate) fn with_pty(test: impl FnOnce(&mut std::fs::File, &mut Screen)) {
    use std::os::fd::{FromRawFd, OwnedFd};

    let (mut outside, mut inside) = (0, 0);
    let null = std::ptr::null_mut();
    // SAFETY: both descriptors have writable storage. The optional arguments can be null.
    let result =
        unsafe { libc::openpty(&mut outside, &mut inside, null, null.cast(), null.cast()) };
    assert_eq!(result, 0);
    // SAFETY: openpty returned two new descriptors, owned here until the screen has closed.
    let (mut writer, _reader) = unsafe {
        (
            std::fs::File::from_raw_fd(outside),
            OwnedFd::from_raw_fd(inside),
        )
    };
    assert!(inside < libc::FD_SETSIZE as RawFd);
    // SAFETY: tcgetattr fills in the plain termios structure.
    let mut before = unsafe { mem::zeroed() };
    // SAFETY: inside is open and before is writable.
    assert_eq!(unsafe { libc::tcgetattr(inside, &mut before) }, 0);
    static STOP: AtomicBool = AtomicBool::new(false);
    let mut screen = Screen::start(inside, inside, before, Depth::Plain, &STOP).unwrap();
    test(&mut writer, &mut screen);
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLACK: Color = [0; 3];
    const RED: Color = [255, 0, 0];

    fn grid(text: &str) -> Grid {
        let mut grid = Grid::new(10, 2, BLACK);
        grid.put(0, 0, text, RED);
        grid
    }

    #[test]
    fn only_what_has_changed_is_sent() {
        let before = grid("abcdefgh");
        assert_eq!(changes(Some(&before), &before, Depth::Full), "");
        let one = changes(Some(&before), &grid("abXdefgh"), Depth::Full);
        assert_eq!(one, "\x1b[1;3H\x1b[22;38;2;255;0;0;48;2;0;0;0mX");
        // Over a short way, the characters between two changes are sent again, over a long one they are not.
        let near = changes(Some(&before), &grid("XbcXefgh"), Depth::Full);
        assert!(near.ends_with("mXbcX"), "{near:?}");
        let far = changes(Some(&before), &grid("XbcdefgX"), Depth::Full);
        assert!(far.ends_with("mX\x1b[6CX"), "{far:?}");
        // Another size needs everything anew.
        let other = Grid::new(3, 1, BLACK);
        let all = changes(Some(&before), &other, Depth::Full);
        assert!(all.contains("\x1b[2J") && all.ends_with("m   "), "{all:?}");
    }

    #[test]
    fn a_color_that_looks_the_same_is_no_change() {
        let (mut a, mut b) = (grid(""), grid(""));
        a.put(0, 0, "x", [255, 0, 0]);
        b.put(0, 0, "x", [254, 1, 0]);
        assert_ne!(changes(Some(&a), &b, Depth::Full), "");
        assert_eq!(changes(Some(&a), &b, Depth::Indexed), "");
        let all = changes(None, &a, Depth::Indexed);
        assert!(all.contains("\x1b[22;38;5;196;48;5;16mx"), "{all:?}");
    }

    #[test]
    fn the_nearest_color_is_in_the_cube_or_gray() {
        for (color, index) in [
            ([0, 0, 0], 16),
            ([255, 255, 255], 231),
            ([8, 8, 8], 232),
            ([128, 128, 128], 244),
            ([95, 135, 175], 67),
        ] {
            assert_eq!(nearest(color), index, "{color:?}");
        }
    }

    #[test]
    fn the_environment_says_what_the_terminal_can_do() {
        let of = |set: &[(&str, &str)]| {
            let set: Vec<(String, String)> = set
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect();
            move |name: &str| {
                let found = set.iter().find(|(known, _)| known == name);
                found.map(|(_, value)| value.clone())
            }
        };
        for (set, depth) in [
            (&[("COLORTERM", "24bit"), ("NO_COLOR", "")][..], Depth::Full),
            (&[], Depth::Indexed),
            (
                &[("COLORTERM", "truecolor"), ("NO_COLOR", "1")],
                Depth::Plain,
            ),
            (
                &[("COLORTERM", "truecolor"), ("TERM", "linux")],
                Depth::Plain,
            ),
        ] {
            assert_eq!(Depth::of(of(set)), depth, "{set:?}");
        }
        for (set, utf8) in [
            (&[("LANG", "ja_JP.UTF-8")][..], true),
            (&[("LC_CTYPE", "UTF-8"), ("LANG", "C")], true),
            (&[("LC_ALL", "C"), ("LANG", "ja_JP.UTF-8")], false),
            (&[("LC_ALL", ""), ("LANG", "de_DE.utf8")], true),
            (&[("LANG", "ja_JP.eucJP")], false),
            (&[], false),
        ] {
            assert_eq!(is_utf8(of(set)), utf8, "{set:?}");
        }
    }

    #[test]
    fn without_colors_there_is_bold_dim_and_reverse() {
        let mut grid = Grid::new(8, 1, [3, 8, 5]);
        grid.put(0, 0, "a", [214, 255, 230]);
        grid.put(1, 0, "b", [45, 122, 78]);
        grid.put(2, 0, "c", Style::bold([45, 122, 78]));
        grid.put(3, 0, "d ", Style::bold([3, 8, 5]).on([53, 255, 138]));
        // Bright on bright is no hole, and the tint of a panel is nothing.
        grid.put(5, 0, "e", Style::from([53, 255, 138]).on([53, 255, 138]));
        grid.put(6, 0, "f", Style::from([214, 255, 230]).on([12, 20, 15]));
        let all = changes(None, &grid, Depth::Plain);
        let expected = "\x1b[0m\x1b[2J\x1b[1;1H\x1b[0ma\x1b[0;2mb\x1b[0;1mc\x1b[0;1;7md \x1b[0mef ";
        assert_eq!(all, expected);
        // Another color that looks the same is no change.
        let mut other = grid.clone();
        other.put(0, 0, "a", [255, 79, 154]);
        assert_eq!(changes(Some(&grid), &other, Depth::Plain), "");
        other.put(0, 0, "a", Style::bold([3, 8, 5]).on([214, 255, 230]));
        let one = changes(Some(&grid), &other, Depth::Plain);
        assert_eq!(one, "\x1b[1;1H\x1b[0;1;7ma");
    }

    #[test]
    fn in_the_scheme_the_terminal_says_what_the_colors_are() {
        const GROUND: Color = [3, 8, 5];
        const INK: Color = [214, 255, 230];
        const GREEN: Color = [53, 255, 138];
        let mut grid = Grid::new(9, 1, GROUND);
        let blue = [127, 168, 255];
        for (x, text, style) in [
            (0, "a", INK.into()),
            (1, "b", Style::bold(GREEN)),
            // Faint wins over bold.
            (2, "c", Style::bold([20, 91, 83])),
            (3, "d ", Style::bold(GROUND).on(GREEN)),
            (5, "e", Style::bold(GROUND).on(INK)),
            // Two colors in one cell
            (6, "f", Style::from(GREEN).on(blue)),
            (7, "g", Style::from(GREEN).on(INK)),
        ] {
            grid.put(x, 0, text, style);
        }
        let all = changes(None, &grid, Depth::Scheme);
        let expected = "\x1b[0m\x1b[2J\x1b[1;1H\x1b[0ma\x1b[0;1;32mb\x1b[0;2;36mc\x1b[0;1;7;32md \x1b[0;1;7me\x1b[0;32;44mf\x1b[0;7;42mg\x1b[0m ";
        assert_eq!(all, expected);

        let change = |x: usize, style: Style| {
            let mut other = grid.clone();
            other.put(x, 0, " ", style);
            changes(Some(&grid), &other, Depth::Scheme)
        };
        // Of a blank, only what is behind it can be seen.
        assert_eq!(change(8, GREEN.into()), "");
        assert_eq!(
            change(8, Style::from(GROUND).on(GREEN)),
            "\x1b[1;9H\x1b[0;7;32m "
        );
        assert_eq!(change(4, Style::from(GROUND).on(GREEN)), "");
        assert_eq!(
            change(4, Style::from(GROUND).on(INK)),
            "\x1b[1;5H\x1b[0;7m "
        );

        assert_eq!(Depth::Full.in_scheme(), Depth::Scheme);
        assert_eq!(Depth::Plain.in_scheme(), Depth::Plain);
    }

    #[test]
    fn wide_characters_take_two_cells() {
        let mut wide = grid("\u{65e5}\u{672c}x");
        assert_eq!(wide.text(), "\u{65e5}\u{672c}x\n\n");
        assert_eq!(wide.cell(4, 0).unwrap().ch, 'x');
        let all = changes(None, &wide, Depth::Full);
        assert!(all.contains("\u{65e5}\u{672c}x"), "{all:?}");
        // What is left of a character that is half covered is blank.
        wide.set(1, 0, 'a', RED, None, false);
        assert_eq!(wide.text(), " a\u{672c}x\n\n");
        wide.set(2, 0, 'b', RED, None, false);
        assert_eq!(wide.text(), " ab x\n\n");
        // It does not fit into the last column.
        wide.put(8, 0, "x\u{65e5}", RED);
        assert_eq!(wide.text(), " ab x   x\n\n");
        assert_eq!(columns("e\u{301}\u{65e5}"), 3);
        assert_eq!(cut("\u{65e5}\u{672c}\u{8a9e}", 5), "\u{65e5}\u{672c}…");
        assert_eq!(cut("\u{65e5}\u{672c}\u{8a9e}", 4), "\u{65e5}…");
        assert_eq!(cut("abc", 3), "abc");
        assert_eq!(cut("abc", 0), "");
    }

    #[test]
    fn a_character_of_uncertain_width_does_not_move_the_rest() {
        for wide in ['✨', '⏳', '🆕', '\u{65e5}'] {
            assert_eq!(width(wide), 2, "{wide}");
        }
        for one in ['━', '▒', '●', '◆', '✖', '▸', '⣿', '…'] {
            assert_eq!(width(one), 1, "{one}");
        }
        let all = changes(None, &grid("a✨b"), Depth::Full);
        assert!(all.contains("a✨\x1b[1;4Hb"), "{all:?}");
    }

    #[test]
    fn a_text_cannot_steer_the_terminal() {
        let grid = grid("a\x1b[2J\u{9b}b");
        let all = changes(None, &grid, Depth::Full);
        assert_eq!(all.matches("\x1b[2J").count(), 1, "{all:?}");
        assert!(!all.contains('\u{9b}'), "{all:?}");
    }

    #[test]
    fn if_the_terminal_counts_in_another_way_only_ascii_is_certain() {
        let mut grid = grid("●█a");
        grid.replace(|ch| if ch == '●' { '*' } else { ch });
        assert_eq!(grid.text(), "*█a\n\n");
        let all = changes(None, &grid, Depth::Full);
        assert!(all.contains("*█\x1b[1;3Ha"), "{all:?}");
    }

    fn keys(bytes: &[u8], over: bool) -> (Vec<Key>, Vec<u8>) {
        let mut typed = bytes.to_vec();
        (take_keys(&mut typed, over), typed)
    }

    #[test]
    fn keys_come_without_other_sequences() {
        use Key::{Char, Down, Enter, Escape, NewLine, Up};
        let (found, left) = keys(b"\x1b[At\x1bOB\x1b[1;5Cq\r\x1b[1;2R\x1b", false);
        assert_eq!(found, [Up, Char('t'), Down, Char('q'), Enter]);
        // It may be the beginning of another key.
        assert_eq!(left, b"\x1b");
        assert_eq!(keys(b"\x1b", true), (vec![Escape], vec![]));
        assert_eq!(keys(b"\x1b[1;", false), (vec![], b"\x1b[1;".to_vec()));
        assert_eq!(keys(b"\x1b[1;", true), (vec![], vec![]));
        assert_eq!(keys(b"\x1b\x1b[A", false).0, [Escape, Up]);
        assert_eq!(keys("é\x03".as_bytes(), false).0, [Char('é'), Char('\x03')]);
        let (found, _) = keys(b"\n\x1b\r\x1bOC\x1b[D\x7f", false);
        let edit = [Key::Right, Key::Left, Key::Backspace];
        assert_eq!(found, [&[NewLine; 2][..], &edit].concat());
    }

    #[test]
    fn a_character_can_come_in_parts() {
        let text = "\u{65e5}\u{672c}\u{1f600}é";
        let all: Vec<Key> = text.chars().map(Key::Char).collect();
        for cut in 0..text.len() {
            let (one, two) = text.as_bytes().split_at(cut);
            let mut typed = one.to_vec();
            // Waiting does not end it.
            let mut found = take_keys(&mut typed, true);
            typed.extend(two);
            found.extend(take_keys(&mut typed, false));
            assert_eq!(found, all, "cut at {cut}");
            assert!(typed.is_empty());
        }
        // What belongs to no character hides nothing behind it.
        assert_eq!(
            keys(b"\xe6\x97q\xff\x97\xe9q", false).0,
            [Key::Char('q'); 2]
        );
    }

    #[test]
    fn what_is_pasted_presses_no_key() {
        let text = "y\u{65e5}\r\n1\r\x1b[A\tq\n";
        let bytes = format!("a\x1b[200~{text}\x1b[201~j");
        let (found, left) = keys(bytes.as_bytes(), false);
        let inside: String = found[1..found.len() - 1]
            .iter()
            .map(|key| match key {
                Key::Pasted(ch) => *ch,
                key => panic!("{key:?}"),
            })
            .collect();
        assert_eq!(inside, "y\u{65e5}\n1\n[A q\n");
        assert_eq!(
            (found[0], found.last()),
            (Key::Char('a'), Some(&Key::Char('j')))
        );
        assert!(left.is_empty());
        // Neither marker has to arrive in one read.
        for cut in 0..bytes.len() {
            let (first, last) = bytes.as_bytes().split_at(cut);
            let (mut split, mut rest) = keys(first, false);
            rest.extend(last);
            split.extend(take_keys(&mut rest, false));
            assert_eq!(split, found, "cut at {cut}");
            assert!(rest.is_empty());
        }
        // Without its end, it stays.
        let begun = &bytes.as_bytes()[..12];
        assert_eq!(
            keys(begun, false),
            (vec![Key::Char('a')], begun[1..].to_vec())
        );
    }

    #[test]
    fn the_cursor_is_sent_after_each_change_and_hidden_once() {
        let mut new = grid("a");
        assert_eq!(cursor(None, &new, true), "");
        assert_eq!(cursor(Some((1, 0)), &new, false), "\x1b[?25l");
        new.cursor = Some((4, 1));
        for (old, is_changed) in [(None, false), (Some((3, 1)), false), (Some((4, 1)), true)] {
            assert_eq!(cursor(old, &new, is_changed), "\x1b[2;5H\x1b[?25h");
        }
        assert_eq!(cursor(Some((4, 1)), &new, false), "");
    }

    #[test]
    fn where_the_cursor_is_stands_between_keys() {
        let mut typed = b"q\x1b[A\x1b[1;2R\x1b[12;31Rt\x1b[1;".to_vec();
        assert_eq!(take_position(&mut typed), Some(2));
        assert_eq!(take_position(&mut typed), Some(31));
        assert_eq!(take_position(&mut typed), None);
        assert_eq!(typed, b"q\x1b[At\x1b[1;");
    }
}
