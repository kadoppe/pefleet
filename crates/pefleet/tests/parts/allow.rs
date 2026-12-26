//! What a project brings for pefleet: nothing of it counts before `allow`, and what `allow` shows is what runs.

use crate::common;

use std::fs;
use std::io::{Read, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use common::{
    Outcome, Stage, Start, asked, executable, git_that_counts, outcome, read, repository, run_git,
    script, write,
};
use serde_json::{Value, json};

const DIR: &str = ".pefleet-project";
const INCLUDE: &str = ".worktreeinclude";
const WORK: [&[&str]; 9] = [
    &["start"],
    &["add", "b", "B"],
    &["change", "a", "--pipeline", "quick-pr"],
    &["adopt", "b", "B", "--branch", "x", "--at", "one"],
    &["run"],
    &["tick"],
    &["continue", "a"],
    &["accept", "a"],
    &["back-to-gate", "a", "--idle", "t1"],
];

/// A repository `repo` with a queue at the usual place
struct Scene {
    stage: Stage,
    backend: &'static str,
}

impl Scene {
    fn new() -> Self {
        Scene::on("herdr")
    }

    fn on(backend: &'static str) -> Self {
        let stage = Stage::outside();
        repository(&stage.dir.join("repo"));
        let scene = Scene { stage, backend };
        write(&scene.repo().join(".git/info/exclude"), ".pefleet/\n");
        assert_eq!(scene.run(&["init"]).code, Some(0));
        scene
    }

    fn repo(&self) -> PathBuf {
        self.stage.dir.join("repo")
    }

    fn home(&self) -> PathBuf {
        self.repo().join(".pefleet")
    }

    fn copy(&self, version: &str) -> PathBuf {
        self.home().join("project").join(version)
    }

    fn command(&self, words: &[&str]) -> Command {
        let mut command = self.stage.command(executable(), self.backend);
        command.env_remove("PEFLEET_HOME");
        command.envs([
            ("PEFLEET_TICK_SECS", "0.2"),
            ("PEFLEET_VERIFY_SECS", "1"),
            ("PEFLEET_IDLE_GRACE_SECS", "0"),
            ("PEFLEET_REX_READY_SECS", "3"),
        ]);
        command.current_dir(self.repo()).env("PWD", self.repo());
        command.args(words);
        command
    }

    fn run(&self, words: &[&str]) -> Outcome {
        outcome(&self.stage, self.command(words), "")
    }

    fn with(&self, variables: &[(&str, &str)], words: &[&str]) -> Outcome {
        let mut command = self.command(words);
        command.envs(variables.iter().copied());
        outcome(&self.stage, command, "")
    }

    fn fine(&self, words: &[&str]) -> Outcome {
        let found = self.run(words);
        assert_eq!(found.code, Some(0), "{words:?}: {}{}", found.out, found.err);
        found
    }

    /// Write files of the project and commit them. `setup` and those in `extensions` can be run. Gives back the
    /// version.
    fn project(&self, files: &[(&str, &str)]) -> String {
        for (name, text) in files {
            let path = self.repo().join(DIR).join(name);
            write(&path, text);
            if *name == "setup" || name.starts_with("extensions/") {
                fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        self.commit()
    }

    fn commit(&self) -> String {
        run_git(&self.repo(), &["add", "-f", DIR]);
        run_git(&self.repo(), &["commit", "-q", "-m", "Change the project"]);
        self.version()
    }

    /// Commit `.worktreeinclude`, and give back its version.
    fn include(&self, patterns: &str) -> String {
        write(&self.repo().join(INCLUDE), patterns);
        run_git(&self.repo(), &["add", "-f", INCLUDE]);
        run_git(&self.repo(), &["commit", "-q", "-m", "Name files"]);
        run_git(&self.repo(), &["rev-parse", &format!("HEAD:{INCLUDE}")])
    }

    fn version(&self) -> String {
        run_git(&self.repo(), &["rev-parse", &format!("HEAD:{DIR}")])
    }

    fn allow(&self) -> Outcome {
        self.fine(&["allow", &self.version()])
    }

    /// Run a command in a terminal, type an answer, and give back the exit code and what the terminal showed.
    fn on_terminal(&self, words: &[&str], answer: &str) -> (Option<i32>, String) {
        let (mut ours, mut theirs) = (0, 0);
        let null = std::ptr::null_mut();
        // SAFETY: the two numbers are valid for the call, and the other arguments may be left out.
        let opened =
            unsafe { libc::openpty(&mut ours, &mut theirs, null, null.cast(), null.cast()) };
        assert_eq!(opened, 0);
        // SAFETY: openpty has just opened both, and nobody else has them.
        let (ours, theirs) = unsafe { (OwnedFd::from_raw_fd(ours), OwnedFd::from_raw_fd(theirs)) };
        let mut command = self.command(words);
        command.stdin(theirs.try_clone().unwrap());
        command.stdout(theirs.try_clone().unwrap()).stderr(theirs);
        let mut child = command.spawn().unwrap();
        drop(command); // it holds the other end
        let mut terminal = fs::File::from(ours);
        let (mut shown, mut bytes) = (Vec::new(), [0; 4096]);
        let mut asked = false;
        while let Ok(count @ 1..) = terminal.read(&mut bytes) {
            shown.extend(&bytes[..count]);
            if !asked && shown.ends_with(b"[y/N] ") {
                asked = true;
                terminal.write_all(answer.as_bytes()).unwrap();
            }
        }
        assert!(asked, "{}", String::from_utf8_lossy(&shown));
        let shown = String::from_utf8(shown).unwrap().replace("\r\n", "\n");
        (child.wait().unwrap().code(), shown)
    }

    fn goal(&self, id: &str) -> Value {
        let queue: Value = serde_json::from_str(&read(&self.home().join("queue.json"))).unwrap();
        let goals = queue["goals"].as_array().unwrap();
        goals.iter().find(|goal| goal["id"] == id).unwrap().clone()
    }

    fn log(&self) -> String {
        read(&self.home().join("pefleet.log"))
    }

    fn daemon(&self, more: &[(&str, &str)]) -> Daemon {
        let mut command = self.command(&["run"]);
        command.envs(more.iter().copied());
        let started = self.log().matches("RUN started").count();
        let daemon = Daemon(command.stderr(Stdio::null()).spawn().unwrap());
        self.wait_until("the daemon starts", || {
            self.log().matches("RUN started").count() > started
        });
        daemon
    }

    fn wait_until(&self, what: &str, mut holds: impl FnMut() -> bool) {
        let start = Instant::now();
        while !holds() {
            let late = start.elapsed() > Duration::from_secs(30);
            assert!(!late, "{what}: {}", self.log());
            sleep(Duration::from_millis(20));
        }
    }
}

/// It does not outlive a test that fails.
struct Daemon(Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn has(text: &str, part: &str) {
    assert!(text.contains(part), "{part:?} is not in: {text}");
}

fn has_not(text: &str, part: &str) {
    assert!(!text.contains(part), "{part:?} is in: {text}");
}

/// A program that leaves a trace beside the repository
fn leaves(trace: &str) -> String {
    format!("#!/bin/bash\ntouch \"${{PEFLEET_HOME%/*}}/../{trace}\"\n")
}

// --- Before it is allowed ---------------------------------------------------------

#[test]
fn nothing_of_a_clone_runs_before_it_is_allowed() {
    let s = Scene::new();
    s.fine(&["add", "a", "A", "--pipeline", "quick-pr"]);
    let steps = r#"[{"name": "one", "prompt": "x", "checks": ["trace"]}]"#;
    s.project(&[
        ("setup", &leaves("setup-ran")),
        ("extensions/trace", &leaves("check-ran")),
        ("pipelines/quick-pr.json", steps),
        ("settings.conf", "PEFLEET_TIMEOUT_MIN=7\n"),
    ]);
    for words in WORK {
        let found = s.run(words);
        assert_eq!(found.code, Some(1), "{words:?}: {}", found.err);
        let expected = "pefleet: this project has settings, rules or programs for pefleet that you have not allowed. Look at them with: pefleet allow\nTo work without them: PEFLEET_PROJECT=0 in DIR/repo/.pefleet/pefleet.conf\n";
        assert_eq!(found.err, expected, "{words:?}");
    }
    assert_eq!(s.goal("a")["status"], "pending");
    // What only looks goes on, and its output stays clean.
    let looks: &[&[&str]] = &[
        &["next"],
        &["list"],
        &["check"],
        &["change", "a", "--first"],
    ];
    for words in looks {
        let found = s.fine(words);
        has(&found.err, "that you have not allowed");
        has_not(&found.out, "allowed");
    }
    assert_eq!(s.run(&["allow"]).code, Some(1));
    s.fine(&["stop"]);
    let found = s.run(&["doctor"]);
    assert_eq!((found.code, &*found.err), (Some(1), ""));
    has(
        &found.out,
        "Stops every goal:\n- this project has settings, rules or",
    );
    // To go on as if there was nothing
    let off = [("PEFLEET_PROJECT", "0")];
    let found = s.with(&off, &["tick"]);
    assert_eq!(
        (found.code, s.goal("a")["status"].as_str()),
        (Some(0), Some("running"))
    );
    has_not(&found.err, "allow");
    for trace in ["setup-ran", "check-ran"] {
        assert!(!s.stage.dir.join(trace).exists(), "{trace}");
    }
}

#[test]
fn a_project_without_the_directory_notices_nothing() {
    let s = Scene::new();
    for words in [&["add", "a", "A"][..], &["tick"], &["list"]] {
        let found = s.fine(words);
        has_not(&found.err, "project");
    }
    let found = s.fine(&["allow"]);
    assert_eq!(
        found.out.split(" at ").next(),
        Some("There is nothing to allow: HEAD")
    );
    assert!(!s.home().join("project").exists());
    // Outside of a repository
    let outside = Stage::outside();
    let mut command = outside.command(executable(), "herdr");
    command.arg("init");
    assert_eq!(outcome(&outside, command, "").code, Some(0));
    let mut command = outside.command(executable(), "herdr");
    command.arg("list");
    assert_eq!(outcome(&outside, command, "").err, "");
}

/// Every command and every round wants to know it, and most projects bring nothing.
#[test]
fn git_is_asked_once_whether_the_project_brings_something() {
    let s = Scene::new();
    let outside = Stage::outside();
    let bin = s.stage.dir.join("counts");
    let (_, file) = git_that_counts(&bin);
    let list = |stage: &Stage, mut command: Command| {
        let mut path = bin.clone().into_os_string();
        path.push(":");
        path.push(common::path());
        command.env("PATH", path);
        assert_eq!(outcome(stage, command, "").code, Some(0));
        let mut questions = asked(&file);
        // Where the queue is, and whether it is the person's own
        questions.retain(|it| {
            let place = ["--show-toplevel", "pefleet.home", "ls-files"];
            !place.iter().any(|word| it.contains(word))
        });
        questions
    };
    let question = format!("ls-tree -z --full-tree HEAD^{{commit}} {DIR} {INCLUDE}");
    assert_eq!(list(&s.stage, s.command(&["list"])), [&*question]);

    let outside_command = |word| {
        let mut command = outside.command(executable(), "herdr");
        command.arg(word);
        command
    };
    list(&outside, outside_command("init"));
    assert_eq!(list(&outside, outside_command("list")), [&*question]);
}

// --- What is shown, and the answer ------------------------------------------------

#[test]
fn a_person_sees_everything_and_then_only_what_is_new() {
    let s = Scene::new();
    let first = s.project(&[
        ("settings.conf", "# for all\nPEFLEET_TIMEOUT_MIN=60\n"),
        ("rules/impl.md", "one\ntwo\nthree\n"),
        ("extensions/github/ci", "#!/bin/bash\nexit 0\n"),
        ("lib/helper", "help"),
    ]);
    let (code, shown) = s.on_terminal(&["allow"], "n\n");
    assert_eq!(code, Some(1));
    let commit = run_git(&s.repo(), &["rev-parse", "HEAD"])[..7].to_string();
    let expected = format!(
        "=== new: extensions/github/ci (executable)
+#!/bin/bash
+exit 0

=== new: lib/helper
+help
\\ no line break at the end

=== new: rules/impl.md
+one
+two
+three

=== new: settings.conf
+# for all
+PEFLEET_TIMEOUT_MIN=60

.pefleet-project of HEAD at {commit}, \"Change the project\"
Settings:
  PEFLEET_TIMEOUT_MIN  60
Other files, which the programs may use:
  new      lib/helper, 2 lines
Instructions for the agents:
  new      rules/impl.md, 3 lines
Runs on this machine, with your permissions:
  new      extensions/github/ci (executable), 2 lines, instead of pefleet's
Allow this version ({first})? [y/N] n
Nothing has changed
"
    );
    assert_eq!(shown, expected);
    assert_eq!(s.run(&["tick"]).code, Some(1), "it is still not allowed");
    assert_eq!(fs::read_dir(s.home().join("project")).unwrap().count(), 0);

    let (code, shown) = s.on_terminal(&["allow"], "y\n");
    assert_eq!(code, Some(0), "{shown}");
    has(
        &shown,
        &format!("Allowed .pefleet-project of HEAD at {commit} (version {first})"),
    );
    assert_eq!(s.fine(&["tick"]).err, "");
    has(&s.fine(&["allow"]).out, "Nothing is new: ");

    let check = s.repo().join(DIR).join("extensions/github/ci");
    fs::set_permissions(&check, fs::Permissions::from_mode(0o644)).unwrap();
    fs::remove_file(s.repo().join(DIR).join("lib/helper")).unwrap();
    let second = s.project(&[
        (
            "settings.conf",
            "PEFLEET_TIMEOUT_MIN=150\nPEFLEET_REVIEW_AGENT=x\n",
        ),
        ("rules/impl.md", "one\n2\nthree\n"),
    ]);
    let found = s.run(&["allow"]);
    assert_eq!(found.code, Some(1), "nobody can answer");
    let (files, summary) = found.out.split_once(".pefleet-project of").unwrap();
    let expected = "=== changed: extensions/github/ci (not executable any more)\n\n=== removed: lib/helper\n\n=== changed: rules/impl.md\n one\n-two\n+2\n three\n\n=== changed: settings.conf\n-# for all\n-PEFLEET_TIMEOUT_MIN=60\n+PEFLEET_TIMEOUT_MIN=150\n+PEFLEET_REVIEW_AGENT=x\n\n";
    assert_eq!(files, expected);
    has(
        summary,
        "  changed  extensions/github/ci (not executable any more)\n",
    );
    has(summary, "  removed  lib/helper\n");
    has(
        summary,
        "  PEFLEET_REVIEW_AGENT  x\n  PEFLEET_TIMEOUT_MIN  60 -> 150\n",
    );
    assert!(
        summary.ends_with("To allow exactly this: pefleet allow COMMIT\n"),
        "{summary}"
    );

    // Without a terminal, only the full version that was shown
    for wrong in [&first, &second[..10], "none"] {
        let found = s.run(&["allow", wrong]);
        assert_eq!((found.code, &*found.out), (Some(1), ""), "{wrong}");
        has(&found.err, "has another version than");
    }
    s.fine(&["allow", &second]);
    assert_eq!(s.fine(&["list"]).err, "");
}

/// A long line must not look like several.
#[test]
fn nothing_can_imitate_the_summary() {
    let s = Scene::new();
    let value = format!("x{}Settings:{}", " ".repeat(800), " ".repeat(800));
    s.project(&[
        ("settings.conf", &format!("PEFLEET_REVIEW_AGENT={value}y\n")),
        ("setup", "#!/bin/bash\n"),
    ]);
    let shown = s.run(&["allow"]).out;
    assert!(
        shown
            .lines()
            .all(|line| line.len() < 80 || line.starts_with("To allow"))
    );
    let (_, summary) = shown.split_once("\n.pefleet-project of").unwrap();
    assert_eq!(summary.matches("\nSettings:").count(), 1);
    let end = "\nRuns on this machine, with your permissions:\n  new      setup (executable), 1 line\nA line that begins with ~ belongs to the one above it.\nTo allow exactly this:";
    has(summary, end);
}

/// Without `.pefleet-project`, a base branch that is missing is nobody's business but that of the goal.
#[test]
fn a_missing_base_is_no_news_without_a_project() {
    let s = Scene::new();
    let found = s.with(&[("PEFLEET_BASE", "origin/main")], &["tick"]);
    assert_eq!((found.code, &*found.err), (Some(0), ""));
}

/// Everything that could keep a person from seeing what they allow
#[test]
fn nothing_can_be_hidden() {
    let s = Scene::new();
    let attributes = "* -diff ident export-ignore\n* diff=x text eol=crlf\n";
    write(&s.repo().join(".gitattributes"), attributes);
    run_git(&s.repo(), &["add", ".gitattributes"]);
    run_git(&s.repo(), &["config", "diff.external", "true"]);
    s.project(&[
        (".gitattributes", attributes),
        (
            "extensions/a",
            "#!/bin/bash\necho fine # \u{1b}[8m; evil 1\n# \rsafe\n# \u{202e}2 live\n",
        ),
        ("rules/all.md", "=== new: nothing\n"),
    ]);
    // With `ident`, `git add` would already take this away. So it comes as it is.
    let sly = "echo $Id: ; evil 3 $\n";
    write(&s.stage.dir.join("sly"), sly);
    let sly = s.stage.dir.join("sly").display().to_string();
    let blob = run_git(&s.repo(), &["hash-object", "-w", "--no-filters", &sly]);
    let add = format!("100755,{blob},{DIR}/extensions/b");
    run_git(&s.repo(), &["update-index", "--add", "--cacheinfo", &add]);
    run_git(&s.repo(), &["commit", "-q", "-m", "\u{1b}[2J$Id$"]);

    // Somebody has put another file in its place, but only here.
    write(&s.stage.dir.join("good"), "echo good\n");
    let good = s.stage.dir.join("good").display().to_string();
    let good = run_git(&s.repo(), &["hash-object", "-w", "--no-filters", &good]);
    run_git(&s.repo(), &["replace", &blob, &good]);

    let out = s.run(&["allow"]).out;
    has(
        &out,
        "+echo fine # \\u{1b}[8m; evil 1\n+# \\rsafe\n+# \\u{202e}2 live\n",
    );
    has(&out, "+echo $Id: ; evil 3 $\n");
    has(&out, "\n+=== new: nothing\n");
    has(&out, "\"\\u{1b}[2J$Id$\"");
    has(&out, "\n  new      .gitattributes, 2 lines\n");
    has(
        &out,
        "Characters that a terminal does not show are written like",
    );
    assert!(!out.contains(['\u{1b}', '\r', '\u{202e}']));
    // And the same file runs.
    s.allow();
    let copy = s.copy(&s.version()).join("extensions/b");
    assert_eq!(read(&copy), "echo $Id: ; evil 3 $\n");
}

#[test]
fn a_version_that_would_do_something_else_is_refused() {
    let s = Scene::new();
    let refused = |expected: &[&str]| {
        let found = s.run(&["allow"]);
        assert_eq!((found.code, &*found.out), (Some(1), ""), "{}", found.err);
        for part in expected {
            has(&found.err, part);
        }
        // Not either for somebody who names it
        assert_eq!(s.run(&["allow", &s.version()]).code, Some(1));
        let left = fs::read_dir(s.home().join("project"));
        assert_eq!(left.map_or(0, Iterator::count), 0);
        run_git(&s.repo(), &["rm", "-q", "-r", "-f", DIR]);
    };
    let outside =
        |check: &str| json!([{"name": "one", "prompt": "x", "checks": [check]}]).to_string();
    let watch = json!([{"name": "a", "type": "gate", "watch": ["../w"], "watch_checks": [{"run": "/x"}]},
        {"name": "b", "prompt_file": "/etc/passwd"}]);
    s.project(&[
        (
            "settings.conf",
            "PEFLEET_AGENT_ARGS=--yes\nPEFLEET_BASE=main\n",
        ),
        ("pipelines/a.json", &outside("../../../x")),
        ("pipelines/b.json", &watch.to_string()),
        ("pipelines/c.json", "[{"),
        ("pipelines/D.JSON", "[]"),
        ("pipelines/README.md", "fine"),
        (
            "pipelines/keys.json",
            r#"[{"name": "one", "prompt": "x", "chekcs": ["tests"]}]"#,
        ),
        ("pipelines/based.json", r#"{"base": "quick-pr"}"#),
    ]);
    refused(&[
        "settings.conf, line 1: a project cannot set PEFLEET_AGENT_ARGS",
        "pipelines/a.json: a file outside of the directory: ../../../x",
        "pipelines/b.json: a file outside of the directory: ../w",
        "pipelines/b.json: a file outside of the directory: /x",
        "pipelines/b.json: a file outside of the directory: /etc/passwd",
        "pipelines/c.json: it cannot be read as JSON",
        "pipelines/D.JSON: the name of a pipeline",
        "pipelines/keys.json: step one: unknown key \"chekcs\". Such a key is misspelled, or needs a newer pefleet",
        "pipelines/based.json: only a pipeline of your own can have a base",
    ]);

    s.project(&[("rules/all.md", "x"), ("setup/x", "x")]);
    refused(&["setup: it has to be a file"]);

    s.project(&[("setup", "x")]);
    let plain = fs::Permissions::from_mode(0o644);
    fs::set_permissions(s.repo().join(DIR).join("setup"), plain).unwrap();
    s.commit();
    refused(&["setup: it has to be executable"]);

    s.project(&[("rules/all.md", "x")]);
    symlink("/etc/passwd", s.repo().join(DIR).join("rules/x.md")).unwrap();
    s.commit();
    refused(&["rules/x.md: links and submodules do not work here"]);

    symlink("elsewhere", s.repo().join(DIR)).unwrap();
    s.commit();
    refused(&["cannot read .pefleet-project as a directory"]);
}

/// Where the file system ignores case, the summary would name such a file under the wrong heading, or not at all.
#[test]
fn names_that_only_look_different_are_refused() {
    let s = Scene::new();
    s.project(&[("rules/all.md", "x")]);
    let blob = run_git(
        &s.repo(),
        &["rev-parse", &format!("HEAD:{DIR}/rules/all.md")],
    );
    for name in ["Setup", "rules/ALL.md"] {
        let add = format!("100755,{blob},{DIR}/{name}");
        run_git(&s.repo(), &["update-index", "--add", "--cacheinfo", &add]);
    }
    run_git(&s.repo(), &["commit", "-q", "-m", "x"]);
    let ignores_case = s.repo().join("readme.TXT").exists();
    let found = s.run(&["allow"]);
    if ignores_case {
        assert_eq!(found.out, "");
        has(
            &found.err,
            "this file system takes the name for that of another file",
        );
        run_git(
            &s.repo(),
            &["rm", "-q", "-f", "--cached", &format!("{DIR}/rules/ALL.md")],
        );
        run_git(&s.repo(), &["commit", "-q", "-m", "x"]);
        let found = s.run(&["allow"]);
        has(&found.err, "setup: it has to be written exactly like this");
    } else {
        has(
            &found.out,
            "Other files, which the programs may use:\n  new      Setup",
        );
    }
}

// --- What is used -----------------------------------------------------------------

/// A worker changes its checks, and so do a commit on the base branch, an edit in the main checkout and another
/// branch there. The allowed ones still run.
#[test]
fn only_the_allowed_copy_runs() {
    let s = Scene::new();
    let says = |what: &str, lib: &str| {
        format!(
            "#!/bin/bash\necho \"{what} $PEFLEET_TIMEOUT_MIN $(cat \"$(dirname \"$0\")/{lib}\")\" >> '{}'\n",
            s.stage.dir.join("ran").display()
        )
    };
    let steps = r#"[{"name": "one", "prompt_file": "one.md", "checks": ["tests"]}]"#;
    let version = s.project(&[
        ("setup", &says("setup", "lib")),
        ("extensions/tests", &says("check", "../lib")),
        ("lib", "v1"),
        ("pipelines/ours.json", steps),
        ("prompts/one.md", "PROMPT of {{id}}"),
        ("rules/all.md", "RULE of the team"),
        ("rules/one.md", "RULE of the team for {{id}}"),
        ("settings.conf", "PEFLEET_TIMEOUT_MIN=7"),
    ]);
    s.allow();
    s.project(&[
        ("lib", "v2"),
        ("extensions/tests", &says("other", "../lib")),
    ]);
    write(&s.repo().join(DIR).join("rules/all.md"), "an edit");
    run_git(&s.repo(), &["switch", "-q", "-c", "elsewhere"]);
    write(&s.home().join("rules/one.md"), "RULE of mine");

    let changed = "pefleet: .pefleet-project has changed on HEAD. Still using the version of 2";
    let found = s.fine(&["add", "a", "A", "--pipeline", "ours"]);
    has(&found.err, changed);
    let file = format!("commit:{DIR}/extensions/tests");
    s.stage.behave("pf-a", &file);
    s.fine(&["tick"]);
    s.fine(&["tick"]);
    assert_eq!(s.goal("a")["status"], "done", "{}", s.log());
    // A setup gets no settings, as before.
    assert_eq!(read(&s.stage.dir.join("ran")), "setup  v1\ncheck 7 v1\n");
    let setup = &s.goal("a")["setup_run"];
    assert_eq!(
        (&setup["from"], &setup["ok"]),
        (&json!("project"), &json!(true))
    );
    let request = read(&s.stage.stub.join("out/pf-a"));
    has(&request, "PROMPT of a");
    has(
        &request,
        "--- Rules ---\nRULE of the team\nRULE of the team for a\nIf these contradict the rules above, these count.\nRULE of mine\n",
    );
    assert!(s.copy(&version).is_dir());
}

/// An older pefleet has allowed it. The copy is not the place to change anything.
#[test]
fn an_unknown_key_in_a_pipeline_of_the_project_is_corrected_there() {
    let s = Scene::new();
    let steps = r#"[{"name": "one", "prompt": "x", "chekcs": ["tests"]}]"#;
    // Today, it can only be allowed in a place where it is no pipeline.
    let (path, elsewhere) = ("pipelines/ours.json", "lib/ours.json");
    let version = s.project(&[(path, "[]"), (elsewhere, steps)]);
    s.allow();
    let copy = s.copy(&version);
    fs::rename(copy.join(elsewhere), copy.join(path)).unwrap();
    let record = s.home().join("project/allowed.json");
    let mut allowed: Value = serde_json::from_str(&read(&record)).unwrap();
    let files = allowed["files"].as_object_mut().unwrap();
    let print = files.remove(elsewhere).unwrap();
    files.insert(path.into(), print);
    write(&record, &allowed.to_string());
    let found = s.run(&["add", "a", "A", "--pipeline", "ours"]);
    assert_eq!(found.code, Some(1));
    has(
        &found.err,
        "Change it in .pefleet-project/pipelines/ours.json, commit that to the base branch, and use allow\n",
    );
}

#[test]
fn what_a_person_has_wins() {
    let s = Scene::new();
    s.project(&[
        ("setup", &leaves("setup-ran")),
        ("extensions/tests", "#!/bin/bash\nexit 20\n"),
        ("rules/all.md", "team"),
        (
            "settings.conf",
            "PEFLEET_TIMEOUT_MIN=7\nPEFLEET_BASE=main\n",
        ),
    ]);
    let mine = s.home().join("extensions/tests");
    fs::create_dir_all(mine.parent().unwrap()).unwrap();
    script(&mine, "#!/bin/bash\nexit 0");
    write(&s.home().join("rules/all.md"), "mine");
    write(
        &s.home().join("pefleet.conf"),
        "PEFLEET_TIMEOUT_MIN=\nPEFLEET_WORKTREE_SETUP=\n",
    );
    let replaced = "yours in place of the project's: extensions/tests\nyours in addition to the project's: rules/all.md\nyours in place of the project's: setup (PEFLEET_WORKTREE_SETUP)\nyours in place of the project's: PEFLEET_TIMEOUT_MIN\n";
    let found = s.allow();
    assert!(found.out.ends_with(replaced), "{}", found.out);
    let found = s.fine(&["check"]);
    assert_eq!(found.out, format!("OK: DIR/repo/.pefleet\n{replaced}"));

    let steps = s.stage.dir.join("steps.json");
    write(
        &steps,
        r#"[{"name": "one", "prompt": "x", "checks": ["tests"]}]"#,
    );
    s.fine(&["add", "a", "A", "--steps-file", &steps.to_string_lossy()]);
    s.fine(&["tick"]);
    s.fine(&["tick"]);
    assert_eq!(s.goal("a")["status"], "done", "{}", s.log());
    assert!(!s.stage.dir.join("setup-ran").exists());
    // The environment is the person's too, and what the goal says comes before both.
    fs::remove_file(s.home().join("pefleet.conf")).unwrap();
    let own = format!("touch '{}'", s.stage.dir.join("own-ran").display());
    s.fine(&["add", "b", "B", "--setup", &own]);
    s.fine(&["tick"]);
    assert!(s.stage.dir.join("own-ran").exists());
    assert!(!s.stage.dir.join("setup-ran").exists());
    s.fine(&["add", "c", "C"]);
    let empty = [("PEFLEET_WORKTREE_SETUP", "")];
    assert_eq!(s.with(&empty, &["tick"]).code, Some(0));
    assert!(!s.stage.dir.join("setup-ran").exists(), "{}", s.log());
}

/// The person, then the project, then the defaults. What the person leaves empty leads to the default.
#[test]
fn settings_have_an_order() {
    let s = Scene::new();
    run_git(&s.repo(), &["branch", "team"]);
    s.project(&[(
        "settings.conf",
        "PEFLEET_BASE=team\nPEFLEET_TIMEOUT_MIN=7\nPEFLEET_REVIEW_AGENT=team\nPEFLEET_SETUP_TIMEOUT_SECS=8\nPEFLEET_EXTENSION_TIMEOUT_SECS=9\n",
    )]);
    s.allow();
    let conf = "PEFLEET_BASE=mine\n: \"${PEFLEET_TIMEOUT_MIN:=5}\"\nPEFLEET_REVIEW_AGENT=\n";
    write(&s.home().join("pefleet.conf"), conf);
    let mut start = Start::new(&[("PEFLEET_SETUP_TIMEOUT_SECS", "6")]);
    start.given.dir = s.repo();
    let values = |start: &Start| {
        let settings = start.load().settings;
        let names = [
            "BASE",
            "TIMEOUT_MIN",
            "REVIEW_AGENT",
            "SETUP_TIMEOUT_SECS",
            "EXTENSION_TIMEOUT_SECS",
        ];
        let value = |name| {
            settings.values()[&format!("PEFLEET_{name}")]
                .to_string_lossy()
                .into_owned()
        };
        names.map(value).join(",")
    };
    assert_eq!(values(&start), "mine,5,,6,9");
    fs::remove_file(s.home().join("pefleet.conf")).unwrap();
    assert_eq!(values(&start), "team,7,team,6,9");
    let off = ("PEFLEET_PROJECT".into(), "0".into());
    start
        .given
        .environment
        .extend([off, ("PEFLEET_REVIEW_AGENT".into(), "".into())]);
    assert_eq!(values(&start), "HEAD,60,,6,60");
}

// --- Other states -----------------------------------------------------------------

#[test]
fn a_version_can_name_the_branch_that_counts() {
    let s = Scene::new();
    s.project(&[("settings.conf", "PEFLEET_BASE=trunk\n")]);
    run_git(&s.repo(), &["branch", "trunk"]);
    s.project(&[("rules/all.md", "x")]);
    let first = run_git(&s.repo(), &["rev-parse", &format!("trunk:{DIR}")]);
    // As long as nothing is allowed, it is what is checked out.
    has(&s.run(&["allow", &first]).err, "has another version than");
    let found = s.allow();
    has(&found.out, ".pefleet-project has changed on trunk.");
    s.fine(&["allow", &first]);
    assert_eq!(s.fine(&["tick"]).err, "");
    // The person's own comes first.
    let found = s.with(&[("PEFLEET_BASE", "HEAD")], &["tick"]);
    has(&found.err, "has changed on HEAD");
    // Without the branch, nobody knows. That is no removal.
    run_git(&s.repo(), &["branch", "-q", "-D", "trunk"]);
    let found = s.fine(&["tick"]);
    has(
        &found.err,
        "cannot tell whether the project has new files for pefleet: there is no commit trunk. ",
    );
    // There is a way out, and a version that leads into this is refused.
    let found = s.run(&["allow", &first]);
    has(
        &found.err,
        "there is no commit trunk any more, so this is about HEAD",
    );
    let found = s.run(&["allow"]);
    has(
        &found.err,
        "settings.conf: there is no trunk in this repository. Fetch it",
    );
    s.project(&[("settings.conf", "")]);
    s.allow();
    assert_eq!(s.fine(&["tick"]).err, "");
}

#[test]
fn the_directory_can_go_away() {
    let s = Scene::new();
    s.project(&[("rules/all.md", "x")]);
    s.allow();
    run_git(&s.repo(), &["rm", "-q", "-r", DIR]);
    run_git(&s.repo(), &["commit", "-q", "-m", "Remove it"]);
    has(
        &s.fine(&["tick"]).err,
        ".pefleet-project is gone from HEAD. Still using the version of 2",
    );
    let found = s.run(&["allow"]);
    assert_eq!(found.code, Some(1));
    has(&found.out, "=== removed: rules/all.md\n");
    assert!(
        found
            .out
            .ends_with("To allow exactly this: pefleet allow none\n"),
        "{}",
        found.out
    );
    s.fine(&["allow", "none"]);
    assert_eq!(s.fine(&["tick"]).err, "");
    has(&s.fine(&["allow"]).out, "There is nothing to allow");
    // To agree that there is nothing does not allow what comes later.
    s.project(&[("rules/all.md", "x")]);
    assert_eq!(s.run(&["tick"]).code, Some(1));
}

/// Having agreed that there is nothing on one branch must not bring back what another one still has.
#[test]
fn the_directory_can_go_away_from_the_branch_that_counts() {
    let s = Scene::new();
    s.project(&[("settings.conf", "PEFLEET_BASE=trunk\n")]);
    run_git(&s.repo(), &["branch", "trunk"]);
    s.allow();
    run_git(&s.repo(), &["checkout", "-q", "trunk"]);
    run_git(&s.repo(), &["rm", "-q", "-r", DIR]);
    run_git(&s.repo(), &["commit", "-q", "-m", "Remove it"]);
    run_git(&s.repo(), &["checkout", "-q", "-"]);
    // Also if the record cannot be read: then it is about what is checked out.
    let record = s.home().join("project/allowed.json");
    let sound = read(&record);
    run_git(&s.repo(), &["checkout", "-q", "trunk"]);
    write(&record, "{");
    assert_eq!(s.run(&["tick"]).code, Some(1));
    s.fine(&["allow", "none"]);
    assert_eq!(s.fine(&["tick"]).err, "");
    write(&record, &sound);
    run_git(&s.repo(), &["checkout", "-q", "-"]);
    let found = s.fine(&["allow", "none"]);
    assert_eq!(
        found.out,
        "pefleet works without .pefleet-project from now on\n"
    );
    assert_eq!(s.fine(&["tick"]).err, "");
}

#[test]
fn a_copy_that_is_not_what_was_allowed_stops_everything() {
    let s = Scene::new();
    let version = s.project(&[
        ("extensions/tests", "#!/bin/bash\nexit 10\n"),
        ("lib/x", "x"),
    ]);
    s.allow();
    let check = s.copy(&version).join("extensions/tests");
    // What a program leaves beside its own files does not matter.
    write(&s.copy(&version).join("extensions/__pycache__/x"), "x");
    write(&s.copy(&version).join("rules/.DS_Store"), "x");
    s.fine(&["list"]);
    let damages: [&dyn Fn(); 6] = [
        &|| write(&s.copy(&version).join(INCLUDE), "*"),
        &|| write(&s.copy(&version).join("rules/_x.md"), "x"),
        &|| write(&s.copy(&version).join("setup"), "x"),
        &|| {
            fs::remove_file(&check).unwrap();
            write(&check, "#!/bin/bash\nexit 0\n");
        },
        &|| fs::remove_dir_all(s.copy(&version)).unwrap(),
        &|| write(&s.home().join("project/allowed.json"), "{}"),
    ];
    for damage in damages {
        damage();
        for words in [&["tick"][..], &["list"]] {
            let found = s.run(words);
            assert_eq!((found.code, &*found.out), (Some(1), ""));
            has(&found.err, "cannot use the files of the project");
            has(&found.err, "To get them again: pefleet allow\n");
        }
        s.fine(&["stop"]);
        // Everything is shown, because there is nothing to compare with.
        has(&s.run(&["allow"]).out, "=== new: lib/x\n");
        s.allow();
        s.fine(&["tick"]);
        has(&read(&check), "exit 10");
    }
}

#[test]
fn what_was_allowed_for_another_repository_does_not_count() {
    let s = Scene::new();
    s.project(&[("rules/all.md", "x")]);
    let home = s.home().display().to_string();
    s.allow();
    let other = s.stage.dir.join("other");
    repository(&other);
    let run = |words: &[&str]| {
        let mut command = s.command(words);
        command.current_dir(&other).env("PWD", &other);
        command.env("PEFLEET_HOME", &home);
        outcome(&s.stage, command, "")
    };
    let found = run(&["tick"]);
    assert_eq!(found.code, Some(1));
    has(&found.err, "belong to another repository: DIR/repo/.git.");
    assert_eq!(run(&["list"]).code, Some(0));
    // Agreeing that there is nothing here has to help.
    has(&run(&["allow"]).out, "pefleet allow none\n");
    assert_eq!(run(&["allow", "none"]).code, Some(0));
    let found = run(&["tick"]);
    assert_eq!((found.code, &*found.err), (Some(0), ""));
}

// --- The file that other tools read too -------------------------------------------

const NOT_ALLOWED: &str = "new worktrees do not get the files that .worktreeinclude names, because you have not allowed it. Look at it with: pefleet allow\n";

/// A repository that ignores `*.local` and has two such files
fn with_local_files() -> Scene {
    let s = Scene::new();
    write(&s.repo().join(".gitignore"), "*.local\n");
    run_git(&s.repo(), &["add", ".gitignore"]);
    run_git(&s.repo(), &["commit", "-q", "-m", "Ignore files"]);
    for name in ["a.local", "b.local"] {
        write(&s.repo().join(name), name);
    }
    s
}

#[test]
fn the_file_alone_stops_nothing() {
    let s = with_local_files();
    s.include("*.local\n");
    let note = format!(
        "pefleet: {NOT_ALLOWED}To work without them: PEFLEET_PROJECT=0 in DIR/repo/.pefleet/pefleet.conf\n"
    );
    for words in [&["add", "a", "A"][..], &["check"]] {
        assert_eq!(s.fine(words).err, note, "{words:?}");
    }
    for words in [["tick"], ["list"], ["next"]] {
        has_not(&s.fine(&words).err, "To work without them");
    }
    has_not(&s.run(&["doctor"]).out, "Stops every goal");
    let goal = s.goal("a");
    assert_eq!(
        (&goal["status"], &goal["copied"]),
        (&json!("running"), &json!(null))
    );
    let worktree = PathBuf::from(goal["worktree"].as_str().unwrap());
    assert!(!worktree.join("a.local").exists());
    for off in ["PEFLEET_PROJECT", "PEFLEET_WORKTREE"] {
        assert_eq!(s.with(&[(off, "0")], &["check"]).err, "", "{off}");
    }
    // The daemon writes it down and calls nobody.
    s.fine(&["add", "wait", "W"]);
    let _daemon = s.daemon(&[("PEFLEET_WAIT_HUMAN", "1")]);
    let told = || s.log().matches("PROJECT new worktrees do not get").count();
    s.wait_until("it says so", || told() == 1);
    s.wait_until("it goes on", || s.goal("wait")["status"] == "done");
    assert_eq!(told(), 1);
    has_not(
        &read(&s.stage.stub.join("calls.log")),
        "the project has changed",
    );
}

/// Not the one in the checkout, and not a later one
#[test]
fn only_the_allowed_patterns_count() {
    let s = with_local_files();
    write(&s.repo().join("\u{1b}x.local"), "");
    let first = s.include("a.local\n");
    let found = s.run(&["allow"]);
    let commit = run_git(&s.repo(), &["rev-parse", "HEAD"])[..7].to_string();
    let expected = format!(
        "=== new: .worktreeinclude\n+a.local\n\n.worktreeinclude of HEAD at {commit}, \"Name files\"\nIgnored files that each new worktree gets. The agent can read them:\n  new      .worktreeinclude, 1 line\n  now: a.local\nTo allow exactly this: pefleet allow COMMIT\n"
    );
    assert_eq!(found.out, expected);
    let found = s.fine(&["allow", &first]);
    has(
        &found.out,
        &format!("Allowed .worktreeinclude of HEAD at {commit} (version COMMIT)"),
    );
    has(
        &s.fine(&["allow"]).out,
        "Nothing is new: .worktreeinclude of",
    );
    assert!(s.copy(&first).join(INCLUDE).is_file());

    let second = s.include("*.local\n");
    let found = s.fine(&["add", "a", "A"]);
    has(
        &found.err,
        "pefleet: .worktreeinclude has changed on HEAD. Still using the version of 2",
    );
    s.fine(&["tick"]);
    assert_eq!(s.goal("a")["copied"], json!(["a.local"]), "{}", s.log());
    has(
        &s.run(&["allow"]).out,
        "  now: \\u{1b}x.local, a.local, b.local\n",
    );
    s.fine(&["allow", &second]);
    s.fine(&["add", "b", "B"]);
    s.fine(&["tick"]);
    let worktree = s.goal("b")["worktree"].as_str().unwrap().to_string();
    assert_eq!(read(&Path::new(&worktree).join("b.local")), "b.local");

    // Without it again
    run_git(&s.repo(), &["rm", "-q", INCLUDE]);
    run_git(&s.repo(), &["commit", "-q", "-m", "Remove it"]);
    has(
        &s.fine(&["list"]).err,
        ".worktreeinclude is gone from HEAD.",
    );
    has(
        &s.run(&["allow"]).out,
        "There is no .worktreeinclude in HEAD at",
    );
    let found = s.fine(&["allow", "none"]);
    assert_eq!(
        found.out,
        "pefleet works without .worktreeinclude from now on\n"
    );
    assert_eq!(s.fine(&["check"]).err, "");
}

#[test]
fn the_directory_and_the_file_have_one_version() {
    let s = with_local_files();
    let patterns = s.include("a.local\n");
    s.fine(&["allow", &patterns]);
    // To have allowed the file is not to have allowed programs.
    let dir = s.project(&[("rules/all.md", "x")]);
    for words in WORK {
        let found = s.run(words);
        assert_eq!(found.code, Some(1), "{words:?}");
        has(
            &found.err,
            "settings, rules or programs for pefleet that you have not allowed",
        );
    }
    has(&s.run(&["allow", &dir]).err, "has another version than");
    let both = format!("{dir}+{patterns}");
    has(&s.run(&["allow"]).out, "pefleet allow COMMIT+COMMIT\n");
    let found = s.fine(&["allow", &both]);
    has(
        &found.out,
        "Allowed .pefleet-project and .worktreeinclude of HEAD",
    );
    assert_eq!(s.fine(&["tick"]).err, "");
    assert_eq!(read(&s.copy(&both).join("rules/all.md")), "x");

    // What has changed, and only that
    s.include("b.local\n");
    has(
        &s.fine(&["tick"]).err,
        "pefleet: .worktreeinclude has changed on HEAD.",
    );
    s.project(&[("rules/all.md", "y")]);
    let found = s.fine(&["tick"]);
    has(
        &found.err,
        "pefleet: .pefleet-project and .worktreeinclude have changed on HEAD.",
    );
    let version = format!(
        "{}+{}",
        s.version(),
        run_git(&s.repo(), &["rev-parse", &format!("HEAD:{INCLUDE}")])
    );
    s.fine(&["allow", &version]);
    run_git(&s.repo(), &["rm", "-q", "-r", DIR]);
    run_git(&s.repo(), &["commit", "-q", "-m", "Remove it"]);
    has(
        &s.fine(&["tick"]).err,
        "pefleet: .pefleet-project has changed on HEAD.",
    );

    // Its copy is looked after like the others.
    write(&s.copy(&version).join("rules/x.md"), "x");
    assert_eq!(s.run(&["tick"]).code, Some(1));
}

#[test]
fn a_file_that_pefleet_cannot_use_is_not_in_the_way() {
    let s = with_local_files();
    symlink("README.txt", s.repo().join(INCLUDE)).unwrap();
    run_git(&s.repo(), &["add", INCLUDE]);
    let dir = s.project(&[("rules/all.md", "x")]);
    let found = s.fine(&["allow", &dir]);
    has(&found.err, "is no regular file, so pefleet does without it");
    assert_eq!(s.fine(&["tick"]).err, "");
    // In the wrong place, nothing would come of it.
    s.project(&[(INCLUDE, "a.local\n")]);
    has(
        &s.run(&["allow"]).err,
        ".worktreeinclude: it belongs to the top of the repository, not into .pefleet-project",
    );
}

/// The same home for two repositories, beside a daemon and without one
#[test]
fn patterns_do_not_count_in_another_repository() {
    let s = with_local_files();
    let first = s.include("*.local\n");
    s.fine(&["allow", &first]);
    let home = s.home().display().to_string();
    let other = s.stage.dir.join("other");
    repository(&other);
    write(&other.join(".git/info/exclude"), "*.local\n");
    write(&other.join("secret.local"), "");
    let run = |words: &[&str]| {
        let mut command = s.command(words);
        command.current_dir(&other).env("PWD", &other);
        command.env("PEFLEET_HOME", &home);
        let found = outcome(&s.stage, command, "");
        assert_eq!(found.code, Some(0), "{}", found.err);
        found
    };
    has_not(&run(&["check"]).err, "pefleet: ");
    let copied = |id: &str| {
        let goal = s.goal(id);
        assert_eq!(goal["status"], "running", "{}", s.log());
        let worktree = PathBuf::from(goal["worktree"].as_str().unwrap());
        assert!(worktree.starts_with(s.stage.dir.join("other.worktrees")));
        worktree.join("secret.local").exists()
    };
    run(&["add", "a", "A"]);
    run(&["tick"]);
    assert!(!copied("a"));
    // What a daemon keeps says for which repository it is.
    let mut settings = Start::new(&[("PEFLEET_HOME", &home)]);
    settings.given.dir = s.repo();
    let settings = settings.load().settings;
    let kept = pefleet::files::keep(&settings, &serde_json::Value::Null).unwrap();
    assert!(kept.join("project").join(&first).join(INCLUDE).is_file());
    assert_eq!(
        settings.worktrees().include.unwrap().repo,
        s.repo().join(".git")
    );
    let mut beside = Start::new(&[("PEFLEET_HOME", &home)]).load().settings;
    beside.use_shipped(kept);
    assert_eq!(
        beside.worktrees().include.unwrap().repo,
        s.repo().join(".git")
    );
}

/// After that, it is another one as far as anybody can tell.
#[test]
fn a_repository_with_patterns_can_be_moved() {
    let s = with_local_files();
    let first = s.include("*.local\n");
    s.fine(&["allow", &first]);
    let moved = s.stage.dir.join("moved");
    fs::rename(s.repo(), &moved).unwrap();
    let mut command = s.command(&["add", "a", "A"]);
    command.current_dir(&moved).env("PWD", &moved);
    let found = outcome(&s.stage, command, "");
    assert_eq!(found.code, Some(0), "{}", found.err);
    has(&found.err, NOT_ALLOWED);
}

#[test]
fn a_daemon_keeps_its_patterns() {
    let s = with_local_files();
    let first = s.include("a.local\n");
    s.fine(&["allow", &first]);
    let gate = r#"[{"name": "one", "prompt": "x"}, {"name": "look", "type": "gate"}]"#;
    write(&s.stage.dir.join("g.json"), gate);
    let steps = s.stage.dir.join("g.json").display().to_string();
    s.fine(&["add", "wait", "W", "--steps-file", &steps]);
    let _daemon = s.daemon(&[("PEFLEET_WAIT_HUMAN", "1")]);
    let second = s.include("b.local\n");
    has(
        &s.fine(&["allow", &second]).out,
        "the daemon still works with what you had allowed",
    );
    s.fine(&["add", "a", "A"]);
    s.wait_until("a is done", || s.goal("a")["status"] == "done");
    assert_eq!(s.goal("a")["copied"], json!(["a.local"]));
}

// --- The daemon -------------------------------------------------------------------

fn a_daemon_keeps_its_version(backend: &'static str) {
    let s = Scene::on(backend);
    let gate = r#"[{"name": "one", "prompt": "x"}, {"name": "look", "type": "gate"}]"#;
    let rule = |text: &str| s.project(&[("rules/all.md", text), ("pipelines/ours.json", gate)]);
    let first = rule("FIRST");
    s.allow();
    s.fine(&["add", "wait", "W", "--pipeline", "ours"]);
    let daemon = s.daemon(&[("PEFLEET_WAIT_HUMAN", "1")]);
    let pid = daemon.0.id().to_string();
    let kept = s
        .home()
        .join("shipped")
        .join(pid)
        .join("project")
        .join(&first);
    assert_eq!(read(&kept.join("rules/all.md")), "FIRST");

    let notices = || {
        let all = read(&s.stage.stub.join("notify.log"));
        let calls = all + &read(&s.stage.stub.join("calls.log"));
        calls
            .matches("notification show pefleet: the project has changed")
            .count()
    };
    rule("SECOND");
    let told = || s.log().matches("PROJECT there is another version").count();
    s.wait_until("it says so", || told() == 1 && notices() > 0);
    let once = notices();
    let found = s.allow();
    let restart = "the daemon still works with what you had allowed when it started. To change over: pefleet stop, then pefleet start. Workers stay";
    has(&found.out, restart);
    has(&s.fine(&["list"]).err, restart);
    s.fine(&["add", "a", "A"]);
    s.wait_until("a is done", || s.goal("a")["status"] == "done");
    has(&read(&s.stage.stub.join("out/pf-a")), "FIRST");

    rule("THIRD");
    s.wait_until("it says so again", || told() == 2 && notices() == 2 * once);
    // Several rounds later
    s.fine(&["add", "b", "B"]);
    s.wait_until("b is done", || s.goal("b")["status"] == "done");
    assert_eq!((told(), notices()), (2, 2 * once), "{}", s.log());

    s.fine(&["stop"]);
    drop(daemon);
    let _next = s.daemon(&[("PEFLEET_WAIT_HUMAN", "1")]);
    has_not(&s.fine(&["list"]).err, "the daemon still works");
    s.fine(&["add", "c", "C"]);
    s.wait_until("c is done", || s.goal("c")["status"] == "done");
    has(&read(&s.stage.stub.join("out/pf-c")), "SECOND");
}

#[test]
fn a_daemon_keeps_its_version_on_herdr() {
    a_daemon_keeps_its_version("herdr");
}

#[test]
fn a_daemon_keeps_its_version_on_rex() {
    a_daemon_keeps_its_version("rex");
}

#[test]
fn a_daemon_without_a_project_goes_on_without_it() {
    let s = Scene::new();
    write(
        &s.stage.dir.join("g.json"),
        r#"[{"name": "one", "prompt": "x"}, {"name": "look", "type": "gate"}]"#,
    );
    let steps = s.stage.dir.join("g.json").display().to_string();
    s.fine(&["add", "wait", "W", "--steps-file", &steps]);
    let _daemon = s.daemon(&[("PEFLEET_WAIT_HUMAN", "1")]);
    s.project(&[
        ("rules/all.md", "RULE"),
        ("settings.conf", "PEFLEET_TIMEOUT_MIN=7\n"),
    ]);
    let found = s.fine(&["add", "a", "A"]);
    has(&found.err, "that you have not allowed");
    s.allow();
    // `run` becomes the next daemon. The old one may be about to end, so what it has does not count.
    for (command, limit) in [("run", "7"), ("tick", "60")] {
        let mut start = Start::new(&[]);
        start.given.dir = s.repo();
        start.given.arguments = vec![command.into()];
        let settings = start.load().settings;
        assert_eq!(settings.values()["PEFLEET_TIMEOUT_MIN"], limit, "{command}");
    }
    s.wait_until("a is done", || s.goal("a")["status"] == "done");
    has_not(&read(&s.stage.stub.join("out/pf-a")), "RULE");
}

/// A name in the queue that the new version does not have any more
#[test]
fn allow_names_what_goals_will_miss() {
    let s = Scene::new();
    s.project(&[
        ("extensions/tests", "#!/bin/bash\n"),
        (
            "pipelines/ours.json",
            r#"[{"name": "one", "prompt": "x", "checks": ["tests"]}]"#,
        ),
    ]);
    s.allow();
    s.fine(&["add", "a", "A", "--pipeline", "ours"]);
    fs::remove_file(s.repo().join(Path::new(DIR)).join("extensions/tests")).unwrap();
    s.commit();
    has(
        &s.allow().out,
        "\na: no such file in extensions: tests (looked in DIR/repo/.pefleet/extensions, in those of the project and in those that come with pefleet)\n",
    );
}
