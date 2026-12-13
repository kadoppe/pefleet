//! The command `doctor`, with stand-ins for the terminals, the agent and the GitHub CLI.

mod common;

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use common::{
    Outcome, Stage, executable, outcome, put, repository, root, run, run_git, script, write,
};
use pefleet::doctor;
use pefleet::drivers::Probe;
use pefleet::engine::Engine;
use pefleet::files;
use serde_json::{Value, json};

const CLAUDE: &str =
    "#!/bin/bash\necho \"claude $*\" >> \"$STUB/agent-calls.log\"\necho '2.1.346 (Claude Code)'";
const TRUST: &str = "pefleet cannot tell whether this is fine, so look yourself:
- login, trust and permissions of the agent: run `claude` once in DIR/repo. If it asks whether you trust the folder, answer it. Under /permissions, see whether it may edit files and run `git add` and `git commit` without asking. A goal is parked when its agent asks. Worktrees have only committed files, so commit .claude/settings.json if your permissions are there
";

/// A repository in `repo`, an empty queue, and an agent in `bin`, which comes first in the PATH
fn scene() -> Stage {
    let stage = Stage::new();
    repository(&stage.dir.join("repo"));
    put(&stage, &json!([]));
    fs::create_dir(stage.dir.join("bin")).unwrap();
    script(&stage.dir.join("bin/claude"), CLAUDE);
    stage
}

fn ask(stage: &Stage, backend: &str, more: &[(&str, &str)]) -> Outcome {
    let mut command = stage.command(executable(), backend);
    let repo = stage.dir.join("repo");
    let path = std::env::var("PATH").unwrap();
    let path = format!("{}:{path}", stage.dir.join("bin").display());
    command
        .env("PATH", path)
        .current_dir(&repo)
        .env("PWD", &repo);
    command.envs(more.iter().copied()).arg("doctor");
    outcome(stage, command, "")
}

/// What it says with these settings. It has to end with this code, and to keep quiet otherwise.
fn says(stage: &Stage, code: i32, more: &[(&str, &str)]) -> String {
    let found = ask(stage, "herdr", more);
    assert_eq!((found.code, &*found.err), (Some(code), ""), "{}", found.out);
    found.out
}

/// The lines of a section, up to the empty line
fn section<'a>(text: &'a str, title: &str) -> &'a str {
    let start = text.split_once(&format!("{title}:\n"));
    start.map_or("", |(_, rest)| {
        rest.split("\n\n").next().unwrap_or_default()
    })
}

fn every(text: &str) -> &str {
    section(text, "Stops every goal")
}

fn some(text: &str) -> &str {
    section(text, "Stops only some goals")
}

fn later(text: &str) -> &str {
    section(text, "Stops none of these goals, but worth knowing")
}

fn goal(id: &str, more: Value) -> Value {
    let mut goal = json!({"id": id, "prompt": "x", "status": "pending"});
    goal.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    goal
}

/// Every path below a directory with what it is or has
fn files_in(dir: &Path) -> Vec<String> {
    let mut all = Vec::new();
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            all.extend(files_in(&path));
        }
        let time = fs::metadata(&path).unwrap().modified().unwrap();
        all.push(format!("{} {time:?}", path.display()));
    }
    all.sort();
    all
}

#[test]
fn all_is_fine() {
    let stage = scene();
    let text = says(&stage, 0, &[]);
    let (before, fine) = text
        .split_once("\nFine: settings and queue (0 goals); Herdr 0.9.5; Claude Code 2.1.346 (")
        .unwrap();
    assert_eq!(before, TRUST);
    let (path, rest) = fine.split_once(", as pefleet finds it); git ").unwrap();
    assert_eq!(path, "DIR/bin/claude");
    let (_, rest) = rest.split_once("; ").unwrap();
    assert_eq!(
        rest,
        "starting point; target branch (main)\nState: DIR/home\nNo daemon is running. To start it: PEFLEET_HOME=DIR/home pefleet run\n\nNothing found that would stop a goal.\n"
    );
}

#[test]
fn it_changes_nothing_and_asks_only_what_it_has_to() {
    let stage = scene();
    put(
        &stage,
        &json!([goal("a", json!({"cwd": stage.dir.join("repo")}))]),
    );
    let places = || [files_in(&stage.home()), files_in(&stage.dir.join("repo"))];
    let before = places();
    says(&stage, 0, &[]);
    assert_eq!(places(), before);
    assert_eq!(stage.calls("calls.log"), ["workspace list", "--version"]);
    assert_eq!(stage.calls("agent-calls.log"), ["claude --version"]);

    // Before `init` there is not even a directory for the state.
    fs::remove_dir_all(stage.home()).unwrap();
    let text = says(&stage, 1, &[]);
    assert_eq!(
        every(&text),
        "- there is no queue at DIR/home/queue.json\n  Repair: PEFLEET_HOME=DIR/home pefleet init"
    );
    assert!(text.ends_with("\n1 thing would stop a goal.\n"));
    assert!(!stage.home().exists());
}

