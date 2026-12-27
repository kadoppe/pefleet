//! Other programs. Nothing else in this crate starts one.
//!
//! What they print comes through pipes, so nothing is left behind if pefleet ends this program in the middle. It tells the
//! whole process group to end, and so these programs too. The one exception is a server that a program starts in a group
//! of its own, as crit does: whoever has learnt its ID ends it with [`end`], and [`listen`] lets this program do that after
//! a signal.

use std::ffi::{OsStr, OsString};
use std::io::{self, Read, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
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

/// Private inspections need a complete answer within the limit. Even a warning
/// invalidates the result. Drain stderr without retaining any of its contents.
pub fn quiet_output(
    program: &str,
    args: &[OsString],
    set: &[(&str, OsString)],
    limit: u64,
) -> Option<Vec<u8>> {
    let mut child = Command::new(program)
        .args(args)
        .envs(set.iter().cloned())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let mut err = child.stderr.take().expect("piped stderr");
    let warnings = thread::spawn(move || io::copy(&mut err, &mut io::sink()));
    let mut bytes = Vec::new();
    let read = child
        .stdout
        .take()
        .expect("piped stdout")
        .take(limit + 1)
        .read_to_end(&mut bytes);
    let status = child.wait();
    let silent = matches!(warnings.join(), Ok(Ok(0)));
    (silent && status.ok()?.success() && read.ok()? as u64 <= limit).then_some(bytes)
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

/// Run a program to its end, without input and without some of the variables of this program, and give what it prints on
/// both of its outputs together, in the order in which it printed it, as `2>&1` does. That is in `out`.
pub fn output_together(
    program: &OsStr,
    args: &[impl AsRef<OsStr>],
    unset: &[&str],
    set: &[(&str, OsString)],
) -> io::Result<Output> {
    let (mut reader, writer) = io::pipe()?;
    let mut command = Command::new(program);
    for name in unset {
        command.env_remove(name);
    }
    command.args(args).envs(set.iter().cloned());
    command.stdin(Stdio::null());
    command.stdout(writer.try_clone()?).stderr(writer);
    let mut child = command.spawn()?;
    // Otherwise the end of the pipe that writes would stay open here, and the reading would never end.
    drop(command);
    let mut out = Vec::new();
    reader.read_to_end(&mut out)?;
    let code = child.wait()?.code();
    Ok(Output {
        code,
        out,
        err: String::new(),
        has_read_all: true,
    })
}

/// A program that goes on in the background, while this one reads what it says on its standard error. Its standard output
/// goes nowhere.
pub struct Background {
    child: Child,
    parts: Receiver<Vec<u8>>,
    said: Vec<u8>,
    ended: bool,
}

/// Start a program in the background, without input.
pub fn background(program: &OsStr, args: &[impl AsRef<OsStr>]) -> io::Result<Background> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    let mut child = command.stderr(Stdio::piped()).spawn()?;
    let parts = parts_of(child.stderr.take());
    Ok(Background {
        child,
        parts,
        said: vec![],
        ended: false,
    })
}

impl Background {
    /// What it has said on its standard error until now
    pub fn said(&mut self) -> &[u8] {
        while let Ok(part) = self.parts.try_recv() {
            self.said.extend(part);
        }
        &self.said
    }

    pub fn has_ended(&mut self) -> bool {
        if !self.ended {
            self.ended = self.child.try_wait().ok().flatten().is_some();
        }
        self.ended
    }

    /// Tell it to end, and kill it if it has not ended after this time.
    pub fn end(&mut self, patience: Duration) {
        if self.has_ended() {
            return;
        }
        let Ok(pid) = libc::pid_t::try_from(self.child.id()) else {
            return;
        };
        // SAFETY: kill touches no memory. The child has not been reaped, so the number is still its own.
        unsafe { libc::kill(pid, libc::SIGTERM) };
        let until = Instant::now() + patience;
        while !self.has_ended() && Instant::now() < until {
            thread::sleep(Duration::from_millis(50));
        }
        if !self.has_ended() {
            let _ = self.child.kill();
            // That cannot be refused, but takes a moment.
            self.ended = self.child.wait().is_ok();
        }
    }

    /// Wait until it has ended, and give all that it has said. Something that it has left behind can keep its standard
    /// error open, so only its last words count after its end.
    pub fn finish(mut self) -> Vec<u8> {
        let _ = self.child.wait();
        self.said();
        self.said.extend(last_words(&self.parts));
        self.said
    }
}

/// Run in the caller's terminal, keeping both streams private until the child
/// has succeeded. A partial read of either stream cannot be a review result.
pub fn foreground(
    program: &str,
    args: &[&str],
    stopped: &AtomicBool,
) -> io::Result<std::process::Output> {
    fn read(mut pipe: impl Read + Send + 'static) -> Receiver<io::Result<Vec<u8>>> {
        let (send, receive) = mpsc::channel();
        thread::spawn(move || {
            let mut bytes = Vec::new();
            let result = pipe.read_to_end(&mut bytes).map(|_| bytes);
            let _ = send.send(result);
        });
        receive
    }
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let out = read(child.stdout.take().expect("piped stdout"));
    let err = read(child.stderr.take().expect("piped stderr"));
    let mut told = None;
    let status = loop {
        if stopped.load(Ordering::Relaxed) {
            let since = told.get_or_insert_with(|| {
                // SAFETY: the unreaped child's PID is still its own.
                unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
                Instant::now()
            });
            if since.elapsed() >= Duration::from_secs(1) {
                let _ = child.kill();
                child.wait()?;
                return Err(io::ErrorKind::Interrupted.into());
            }
        }
        if let Some(status) = child.try_wait()? {
            break status;
        }
        thread::sleep(Duration::from_millis(50));
    };
    // A descendant may still have a pipe open. Never accept just the prefix.
    let stdout = out.recv_timeout(LAST_WORDS).map_err(io::Error::other)??;
    let stderr = err.recv_timeout(LAST_WORDS).map_err(io::Error::other)??;
    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

static TOLD_TO_END: AtomicBool = AtomicBool::new(false);

extern "C" fn note(_: libc::c_int) {
    TOLD_TO_END.store(true, Ordering::Relaxed);
}

/// From now on, SIGTERM, SIGINT and SIGHUP do not end this program, but set the flag that this returns. Whoever has started
/// something that would stay behind looks at it, and ends that. This also holds for a signal that was ignored at the start:
/// it means that the review is over, and the server has to end with it.
pub fn listen() -> &'static AtomicBool {
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        // SAFETY: sigaction is a plain C structure, for which all zeros is a valid value.
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = note as *const () as libc::sighandler_t;
        action.sa_flags = libc::SA_RESTART;
        // SAFETY: the pointer is valid for the time of the calls. The handler only stores to an atomic, which is allowed at
        // any moment.
        unsafe {
            libc::sigemptyset(&mut action.sa_mask);
            libc::sigaction(signal, &action, std::ptr::null_mut());
        }
    }
    &TOLD_TO_END
}

