//! Other programs. Nothing else in this crate starts one.
//!
//! What they print comes through pipes, so nothing is left behind if pefleet ends this program in the middle. It tells the
//! whole process group to end, and so these programs too.

use std::ffi::OsStr;
use std::io;
use std::process::{Command, Stdio};

/// What a program has said, and whether it has succeeded
pub struct Output {
    pub succeeded: bool,
    pub out: Vec<u8>,
    pub err: String,
}

/// Run a program to its end, without any input. It fails only if the program cannot be started.
pub fn output(program: &OsStr, args: &[&str]) -> io::Result<Output> {
    let mut command = Command::new(program);
    let output = command.args(args).stdin(Stdio::null()).output()?;
    Ok(Output {
        succeeded: output.status.success(),
        out: output.stdout,
        err: String::from_utf8_lossy(&output.stderr).into(),
    })
}

/// Wait as long as a setting says, in any form that the program `sleep` knows, such as `0.5` or `1m`. If it knows this one
/// not, it says so to the standard error, and nobody waits.
pub fn sleep(time: &OsStr) {
    let _ = Command::new("sleep").arg(time).status();
}
