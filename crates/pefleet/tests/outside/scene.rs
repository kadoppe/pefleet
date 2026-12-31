//! What a test from outside can do: use pefleet, play the workers, and look at what came of it.
//!
//! The stand-ins are described in `tests/fake-herdr`, which also plays the workers of the other terminals. Helpers
//! that can fail have `track_caller`, so that a failure names the line of the test.
#![allow(dead_code, reason = "tests that are still to come need some of it")]

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::symlink;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::Duration;

use pefleet::files;
use serde_json::{Value, json};

use crate::common::pty::Pty;
use crate::common::{
    Stage, executable, now, read, repository, root, run_git, script, spawn_with_usual_signals, utc,
    within, words, write,
};

/// Every terminal has a stand-in in `tests/`. The first one is for tests that need only one.
const TERMINALS: &[&str] = &["herdr", "rex", "tmux", "orca"];

const TICK_SECS: &str = "PEFLEET_TICK_SECS";

/// How long a test waits for something before it fails
const LIMIT: Duration = Duration::from_secs(30);

/// Play a story on every terminal, on each with a queue of its own.
pub fn play(story: impl Fn(&mut Scene) + Sync) {
    play_on(TERMINALS, &under_test(), Stage::new, &story);
}

/// Play a story that has nothing to do with the terminal. It is only there so that the goals get on.
pub fn play_on_one_terminal(story: impl Fn(&mut Scene) + Sync) {
    play_on(&TERMINALS[..1], &under_test(), Stage::new, &story);
}

/// Play a story that has nothing to do with the terminal as somebody who uses pefleet for real, in no sandbox. See
/// [`Stage::outside`].
pub fn play_outside_of_a_sandbox(story: impl Fn(&mut Scene) + Sync) {
    play_on(&TERMINALS[..1], &under_test(), Stage::outside, &story);
}

/// Play a story that only this terminal has.
pub fn play_only_on(terminal: &'static str, story: impl Fn(&mut Scene) + Sync) {
    play_on(&[terminal], &under_test(), Stage::new, &story);
}

/// The same, and pefleet sees the clocks of `tests/fake-clock.c`, which [`Scene::sleep`] can move. The programs that it
/// starts see the real ones, and so does a daemon that `start` begins.
///
/// A static program, like the one for Linux in a release, loads no library. With that, the test passes without testing
/// anything. `FAKE_CLOCK=required` makes this a failure. CI sets it, so that nobody misses it if they stop running there.
pub fn play_with_fake_clock(story: impl Fn(&mut Scene) + Sync) {
    if is_static(&under_test()) {
        let required = std::env::var_os("FAKE_CLOCK").is_some_and(|value| value == "required");
        assert!(!required, "a static pefleet cannot have the fake clock");
        eprintln!("not tested, because a static pefleet cannot have the fake clock");
        return;
    }
    play_on_one_terminal(|s| {
        s.fake_clock();
        story(s);
    });
}

/// Play a story that the pefleet in `PEFLEET_BEFORE` begins, which is that of an older release. [`Scene::update`] puts the
/// one under test in its place. The story is played on every terminal that the older one knows.
///
/// Without the variable, the test passes without testing anything.
pub fn play_with_update(story: impl Fn(&mut Scene) + Sync) {
    let Some(before) = named("PEFLEET_BEFORE") else {
        eprintln!("not tested, because PEFLEET_BEFORE does not name an older pefleet");
        return;
    };
    let mut terminals = TERMINALS.to_vec();
    terminals.retain(|terminal| {
        let known = knows(&before, terminal);
        if !known {
            eprintln!("not tested on {terminal}, which the older pefleet does not know");
        }
        known
    });
    assert!(!terminals.is_empty(), "the older pefleet knows no terminal");
    play_on(&terminals, &before, Stage::outside, &story);
}

/// Can this pefleet use the terminal? Any other trouble is a failure, so that it does not pass for an unknown terminal.
#[track_caller]
fn knows(program: &Path, terminal: &str) -> bool {
    let stage = Stage::outside();
    let output = stage.command(program, terminal).arg("init").output();
    let output = output.unwrap();
    let said = String::from_utf8_lossy(&output.stderr);
    let unknown = said.contains(&format!("invalid PEFLEET_BACKEND: {terminal} "));
    assert!(output.status.success() || unknown, "pefleet init: {said}");
    !unknown
}

fn play_on(
    terminals: &[&'static str],
    program: &Path,
    stage: fn() -> Stage,
    story: &(impl Fn(&mut Scene) + Sync),
) {
    let test = thread::current().name().unwrap_or("a test").to_string();
    let failed = thread::scope(|scope| {
        let start = |terminal: &&'static str| {
            let terminal = *terminal;
            // A panic says the name of its thread.
            let thread = thread::Builder::new().name(format!("{test} on {terminal}"));
            let play = move || play_once(terminal, program, stage(), story);
            thread.spawn_scoped(scope, play).unwrap()
        };
        let playing: Vec<_> = terminals.iter().map(start).collect();
        let ends = playing.into_iter().map(|thread| thread.join());
        ends.filter(Result::is_err).count()
    });
    let all = terminals.len();
    assert!(failed == 0, "failed on {failed} of {all} terminals");
}

fn play_once(terminal: &'static str, program: &Path, stage: Stage, story: &impl Fn(&mut Scene)) {
    let mut scene = Scene::new(terminal, program, stage);
    story(&mut scene);
    // A round survives a crash while it handles one goal, and only the log tells.
    assert!(!scene.log().contains("crashed"), "pefleet crashed");
    let dir = scene.stage.dir.to_path_buf();
    drop(scene);
    let gone = !dir.exists();
    assert!(gone, "something still writes to {}", dir.display());
}

/// A queue of its own, with a terminal and whatever the test adds
pub struct Scene {
    pub stage: Stage,
    pub terminal: &'static str,
    /// The pefleet that commands run
    program: PathBuf,
    settings: Vec<(String, String)>,
    /// Variables that commands do not get at all
    unset: Vec<String>,
}

impl Scene {
    fn new(terminal: &'static str, program: &Path, stage: Stage) -> Self {
        let mut scene = Scene {
            stage,
            terminal,
            program: program.to_path_buf(),
            settings: vec![],
            unset: vec![],
        };
        for (name, value) in [
            ("PEFLEET_WORKTREE", "0"),
            ("PEFLEET_REQUIRE_COMMIT", "1"),
            ("PEFLEET_VERIFY_SECS", "1"),
            ("PEFLEET_IDLE_GRACE_SECS", "0"),
            ("PEFLEET_MAX_PARALLEL", "2"),
            ("PEFLEET_TIMEOUT_MIN", "60"),
            ("PEFLEET_PARK_HOLDS", "1"),
            ("PEFLEET_REX_READY_SECS", "3"),
            ("PEFLEET_TMUX_READY_SECS", "3"),
            ("PEFLEET_ORCA_READY_SECS", "3"),
            // The daemon ends when no goal can go on by itself. To stay then is the real default.
            ("PEFLEET_WAIT_HUMAN", "0"),
        ] {
            scene.set(name, value);
        }
        scene.run("init");
        scene
    }

