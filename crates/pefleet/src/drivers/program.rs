//! Running other programs: short calls that are waited for, and runs with a time limit.

use std::convert::Infallible;
use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, BorrowedFd};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use std::{env, fs, process};

use super::Probe;

/// A program to call, and how its environment differs from that of this process. A variable without
/// a value is taken away.
#[derive(Clone, Debug)]
pub struct Program {
    pub path: OsString,
    pub env: Vec<(OsString, Option<OsString>)>,
    /// A time limit for short calls. One that takes longer counts as failed. [`Program::answer`] tells the two apart,
    /// and [`Program::was_silent`] does so for several calls at once.
    pub patience: Option<Patience>,
}

#[derive(Clone, Debug)]
pub struct Patience {
    calls: Option<Arc<Calls>>,
    /// A directory for what the calls print
    scratch: PathBuf,
    limit: Duration,
    /// Has a call given no answer? Copies of the program share this.
    over: Arc<AtomicBool>,
}

/// A view may finish before the threads asking questions for it. Wait only for
/// their programs, even if a thread is stuck reading a file or has yet to start.
#[derive(Debug)]
pub(crate) struct Calls {
    stop: AtomicBool,
    // Each call keeps one sender until its leader has been reaped. Nobody sends.
    open: Mutex<Option<mpsc::Sender<()>>>,
}

pub(crate) struct Owner {
    pub calls: Arc<Calls>,
    ended: Receiver<()>,
}

impl Owner {
    pub fn new() -> Self {
        let (open, ended) = mpsc::channel();
        Self {
            calls: Arc::new(Calls {
                stop: AtomicBool::new(false),
                open: Mutex::new(Some(open)),
            }),
            ended,
        }
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        // Taking the last available sender excludes a late spawn. Calls already
        // admitted see the flag even if they have not reached watch yet.
        self.calls.open.lock().expect("lock on calls").take();
        self.calls.stop.store(true, Ordering::Relaxed);
        if self.ended.recv_timeout(GRACE + Duration::from_secs(2))
            == Err(mpsc::RecvTimeoutError::Timeout)
        {
            eprintln!("pefleet: a program did not end after it was told to stop");
        }
    }
}

/// How long a short call has to end by itself, once its time is over
const GRACE: Duration = Duration::from_secs(1);

/// How long a program that changes something has to undo what it has begun, once its time is over
const TIME_TO_UNDO: Duration = Duration::from_secs(30);

impl Program {
    pub fn new(path: impl Into<OsString>) -> Self {
        Program {
            path: path.into(),
            env: Vec::new(),
            patience: None,
        }
    }

    /// The same program for calls that others wait for
    pub fn within(&self, limit: Duration, scratch: &Path) -> Self {
        Program {
            patience: Some(Patience {
                calls: None,
                scratch: scratch.into(),
                limit,
                over: Arc::default(),
            }),
            ..self.clone()
        }
    }

    pub(crate) fn during(mut self, calls: Option<Arc<Calls>>) -> Self {
        self.patience.as_mut().expect("a bounded call").calls = calls;
        self
    }

    /// Has a call reached the limit of [`Program::within`] since then, or was there no place for its answer? Whoever takes a missing answer for a no has to
    /// ask this before they act on it.
    pub fn was_silent(&self) -> bool {
        let patience = self.patience.as_ref();
        patience.is_some_and(|patience| patience.over.load(Ordering::Relaxed))
    }

    fn note(&self, end: End) {
        if matches!(end, End::TimedOut | End::Stopped | End::NoDirectory)
            && let Some(patience) = &self.patience
        {
            patience.over.store(true, Ordering::Relaxed);
        }
    }

