//! The terminals that pefleet knows. A new one is a driver with a [`Kind`] and a line in [`KINDS`].

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use super::program::Program;
use super::{Limits, Terminal};
use crate::values::Values;

/// In the order in which people read them
pub const KINDS: &[Kind] = &[
    super::herdr::KIND, // the default
    super::rex::KIND,
    super::tmux::KIND,
    super::orca::KIND,
];

/// What there is to know about a terminal before anybody uses it
pub struct Kind {
    /// What settings and the queue call it
    pub name: &'static str,
    /// The settings that only this terminal has, with their defaults
    pub settings: &'static [(&'static str, &'static str)],
    /// The variables by which a program knows that it runs in this terminal. One that ends with `_` stands for all
    /// that begin with it.
    pub marks: &'static [&'static str],
    /// Only `settings.rs` calls this. An error names the setting that is wrong. It is asked for when the settings are
    /// loaded, and must not come up later: so never fail because of the environment or a file, which can change.
    pub build: fn(&Needs) -> Result<Box<dyn Terminal>, String>,
}

/// What a terminal can be made from. It takes what it needs.
pub struct Needs<'a> {
    pub values: Values<'a>,
    /// The environment of this process, with what `pefleet.conf` exports
    pub environment: &'a BTreeMap<OsString, OsString>,
    /// `PEFLEET_HOME`
    pub home: &'a Path,
    /// Where paths in the settings start
    pub cwd: &'a Path,
    /// Where the workers report, each in a directory under the ID of its goal
    pub workers: &'a Path,
    /// pefleet itself, for programs that have to call it
    pub executable: &'a Path,
    /// Set when pefleet is told to end
    pub stop: Option<&'static AtomicBool>,
}

impl Needs<'_> {
    /// The program that a setting names
    pub fn program(&self, setting: &str) -> Program {
        Program::new(self.values.path(setting))
    }

    /// The same for that of the terminal itself. It may start a server, which would pass this variable on to places that
    /// are none of the sandbox.
    pub fn terminal(&self, setting: &str) -> Program {
        let mut program = self.program(setting);
        program.env.push(("PEFLEET_SANDBOX".into(), None));
        program
    }

    pub fn limits(&self) -> Limits {
        Limits::new(self.home.into())
    }
}

pub fn find(name: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|kind| kind.name == name)
}

/// The names of all terminals, for a person
pub fn names(between: &str) -> String {
    let names: Vec<&str> = KINDS.iter().map(|kind| kind.name).collect();
    names.join(between)
}

/// Does this variable say that a program runs in one of the terminals?
pub fn is_mark(variable: &str) -> bool {
    let mut marks = KINDS.iter().flat_map(|kind| kind.marks);
    marks.any(|mark| variable == *mark || mark.ends_with('_') && variable.starts_with(mark))
}
