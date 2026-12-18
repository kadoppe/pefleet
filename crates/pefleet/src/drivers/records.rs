//! Reading records that agents append to files, one JSON object per line. Claude Code and Codex CLI both write them, and
//! the timestamps have the same form.
//!
//! The last line may still be written, so a line that is not valid JSON is no record.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use serde_json::Value;

pub fn find(line: &[u8], needle: &str) -> bool {
    String::from_utf8_lossy(line).contains(needle)
}

pub fn contains(file: &Path, needle: &str) -> bool {
    all_lines(file).any(|line| find(&line, needle))
}

/// The lines of a file, read one after the other. They are bytes, so that a character that was cut
/// off harms only its own line.
pub fn all_lines(file: &Path) -> impl Iterator<Item = Vec<u8>> {
    let lines = File::open(file).map(|file| BufReader::new(file).split(b'\n'));
    lines
        .into_iter()
        .flat_map(|lines| lines.map_while(Result::ok))
}

/// The last lines of a file, without reading what comes before them.
pub fn last_lines(path: &Path, count: usize) -> io::Result<Vec<Vec<u8>>> {
    const BLOCK: u64 = 64 * 1024;
    let mut file = File::open(path)?;
    let mut start = file.seek(SeekFrom::End(0))?;
    let mut blocks: Vec<Vec<u8>> = Vec::new();
    let mut breaks = 0;
    // One more line break than lines: the one that ends the line before them
    while start > 0 && breaks <= count {
        let size = start.min(BLOCK);
        start -= size;
        file.seek(SeekFrom::Start(start))?;
        let mut block = vec![0; size as usize];
        file.read_exact(&mut block)?;
        breaks += block.iter().filter(|byte| **byte == b'\n').count();
        blocks.push(block);
    }
    blocks.reverse();
    let bytes = blocks.concat();
    let bytes = bytes.strip_suffix(b"\n").unwrap_or(&bytes);
    let lines: Vec<&[u8]> = bytes.split(|byte| *byte == b'\n').collect();
    let last = &lines[lines.len().saturating_sub(count)..];
    Ok(last.iter().map(|line| line.to_vec()).collect())
}

pub fn record(line: &[u8]) -> Option<Value> {
    let line = String::from_utf8_lossy(line);
    let value = serde_json::from_str(&line).or_else(|_| serde_json::from_str(&mended(&line)));
    value.ok().filter(Value::is_object)
}

/// A line in which every escaped half of a surrogate pair that has lost its other half stands for an
/// unknown character, wherever it is. Text that was cut in the middle of an emoji begins with a second
/// half or ends with a first half, and is no reason to miss what else the record says. serde_json
/// refuses it, jq does not. The crate `pefleet-extensions` holds the same rule.
fn mended(line: &str) -> String {
    let half = |at: &str| {
        let digits = at.strip_prefix("\\u")?.get(..4)?;
        u32::from_str_radix(digits, 16).ok()
    };
    let mut mended = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(start) = rest.find('\\') {
        mended.push_str(&rest[..start]);
        rest = &rest[start..];
        let length = match half(rest) {
            Some(0xd800..0xdc00) if matches!(half(&rest[6..]), Some(0xdc00..0xe000)) => 12,
            Some(0xd800..0xe000) => {
                mended.push_str("\\ufffd");
                rest = &rest[6..];
                continue;
            }
            // The backslash and what it escapes
            _ => 1 + rest[1..].chars().next().map_or(0, char::len_utf8),
        };
        mended.push_str(&rest[..length]);
        rest = &rest[length..];
    }
    mended + rest
}

/// `2026-01-31T10:20:30.123Z` in seconds since 1970. The fraction may be missing. Any other form is
/// not a time.
pub fn seconds(text: &str) -> Option<i64> {
    let text = text.strip_suffix('Z')?;
    let (text, fraction) = text.split_once('.').unwrap_or((text, "0"));
    let shape = text.bytes().enumerate().all(|(i, byte)| match i {
        4 | 7 => byte == b'-',
        10 => byte == b'T',
        13 | 16 => byte == b':',
        _ => byte.is_ascii_digit(),
    });
    let digits = !fraction.is_empty() && fraction.bytes().all(|byte| byte.is_ascii_digit());
    if text.len() != 19 || !shape || !digits {
        return None;
    }
    let number = |from: usize, to: usize| text[from..to].parse::<i64>().ok();
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let (hour, minute, second) = (number(11, 13)?, number(14, 16)?, number(17, 19)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    // The days since 1970-01-01 in the Gregorian calendar. A year counts from March here, so that the
    // leap day is its last day.
    let (year, month) = if month > 2 {
        (year, month - 3)
    } else {
        (year - 1, month + 9)
    };
    let leap_days = year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400);
    let days = year * 365 + leap_days + (month * 153 + 2) / 5 + day - 1 - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}

/// The lines after a place in a file, and where they end. The last line may still be written, so it has to wait for its
/// end.
pub fn whole_lines(path: &Path, from: u64) -> io::Result<(Vec<u8>, u64)> {
    let mut file = File::open(path)?;
    // A file that has become shorter is another one.
    let from = if from > file.metadata()?.len() {
        0
    } else {
        from
    };
    file.seek(SeekFrom::Start(from))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let end = bytes.iter().rposition(|byte| *byte == b'\n');
    bytes.truncate(end.map_or(0, |end| end + 1));
    let end = from + bytes.len() as u64;
    Ok((bytes, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_read_like_jq_reads_them() {
        assert_eq!(seconds("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(seconds("2024-02-29T12:00:00.5Z"), Some(1_709_208_000));
        assert_eq!(seconds("2026-12-13T05:59:07.123Z"), Some(1_797_141_547));
        for other in [
            "2026-12-13T05:59:07+09:00",
            "2026-12-13",
            "2026-13-01T00:00:00Z",
            "2026-12-13T05:59:07.Z",
            "ä026-12-13T05:59:0Z",
            "",
        ] {
            assert_eq!(seconds(other), None, "{other}");
        }
    }

    #[test]
    fn halves_of_emojis_alone_are_unknown_and_whole_ones_stay() {
        for (line, expected) in [
            (r#"{"t":"\ud83d\ude00"}"#, "\u{1f600}"),
            (r#"{"t":"\ude00b"}"#, "\u{fffd}b"),
            (r#"{"t":"a\ud83d"}"#, "a\u{fffd}"),
            (r#"{"t":"\ud83d a"}"#, "\u{fffd} a"),
            (r#"{"t":"\ud83d\ud83d\ude00"}"#, "\u{fffd}\u{1f600}"),
            (r#"{"t":"\ud83d\\ude00"}"#, "\u{fffd}\\ude00"),
        ] {
            let found = record(line.as_bytes()).unwrap_or_else(|| panic!("{line}"));
            assert_eq!(found["t"], expected, "{line}");
        }
    }
}
