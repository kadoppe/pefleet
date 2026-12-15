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

/// A text in lines of this width, with one blank where its author has any. Only what is longer
/// and has no better place for an end, such as a long word, is taken apart.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let is_japanese = has_kana(text);
    let parts = text.lines().flat_map(|part| {
        let words: Vec<&str> = part.split_whitespace().collect();
        fill(&words.join(" "), width.max(1), is_japanese)
    });
    parts.collect()
}

/// No line begins with one of these, and none ends with one of the others. The numbers are the small kana of Japanese.
const CLOSING: &str = "、。，．・：；？！」』）］｝〉》〕】〟’”…‥ーゝゞ々\u{3041}\u{3043}\u{3045}\u{3047}\u{3049}\u{3063}\u{3083}\u{3085}\u{3087}\u{308e}\u{30a1}\u{30a3}\u{30a5}\u{30a7}\u{30a9}\u{30c3}\u{30e3}\u{30e5}\u{30e7}\u{30ee}\u{30f5}\u{30f6},.:;?!)]}%";
const OPENING: &str = "「『（［｛〈《〔【〝‘“([{";

/// One of these hiragana alone between two kanji is mostly the middle of a word: i, ki, gi, shi, ji, chi, bi, mi, ri, e,
/// ke, ge, se, ze, re, me, be. Particles such as ni and de are not among them.
const JOINING: &str = "\u{3044}\u{304d}\u{304e}\u{3057}\u{3058}\u{3061}\u{3073}\u{307f}\u{308a}\u{3048}\u{3051}\u{3052}\u{305b}\u{305c}\u{308c}\u{3081}\u{3079}";

/// A text in lines of this width, as its author has written it: empty lines stay, and so does what a line is moved to
/// the right. Japanese has no blanks between words, so there a line ends between phrases, see [`Gap`]. Other texts in
/// wide characters, such as Chinese, can end a line between any two of them.
pub fn flow(text: &str, width: usize) -> Vec<String> {
    let is_japanese = has_kana(text);
    let mut lines = Vec::new();
    for part in text.trim_end().lines() {
        let part = part.replace('\t', "    ");
        let words = part.trim_start();
        let indent = columns(&part) - columns(words);
        // With hardly any room, the text needs it more.
        let indent = " ".repeat(indent.min(width / 3));
        let room = width.saturating_sub(indent.len()).max(2);
        let filled = fill(words, room, is_japanese);
        if filled.is_empty() {
            lines.push(String::new());
        }
        lines.extend(filled.iter().map(|line| format!("{indent}{line}")));
    }
    lines
}

/// One line of a text in as many as it needs
fn fill(text: &str, room: usize, is_japanese: bool) -> Vec<String> {
    let mut lines = Lines {
        room,
        done: Vec::new(),
        line: String::new(),
        wide: 0,
    };
    lines.place(&units(text, is_japanese), Gap::Phrase);
    if !lines.line.is_empty() {
        lines.done.push(lines.line);
    }
    lines.done
}

struct Lines {
    room: usize,
    done: Vec<String>,
    line: String,
    /// The columns of `line`, because it can be very long
    wide: usize,
}

impl Lines {
    /// Keep together what is between two gaps of this kind or a better one, if it fits on a line.
    fn place(&mut self, units: &[Unit], gap: Gap) {
        for chunk in units.chunk_by(|_, next| next.gap < gap) {
            let wide: usize = chunk.iter().map(|unit| columns(&unit.text)).sum();
            // Only the first of them can have blanks before it.
            let blanks = chunk[0].blanks;
            if !self.line.is_empty() && self.wide + blanks + wide > self.room {
                self.end_line();
            }
            if !self.line.is_empty() {
                self.line.push_str(&" ".repeat(blanks));
                self.wide += blanks;
            }
            match gap {
                Gap::Phrase if wide > self.room => self.place(chunk, Gap::Word),
                Gap::Word if wide > self.room => self.place(chunk, Gap::Inside),
                _ => chunk.iter().for_each(|unit| self.push(&unit.text)),
            }
        }
    }