    // --- Using pefleet ---

    /// A setting for the commands that follow
    pub fn set(&mut self, name: &str, value: &str) {
        self.settings.push((name.into(), value.into()));
    }

    /// Leave out a setting of the test from now on, so that the one of the stage counts again.
    pub fn forget(&mut self, name: &str) {
        self.settings.retain(|(set, _)| set != name);
    }

    /// From now on, commands do not get this variable at all, also not from the stage, as for somebody who has never set it.
    pub fn unset(&mut self, name: &str) {
        self.forget(name);
        self.unset.push(name.into());
    }

    /// From now on, commands call pefleet by this path, such as a link to it.
    pub fn call_by(&mut self, path: &Path) {
        self.program = path.to_path_buf();
    }

    /// From now on, commands run the pefleet under test. What already runs goes on as it is, and the
    /// older program stays where it was, also for the hooks of its workers. See [`play_with_update`].
    pub fn update(&mut self) {
        self.program = under_test();
    }

    /// Where the files that come with the pefleet of this scene are: those of the repository for a build, and those of
    /// the archive for an unpacked release. A test that expects pefleet's own files takes them from here, not from [`root`].
    /// While a daemon runs, commands use the copy that it has kept in the home instead.
    pub fn shipped(&self) -> PathBuf {
        files::shipped(&self.program)
    }

    /// Run a command that has to succeed, such as `reject a 'go with plan B'`, and give back what it says.
    /// Single quotes hold words together. Paths start at [`Scene::dir`].
    #[track_caller]
    pub fn run(&self, line: &str) -> String {
        let (code, said) = self.said(self.pefleet(line));
        assert_eq!(code, Some(0), "pefleet {line}: {said}");
        said
    }

    /// The same in another directory, as somebody who has gone there
    #[track_caller]
    pub fn run_in(&self, dir: &Path, line: &str) -> String {
        let mut command = self.pefleet(line);
        command.current_dir(dir).env("PWD", dir);
        let (code, said) = self.said(command);
        assert_eq!(code, Some(0), "pefleet {line} in {}: {said}", dir.display());
        said
    }

    /// Run a command that pefleet has to refuse, and give back what it says.
    #[track_caller]
    pub fn refused(&self, line: &str) -> String {
        let (code, said) = self.said(self.pefleet(line));
        assert_eq!(code, Some(1), "pefleet {line}: {said}");
        said
    }

    /// Run a command that may be refused, and give back its exit code.
    #[track_caller]
    pub fn try_run(&self, line: &str) -> Option<i32> {
        self.said(self.pefleet(line)).0
    }

    /// Start `run`. It ends with the test at the latest.
    #[track_caller]
    pub fn daemon(&self) -> Daemon {
        let (command, said) = self.run_in_background();
        Daemon(start(command, &said))
    }

    /// The same in another directory, as somebody who has gone there
    #[track_caller]
    pub fn daemon_in(&self, dir: &Path) -> Daemon {
        let (mut command, said) = self.run_in_background();
        command.current_dir(dir).env("PWD", dir);
        Daemon(start(command, &said))
    }

    /// Start `wait`. It ends with the test at the latest.
    #[track_caller]
    pub fn wait_in_background(&self) -> Daemon {
        let said = File::create(self.stage.stub.join("wait.said")).unwrap();
        Daemon(start(self.pefleet("wait"), &said))
    }

    /// Start another command in the background, for a test that sends it signals or runs two at once. It ends with the
    /// test at the latest, and [`Daemon::ends`] gives its exit code.
    #[track_caller]
    pub fn in_background(&self, line: &str) -> Daemon {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let said = File::create(self.stage.stub.join(format!("background.{n}"))).unwrap();
        let mut command = self.pefleet(line);
        let copy = || said.try_clone().unwrap();
        Daemon(spawn_with_usual_signals(
            command.stdout(copy()).stderr(copy()),
        ))
    }

    /// The same, and what it prints goes to this file in the directory of the stand-ins, and what it complains about to
    /// another one beside it. For a command whose output a test reads, such as `wait --json`.
    #[track_caller]
    pub fn in_background_to(&self, line: &str, name: &str) -> (Daemon, PathBuf) {
        let said = self.stage.stub.join(name);
        let complained = self.stage.stub.join(format!("{name}.complained"));
        let mut command = self.pefleet(line);
        command.stdout(File::create(&said).unwrap());
        command.stderr(File::create(complained).unwrap());
        (Daemon(spawn_with_usual_signals(&mut command)), said)
    }

    /// Keep the pipe open without draining it until the recipient disconnects.
    pub fn unread_pipe(&self, line: &str) -> (Daemon, io::PipeReader) {
        let (reader, writer) = io::pipe().unwrap();
        let mut command = self.pefleet(line);
        command.stdout(writer).stderr(Stdio::null());
        (Daemon(spawn_with_usual_signals(&mut command)), reader)
    }

    /// Run a command whose output nobody reads any more, and give back its exit code.
    #[track_caller]
    pub fn nobody_reads(&self, line: &str) -> Option<i32> {
        let (reader, writer) = io::pipe().unwrap();
        drop(reader);
        let mut command = self.pefleet(line);
        command.stdout(writer).stderr(Stdio::null());
        let mut running = Daemon(command.spawn().unwrap());
        running.ends()
    }

    /// Run a command as the leader of a process group of its own, which the test may end as a whole. Gives back its exit
    /// code.
    #[track_caller]
    pub fn try_run_in_a_group_of_its_own(&self, line: &str) -> Option<i32> {
        let mut command = self.pefleet(line);
        command.process_group(0);
        self.said(command).0
    }

    /// Start `run` for a test that sends it signals, see [`spawn_with_usual_signals`]
    #[track_caller]
    pub fn daemon_with_usual_signals(&self) -> Daemon {
        let (mut command, said) = self.run_in_background();
        let copy = || said.try_clone().unwrap();
        Daemon(spawn_with_usual_signals(
            command.stdout(copy()).stderr(copy()),
        ))
    }

    /// `run`, and the file for what it says
    #[track_caller]
    fn run_in_background(&self) -> (Command, File) {
        let mut command = self.pefleet("run");
        if !self.settings.iter().any(|(name, _)| name == TICK_SECS) {
            command.env(TICK_SECS, "0.2");
        }
        let mut file = OpenOptions::new();
        let file = file.create(true).append(true).open(self.said_by_run());
        (command, file.unwrap())
    }

    /// Start the view in a terminal of 150 x 44.
    #[track_caller]
    pub fn view(&self, name: &str) -> (Pty, Daemon) {
        self.start_view(&name.replace('/', "_"), self.pefleet(name))
    }