/// A missing server stops nothing, because Rex starts it. But `doctor` must not be the one that makes it do so.
#[test]
fn rex_is_not_started() {
    let stage = scene();
    let fine = ask(&stage, "rex", &[]);
    assert_eq!(fine.code, Some(0), "{}", fine.out);
    assert!(fine.out.contains("; Rex 1.0.1; "), "{}", fine.out);
    write(&stage.stub.join("down"), "");
    let down = ask(&stage, "rex", &[]);
    assert_eq!(down.code, Some(0), "{}", down.out);
    assert!(down.out.contains("; Rex 1.0.1 (no server is running; "));
    let calls = stage.calls("rex-calls.log");
    assert!(
        calls
            .iter()
            .all(|call| call.starts_with("--autostart=false "))
    );
    // A version that does not know the option
    let old = script(&stage.dir.join("old-rex"), "#!/bin/bash\nexit 2");
    let old = old.path.to_string_lossy().into_owned();
    let unknown = ask(&stage, "rex", &[("PEFLEET_REX", &old)]);
    assert_eq!(unknown.code, Some(0), "{}", unknown.out);
    assert!(
        unknown
            .out
            .contains("- this version of Rex cannot be asked")
    );
}

#[test]
fn a_terminal_that_is_missing_or_silent() {
    let stage = scene();
    let text = says(&stage, 1, &[("PEFLEET_HERDR", "no-such-herdr")]);
    assert!(
        every(&text).starts_with("- no-such-herdr is not in the PATH\n  Repair: install Herdr")
    );
    let outside = says(&stage, 0, &[("HERDR_ENV", "")]);
    assert!(outside.contains("- Herdr answers, but pefleet was not started inside"));
    // pefleet.conf goes through bash, which must not lose where pefleet was started.
    write(&stage.home().join("pefleet.conf"), "PEFLEET_BASE=main\n");
    assert!(says(&stage, 0, &[]).contains("; Herdr 0.9.5; "));
    write(&stage.stub.join("down"), "");
    let text = says(&stage, 1, &[]);
    assert!(
        every(&text)
            .starts_with("- Herdr does not answer: server_unavailable\n  Repair: start Herdr")
    );
}

#[test]
fn a_terminal_that_hangs_is_given_up() {
    let stage = scene();
    write(&stage.stub.join("hang"), "");
    let engine = Engine::new(stage.settings_for_rounds(&[]));
    let scratch = stage.dir.join("scratch");
    fs::create_dir(&scratch).unwrap();
    let started = Instant::now();
    let limit = Duration::from_secs(1);
    let probe = Probe {
        scratch: &scratch,
        limit,
        stop: None,
    };
    let text = doctor::examine(&engine, &probe).text();
    assert!(
        text.contains("- Herdr did not answer within 1s\n"),
        "{text}"
    );
    assert!(started.elapsed() < Duration::from_secs(30));
    assert_eq!(files_in(&scratch), [""; 0]);
}

#[test]
fn the_agent() {
    let stage = scene();
    let none = says(&stage, 1, &[("PEFLEET_AGENT_KIND", "/no/such/claude")]);
    assert!(every(&none).starts_with("- the agent: there is no program /no/such/claude\n"));
    // Another one is never run.
    script(
        &stage.dir.join("bin/other"),
        "#!/bin/bash\ntouch \"$STUB/ran\"",
    );
    let other = says(&stage, 0, &[("PEFLEET_AGENT_KIND", "other")]);
    assert!(
        other
            .contains("- the agent other: pefleet knows only Claude Code (it is at DIR/bin/other)")
    );
    assert!(other.contains("start other once by hand in DIR/repo"));
    assert!(!stage.stub.join("ran").exists());
    script(
        &stage.dir.join("bin/claude"),
        "#!/bin/bash\necho broken >&2; exit 3",
    );
    let broken = says(&stage, 0, &[]);
    assert!(
        broken.contains("- `claude --version` fails: broken ("),
        "{broken}"
    );
}

#[test]
fn a_queue_with_problems() {
    let stage = scene();
    write(&stage.queue(), "{");
    let text = says(&stage, 1, &[]);
    assert!(
        every(&text).starts_with("- cannot read queue.json: "),
        "{text}"
    );
    assert!(every(&text).ends_with(
        "  Repair: edit DIR/home/queue.json, then: PEFLEET_HOME=DIR/home pefleet check"
    ));
    // The rest is still looked at.
    assert!(text.contains("Fine: Herdr 0.9.5; "), "{text}");

    put(
        &stage,
        &json!([
            goal("a", json!({"after": ["b"]})),
            goal("b", json!({"after": ["a"]}))
        ]),
    );
    assert!(every(&says(&stage, 1, &[])).contains("cycle"));
    let steps = json!([{"name": "one", "prompt_file": "none.md"}]);
    put(
        &stage,
        &json!([goal("a", json!({"steps": steps})), goal("b", json!({}))]),
    );
    let text = says(&stage, 1, &[]);
    assert!(
        some(&text).starts_with("- a: no such file in prompts: none.md\n"),
        "{text}"
    );
    assert_eq!(every(&text), "");
}