    /// Only what is longer than a line is taken apart here, such as an address.
    fn push(&mut self, text: &str) {
        for ch in text.chars() {
            let wide = crate::screen::width(ch);
            if !self.line.is_empty() && self.wide + wide > self.room {
                self.end_line();
            }
            self.line.push(ch);
            self.wide += wide;
        }
    }

    fn end_line(&mut self) {
        self.done.push(std::mem::take(&mut self.line));
        self.wide = 0;
    }
}

/// How good a place is for the end of a line, the best one last
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
enum Gap {
    /// Inside a word, so only if that is longer than a line
    Inside,
    /// Between words of one phrase, so only if that is longer than a line
    Word,
    /// Between phrases, or at a blank
    Phrase,
}

/// What has to stay together on a line
struct Unit {
    /// How many blanks are before it
    blanks: usize,
    /// What is between the unit before and this one
    gap: Gap,
    text: String,
}

fn units(text: &str, is_japanese: bool) -> Vec<Unit> {
    let mut units: Vec<Unit> = Vec::new();
    let mut blanks = 0;
    // The last two characters, without those that have no width
    let mut before = [' '; 2];
    for ch in text.chars() {
        if ch == ' ' {
            blanks += 1;
            before = [before[1], ch];
            continue;
        }
        let is_narrow = |ch: char| crate::screen::width(ch) < 2;
        let last = units.last_mut().filter(|_| blanks == 0);
        let last = last.filter(|unit| {
            let before = unit.text.chars().next_back().unwrap_or(' ');
            (is_narrow(ch) && is_narrow(before))
                || crate::screen::width(ch) == 0
                // Emoji that are drawn as one, and the color of a skin
                || before == '\u{200d}'
                || ('\u{1f3fb}'..='\u{1f3ff}').contains(&ch)
                || CLOSING.contains(ch)
                || OPENING.contains(before)
        });
        match last {
            Some(unit) => unit.text.push(ch),
            None => units.push(Unit {
                blanks,
                gap: match is_japanese && blanks == 0 {
                    true => gap(before, ch),
                    false => Gap::Phrase,
                },
                text: ch.into(),
            }),
        }
        blanks = 0;
        if crate::screen::width(ch) > 0 {
            before = [before[1], ch];
        }
    }
    units
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Kanji,
    Hiragana,
    Katakana,
    Opening,
    Closing,
    /// Latin letters and digits, also wide ones, and everything else that is one column wide
    Latin,
    /// What else is two columns wide, such as Hangul or an emoji
    Other,
}

fn kind(ch: char) -> Kind {
    match ch {
        // The small ke, as in counters, the mark that repeats a kanji, the one that closes a letter, and zero
        '\u{30f6}' | '\u{3005}'..='\u{3007}' => Kind::Kanji,
        '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3ffff}' => {
            Kind::Kanji
        }
        '\u{3041}'..='\u{309f}' => Kind::Hiragana,
        // With the marks for a long vowel and for a letter once more
        '\u{30a1}'..='\u{30fa}' | '\u{30fc}'..='\u{30fe}' => Kind::Katakana,
        '０'..='９' | 'Ａ'..='Ｚ' | 'ａ'..='ｚ' => Kind::Latin,
        _ if OPENING.contains(ch) => Kind::Opening,
        _ if CLOSING.contains(ch) => Kind::Closing,
        _ if crate::screen::width(ch) < 2 => Kind::Latin,
        _ => Kind::Other,
    }
}

/// Only Japanese has them, so this tells it from Chinese.
fn has_kana(text: &str) -> bool {
    text.chars()
        .any(|ch| matches!(ch, '\u{3041}'..='\u{309f}' | '\u{30a1}'..='\u{30fa}'))
}

