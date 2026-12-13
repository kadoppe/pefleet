//! The GitHub CLI. pefleet itself does not use it, but the checks and watchers that come with it do.

use super::program::{End, Program};
use super::{Look, Probe, Tool, last_words, not_found, with_version};

pub struct Gh {
    pub program: Program,
}

impl Tool for Gh {
    /// Is it there and logged in? It fails if the login for any host has trouble, and its answer says for which.
    fn look(&self, probe: &Probe) -> Look {
        let name = self.program.path.to_string_lossy();
        if self.program.find().is_none() {
            let repair = "install the GitHub CLI (https://cli.github.com), then: gh auth login";
            return Look::obstacle(not_found(&name), repair);
        }
        match self.program.limited(&["auth", "status", "--active"], probe) {
            (End::Exited(0), _) => {
                Look::Fine(with_version("gh", &self.program, &["--version"], probe))
            }
            (End::Exited(_), answer) => Look::obstacle(
                format!("gh is not ready: {}", last_words(&answer)),
                "gh auth login, and see: gh auth status",
            ),
            _ => Look::Unclear(
                "gh did not say in time whether it is logged in. See: gh auth status".into(),
            ),
        }
    }
}
