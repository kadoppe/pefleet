//! The goal `a` as an extension finds it: its branch, its worktree, its state, and its pull requests on GitHub, which is
//! `tests/fake-gh`.

#[path = "../../../../tests/fixture.rs"]
mod fixture;

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{ErrorKind, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::symlink;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{self, Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::{Value, json};

/// The top of this repository
pub fn root() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    root.canonicalize().unwrap()
}

/// The program that cargo has built for these tests
pub fn program() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_pefleet-extensions"))
}

/// A directory that goes away with the test
pub struct Temp(PathBuf);

impl Temp {
    pub fn new() -> Self {
        fixture::check_tmpdir(&root());
        static COUNT: AtomicU32 = AtomicU32::new(0);
        loop {
            let n = COUNT.fetch_add(1, Ordering::Relaxed);
            let name = format!("pefleet-extensions-test.{}.{n}", process::id());
            let path = std::env::temp_dir().join(name);
            match fs::create_dir(&path) {
                Ok(()) => return Temp(path.canonicalize().unwrap()),
                // Left behind by tests that were killed
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => panic!("cannot create {}: {error}", path.display()),
            }
        }
    }

    pub fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A command that sees nothing of the pefleet, the repository or the git settings of whoever runs the tests
pub fn command(program: impl AsRef<Path>) -> Command {
    let mut command = Command::new(program.as_ref());
    for (name, _) in std::env::vars_os() {
        let text = name.to_string_lossy();
        if text.starts_with("PEFLEET_") || text.starts_with("GIT_") {
            command.env_remove(&name);
        }
    }
    command
        .env(
            "PATH",
            fixture::path(|| std::env::var_os("PATH").unwrap_or_default()),
        )
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "pefleet-test")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_NAME", "pefleet-test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
        .stdin(Stdio::null());
    command
}

/// What an extension has answered
pub struct Said {
    pub code: Option<i32>,
    /// The standard output as a text, and as it is
    pub out: String,
    pub raw: Vec<u8>,
    pub err: String,
}

impl Said {
    pub fn of(command: &mut Command) -> Self {
        Said::with_input(command, b"")
    }

    pub fn with_input(command: &mut Command, input: &[u8]) -> Self {
        // `Stdio::null()` of `command` stays, unless there is something to read.
        if !input.is_empty() {
            command.stdin(Stdio::piped());
        }
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(input).unwrap();
        }
        Said::of_child(child)
    }

    /// What a program that runs already says until its end
    pub fn of_child(child: Child) -> Self {
        let output = child.wait_with_output().unwrap();
        Said {
            code: output.status.code(),
            out: String::from_utf8_lossy(&output.stdout).into(),
            raw: output.stdout,
            err: String::from_utf8_lossy(&output.stderr).into(),
        }
    }

    /// Has it answered, or is it broken?
    fn is_answer(&self) -> bool {
        matches!(self.code, Some(0 | 10 | 20 | 30))
    }

    /// It has ended with this code and says this: to the standard error if it is broken, and otherwise only to the
    /// standard output, which is the message.
    #[track_caller]
    pub fn answers(self, code: i32, text: &str) -> Self {
        let (place, other) = match code {
            1 => (&self.err, &self.out),
            _ => (&self.out, &self.err),
        };
        assert_eq!(self.code, Some(code), "{}{}", self.out, self.err);
        assert!(place.contains(text), "no {text:?} in: {place}");
        assert_eq!(other, "");
        self
    }

    #[track_caller]
    pub fn has(&self, text: &str) -> &Self {
        assert!(self.out.contains(text), "no {text:?} in: {}", self.out);
        self
    }

    #[track_caller]
    pub fn lacks(&self, text: &str) -> &Self {
        assert!(!self.out.contains(text), "{text:?} is in: {}", self.out);
        self
    }

    /// The first line, by which pefleet recognizes an errand
    pub fn key(&self) -> &str {
        self.out.lines().next().unwrap_or_default()
    }
}

/// A check that has ended like this, or still runs if the conclusion is `null`
pub fn check_run(name: &str, conclusion: Option<&str>) -> Value {
    let status = conclusion.map_or("IN_PROGRESS", |_| "COMPLETED");
    json!({
        "__typename": "CheckRun", "name": name, "status": status, "conclusion": conclusion,
        "startedAt": "2026-01-01T00:00:00Z", "detailsUrl": format!("https://ci.invalid/{name}"),
        "checkSuite": {"workflowRun": {"event": "pull_request", "workflow": {"name": "w"}}},
    })
}

/// The older kind of check, which only has a state
pub fn check_status(name: &str, state: &str) -> Value {
    json!({
        "__typename": "StatusContext", "context": name, "state": state,
        "targetUrl": format!("https://status.invalid/{name}"), "createdAt": "2026-01-01T00:00:00Z",
    })
}