/// What is between two characters of a Japanese text. The first one of the three is only there to understand the second.
/// Most phrases end with hiragana, which are particles and endings, and begin with something else.
fn gap([earlier, before]: [char; 2], after: char) -> Gap {
    let (last, next) = (kind(before), kind(after));
    if "、。，．！？：；".contains(before) {
        return Gap::Phrase;
    }
    match (last, next) {
        // A particle that belongs to what is in brackets
        (Kind::Closing, Kind::Hiragana) => Gap::Word,
        (Kind::Closing, _) | (_, Kind::Opening) => Gap::Phrase,
        (Kind::Other, _) | (_, Kind::Other) => Gap::Phrase,
        // The small tsu is never the end of a word.
        _ if before == '\u{3063}' => Gap::Inside,
        // This wo is always a particle.
        _ if before == '\u{3092}' => Gap::Phrase,
        (_, Kind::Hiragana) => Gap::Inside,
        // The polite o and go belong to the next word.
        (Kind::Hiragana, _) if "\u{304a}\u{3054}".contains(before) => Gap::Word,
        (Kind::Hiragana, Kind::Kanji)
            if kind(earlier) == Kind::Kanji && JOINING.contains(before) =>
        {
            Gap::Word
        }
        (Kind::Hiragana, _) => Gap::Phrase,
        _ if last == next => Gap::Inside,
        _ => Gap::Word,
    }
}

#[cfg(test)]
mod tests {
    use super::{flow, wrap};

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

    #[test]
    fn a_japanese_line_ends_between_phrases() {
        for (text, width, lines) in [
            // After a comma, and after a full stop, also before hiragana
            (
                "\u{306f}\u{3044}、\u{305d}\u{3046}\u{3067}\u{3059}。\u{307e}\u{305f}",
                12,
                vec![
                    "\u{306f}\u{3044}、",
                    "\u{305d}\u{3046}\u{3067}\u{3059}。",
                    "\u{307e}\u{305f}",
                ],
            ),
            // After a particle: before kanji, katakana and Latin letters
            (
                "\u{4eca}\u{65e5}\u{306f}\u{5929}\u{6c17}",
                8,
                vec!["\u{4eca}\u{65e5}\u{306f}", "\u{5929}\u{6c17}"],
            ),
            (
                "\u{7d50}\u{679c}\u{3068}\u{30c6}\u{30b9}\u{30c8}",
                10,
                vec!["\u{7d50}\u{679c}\u{3068}", "\u{30c6}\u{30b9}\u{30c8}"],
            ),
            (
                "\u{4f5c}\u{696d}\u{306f}queue",
                8,
                vec!["\u{4f5c}\u{696d}\u{306f}", "queue"],
            ),
            // What is in brackets goes to the next line whole, and its particle with it
            (
                "\u{6b21}\u{306e}「\u{30d6}\u{30e9}\u{30f3}\u{30c1}」\u{3092}\u{898b}\u{308b}",
                14,
                vec![
                    "\u{6b21}\u{306e}",
                    "「\u{30d6}\u{30e9}\u{30f3}\u{30c1}」\u{3092}",
                    "\u{898b}\u{308b}",
                ],
            ),
            (
                "\u{3053}\u{306e}「\u{6c7a}\u{5b9a}」\u{306f}",
                10,
                vec!["\u{3053}\u{306e}", "「\u{6c7a}\u{5b9a}」\u{306f}"],
            ),
            // After wo, also before hiragana
            (
                "\u{305d}\u{308c}\u{3092}\u{3059}\u{308b}",
                8,
                vec!["\u{305d}\u{308c}\u{3092}", "\u{3059}\u{308b}"],
            ),
            // Words with hiragana in the middle, and one with the polite o
            (
                "\u{6b21}\u{306b}\u{53d6}\u{308a}\u{8fbc}\u{307f}",
                10,
                vec!["\u{6b21}\u{306b}", "\u{53d6}\u{308a}\u{8fbc}\u{307f}"],
            ),
            (
                "\u{6b21}\u{306b}\u{547c}\u{3073}\u{51fa}\u{3057}",
                10,
                vec!["\u{6b21}\u{306b}", "\u{547c}\u{3073}\u{51fa}\u{3057}"],
            ),
            (
                "\u{7db1}\u{3092}\u{5f15}\u{3063}\u{5f35}\u{308b}",
                10,
                vec!["\u{7db1}\u{3092}", "\u{5f15}\u{3063}\u{5f35}\u{308b}"],
            ),
            (
                "\u{898b}\u{308b}\u{6642}\u{306e}\u{304a}\u{77e5}\u{3089}\u{305b}",
                14,
                vec![
                    "\u{898b}\u{308b}",
                    "\u{6642}\u{306e}\u{304a}\u{77e5}\u{3089}\u{305b}",
                ],
            ),
            // A phrase that is longer than a line ends between its words, and a word that is longer inside of it
            (
                "\u{30c6}\u{30b9}\u{30c8}\u{7d50}\u{679c}\u{306f}",
                8,
                vec!["\u{30c6}\u{30b9}\u{30c8}", "\u{7d50}\u{679c}\u{306f}"],
            ),
            (
                "\u{30d7}\u{30ed}\u{30b0}\u{30e9}\u{30df}\u{30f3}\u{30b0}。",
                10,
                vec![
                    "\u{30d7}\u{30ed}\u{30b0}\u{30e9}\u{30df}",
                    "\u{30f3}\u{30b0}。",
                ],
            ),
            // A particle after a bracket is not left alone
            (
                "\u{3053}\u{306e}「\u{6c7a}\u{5b9a}」\u{306f}",
                12,
                vec!["\u{3053}\u{306e}", "「\u{6c7a}\u{5b9a}」\u{306f}"],
            ),
            // After a comma, also where less than that would fit
            (
                "\u{6f22}\u{306f}\u{6f22}、\u{307e}\u{305f}",
                8,
                vec!["\u{6f22}\u{306f}\u{6f22}、", "\u{307e}\u{305f}"],
            ),
            // Numbers, in kanji and in wide digits
            (
                "\u{3053}\u{308c}\u{306f}\u{4e8c}\u{3007}\u{4e8c}\u{516d}\u{5e74}\u{306e}\u{8a71}",
                12,
                vec![
                    "\u{3053}\u{308c}\u{306f}",
                    "\u{4e8c}\u{3007}\u{4e8c}\u{516d}\u{5e74}\u{306e}",
                    "\u{8a71}",
                ],
            ),
            (
                "\u{5b8c}\u{4e86}\u{306f}１０００\u{4ef6}\u{3067}\u{3059}",
                14,
                vec![
                    "\u{5b8c}\u{4e86}\u{306f}",
                    "１０００\u{4ef6}\u{3067}\u{3059}",
                ],
            ),
        ] {
            assert_eq!(flow(text, width), lines);
            assert_eq!(wrap(text, width), lines);
        }
    }