    /// The same, and what the view starts finds its terminal as `/dev/tty`
    #[track_caller]
    pub fn view_with_tty(&self, name: &str) -> (Pty, Daemon) {
        let mut command = self.pefleet(name);
        let take = || {
            // SAFETY: neither of the two touches memory of ours, and both are allowed between fork and exec.
            let is_own =
                unsafe { libc::setsid() != -1 && libc::ioctl(0, libc::TIOCSCTTY as _, 0) != -1 };
            if is_own {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        };
        // SAFETY: as above
        unsafe { command.pre_exec(take) };
        self.start_view(name, command)
    }

    #[track_caller]
    fn start_view(&self, name: &str, command: Command) -> (Pty, Daemon) {
        self.view_on(name, command, Pty::new())
    }

    pub fn narrow_inbox(&self) -> (Pty, Daemon) {
        let pty = Pty::like(crate::common::pty::Kind {
            columns: 40,
            lines: 10,
            ..Default::default()
        });
        self.view_on("inbox", self.pefleet("inbox"), pty)
    }

    fn view_on(&self, name: &str, mut command: Command, pty: Pty) -> (Pty, Daemon) {
        pty.give_to(&mut command);
        command.stderr(File::create(self.stage.stub.join(format!("{name}.said"))).unwrap());
        let top = Daemon(command.spawn().unwrap());
        (pty, top)
    }

    /// Why `run` refuses to start is not in the log.
    fn said_by_run(&self) -> PathBuf {
        self.stage.stub.join("run.said")
    }

    /// Run a program to its end. Gives the exit code and all that it has said.
    #[track_caller]
    fn said(&self, command: Command) -> (Option<i32>, String) {
        self.said_within(LIMIT, command)
    }

    #[track_caller]
    fn said_within(&self, limit: Duration, command: Command) -> (Option<i32>, String) {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        // Not a pipe: something that outlives the program could keep that open.
        let path = self.stage.stub.join(format!("said.{n}"));
        let words: Vec<_> = command.get_args().collect();
        let what = format!("{:?} {words:?}", command.get_program());
        let mut running = Daemon(start(command, &File::create(&path).unwrap()));
        let ended = within(limit, || !running.is_running());
        let said = read(&path);
        assert!(ended, "it does not end: {what}\n{said}");
        (running.0.wait().unwrap().code(), said)
    }

    /// Did a daemon still run for the queue in this directory? It is stopped.
    #[track_caller]
    pub fn had_daemon(&self, home: &Path) -> bool {
        let mut command = self.pefleet("stop");
        command.env("PEFLEET_HOME", home);
        let (code, said) = self.said(command);
        assert_eq!(code, Some(0), "{said}");
        !said.contains("No daemon is running")
    }

    /// `tests/real-run.sh` for this terminal, as a person calls it who has settings and a queue of their own. Their home
    /// is the directory of the test.
    pub fn real_run(&self, options: &[&str]) -> Command {
        let mut command = self.command(root().join("tests/real-run.sh"));
        command.arg(self.terminal).args(options);
        command
            .env("PEFLEET_UNDER_TEST", under_test())
            .env("REAL_RUN_FAST", "1")
            .env("HERDR_ENV", "1")
            .env("HOME", &*self.stage.dir);
        command
    }

    /// Run a script of somebody who has `pefleet` in their `PATH`. It has to succeed.
    #[track_caller]
    pub fn run_script(&self, text: &str, words: &[&str]) -> String {
        let bin = self.stage.dir.join("script-bin");
        if fs::create_dir(&bin).is_ok() {
            symlink(&self.program, bin.join("pefleet")).unwrap();
        }
        let file = bin.join("script.sh");
        write(&file, text);
        let mut command = self.command("bash".into());
        command.arg(file).args(words);
        let mut variables = command.get_envs();
        let path = variables.find(|(name, _)| *name == "PATH").unwrap();
        let mut all = OsString::from(bin);
        all.push(":");
        all.push(path.1.unwrap());
        command.env("PATH", all);
        // It calls many commands, one after the other.
        let (code, said) = self.said_within(4 * LIMIT, command);
        assert_eq!(code, Some(0), "{said}");
        said
    }

    pub(super) fn pefleet(&self, line: &str) -> Command {
        let mut command = self.command(self.program.clone());
        command.args(words(line));
        command
    }

    fn command(&self, program: PathBuf) -> Command {
        let mut command = self.stage.command(program, self.terminal);
        // Other tests want these of the stage.
        command
            .env_remove("PEFLEET_AGENT_ARGS")
            .env_remove("HERDR_ENV")
            .env_remove("LC_ALL")
            .env_remove("CLAUDECODE")
            .env_remove("CLAUDE_CONFIG_DIR")
            .envs(std::env::var_os("LC_ALL").map(|locale| ("LC_ALL", locale)))
            .env(TICK_SECS, "1");
        let dir = self.dir();
        command.current_dir(&dir).env("PWD", dir);
        command.envs(self.settings.iter().cloned());
        for name in &self.unset {
            command.env_remove(name);
        }
        command
    }

    // --- The clock ---

    /// For [`play_with_fake_clock`]
    #[track_caller]
    fn fake_clock(&mut self) {
        let library = self.stage.dir.join("fake-clock.so");
        let (kind, variable) = match cfg!(target_vendor = "apple") {
            true => ("-dynamiclib", "DYLD_INSERT_LIBRARIES"),
            // For `syscall`
            false => ("-D_GNU_SOURCE", "LD_PRELOAD"),
        };
        let options = [kind, "-shared", "-fPIC"];
        // Same source and flags for the whole test binary. The clocks and the
        // loaded file still belong to just this scene.
        static CLOCK: std::sync::OnceLock<(Vec<u8>, fs::Permissions)> = std::sync::OnceLock::new();
        let (bytes, mode) = CLOCK.get_or_init(|| {
            self.compile(&root().join("tests/fake-clock.c"), &library, &options);
            (
                fs::read(&library).unwrap(),
                fs::metadata(&library).unwrap().permissions(),
            )
        });
        if !library.exists() {
            fs::write(&library, bytes).unwrap();
            fs::set_permissions(&library, mode.clone()).unwrap();
        }
        self.set(variable, library.to_str().unwrap());
    }

    #[track_caller]
    fn compile(&self, source: &Path, result: &Path, options: &[&str]) {
        let mut cc = Command::new("cc");
        cc.args(options).args(["-Wall", "-Werror", "-o"]);
        cc.arg(result).arg(source);
        let (code, said) = self.said(cc);
        assert_eq!(code, Some(0), "cc: {said}");
    }

    /// The machine has been asleep for so long in total. Its clocks jump, and nothing else happens.
    pub fn sleep(&self, secs: u32) {
        // In one step, so that nobody reads half of it
        let new = self.stage.stub.join("slept.new");
        write(&new, &secs.to_string());
        fs::rename(new, self.stage.stub.join("slept")).unwrap();
    }

    /// Only the wall clock is this many seconds ahead. No sleep is recorded.
    pub fn ahead(&self, secs: u32) {
        let new = self.stage.stub.join("ahead.new");
        write(&new, &secs.to_string());
        fs::rename(new, self.stage.stub.join("ahead")).unwrap();
    }

    // --- git ---

    /// From now on, when pefleet asks git the nth question with this text in it, this runs before git answers. It is for
    /// what happens between two looks of one command. `$PEFLEET` is pefleet, with a git that does nothing else.
    #[track_caller]
    pub fn before_git(&mut self, question: &str, nth: u32, action: &str) {
        let bin = self.stage.dir.join("busy-bin");
        fs::create_dir_all(&bin).unwrap();
        // Without the settings, so that a second call does not find the git of the first one.
        let command = self.stage.command(&self.program, self.terminal);
        let mut variables = command.get_envs();
        let path = variables.find(|(name, _)| *name == "PATH").unwrap();
        let path = path.1.unwrap().to_str().unwrap().to_string();
        let asked = self.stage.stub.join("git-was-asked");
        write(&asked, "");
        let (asked, pefleet) = (asked.display(), &self.program);
        let text = format!(
            "#!/bin/sh
PATH='{path}'
PEFLEET='{}'
case \"$*\" in *\"{question}\"*)
  echo >> '{asked}'
  if [ \"$(wc -l < '{asked}')\" -eq {nth} ]; then {action}; fi ;;
esac
exec git \"$@\"",
            pefleet.display()
        );
        script(&bin.join("git"), &text);
        self.set("PATH", &format!("{}:{path}", bin.display()));
    }

    // --- What is there ---

    /// Where commands run: the repository if there is one, or else an empty directory
    pub fn dir(&self) -> PathBuf {
        let repo = self.stage.dir.join("repo");
        if repo.exists() {
            repo
        } else {
            self.stage.dir.to_path_buf()
        }
    }

    /// Create a repository with one commit on main, and work there from now on. Goals get worktrees.
    #[track_caller]
    pub fn repository(&mut self) {
        repository(&self.stage.dir.join("repo"));
        self.set("PEFLEET_WORKTREE", "1");
    }

    pub fn worktree(&self, id: &str) -> PathBuf {
        self.stage.dir.join("repo.worktrees").join(id)
    }

    /// Run git in the repository, and give back what it prints.
    #[track_caller]
    pub fn git(&self, line: &str) -> String {
        let words = words(line);
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        run_git(&self.dir(), &words)
    }

    /// Work that somebody has begun without pefleet: a branch with one commit, in a worktree beside the repository. Gives
    /// back the path of that.
    #[track_caller]
    pub fn existing_work(&self, branch: &str) -> String {
        let place = format!("../{branch}");
        self.git(&format!("worktree add -q -b {branch} {place}"));
        write(&self.dir().join(&place).join("old.txt"), "old\n");
        self.git(&format!("-C {place} add old.txt"));
        self.git(&format!("-C {place} commit -q -m old"));
        place
    }

    /// The commit that a branch is at
    #[track_caller]
    pub fn tip(&self, branch: &str) -> String {
        self.git(&format!("rev-parse --verify refs/heads/{branch}"))
    }

    #[track_caller]
    pub fn has_branch(&self, name: &str) -> bool {
        let found = self.git(&format!("for-each-ref refs/heads/{name}"));
        !found.is_empty()
    }

    /// Write `steps.json`, for `add ... --steps-file steps.json`.
    #[track_caller]
    pub fn steps(&self, steps: &Value) {
        write(&self.dir().join("steps.json"), &steps.to_string());
    }

    /// A check or a watcher of the person's own, in bash
    #[track_caller]
    pub fn extension(&self, name: &str, text: &str) {
        let path = self.stage.home().join("extensions").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        script(&path, &format!("#!/usr/bin/env bash\n{text}"));
    }

    /// The same with the whole text, as somebody has written it
    #[track_caller]
    pub fn extension_as_it_is(&self, name: &str, text: &str) {
        let path = self.stage.home().join("extensions").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        script(&path, text);
    }

    /// The same in C, for a test that cannot have a program of the system in between
    #[track_caller]
    pub fn extension_in_c(&self, name: &str, text: &str) {
        let source = self.stage.dir.join(format!("{name}.c"));
        write(&source, text);
        let path = self.stage.home().join("extensions").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        self.compile(&source, &path, &[]);
    }

    /// The directory for the notes of a goal
    pub fn goal_dir(&self, id: &str) -> PathBuf {
        self.stage.home().join("goals").join(id)
    }

    /// Change a goal as a person does who edits the queue by hand.
    #[track_caller]
    pub fn edit(&self, id: &str, key: &str, value: Value) {
        let mut queue: Value = serde_json::from_str(&read(&self.stage.queue())).unwrap();
        let mut goals = queue["goals"].as_array_mut().unwrap().iter_mut();
        goals.find(|goal| goal["id"] == id).unwrap()[key] = value;
        write(&self.stage.queue(), &queue.to_string());
    }

    /// Put a file among the verdicts from outside, as a program does that writes it under another name first.
    #[track_caller]
    pub fn verdict_file(&self, name: &str, text: &str) {
        let dir = self.home().join("verdicts");
        fs::create_dir_all(&dir).unwrap();
        let new = dir.join(format!("{name}.tmp"));
        write(&new, text);
        fs::rename(new, dir.join(format!("{name}.json"))).unwrap();
    }

    /// A verdict from outside, such as `approve`, for the stop at which a goal waits now. As an adapter does it, everything
    /// about the stop comes from `gates`.
    #[track_caller]
    pub fn verdict(&self, id: &str, verdict: &str) {
        let gates = self.run("gates");
        let mut stops = gates
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap());
        let Some(stop) = stops.find(|stop| stop["goal"] == id) else {
            panic!("{id} waits at no gate: {gates}");
        };
        let mut answer = json!({"verdict": verdict, "source": "example-review"});
        for key in ["goal", "gate", "since"] {
            answer[key] = stop[key].clone();
        }
        self.verdict_file(&format!("{id}.{}", stop["since"]), &answer.to_string());
    }

    // --- The workers ---

    /// What the worker of a goal does with its next request: `done`, `working`, `human`, `commit:FILE`, ...
    pub fn behave(&self, id: &str, behavior: &str) {
        self.stage.behave(&format!("pf-{id}"), behavior);
    }

    /// The worker of a goal is Codex in Herdr, and loses so many requests while it comes up, as the real one did once.
    pub fn comes_up_slowly(&self, id: &str, requests: u32) {
        self.stage.comes_up(&format!("pf-{id}"), requests);
    }

    /// The messages of the person in the records of Codex for the worker of a goal, as the stand-in for Herdr writes them
    pub fn codex_messages(&self, id: &str) -> Vec<String> {
        let Ok(file) = fs::read_to_string(self.stage.stub.join("rollout").join(format!("pf-{id}")))
        else {
            return Vec::new();
        };
        let lines = read(Path::new(file.trim()));
        let records = lines
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap());
        let messages = records.filter(|record| record["payload"]["role"] == "user");
        messages
            .map(|record| {
                record["payload"]["content"][0]["text"]
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect()
    }

    /// Write a transcript for the worker of a goal, whose last record is from now and leaves nothing open. If it has met a
    /// usage limit, the record is from after that.
    #[track_caller]
    pub fn transcript(&self, id: &str) {
        self.records(id, "{}");
    }

    /// The worker of a goal has met a usage limit that ends in so many seconds, if the agent says when. It is idle then.
    #[track_caller]
    pub fn meets_limit(&self, id: &str, ends_in: Option<u32>) {
        let quota = ends_in.map(|secs| {
            format!(r#"quotaLimits: {{status: "rejected", resetsAt: ((now | floor) + {secs}), rateLimitType: "five_hour"}},"#)
        });
        let quota = quota.unwrap_or_default();
        self.records(
            id,
            &format!(
                r#"{{isApiErrorMessage: true, {quota} error: "rate_limit", apiErrorStatus: 429}}"#
            ),
        );
        self.stage.agent(&format!("pf-{id}"), "idle 99");
    }

    /// The worker of a goal is Codex CLI, and has met a usage limit that ends in so many seconds. Its record is where Codex
    /// would write it today, as Codex 0.177.3 writes it. It is idle then.
    #[track_caller]
    pub fn codex_meets_limit(&self, id: &str, ends_in: u32) {
        let goal = self.goal(id);
        let (dir, token) = (&goal["workdir"], &goal["token"]);
        let mut date = Command::new("date");
        date.args(["-u", "+%Y/%m/%d %Y-%m-%dT%H:%M:%S.000Z %s"]);
        let (_, said) = self.said(date);
        let words: Vec<&str> = said.split_whitespace().collect();
        let [day, at, now] = words[..] else {
            panic!("date: {said}")
        };
        let until = now.parse::<i64>().unwrap() + i64::from(ends_in);
        let line = |kind: &str, payload: Value| {
            json!({"timestamp": at, "type": kind, "payload": payload}).to_string()
        };
        let text = format!("Do it. `{id}` and `{}`", token.as_str().unwrap());
        let content = json!([{"type": "input_text", "text": text}]);
        let limits =
            json!({"primary": {"used_percent": 100.0, "window_minutes": 300, "resets_at": until}});
        let error = json!({"message": "You've hit your usage limit.", "codex_error_info": "usage_limit_exceeded"});
        let lines = [
            line(
                "session_meta",
                json!({"id": format!("thread-{id}"), "cwd": dir}),
            ),
            line(
                "response_item",
                json!({"type": "message", "role": "user", "content": content}),
            ),
            line(
                "event_msg",
                json!({"type": "token_count", "info": null, "rate_limits": limits}),
            ),
            line(
                "event_msg",
                json!({"type": "task_complete", "turn_id": "u", "error": error}),
            ),
        ];
        let sessions = self.stage.dir.join("codex/sessions").join(day);
        write(
            &sessions.join(format!("rollout-{id}.jsonl")),
            &(lines.join("\n") + "\n"),
        );
        self.stage.agent(&format!("pf-{id}"), "idle 99");
    }

    /// The text of the record in the transcript of the worker of a goal was cut in the middle of emojis, as Claude Code
    /// does with long text: a first half of a surrogate pair without its second half stands in its middle and at its end.
    #[track_caller]
    pub fn cuts_emojis(&self, id: &str) {
        let file = self.transcript_file(id);
        let half = r"\ud83d";
        let cut = read(&file)
            .replacen("I got ", &format!("I got {half} "), 1)
            .replacen("`\"", &format!("`{half}\""), 1);
        assert_eq!(cut.matches(half).count(), 2, "{cut}");
        write(&file, &cut);
    }

    /// Where the transcript of the worker of a goal is
    pub fn transcript_file(&self, id: &str) -> PathBuf {
        let dir = self.goal(id)["workdir"].as_str().unwrap().to_string();
        let name = dir.replace(|c: char| !c.is_ascii_alphanumeric(), "-");
        let projects = self.stage.dir.join("projects");
        projects.join(name).join(format!("{id}.jsonl"))
    }

    /// Write a transcript for the worker of a goal, with one record of its agent from now that has `more` in it.
    #[track_caller]
    fn records(&self, id: &str, more: &str) {
        let goal = self.goal(id);
        let token = &goal["token"];
        let record = r#"{type: "assistant", timestamp: ([now | floor, $after + 1] | max | todate),
            message: {role: "assistant", content: "I got `\($id)` and `\($token)`"}}"#;
        let record = format!("{record} + {more}");
        let mut jq = Command::new("jq");
        let after = goal["usage_limit"]["at"].as_i64().unwrap_or(0);
        jq.args(["-cn", "--argjson", "after", &after.to_string()]);
        jq.args(["--arg", "id", id, "--arg", "token"]);
        jq.args([token.as_str().unwrap(), &record]);
        let (code, said) = self.said(jq);
        assert_eq!(code, Some(0), "jq: {said}");
        write(&self.transcript_file(id), &said);
    }

    /// Has the worker of a goal got its first request, and done with it what it does by itself? Then a test can go on
    /// with [`Scene::finish`]. Later requests make no difference here. On tmux, the hooks of the worker report the request
    /// only after this, so a test that runs there has to wait for that too.
    pub fn has_request(&self, id: &str) -> bool {
        !read(&self.stage.stub.join(format!("token.pf-{id}"))).is_empty()
    }

    /// A worker that was left `working` declares its step done.
    #[track_caller]
    pub fn finish(&self, id: &str) {
        let token = read(&self.stage.stub.join(format!("token.pf-{id}")));
        assert!(!token.is_empty(), "the worker of {id} has no request");
        self.declares(id, &token, "idle 99");
    }

    /// The worker of a goal declares a step done with this token, which need not be that of its last request, and is in
    /// this state then, such as `idle 99`. The terminal sees the state as new only if its second word has changed.
    #[track_caller]
    pub fn declares(&self, id: &str, token: &str, state: &str) {
        self.replies(id, &format!("PEFLEET_DONE: {id} {token}"), state);
    }

    pub fn replies(&self, id: &str, line: &str, state: &str) {
        let screen = OpenOptions::new().append(true).open(self.screen_file(id));
        writeln!(screen.unwrap(), "⏺ {line}").unwrap();
        self.report(
            id,
            &json!({"hook_event_name": "Stop", "last_assistant_message": line}),
        );
        self.stage.agent(&format!("pf-{id}"), state);
    }

    /// The token of the last request that the worker of a goal has got
    pub fn token(&self, id: &str) -> String {
        read(&self.stage.stub.join(format!("token.pf-{id}")))
    }

    /// Every trace of what was sent to the worker of a goal goes: its screen, and what its hooks have reported.
    #[track_caller]
    pub fn forget_requests(&self, id: &str) {
        write(&self.screen_file(id), "");
        let Ok(launches) = fs::read_dir(self.home().join("workers").join(id)) else {
            return;
        };
        for launch in launches {
            let events = launch.unwrap().path().join("events.jsonl");
            if events.exists() {
                let kept = read(&events);
                let kept = kept
                    .lines()
                    .filter(|line| !line.contains("UserPromptSubmit"));
                write(
                    &events,
                    &kept.map(|line| format!("{line}\n")).collect::<String>(),
                );
            }
        }
    }

    /// The worker of a goal has called a tool so many seconds ago, and waits for it since: the last record of its transcript
    /// is the call. Its step began long before, see [`Scene::began_long_ago`].
    #[track_caller]
    pub fn waits_for_tool(&self, id: &str, tool: &str, secs: i64) {
        let token = self.goal(id)["token"].as_str().unwrap().to_string();
        let ago = |more: i64| utc(now() - secs - more);
        let request = format!("request `{id}` and `{token}`");
        let done = json!([{"type": "tool_result", "tool_use_id": "toolu_1", "content": "ok"}]);
        let call = |n: u32, name: &str, input: Value| json!([{"type": "tool_use", "id": format!("toolu_{n}"), "name": name, "input": input}]);
        let records = [
            json!({"type": "user", "timestamp": ago(30), "message": {"role": "user", "content": request}}),
            json!({"type": "assistant", "timestamp": ago(20),
                "message": {"role": "assistant", "content": call(1, "Read", json!({}))}}),
            json!({"type": "user", "timestamp": ago(19), "message": {"role": "user", "content": done}}),
            json!({"type": "assistant", "timestamp": ago(0),
                "message": {"role": "assistant", "content": call(2, tool, json!({"command": "make slow-check"}))}}),
            json!({"type": "mode", "sessionId": "fixture"}),
        ];
        let text: String = records.iter().map(|record| format!("{record}\n")).collect();
        write(&self.transcript_file(id), &text);
    }

    /// The step of a goal began 50 minutes ago, so that its transcript decides and not the time since the request. This is
    /// less than the default limit of 60 minutes.
    #[track_caller]
    pub fn began_long_ago(&self, id: &str) {
        let at = self.goal(id)["started_at"].as_i64().unwrap();
        self.edit(id, "started_at", json!(at - 3000));
    }

    /// Under tmux and in Orca, what counts is what the hooks of the worker report. Elsewhere there are none.
    #[track_caller]
    fn report(&self, id: &str, event: &Value) {
        let Ok(launches) = fs::read_dir(self.home().join("workers").join(id)) else {
            return;
        };
        for launch in launches {
            let events = launch.unwrap().path().join("events.jsonl");
            if events.exists() {
                let input = self.stage.stub.join("event");
                write(&input, &event.to_string());
                let mut command = self.command(self.program.clone());
                command.arg("worker-event").arg(&events);
                command.stdin(File::open(&input).unwrap());
                let (code, said) = self.said(command);
                assert_eq!(code, Some(0), "worker-event: {said}");
            }
        }
    }

    fn screen_file(&self, id: &str) -> PathBuf {
        self.stage.stub.join("out").join(format!("pf-{id}"))
    }

    /// What the terminal shows of the worker of a goal
    pub fn screen(&self, id: &str) -> String {
        read(&self.screen_file(id))
    }

    /// The last thing that the worker of a goal was asked to do
    #[track_caller]
    pub fn last_request(&self, id: &str) -> String {
        let screen = "\n".to_string() + &self.screen(id);
        let Some((_, request)) = screen.rsplit_once("\n❯ ") else {
            panic!("the worker of {id} has no request");
        };
        request.into()
    }

    /// How often a text was sent to the worker of a goal
    pub fn prompts(&self, id: &str) -> usize {
        let call = format!("agent prompt pf-{id} ");
        self.stage.count("calls.log", &call)
    }

    /// The program of the worker ends. Its place may still be there.
    pub fn worker_exits(&self, id: &str) {
        self.stage.end_agent(&format!("pf-{id}"));
    }

    /// The program of the agent is being replaced, so whatever starts it gets an error, or it is whole again.
    pub fn agent_is_whole(&self, yes: bool) {
        let broken = self.stage.stub.join("broken");
        if yes {
            fs::remove_file(broken).unwrap();
        } else {
            write(&broken, "");
        }
    }

    /// The time has come for the other attempt to start the agent of a goal.
    pub fn minute_passes(&self, id: &str) {
        let mut failed = self.goal(id)["failed_start"].clone();
        let at = failed["again_at"].as_i64().expect("it waits for nothing");
        failed["again_at"] = (at - 60).into();
        self.edit(id, "failed_start", failed);
    }

    /// The time has come for a goal that waits for the end of a usage limit.
    pub fn limit_ends(&self, id: &str) {
        let mut limit = self.goal(id)["usage_limit"].clone();
        assert!(limit["again_at"].is_number(), "{id} waits for nothing");
        limit["again_at"] = limit["since"].clone();
        if limit["until"].is_number() {
            limit["until"] = (limit["at"].as_i64().unwrap() + 1).into();
        }
        self.edit(id, "usage_limit", limit);
    }

    /// How often the agent of a goal was started, also in vain
    pub fn starts(&self, id: &str) -> usize {
        let call = format!("agent start pf-{id} ");
        self.stage.count("calls.log", &call)
    }

    /// From now on, the terminal answers every question with an error, or it answers again.
    pub fn terminal_answers(&self, yes: bool) {
        let silence = self.stage.stub.join("unreachable");
        if yes {
            fs::remove_file(silence).unwrap();
        } else {
            write(&silence, "");
        }
    }

    /// A script that runs before the terminal closes a place, with `$STUB` for the files of the stand-ins, `$PEFLEET`
    /// for pefleet and the directory of the queue as its environment. If it fails, the place stays.
    pub fn on_close(&self, script: &str) {
        let (pefleet, home) = (&self.program, self.home());
        let known = format!(
            "PEFLEET='{}'; export PEFLEET_HOME='{}'\n",
            pefleet.display(),
            home.display()
        );
        write(&self.stage.stub.join("on-close"), &(known + script));
    }

    /// In Herdr, a person gives the agent of a goal another name, or moves it to another place.
    pub fn agent_is_now(&self, id: &str, name: &str, pane: &str) {
        let stub = &self.stage.stub;
        for part in ["agents", "cwd", "out"] {
            let part = stub.join(part);
            fs::rename(part.join(format!("pf-{id}")), part.join(name)).unwrap();
        }
        fs::remove_file(stub.join("pane").join(format!("pf-{id}"))).unwrap();
        write(&stub.join("pane").join(name), pane);
    }

    /// Another agent, in this pane of Herdr
    pub fn agent_comes(&self, name: &str, pane: &str) {
        let stub = &self.stage.stub;
        write(&stub.join("agents").join(name), "working 1");
        write(&stub.join("pane").join(name), pane);
    }

    /// The agent of a goal is ready in its pane of Herdr, long after it was started
    pub fn agent_arrives(&self, id: &str, pane: &str) {
        let (stub, name) = (&self.stage.stub, format!("pf-{id}"));
        write(&stub.join("cwd").join(&name), self.dir().to_str().unwrap());
        write(&stub.join("out").join(&name), "");
        write(&stub.join("pane").join(&name), pane);
        write(&stub.join("agents").join(&name), "idle 1");
    }

    /// In Herdr, an agent that a person has started in this directory. It is idle.
    #[track_caller]
    pub fn agent_of_a_person(&self, name: &str, pane: &str, dir: &str) {
        self.agent_comes(name, pane);
        self.stage.agent(name, "idle 1");
        let dir = self.dir().join(dir).canonicalize().unwrap();
        let stub = &self.stage.stub;
        write(&stub.join("cwd").join(name), dir.to_str().unwrap());
        write(&stub.join("out").join(name), "");
    }

    /// What the stand-in for Herdr was asked so far
    pub fn terminal_calls(&self) -> Vec<String> {
        self.stage.calls("calls.log")
    }

    /// How many places were opened for workers
    pub fn opened(&self) -> usize {
        self.stage.count("calls.log", "workspace create")
            + self.stage.count("rex-calls.log", "new ")
            + self.stage.count("tmux-calls.log", "new-session ")
            + self.stage.count("orca-calls.log", "terminal create ")
    }

    /// How many places of workers were closed. A request that the terminal has refused does not count.
    pub fn closed(&self) -> usize {
        self.stage.calls("closed.log").len()
    }

    /// How many places of workers are open in the terminal, also those whose agent has ended. In Orca, a terminal ends
    /// with its agent, unless a test keeps its shell.
    pub fn places_open(&self) -> usize {
        let stub = &self.stage.stub;
        let entries = |dir: &str| -> Vec<String> {
            let Ok(entries) = fs::read_dir(stub.join(dir)) else {
                return vec![];
            };
            let names = entries.map(|entry| entry.unwrap().file_name());
            names
                .map(|name| name.to_string_lossy().into_owned())
                .collect()
        };
        match self.terminal {
            "herdr" => entries("open")
                .iter()
                .filter(|name| name.starts_with('w'))
                .count(),
            "rex" => entries("blocks").len(),
            "tmux" => entries("tmux").len(),
            "orca" => entries("orca")
                .iter()
                .filter(|handle| {
                    let agent = fs::read_to_string(stub.join("orca").join(handle).join("agent"));
                    let runs =
                        agent.is_ok_and(|name| stub.join("agents").join(name.trim()).is_file());
                    runs || stub.join("shell").join(handle).is_file()
                })
                .count(),
            other => panic!("no stand-in for {other}"),
        }
    }

    /// How often the terminal was asked to close the place of a worker, also if it has refused. In Herdr, the repository
    /// can have a place too, whose name begins differently.
    pub fn asked_to_close(&self) -> usize {
        self.stage.count("calls.log", "workspace close w")
            + self.stage.count("rex-calls.log", "kill ")
            + self.stage.count("tmux-calls.log", "kill-pane ")
            + self.stage.count("orca-calls.log", "terminal close ")
    }

    // --- What came of it ---

    /// The directory with the queue
    pub fn home(&self) -> PathBuf {
        self.stage.home()
    }

    #[track_caller]
    pub fn goal(&self, id: &str) -> Value {
        let queue: Value = serde_json::from_str(&read(&self.stage.queue())).unwrap();
        let mut goals = queue["goals"].as_array().unwrap().iter();
        let Some(goal) = goals.find(|goal| goal["id"] == id) else {
            panic!("there is no goal {id} in {queue}");
        };
        goal.clone()
    }

    #[track_caller]
    pub fn status(&self, id: &str) -> String {
        self.goal(id)["status"].as_str().unwrap().into()
    }

    /// Was the goal done and merged, so that pefleet has cleaned up after it?
    pub fn has_left(&self, id: &str) -> bool {
        let entry = read(&self.goal_dir(id).join("goal.json"));
        let queue: Value = serde_json::from_str(&read(&self.stage.queue())).unwrap();
        let mut goals = queue["goals"].as_array().unwrap().iter();
        entry.contains("\"done\"") && goals.all(|goal| goal["id"] != id)
    }

    /// The step that a goal is at, as `list` shows it, such as `2/3 review`
    #[track_caller]
    pub fn step(&self, id: &str) -> String {
        let goal = self.goal(id);
        let steps = goal["steps"].as_array().unwrap();
        let at = goal["step"].as_u64().unwrap_or(0) as usize;
        let name = steps[at]["name"].as_str().unwrap();
        format!("{}/{} {name}", at + 1, steps.len())
    }

    pub fn log(&self) -> String {
        read(&self.stage.home().join("pefleet.log"))
    }

    /// How many notifications a person got
    pub fn notices(&self) -> usize {
        self.stage.calls("notify.log").len()
    }

    /// How many of them have this text in them
    pub fn notices_about(&self, text: &str) -> usize {
        let calls = self.stage.calls("notify.log");
        calls.iter().filter(|call| call.contains(text)).count()
    }

    /// Wait for something that another process does.
    #[track_caller]
    pub fn wait_until(&self, what: &str, holds: impl FnMut() -> bool) {
        assert!(within(LIMIT, holds), "waited in vain until {what}");
    }

    // --- Shipped extensions, one at a time ---

    /// Run a shipped check or watcher for the goal `a`, which has a worktree. It has to end with this code and say
    /// this. GitHub is `tests/fake-gh`, with the pull requests from [`Scene::pull`]. The extension is the one that came with
    /// the pefleet of this scene, so that the release tests those in its archive. One that is written in Rust needs `cargo
    /// build` before, because `cargo test -p pefleet` does not build its program.
    ///
    /// If `examples/extensions/` has the same in shell, that one has to give the same answer.
    #[track_caller]
    pub fn answers(&self, extension: &str, code: i32, text: &str) {
        fs::create_dir_all(self.goal_dir("a")).unwrap();
        let shipped = files::shipped(&self.program).join("extensions");
        let (found, said) = self.said(self.for_goal_a(shipped.join(extension)));
        assert_eq!(found, Some(code), "{extension}: {said}");
        assert!(said.contains(text), "{extension}: no {text:?} in: {said}");

        let example = root().join("examples/extensions").join(extension);
        if example.exists() {
            let (found, shown) = self.said(self.for_goal_a(example));
            let is_answer = |code| matches!(code, Some(0 | 10 | 20 | 30));
            if is_answer(Some(code)) {
                let example = (found, shown);
                assert_eq!(example, (Some(code), said), "the example {extension}");
            } else {
                assert!(!is_answer(found), "the example {extension}: {shown}");
            }
        }
    }

    /// A program that gets the variables of an extension for the goal `a`
    fn for_goal_a(&self, program: PathBuf) -> Command {
        let goal = self.goal("a");
        let mut command = self.command(program);
        let worktree = self.worktree("a");
        command.current_dir(&worktree).env("PWD", &worktree);
        command
            .env("PEFLEET_GH", root().join("tests/fake-gh"))
            .env("PEFLEET_GITHUB_RETRY_SECS", "0")
            .env("PEFLEET_GOAL_ID", "a")
            .env("PEFLEET_GOAL_STATE", self.goal_dir("a"))
            .env("PEFLEET_GOAL_BRANCH", goal["branch"].as_str().unwrap())
            .env("PEFLEET_GOAL_BASE", goal["base_commit"].as_str().unwrap())
            .env("PEFLEET_GOAL_TARGET", goal["target"].as_str().unwrap())
            .env(
                "PEFLEET_STEP_COMMIT",
                self.tip(goal["branch"].as_str().unwrap()).trim(),
            )
            .env("PEFLEET_DIR", files::shipped(&self.program))
            .env("PEFLEET_PROGRAM", &self.program)
            .env("PEFLEET_GOAL_TRANSCRIPT", "")
            .env("PEFLEET_STEP_STARTED_AT", "0")
            .env("PEFLEET_ERRAND_KEY", "");
        command
    }

    /// A pull request from a branch to main, with the commits that the branch has now. The state is `OPEN`, `MERGED`
    /// or `CLOSED`.
    #[track_caller]
    pub fn pull(&self, branch: &str, number: u32, state: &str) {
        let file = self.stage.stub.join("gh.json");
        let mut pulls: Vec<Value> = match read(&file) {
            none if none.is_empty() => vec![],
            some => serde_json::from_str(&some).unwrap(),
        };
        pulls.push(json!({
            "url": format!("https://github.invalid/pull/{number}"),
            "branch": branch, "headRefOid": self.tip(branch), "baseRefName": "main",
            "state": state, "isDraft": true, "body": "",
        }));
        write(&file, &json!(pulls).to_string());
    }
    /// Change what GitHub says about a pull request, such as `mergeable` or `checks`.
    #[track_caller]
    pub fn change_pull(&self, number: u32, key: &str, value: Value) {
        let file = self.stage.stub.join("gh.json");
        let mut pulls: Vec<Value> = serde_json::from_str(&read(&file)).unwrap();
        let url = format!("https://github.invalid/pull/{number}");
        let pull = pulls.iter_mut().find(|pull| pull["url"] == *url);
        pull.unwrap()[key] = value;
        write(&file, &json!(pulls).to_string());
    }
    /// From now on, every call of the GitHub CLI fails.
    pub fn github_is_down(&self) {
        write(&self.stage.stub.join("gh-down"), "");
    }
    /// It works again.
    pub fn github_is_back(&self) {
        fs::remove_file(self.stage.stub.join("gh-down")).unwrap();
    }
}

impl Drop for Scene {
    fn drop(&mut self) {
        // Nobody can look at it later.
        if thread::panicking() {
            let log = self.log();
            eprintln!("--- the log on {}\n{log}", self.terminal);
            let said = read(&self.said_by_run());
            for line in said.lines().filter(|line| !log.contains(line)) {
                eprintln!("--- run has said: {line}");
            }
        }
    }
}

/// A running pefleet, mostly `run` in the background. If the test ends first, so does this.
#[must_use = "it ends at once if it is not kept in a variable"]
pub struct Daemon(Child);

pub struct Paused<'a>(&'a mut Daemon);

impl Drop for Paused<'_> {
    fn drop(&mut self) {
        // SAFETY: waitid did not reap this child. It still owns its PID.
        unsafe { libc::kill(self.0.pid().cast_signed(), libc::SIGCONT) };
    }
}

