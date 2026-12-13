//! The terminal of the person, as a grid of cells: what has changed since the last picture, the keys, and giving
//! everything back at the end.

use std::fmt::Write;
use std::io;
use std::mem;
use std::os::fd::RawFd;
use std::panic;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, Once, PoisonError};
use std::thread::{self, ThreadId};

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
        for ch in text.chars() {
            // A text can come from anywhere, and nothing in it may steer the terminal.
            let ch = if ch.is_control() { ' ' } else { ch };
            let columns = width(ch);
            if columns > 0 {
                self.set(x, y, ch, fg, bg, bold);
            }
            x += columns;
        }
        x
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
    const NONE: [(u32, u32); 11] = [
        (0x0300, 0x036f),
        (0x0483, 0x0489),
        (0x0591, 0x05bd),
        (0x064b, 0x065f),
        (0x200b, 0x200f),
        (0x202a, 0x202e),
        (0x2060, 0x206f),
        (0x20d0, 0x20ff),
        (0x3099, 0x309a),
        (0xfe00, 0xfe0f),
        (0xe0000, 0xe01ef),
    ];
    const TWO: [(u32, u32); 22] = [
        (0x1100, 0x115f),
        (0x231a, 0x231b),
        (0x23e9, 0x23ec),
        (0x25fd, 0x25fe),
        (0x2614, 0x2615),
        (0x2648, 0x2653),
        (0x26a1, 0x26a1),
        (0x26d4, 0x26d4),
        (0x2705, 0x2705),
        (0x274c, 0x274c),
        (0x2753, 0x2755),
        (0x2795, 0x2797),
        (0x2b50, 0x2b50),
        (0x2e80, 0x303e),
        (0x3041, 0xa4cf),
        (0xa960, 0xa97c),
        (0xac00, 0xd7a3),
        (0xf900, 0xfaff),
        (0xfe30, 0xfe6f),
        (0xff00, 0xff60),
        (0xffe0, 0xffe6),
        (0x1f300, 0x1faff),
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

/// How a color is said to the terminal
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Depth {
    /// 24 bits
    Full,
    /// The nearest of the 256
    Indexed,
}

impl Depth {
    /// From the value of `COLORTERM`
    pub fn of(colorterm: Option<&str>) -> Depth {
        match colorterm {
            Some("truecolor" | "24bit") => Depth::Full,
            _ => Depth::Indexed,
        }
    }

    /// `kind` is 38 for the character and 48 for what is behind it.
    fn say(self, kind: u8, color: Color, out: &mut String) {
        let [r, g, b] = color;
        let _ = match self {
            Depth::Full => write!(out, ";{kind};2;{r};{g};{b}"),
            Depth::Indexed => write!(out, ";{kind};5;{}", nearest(color)),
        };
    }

    fn same(self, a: Color, b: Color) -> bool {
        a == b || (self == Depth::Indexed && nearest(a) == nearest(b))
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
    let mut style: Option<(Color, Color, bool)> = None;
    let fits = |style: &Option<(Color, Color, bool)>, cell: &Cell| {
        style.is_some_and(|(fg, bg, bold)| {
            depth.same(bg, cell.bg)
                && (cell.ch == ' ' || (depth.same(fg, cell.fg) && bold == cell.bold))
        })
    };
    let same = |a: &Cell, b: &Cell| {
        a.ch == b.ch
            && depth.same(a.bg, b.bg)
            && (a.ch == ' ' || (depth.same(a.fg, b.fg) && a.bold == b.bold))
    };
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
                let (fg, bg, bold) = style.map_or((true, true, true), |(fg, bg, bold)| {
                    let (fg, bg) = (!depth.same(fg, cell.fg), !depth.same(bg, cell.bg));
                    (fg, bg, bold != cell.bold)
                });
                let mut codes = String::new();
                if bold {
                    codes.push_str(if cell.bold { ";1" } else { ";22" });
                }
                if fg {
                    depth.say(38, cell.fg, &mut codes);
                }
                if bg {
                    depth.say(48, cell.bg, &mut codes);
                }
                let _ = write!(out, "\x1b[{}m", &codes[1..]);
                style = Some((cell.fg, cell.bg, cell.bold));
            }
            out.push(cell.ch);
            cursor = Some(x + width(cell.ch));
        }
    }
    out
}

/// What has to be undone, and whose panic undoes it. At most one screen is open at a time.
static OPEN: Mutex<Option<Open>> = Mutex::new(None);

struct Open {
    input: RawFd,
    output: RawFd,
    before: libc::termios,
    thread: ThreadId,
}

/// The second screen of a terminal, for as long as this exists
pub struct Screen {
    input: RawFd,
    output: RawFd,
    depth: Depth,
    shown: Option<Grid>,
    stop: &'static AtomicBool,
}