    #[test]
    fn without_kana_wide_characters_fill_their_lines() {
        // Chinese: "a test, this is one"
        let text = "\u{6d4b}\u{8bd5}，\u{8fd9}\u{662f}\u{4e00}\u{4e2a}";
        assert_eq!(
            flow(text, 12),
            ["\u{6d4b}\u{8bd5}，\u{8fd9}\u{662f}\u{4e00}", "\u{4e2a}"]
        );
    }

    #[test]
    fn a_mark_without_width_changes_nothing() {
        // The first kanji has a mark that chooses its form, and the line does not end after the hiragana that follows.
        let text = "\u{6b21}\u{306b}\u{53d6}\u{e0100}\u{308a}\u{8fbc}\u{307f}";
        assert_eq!(
            flow(text, 10),
            [
                "\u{6b21}\u{306b}",
                "\u{53d6}\u{e0100}\u{308a}\u{8fbc}\u{307f}"
            ]
        );
    }

    #[test]
    fn emoji_that_are_drawn_as_one_stay_together() {
        let (coder, thumb) = ("\u{1f469}\u{200d}\u{1f4bb}", "\u{1f44d}\u{1f3fd}");
        let text = format!("ok {coder}{thumb} done");
        assert_eq!(flow(&text, 5), ["ok", coder, thumb, "done"]);
        assert_eq!(wrap(&text, 5), ["ok", coder, thumb, "done"]);
        assert_eq!(flow(&format!("to {thumb}"), 5), ["to", thumb]);
    }
}
