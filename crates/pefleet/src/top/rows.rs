//! Lines of text with things in them that can be chosen, for everything that is no panel.

use super::choice::Choice;
use super::full::{BG, DIM, GREEN, INK, Look, block};
use crate::screen::{Grid, Style, columns};

/// A text at its column
pub struct Piece {
    pub x: usize,
    pub text: String,
    pub style: Style,
    pub choice: Option<Choice>,
}

pub type Row = Vec<Piece>;

pub fn piece(x: usize, text: impl Into<String>, style: impl Into<Style>) -> Piece {
    Piece {
        x,
        text: text.into(),
        style: style.into(),
        choice: None,
    }
}

impl Piece {
    pub fn end(&self) -> usize {
        self.x + columns(&self.text)
    }

    pub fn choose(self, choice: Choice) -> Piece {
        Piece {
            choice: Some(choice),
            ..self
        }
    }
}

/// As [`crate::screen::cut`], but with `~` at the end
pub fn cut(text: &str, room: usize) -> String {
    let mut short = crate::screen::cut(text, room);
    if short != text && short.pop().is_some() {
        short.push('~');
    }
    short
}

/// How a thing looks that can be chosen. It is reversed if it is the chosen one, which needs no color.
pub fn chosen_or(look: &Look, choice: &Choice, style: impl Into<Style>) -> Style {
    if look.chosen == Some(choice) {
        block(INK)
    } else {
        style.into()
    }
}

/// Where rows go: the first column and line, and how many there are
#[derive(Clone, Copy)]
pub struct Place {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

/// Put the rows there, as far as there is room, and return what can be chosen in them.
pub fn put(grid: &mut Grid, look: &Look, rows: &[Row], place: Place) -> Vec<Choice> {
    let mut choices = Vec::new();
    for (row, y) in rows.iter().zip(place.y..place.y + place.height) {
        for piece in row {
            let text = cut(&piece.text, place.width.saturating_sub(piece.x));
            let mut style = piece.style;
            if let Some(choice) = &piece.choice {
                style = chosen_or(look, choice, style);
                choices.push(choice.clone());
            }
            grid.put(place.x + piece.x, y, &text, style);
        }
    }
    choices
}

/// The keys in the last line
pub fn keys(grid: &mut Grid, y: usize, keys: &[(&str, &str)]) {
    let between = if grid.width < 45 { 2 } else { 3 };
    let mut x = 1;
    for (key, what) in keys {
        x = grid.put(x, y, key, Style::bold(GREEN)) + 1;
        x = grid.put(x, y, what, DIM) + between;
    }
}

/// Blank, also where something was
pub fn clear(grid: &mut Grid, place: Place) {
    for y in place.y..place.y + place.height {
        for x in place.x..place.x + place.width {
            grid.set(x, y, ' ', BG, Some(BG), false);
        }
    }
}

/// A text in lines of this width. Only a word that is longer is taken apart.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = Vec::new();
    for part in text.lines() {
        let mut line = String::new();
        for word in part.split_whitespace() {
            if !line.is_empty() && columns(&line) + 1 + columns(word) > width {
                lines.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            for ch in word.chars() {
                if columns(&line) + crate::screen::width(ch) > width {
                    lines.push(std::mem::take(&mut line));
                }
                line.push(ch);
            }
        }
        if !line.is_empty() {
            lines.push(line);
        }
    }
    lines
}

/// No line begins with one of these, and none ends with one of the others. The numbers are the small kana of Japanese.
const CLOSING: &str = "、。，．・：；？！」』）］｝〉》〕】〟’”…‥ーゝゞ々\u{3041}\u{3043}\u{3045}\u{3047}\u{3049}\u{3063}\u{3083}\u{3085}\u{3087}\u{308e}\u{30a1}\u{30a3}\u{30a5}\u{30a7}\u{30a9}\u{30c3}\u{30e3}\u{30e5}\u{30e7}\u{30ee}\u{30f5}\u{30f6},.:;?!)]}%";
const OPENING: &str = "「『（［｛〈《〔【〝‘“([{";

/// A text in lines of this width, as its author has written it: empty lines stay, and so does what a line is moved to
/// the right. Between wide characters, a line can end anywhere, because Japanese has no blanks between words.
pub fn flow(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for part in text.trim_end().lines() {
        let part = part.replace('\t', "    ");
        let words = part.trim_start();
        let indent = columns(&part) - columns(words);
        // With hardly any room, the text needs it more.
        let indent = " ".repeat(indent.min(width / 3));
        let room = width.saturating_sub(indent.len()).max(2);
        // With its width, because a line can be very long
        let (mut line, mut wide) = (String::new(), 0);
        for (blanks, unit) in units(words) {
            if !line.is_empty() && wide + blanks + columns(&unit) > room {
                lines.push(format!("{indent}{}", std::mem::take(&mut line)));
                wide = 0;
            }
            if !line.is_empty() {
                line.push_str(&" ".repeat(blanks));
                wide += blanks;
            }
            // Only what is longer than a line is taken apart, such as an address.
            for ch in unit.chars() {
                if wide + crate::screen::width(ch) > room {
                    lines.push(format!("{indent}{}", std::mem::take(&mut line)));
                    wide = 0;
                }
                line.push(ch);
                wide += crate::screen::width(ch);
            }
        }
        lines.push(match line.is_empty() {
            true => line,
            false => indent + &line,
        });
    }
    lines
}

/// What has to stay together on a line, each with the number of blanks before it
fn units(text: &str) -> Vec<(usize, String)> {
    let mut units: Vec<(usize, String)> = Vec::new();
    let mut blanks = 0;
    for ch in text.chars() {
        if ch == ' ' {
            blanks += 1;
            continue;
        }
        let is_narrow = |ch: char| crate::screen::width(ch) < 2;
        let last = units.last_mut().filter(|_| blanks == 0);
        let last = last.filter(|(_, unit)| {
            let before = unit.chars().next_back().unwrap_or(' ');
            (is_narrow(ch) && is_narrow(before))
                || crate::screen::width(ch) == 0
                || CLOSING.contains(ch)
                || OPENING.contains(before)
        });
        match last {
            Some((_, unit)) => unit.push(ch),
            None => units.push((blanks, ch.into())),
        }
        blanks = 0;
    }
    units
}

#[cfg(test)]
mod tests {
    use super::flow;

