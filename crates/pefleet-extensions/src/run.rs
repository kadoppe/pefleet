//! Other programs. Nothing else in this crate starts one.
//!
//! What they print comes through pipes, so nothing is left behind if pefleet ends this program in the middle. It tells the
//! whole process group to end, and so these programs too.

use std::ffi::OsStr;
use std::io::{self, Read};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// How long the last words of a program may take to arrive after its end
const LAST_WORDS: Duration = Duration::from_millis(500);

/// What a program has said, and whether it has succeeded
pub struct Output {
    pub succeeded: bool,
    pub out: Vec<u8>,
    pub err: String,
}

/// Run a program to its end, without any input. It fails only if the program cannot be started or read.
///
/// The program can leave another one behind that keeps the standard error open, such as an agent for a login. Nobody waits
/// for that one, so this is not `Command::output`.
pub fn output(program: &OsStr, args: &[&str]) -> io::Result<Output> {
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null());
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn()?;

    let (send, parts) = mpsc::channel();
    if let Some(mut stderr) = child.stderr.take() {
        thread::spawn(move || {
            let mut part = [0; 4096];
            while let Ok(length @ 1..) = stderr.read(&mut part) {
                let _ = send.send(part[..length].to_vec());
            }
        });
    }
    let mut out = Vec::new();
    if let Some(mut stdout) = child.stdout.take() {
        stdout.read_to_end(&mut out)?;
    }
    let succeeded = child.wait()?.success();

    let end = Instant::now() + LAST_WORDS;
    let left = || end.saturating_duration_since(Instant::now());
    let mut err = Vec::new();
    while let Ok(part) = parts.recv_timeout(left()) {
        err.extend(part);
    }
    Ok(Output {
        succeeded,
        out,
        err: String::from_utf8_lossy(&err).into(),
    })
}

/// Wait as long as a setting says, in any form that the program `sleep` knows, such as `0.5` or `1m`. If it knows this one
/// not, it says so to the standard error, and nobody waits.
pub fn sleep(time: &OsStr) {
    let _ = Command::new("sleep").arg(time).status();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(text: &str) -> Output {
        output(OsStr::new("sh"), &["-c", text]).unwrap()
    }

    #[test]
    fn nobody_waits_for_what_a_program_leaves_behind() {
        let begin = Instant::now();
        let said = sh("sleep 20 </dev/null >/dev/null & echo out; echo err >&2; exit 3");
        assert!(begin.elapsed() < Duration::from_secs(10));
        assert_eq!(
            (said.succeeded, &*said.out, &*said.err),
            (false, &b"out\n"[..], "err\n")
        );
    }

    #[test]
    fn a_program_can_say_much_in_both_ways() {
        let much = "head -c 300000 /dev/zero";
        let said = sh(&format!("{much} >&2; {much}; {much} >&2"));
        assert_eq!((said.out.len(), said.err.len()), (300_000, 600_000));
        assert!(said.succeeded);
    }
}
