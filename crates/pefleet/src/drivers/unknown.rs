//! An agent about which nothing is known: neither how it is called nor what it records. Herdr and Rex can still run it,
//! and pefleet then works without a transcript. It is never run here, because nobody knows what it would do.

use std::path::{Path, PathBuf};

use super::program::Program;
use super::{
    Act, Background, Build, Harness, LaunchSpec, Login, Look, Mark, Permit, Probe, not_found,
};

pub struct UnknownAgent {
    /// The kind for Herdr, and the command for Rex.
    pub kind: String,
    /// Arguments for every agent of this kind, separated by blanks.
    pub args: String,
}

impl Harness for UnknownAgent {
    /// For Herdr, its kind need not be the name of a program.
    fn look(&self, _probe: &Probe) -> Look {
        let kind = &self.kind;
        let place = match Program::new(kind).find() {
            Some(path) => format!("it is at {}", path.display()),
            None => not_found(kind),
        };
        Look::Unclear(format!(
            "the agent {kind}: pefleet knows only Claude Code and Codex CLI ({place}). See whether your terminal can start it"
        ))
    }

    fn login(&self, _dir: &Path, _main: Option<&Path>, _own_args: &str, _probe: &Probe) -> Login {
        Login::Unknown
    }

    fn to_look_at(&self, dir: &Path, _login: &Login) -> String {
        format!(
            "login, trust and permissions of the agent: start {} once by hand in {}, and see whether it asks anything",
            self.kind,
            dir.display()
        )
    }

    /// Nobody knows what a permission would mean to it, or whether it would take settings.
    fn launch(&self, own_args: Option<&str>, _allowed: &[Permit]) -> LaunchSpec {
        let own = own_args.unwrap_or_default().split_whitespace();
        let words = self.args.split_whitespace().chain(own);
        LaunchSpec {
            kind: self.kind.clone(),
            args: words.map(String::from).collect(),
            settings: None,
            reports: false,
        }
    }

    fn build(&self) -> Option<Build> {
        Build::of(&Program::new(&self.kind))
    }

    /// Only a program that has changed tells it, because this one is never run.
    fn is_in_flux(&self, before: Option<&Build>, _probe: &Probe) -> bool {
        self.build().as_ref() != before
    }

    fn session(&self, _dir: &Path, _token: &str, _known: Option<&Path>) -> Option<PathBuf> {
        None
    }

    fn last_record(&self, _session: &Path) -> Option<i64> {
        None
    }

    fn open_calls(&self, _session: &Path) -> Vec<String> {
        Vec::new()
    }

    fn activity(&self, _session: &Path, from: Mark, _texts: bool) -> (Vec<Act>, Mark) {
        (Vec::new(), from)
    }

    fn awaits_model(&self, _session: &Path) -> bool {
        false
    }

    fn background(&self, _session: &Path) -> Background {
        Background::default()
    }
}
