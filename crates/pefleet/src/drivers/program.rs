//! Running other programs: short calls that are waited for, and runs with a time limit.

use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

/// A program to call, with what it gets in addition to the environment of this process.
#[derive(Clone, Debug)]
pub struct Program {
    pub path: OsString,
    pub env: Vec<(OsString, OsString)>,
}

impl Program {
    pub fn new(path: impl Into<OsString>) -> Self {
        Program {
            path: path.into(),
            env: Vec::new(),
        }
    }

    fn command<S: AsRef<OsStr>>(&self, args: &[S]) -> Command {
        let mut command = Command::new(&self.path);
        command
            .args(args)
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null());
        command
    }

    /// The standard output, whatever the exit code is. Empty if the program cannot be started.
    pub fn stdout<S: AsRef<OsStr>>(&self, args: &[S]) -> String {
        self.output(args).1
    }

    /// The same, and whether the program ended with 0.
    pub fn output<S: AsRef<OsStr>>(&self, args: &[S]) -> (bool, String) {
        match self.command(args).stderr(Stdio::null()).output() {
            Ok(output) => (output.status.success(), text(&output.stdout)),
            Err(_) => (false, String::new()),
        }
    }

    /// Standard output and standard error in the order in which they were written, and whether the
    /// program ended with 0. If it cannot be started, the text says why.
    pub fn merged<S: AsRef<OsStr>>(&self, args: &[S]) -> (bool, String) {
        let run = || -> io::Result<(bool, String)> {
            let (mut reader, writer) = io::pipe()?;
            let mut command = self.command(args);
            command.stdout(writer.try_clone()?).stderr(writer);
            let mut child = command.spawn()?;
            // It holds the writing end, and the read below ends only when all of those are closed.
            drop(command);
            let mut bytes = Vec::new();
            let read = reader.read_to_end(&mut bytes);
            let status = child.wait()?;
            read?;
            Ok((status.success(), text(&bytes)))
        };
        run().unwrap_or_else(|error| (false, self.cannot_run(&error)))
    }

    pub fn succeeds<S: AsRef<OsStr>>(&self, args: &[S]) -> bool {
        self.command(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    /// Give the program a text on its standard input.
    pub fn feed<S: AsRef<OsStr>>(&self, args: &[S], input: &str) -> bool {
        let run = || -> io::Result<bool> {
            let mut child = self
                .command(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            let written = match child.stdin.take() {
                Some(mut stdin) => stdin.write_all(input.as_bytes()),
                None => Ok(()),
            };
            let status = child.wait()?;
            Ok(written.is_ok() && status.success())
        };
        run().unwrap_or(false)
    }

    fn cannot_run(&self, error: &io::Error) -> String {
        format!("cannot run {}: {error}", self.path.to_string_lossy())
    }
}

/// What a program printed, without the line breaks at the end.
fn text(bytes: &[u8]) -> String {
    let mut text = String::from_utf8_lossy(bytes).into_owned();
    text.truncate(text.trim_end_matches('\n').len());
    text
}

/// A run of a program in a process group of its own, so that a time limit also stops its children.
pub struct Run<'a> {
    pub program: &'a Program,
    pub args: &'a [OsString],
    /// Where it runs. `None` is the current directory.
    pub dir: Option<&'a Path>,
    /// Its output is appended to these files. They may be the same one. Files, because a child that
    /// outlives the program would keep a pipe open.
    pub out: &'a Path,
    pub err: &'a Path,
    /// Zero means no limit.
    pub limit: Duration,
    /// How long the group has to end by itself before it is killed.
    pub grace: Duration,
    /// Let children live on when the program ends by itself. A setup may start a server.
    pub keep_children: bool,
    /// Set from elsewhere to end the run early.
    pub stop: Option<&'a AtomicBool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// The exit code, or 128 and the number of the signal. A code of 124 becomes 1, because that
    /// number stands for the time limit.
    Exited(i32),
    TimedOut,
    Stopped,
    /// There is no such directory to run in.
    NoDirectory,
}

impl End {
    pub fn code(self) -> i32 {
        match self {
            End::Exited(code) => code,
            End::TimedOut => 124,
            End::Stopped => 143,
            End::NoDirectory => 1,
        }
    }
}

impl<'a> Run<'a> {
    /// A run in the current directory without a limit, with both outputs in one file.
    pub fn new(program: &'a Program, args: &'a [OsString], out: &'a Path) -> Self {
        Run {
            program,
            args,
            dir: None,
            out,
            err: out,
            limit: Duration::ZERO,
            grace: Duration::from_secs(5),
            keep_children: false,
            stop: None,
        }
    }

    /// Run the program and wait for it.
    pub fn run(&self) -> End {
        if self.dir.is_some_and(|dir| !dir.is_dir()) {
            return End::NoDirectory;
        }
        let Ok((out, mut err)) = self.files() else {
            return End::Exited(1);
        };
        let child = match self.spawn(&out, &err) {
            Ok(child) => child,
            Err(error) => {
                let _ = writeln!(err, "{}", self.program.cannot_run(&error));
                let missing = error.kind() == io::ErrorKind::NotFound;
                return End::Exited(if missing { 127 } else { 126 });
            }
        };
        let mut group = Group {
            leader: child,
            reaped: false,
        };
        let (ended_early, stopped_by) = self.watch(&group);
        if ended_early.is_some() || stopped_by.is_some() || !self.keep_children {
            group.signal(libc::SIGKILL);
        }
        let status = group.reap();
        if let Some(end) = ended_early {
            return end;
        }
        match stopped_by.map_or_else(|| code_of(status), |signal| 128 + signal) {
            124 => End::Exited(1),
            code => End::Exited(code),
        }
    }

    fn files(&self) -> io::Result<(File, File)> {
        let open = |path| OpenOptions::new().create(true).append(true).open(path);
        let out = open(self.out)?;
        let err = if self.err == self.out {
            out.try_clone()?
        } else {
            open(self.err)?
        };
        Ok((out, err))
    }

    fn spawn(&self, out: &File, err: &File) -> io::Result<Child> {
        let spawn = |mut command: Command| {
            if let Some(dir) = self.dir {
                command.current_dir(dir);
            }
            command
                .stdout(out.try_clone()?)
                .stderr(err.try_clone()?)
                .process_group(0)
                .spawn()
        };
        match spawn(self.program.command(self.args)) {
            // A script without a "#!" line. A shell runs it all the same, and so do some systems.
            Err(error) if error.raw_os_error() == Some(libc::ENOEXEC) => {
                let bash = Program {
                    path: "bash".into(),
                    env: self.program.env.clone(),
                };
                let mut args = vec![self.program.path.clone()];
                args.extend_from_slice(self.args);
                spawn(bash.command(&args))
            }
            result => result,
        }
    }

    /// Wait until the leader of the group has ended, and make it end when its time is over. Tells
    /// why the run was cut short, if it was, and the signal that stopped (not ended) the leader.
    fn watch(&self, group: &Group) -> (Option<End>, Option<i32>) {
        let started = Instant::now();
        let mut pause = Duration::from_millis(1);
        let mut asked: Option<(End, Instant)> = None;
        let mut killed = false;
        loop {
            match group.look() {
                Leader::Runs => {}
                Leader::Ended => return (asked.map(|(end, _)| end), None),
                // It wanted to read the terminal, and would wait for ever.
                Leader::Stopped(signal) => return (asked.map(|(end, _)| end), Some(signal)),
            }
            match asked {
                None => {
                    let end = if self.stop.is_some_and(|stop| stop.load(Ordering::Relaxed)) {
                        Some(End::Stopped)
                    } else if !self.limit.is_zero() && started.elapsed() >= self.limit {
                        Some(End::TimedOut)
                    } else {
                        None
                    };
                    if let Some(end) = end {
                        group.signal(libc::SIGTERM);
                        asked = Some((end, Instant::now()));
                    }
                }
                Some((_, since)) if !killed && since.elapsed() >= self.grace => {
                    group.signal(libc::SIGKILL);
                    killed = true;
                }
                Some(_) => {}
            }
            thread::sleep(pause);
            pause = (pause * 2).min(Duration::from_millis(50));
        }
    }
}

fn code_of(status: io::Result<ExitStatus>) -> i32 {
    match status {
        Ok(status) => status
            .code()
            .unwrap_or_else(|| 128 + status.signal().unwrap_or(0)),
        Err(_) => 1,
    }
}

enum Leader {
    Runs,
    Ended,
    Stopped(i32),
}

/// A process group and the child that leads it. As long as the leader has not been reaped, the
/// number of the group cannot be given to anybody else.
struct Group {
    leader: Child,
    reaped: bool,
}

impl Group {
    fn id(&self) -> libc::pid_t {
        self.leader.id() as libc::pid_t
    }

    /// Look at the leader without reaping it.
    fn look(&self) -> Leader {
        let flags = libc::WEXITED | libc::WSTOPPED | libc::WNOHANG | libc::WNOWAIT;
        // SAFETY: siginfo_t is a plain C structure, for which all zeros is a valid value.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: `info` is a valid place to write to for the time of the call, and the call touches
        // no other memory of ours.
        let result = unsafe { libc::waitid(libc::P_PID, self.id() as _, &mut info, flags) };
        if result != 0 {
            return match io::Error::last_os_error().kind() {
                io::ErrorKind::Interrupted => Leader::Runs,
                // There is no such child. That cannot happen before `reap`, but must not loop.
                _ => Leader::Ended,
            };
        }
        // SAFETY: after a successful call for a child, these fields are set, or still zero if
        // nothing has happened.
        let (pid, status) = unsafe { (info.si_pid(), info.si_status()) };
        match info.si_code {
            _ if pid == 0 => Leader::Runs,
            libc::CLD_STOPPED => Leader::Stopped(status),
            _ => Leader::Ended,
        }
    }

    /// Signal the whole group. Errors mean that nobody is left: macOS refuses when there is only the
    /// leader that has ended.
    fn signal(&self, signal: libc::c_int) {
        if !self.reaped {
            // SAFETY: kill touches no memory. The leader has not been reaped, so the number still
            // belongs to the group that `spawn` made.
            unsafe { libc::kill(-self.id(), signal) };
        }
    }

    fn reap(&mut self) -> io::Result<ExitStatus> {
        let status = self.leader.wait();
        self.reaped = true;
        status
    }
}

/// Only for a panic during the run. Otherwise the group has been dealt with.
impl Drop for Group {
    fn drop(&mut self) {
        if !self.reaped {
            self.signal(libc::SIGKILL);
            let _ = self.reap();
        }
    }
}