impl Daemon {
    /// Stop between checkpoints. A stopped writer must not hold the
    /// queue lock that the daemon needs to record a stalled listener.
    pub fn pause_between_writes(&mut self, scene: &Scene) -> Paused<'_> {
        let engine = pefleet::engine::Engine::new(scene.stage.settings(&[]));
        let _lock = engine.lock().unwrap();
        self.signal(libc::SIGSTOP);
        let guard = Paused(self);
        scene.wait_until("child stopped", || {
            // SAFETY: zero is valid for this C structure.
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            // Consume this stop so the next pause cannot see it. Never reap exits.
            let flags = libc::WSTOPPED | libc::WNOHANG;
            // SAFETY: info is writable. Leave reaping to Child.
            if unsafe { libc::waitid(libc::P_PID, guard.0.pid() as _, &mut info, flags) } != 0 {
                assert_eq!(
                    io::Error::last_os_error().kind(),
                    io::ErrorKind::Interrupted
                );
                return false;
            }
            // SAFETY: waitid initialized the PID or left it zero.
            if unsafe { info.si_pid() } == 0 {
                return false;
            }
            assert_eq!(info.si_code, libc::CLD_STOPPED);
            true
        });
        guard
    }

    pub fn pid(&self) -> u32 {
        self.0.id()
    }
    /// Wait until it ends by itself. The exit code is `None` if a signal has ended it.
    #[track_caller]
    pub fn ends(&mut self) -> Option<i32> {
        assert!(within(LIMIT, || !self.is_running()), "run does not end");
        self.0.wait().unwrap().code()
    }

    pub fn is_running(&mut self) -> bool {
        self.0.try_wait().unwrap().is_none()
    }

    pub fn signal(&mut self, signal: libc::c_int) {
        assert!(self.is_running(), "it has ended already");
        // SAFETY: kill touches no memory. The child has not been waited for, so the number is still its own.
        unsafe { libc::kill(self.0.id().cast_signed(), signal) };
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        if !self.is_running() {
            return;
        }
        // What it has started, such as a check, is in a process group of its own. Only pefleet can end that, so it
        // has to get the chance. A second signal of the same kind would end it at once, and `pefleet stop` may have
        // sent SIGTERM. So that comes second, for a shell that lets its programs ignore SIGINT.
        for signal in [libc::SIGINT, libc::SIGTERM] {
            // SAFETY: kill touches no memory. The child has not been waited for, so the number is still its own.
            unsafe { libc::kill(self.0.id().cast_signed(), signal) };
            if within(Duration::from_secs(5), || !self.is_running()) {
                return;
            }
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
        assert!(thread::panicking(), "it did not end when it was told to");
    }
}

/// The executable that cargo has built for these tests, or the one that a person names
pub fn under_test() -> PathBuf {
    named("PEFLEET_UNDER_TEST").unwrap_or_else(executable)
}

/// The executable that this variable names, if it is set
pub(super) fn named(variable: &str) -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os(variable)?);
    // cargo does not run the tests where it was started.
    let fine = path.is_absolute() && path.is_file();
    assert!(
        fine,
        "{variable} is not the absolute path of a file: {path:?}"
    );
    Some(path)
}

/// Only if that is certain, which it is not for a script that starts pefleet. Then the tests run, and most of them fail
/// if the clock is the real one.
fn is_static(program: &Path) -> bool {
    if !cfg!(target_os = "linux") {
        return false;
    }
    let mut readelf = Command::new("readelf");
    readelf.arg("--dynamic").arg(program);
    let output = readelf.output().expect("readelf, from the binutils");
    // It fails if this is no executable for Linux.
    output.status.success() && !String::from_utf8_lossy(&output.stdout).contains("(NEEDED)")
}

fn start(mut command: Command, said: &File) -> Child {
    let copy = || said.try_clone().unwrap();
    command.stdout(copy()).stderr(copy()).spawn().unwrap()
}