impl Screen {
    /// Both have to be the terminal and stay open. The reason if they are none is for the person.
    pub fn open(input: RawFd, output: RawFd, depth: Depth) -> Result<Screen, String> {
        // SAFETY: isatty looks at any number, also at one that is no open file.
        if unsafe { libc::isatty(input) != 1 || libc::isatty(output) != 1 } {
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
        let stop = stop::listen();
        stop::listen_to(libc::SIGQUIT);
        give_back_on_panic();
        *open() = Some(Open {
            input,
            output,
            before,
            thread: thread::current().id(),
        });
        let screen = Screen {
            input,
            output,
            depth,
            shown: None,
            stop,
        };
        let mut raw = before;
        // No echo, no waiting for the end of a line. Ctrl-C and the like come as keys.
        raw.c_lflag &= !(libc::ECHO | libc::ICANON | libc::ISIG | libc::IEXTEN);
        raw.c_iflag &= !(libc::IXON | libc::ICRNL);
        raw.c_cc[libc::VMIN] = 1;
        raw.c_cc[libc::VTIME] = 0;
        // SAFETY: the pointer is valid for the time of the call.
        if unsafe { libc::tcsetattr(input, libc::TCSADRAIN, &raw) } != 0 {
            return Err(cannot("set up"));
        }
        // The second screen, without a cursor and without a break at the end of a line
        send(output, "\x1b[?1049h\x1b[?25l\x1b[?7l")
            .map_err(|error| format!("cannot write to the terminal: {error}"))?;
        Ok(screen)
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
        self.shown = Some(grid);
        if changes.is_empty() {
            return Ok(0);
        }
        // Between these two, a terminal that knows them shows nothing half done.
        let text = format!("\x1b[?2026h{changes}\x1b[?2026l");
        send(self.output, &text)?;
        Ok(text.len())
    }

    /// The keys that come within this time, without arrows and the like. `None` if the terminal is gone.
    pub fn keys(&self, millis: u64) -> Option<Vec<char>> {
        let mut poll = libc::pollfd {
            fd: self.input,
            events: libc::POLLIN,
            revents: 0,
        };
        let millis = millis.try_into().unwrap_or(libc::c_int::MAX);
        // SAFETY: there is one structure behind the pointer, and it is valid for the time of the call.
        let ready = unsafe { libc::poll(&mut poll, 1, millis) };
        if ready <= 0 {
            // Nothing has come, or a signal was faster.
            return Some(Vec::new());
        }
        let mut bytes = [0u8; 64];
        // SAFETY: the buffer is as long as the call is told.
        let read = unsafe { libc::read(self.input, bytes.as_mut_ptr().cast(), bytes.len()) };
        match usize::try_from(read) {
            Ok(0) => None,
            Ok(read) => Some(plain_keys(&bytes[..read])),
            Err(_) if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => {
                Some(Vec::new())
            }
            Err(_) => None,
        }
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

/// Without what begins with an escape, such as `ESC [ A` for an arrow
fn plain_keys(bytes: &[u8]) -> Vec<char> {
    let (mut keys, mut rest) = (Vec::new(), bytes);
    while let [byte, after @ ..] = rest {
        rest = after;
        match (byte, after) {
            (0x1b, [b'[' | b'O', sequence @ ..]) => {
                let end = sequence.iter().position(|b| (0x40..=0x7e).contains(b));
                rest = end.map_or(&[], |end| &sequence[end + 1..]);
            }
            (0x1b, _) => {}
            _ if byte.is_ascii() => keys.push((*byte).into()),
            _ => {}
        }
    }
    keys
}

fn open() -> std::sync::MutexGuard<'static, Option<Open>> {
    OPEN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Make the terminal as it was. Does nothing the second time.
fn give_back() {
    let Some(open) = open().take() else { return };
    let _ = send(
        open.output,
        "\x1b[?2026l\x1b[0m\x1b[?7h\x1b[?25h\x1b[?1049l",
    );
    // SAFETY: the pointer is valid for the time of the call, and the system has filled in what is behind it. What was
    // typed and not read goes away, so that it does not end up in the shell.
    unsafe { libc::tcsetattr(open.input, libc::TCSAFLUSH, &open.before) };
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

fn send(output: RawFd, text: &str) -> io::Result<()> {
    let mut rest = text.as_bytes();
    while !rest.is_empty() {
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
        assert_eq!(Depth::of(Some("24bit")), Depth::Full);
        assert_eq!(Depth::of(None), Depth::Indexed);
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
    fn a_text_cannot_steer_the_terminal() {
        let grid = grid("a\x1b[2J\u{9b}b");
        let all = changes(None, &grid, Depth::Full);
        assert_eq!(all.matches("\x1b[2J").count(), 1, "{all:?}");
        assert!(!all.contains('\u{9b}'), "{all:?}");
    }

    #[test]
    fn keys_come_without_sequences() {
        assert_eq!(plain_keys(b"tq"), ['t', 'q']);
        assert_eq!(plain_keys(b"\x1b[1;5At\x1bOBq\x1b"), ['t', 'q']);
        assert_eq!(plain_keys("é\x03".as_bytes()), ['\x03']);
        assert_eq!(plain_keys(b"\x1b["), []);
    }
}
