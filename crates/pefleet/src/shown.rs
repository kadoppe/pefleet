//! How a file that somebody else has written is shown to a person who decides about it. Everything in it has to be
//! visible, and what is shown has to be the file. So this is not left to `git diff`: attributes in a repository can
//! hide the content of a file from it, or change a line before it is compared.

/// Text in which nothing is hidden. Characters that a terminal does not show, or that change how it shows others, are
/// written like `\u{1b}`, and bytes that are no text like `\xff`.
pub fn visible(bytes: &[u8]) -> String {
    let mut shown = String::new();
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            match c {
                '\t' | '\\' | '"' | '\'' => shown.push(c),
                // These count as letters, but are empty.
                '\u{115f}' | '\u{1160}' | '\u{2800}' | '\u{3164}' | '\u{ffa0}' => {
                    shown.extend(c.escape_unicode());
                }
                c => shown.extend(c.escape_debug()),
            }
        }
        for byte in chunk.invalid() {
            shown += &format!("\\x{byte:02x}");
        }
    }
    shown
}

/// Is there something in it that [`visible`] writes in another way?
pub fn has_hidden(bytes: &[u8]) -> bool {
    let mut lines = bytes.split(|byte| *byte == b'\n');
    lines.any(|line| visible(line).as_bytes() != line)
}

/// The columns of the terminal, or 80 if the text goes elsewhere
pub fn width() -> usize {
    // SAFETY: winsize is a plain C structure, for which all zeros is a valid value.
    let mut size: libc::winsize = unsafe { std::mem::zeroed() };
    // SAFETY: the pointer is valid for the time of the call, and TIOCGWINSZ writes such a structure.
    let known = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut size) } == 0;
    let columns = usize::from(size.ws_col);
    if known && columns >= 20 { columns } else { 80 }
}

/// Break long lines before the terminal does, and begin what is left of them with `~`. Otherwise a line with many
/// blanks in the right places would look like several, also like some that pefleet says.
pub fn folded(text: &str, width: usize) -> String {
    let mut folded = String::new();
    for line in text.split_inclusive('\n') {
        let mut column = 0;
        for c in line.chars() {
            // Rather too many than too few
            let wide = match c {
                '\n' => 0,
                '\t' => 8,
                c if c.is_ascii() => 1,
                _ => 2,
            };
            if column + wide >= width {
                folded += "\n~";
                column = 1;
            }
            folded.push(c);
            column += wide;
        }
    }
    folded
}

/// How many unchanged lines are shown around a change
const CONTEXT: usize = 3;
/// With more pairs of lines than this, comparing them takes too long.
const PAIRS: usize = 10_000_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Same,
    Old,
    New,
}

/// What becomes of a file. Each line of it begins with a blank, `-` or `+`, so that none can look like something that
/// pefleet says. See also [`folded`]. Parts that stay the same are left out.
pub fn changes(old: &[u8], new: &[u8]) -> String {
    let (old, new) = (lines(old), lines(new));
    let script = script(&old, &new);
    let changed = |at: usize| script[at].0 != Mark::Same;
    let near = |at: usize| {
        let from = at.saturating_sub(CONTEXT);
        (from..script.len().min(at + CONTEXT + 1)).any(changed)
    };
    let mut text = String::new();
    let (mut number, mut left_out) = (1, false);
    for (at, (mark, line)) in script.iter().enumerate() {
        if near(at) {
            if left_out {
                text += &format!("@@ line {number} @@\n");
            }
            left_out = false;
            let first = match mark {
                Mark::Same => ' ',
                Mark::Old => '-',
                Mark::New => '+',
            };
            let whole = line.strip_suffix(b"\n");
            text += &format!("{first}{}\n", visible(whole.unwrap_or(line)));
            if whole.is_none() {
                text += "\\ no line break at the end\n";
            }
        } else {
            left_out = true;
        }
        if *mark != Mark::Old {
            number += 1;
        }
    }
    text
}

fn lines(text: &[u8]) -> Vec<&[u8]> {
    text.split_inclusive(|byte| *byte == b'\n').collect()
}