/// End a server with this ID, which is no child of this one and leads a process group of its own: tell it to end, and kill
/// it if it has not ended after this time. Has it ended?
///
/// The server may have ended by itself a moment ago, and its ID may belong to another process by now. One that leads no
/// group of its own is therefore taken for gone, and so are 0 and what is no ID, which `kill` would take for a whole group.
/// One that has ended counts as ended, also while nobody has reaped it yet.
pub fn end_server(pid: u32, patience: Duration) -> bool {
    let Some(pid) = libc::pid_t::try_from(pid).ok().filter(|pid| *pid > 0) else {
        return true;
    };
    // SAFETY: getpgid and kill touch no memory.
    let is_there = || unsafe { libc::getpgid(pid) == pid } && !is_zombie(pid);
    for (signal, patience) in [(libc::SIGTERM, patience), (libc::SIGKILL, LAST_WORDS)] {
        if !is_there() {
            return true;
        }
        // SAFETY: kill touches no memory.
        unsafe { libc::kill(pid, signal) };
        let until = Instant::now() + patience;
        while is_there() && Instant::now() < until {
            thread::sleep(Duration::from_millis(50));
        }
    }
    !is_there()
}

/// Has the process with this ID ended without being reaped yet? Linux still tells the group of such a process, macOS does
/// not, so only Linux is asked.
fn is_zombie(pid: libc::pid_t) -> bool {
    if !cfg!(target_os = "linux") {
        return false;
    }
    // The name of the program comes in brackets before the state, and may itself hold brackets or spaces.
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
        stat.rsplit_once(')')
            .is_some_and(|(_, rest)| rest.trim_start().starts_with('Z'))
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

/// A single program without input, with its own environment and a deadline.
pub fn output_within(
    program: &OsStr,
    args: &[OsString],
    set: &[(&str, OsString)],
    limit: Duration,
) -> io::Result<Output> {
    let mut command = Command::new(program);
    command
        .args(args)
        .envs(set.iter().cloned())
        .stdin(Stdio::null());
    Running::spawn(command)?.wait_within(limit)
}

/// A manual invocation has no orchestrator to bound its wait. Pipe the input
/// separately so a child which never reads cannot keep the caller under a lock.
pub fn request_within(
    program: &OsStr,
    args: &[&str],
    input: Vec<u8>,
    limit: Duration,
) -> io::Result<Output> {
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::piped());
    piped(command, input, limit)
}

