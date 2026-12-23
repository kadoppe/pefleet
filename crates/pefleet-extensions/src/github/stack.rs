//! What the watcher and the follower can tell about a stack after a merge.

use serde::Deserialize;

#[derive(Debug, Deserialize, PartialEq)]
pub struct Diff {
    additions: Option<u32>,
    deletions: Option<u32>,
}

impl Diff {
    pub fn lines(&self) -> Option<u64> {
        Some(u64::from(self.additions?) + u64::from(self.deletions?))
    }

    /// Ignore small edits and ordinary fluctuations in a large pull request.
    pub fn warning(&self, number: u64, before: Option<u64>) -> Option<String> {
        let (before, now) = (before?, self.lines()?);
        (now.saturating_sub(before) >= 100 && now >= before.saturating_mul(2)).then(|| {
            format!("#{number} went from {before} to {now} changed lines after a merge below it. Check its base and diff before merging")
        })
    }
}
