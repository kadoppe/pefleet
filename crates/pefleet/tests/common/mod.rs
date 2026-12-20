//! What the tests share: a directory of their own, the stand-ins for other programs, a repository.
//!
//! Tests run as threads of one process, so nothing is set in the environment of that process. What a
//! program needs comes with its `Program`.
#![allow(dead_code, reason = "each test file uses only a part")]

pub mod pty;

#[path = "../../../../tests/fixture.rs"]
mod fixture;

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::ops::{Deref, DerefMut};
use std::os::unix::fs::{OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{self, Child, Command, ExitStatus, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use pefleet::daemon;
use pefleet::drivers::delivery::Pace;
use pefleet::drivers::herdr::Herdr;
use pefleet::drivers::orca::Orca;
use pefleet::drivers::program::Program;
use pefleet::drivers::reports::Reports;
use pefleet::drivers::rex::Rex;
use pefleet::drivers::tmux::{Tmux, server_for};
use pefleet::drivers::{Fact, Level, Limits};
use pefleet::settings::{Given, Loaded, Settings, Stop, load};
use serde_json::{Value, json};

/// The top of this repository
pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The executable of pefleet
pub fn executable() -> PathBuf {
    env!("CARGO_BIN_EXE_pefleet").into()
}

/// The `PATH` for whatever a test starts. The real terminals and agent come first in it, as stand-ins that fail at
/// once, so that a test which has lost the setting of a stand-in cannot reach the real one. See tests/not-the-real-one.
/// Only this file reads the `PATH` of the tests.
pub fn path() -> OsString {
    path_over(&std::env::var_os("PATH").unwrap_or_default())
}

/// The same with another `PATH` behind
pub fn path_over(inherited: &OsStr) -> OsString {
    let mut path = root().join("tests/not-real").into_os_string();
    path.push(":");
    path.push(inherited);
    path
}

/// A temporary directory that goes away with the test.
pub struct Temp(PathBuf);

impl Temp {
    pub fn new() -> Self {
        fixture::check_tmpdir(&root());
        static COUNT: AtomicU32 = AtomicU32::new(0);
        loop {
            let n = COUNT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("pefleet-test.{}.{n}", process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Temp(path.canonicalize().unwrap()),
                // Tests that were killed have left it behind, and their process had the same number.
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => panic!("cannot create {}: {error}", path.display()),
            }
        }
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Deref for Temp {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

pub fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

pub fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

/// Write a script that can be run. Another process writes it: on Linux, a file that is open for
/// writing cannot be run, and a program started by another test could inherit it for a moment.
pub fn script(path: &Path, text: &str) -> Program {
    let write = r#"printf '%s\n' "$1" > "$2" && chmod +x "$2""#;
    let written = Command::new("bash")
        .args(["-c", write, "bash", text])
        .arg(path)
        .status();
    assert!(written.unwrap().success());
    Program::new(path)
}

/// A git in `dir` that writes down what it is asked, without what comes before the command. With the file for that
pub fn git_that_counts(dir: &Path) -> (Program, PathBuf) {
    let asked = dir.join("git-was-asked");
    let text = format!(
        "#!/bin/bash
printf '%s\\n' \"$*\" | sed -E 's/^((-c [^ ]+|-C [^ ]+|--no-replace-objects) )*//' >> '{}'
PATH=\"${{PATH#\"${{0%/*}}\":}}\" exec git \"$@\"",
        asked.display()
    );
    fs::create_dir_all(dir).unwrap();
    (script(&dir.join("git"), &text), asked)
}

/// What such a git was asked since the last time
pub fn asked(file: &Path) -> Vec<String> {
    let asked = read(file);
    write(file, "");
    asked.lines().map(String::from).collect()
}

/// Start a program that notices every signal, however the tests were started. With `nohup` or in the background of a
/// script, this process ignores some, and a program inherits that. But it does not inherit a handler, so for this moment,
/// one that does nothing takes the place.
///
/// This is only for tests that send such a signal. What the others start can go on after the terminal was closed.
///
/// A `pre_exec` could do the same, but then the standard library uses `fork`. See `before_fork` in
/// `src/drivers/program.rs`.
pub fn start_with_usual_signals(command: &mut Command) -> Started {
    Started(spawn_with_usual_signals(command))
}

/// The same for whoever looks after the program in another way
pub fn spawn_with_usual_signals(command: &mut Command) -> Child {
    extern "C" fn nothing(_: libc::c_int) {}
    // Two at once could take the handler of each other for what was there before.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let signals = [libc::SIGHUP, libc::SIGINT, libc::SIGQUIT, libc::SIGTERM];
    let ignored = signals.map(|signal| {
        // SAFETY: sigaction is a plain C structure, for which all zeros is a valid value. The pointers are valid for the
        // time of the calls, and the handler does nothing, which is allowed at any moment.
        unsafe {
            let mut before: libc::sigaction = std::mem::zeroed();
            libc::sigaction(signal, std::ptr::null(), &mut before);
            let is_ignored = before.sa_sigaction == libc::SIG_IGN;
            if is_ignored {
                let mut handler = before;
                handler.sa_sigaction = nothing as *const () as libc::sighandler_t;
                handler.sa_flags = libc::SA_RESTART;
                libc::sigaction(signal, &handler, std::ptr::null_mut());
            }
            (signal, before, is_ignored)
        }
    });
    let child = command.spawn();
    for (signal, before, _) in ignored.iter().filter(|(_, _, is_ignored)| *is_ignored) {
        // SAFETY: `before` is what the system said about this signal.
        unsafe { libc::sigaction(*signal, before, std::ptr::null_mut()) };
    }
    child.unwrap()
}

/// How long a test waits for a program to end before it fails
const LIMIT: Duration = Duration::from_secs(30);

pub fn within(limit: Duration, mut holds: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while !holds() {
        if start.elapsed() > limit {
            return false;
        }
        sleep(Duration::from_millis(20));
    }
    true
}

/// A program that should end. To wait for it has a limit, and it does not outlive a test that fails.
pub struct Started(pub Child);

impl Started {
    /// In place of the one of `Child`, which can wait for ever
    #[track_caller]
    pub fn wait(&mut self) -> std::io::Result<ExitStatus> {
        let ended = within(LIMIT, || !self.is_running());
        assert!(ended, "PID {} does not end", self.0.id());
        self.0.wait()
    }

    /// Wait, and give back what it has said. That must be little, because nobody reads it before the end. Whatever else
    /// has the pipe by then is waited for without a limit, so nothing that goes on may have it.
    #[track_caller]
    pub fn output(mut self) -> Output {
        let status = self.wait().unwrap();
        let mut output = Output {
            status,
            stdout: Vec::new(),
            stderr: Vec::new(),
        };
        if let Some(mut out) = self.0.stdout.take() {
            out.read_to_end(&mut output.stdout).unwrap();
        }
        if let Some(mut err) = self.0.stderr.take() {
            err.read_to_end(&mut output.stderr).unwrap();
        }
        output
    }

    fn is_running(&mut self) -> bool {
        self.0.try_wait().unwrap().is_none()
    }
}

impl Deref for Started {
    type Target = Child;
    fn deref(&self) -> &Child {
        &self.0
    }
}

impl DerefMut for Started {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        if !self.is_running() {
            return;
        }
        // Only pefleet can end what it has started, such as a check, so it gets the chance.
        // SAFETY: kill touches no memory. The child has not been waited for, so the number is still its own.
        unsafe { libc::kill(self.0.id().cast_signed(), libc::SIGTERM) };
        if !within(Duration::from_secs(5), || !self.is_running()) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

/// The words of a line as a shell would take them. Only single quotes hold some together.
pub fn words(line: &str) -> Vec<String> {
    let (mut words, mut word, mut quoted) = (vec![], None::<String>, false);
    for c in line.chars() {
        if c == '\'' {
            quoted = !quoted;
            word.get_or_insert_default();
        } else if c.is_whitespace() && !quoted {
            words.extend(word.take());
        } else {
            word.get_or_insert_default().push(c);
        }
    }
    assert!(!quoted, "a quote is not closed: {line}");
    words.extend(word);
    words
}

pub fn args(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

/// The variables by which pefleet tells which session of an agent has run a command, as `CODEX_THREAD_ID`
pub fn session_variables() -> &'static [&'static str] {
    static NAMES: OnceLock<Vec<&'static str>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let settings = Settings::from_values(root(), BTreeMap::new()).unwrap();
        let harnesses = settings.harnesses();
        harnesses
            .iter()
            .filter_map(|it| it.session_variable())
            .collect()
    })
}

/// A stage for the stand-ins in tests/. Their state is in `stub`.
///
/// Commands run in a sandbox, which is the directory of the stage, so that no test reaches the queues of whoever runs it.
pub struct Stage {
    pub dir: Temp,
    pub stub: PathBuf,
    is_sandbox: bool,
}

impl Stage {
    pub fn new() -> Self {
        let dir = Temp::new();
        let stub = dir.join("stub");
        fs::create_dir(&stub).unwrap();
        // The home of Codex, as after its first start. Its sessions come with the first one.
        fs::create_dir(dir.join("codex")).unwrap();
        Stage {
            dir,
            stub,
            is_sandbox: true,
        }
    }

    /// For tests about what a sandbox changes: how pefleet finds a queue, what several queues share, and notifications
    /// through the terminal. What the queues share is in the directory of the stage all the same. A stage is of one kind
    /// for good, because pefleet refuses a sandbox around a directory that queues outside of it share.
    pub fn outside() -> Self {
        let mut stage = Stage::new();
        stage.is_sandbox = false;
        stage
    }

    /// The stand-in for a program: herdr, rex, ps, stty or notify
    pub fn fake(&self, program: &str) -> Program {
        self.on_stage(Program::new(
            root().join("tests").join(format!("fake-{program}")),
        ))
    }

    /// Let a program find the state of the stand-ins.
    pub fn on_stage(&self, mut program: Program) -> Program {
        program
            .env
            .push(("STUB".into(), Some(self.stub.clone().into())));
        program
    }

    /// Those of the real program. So a slow machine does not make a test fail.
    pub fn limits(&self) -> Limits {
        Limits::new(self.dir.to_path_buf())
    }

    pub fn herdr(&self) -> Herdr {
        Herdr {
            program: self.fake("herdr"),
            read_lines: 400,
            limits: self.limits(),
            handover_limit: Duration::from_secs(10),
            stop: None,
            inside: true,
            ps: self.fake("ps"),
            stty: self.fake("stty"),
            ready_secs: 3,
            second: Duration::from_millis(5),
        }
    }

    pub fn rex(&self) -> Rex {
        Rex {
            program: self.fake("rex"),
            ps: self.fake("ps"),
            limits: self.limits(),
            read_lines: 400,
            ready_secs: 3,
            enter_delay: Duration::ZERO,
            second: Duration::from_millis(5),
            osascript: Program::new(self.dir.join("no-osascript")),
            notify_send: Program::new(self.dir.join("no-notify-send")),
        }
    }

    /// A directory with the stand-ins for Claude Code and Codex CLI under their real names
    pub fn agents(&self) -> PathBuf {
        let dir = self.stub.join("bin");
        if fs::create_dir(&dir).is_ok() {
            symlink(root().join("tests/fake-claude"), dir.join("claude")).unwrap();
            symlink(root().join("tests/fake-codex"), dir.join("codex")).unwrap();
        }
        dir
    }

    pub fn tmux(&self) -> Tmux {
        let program = self.fake("tmux");
        Tmux {
            server: server_for(&self.home()),
            conf: "/dev/null".into(),
            reports: Reports {
                workers: self.home().join("workers"),
                pefleet: executable(),
                search_path: self.agents().into(),
                config_dir: None,
                env: program.env.clone(),
                limit: Duration::from_secs(10),
                pause: Duration::from_millis(5),
            },
            program,
            ps: self.fake("ps"),
            limits: self.limits(),
            read_lines: 400,
            ready_secs: 3,
            enter_delay: Duration::ZERO,
            verify: Duration::from_millis(50),
            settle: Duration::from_millis(5),
            second: Duration::from_millis(5),
            osascript: Program::new(self.dir.join("no-osascript")),
            notify_send: Program::new(self.dir.join("no-notify-send")),
        }
    }

    pub fn orca(&self) -> Orca {
        let Tmux {
            reports,
            ps,
            limits,
            read_lines,
            ready_secs,
            verify,
            settle,
            second,
            osascript,
            notify_send,
            ..
        } = self.tmux();
        Orca {
            program: self.fake("orca"),
            cwd: self.dir.to_path_buf(),
            stop: None,
            reports,
            ps,
            limits,
            read_lines,
            ready_secs,
            verify,
            settle,
            second,
            osascript,
            notify_send,
        }
    }

    /// What the stand-in for the agent does with its next prompt. See tests/fake-herdr.
    pub fn behave(&self, name: &str, behavior: &str) {
        write(&self.stub.join("behavior").join(name), behavior);
    }

    /// An agent of Codex in Herdr loses so many prompts while it comes up. See tests/fake-herdr.
    pub fn comes_up(&self, name: &str, prompts: u32) {
        write(
            &self.stub.join("coming-up").join(name),
            &format!("{prompts}\n"),
        );
    }

    /// Set what the terminal says about an agent.
    pub fn agent(&self, name: &str, state: &str) {
        write(&self.stub.join("agents").join(name), &format!("{state}\n"));
    }

    pub fn end_agent(&self, name: &str) {
        fs::remove_file(self.stub.join("agents").join(name)).unwrap();
    }

    pub fn home(&self) -> PathBuf {
        self.dir.join("home")
    }

    pub fn queue(&self) -> PathBuf {
        self.home().join("queue.json")
    }

    /// The stand-in for notifications, through a link: in a sandbox, only a program in there is called. Do not write to it.
    fn notifier(&self) -> PathBuf {
        let link = self.dir.join("stand-in-notify");
        let made = symlink(root().join("tests/fake-notify"), &link);
        // It is there from the second time on.
        assert!(made.is_ok() || link.exists(), "{made:?}");
        link
    }

    /// The settings on this stage
    pub fn variables(&self, backend: &str) -> Vec<(&'static str, OsString)> {
        let fake = |name: &str| root().join("tests").join(name).into();
        vec![
            ("PEFLEET_HOME", self.home().into()),
            ("PEFLEET_BACKEND", backend.into()),
            ("PEFLEET_HERDR", fake("fake-herdr")),
            ("PEFLEET_REX", fake("fake-rex")),
            ("PEFLEET_TMUX", fake("fake-tmux")),
            ("PEFLEET_TMUX_ENTER_DELAY", "0".into()),
            ("PEFLEET_ORCA", fake("fake-orca")),
            ("PEFLEET_CLAUDE", fake("fake-claude")),
            ("PEFLEET_PS", fake("fake-ps")),
            ("PEFLEET_STTY", fake("fake-stty")),
            ("PEFLEET_NOTIFY", self.notifier().into()),
            ("PEFLEET_TRANSCRIPT_ROOT", self.dir.join("projects").into()),
            ("PEFLEET_CODEX_HOME", self.dir.join("codex").into()),
            ("PEFLEET_REX_ENTER_DELAY", "0".into()),
            ("PEFLEET_AGENT_ARGS", "--model opus".into()),
            // The disk of whoever runs the tests can be nearly full.
            ("PEFLEET_MIN_FREE_GB", "0".into()),
            // As in a pane of Herdr, wherever the tests run
            ("HERDR_ENV", "1".into()),
        ]
    }

    /// The same for a test that does not start a process
    pub fn settings(&self, more: &[(&str, &str)]) -> Settings {
        let mut set: BTreeMap<String, OsString> = BTreeMap::new();
        for (name, value) in self.variables("herdr") {
            set.insert(name.into(), value);
        }
        set.insert("PEFLEET_DIR".into(), root().into());
        for (name, value) in more {
            set.insert((*name).into(), value.into());
        }
        Settings::from_values(self.dir.to_path_buf(), set).unwrap()
    }

    /// Settings with stand-ins that know this stage by themselves. The others find it through the environment,
    /// which a test cannot set for its own process. They are links into this repository, so do not write to them.
    pub fn settings_for_rounds(&self, more: &[(&str, &str)]) -> Settings {
        let tests = root().join("tests");
        if !self.dir.join("tests").exists() {
            symlink(&tests, self.dir.join("tests")).unwrap();
        }
        let fakes = ["HERDR", "REX", "PS", "STTY", "NOTIFY"].map(|name| {
            let path = self.dir.join(format!("fake-{}", name.to_lowercase()));
            if !path.exists() {
                symlink(tests.join("fake-on-stage"), &path).unwrap();
            }
            (format!("PEFLEET_{name}"), path.display().to_string())
        });
        let fakes = fakes.iter().map(|(name, path)| (&**name, &**path));
        let quick = [
            ("PEFLEET_VERIFY_SECS", "1"),
            ("PEFLEET_IDLE_GRACE_SECS", "0"),
        ];
        let all: Vec<_> = fakes.chain(quick).chain(more.iter().copied()).collect();
        self.settings(&all)
    }

    /// A command that sees this stage and nothing of the pefleet that may run these tests: its
    /// environment names the real queue, and the tab of the terminal in which they run.
    pub fn command(&self, program: impl Into<OsString>, backend: &str) -> Command {
        let mark = self.home().join(".sandbox");
        if self.is_sandbox && self.queue().exists() && !mark.exists() {
            // As `init` does. Many tests write a queue by themselves.
            fs::write(mark, "").unwrap();
        }
        let mut command = Command::new(program.into());
        for (name, _) in std::env::vars_os() {
            let of = |prefix| name.to_string_lossy().starts_with(prefix);
            if ["PEFLEET_", "HERDR_", "REX_", "ORCA_"].into_iter().any(of) {
                command.env_remove(name);
            }
        }
        // An agent may run these tests. A command that knows its session says so in the log, and leaves out what that
        // session has done itself. A test that wants a session sets one.
        for name in session_variables() {
            command.env_remove(name);
        }
        for (name, value) in git_env() {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        command
            .env("PATH", self.path())
            .env("STUB", &self.stub)
            // Where daemons leave notes about their queues, outside of a sandbox
            .env("XDG_STATE_HOME", self.dir.join("state-home"))
            .env("LC_ALL", "en_US.UTF-8")
            .envs(self.variables(backend))
            .envs(self.is_sandbox.then(|| ("PEFLEET_SANDBOX", &*self.dir)))
            .current_dir(&*self.dir)
            .stdin(Stdio::null());
        command
    }

    /// The `PATH` of a command on this stage
    pub fn path(&self) -> OsString {
        self.path_over(&std::env::var_os("PATH").unwrap_or_default())
    }

    /// The same with `inherited` behind the stand-in for Claude Code and [`path_over`]
    pub fn path_over(&self, inherited: &OsStr) -> OsString {
        let mut path = self.agents().into_os_string();
        path.push(":");
        path.push(path_over(inherited));
        path
    }

    /// The `PATH` of these tests without any pefleet, because the machine can have one installed. A directory with one is
    /// replaced by links to everything else in it.
    pub fn path_without_pefleet(&self) -> String {
        let path = path();
        let dirs = std::env::split_paths(&path).enumerate().map(|(n, dir)| {
            if !dir.join("pefleet").exists() {
                return dir;
            }
            let links = self.dir.join(format!("path-{n}"));
            if fs::create_dir(&links).is_ok() {
                for entry in fs::read_dir(&dir).unwrap().flatten() {
                    if entry.file_name() != "pefleet" {
                        symlink(entry.path(), links.join(entry.file_name())).unwrap();
                    }
                }
            }
            links
        });
        let path = std::env::join_paths(dirs).unwrap();
        path.into_string().unwrap()
    }

    /// The calls that a stand-in got, with the directory of the test written as DIR
    pub fn calls(&self, log: &str) -> Vec<String> {
        let dir = self.dir.to_string_lossy().into_owned();
        let calls = read(&self.stub.join(log)).replace(&dir, "DIR");
        calls.lines().map(String::from).collect()
    }

    pub fn count(&self, log: &str, start: &str) -> usize {
        let calls = self.calls(log);
        calls.iter().filter(|call| call.starts_with(start)).count()
    }

    /// The processes in the pane of a worker: the agent and a helper in the foreground group 100, and
    /// a command of the agent in a group of its own, which is alive (S) or has ended (Z).
    pub fn processes(&self, pane: &str, command: Option<&str>) {
        write(&self.stub.join("procinfo").join(pane), "100\n");
        let command = command.map(|stat| format!("200 100 200 {stat}s\n"));
        let others = " 50   1  50 Ss\n100  50 100 S+\n110 100 100 S+\n900   1 900 S\n";
        let table = format!("  1   0   1 Ss\n{others}{}", command.unwrap_or_default());
        write(&self.stub.join("ps"), &table);
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let calls = read(&self.stub.join("real-calls"));
        if !calls.is_empty() && !std::thread::panicking() {
            panic!("the test called real programs in place of their stand-ins:\n{calls}");
        }
    }
}

pub fn pace() -> Pace {
    Pace {
        verify_secs: 2,
        second: Duration::from_millis(5),
        before_retry: Duration::from_millis(5),
    }
}

pub fn info(text: &str) -> Fact {
    Fact::Log(Level::Info, text.into())
}

pub fn warn(text: &str) -> Fact {
    Fact::Log(Level::Warn, text.into())
}

/// What git gets in tests. The settings of the user, such as signing and hooks, must not interfere.
/// And when the tests run inside a hook or a rebase, git has told its children about the repository
/// that this is about. With GIT_DIR, the tests would commit to that one. Nor is there a repository above the
/// directory of a test, wherever that is: pefleet would look there for a queue.
pub fn git_env() -> Vec<(OsString, Option<OsString>)> {
    let inherited = std::env::vars_os().map(|(name, _)| name);
    let inherited = inherited.filter(|name| name.to_string_lossy().starts_with("GIT_"));
    let ceiling = std::env::temp_dir().canonicalize().unwrap();
    let own = [
        ("GIT_CONFIG_GLOBAL", "/dev/null"),
        ("GIT_CONFIG_NOSYSTEM", "1"),
        ("GIT_AUTHOR_NAME", "pefleet-test"),
        ("GIT_AUTHOR_EMAIL", "test@example.invalid"),
        ("GIT_COMMITTER_NAME", "pefleet-test"),
        ("GIT_COMMITTER_EMAIL", "test@example.invalid"),
        // Otherwise git starts another one after each commit and merge, which finds nothing to tidy up.
        ("GIT_CONFIG_COUNT", "1"),
        ("GIT_CONFIG_KEY_0", "maintenance.auto"),
        ("GIT_CONFIG_VALUE_0", "false"),
    ]
    .map(|(name, value)| (name.into(), Some(value.into())));
    let own = own.into_iter();
    let own = own.chain([("GIT_CEILING_DIRECTORIES".into(), Some(ceiling.into()))]);
    inherited.map(|name| (name, None)).chain(own).collect()
}

pub fn git() -> Program {
    Program {
        path: "git".into(),
        env: git_env(),
        patience: None,
    }
}

/// Run git in a directory, and give back what it prints.
#[track_caller]
pub fn run_git(dir: &Path, words: &[&str]) -> String {
    let dir = dir.to_str().unwrap();
    let (fine, out) = git().merged(&[&["-C", dir], words].concat());
    assert!(fine, "git {words:?}: {out}");
    out
}

/// Commit a file with its own name as the content.
pub fn commit(dir: &Path, file: &str) -> String {
    commit_text(dir, file, file)
}

pub fn commit_text(dir: &Path, file: &str, text: &str) -> String {
    write(&dir.join(file), text);
    run_git(dir, &["add", file]);
    run_git(dir, &["commit", "-q", "-m", file]);
    run_git(dir, &["rev-parse", "HEAD"])
}

/// A repository with one commit on main, which has README.txt and sub/keep.txt
pub fn repository(path: &Path) {
    fs::create_dir_all(path).unwrap();
    run_git(path, &["init", "-q", "-b", "main"]);
    commit(path, "README.txt");
    commit(path, "sub/keep.txt");
}

/// What a process is started with in a directory of its own, to load the settings without starting one
pub struct Start {
    pub dir: Temp,
    pub given: Given,
}

impl Start {
    pub fn new(environment: &[(&str, &str)]) -> Self {
        let dir = Temp::new();
        let mut given = Given {
            environment: [("PATH".into(), path()), ("HOME".into(), "/somebody".into())].into(),
            // Any file that has the shipped ones next to it
            executable: root().join("Cargo.toml"),
            arguments: vec!["list".into()],
            dir: dir.to_path_buf(),
        };
        for (name, value) in git_env() {
            given.environment.extend(value.map(|value| (name, value)));
        }
        for (name, value) in environment {
            given.environment.insert(name.into(), value.into());
        }
        Start { dir, given }
    }

    pub fn conf(self, text: &str) -> Self {
        write(&self.dir.join(".pefleet/pefleet.conf"), text);
        self
    }

    pub fn load(&self) -> Loaded {
        match load(&self.given, daemon::kept) {
            Ok(loaded) => loaded,
            Err(why) => panic!("{why:?}"),
        }
    }

    pub fn stop(&self) -> Stop {
        load(&self.given, daemon::kept)
            .err()
            .expect("there are settings")
    }
}

/// A made-up session of Claude Code. Times are in seconds since the beginning of `DAY`.
pub struct Session(pub Vec<serde_json::Value>);

impl Session {
    /// A session that begins with a request
    pub fn new(at: i64, token: &str) -> Self {
        let text = format!("request `a` and `{token}`");
        Session(vec![serde_json::json!({
            "type": "user", "timestamp": time(at), "message": {"role": "user", "content": text}
        })])
    }

    pub fn says(mut self, at: i64, text: &str) -> Self {
        self.0.push(serde_json::json!({
            "type": "assistant", "timestamp": time(at), "message": {"role": "assistant", "content": text}
        }));
        self
    }

    /// One record of an answer. `numbers`: new input, written to the cache, from the cache, output
    pub fn uses(self, at: i64, id: &str, model: &str, numbers: [u64; 4]) -> Self {
        self.record(serde_json::json!({
            "type": "assistant", "timestamp": time(at),
            "message": {"role": "assistant", "id": id, "model": model, "content": [], "usage": usage(numbers)}
        }))
    }

    pub fn record(mut self, record: serde_json::Value) -> Self {
        self.0.push(record);
        self
    }

    pub fn calls(mut self, at: i64, id: &str, tool: &str, input: serde_json::Value) -> Self {
        let call = serde_json::json!({"type": "tool_use", "id": id, "name": tool, "input": input});
        self.0.push(serde_json::json!({
            "type": "assistant", "timestamp": time(at), "message": {"role": "assistant", "content": [call]}
        }));
        self
    }

    /// The result of a call, with what Claude Code records about it
    pub fn answers(mut self, at: i64, id: &str, about: serde_json::Value) -> Self {
        let result = serde_json::json!({"type": "tool_result", "tool_use_id": id, "content": "ok"});
        self.0.push(serde_json::json!({
            "type": "user", "timestamp": time(at), "toolUseResult": about,
            "message": {"role": "user", "content": [result]}
        }));
        self
    }

    /// Something that was started in the background has ended.
    pub fn notifies(mut self, at: i64, id: &str) -> Self {
        let text = format!("<task-notification>\n<task-id>{id}</task-id>");
        self.0.push(serde_json::json!({
            "type": "queue-operation", "timestamp": time(at), "content": text
        }));
        self
    }

    /// A request to the model
    pub fn asks(mut self, at: i64) -> Self {
        self.0
            .push(serde_json::json!({"type": "api-request", "timestamp": time(at)}));
        self
    }

    /// As Claude Code records a usage limit that is used up, and one for a moment if there is no `until`
    pub fn meets_limit(self, at: i64, until: Option<i64>) -> Self {
        let mut record = serde_json::json!({
            "type": "assistant", "timestamp": time(at), "isApiErrorMessage": true, "error": "rate_limit",
            "apiErrorStatus": 429, "isSidechain": false, "message": {"role": "assistant", "model": "<synthetic>",
                "content": [{"type": "text", "text": "You've hit your weekly limit"}]}
        });
        if let Some(until) = until {
            record["quotaLimits"] = serde_json::json!({
                "status": "rejected", "resetsAt": DAY + until, "rateLimitType": "seven_day"
            });
        }
        self.has(record)
    }

    /// A record of any kind
    pub fn has(mut self, record: serde_json::Value) -> Self {
        self.0.push(record);
        self
    }

    /// Records without a time, as they come last in real sessions
    pub fn keeps_books(mut self, count: usize) -> Self {
        let record = serde_json::json!({"type": "mode", "sessionId": "fixture"});
        self.0.extend(std::iter::repeat_n(record, count));
        self
    }

    pub fn text(&self) -> String {
        self.0.iter().map(|record| format!("{record}\n")).collect()
    }
}

pub fn usage([input, cache_write, cache_read, output]: [u64; 4]) -> serde_json::Value {
    serde_json::json!({"input_tokens": input, "cache_creation_input_tokens": cache_write,
        "cache_read_input_tokens": cache_read, "output_tokens": output})
}

/// 2026-12-13, in seconds since 1970
pub const DAY: i64 = 1_797_120_000;

/// Any time, in the form of the records
pub fn utc(at: i64) -> String {
    let (days, rest) = (at.div_euclid(86_400), at.rem_euclid(86_400));
    // Years begin in March here, so that a leap day is the last day of one.
    let days = days + 719_468;
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + era * 400 + i64::from(month <= 2);
    let (hour, minute, second) = (rest / 3600, rest / 60 % 60, rest % 60);
    format!("{year}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.000Z")
}

pub fn time(at: i64) -> String {
    let (hour, minute, second) = (at / 3600, at / 60 % 60, at % 60);
    format!("2026-12-13T{hour:02}:{minute:02}:{second:02}.000Z")
}

/// The files in `promised/` whose names begin and end like this, with their texts. They are what people have written who
/// use pefleet, and none of them changes after a release. docs/STABILITY.md has the promise.
pub fn promised(begin: &str, end: &str) -> Vec<(String, String)> {
    let dir = root().join("crates/pefleet/tests/promised");
    let names = fs::read_dir(&dir).unwrap();
    let names = names.map(|file| file.unwrap().file_name().into_string().unwrap());
    let mut names: Vec<String> = names
        .filter(|name| name.starts_with(begin) && name.ends_with(end))
        .collect();
    names.sort();
    assert!(!names.is_empty(), "no {begin}*{end} in {}", dir.display());
    let with_text = names.into_iter().map(|name| {
        let text = read(&dir.join(&name));
        (name, text)
    });
    with_text.collect()
}

// --- Running commands -------------------------------------------------------------

pub fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    since.as_secs() as i64
}

/// Write the directory of the stage as DIR, times of the last minutes as NOW, and commits as COMMIT.
pub fn plain(stage: &Stage, text: &str) -> String {
    let text = text.replace(&*stage.dir.to_string_lossy(), "DIR");
    let mut plain = String::new();
    for word in text.split_inclusive(|c: char| !c.is_ascii_alphanumeric()) {
        let end = word.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
        let recent = |time: i64| (now() - 300..=now()).contains(&time);
        if end.len() == 40 && end.bytes().all(|b| b.is_ascii_hexdigit()) {
            plain += &word.replace(end, "COMMIT");
        } else if end.parse().is_ok_and(recent) {
            plain += &word.replace(end, "NOW");
        } else {
            plain += word;
        }
    }
    let lines = plain.split_inclusive('\n').map(|line| {
        let shape: String = line.chars().take(20).map(digit_as_0).collect();
        if shape == "0000-00-00 00:00:00 " {
            format!("TIME {}", &line[20..])
        } else {
            line.into()
        }
    });
    lines.collect()
}

fn digit_as_0(c: char) -> char {
    if c.is_ascii_digit() { '0' } else { c }
}

/// What a command printed, as `plain` writes it
pub struct Outcome {
    pub code: Option<i32>,
    pub out: String,
    pub err: String,
}

/// Run a command in `repo`, or in the top of the stage without one.
pub fn run(stage: &Stage, backend: &str, words: &[&str], input: &str) -> Outcome {
    let mut command = stage.command(executable(), backend);
    let repo = stage.dir.join("repo");
    if repo.exists() {
        command.current_dir(&repo).env("PWD", &repo);
    }
    let words: Vec<String> = words
        .iter()
        .map(|word| word.replace("DIR", &stage.dir.to_string_lossy()))
        .collect();
    command.args(&words);
    outcome(stage, command, input)
}

pub fn outcome(stage: &Stage, mut command: Command, input: &str) -> Outcome {
    let command = command.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = command.stderr(Stdio::piped()).spawn().unwrap();
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    let output = child.wait_with_output().unwrap();
    Outcome {
        code: output.status.code(),
        out: plain(stage, &String::from_utf8(output.stdout).unwrap()),
        err: plain(stage, &String::from_utf8(output.stderr).unwrap()),
    }
}

/// Compare a text with a file in `texts/`.
pub fn expect(name: &str, actual: &str) {
    let file = root().join("crates/pefleet/tests/texts").join(name);
    let expected = read(&file);
    if actual == expected {
        return;
    }
    let new = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    write(&new, actual);
    let differs = |(a, b): &(&str, &str)| a != b;
    let (old, now) = (expected.lines(), actual.lines());
    let same = old.zip(now).take_while(|pair| !differs(pair)).count();
    let line = |text: &str| text.lines().nth(same).unwrap_or("(the end)").to_string();
    panic!(
        "texts/{name} differs at line {}. See: diff {} {}\nexpected: {}\nactual:   {}",
        same + 1,
        file.display(),
        new.display(),
        line(&expected),
        line(actual)
    );
}

pub fn put(stage: &Stage, goals: &Value) {
    let queue = json!({"version": 1, "goals": goals});
    let text = serde_json::to_string_pretty(&queue).unwrap() + "\n";
    write(&stage.queue(), &text);
}

/// An agent that the terminal knows, whatever the terminal is
pub fn worker(stage: &Stage, name: &str, pane: &str) {
    stage.agent(name, "idle 1");
    write(&stage.stub.join("blocks").join(pane), name);
    write(&stage.stub.join("pane").join(name), pane);
}

/// As long as this exists, git does not answer in a repository: it waits for the rest of its settings. After 20
/// seconds it gets on all the same, so that a call without a limit fails a test and does not hang.
pub struct Silence {
    repo: PathBuf,
    begun: Instant,
    over: Arc<AtomicBool>,
}

impl Silence {
    pub fn new(repo: &Path) -> Self {
        let pipe = repo.join(".git/silence");
        assert!(
            Command::new("mkfifo")
                .arg(&pipe)
                .status()
                .unwrap()
                .success()
        );
        run_git(repo, &["config", "include.path", "silence"]);
        let over = Arc::new(AtomicBool::new(false));
        let begun = Instant::now();
        let ended = over.clone();
        std::thread::spawn(move || {
            while !ended.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(50));
                if begun.elapsed() > Duration::from_secs(20) {
                    // Whoever reads sees the end of the file. If nobody does, this fails at once.
                    let mut options = fs::OpenOptions::new();
                    let options = options.write(true).custom_flags(libc::O_NONBLOCK);
                    let _ = options.open(&pipe);
                }
            }
        });
        Silence {
            repo: repo.into(),
            begun,
            over,
        }
    }

    /// Nobody has waited for the end of it.
    pub fn end(self) {
        assert!(self.begun.elapsed() < Duration::from_secs(20));
        self.over.store(true, Ordering::Relaxed);
        fs::remove_file(self.repo.join(".git/silence")).unwrap();
    }
}