    fn patience(&self) -> Option<Probe<'_>> {
        let patience = self.patience.as_ref()?;
        Some(Probe {
            scratch: &patience.scratch,
            limit: patience.limit,
            stop: None,
        })
    }

    /// Start the program with `go`. A script without a "#!" line is given to bash. Some systems refuse
    /// to run it, but a shell does, and so the user may have one.
    fn start<S: AsRef<OsStr>, T>(
        &self,
        args: &[S],
        go: impl Fn(Command) -> io::Result<T>,
    ) -> io::Result<T> {
        before_fork();
        let command = |path: &OsStr| {
            let mut command = Command::new(path);
            command.stdin(Stdio::null());
            for (name, value) in &self.env {
                match value {
                    Some(value) => command.env(name, value),
                    None => command.env_remove(name),
                };
            }
            command
        };
        let mut direct = command(&self.path);
        direct.args(args);
        match go(direct) {
            Err(error) if error.raw_os_error() == Some(libc::ENOEXEC) => {
                let mut bash = command("bash".as_ref());
                bash.arg(&self.path).args(args);
                go(bash)
            }
            result => result,
        }
    }

    /// The standard output, whatever the exit code is. Empty if the program cannot be started.
    pub fn stdout<S: AsRef<OsStr>>(&self, args: &[S]) -> String {
        self.output(args).1
    }

    /// The standard output and the exit code, for a program that says something with the code. `None` if a signal
    /// has ended it, if it cannot be started, or if it took too long. With a limit, the first two have the codes of a
    /// shell.
    pub fn answer<S: AsRef<OsStr>>(&self, args: &[S]) -> (Option<i32>, String) {
        if let Some(probe) = self.patience() {
            let said = self.outputs(args, &probe);
            self.note(said.end);
            return match said.end {
                End::Exited(code) => (Some(code), text(&said.out)),
                End::TimedOut | End::Stopped | End::NoDirectory | End::ArgumentsTooLong => {
                    (None, String::new())
                }
            };
        }
        let run = |mut command: Command| apart(&mut command).stderr(Stdio::null()).output();
        match self.start(args, run) {
            Ok(output) => (output.status.code(), text(&output.stdout)),
            Err(_) => (None, String::new()),
        }
    }

    /// The standard output, and whether the program ended with 0.
    pub fn output<S: AsRef<OsStr>>(&self, args: &[S]) -> (bool, String) {
        let (succeeded, bytes) = self.bytes(args);
        (succeeded, text(&bytes))
    }

    /// The same, with the line breaks at the end.
    pub(super) fn bytes<S: AsRef<OsStr>>(&self, args: &[S]) -> (bool, Vec<u8>) {
        if let Some(probe) = self.patience() {
            let said = self.outputs(args, &probe);
            self.note(said.end);
            return (said.end == End::Exited(0), said.out);
        }
        let run = |mut command: Command| apart(&mut command).stderr(Stdio::null()).output();
        match self.start(args, run) {
            Ok(output) => (output.status.success(), output.stdout),
            Err(_) => (false, Vec::new()),
        }
    }

    /// The standard output if the program ended with 0, or else why it did not, and what it had said until then. This is
    /// for whoever needs the reason, and would have to ask a second time for it.
    pub(super) fn told<S: AsRef<OsStr>>(&self, args: &[S]) -> Result<Vec<u8>, (Vec<u8>, String)> {
        let Some(probe) = self.patience() else {
            let run = |mut command: Command| apart(&mut command).output();
            return match self.start(args, run) {
                Ok(output) if output.status.success() => Ok(output.stdout),
                Ok(output) => Err((output.stdout, text(&output.stderr))),
                Err(error) => Err((Vec::new(), self.cannot_run(&error))),
            };
        };
        let said = self.outputs(args, &probe);
        self.note(said.end);
        match said.end {
            End::Exited(0) => Ok(said.out),
            End::TimedOut => Err((Vec::new(), self.too_slow(&probe))),
            _ => Err((said.out, text(&said.err))),
        }
    }

    fn too_slow(&self, probe: &Probe) -> String {
        let (program, secs) = (self.path.to_string_lossy(), probe.limit.as_secs());
        format!("{program} has not answered within {secs}s")
    }

    /// Standard output and standard error in the order in which they were written, and whether the
    /// program ended with 0. If it cannot be started, the text says why.
    pub fn merged<S: AsRef<OsStr>>(&self, args: &[S]) -> (bool, String) {
        if let Some(probe) = self.patience() {
            let (end, said) = self.limited(args, &probe);
            self.note(end);
            return match (end, said) {
                (End::TimedOut, _) => (false, self.too_slow(&probe)),
                (end, said) => (end == End::Exited(0), said),
            };
        }
        let run = |mut command: Command| -> io::Result<(bool, String)> {
            let (mut reader, writer) = io::pipe()?;
            command.stdout(writer.try_clone()?).stderr(writer);
            let mut child = apart(&mut command).spawn()?;
            // It holds the writing end, and the read below ends only when all of those are closed.
            drop(command);
            let mut bytes = Vec::new();
            let read = reader.read_to_end(&mut bytes);
            let status = child.wait()?;
            read?;
            Ok((status.success(), text(&bytes)))
        };
        self.start(args, run)
            .unwrap_or_else(|error| (false, self.cannot_run(&error)))
    }

    pub fn succeeds<S: AsRef<OsStr>>(&self, args: &[S]) -> bool {
        self.code(args) == Some(0)
    }

    /// The exit code, for a program that says something with it. `None` if it has not ended by itself, or if it cannot
    /// be started.
    pub(super) fn code<S: AsRef<OsStr>>(&self, args: &[S]) -> Option<i32> {
        if let Some(probe) = self.patience() {
            let end = self.finish(args, &probe);
            self.note(end);
            return end.is_answer().then(|| end.code());
        }
        self.status(args).ok()?.code()
    }

    pub(super) fn status<S: AsRef<OsStr>>(&self, args: &[S]) -> io::Result<ExitStatus> {
        self.start(args, |mut command| {
            let command = apart(&mut command);
            command.stdout(Stdio::null()).stderr(Stdio::null()).status()
        })
    }

    /// What the program makes of its standard input, whatever the exit code is. Empty if it cannot be started.
    pub(super) fn made_of<S: AsRef<OsStr>>(&self, args: &[S], input: &[u8]) -> Vec<u8> {
        if let Some(probe) = self.patience() {
            // What it says about a mistake does not belong to the answer, and nobody reads it.
            let files = (Scratch::new(probe.scratch), Scratch::new(probe.scratch));
            let (Ok(out), Ok(err)) = files else {
                self.note(End::NoDirectory);
                return Vec::new();
            };
            let files = Some((&out, &err));
            self.note(self.bounded(None, args, &probe, Some(input), files, GRACE));
            return out.read();
        }
        let run = |mut command: Command| -> io::Result<Vec<u8>> {
            let mut child = apart(&mut command)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()?;
            let stdin = child.stdin.take();
            // It may answer before it has read everything, and then each would wait for the other.
            let output = thread::scope(|scope| {
                scope.spawn(move || stdin.map(|mut stdin| stdin.write_all(input)));
                child.wait_with_output()
            })?;
            Ok(output.stdout)
        };
        self.start(args, run).unwrap_or_default()
    }

    /// Both outputs in the order in which they were written, and how the program ended. It is stopped if it takes
    /// longer than the limit.
    ///
    /// What it has left running lives on, here and in the three calls below: the first call of a terminal may start
    /// its server. As with the short calls above, Ctrl-C does not reach it.
    pub fn limited<S: AsRef<OsStr>>(&self, args: &[S], probe: &Probe) -> (End, String) {
        let Ok(out) = Scratch::new(probe.scratch) else {
            return (End::NoDirectory, NO_SCRATCH.into());
        };
        let end = self.bounded(None, args, probe, None, Some((&out, &out)), GRACE);
        (end, text(&out.read()))
    }

    /// The same for a program that changes something. When its time is over, it gets longer to undo what it has begun.
    pub fn change<S: AsRef<OsStr>>(&self, args: &[S], probe: &Probe) -> (End, String) {
        let Ok(out) = Scratch::new(probe.scratch) else {
            return (End::NoDirectory, NO_SCRATCH.into());
        };
        let files = Some((&out, &out));
        let end = self.bounded(None, args, probe, None, files, TIME_TO_UNDO);
        (end, text(&out.read()))
    }

    /// The same with the two outputs apart, as they are.
    pub fn outputs<S: AsRef<OsStr>>(&self, args: &[S], probe: &Probe) -> Outputs {
        self.apart_in(None, args, probe)
    }

    /// The same for a program that runs in this directory.
    pub fn outputs_in<S: AsRef<OsStr>>(&self, dir: &Path, args: &[S], probe: &Probe) -> Outputs {
        self.apart_in(Some(dir), args, probe)
    }

    fn apart_in<S: AsRef<OsStr>>(&self, dir: Option<&Path>, args: &[S], probe: &Probe) -> Outputs {
        let files = (Scratch::new(probe.scratch), Scratch::new(probe.scratch));
        let (Ok(out), Ok(err)) = files else {
            return Outputs {
                end: End::NoDirectory,
                out: Vec::new(),
                err: NO_SCRATCH.into(),
            };
        };
        let end = self.bounded(dir, args, probe, None, Some((&out, &err)), GRACE);
        let (out, err) = (out.read(), err.read());
        Outputs { end, out, err }
    }

    /// The same for a program whose output does not matter.
    pub fn finish<S: AsRef<OsStr>>(&self, args: &[S], probe: &Probe) -> End {
        self.bounded(None, args, probe, None, None, GRACE)
    }

    /// The same for one that gets a text on its standard input.
    pub fn feed<S: AsRef<OsStr>>(&self, args: &[S], input: &str, probe: &Probe) -> End {
        self.bounded(None, args, probe, Some(input.as_bytes()), None, GRACE)
    }

    fn bounded<S: AsRef<OsStr>>(
        &self,
        dir: Option<&Path>,
        args: &[S],
        probe: &Probe,
        input: Option<&[u8]>,
        files: Option<(&Scratch, &Scratch)>,
        grace: Duration,
    ) -> End {
        let args: Vec<OsString> = args.iter().map(|arg| arg.as_ref().into()).collect();
        let nowhere = Path::new("/dev/null");
        let (out, err) = files.map_or((nowhere, nowhere), |(out, err)| (&*out.path, &*err.path));
        // From then on it is open, and nothing is left behind even if pefleet is killed.
        let started = |_| {
            if let Some((out, err)) = files {
                out.remove();
                err.remove();
            }
        };
        Run {
            dir,
            err,
            limit: probe.limit,
            grace,
            keep_children: true,
            stop: probe.stop,
            input,
            apart: true,
            started: Some(&started),
            ..Run::new(self, &args, out)
        }
        .run()
    }

    /// The file that would be started. `None` if there is none.
    pub fn find(&self) -> Option<PathBuf> {
        self.all().next()
    }

    /// Every file with this name that can be started, with the one from [`Program::find`] first
    pub fn all(&self) -> impl Iterator<Item = PathBuf> + use<> {
        let runs = |path: &PathBuf| {
            let about = fs::metadata(path);
            about.is_ok_and(|about| about.is_file() && about.permissions().mode() & 0o111 != 0)
        };
        let path = Path::new(&self.path);
        let places: Vec<PathBuf> = if self.path.is_empty() {
            Vec::new()
        } else if path.components().count() > 1 || path.is_absolute() {
            vec![path.into()]
        } else {
            let own = self.env.iter().rev().find(|(name, _)| name == "PATH");
            let all = own.map_or_else(|| env::var_os("PATH"), |(_, value)| value.clone());
            // An empty one would mean the current directory.
            all.map_or_else(Vec::new, |all| {
                env::split_paths(&all).map(|dir| dir.join(path)).collect()
            })
        };
        places.into_iter().filter(runs)
    }

    /// Become this program, with the terminal as it is: it gets every key, every change of the window and the job
    /// control of the shell, as after a direct call. This returns only if that fails, and says why.
    pub fn replace<S: AsRef<OsStr>>(&self, args: &[S]) -> String {
        let run = |mut command: Command| -> io::Result<Infallible> {
            Err(command.stdin(Stdio::inherit()).exec())
        };
        let Err(error) = self.start(args, run);
        self.cannot_run(&error)
    }

    /// Let the program have the terminal until it ends, with every key and the job control of the shell, as after a
    /// direct call. Ctrl-C reaches this process too, so the caller has to be ready for that.
    pub(crate) fn on_terminal<S: AsRef<OsStr>>(&self, args: &[S]) -> Result<ExitStatus, String> {
        let run = |mut command: Command| command.stdin(Stdio::inherit()).status();
        self.start(args, run)
            .map_err(|error| self.cannot_run(&error))
    }

    /// The same in a directory, with both outputs in files. It finds the terminal at its standard input and at `/dev/tty`.
    pub(crate) fn on_terminal_into(&self, dir: &Path, out: &Path, err: &Path) -> End {
        if !dir.is_dir() {
            return End::NoDirectory;
        }
        let run = |mut command: Command| {
            let open = |path| OpenOptions::new().create(true).append(true).open(path);
            let command = command.current_dir(dir).stdin(Stdio::inherit());
            command.stdout(open(out)?).stderr(open(err)?).status()
        };
        match self.start::<&OsStr, _>(&[], run) {
            Err(error) => {
                let _ = fs::write(err, self.cannot_run(&error));
                End::Exited(126)
            }
            status => End::Exited(code_of(status)),
        }
    }

    fn cannot_run(&self, error: &io::Error) -> String {
        format!("cannot run {}: {error}", self.path.to_string_lossy())
    }
}