/// This value with another one at a place, which is written as in `/a/b`
pub fn with(mut value: Value, place: &str, other: Value) -> Value {
    *value.pointer_mut(place).unwrap() = other;
    value
}

/// This value without one of its keys, at a place that is written as in `/a/b`
pub fn without(mut value: Value, place: &str) -> Value {
    let (parent, key) = place.rsplit_once('/').unwrap();
    let parent = value.pointer_mut(parent).unwrap();
    parent.as_object_mut().unwrap().remove(key).unwrap();
    value
}

pub struct Goal {
    dir: Temp,
    base: String,
    /// More variables for the extension
    pub set: Vec<(&'static str, String)>,
}

impl Goal {
    /// The goal has two commits on its branch `pefleet/a`: `one.txt` and `ui/two.txt`.
    pub fn new() -> Self {
        let dir = Temp::new();
        for name in ["repo", "stub", "state", "bin"] {
            fs::create_dir(dir.join(name)).unwrap();
        }
        // The program is beside the pefleet that runs the extension, as in a build from the source.
        symlink(root().join("tests/fake-cards"), dir.join("bin/pefleet")).unwrap();
        symlink(program(), dir.join("bin/pefleet-extensions")).unwrap();
        let mut goal = Goal {
            dir,
            base: String::new(),
            set: vec![],
        };
        goal.git(&["init", "-q", "-b", "main"]);
        goal.git(&["commit", "-q", "--allow-empty", "-m", "initial"]);
        goal.base = goal.git(&["rev-parse", "main"]);
        goal.git(&["worktree", "add", "-q", "-b", "pefleet/a", "../a", "main"]);
        goal.commit("a", "one.txt");
        goal.commit("a", "ui/two.txt");
        goal
    }

    /// With three stacked pull requests, 1 to 3, on the branches `pefleet/a-1` to `pefleet/a-3`
    pub fn with_stack_of_three() -> Self {
        let goal = Goal::new();
        for n in 1..=3_u32 {
            let branch = format!("pefleet/a-{n}");
            goal.git(&["branch", &branch, "pefleet/a"]);
            goal.pull(&branch, n, "OPEN");
            goal.change_pull(n, "headRefOid", json!(n.to_string().repeat(40)));
        }
        goal.change_pull(2, "baseRefName", json!("pefleet/a-1"));
        goal.change_pull(3, "baseRefName", json!("pefleet/a-2"));
        goal.write_prs();
        goal
    }

    // --- git ---

    #[track_caller]
    pub fn git(&self, words: &[&str]) -> String {
        self.git_in("repo", words)
    }

    /// Run git in one of the worktrees, and give back what it prints.
    #[track_caller]
    pub fn git_in(&self, worktree: &str, words: &[&str]) -> String {
        let mut git = command("git");
        // No background maintenance in a throwaway setup repository.
        git.args(["-c", "maintenance.auto=false"])
            .args(words)
            .current_dir(self.dir.join(worktree));
        let said = Said::of(&mut git);
        assert_eq!(said.code, Some(0), "git {words:?}: {}", said.err);
        said.out.trim_end().into()
    }

    /// Commit a file with its own name as the content.
    #[track_caller]
    pub fn commit(&self, worktree: &str, file: &str) {
        let path = self.dir.join(worktree).join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, file).unwrap();
        self.git_in(worktree, &["add", file]);
        self.git_in(worktree, &["commit", "-q", "-m", file]);
    }

    /// Commit a file of one line in the worktree of the goal, under a name that need not be UTF-8. macOS has no such files,
    /// so it is only in git.
    #[track_caller]
    pub fn commit_bytes(&self, name: &[u8]) {
        let line = self.dir.join("line");
        fs::write(&line, "one\n").unwrap();
        let blob = self.git_in("a", &["hash-object", "-w", line.to_str().unwrap()]);
        let mut entry = format!("100644,{blob},").into_bytes();
        entry.extend(name);
        let mut git = command("git");
        git.args(["update-index", "--add", "--cacheinfo"])
            .arg(OsStr::from_bytes(&entry))
            .current_dir(self.worktree());
        let said = Said::of(&mut git);
        assert_eq!(said.code, Some(0), "{}", said.err);
        self.git_in("a", &["commit", "-q", "-m", "a name"]);
    }

    /// Undo all that the goal has committed.
    #[track_caller]
    pub fn anew(&self) {
        self.git_in("a", &["reset", "-q", "--hard", "main"]);
    }

    /// The commit at which the branch of the goal started
    pub fn base(&self) -> &str {
        &self.base
    }

    /// A file or directory of the test, which nobody else uses
    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// The main checkout, with `main`
    pub fn repo(&self) -> PathBuf {
        self.dir.join("repo")
    }

