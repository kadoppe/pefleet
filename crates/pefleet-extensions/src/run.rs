//! Other programs. Nothing else in this crate starts one.
//!
//! What they print comes through pipes, so nothing is left behind if pefleet ends this program in the middle. It tells the
//! whole process group to end, and so these programs too.

use std::ffi::{OsStr, OsString};
use std::io::{self, Read, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

/// How long the last words of a program may take to arrive after its end
const LAST_WORDS: Duration = Duration::from_millis(500);

/// What a program has said
pub struct Output {
    /// The exit code. `None` if a signal has ended the program
    pub code: Option<i32>,
    pub out: Vec<u8>,
    pub err: String,
    /// Has it got all of its input? If not, its answer is about something else, but it may say why it has stopped.
    pub has_read_all: bool,
}

impl Output {
    pub fn succeeded(&self) -> bool {
        self.code == Some(0)
    }
}

/// Run a program to its end, without any input. It fails only if the program cannot be started or read.
pub fn output(program: &OsStr, args: &[&str]) -> io::Result<Output> {
    output_of(program, args, &[], b"")
}

/// The same with more variables, and with something to read
///
/// The program can leave another one behind that keeps the standard error open, such as an agent for a login. Nobody waits
/// for that one, so this is not `Command::output`.
pub fn output_of(
    program: &OsStr,
    args: &[impl AsRef<OsStr>],
    set: &[(&str, OsString)],
    input: &[u8],
) -> io::Result<Output> {
    output_without(program, args, &[], set, input)
}

/// The same, without some of the variables of this program
pub fn output_without(
    program: &OsStr,
    args: &[impl AsRef<OsStr>],
    unset: &[&str],
    set: &[(&str, OsString)],
    input: &[u8],
) -> io::Result<Output> {
    let mut command = Command::new(program);
    for name in unset {
        command.env_remove(name);
    }
    command.args(args).envs(set.iter().cloned());
    command.stdin(match input {
        [] => Stdio::null(),
        _ => Stdio::piped(),
    });
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn()?;

    // Beside reading, because the program can wait until somebody reads what it says.
    let writer = child.stdin.take().map(|mut stdin| {
        let input = input.to_vec();
        thread::spawn(move || stdin.write_all(&input))
    });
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
    let code = child.wait()?.code();
    let has_read_all = writer.is_none_or(|writer| matches!(writer.join(), Ok(Ok(()))));

    let end = Instant::now() + LAST_WORDS;
    let left = || end.saturating_duration_since(Instant::now());
    let mut err = Vec::new();
    while let Ok(part) = parts.recv_timeout(left()) {
        err.extend(part);
    }
    Ok(Output {
        code,
        out,
        err: String::from_utf8_lossy(&err).into(),
        has_read_all,
    })
}

/// Several programs at the same time, without input. One that has not ended after `ticks` waits as long as `tick` says is
/// ended, and has no exit code then. Each wait is one of the program `sleep`.
///
/// Whatever they print is read while they run, since a program waits when nobody reads it.
pub fn all_within(
    program: &OsStr,
    calls: &[Vec<String>],
    tick: &OsStr,
    ticks: u32,
) -> Vec<io::Result<Output>> {
    let start = |args: &Vec<String>| Running::start(program, args);
    let mut running: Vec<io::Result<Running>> = calls.iter().map(start).collect();
    for _ in 0..ticks {
        let mut have_ended = true;
        for one in running.iter_mut().flatten() {
            have_ended &= one.has_ended();
        }
        if have_ended {
            break;
        }
        sleep(tick);
    }
    let finish = |one: io::Result<Running>| one.and_then(Running::finish);
    running.into_iter().map(finish).collect()
}

/// A program that runs, and what it has printed until now
struct Running {
    child: Child,
    out: Receiver<Vec<u8>>,
    err: Receiver<Vec<u8>>,
    ended: Option<ExitStatus>,
}

impl Running {
    fn start(program: &OsStr, args: &[String]) -> io::Result<Self> {
        let mut command = Command::new(program);
        command.args(args).stdin(Stdio::null());
        let mut child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let out = parts_of(child.stdout.take());
        let err = parts_of(child.stderr.take());
        Ok(Running {
            child,
            out,
            err,
            ended: None,
        })
    }

    fn has_ended(&mut self) -> bool {
        if self.ended.is_none() {
            self.ended = self.child.try_wait().ok().flatten();
        }
        self.ended.is_some()
    }

    /// What it has said, after it has been ended if it still runs. Something that it has left behind can keep its output
    /// open, so only its last words count, also when it has ended by itself. What it printed before is in them.
    fn finish(mut self) -> io::Result<Output> {
        let has_ended = self.has_ended();
        if !has_ended {
            let _ = self.child.kill();
        }
        let status = self.child.wait()?;
        let out = last_words(&self.out);
        Ok(Output {
            code: status.code().filter(|_| has_ended),
            out,
            err: String::from_utf8_lossy(&last_words(&self.err)).into(),
            has_read_all: true,
        })
    }
}

/// What comes through a pipe, in parts, until it is closed
fn parts_of(pipe: Option<impl Read + Send + 'static>) -> Receiver<Vec<u8>> {
    let (send, parts) = mpsc::channel();
    if let Some(mut pipe) = pipe {
        thread::spawn(move || {
            let mut part = [0; 4096];
            while let Ok(length @ 1..) = pipe.read(&mut part) {
                let _ = send.send(part[..length].to_vec());
            }
        });
    }
    parts
}

/// What arrives until the pipe is closed, or until the program has had time enough after its end
fn last_words(parts: &Receiver<Vec<u8>>) -> Vec<u8> {
    let end = Instant::now() + LAST_WORDS;
    let left = || end.saturating_duration_since(Instant::now());
    let mut words = Vec::new();
    while let Ok(part) = parts.recv_timeout(left()) {
        words.extend(part);
    }
    words
}

/// The ID of this process
pub fn me() -> u32 {
    std::process::id()
}

/// Does the process with this ID run? As `kill -0` says, one of another user does not, nor does something that is no ID.
pub fn runs(pid: &str) -> bool {
    let Ok(pid) = pid.parse::<i32>() else {
        return false;
    };
    // SAFETY: kill touches no memory, and with 0 it sends nothing.
    unsafe { libc::kill(pid, 0) == 0 }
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
    fn a_process_that_has_ended_does_not_run() {
        assert!(runs(&me().to_string()));
        let mut ended = Command::new("true").spawn().unwrap();
        let pid = ended.id().to_string();
        ended.wait().unwrap();
        assert!(!runs(&pid) && !runs("") && !runs("x"));
    }

    #[test]
    fn nobody_waits_for_what_a_program_leaves_behind() {
        let begin = Instant::now();
        let said = sh("sleep 20 </dev/null >/dev/null & echo out; echo err >&2; exit 3");
        assert!(begin.elapsed() < Duration::from_secs(10));
        assert_eq!(
            (said.code, &*said.out, &*said.err),
            (Some(3), &b"out\n"[..], "err\n")
        );
    }

    #[test]
    fn a_program_can_say_much_in_both_ways() {
        let much = "head -c 300000 /dev/zero";
        let said = sh(&format!("{much} >&2; {much}; {much} >&2"));
        assert_eq!((said.out.len(), said.err.len()), (300_000, 600_000));
        assert!(said.succeeded());
    }

    #[test]
    fn it_is_known_whether_a_program_has_got_all_of_its_input() {
        let much = vec![b'x'; 300_000];
        let with = |text| output_of(OsStr::new("sh"), &["-c", text], &[], &much).unwrap();
        let all = with("cat");
        assert_eq!((all.out, all.has_read_all), (much.clone(), true));
        let some = with("head -c 1 >/dev/null; echo why >&2; exit 2");
        assert_eq!((some.code, &*some.err), (Some(2), "why\n"));
        assert!(!some.has_read_all);
        assert!(sh("exit 0").has_read_all);
    }

    #[test]
    fn a_program_can_be_started_without_a_variable() {
        let set = [("ONE", OsString::from("1"))];
        let said = output_without(
            OsStr::new("sh"),
            &["-c", "echo ${HOME-none} $ONE"],
            &["HOME"],
            &set,
            b"",
        );
        assert_eq!(said.unwrap().out, b"none 1\n");
    }

    #[test]
    fn programs_that_run_together_end_in_time() {
        let calls = [
            vec!["-c".into(), "head -c 300000 /dev/zero; echo err >&2".into()],
            vec!["-c".into(), "echo before; exec sleep 30".into()],
            vec!["-c".into(), "exit 3".into()],
            vec![
                "-c".into(),
                "sleep 30 </dev/null 2>&1 & echo left; exit 0".into(),
            ],
        ];
        let begin = Instant::now();
        let said = all_within(OsStr::new("sh"), &calls, OsStr::new("0.01"), 50);
        assert!(begin.elapsed() < Duration::from_secs(10));
        let said: Vec<Output> = said.into_iter().map(Result::unwrap).collect();
        assert_eq!((said[0].code, said[0].out.len()), (Some(0), 300_000));
        assert_eq!(said[0].err, "err\n");
        assert_eq!((said[1].code, &*said[1].out), (None, &b"before\n"[..]));
        assert_eq!(said[2].code, Some(3));
        assert_eq!((said[3].code, &*said[3].out), (Some(0), &b"left\n"[..]));
        let none = all_within(
            OsStr::new("/no/such/program"),
            &calls[..1],
            OsStr::new("0"),
            1,
        );
        assert!(none[0].is_err());
    }

    #[test]
    fn a_program_that_a_signal_has_ended_has_no_exit_code() {
        let said = sh("kill -KILL $$");
        assert_eq!((said.code, said.succeeded()), (None, false));
    }
}
