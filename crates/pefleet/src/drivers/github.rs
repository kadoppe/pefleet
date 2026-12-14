//! The GitHub CLI. pefleet itself does not use it, but the checks and watchers that come with it do.

use super::program::{End, Program};
use super::{Look, Probe, Tool, last_words, not_found, with_version};

pub struct Gh {
    pub program: Program,
}

impl Tool for Gh {
    fn missing(&self) -> Option<String> {
        self.program.missing()
    }

    /// Is it there and logged in? The question is about the accounts in use. It fails if one of them has trouble, on
    /// any host.
    fn look(&self, probe: &Probe) -> Look {
        let name = self.program.path.to_string_lossy();
        if self.program.find().is_none() {
            let repair = "install the GitHub CLI (https://cli.github.com), then: gh auth login";
            return Look::obstacle(not_found(&name), repair);
        }
        let ask = |words: &[&str]| self.program.limited(words, probe);
        let (mut end, mut answer) = ask(&["auth", "status", "--active"]);
        if answer.contains("unknown flag") {
            (end, answer) = ask(&["auth", "status"]);
        }
        match end {
            End::Exited(0) => Look::Fine(with_version("gh", &self.program, &["--version"], probe)),
            // Without an answer from GitHub, a check asks again later, so nothing is stopped for good.
            End::Exited(_) if !unreachable(&answer) => Look::obstacle(
                format!("gh is not ready: {}", trouble(&answer)),
                "see what `gh auth status` says. To log in: gh auth login",
            ),
            _ => Look::Unclear(
                "whether gh is logged in, because GitHub did not answer. See: gh auth status"
                    .into(),
            ),
        }
    }
}

fn unreachable(answer: &str) -> bool {
    let answer = answer.to_lowercase();
    ["error connecting", "timeout"]
        .iter()
        .any(|sign| answer.contains(sign))
}

/// The line about an account with trouble begins with a cross. What follows it is only advice.
fn trouble(answer: &str) -> String {
    let mut lines = answer.lines().map(str::trim);
    let cross = lines.find_map(|line| line.strip_prefix("X "));
    cross.map_or_else(|| last_words(answer), last_words)
}