    /// The worktree of the goal
    pub fn worktree(&self) -> PathBuf {
        self.dir.join("a")
    }

    pub fn tip(&self, branch: &str) -> String {
        self.git(&["rev-parse", branch])
    }

    // --- The state of the goal ---

    /// A file that requests and extensions know
    pub fn state(&self, name: &str) -> PathBuf {
        self.dir.join("state").join(name)
    }

    /// The segments of a split, as a worker describes them: the name, the branch and the base of each
    pub fn segments(&self, segments: &[[&str; 3]]) {
        let segment = |[name, branch, base]: &[&str; 3]| json!({"name": name, "branch": branch, "base": base, "releasable_why": "w"});
        let segments: Vec<_> = segments.iter().map(segment).collect();
        let text = json!({"segments": segments}).to_string();
        fs::write(self.state("segments.json"), text).unwrap();
    }

    /// The `prs.json` that `github/pr` would write for the pull requests as they are now
    pub fn write_prs(&self) {
        let mut pulls = self.pulls();
        let keys = [
            "branch",
            "url",
            "state",
            "isDraft",
            "headRefOid",
            "baseRefName",
        ];
        for pull in &mut pulls {
            let pull = pull.as_object_mut().unwrap();
            pull.retain(|key, _| keys.contains(&key.as_str()));
        }
        fs::write(self.state("prs.json"), json!(pulls).to_string()).unwrap();
    }

    /// What `prs.json` says now
    #[track_caller]
    pub fn prs(&self) -> Vec<Value> {
        let text = fs::read(self.state("prs.json")).unwrap();
        serde_json::from_slice(&text).unwrap()
    }

    // --- GitHub ---

    /// A file of the stand-in for GitHub. `tests/fake-gh` says which there are.
    pub fn stub(&self, name: &str) -> PathBuf {
        self.dir.join("stub").join(name)
    }

    fn pulls(&self) -> Vec<Value> {
        match fs::read(self.stub("gh.json")) {
            Ok(text) => serde_json::from_slice(&text).unwrap(),
            Err(_) => vec![],
        }
    }

    fn set_pulls(&self, pulls: &[Value]) {
        fs::write(self.stub("gh.json"), json!(pulls).to_string()).unwrap();
    }

    /// A pull request from a branch to main, with the commits that the branch has now
    pub fn pull(&self, branch: &str, number: u32, state: &str) {
        let mut pulls = self.pulls();
        pulls.push(json!({
            "branch": branch, "url": format!("https://github.invalid/pull/{number}"), "state": state, "isDraft": true,
            "headRefOid": self.tip(branch), "baseRefName": "main", "body": "",
        }));
        self.set_pulls(&pulls);
    }

    /// Change what GitHub says about a pull request.
    pub fn change_pull(&self, number: u32, key: &str, value: Value) {
        let mut pulls = self.pulls();
        let pull = pulls.iter_mut().find(|pull| is_number(pull, number));
        pull.unwrap()[key] = value;
        self.set_pulls(&pulls);
    }

    /// Change what GitHub says about a pull request in any way.
    pub fn edit_pull(&self, number: u32, edit: impl FnOnce(&mut Value)) {
        let mut pulls = self.pulls();
        let pull = pulls.iter_mut().find(|pull| is_number(pull, number));
        edit(pull.unwrap());
        self.set_pulls(&pulls);
    }

    /// Give a pull request checks, which come in pages of two.
    pub fn checks(&self, number: u32, checks: &[Value]) {
        self.change_pull(number, "checks", json!(checks));
    }

    /// GitHub knows no pull request any more.
    pub fn forget_pulls(&self) {
        self.set_pulls(&[]);
    }

    /// How a pull request is on GitHub now
    pub fn on_github(&self, number: u32) -> Value {
        let pull = self
            .pulls()
            .into_iter()
            .find(|pull| is_number(pull, number));
        pull.unwrap()
    }

    /// How many calls of gh had this text in them
    pub fn gh_calls(&self, text: &str) -> usize {
        let calls = fs::read_to_string(self.stub("gh-calls.log")).unwrap_or_default();
        calls.lines().filter(|call| call.contains(text)).count()
    }

    // --- Extensions ---

    /// Run a shipped extension for the goal, with the variables that pefleet would give it.
    #[track_caller]
    pub fn run(&self, extension: &str) -> Said {
        self.run_with(extension, b"")
    }

    /// The same, with something to read. If there is an example in shell that does the same, it has to give the same answer.
    #[track_caller]
    pub fn run_with(&self, extension: &str, input: &[u8]) -> Said {
        self.run_with_args(extension, &[], input)
    }