/// The lines of both, with as many as possible that stay
fn script<'a>(old: &[&'a [u8]], new: &[&'a [u8]]) -> Vec<(Mark, &'a [u8])> {
    let same = |(a, b): &(&&[u8], &&[u8])| a == b;
    let start = old.iter().zip(new).take_while(same).count();
    let (old_rest, new_rest) = (&old[start..], &new[start..]);
    let pairs = old_rest.iter().rev().zip(new_rest.iter().rev());
    let end = pairs.take_while(same).count();
    let a = &old_rest[..old_rest.len() - end];
    let b = &new_rest[..new_rest.len() - end];

    let mut script: Vec<_> = old[..start]
        .iter()
        .map(|line| (Mark::Same, *line))
        .collect();
    let (mut i, mut j) = (0, 0);
    if a.len().saturating_mul(b.len()) <= PAIRS {
        // The number of lines that can stay, from each pair to the ends
        let width = b.len() + 1;
        let mut stay = vec![0_u32; (a.len() + 1) * width];
        for i in (0..a.len()).rev() {
            for j in (0..b.len()).rev() {
                stay[i * width + j] = if a[i] == b[j] {
                    stay[(i + 1) * width + j + 1] + 1
                } else {
                    stay[(i + 1) * width + j].max(stay[i * width + j + 1])
                };
            }
        }
        while i < a.len() && j < b.len() {
            if a[i] == b[j] {
                script.push((Mark::Same, a[i]));
                (i, j) = (i + 1, j + 1);
            } else if stay[(i + 1) * width + j] >= stay[i * width + j + 1] {
                script.push((Mark::Old, a[i]));
                i += 1;
            } else {
                script.push((Mark::New, b[j]));
                j += 1;
            }
        }
    }
    script.extend(a[i..].iter().map(|line| (Mark::Old, *line)));
    script.extend(b[j..].iter().map(|line| (Mark::New, *line)));
    let last = &old[old.len() - end..];
    script.extend(last.iter().map(|line| (Mark::Same, *line)));
    script
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_hidden() {
        let text = "a\\b \"c\" 'd'\té éß";
        assert_eq!(visible(text.as_bytes()), text);
        assert!(!has_hidden(format!("{text}\n{text}\n").as_bytes()));
        for (hidden, shown) in [
            ("\u{1b}[8m", "\\u{1b}[8m"),
            ("a\rb", "a\\rb"),
            ("\u{202e}x\u{2066}", "\\u{202e}x\\u{2066}"),
            ("a\u{200b}b\u{feff}", "a\\u{200b}b\\u{feff}"),
            ("\u{3164}\u{a0}\u{9b}", "\\u{3164}\\u{a0}\\u{9b}"),
            ("a\nb", "a\\nb"),
        ] {
            assert_eq!(visible(hidden.as_bytes()), shown);
        }
        assert!(has_hidden(b"x\ny\r\n"));
        assert_eq!(visible(b"a\xff\xc3b"), "a\\xff\\xc3b");
    }

    #[test]
    fn no_line_can_look_like_several() {
        let text = format!("+x{}Settings:\n+a\n", " ".repeat(18));
        let expected = format!("+x{}\n~{}Settings:\n+a\n", " ".repeat(17), " ");
        assert_eq!(folded(&text, 20), expected);
        assert_eq!(folded("+éß\t\tx\n", 20), "+éß\t\n~\tx\n");
        assert!(folded(&"a".repeat(19), 20).eq(&"a".repeat(19)));
    }

    #[test]
    fn a_change_is_shown_with_what_is_around_it() {
        let old = "1\n2\n3\n4\n5\n6\n7\n8\n9\n";
        let new = "1\n2\n3\n4\nfive\n6\n7\n8\n9\nten";
        let expected = " 2\n 3\n 4\n-5\n+five\n 6\n 7\n 8\n 9\n+ten\n\\ no line break at the end\n";
        let expected = format!("@@ line 2 @@\n{expected}");
        assert_eq!(changes(old.as_bytes(), new.as_bytes()), expected);
        assert_eq!(changes(b"", b"a\n=== b\n"), "+a\n+=== b\n");
        assert_eq!(
            changes(b"a\n", b"a"),
            "-a\n+a\n\\ no line break at the end\n"
        );
        assert_eq!(changes(b"a\nb\nc\n", b"b\nc\nb\n"), "-a\n b\n c\n+b\n");
        assert_eq!(changes(b"a\n", b"a\n"), "");
    }

    /// Too many lines to compare them all. Then everything is shown as removed and added.
    #[test]
    fn large_files_are_shown_as_well() {
        let file = |first: &str| format!("{first}\n").repeat(4000);
        let text = changes(file("a").as_bytes(), file("b").as_bytes());
        assert_eq!(text.matches("-a\n").count(), 4000);
        assert_eq!(text.matches("+b\n").count(), 4000);
    }
}