/// Call this before starting a program in any way that can make the standard library use `fork` and not `posix_spawn`:
/// with a `pre_exec`, as in [`apart`], or with a name to look up in a PATH that is not our own.
///
/// On macOS, the child of a `fork` looks at the library for notifications before it becomes the program. If another
/// thread is just setting that library up, the child finds it half done, and the system ends the child. The
/// first look at the local time does set it up, because the C library wants to hear of a new time zone. This question
/// does too, or waits until the other thread has finished, and it happens only once in a process.
pub(crate) fn before_fork() {
    #[cfg(target_os = "macos")]
    {
        // From notify.h. It is in the library that every program on macOS is linked with.
        unsafe extern "C" {
            fn notify_is_valid_token(token: libc::c_int) -> bool;
        }
        // SAFETY: it takes any number and touches no memory of ours. The answer does not matter.
        unsafe { notify_is_valid_token(0) };
    }
}

/// Let a short call come to its end when somebody presses Ctrl-C or closes the terminal. Both reach everything
/// that belongs to the terminal, and the answer of a program that they have ended looks like any other: no
/// output can mean that the worker is gone, or that nothing is uncommitted. In a session of its own the program
/// cannot ask anything on the terminal either. In a mere process group it would stop there and wait for ever.
///
/// The daemon in the background gets a session of its own for the first reason.
pub(crate) fn apart(command: &mut Command) -> &mut Command {
    let leave = || {
        // SAFETY: setsid takes no argument and touches no memory of ours.
        match unsafe { libc::setsid() } {
            -1 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        }
    };
    // SAFETY: between fork and exec only functions that are safe in a signal handler are allowed. setsid is one
    // of them, and reading its error allocates nothing and takes no lock.
    unsafe { command.pre_exec(leave) }
}

