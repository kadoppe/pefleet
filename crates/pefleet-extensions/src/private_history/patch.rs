//! Pair each raw path with its numstat and patch in Git's output order.
//! Never read a path from the quoted headers, or mistake +++ data for one.
use super::{End, Scan, object, scan_error};

fn number(bytes: &[u8]) -> Result<usize, End> {
    std::str::from_utf8(bytes)
        .ok()
        .and_then(|s| s.parse().ok())
        .ok_or_else(scan_error)
}

fn span(bytes: &[u8], sign: u8) -> Result<(usize, usize), End> {
    let mut parts = bytes
        .strip_prefix(&[sign])
        .ok_or_else(scan_error)?
        .splitn(2, |b| *b == b',');
    let start = number(parts.next().ok_or_else(scan_error)?)?;
    let count = number(parts.next().unwrap_or(b"1"))?;
    if start == 0 && count != 0 {
        return Err(scan_error());
    }
    start.checked_add(count).ok_or_else(scan_error)?;
    Ok((start, count))
}

struct File<'a> {
    path: &'a [u8],
    gitlink: bool,
    counts: Option<(usize, usize)>,
}

fn field<'a>(input: &mut &'a [u8]) -> Result<&'a [u8], End> {
    let i = input.iter().position(|b| *b == 0).ok_or_else(scan_error)?;
    let value = &input[..i];
    *input = &input[i + 1..];
    Ok(value)
}

pub(super) fn inspect(scan: &Scan<'_>, mut input: &[u8]) -> Result<(), End> {
    if input.is_empty() {
        return Ok(());
    }
    let mut files = Vec::new();
    while input.starts_with(b":") {
        let meta = field(&mut input)?;
        let mut words = meta[1..].split(|b| *b == b' ');
        let modes = [words.next(), words.next()];
        for mode in modes {
            if !matches!(
                mode,
                Some(b"000000" | b"100644" | b"100755" | b"120000" | b"160000")
            ) {
                return Err(scan_error());
            }
        }
        object(words.next(), scan.id)?;
        object(words.next(), scan.id)?;
        if !matches!(words.next(), Some(b"A" | b"M" | b"D")) || words.next().is_some() {
            return Err(scan_error());
        }
        let path = field(&mut input)?;
        if path.is_empty() {
            return Err(scan_error());
        }
        scan.record(Some(path), None, path)?;
        files.push(File {
            path,
            gitlink: modes.contains(&Some(&b"160000"[..])),
            counts: None,
        });
    }
    for f in &mut files {
        let mut stats = field(&mut input)?.splitn(3, |b| *b == b'\t');
        let plus = stats.next().ok_or_else(scan_error)?;
        let minus = stats.next().ok_or_else(scan_error)?;
        // Even with --text, numstat can say binary. Require actual hunks then.
        if (plus, minus) != (b"-", b"-") {
            f.counts = Some((number(plus)?, number(minus)?));
        }
        if stats.next() != Some(f.path) {
            return Err(scan_error());
        }
    }
    if files.is_empty() || !field(&mut input)?.is_empty() || !input.ends_with(b"\n") {
        return Err(scan_error());
    }
    let mut lines = input[..input.len() - 1].split(|b| *b == b'\n').peekable();
    for f in files {
        if !lines.next().is_some_and(|l| l.starts_with(b"diff --git ")) {
            return Err(scan_error());
        }
        let (mut added, mut deleted) = (0, 0);
        let mut in_patch = false;
        while let Some(&line) = lines.peek() {
            if line.starts_with(b"diff --git ") {
                break;
            }
            lines.next();
            if !line.starts_with(b"@@ ") {
                if in_patch
                    || ![
                        b"index ".as_slice(),
                        b"--- ",
                        b"+++ ",
                        b"new file mode ",
                        b"deleted file mode ",
                        b"old mode ",
                        b"new mode ",
                    ]
                    .iter()
                    .any(|p| line.starts_with(p))
                {
                    return Err(scan_error());
                }
                continue;
            }
            in_patch = true;
            let mut words = line[3..].split(|b| *b == b' ');
            let (_, mut old) = span(words.next().ok_or_else(scan_error)?, b'-')?;
            let (mut row, mut new) = span(words.next().ok_or_else(scan_error)?, b'+')?;
            if words.next() != Some(b"@@") || old == 0 && new == 0 {
                return Err(scan_error());
            }
            while old > 0 || new > 0 {
                let data = lines.next().ok_or_else(scan_error)?;
                match data.first() {
                    Some(b'+') if new > 0 => {
                        if !f.gitlink {
                            scan.record(Some(f.path), Some(row), &data[1..])?;
                        }
                        added += 1;
                        new -= 1;
                        row += 1;
                    }
                    Some(b'-') if old > 0 => {
                        deleted += 1;
                        old -= 1;
                    }
                    Some(b' ') if old > 0 && new > 0 => {
                        old -= 1;
                        new -= 1;
                        row += 1;
                    }
                    _ => return Err(scan_error()),
                }
                lines.next_if(|l| l.starts_with(b"\\ "));
            }
        }
        if f.counts
            .map_or(!in_patch, |expected| (added, deleted) != expected)
        {
            return Err(scan_error());
        }
    }
    if lines.next().is_some() {
        return Err(scan_error());
    }
    Ok(())
}
