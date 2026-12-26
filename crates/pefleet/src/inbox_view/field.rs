//! A few lines that the person writes at the bottom of the screen. It knows the keys of a shell, and nothing about what
//! the text is for.

use crate::screen::{Key, width};

/// The most characters that can be typed. A text from an editor can be longer, and whoever gets it refuses that.
const LIMIT: usize = 4000;

pub struct Field {
    text: Vec<char>,
    /// Before which character the next one goes
    at: usize,
}

/// What a key means for whoever has the field
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Typed {
    /// It was for the text, or for nobody.
    Stays,
    Send,
    Editor,
    Close,
}

impl Field {
    /// The cursor is behind the text.
    pub fn new(text: &str) -> Field {
        let text: Vec<char> = text.chars().collect();
        Field {
            at: text.len(),
            text,
        }
    }

    /// Without `may_send`, enter is a new line: it comes from a paste, because something follows it at once.
    pub fn press(&mut self, key: Key, may_send: bool) -> Typed {
        match key {
            Key::Escape | Key::Char('\u{3}') => return Typed::Close,
            Key::Char('\u{7}') => return Typed::Editor,
            Key::Enter if may_send => return Typed::Send,
            Key::Enter | Key::NewLine => self.insert('\n'),
            Key::Left => self.at = self.before(),
            Key::Right => self.at = self.after(),
            Key::Backspace => self.delete_from(self.before()),
            // Ctrl-A, E, U and W, as in a shell
            Key::Char('\u{1}') => self.at = self.start_of_line(),
            Key::Char('\u{5}') => {
                let rest = self.text[self.at..].iter();
                self.at += rest.take_while(|ch| **ch != '\n').count();
            }
            Key::Char('\u{15}') => self.delete_from(self.start_of_line()),
            Key::Char('\u{17}') => {
                let is_blank = |at: &usize| self.text[*at - 1].is_whitespace();
                let mut from = self.at;
                while from > 0 && is_blank(&from) {
                    from -= 1;
                }
                while from > 0 && !is_blank(&from) {
                    from -= 1;
                }
                self.delete_from(from);
            }
            Key::Char(ch) | Key::Pasted(ch) if ch == '\n' || !ch.is_control() => self.insert(ch),
            _ => {}
        }
        Typed::Stays
    }

    fn insert(&mut self, ch: char) {
        if !self.is_full() {
            self.text.insert(self.at, ch);
            self.at += 1;
        }
    }

    pub fn is_full(&self) -> bool {
        self.text.len() >= LIMIT
    }

    fn delete_from(&mut self, from: usize) {
        self.text.drain(from..self.at);
        self.at = from;
    }

    fn start_of_line(&self) -> usize {
        let before = self.text[..self.at].iter().rposition(|ch| *ch == '\n');
        before.map_or(0, |at| at + 1)
    }

    /// One character to the left. What has no width belongs to the one before it, such as an accent.
    fn before(&self) -> usize {
        let mut before = self.text[..self.at].iter();
        before.rposition(|ch| width(*ch) > 0).unwrap_or(0)
    }

    fn after(&self) -> usize {
        let rest = self.text.iter().enumerate().skip(self.at + 1);
        let mut next = rest.filter(|(_, ch)| width(**ch) > 0);
        next.next().map_or(self.text.len(), |(at, _)| at)
    }

    /// All of it, as it was written
    pub fn text(&self) -> String {
        self.text.iter().collect()
    }

