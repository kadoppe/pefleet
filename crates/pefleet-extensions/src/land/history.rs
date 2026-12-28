//! Which commits from other goals would come along, even if already in the approval?
use super::{Land, lines, some, trim};
use crate::answer::End;
use crate::world::World;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};

impl Land {
    fn sources(&self, world: &World) -> Result<Vec<String>, End> {
        let base = self.git.commit(&world.start().unwrap_or_default())?;
        let from = base.as_ref().unwrap_or(&self.trunk);
        let merges = self.git.read(args![
            "rev-list",
            "--merges",
            "--first-parent",
            "--parents",
            format!("{from}..{}", self.work)
        ])?;
        let mut sources: Vec<_> = base.into_iter().collect();
        for line in std::str::from_utf8(&merges).map_err(|_| End::No)?.lines() {
            sources.extend(line.split_ascii_whitespace().skip(2).map(str::to_owned));
        }
        Ok(sources)
    }

    pub(super) fn history(&self, world: &World, mut look: super::Look) -> Result<(), End> {
        let sources = self.sources(world)?;
        let mut rejected = Vec::new();
        let mut theirs = Vec::new();
        if !sources.is_empty() {
            let mut known = vec![self.trunk.clone()];
            // Remote tracking refs can only explain more commits. If listing
            // remotes fails, the unexplained commits still require a person.
            for remote in lines(&self.git.ask(args!["remote"])?.out) {
                let name = OsString::from_vec(message!(
                    "refs/remotes/",
                    OsStr::from_bytes(remote),
                    "/",
                    &self.target
                ));
                if let Some(id) = self.git.commit(&name)? {
                    known.push(id);
                }
            }
            let foreign = |excluded: &[String]| {
                let mut args = vec![
                    "-c",
                    "log.showSignature=false",
                    "log",
                    "--no-merges",
                    "--format=%h %s",
                ];
                args.extend(sources.iter().map(String::as_str));
                args.push("--not");
                args.extend(known.iter().chain(excluded).map(String::as_str));
                self.git
                    .read(&args.into_iter().map(OsStr::new).collect::<Vec<_>>())
            };
            let all = foreign(&[])?;
            let bases = world.rejected_bases();
            let mut starts = Vec::new();
            for line in lines(bases.as_bytes()) {
                let mut words = line
                    .split(|c| matches!(c, b' ' | b'\t'))
                    .filter(|w| !w.is_empty());
                let (Some(goal), Some(start)) = (words.next(), words.next()) else {
                    continue;
                };
                let Some(id) = self.git.commit(OsStr::from_bytes(start))? else {
                    continue;
                };
                if foreign(std::slice::from_ref(&id))? != all {
                    rejected.push(goal);
                    starts.push(id);
                }
            }
            let rest = if starts.is_empty() {
                all
            } else {
                let rest = foreign(&starts)?;
                let other: std::collections::HashSet<_> = lines(&rest).collect();
                theirs = lines(&all)
                    .filter(|line| !other.contains(line))
                    .map(<[u8]>::to_vec)
                    .collect();
                rest
            };
            if !trim(&rest).is_empty() {
                look.message.extend(message!(
                    " It would also bring commits that are not from this goal and not on ",
                    &self.target,
                    ": ",
                    some(&lines(&rest).collect::<Vec<_>>()),
                    "."
                ));
            }
            return self.ask_again(world, look, &rejected.join(&b", "[..]), &theirs);
        }
        self.ask_again(world, look, &[], &[])
    }

    fn ask_again(
        &self,
        world: &World,
        look: super::Look,
        rejected: &[u8],
        theirs: &[Vec<u8>],
    ) -> Result<(), End> {
        if look.message.is_empty() && rejected.is_empty() {
            return Ok(());
        }
        let parked = world.status().is_some_and(|s| s == "park");
        if self
            .files
            .shown(parked, &self.work, &self.trunk, rejected)?
        {
            return Ok(());
        }
        let mut why = if rejected.is_empty() {
            b"Look again, then accept (at a gate: approve) or reject.".to_vec()
        } else {
            let names = OsStr::from_bytes(rejected);
            let commits = some(&theirs.iter().map(Vec::as_slice).collect::<Vec<_>>());
            message!(
                &self.target,
                " would get rejected work: this goal started from ",
                names,
                ", which was rejected later. Use: pefleet reject ",
                &self.goal,
                " \"Fit your work to the new ",
                names,
                "\" --to impl. Approve it when the new ",
                names,
                " has landed. If that is no way out, have the old work reverted, then accept. accept lands these commits: ",
                commits,
                "."
            )
        };
        if let Some(dir) = world.check_observation_dir() {
            let reason = look.reason.unwrap_or(if rejected.is_empty() {
                "foreign_commits"
            } else {
                "rejected_work"
            });
            let _ = std::fs::create_dir(dir.join(reason));
        }
        why.extend(look.message);
        Err(End::Person(why))
    }
}