#[test]
fn a_place_without_anything_to_start_from() {
    let stage = scene();
    fs::rename(stage.dir.join("repo"), stage.dir.join("full")).unwrap();
    let repo = stage.dir.join("repo");
    fs::create_dir(&repo).unwrap();
    let text = says(&stage, 1, &[]);
    assert!(
        every(&text).starts_with(
            "- no repository with files to work on: DIR/repo (fatal: not a git repository"
        ),
        "{text}"
    );
    let plain = says(&stage, 0, &[("PEFLEET_WORKTREE", "0")]);
    assert!(plain.contains("; working directory\n"), "{plain}");
    assert!(!plain.contains("git 2"), "{plain}");

    run_git(&repo, &["init", "-q", "-b", "main"]);
    let text = says(&stage, 1, &[]);
    assert!(
        every(&text).starts_with("- nothing has been committed in DIR/repo"),
        "{text}"
    );
    assert!(text.ends_with("\n1 thing would stop a goal.\n"), "{text}");

    // No goal would start in that repository. The one that there is has its own.
    put(
        &stage,
        &json!([goal("a", json!({"cwd": stage.dir.join("full")}))]),
    );
    let text = says(&stage, 0, &[]);
    assert!(text.contains("run `claude` once in DIR/full"), "{text}");
}

#[test]
fn a_git_that_does_not_work() {
    let stage = scene();
    script(
        &stage.dir.join("bin/git"),
        "#!/bin/bash\necho 'no developer tools were found' >&2; exit 1",
    );
    let text = says(&stage, 1, &[]);
    assert_eq!(
        every(&text),
        "- git does not work: no developer tools were found\n  Repair: install git, so that `git --version` works"
    );
    says(&stage, 0, &[("PEFLEET_WORKTREE", "0")]);
}

#[test]
fn a_base_that_does_not_exist() {
    let stage = scene();
    let repo = stage.dir.join("repo");
    let text = says(&stage, 1, &[("PEFLEET_BASE", "gone")]);
    assert!(
        every(&text).starts_with(
            "- there is no gone in DIR/repo to start from\n  Repair: set PEFLEET_BASE"
        )
    );
    // The launch would fetch it.
    run_git(&repo, &["remote", "add", "origin", "/nowhere"]);
    let text = says(&stage, 0, &[("PEFLEET_BASE", "origin/main")]);
    assert!(
        text.contains("- origin/main is not known in DIR/repo yet."),
        "{text}"
    );

    let own = json!({"base": "gone"});
    put(
        &stage,
        &json!([goal("a", own.clone()), goal("b", own), goal("c", json!({}))]),
    );
    let text = says(&stage, 1, &[]);
    assert_eq!(
        some(&text),
        "- a, b: there is no gone in DIR/repo to start from\n  Repair: set another base for the goal in queue.json"
    );
    assert_eq!(every(&text), "");
    // A goal that goes on with a branch needs no base, and neither does one that has a worktree or waits for others.
    run_git(&repo, &["branch", "mine"]);
    put(
        &stage,
        &json!([
            goal("a", json!({"base": "gone", "branch": "mine"})),
            goal("b", json!({"base": "gone", "worktree": "/some/where"})),
            goal("c", json!({"after": ["a"]}))
        ]),
    );
    says(&stage, 0, &[]);
}

#[test]
fn nobody_to_commit() {
    let stage = scene();
    run_git(
        &stage.dir.join("repo"),
        &["config", "user.useConfigOnly", "true"],
    );
    let unknown = [("GIT_COMMITTER_NAME", ""), ("GIT_COMMITTER_EMAIL", "")];
    let text = says(&stage, 1, &unknown);
    assert!(
        every(&text).starts_with("- git does not know who commits in DIR/repo: "),
        "{text}"
    );
    let all = [&unknown[..], &[("PEFLEET_REQUIRE_COMMIT", "0")]].concat();
    assert!(later(&says(&stage, 0, &all)).contains("who commits"));
}