    /// The lines at this width, and the column and line of the cursor. They break at any character, so that the next one
    /// appears where the cursor is. The last column stays free for that.
    pub fn rows(&self, room: usize) -> (Vec<String>, (usize, usize)) {
        let room = room.saturating_sub(1).max(2);
        let mut rows = vec![String::new()];
        let (mut x, mut cursor) = (0, (0, 0));
        for (at, ch) in self.text.iter().enumerate() {
            let wide = if *ch == '\n' { 0 } else { width(*ch) };
            if x + wide > room {
                rows.push(String::new());
                x = 0;
            }
            if at == self.at {
                cursor = (x, rows.len() - 1);
            }
            if *ch == '\n' {
                rows.push(String::new());
                x = 0;
            } else if let Some(row) = rows.last_mut() {
                row.push(*ch);
                x += wide;
            }
        }
        if self.at == self.text.len() {
            cursor = (x, rows.len() - 1);
        }
        (rows, cursor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(text: &str, keys: &[Key]) -> Field {
        let mut field = Field::new(text);
        for key in keys {
            assert_eq!(field.press(*key, false), Typed::Stays, "{key:?}");
        }
        field
    }

    #[test]
    fn letters_are_letters_and_enter_sends_only_if_it_may() {
        let letters = "qdy1jG u".chars().map(Key::Char);
        let mut keys: Vec<Key> = letters.collect();
        keys.extend([
            Key::Enter,
            Key::Pasted('a'),
            Key::NewLine,
            Key::Char('\u{4}'),
        ]);
        let mut field = typed("", &keys);
        assert_eq!(field.text(), "qdy1jG u\na\n");
        for (key, what) in [
            (Key::Enter, Typed::Send),
            (Key::Escape, Typed::Close),
            (Key::Char('\u{3}'), Typed::Close),
            (Key::Char('\u{7}'), Typed::Editor),
        ] {
            assert_eq!(field.press(key, true), what);
        }
        assert_eq!(field.text(), "qdy1jG u\na\n");
    }

    #[test]
    fn it_can_be_edited_as_in_a_shell() {
        let ctrl = |ch: char| Key::Char((ch as u8 - b'a' + 1) as char);
        for (keys, text) in [
            (&[Key::Left, Key::Char('x')][..], "one two\nthrexe"),
            (&[ctrl('a'), Key::Char('x')], "one two\nxthree"),
            (&[ctrl('a'), Key::Left, ctrl('w')], "one \nthree"),
            (&[ctrl('u'), Key::Backspace, Key::Char('x')], "one twox"),
            (
                &[
                    ctrl('a'),
                    Key::Left,
                    ctrl('a'),
                    ctrl('e'),
                    Key::Right,
                    Key::Right,
                    Key::Backspace,
                ],
                "one two\nhree",
            ),
            (
                &[
                    Key::Right,
                    ctrl('w'),
                    ctrl('w'),
                    ctrl('w'),
                    ctrl('w'),
                    Key::Backspace,
                    Key::Left,
                ],
                "",
            ),
        ] {
            assert_eq!(typed("one two\nthree", keys).text(), text, "{keys:?}");
        }
        // An accent of its own goes with its letter.
        let text = "\u{304b}\u{3099}\u{304b}\u{3099}";
        assert_eq!(typed(text, &[Key::Backspace]).text(), text[..6]);
        let first = typed(text, &[Key::Left, Key::Left, Key::Right, Key::Backspace]);
        assert_eq!(first.text(), text[..6]);
    }

    #[test]
    fn lines_break_where_the_next_character_has_no_room() {
        let rows = |text: &str, left: usize| typed(text, &vec![Key::Left; left]).rows(6);
        let own = |rows: &[&str]| rows.iter().map(|row| row.to_string()).collect::<Vec<_>>();
        assert_eq!(rows("", 0), (own(&[""]), (0, 0)));
        // The last column is for the cursor.
        assert_eq!(rows("abcde", 0), (own(&["abcde"]), (5, 0)));
        assert_eq!(rows("abcdef", 0), (own(&["abcde", "f"]), (1, 1)));
        let wide = "\u{65e5}\u{672c}\u{8a9e}";
        let broken = own(&["\u{65e5}\u{672c}", "\u{8a9e}"]);
        assert_eq!(rows(wide, 0), (broken.clone(), (2, 1)));
        // It stands before the character that has gone to the next line.
        assert_eq!(rows(wide, 1), (broken, (0, 1)));
        assert_eq!(rows("a\n\nb", 1), (own(&["a", "", "b"]), (0, 2)));
        assert_eq!(rows("a\n\nb", 2), (own(&["a", "", "b"]), (0, 1)));
        assert_eq!(Field::new("ab").rows(0).0, own(&["ab"]));
    }

    #[test]
    fn it_has_an_end() {
        let field = typed(&"x".repeat(LIMIT - 1), &[Key::Pasted('y'); 3]);
        assert!(field.is_full());
        assert_eq!(field.text().len(), LIMIT);
    }
}