pub fn in_queue(
    program: &OsStr,
    cwd: &std::path::Path,
    home: &std::path::Path,
    args: &[&str],
    input: Vec<u8>,
) -> io::Result<Output> {
    let mut command = Command::new(program);
    command
        .current_dir(cwd)
        .env("PWD", cwd)
        .env("PEFLEET_HOME", home)
        .args(args)
        .stdin(Stdio::piped());
    piped(command, input, Duration::from_secs(50))
}

/// Only a complete ready line on the child's private pipe requests a final
/// check. Retain the caller's guard until the command has returned.
pub fn guarded_add(
    program: &OsStr,
    cwd: &std::path::Path,
    home: &std::path::Path,
    name: &str,
    input: &str,
    verify: impl FnOnce() -> Option<std::fs::File>,
) -> io::Result<bool> {
    let mut command = Command::new(program);
    command
        .current_dir(cwd)
        .env("PWD", cwd)
        .env("PEFLEET_HOME", home)
        .args(["add", "--from-card", name])
        .stdin(Stdio::piped());
    let mut running = Running::spawn(command)?;
    let mut pipe = running.child.stdin.take().expect("piped input");
    let confirm = || -> Option<std::fs::File> {
        writeln!(pipe, "{input}").ok()?;
        let deadline = Instant::now() + Duration::from_secs(50);
        let mut data = Vec::new();
        while !data.contains(&b'\n') && data.len() < 6 {
            data.extend(
                running
                    .out
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .ok()?,
            );
        }
        if data != b"ready\n" {
            return None;
        }
        let guard = verify()?;
        writeln!(pipe, "proceed").ok()?;
        Some(guard)
    };
    let held = confirm();
    drop(pipe);
    let result = running.wait_within(Duration::from_secs(10))?;
    Ok(held.is_some() && result.succeeded())
}

pub fn transport(node: &OsStr, script: &str, input: Vec<u8>) -> io::Result<Output> {
    let mut command = Command::new(node);
    command
        .env_clear()
        .args(["-e", script])
        .stdin(Stdio::piped());
    piped(command, input, Duration::from_secs(12))
}

