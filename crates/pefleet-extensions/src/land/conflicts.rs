//! Without a human review, a resolution may only combine what each side did.
use super::{Land, lines, trim};
use crate::answer::End;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

struct Merge<'a> {
    land: &'a Land,
    top: &'a OsStr,
    fork: &'a str,
    approved: &'a str,
    stages: &'a [u8],
}

impl Land {
    pub(super) fn unproven<'a>(
        &self,
        approved: &str,
        conflicts: &'a [u8],
    ) -> Result<Vec<&'a [u8]>, End> {
        let top = self.git.read(args!["rev-parse", "--show-toplevel"])?;
        let bases = self
            .git
            .read(args!["merge-base", "--all", approved, self.trunk])?;
        let stages = self.git.ask(args![
            "-c",
            "core.quotePath=false",
            "merge-tree",
            "--write-tree",
            "--no-messages",
            approved,
            self.trunk
        ])?;
        if !matches!(stages.code, Some(0 | 1)) || trim(&stages.out).is_empty() {
            return Err(End::No);
        }
        let merge = Merge {
            land: self,
            top: OsStr::from_bytes(trim(&top)),
            fork: std::str::from_utf8(trim(&bases)).map_err(|_| End::No)?,
            approved,
            stages: &stages.out,
        };
        let mut fresh = Vec::new();
        for file in lines(conflicts) {
            if file.starts_with(b"\"")
                || merge.fork.contains('\n')
                || !merge.known(OsStr::from_bytes(file))?
            {
                fresh.push(file);
            }
        }
        Ok(fresh)
    }
}

impl Merge<'_> {
    fn known(&self, file: &OsStr) -> Result<bool, End> {
        let mut modes = [None; 4];
        let mut expected = Vec::new();
        let trunk = self.land.trunk.as_str();
        let work = self.land.work.as_str();
        for (i, id) in [self.fork, self.approved, trunk, work]
            .into_iter()
            .enumerate()
        {
            let entry = self.land.git.read(args![
                "-C",
                self.top,
                "--literal-pathspecs",
                "ls-tree",
                id,
                "--",
                file
            ])?;
            if entry.is_empty() {
                continue;
            }
            let header = entry.split(|b| *b == b'\t').next().ok_or(End::No)?;
            let header = std::str::from_utf8(header).map_err(|_| End::No)?;
            let mut fields = header.split_ascii_whitespace();
            let (Some(mode @ ("100644" | "100755")), Some("blob"), Some(object)) =
                (fields.next(), fields.next(), fields.next())
            else {
                return Ok(false);
            };
            if self
                .land
                .git
                .stream(args!["cat-file", "blob", object], contains_nul)?
            {
                return Ok(false);
            }
            modes[i] = Some(mode == "100755");
            if i < 3 {
                expected.push(format!("{mode} {object} {}", i + 1));
            }
        }

        // After a rename, the entries under this name alone can tell a different story.
        let actual = lines(self.stages).filter_map(|line| {
            let tab = line.iter().position(|b| *b == b'\t')?;
            (&line[tab + 1..] == file.as_bytes()).then_some(&line[..tab])
        });
        if !actual.eq(expected.iter().map(String::as_bytes)) {
            return Ok(false);
        }
        let [base, a, b, result] = modes;
        let kept = |one, other| result == one || (other != base && result == other);
        if !kept(a, b) || !kept(b, a) {
            return Ok(false);
        }
        Ok(self.subset(file, self.fork, self.approved, trunk, work)?
            && self.subset(file, self.fork, trunk, self.approved, work)?)
    }

    /// Every signed line in the second diff must occur at least as often in the first.
    fn subset(&self, file: &OsStr, a: &str, b: &str, c: &str, d: &str) -> Result<bool, End> {
        let diff = |from: &str, to: &str| {
            self.land.git.read(args![
                "-C",
                self.top,
                "--literal-pathspecs",
                "diff-tree",
                "-p",
                "-U0",
                "--text",
                "--minimal",
                "--no-color",
                "--no-textconv",
                "--no-ext-diff",
                "--no-renames",
                from,
                to,
                "--",
                file
            ])
        };
        let first = diff(a, b)?;
        let mut available = HashMap::<&[u8], usize>::new();
        for line in changes(&first) {
            *available.entry(line).or_default() += 1;
        }
        for line in changes(&diff(c, d)?) {
            let Some(count) = available.get_mut(line) else {
                return Ok(false);
            };
            if *count == 0 {
                return Ok(false);
            }
            *count -= 1;
        }
        Ok(true)
    }
}

fn changes(diff: &[u8]) -> impl Iterator<Item = &[u8]> {
    lines(diff)
        .skip_while(|line| !line.starts_with(b"@@"))
        .filter(|line| matches!(line.first(), Some(b'+' | b'-')))
}

/// Drain even a binary blob so that Git can finish and report errors.
fn contains_nul(input: &mut dyn std::io::Read) -> std::io::Result<bool> {
    let mut buffer = [0; 8192];
    let mut found = false;
    loop {
        let n = input.read(&mut buffer)?;
        if n == 0 {
            return Ok(found);
        }
        found |= buffer[..n].contains(&0);
    }
}