    /// The same, with arguments
    #[track_caller]
    pub fn run_with_args(&self, extension: &str, args: &[&str], input: &[u8]) -> Said {
        let run = |dir: &str| {
            let mut command = self.command(dir, extension);
            Said::with_input(command.args(args), input)
        };
        let said = run("extensions");
        let example = "examples/extensions";
        if root().join(example).join(extension).exists() {
            let other = run(example);
            if said.is_answer() || other.is_answer() {
                let of = |said: &Said| (said.code, OsString::from_vec(said.raw.clone()));
                let why = format!("{extension} and its example ({}{})", said.err, other.err);
                assert_eq!(of(&said), of(&other), "{why}");
            }
        }
        said
    }

    /// Start a shipped extension for the goal, in a process group of its own, as pefleet starts a review tool. `Said::of_child`
    /// has its answer.
    pub fn start(&self, extension: &str) -> Child {
        let mut command = self.command("extensions", extension);
        command.process_group(0);
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        command.spawn().unwrap()
    }

    pub(super) fn command(&self, dir: &str, extension: &str) -> Command {
        let mut command = command(root().join(dir).join(extension));
        // Unless a test has removed the worktree
        let mut here = self.worktree();
        if !here.exists() {
            here = self.repo();
        }
        command
            .current_dir(here)
            .env("STUB", self.dir.join("stub"))
            .env("PEFLEET_GH", root().join("tests/fake-gh"))
            .env("PEFLEET_GITHUB_RETRY_SECS", "0")
            .env("PEFLEET_DIR", root())
            .env("PEFLEET_PROGRAM", self.dir.join("bin/pefleet"))
            .env("PEFLEET_GOAL_ID", "a")
            .env("PEFLEET_GOAL_STATUS", "gate")
            .env("PEFLEET_GOAL_STATE", self.dir.join("state"))
            .env("PEFLEET_GOAL_BRANCH", "pefleet/a")
            .env("PEFLEET_GOAL_WORKTREE", self.worktree())
            .env("PEFLEET_GOAL_BASE", &self.base)
            .env("PEFLEET_GOAL_TARGET", "main")
            .env("PEFLEET_GOAL_TRANSCRIPT", "")
            .env("PEFLEET_STEP_COMMIT", self.step_commit())
            .env("PEFLEET_STEP_STARTED_AT", "0")
            .env("PEFLEET_ERRAND_KEY", "")
            .envs(self.set.iter().cloned());
        command
    }

    /// The commit of the branch of the goal, or nothing if a test has taken that away
    fn step_commit(&self) -> String {
        let mut git = command("git");
        git.args(["rev-parse", "-q", "--verify", "pefleet/a"])
            .current_dir(self.repo());
        Said::of(&mut git).out.trim_end().into()
    }

    /// Run the extension with answers of gh that make no sense, and without any answer. These `answers` are added to
    /// those that make no sense for any question about a pull request.
    #[track_caller]
    pub fn nonsense(&self, extension: &str, answers: &[String]) {
        let any = [
            "",
            "no json",
            "{}",
            r#"{"data":{"resource":null}}"#,
            r#"{"data":{"resource":{}}}"#,
            r#"{"data":{"resource":{"number":1,"state":"ODD"}}}"#,
        ];
        let answer = self.stub("gh-answer");
        for text in any.into_iter().chain(answers.iter().map(String::as_str)) {
            fs::write(&answer, format!("{text}\n")).unwrap();
            self.run(extension).answers(30, "unexpected answer");
        }
        fs::remove_file(answer).unwrap();
        // It knows no such pull request.
        let (pulls, away) = (self.stub("gh.json"), self.stub("away"));
        fs::rename(&pulls, &away).unwrap();
        self.run(extension).answers(30, "unexpected answer");
        fs::rename(&away, &pulls).unwrap();
        fs::write(self.stub("gh-down"), "").unwrap();
        self.run(extension).answers(30, "error connecting");
        fs::remove_file(self.stub("gh-down")).unwrap();
        self.refused_by_github(extension);
    }

    /// gh prints a hint behind the error, and that is not the reason.
    #[track_caller]
    pub fn refused_by_github(&self, extension: &str) {
        let error = self.stub("gh-error");
        for (text, reason) in [("Not today\n", "gh: Not today"), ("", "no answer")] {
            fs::write(&error, text).unwrap();
            let said = self.run(extension).answers(30, "");
            assert_eq!(said.out, format!("cannot ask GitHub: {reason}\n"));
        }
        fs::remove_file(error).unwrap();
    }
}

/// Is this the pull request with this number, whichever repository it is in?
fn is_number(pull: &Value, number: u32) -> bool {
    let url = pull["url"].as_str().unwrap_or_default();
    url.ends_with(&format!("/{number}"))
}