/// Let the program inherit an open file. Everything that pefleet opens is closed in other programs. This is
/// changed in the child, because in this process every program that another thread starts would get the file too.
///
/// The program gets it under a high number. Scripts use the low ones for themselves: `exec 3>&1` would close a
/// file that has the number 3, without a word.
fn pass_on(command: &mut Command, file: BorrowedFd) {
    let file = file.as_raw_fd();
    let keep = move || {
        // SAFETY: fcntl touches no memory with these arguments. The file is open in the child if it is here, and
        // `Run` borrows it until the program has been started.
        let copied = unsafe { libc::fcntl(file, libc::F_DUPFD, 100) } != -1;
        // So few files may be open that there is no such number. Then it keeps the one that it has.
        // SAFETY: as above
        if copied || unsafe { libc::fcntl(file, libc::F_SETFD, 0) } != -1 {
            return Ok(());
        }
        Err(io::Error::last_os_error())
    };
    // SAFETY: fcntl is one of the functions that are safe between fork and exec, as in `apart`.
    unsafe { command.pre_exec(keep) };
}

/// Would the system refuse to run this file because it is a script without a "#!" line? [`Program::start`] gives
/// those to bash. But with a `pre_exec` the system does not say so: the C library hands the file to `/bin/sh`.
fn lacks_interpreter(path: &Path) -> bool {
    let executable = |file: &File| {
        let about = file.metadata();
        about.is_ok_and(|about| about.is_file() && about.permissions().mode() & 0o111 != 0)
    };
    let Some(file) = File::open(path).ok().filter(executable) else {
        return false;
    };
    let mut start = Vec::new();
    let read = file.take(128).read_to_end(&mut start);
    // Every format of a binary has a zero byte near its beginning.
    read.is_ok() && !start.starts_with(b"#!") && !start.contains(&0)
}

