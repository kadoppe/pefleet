//! Other characters for a terminal that cannot show the usual ones, or gives them two columns.

use crate::screen::Grid;

/// One character of each kind, in the order of [`Signs`]
pub const SAMPLES: [char; 4] = ['─', '█', '●', '⣿'];

/// Which kinds of characters have to be replaced
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Signs {
    /// Edges and lines
    pub boxes: bool,
    /// Bars and other areas
    pub blocks: bool,
    pub marks: bool,
    /// Braille, for curves and for the mark that turns
    pub dots: bool,
}

impl Signs {
    pub const ASCII: Signs = Signs {
        boxes: true,
        blocks: true,
        marks: true,
        dots: true,
    };

    /// From the columns that the terminal gives to the [`SAMPLES`]. If it does not say, nothing is certain.
    pub fn of(widths: Option<&[usize]>) -> Signs {
        let Some([boxes, blocks, marks, dots]) = widths else {
            return Signs::ASCII;
        };
        Signs {
            boxes: *boxes != 1,
            blocks: *blocks != 1,
            marks: *marks != 1,
            dots: *dots != 1,
        }
    }

    pub fn replace(self, grid: &mut Grid) {
        if self != Signs::default() {
            grid.replace(|ch| self.other(ch).unwrap_or(ch));
        }
    }

    fn other(self, ch: char) -> Option<char> {
        let (wanted, other) = match ch {
            '─' | '╌' | '┈' | '╴' => (self.boxes, '-'),
            '│' | '┤' | '├' => (self.boxes, '|'),
            '┏' | '┓' | '┗' | '┛' | '└' => (self.boxes, '+'),
            '━' => (self.boxes, '='),
            '┊' => (self.boxes, ':'),
            '╵' => (self.boxes, '\''),

            '▁' | '▂' | '▃' => (self.blocks, '.'),
            '▄' | '▅' | '▆' => (self.blocks, ':'),
            '▇' | '█' | '▀' | '▌' => (self.blocks, '|'),
            '▒' => (self.blocks, '%'),
            '▓' | '■' | '▮' => (self.blocks, '#'),
            '░' => (self.blocks, '.'),
            '▯' => (self.blocks, '-'),

            '●' => (self.marks, '*'),
            '○' => (self.marks, 'o'),
            '◐' | '▸' => (self.marks, '>'),
            '◇' => (self.marks, '-'),
            '◆' => (self.marks, '?'),
            '✖' | '×' => (self.marks, '!'),
            '▴' | '↑' => (self.marks, '^'),
            '↓' => (self.marks, 'v'),
            '◂' => (self.marks, '<'),
            '·' => (self.marks, '.'),
            '…' => (self.marks, '~'),

            '\u{2800}'..='\u{28ff}' => (self.dots, dots(ch)),
            _ => return None,
        };
        wanted.then_some(other)
    }
}

/// A curve stands on the lowest line of dots. What has none there is a picture of the mark that turns.
fn dots(ch: char) -> char {
    const LINES: [u32; 4] = [0xc0, 0x24, 0x12, 0x09];
    let bits = ch as u32 - 0x2800;
    if bits & LINES[0] == 0 {
        let turn = "⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏".chars().position(|other| other == ch);
        return turn.map_or(' ', |turn| ['|', '/', '-', '\\'][turn % 4]);
    }
    match LINES.iter().filter(|line| bits & **line != 0).count() {
        1 => '.',
        2 | 3 => ':',
        _ => '|',
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn replaced(signs: Signs, text: &str) -> String {
        let mut grid = Grid::new(40, 1, [0; 3]);
        grid.put(0, 0, text, [255; 3]);
        signs.replace(&mut grid);
        grid.text().trim_end().to_string()
    }

    #[test]
    fn only_the_kinds_that_the_terminal_cannot_show_are_replaced() {
        let all = "┏─┓│ █▄▁ ●○◆✖ ⣿⣤⣀⠋";
        assert_eq!(replaced(Signs::of(Some(&[1, 1, 1, 1])), all), all);
        let marks = Signs::of(Some(&[1, 1, 2, 1]));
        assert_eq!(replaced(marks, all), "┏─┓│ █▄▁ *o?! ⣿⣤⣀⠋");
        // Without an answer, or with half of one
        for widths in [None, Some(&[1, 1][..])] {
            assert_eq!(replaced(Signs::of(widths), all), "+-+| |:. *o?! |:.|");
        }
    }
}