    #[test]
    fn a_text_without_blanks_fills_its_lines() {
        // `wrap` would put all of it on the next line, because there is no blank in it.
        let text = "pefleet ＡＢＣＤＥＦＧＨＩＪＫＬＭＮＯＰ。";
        let lines = flow(text, 20);
        assert_eq!(
            lines,
            ["pefleet ＡＢＣＤＥＦ", "ＧＨＩＪＫＬＭＮＯ", "Ｐ。"]
        );
        assert_eq!(flow("a word and another", 10), ["a word and", "another"]);
    }

    #[test]
    fn no_line_begins_with_what_closes_or_ends_with_what_opens() {
        assert_eq!(flow("ＡＢＣＤＥ。Ｆ", 10), ["ＡＢＣＤ", "Ｅ。Ｆ"]);
        assert_eq!(flow("ＡＢＣ（ＤＥ）", 8), ["ＡＢＣ", "（ＤＥ）"]);
        assert_eq!(flow("ＡＢＣＤ\u{30c3}Ｅ", 8), ["ＡＢＣ", "Ｄ\u{30c3}Ｅ"]);
    }

    #[test]
    fn empty_lines_and_indents_stay() {
        let text = "1. one\n\n   - two three\n";
        assert_eq!(flow(text, 11), ["1. one", "", "   - two", "   three"]);
        assert_eq!(flow("", 10), Vec::<String>::new());
    }

    #[test]
    fn what_is_longer_than_a_line_is_taken_apart() {
        let lines = flow("see https://example.com/a/b", 10);
        assert_eq!(lines, ["see", "https://ex", "ample.com/", "a/b"]);
        // Also with no room at all, this ends.
        assert_eq!(flow("ＡＢ", 0), ["Ａ", "Ｂ"]);
    }
}