#[test]
fn a_target_branch_is_needed_only_where_a_request_names_it() {
    let stage = scene();
    run_git(&stage.dir.join("repo"), &["switch", "-q", "--detach"]);
    let why = "no branch is checked out in DIR/repo, so the work has no branch";
    let text = says(&stage, 0, &[]);
    assert!(later(&text).contains(why), "{text}");
    let steps = json!([{"name": "one", "prompt_file": "one.md"}]);
    write(
        &stage.home().join("prompts/one.md"),
        "Compare with {{target}}",
    );
    put(
        &stage,
        &json!([goal("a", json!({"steps": steps})), goal("b", json!({}))]),
    );
    let text = says(&stage, 1, &[]);
    assert!(some(&text).starts_with(&format!("- a: {why}")), "{text}");
}

#[test]
fn a_terminal_of_some_goals() {
    let stage = scene();
    put(
        &stage,
        &json!([goal("a", json!({"backend": "rex"})), goal("b", json!({}))]),
    );
    let text = says(&stage, 1, &[("PEFLEET_REX", "no-such-rex")]);
    assert!(
        some(&text).starts_with("- a: no-such-rex is not in the PATH\n"),
        "{text}"
    );
    assert_eq!(every(&text), "");
}

#[test]
fn tools_are_named_only_if_something_here_needs_them() {
    let stage = scene();
    let gh = root().join("tests/fake-gh").display().to_string();
    let gh = [("PEFLEET_GH", &*gh)];
    let logged_out = stage.stub.join("gh-logged-out");
    write(&logged_out, "");
    assert!(!says(&stage, 0, &gh).contains("gh"));

    // Only a pipeline of one's own, with which no goal has been added
    let check = json!([{"name": "one", "prompt": "x", "checks": [{"run": "github/pr"}]}]);
    write(
        &stage.home().join("pipelines/mine.json"),
        &check.to_string(),
    );
    let text = says(&stage, 0, &gh);
    assert!(
        later(&text).contains("(needed by github/pr in your pipelines: mine)"),
        "{text}"
    );

    let watch = json!([{"name": "one", "prompt": "x"}, {"name": "gate", "type": "gate", "watch": ["github/ci"]}]);
    let done = json!({"steps": watch, "status": "done", "step": 2, "workdir": "/some/where"});
    put(
        &stage,
        &json!([
            goal("a", json!({"steps": check})),
            goal("b", done),
            goal("c", json!({}))
        ]),
    );
    let text = says(&stage, 1, &gh);
    assert_eq!(
        some(&text),
        "- a, b: gh is not ready: You are not logged into any GitHub hosts. To log in, run: gh auth login (needed by github/ci, github/pr)\n  Repair: gh auth login, and see: gh auth status"
    );
    fs::remove_file(logged_out).unwrap();
    let text = says(&stage, 0, &gh);
    assert!(text.contains("; gh 2.80.0; jq\n"), "{text}");

    // An extension of one's own, with a program that nobody has
    write(
        &stage.home().join("extensions/mine"),
        "#!/bin/bash\n# pefleet-needs: no-such-tool\n",
    );
    let check = json!([{"name": "one", "prompt": "x", "checks": ["mine"]}]);
    put(&stage, &json!([goal("a", json!({"steps": check}))]));
    let text = says(&stage, 1, &gh);
    assert!(
        some(&text).starts_with("- a: no-such-tool is not in the PATH (needed by mine)\n"),
        "{text}"
    );
}

#[test]
fn the_shipped_extensions_say_what_they_need() {
    for kind in fs::read_dir(root().join("extensions")).unwrap().flatten() {
        for file in fs::read_dir(kind.path()).unwrap().flatten() {
            let text = fs::read_to_string(file.path()).unwrap();
            let code = text
                .lines()
                .filter(|line| !line.trim_start().starts_with('#'));
            let code: String = code.map(|line| format!("{line}\n")).collect();
            let used = [("jq", "jq "), ("gh", "PEFLEET_GH")];
            let used = used.iter().filter(|(_, sign)| code.contains(sign));
            let used: Vec<&str> = used.map(|(name, _)| *name).collect();
            assert_eq!(
                files::needs(&file.path()),
                used,
                "{}",
                file.path().display()
            );
        }
    }
}

#[test]
fn a_notifier_and_the_daemon() {
    let stage = scene();
    write(
        &stage.home().join("daemon.pid"),
        &format!("{}\n", std::process::id()),
    );
    let text = says(&stage, 0, &[("PEFLEET_NOTIFY", "no-such-notifier")]);
    assert!(
        later(&text).starts_with("- PEFLEET_NOTIFY is no-such-notifier, but"),
        "{text}"
    );
    let running = format!("The daemon is running (PID {})\n", std::process::id());
    assert!(text.contains(&running), "{text}");
}

#[test]
fn init_names_it() {
    let stage = Stage::new();
    let out = run(&stage, "herdr", &["init"], "").out;
    assert!(
        out.ends_with(": PEFLEET_HOME=DIR/home pefleet doctor\n"),
        "{out}"
    );
}
