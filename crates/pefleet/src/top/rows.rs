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