pub fn socket(node: &OsStr, script: &str) -> io::Result<Child> {
    Command::new(node)
        .env_clear()
        .args(["-e", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
}

fn piped(command: Command, input: Vec<u8>, limit: Duration) -> io::Result<Output> {
    let mut running = Running::spawn(command)?;
    let mut stdin = running.child.stdin.take().expect("piped input");
    let (send, done) = mpsc::channel();
    thread::spawn(move || {
        let _ = send.send(stdin.write_all(&input).is_ok());
    });
    let mut output = running.wait_within(limit)?;
    output.has_read_all = done.recv_timeout(LAST_WORDS).unwrap_or(false);
    Ok(output)
}

impl Running {
    fn wait_within(mut self, limit: Duration) -> io::Result<Output> {
        let end = Instant::now() + limit;
        while !self.has_ended() && Instant::now() < end {
            thread::sleep(Duration::from_millis(10));
        }
        self.finish()
    }

    fn start(program: &OsStr, args: &[String]) -> io::Result<Self> {
        let mut command = Command::new(program);
        command.args(args).stdin(Stdio::null());
        Self::spawn(command)
    }

    fn spawn(mut command: Command) -> io::Result<Self> {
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

/// Consume stdout while the child runs. Diagnostics go directly to the caller.
pub fn stream<T>(
    program: &OsStr,
    args: &[&OsStr],
    set: &[(&str, OsString)],
    read: impl FnOnce(&mut dyn Read) -> io::Result<T>,
) -> io::Result<(ExitStatus, T)> {
    let mut child = Command::new(program)
        .args(args)
        .envs(set.iter().cloned())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    // Close the pipe before waiting, including when writing a patch failed.
    let result = read(&mut child.stdout.take().expect("piped stdout"));
    let status = child.wait()?;
    Ok((status, result?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::CommandExt;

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
    fn both_outputs_can_come_together_in_their_order() {
        let text = "echo 1; echo 2 >&2; echo ${HOME-none} $ONE";
        let set = [("ONE", OsString::from("x"))];
        let said = output_together(OsStr::new("sh"), &["-c", text], &["HOME"], &set).unwrap();
        assert_eq!((said.code, &*said.out), (Some(0), &b"1\n2\nnone x\n"[..]));
    }

    #[test]
    fn a_program_in_the_background_is_killed_if_it_does_not_end() {
        let text = "trap '' TERM; echo begun >&2; while :; do sleep 0.1; done";
        let mut running = background(OsStr::new("sh"), &["-c", text]).unwrap();
        let begin = Instant::now();
        while !running.said().ends_with(b"\n") && begin.elapsed() < Duration::from_secs(10) {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(!running.has_ended());
        running.end(Duration::from_millis(300));
        assert!(running.has_ended());
        assert_eq!(running.finish(), b"begun\n");
    }

    #[test]
    fn a_server_that_is_no_child_is_ended() {
        // bash, since a shell such as dash turns job control off without a terminal, so that `set -m` would give the
        // server no group of its own.
        let left = |text: &str| {
            let text = format!("{text} >/dev/null 2>&1 & echo $!");
            let left = output(OsStr::new("bash"), &["-c", &text]).unwrap();
            String::from_utf8(left.out).unwrap().trim().to_string()
        };
        // Whoever has inherited the server may not have reaped it yet, so a zombie counts as ended here too.
        let has_ended = |pid: &str| {
            let said = output(OsStr::new("ps"), &["-o", "stat=", "-p", pid])
                .unwrap()
                .out;
            let said = String::from_utf8(said).unwrap();
            said.trim().is_empty() || said.trim().starts_with('Z')
        };
        let pid = left("set -m; sleep 30");
        assert!(runs(&pid));
        assert!(end_server(pid.parse().unwrap(), Duration::from_secs(5)));
        assert!(has_ended(&pid));
        // Also one that does not want to end
        let pid = left("set -m; trap '' TERM; sleep 30");
        let begin = Instant::now();
        assert!(end_server(pid.parse().unwrap(), Duration::from_millis(200)));
        assert!(has_ended(&pid) && begin.elapsed() < Duration::from_secs(2));
        // One that leads no group of its own is no server: its number may have been given to another process.
        let pid = left("sleep 30");
        assert!(end_server(pid.parse().unwrap(), Duration::from_millis(200)));
        let is_left = runs(&pid);
        let _ = Command::new("kill").arg(&pid).status();
        assert!(is_left);
    }

    #[test]
    fn a_server_that_has_ended_counts_as_ended_before_it_is_reaped() {
        let mut server = Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .unwrap();
        let begin = Instant::now();
        // As a child of this test, it stays a zombie until the test reaps it.
        let ended = end_server(server.id(), Duration::from_secs(5));
        let took = begin.elapsed();
        let _ = server.wait();
        assert!(ended && took < Duration::from_secs(2), "{took:?}");
    }

    #[test]
    fn a_program_that_a_signal_has_ended_has_no_exit_code() {
        let said = sh("kill -KILL $$");
        assert_eq!((said.code, said.succeeded()), (None, false));
    }
}