/// What a program printed, and how it ended
pub struct Outputs {
    pub end: End,
    pub out: Vec<u8>,
    pub err: Vec<u8>,
}

const NO_SCRATCH: &str = "cannot create a file for the answer";

/// A short-lived file for what a program prints. Only the user can read it: it may be the screen of a worker.
struct Scratch {
    path: PathBuf,
    file: File,
}

impl Scratch {
    fn new(dir: &Path) -> io::Result<Scratch> {
        static CALLS: AtomicU32 = AtomicU32::new(0);
        let call = CALLS.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("call.{}.{call}.out", process::id()));
        // What another process with the same number has left behind
        let _ = fs::remove_file(&path);
        let mut options = OpenOptions::new();
        options.read(true).append(true).create_new(true).mode(0o600);
        let file = options.open(&path)?;
        Ok(Scratch { path, file })
    }

    fn remove(&self) {
        let _ = fs::remove_file(&self.path);
    }

    /// Everything so far. The program has a position of its own in the file.
    fn read(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        let _ = (&self.file).read_to_end(&mut bytes);
        bytes
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        self.remove();
    }
}

/// What a program printed, without the line breaks at the end.
pub(super) fn text(bytes: &[u8]) -> String {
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
    /// A text for its standard input. A program that ends well before all of it is written counts as failed, unless
    /// `may_leave_input` is set.
    pub input: Option<&'a [u8]>,
    /// Set this if the answer is judged by itself, so that it does not matter how much of the text was read.
    pub may_leave_input: bool,
    /// Give it a session of its own, as [`apart`] does.
    pub apart: bool,
    /// Set from elsewhere to end the run early.
    pub stop: Option<&'a AtomicBool>,
    /// An open file that the program and its children inherit
    pub pass: Option<BorrowedFd<'a>>,
    /// Gets the number of the process group as soon as there is one.
    pub started: Option<&'a dyn Fn(u32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// The exit code, or 128 and the number of the signal. A code of 124 becomes 1, because that
    /// number stands for the time limit.
    Exited(i32),
    TimedOut,
    Stopped,
    /// There is no such directory to run in, or none for the output.
    NoDirectory,
    /// The system did not start the program, because its arguments are too long, alone or with the environment.
    ArgumentsTooLong,
}

impl End {
    /// Has the program itself ended with this? Not if it was cut off, could not be started, or was ended by a
    /// signal. A shell in between reports the last two with 126, 127, and 128 and the number of the signal.
    pub fn is_answer(self) -> bool {
        matches!(self, End::Exited(code) if !(126..=192).contains(&code))
    }

    pub fn code(self) -> i32 {
        match self {
            End::Exited(code) => code,
            End::TimedOut => 124,
            End::Stopped => 143,
            End::NoDirectory => 1,
            End::ArgumentsTooLong => 126,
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
            input: None,
            may_leave_input: false,
            apart: false,
            stop: None,
            pass: None,
            started: None,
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
        // Opening the files can take time. Check admission only now, just
        // before spawning, and keep the sender until after the wait.
        let calls = self
            .program
            .patience
            .as_ref()
            .and_then(|p| p.calls.as_ref());
        let _active = if let Some(calls) = calls {
            let Some(sender) = calls.open.lock().expect("lock on calls").clone() else {
                return End::Stopped;
            };
            Some(sender)
        } else {
            None
        };
        let mut child = match self.spawn(&out, &err) {
            Ok(child) => child,
            Err(error) => {
                let _ = writeln!(err, "{}", self.program.cannot_run(&error));
                return match error.kind() {
                    io::ErrorKind::NotFound => End::Exited(127),
                    io::ErrorKind::ArgumentListTooLong => End::ArgumentsTooLong,
                    _ => End::Exited(126),
                };
            }
        };
        let written = self.input.and_then(|input| write(&mut child, input));
        let mut group = Group {
            leader: child,
            reaped: false,
        };
        if let Some(started) = self.started {
            started(group.leader.id());
        }
        let (ended_early, stopped_by) = self.watch(&group, calls.map(|calls| &calls.stop));
        if ended_early.is_some() || stopped_by.is_some() || !self.keep_children {
            group.signal(libc::SIGKILL);
        }
        let status = group.reap();
        if let Some(end) = ended_early {
            return end;
        }
        match stopped_by.map_or_else(|| code_of(status), |signal| 128 + signal) {
            124 => End::Exited(1),
            0 if !self.may_leave_input && written.is_some_and(|done| !has_written(&done)) => {
                End::Exited(1)
            }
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
        self.program.start(self.args, |mut command| {
            if let Some(dir) = self.dir {
                command.current_dir(dir);
            }
            if self.pass.is_some() || self.apart {
                let path = Path::new(command.get_program());
                // Without a slash it is a name to look up in PATH, such as `bash`.
                if path.components().count() > 1 && lacks_interpreter(path) {
                    return Err(io::Error::from_raw_os_error(libc::ENOEXEC));
                }
            }
            if let Some(file) = self.pass {
                pass_on(&mut command, file);
            }
            if self.input.is_some() {
                command.stdin(Stdio::piped());
            }
            // Either way the program leads a group of its own.
            match self.apart {
                true => apart(&mut command),
                false => command.process_group(0),
            }
            .stdout(out.try_clone()?)
            .stderr(err.try_clone()?)
            .spawn()
        })
    }

    /// Wait until the leader of the group has ended, and make it end when its time is over. Tells
    /// why the run was cut short, if it was, and the signal that stopped (not ended) the leader.
    fn watch(&self, group: &Group, cancelled: Option<&AtomicBool>) -> (Option<End>, Option<i32>) {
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
                    let stopped = |flag: &AtomicBool| flag.load(Ordering::Relaxed);
                    let end = if self.stop.is_some_and(stopped) || cancelled.is_some_and(stopped) {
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

/// Write a text to the standard input of a program in the background, because one that hangs does not read it. The
/// answer comes when all of it is written.
fn write(child: &mut Child, input: &[u8]) -> Option<Receiver<bool>> {
    let (mut stdin, input) = (child.stdin.take()?, input.to_vec());
    let (tell, done) = mpsc::channel();
    thread::spawn(move || tell.send(stdin.write_all(&input).is_ok()));
    Some(done)
}

/// Ask after the program has ended. Then nothing holds up the writing, unless a child of it keeps the pipe open.
fn has_written(done: &Receiver<bool>) -> bool {
    done.recv_timeout(Duration::from_secs(1)) == Ok(true)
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

/// A path as a word for the shell
pub fn quoted(path: &Path) -> String {
    pefleet_kernel::text::quoted(&path.to_string_lossy())
}
