//! The command `doctor`, with stand-ins for the terminals, the agent and the GitHub CLI.

use crate::common;

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::Stdio;
use std::thread;
use std::time::{Duration, Instant};

use common::{
    Outcome, Silence, Stage, Started, executable, outcome, put, read, repository, root, run,
    run_git, script, write,
};
use pefleet::doctor;
use pefleet::drivers::Probe;
use pefleet::engine::Engine;
use pefleet::files;
use serde_json::{Value, json};

const TRUST: &str = "pefleet cannot tell whether this is fine, so look yourself:
- trust and permissions of the agent: run `claude` once in DIR/repo. If it asks whether you trust the folder, answer it. Under /permissions, see whether it may edit files and run `git add` and `git commit` without asking. A goal is parked when its agent asks and nobody answers in time. Worktrees have only committed files, so commit .claude/settings.json if your permissions are there
";

/// A repository in `repo`, an empty queue, and an empty directory `bin`, which comes first in the PATH
fn scene() -> Stage {
    let stage = Stage::outside();
    repository(&stage.dir.join("repo"));
    put(&stage, &json!([]));
    fs::create_dir(stage.dir.join("bin")).unwrap();
    stage
}

fn ask(stage: &Stage, backend: &str, more: &[(&str, &str)]) -> Outcome {
    pefleet(stage, "doctor", backend, more)
}

fn pefleet(stage: &Stage, command: &str, backend: &str, more: &[(&str, &str)]) -> Outcome {
    let word = command;
    let mut command = stage.command(executable(), backend);
    let repo = stage.dir.join("repo");
    let mut path = stage.dir.join("bin").into_os_string();
    path.push(":");
    path.push(stage.path());
    command
        .env("PATH", path)
        .current_dir(&repo)
        .env("PWD", &repo);
    command.envs(more.iter().copied()).arg(word);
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
    assert_eq!(path, "DIR/stub/bin/claude");
    let (_, rest) = rest.split_once("; ").unwrap();
    // The machine can have another pefleet in its PATH, or none.
    let rest = rest.split_inclusive('\n');
    let rest = rest.filter(|line| !line.contains("by its path: "));
    assert_eq!(
        rest.collect::<String>(),
        "starting point; target branch (main); login\nState: DIR/home\nNo daemon is running. To start it: PEFLEET_HOME=DIR/home pefleet start\n\nNothing found that would stop a goal.\n"
    );
}

/// Requests name the path then, so nothing has to be repaired.
#[test]
fn another_pefleet_or_none_in_the_path() {
    let stage = scene();
    let installed = stage.dir.join("bin/pefleet");
    let path = |found: &str| {
        let rest = stage.path_without_pefleet();
        let path = format!("{found}{}:{rest}", stage.agents().display());
        let said = says(&stage, 0, &[("PATH", &path)]);
        let line = said.lines().find(|line| line.contains("by its path: "));
        line.map(String::from)
    };
    let bin = format!("{}:", stage.dir.join("bin").display());
    let so = format!(
        ". So requests tell workers to call this one, {}, by its path: ",
        env!("CARGO_PKG_VERSION")
    );
    let line = path(&bin).unwrap();
    let start = format!("As far as doctor can see, no pefleet is in the PATH{so}/");
    assert!(line.starts_with(&start), "{line}");
    assert!(line.ends_with("/pefleet"), "{line}");

    // However it is called, the path is the one that workers have the permission for.
    let clean = executable();
    let dir = clean.parent().unwrap();
    let detour = dir.join("..").join(dir.file_name().unwrap());
    let mut command = stage.command(detour.join("pefleet"), "herdr");
    let path_of = format!(
        "{}:{}",
        stage.agents().display(),
        stage.path_without_pefleet()
    );
    command.env("PATH", path_of).arg("doctor");
    let said = outcome(&stage, command, "").out;
    let end = format!("by its path: {}\n", clean.display());
    assert!(said.contains(&end), "{said}");

    script(&installed, "#!/bin/sh\necho pefleet 0.13.0");
    let line = path(&bin).unwrap();
    let start = format!(
        "As far as doctor can see, another pefleet 0.13.0 is in the PATH, DIR/bin/pefleet{so}/"
    );
    assert!(line.starts_with(&start), "{line}");

    fs::remove_file(&installed).unwrap();
    symlink(executable(), &installed).unwrap();
    assert_eq!(path(&bin), None);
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
    assert_eq!(
        stage.calls("claude-calls.log"),
        ["--version ", "--version ", "auth status "]
    );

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
    // This runs in the process of the test, where `claude` would be the real one.
    let none = [("PEFLEET_AGENT_KIND", "/no/such/claude")];
    let engine = Engine::new(stage.settings_for_rounds(&none));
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
    assert!(other.contains(
        "- the agent other: pefleet knows only Claude Code and Codex CLI (it is at DIR/bin/other)"
    ));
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

/// Each agent that a goal has is looked at, besides that of the settings.
#[test]
fn the_agent_of_a_goal() {
    let stage = scene();
    symlink(root().join("tests/fake-codex"), stage.dir.join("bin/codex")).unwrap();
    put(&stage, &json!([goal("a", json!({"agent_kind": "codex"}))]));
    let text = says(&stage, 0, &[]);
    assert!(text.contains("Codex CLI 0.177.3 ("), "{text}");
    assert!(text.contains("Claude Code 2.1.346 ("), "{text}");
    assert!(text.contains("give it `--approve-for-me`"), "{text}");
    write(&stage.stub.join("codex-login"), "no");
    let text = says(&stage, 1, &[]);
    // Only the goal with Codex needs it.
    assert_eq!(
        some(&text),
        "- a: Codex CLI has no login\n  Repair: run `codex login`",
        "{text}"
    );
    assert_eq!(every(&text), "", "{text}");
    std::fs::remove_file(stage.dir.join("bin/codex")).unwrap();
    let text = says(&stage, 1, &[]);
    assert!(some(&text).starts_with("- a: "), "{text}");
    assert_eq!(every(&text), "", "{text}");
}

const LOGIN: &str = "- login, trust and permissions of the agent: run `claude` once in DIR/repo.";

fn login(stage: &Stage, answer: &str) {
    write(&stage.stub.join("claude-login"), answer);
}

#[test]
fn nobody_is_logged_in() {
    let stage = scene();
    login(&stage, "no");
    let text = says(&stage, 1, &[]);
    assert_eq!(
        every(&text),
        "- nobody is logged in to Claude Code\n  Repair: run `claude` once in DIR/repo, log in there until it waits for your input, and leave it again. If you use an API key or another provider, set it up so that `claude auth status` knows it"
    );
    assert!(text.ends_with("\n1 thing would stop a goal.\n"), "{text}");
    assert!(!text.contains("; login\n"), "{text}");
}

#[test]
fn whether_somebody_is_logged_in_can_be_unclear() {
    for answer in ["unknown", "nonsense"] {
        let stage = scene();
        login(&stage, answer);
        let text = says(&stage, 0, &[]);
        assert!(text.contains(LOGIN), "{answer}: {text}");
        assert!(!text.contains("; login\n"), "{answer}: {text}");
    }
    // An older one could take the question for a request, or lose the login over it.
    let stage = scene();
    login(&stage, "no");
    write(&stage.stub.join("claude-version"), "2.1.324 (Claude Code)");
    assert!(says(&stage, 0, &[]).contains(LOGIN));
    assert_eq!(stage.count("claude-calls.log", "auth"), 0);
    write(&stage.stub.join("claude-version"), "2.1.325 (Claude Code)");
    says(&stage, 1, &[]);
}

/// It is asked once, and not in the second place too.
#[test]
fn a_question_about_the_login_without_an_answer() {
    let stage = scene();
    login(&stage, "hang");
    let other = stage.dir.join("other");
    repository(&other);
    put(
        &stage,
        &json!([goal("a", json!({})), goal("b", json!({"cwd": other}))]),
    );
    let (stub, real) = (&stage.stub, stage.agents().join("claude"));
    let wrapper = format!(
        "#!/bin/bash\nSTUB='{}' exec '{}' \"$@\"",
        stub.display(),
        real.display()
    );
    let claude = script(&stage.dir.join("bin/claude"), &wrapper).path;
    let kind = [("PEFLEET_AGENT_KIND", claude.to_str().unwrap())];
    let settings = stage.settings_for_rounds(&kind);
    let engine = Engine::new(settings);
    let probe = Probe {
        scratch: &stage.dir,
        limit: Duration::from_secs(1),
        stop: None,
    };
    let text = doctor::examine(&engine, &probe).text();
    assert!(!text.contains("nobody is logged in"), "{text}");
    assert_eq!(text.matches("- login, trust and").count(), 2, "{text}");
    assert_eq!(stage.count("claude-calls.log", "auth"), 1);
}

/// Some tools choose the version of a program by the directory.
#[test]
fn the_version_that_counts_is_the_one_in_the_place_of_the_goal() {
    let stage = scene();
    let other = stage.dir.join("other");
    repository(&other);
    write(&other.join("old"), "");
    script(
        &stage.dir.join("bin/claude"),
        "#!/bin/bash\n[ \"$1\" = --version ] || { echo \"$*\" >> \"$STUB/asked\"; exit 1; }\n[ -e old ] && echo 2.1.40 || echo 2.1.346",
    );
    put(&stage, &json!([goal("b", json!({"cwd": other}))]));
    assert!(says(&stage, 0, &[]).contains("- login, trust and"));
    assert!(!stage.stub.join("asked").exists());
}

/// `claude auth status` does not know of these, so its "no" proves nothing.
#[test]
fn a_key_that_only_the_agents_get() {
    let stage = scene();
    login(&stage, "no");
    let args = [("PEFLEET_AGENT_ARGS", "--settings mine.json")];
    assert!(says(&stage, 0, &args).contains(LOGIN));
    put(
        &stage,
        &json!([goal("a", json!({"agent_args": "--settings=mine.json"}))]),
    );
    assert!(says(&stage, 0, &[]).contains(LOGIN));
    put(&stage, &json!([]));
    says(&stage, 1, &[]);

    let settings = stage.dir.join("repo/.claude/settings.local.json");
    fs::create_dir(settings.parent().unwrap()).unwrap();
    for key in ["ANTHROPIC_FEDERATION_RULE_ID", "ANTHROPIC_API_KEY"] {
        write(&settings, &format!(r#"{{"env": {{"{key}": "x"}}}}"#));
        assert!(says(&stage, 0, &[]).contains(LOGIN), "{key}");
    }
    // In a linked worktree, those of the main checkout count too.
    let linked = stage.dir.join("linked");
    let path = linked.to_str().unwrap();
    let repo = stage.dir.join("repo");
    run_git(&repo, &["worktree", "add", "-q", "-b", "linked", path]);
    put(&stage, &json!([goal("a", json!({"cwd": linked}))]));
    assert!(says(&stage, 0, &[]).contains("- login, trust and"));
    put(&stage, &json!([]));

    write(&settings, r#"{"env": {"OTHER": "x"}}"#);
    says(&stage, 1, &[]);
}

/// Each directory is asked about by itself, because its settings can have a login.
#[test]
fn a_login_in_only_one_of_the_places() {
    let stage = scene();
    login(&stage, "no");
    let other = stage.dir.join("other");
    repository(&other);
    put(
        &stage,
        &json!([goal("a", json!({})), goal("b", json!({"cwd": other}))]),
    );
    let text = says(&stage, 1, &[]);
    assert!(text.ends_with("\n1 thing would stop a goal.\n"), "{text}");
    assert!(every(&text).starts_with("- nobody is logged in to Claude Code\n"));

    fs::create_dir(other.join(".claude")).unwrap();
    write(
        &other.join(".claude/settings.json"),
        r#"{"apiKeyHelper": "my-key"}"#,
    );
    let text = says(&stage, 1, &[]);
    assert_eq!(every(&text), "");
    assert!(
        some(&text).starts_with("- nobody is logged in to Claude Code, for goals in DIR/repo\n"),
        "{text}"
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
        some(&text).starts_with("- a: no such file in prompts: none.md ("),
        "{text}"
    );
    assert_eq!(every(&text), "");

    put(
        &stage,
        &json!([
            goal("a", json!({"backend": "zellij"})),
            goal("b", json!({}))
        ]),
    );
    let text = says(&stage, 1, &[]);
    let why = "- a: there is no terminal called zellij (use one of: herdr rex tmux orca)\n";
    assert!(some(&text).starts_with(why), "{text}");
    assert!(
        text.ends_with("\n1 thing would stop a goal.\n"),
        "said once: {text}"
    );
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
    assert!(plain.contains("; working directory; login\n"), "{plain}");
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
fn what_stops_every_goal_comes_first() {
    let stage = scene();
    let goals = json!([goal("a", json!({"base": "gone"})), goal("b", json!({}))]);
    put(&stage, &goals);
    let text = says(&stage, 1, &[("PEFLEET_AGENT_KIND", "/no/such/claude")]);
    let is_title = |line: &&str| !line.starts_with(['-', ' ']) && line.ends_with(':');
    let titles: Vec<&str> = text.lines().filter(is_title).collect();
    assert_eq!(
        titles[..2],
        ["Stops every goal:", "Stops only some goals:"],
        "{text}"
    );
    assert!(
        some(&text).starts_with("- a: there is no gone in"),
        "{text}"
    );
    assert!(text.ends_with("\n2 things would stop a goal.\n"), "{text}");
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
        "- a, b: there is no gone in DIR/repo to start from\n  Repair: set another base for the goal"
    );
    assert_eq!(every(&text), "");
    // A goal that goes on with a branch needs no base, and neither does one that has a worktree or waits for others.
    run_git(&repo, &["branch", "mine"]);
    let place = stage.dir.join("place");
    let place = place.to_str().unwrap();
    run_git(&repo, &["worktree", "add", "-q", "-b", "pefleet/b", place]);
    put(
        &stage,
        &json!([
            goal("a", json!({"base": "gone", "branch": "mine"})),
            goal("b", json!({"base": "gone", "worktree": place})),
            goal("c", json!({"after": ["a"]}))
        ]),
    );
    says(&stage, 0, &[]);
}

/// What `doctor` says about a goal, and what a launch does with it, have to agree.
#[test]
fn a_launch_agrees() {
    let quick = read(&root().join("pipelines/quick-pr.json"));
    let quick: Value = serde_json::from_str(&quick).unwrap();
    let nobody = ("user.useConfigOnly", "true");
    type Scene<'a> = (&'a str, Value, &'a [(&'a str, &'a str)], &'a str);
    let target = json!([{"name": "one", "prompt_file": "one.md"}]);
    let scenes: [Scene; 10] = [
        (
            "settled without a target",
            json!({"steps": target, "target": ""}),
            &[],
            "there was no branch to aim at",
        ),
        ("fine", json!({}), &[], ""),
        (
            "branch in use",
            json!({"branch": "main"}),
            &[],
            "the branch main is in use in DIR/repo",
        ),
        (
            "place in use",
            json!({}),
            &[],
            "something else is in the place of the worktree",
        ),
        (
            "worktree on another branch",
            json!({}),
            &[],
            "the existing worktree is on another branch",
        ),
        (
            "worktree gone",
            json!({"worktree": "/no/where", "base": "gone"}),
            &[],
            "there is no gone",
        ),
        (
            "branch gone",
            json!({"adopted": {}, "branch": "gone"}),
            &[],
            "the branch gone was taken over",
        ),
        (
            "merge by nobody",
            json!({"after": ["x", "y"]}),
            &[
                ("PEFLEET_REQUIRE_COMMIT", "0"),
                ("GIT_COMMITTER_NAME", ""),
                ("GIT_COMMITTER_EMAIL", ""),
            ],
            "git does not know who commits",
        ),
        (
            "no worktree",
            json!({"steps": quick}),
            &[("PEFLEET_WORKTREE", "0")],
            "the requests use {{branch}} and {{base}}",
        ),
        (
            "no directory",
            json!({"cwd": "/no/where"}),
            &[],
            "the working directory does not exist",
        ),
    ];
    for (name, more, settings, why) in scenes {
        let stage = scene();
        let repo = stage.dir.join("repo");
        let place = stage.dir.join("repo.worktrees/a");
        let mut done = Vec::new();
        match name {
            "settled without a target" => {
                write(
                    &stage.home().join("prompts/one.md"),
                    "Compare with {{target}}",
                );
            }
            "place in use" => write(&place.join("file"), ""),
            "worktree on another branch" => {
                let place = place.to_str().unwrap();
                run_git(&repo, &["worktree", "add", "-q", "-b", "other", place]);
            }
            "merge by nobody" => {
                for id in ["x", "y"] {
                    run_git(
                        &repo,
                        &["switch", "-q", "-c", &format!("pefleet/{id}"), "main"],
                    );
                    common::commit(&repo, id);
                    done.push(goal(id, json!({"status": "done"})));
                }
                run_git(&repo, &["switch", "-q", "main"]);
                run_git(&repo, &["config", nobody.0, nobody.1]);
            }
            _ => {}
        }
        let mut fields = json!({"cwd": repo});
        fields
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        done.push(goal("a", fields));
        put(&stage, &json!(done));
        let mut settings = settings.to_vec();
        // Whether the tools are there is not the question.
        let gh = root().join("tests/fake-gh").display().to_string();
        settings.push(("PEFLEET_GH", &gh));
        let text = says(&stage, i32::from(!why.is_empty()), &settings);
        assert!(text.contains(why), "{name}: {text}");
        if name != "merge by nobody" && !why.is_empty() {
            // Another goal could start, so this is about the one goal only.
            assert!(
                some(&text).contains(&format!("- a: {why}")),
                "{name}: {text}"
            );
            assert_eq!(every(&text), "", "{name}");
        }
        let mut tick = stage.command(executable(), "herdr");
        tick.current_dir(&repo).envs(settings).arg("tick");
        outcome(&stage, tick, "");
        let queue: Value = serde_json::from_str(&read(&stage.queue())).unwrap();
        let goals = queue["goals"].as_array().unwrap();
        let status = &goals.iter().find(|goal| goal["id"] == "a").unwrap()["status"];
        assert_eq!(status == "park", !why.is_empty(), "{name}: {queue}");
    }
}

/// It gives up what it is asking, says nothing, and leaves nothing behind.
#[test]
fn a_signal() {
    let stage = scene();
    write(&stage.stub.join("hang"), "");
    let temp = stage.dir.join("temp");
    fs::create_dir(&temp).unwrap();
    let mut command = stage.command(executable(), "herdr");
    command
        .current_dir(stage.dir.join("repo"))
        .env("TMPDIR", &temp)
        .arg("doctor");
    let child = Started(command.stdout(Stdio::piped()).spawn().unwrap());
    let asked = || {
        stage
            .calls("calls.log")
            .iter()
            .any(|call| call == "workspace list")
    };
    let started = Instant::now();
    while !asked() {
        assert!(started.elapsed() < Duration::from_secs(20));
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(files_in(&temp).len(), 1, "its own directory");
    // SAFETY: it only sends a signal, to a child that has not been waited for.
    unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
    let found = child.output();
    assert_eq!(found.status.code(), Some(128 + libc::SIGTERM));
    assert_eq!(String::from_utf8_lossy(&found.stdout), "");
    assert_eq!(files_in(&temp), [""; 0]);
}

#[test]
fn what_the_github_cli_answers() {
    let stage = scene();
    let check = json!([{"name": "one", "prompt": "x", "checks": ["github/pr"]}]);
    put(&stage, &json!([goal("a", json!({"steps": check}))]));
    let gh = root().join("tests/fake-gh").display().to_string();
    write(&stage.stub.join("gh-down"), "");
    let text = says(&stage, 0, &[("PEFLEET_GH", &gh)]);
    assert!(
        text.contains("- whether gh is logged in, because GitHub did not answer."),
        "{text}"
    );
    // The text of the real one for a login that has expired, and an old one that does not know the flag
    let answer = "github.com\n  X Failed to log in to github.com account me\n  - To forget about this account, run: gh auth logout";
    let expired = script(
        &stage.dir.join("bin/gh"),
        &format!(
            "#!/bin/bash\n[ $# -lt 3 ] || {{ echo 'unknown flag: --active'; exit 1; }}\necho '{answer}'; exit 1"
        ),
    );
    let expired = expired.path.to_string_lossy().into_owned();
    let text = says(&stage, 1, &[("PEFLEET_GH", &expired)]);
    assert!(some(&text).starts_with("- a: gh is not ready: Failed to log in to github.com account me (needed by github/pr)\n"), "{text}");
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
    // A rule for all requests hits the first goal, whichever that is.
    let rule = stage.home().join("rules/all.md");
    write(&rule, "Compare with {{target}}");
    assert!(every(&says(&stage, 1, &[])).contains(why));
    fs::remove_file(rule).unwrap();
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

    // Only a pipeline of one's own, with which no goal has been added. What it needs is there, so jq is not mentioned
    let reads = stage.home().join("extensions/reads");
    write(&reads, "");
    script(&reads, "#!/bin/bash\n# pefleet-needs: jq\n");
    let check = json!([{"name": "one", "prompt": "x", "checks": [{"run": "github/pr"}, "reads"]}]);
    write(
        &stage.home().join("pipelines/mine.json"),
        &check.to_string(),
    );
    let text = says(&stage, 0, &gh);
    assert!(
        later(&text).contains("(needed by github/pr in your pipelines: mine)"),
        "{text}"
    );
    assert!(!text.contains("jq"), "{text}");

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
        "- a, b: gh is not ready: You are not logged into any GitHub hosts. To log in, run: gh auth login (needed by github/ci, github/pr)\n  Repair: see what `gh auth status` says. To log in: gh auth login"
    );
    fs::remove_file(logged_out).unwrap();
    let text = says(&stage, 0, &gh);
    assert!(text.contains("; gh 2.80.0; jq; login\n"), "{text}");

    // An extension of one's own, with a program that nobody has
    let mine = stage.home().join("extensions/mine");
    let needs = "#!/bin/bash\n# pefleet-needs: no-such-tool pefleet>=999.1 pefleet>=0.1\n";
    write(&mine, needs);
    let check = json!([{"name": "one", "prompt": "x", "checks": ["mine"]}]);
    put(&stage, &json!([goal("a", json!({"steps": check}))]));
    let text = says(&stage, 1, &gh);
    let ours = env!("CARGO_PKG_VERSION");
    let chmod = "- a: not executable: mine\n  Repair: chmod +x DIR/home/extensions/mine\n";
    let expected = format!(
        "{chmod}- a: no-such-tool is not in the PATH (needed by mine)\n  Repair: install no-such-tool\n- a: pefleet 999.1 or later is needed, and this is {ours} (needed by mine)\n  Repair: update pefleet, and restart the daemon"
    );
    assert_eq!(some(&text), expected);
    assert!(
        text.contains(&format!("; pefleet {ours}; login\n")),
        "{text}"
    );
    script(&mine, needs);
    assert!(!says(&stage, 1, &gh).contains("executable"));
}

#[test]
fn a_follower_that_may_open_gates_has_to_be_there() {
    let stage = scene();
    let follower = |name: &'static str, approves: &'static str| {
        says(
            &stage,
            0,
            &[
                ("PEFLEET_FOLLOW", name),
                ("PEFLEET_FOLLOW_APPROVES", approves),
            ],
        )
    };
    let text = follower("", "1");
    let why = "PEFLEET_FOLLOW_APPROVES is on, but PEFLEET_FOLLOW is empty";
    assert!(later(&text).contains(why), "{text}");
    assert!(!follower("", "0").contains("FOLLOW"));
    assert!(!follower("follow/github", "1").contains(why));
}

#[test]
fn the_checker_of_cards() {
    let stage = scene();
    let checker = |name: &'static str| says(&stage, 0, &[("PEFLEET_CARD_CHECK", name)]);
    assert!(!checker("").contains("CARD_CHECK"));
    let text = checker("card/none");
    let why = "PEFLEET_CARD_CHECK is card/none, but there is no such extension";
    assert!(later(&text).contains(why), "{text}");
    write(&stage.home().join("extensions/mine"), "");
    script(
        &stage.home().join("extensions/mine"),
        "#!/bin/bash\n# pefleet-needs: no-such-tool\n",
    );
    let text = checker("mine");
    let why = "no-such-tool is not in the PATH (needed by mine)";
    assert!(later(&text).contains(why), "{text}");
}

#[test]
fn the_review_tool() {
    let stage = scene();
    let tool = |name: &'static str| says(&stage, 0, &[("PEFLEET_REVIEW_TOOL", name)]);
    assert!(!tool("").contains("REVIEW_TOOL"));
    let needed = |name: &'static str| {
        let settings = [("PEFLEET_REVIEW_TOOL", name), ("PEFLEET_NEEDS_REVIEW", "1")];
        says(&stage, 0, &settings)
    };
    let why = "PEFLEET_NEEDS_REVIEW is on, but PEFLEET_REVIEW_TOOL is empty";
    assert!(later(&needed("")).contains(why));
    assert!(!needed("review/none").contains(why));
    let text = tool("review/none");
    let why = "PEFLEET_REVIEW_TOOL is review/none, but there is no such extension";
    assert!(later(&text).contains(why), "{text}");
    write(&stage.home().join("extensions/mine"), "");
    script(
        &stage.home().join("extensions/mine"),
        "#!/bin/bash\n# pefleet-needs: no-such-tool\n",
    );
    let text = tool("mine");
    let why = "no-such-tool is not in the PATH (needed by mine)";
    assert!(later(&text).contains(why), "{text}");
}

/// No goal that is here needs it, so it is only worth knowing.
#[test]
fn the_tracker_for_issues() {
    let stage = scene();
    let tracker = |name: &'static str, people: &'static str| {
        says(
            &stage,
            0,
            &[
                ("PEFLEET_TRACKER", name),
                ("PEFLEET_TRACKER_PEOPLE", people),
            ],
        )
    };
    assert!(!tracker("", "").contains("TRACKER"));
    let text = tracker("no/where", "x:1");
    assert!(
        later(&text).contains("PEFLEET_TRACKER is no/where, but there is no such extension"),
        "{text}"
    );
    write(&stage.home().join("extensions/mine"), "");
    script(
        &stage.home().join("extensions/mine"),
        "#!/bin/bash\n# pefleet-needs: no-such-tool\n",
    );
    let text = tracker("mine", "");
    assert!(
        later(&text).contains("no-such-tool is not in the PATH (needed by mine)"),
        "{text}"
    );
    assert!(
        later(&text).contains("PEFLEET_TRACKER_PEOPLE is empty"),
        "{text}"
    );
    assert!(!tracker("mine", "x:1").contains("PEFLEET_TRACKER_PEOPLE"));
    let broken = json!({"goals": [], "taken": {"x:1": {"goals": "a"}}});
    write(&stage.queue(), &broken.to_string());
    let text = tracker("", "");
    assert!(
        later(&text).contains("taken: goals: not an array"),
        "{text}"
    );
}

/// It is there from the start, so without a tracker nobody should hear of it.
#[test]
fn the_check_of_issues() {
    let stage = scene();
    write(&stage.home().join("extensions/mine"), "");
    script(&stage.home().join("extensions/mine"), "#!/bin/bash\n");
    let check = |tracker: &'static str, name: &'static str| {
        let people = ("PEFLEET_TRACKER_PEOPLE", "x:1");
        let set = [
            ("PEFLEET_TRACKER", tracker),
            people,
            ("PEFLEET_ISSUE_CHECK", name),
        ];
        says(&stage, 0, &set)
    };
    let why = "PEFLEET_ISSUE_CHECK is no/where, but there is no such extension";
    let text = check("mine", "no/where");
    assert!(later(&text).contains(why), "{text}");
    assert!(!check("", "no/where").contains("ISSUE_CHECK"));
    for name in ["0", "", "mine"] {
        let text = check("mine", name);
        assert!(!text.contains("ISSUE_CHECK"), "{name}: {text}");
    }
}

#[test]
fn a_focus_that_cannot_be_read_stops_nothing() {
    let stage = scene();
    let broken = json!({"goals": [], "focus": ["inbox", "inbox"]});
    write(&stage.queue(), &broken.to_string());
    let text = says(&stage, 0, &[]);
    let later = later(&text);
    assert!(later.contains("focus: inbox is named twice"), "{text}");
    assert!(later.contains("pefleet focus --off"), "{text}");
}

#[test]
fn the_shipped_extensions_say_what_they_are_and_need() {
    say_what_they_are_and_need("extensions");
}

/// Whoever copies one gets this too.
#[test]
fn the_examples_of_extensions_say_what_they_are_and_need() {
    say_what_they_are_and_need("examples/extensions");
}

#[track_caller]
fn say_what_they_are_and_need(dir: &str) {
    let mut seen = 0;
    let kinds = fs::read_dir(root().join(dir)).unwrap().flatten();
    // Beside them is a list of settings, and perhaps the .DS_Store of Finder.
    for kind in kinds.filter(|kind| kind.path().is_dir()) {
        for file in fs::read_dir(kind.path()).unwrap().flatten() {
            let about = file.metadata().unwrap();
            if !about.is_file() || about.permissions().mode() & 0o111 == 0 {
                // An example is there to be used, and nothing else is beside them but the .DS_Store of Finder.
                let is_hidden = file.file_name().as_encoded_bytes().starts_with(b".");
                let path = file.path();
                assert!(dir == "extensions" || is_hidden, "{}", path.display());
                continue;
            }
            seen += 1;
            let text = fs::read_to_string(file.path()).unwrap();
            let first = text.lines().nth(1).unwrap();
            let kinds = [
                "# Check: ",
                "# Watcher: ",
                "# A condition for a gate: ",
                "# Tracker: ",
                "# Check of an issue: ",
                "# Follower: ",
                "# For a person: ",
                "# Helper: ",
                "# Review tool: ",
            ];
            // What is in changes/ only helps conditions.
            let says_kind = kinds.iter().any(|kind| first.starts_with(kind));
            assert!(says_kind || kind.file_name() == "changes", "{first}");
            // For one that is written in Rust, a test in crates/pefleet-extensions compares what it says with the program.
            if text.contains("/extensions/start\"") {
                continue;
            }
            let code = text
                .lines()
                .filter(|line| !line.trim_start().starts_with('#'));
            let code: String = code.map(|line| format!("{line}\n")).collect();
            // What a helper needs, the program that calls it needs too.
            let used = [
                ("crit", &["crit --"][..]),
                ("jq", &["jq "]),
                ("gh", &["PEFLEET_GH", "github/open-comments"]),
            ];
            let used = used
                .iter()
                .filter(|(_, signs)| signs.iter().any(|sign| code.contains(sign)));
            let used: Vec<&str> = used.map(|(name, _)| *name).collect();
            let mut needs = files::needs(&file.path());
            needs.retain(|word| !word.starts_with("pefleet>="));
            assert_eq!(needs, used, "{}", file.path().display());
        }
    }
    assert!(seen > 0, "there is nothing in {dir}");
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

/// With a PATH that has neither `osascript` nor `notify-send`, as on a server. Nothing else is there either, but that
/// is for the other sections.
#[test]
fn notifications_without_a_program_for_them() {
    let stage = scene();
    let bin = stage.dir.join("bin");
    let told = |backend: &str, own: &str| {
        let mut command = stage.command(executable(), backend);
        command.env("PATH", &bin).env("PEFLEET_NOTIFY", own);
        command.current_dir(stage.dir.join("repo")).arg("doctor");
        let text = outcome(&stage, command, "").out;
        assert!(text.contains("\nState: "), "{text}");
        let lines = later(&text).lines();
        let about: Vec<_> = lines
            .skip_while(|line| !line.contains("Nobody would be told"))
            .take(2)
            .map(String::from)
            .collect();
        about.join("\n")
    };
    let missing = "- notify-send is not in the PATH. Nobody would be told when a goal waits for a person\n  Repair: install notify-send if this machine has a desktop, or set PEFLEET_NOTIFY to a program that reaches you";
    assert_eq!(told("tmux", ""), missing);
    assert_eq!(told("rex", ""), missing);
    assert_eq!(told("herdr", ""), "", "it shows them itself");
    let own = script(&bin.join("own"), "#!/bin/bash");
    assert_eq!(told("tmux", own.path.to_str().unwrap()), "");
    script(&bin.join("notify-send"), "#!/bin/bash");
    assert_eq!(told("tmux", ""), "");
}

/// Notifications go to the terminal of the setting, also if no goal runs there.
#[test]
fn a_missing_terminal_that_is_only_there_for_notifications() {
    let stage = scene();
    let more = [("PEFLEET_NOTIFY", ""), ("PEFLEET_HERDR", "no-such-herdr")];
    let nobody = "no-such-herdr is not in the PATH. Nobody would be told";
    let text = says(&stage, 1, &more);
    assert!(every(&text).contains("no-such-herdr"), "{text}");
    assert!(!text.contains(nobody), "it is said already: {text}");
    put(&stage, &json!([goal("a", json!({"backend": "rex"}))]));
    let text = says(&stage, 0, &more);
    assert!(later(&text).contains(nobody), "{text}");
}

#[test]
fn init_names_it() {
    let stage = Stage::outside();
    let out = run(&stage, "herdr", &["init"], "").out;
    assert!(
        out.ends_with(": PEFLEET_HOME=DIR/home pefleet doctor\n"),
        "{out}"
    );
}

// --- Mistakes of the first setup -----------------------------------------------------

/// A scene with these commands, which leave a mark when they run
fn with_commands(names: &[&str]) -> Stage {
    let stage = scene();
    for name in names {
        let text = "#!/bin/bash\necho \"${0##*/} $*\" >> \"$STUB/ran\"\n";
        script(&stage.dir.join("bin").join(name), text);
    }
    stage
}

#[test]
fn a_setting_without_quotes_runs_a_command() {
    let stage = with_commands(&["npm", "ci"]);
    let conf = stage.home().join("pefleet.conf");
    for (text, line, written, command) in [
        ("# mine\nPEFLEET_WORKTREE_SETUP=npm ci\n", 2, "npm ci", "ci"),
        ("PEFLEET_WORKTREE_SETUP= npm ci # all", 1, " npm ci", "npm"),
    ] {
        write(&conf, text);
        let why = format!(
            "line {line} of pefleet.conf does not set PEFLEET_WORKTREE_SETUP, so it has no effect: PEFLEET_WORKTREE_SETUP={written}. For bash, the value ends at the first space, and what follows is a command, which runs each time you call pefleet"
        );
        let repair = format!(
            "put the whole value into quotes: PEFLEET_WORKTREE_SETUP='npm ci'. If you do want to run {command}, write env before PEFLEET_WORKTREE_SETUP"
        );
        let check = pefleet(&stage, "check", "herdr", &[]);
        assert_eq!(check.code, Some(0), "{}", check.err);
        let expected = format!("OK: DIR/home\n{why}. Repair: {repair}\n");
        assert_eq!(check.out, expected);
        let doctor = says(&stage, 0, &[]);
        assert_eq!(later(&doctor), format!("- {why}\n  Repair: {repair}"));
        assert!(doctor.contains("\nFine: queue (0 goals); "));
        // What the environment says is not from the file.
        let given = [("PEFLEET_WORKTREE_SETUP", "make")];
        assert_eq!(pefleet(&stage, "check", "herdr", &given).out, expected);
    }
}

#[test]
fn a_setting_that_has_its_value_is_no_mistake() {
    let stage = with_commands(&["npm", "ci"]);
    let conf = stage.home().join("pefleet.conf");
    for text in [
        "PEFLEET_WORKTREE_SETUP='npm ci'\n",
        "PEFLEET_WORKTREE_SETUP=npm ci\nPEFLEET_WORKTREE_SETUP='npm ci'\n",
        "env PEFLEET_WORKTREE_SETUP=npm ci\n",
        // Not a setting of pefleet
        "PEFLEET_TOKEN=secret ci\n",
    ] {
        write(&conf, text);
        let check = pefleet(&stage, "check", "herdr", &[]);
        let said = (check.code, &*check.out, &*check.err);
        assert_eq!(said, (Some(0), "OK: DIR/home\n", ""), "{text}");
    }
    let doctor = says(&stage, 0, &[]);
    assert!(doctor.contains("\nFine: settings and queue (0 goals); "));
}

#[test]
fn a_key_in_the_queue_that_nobody_knows_is_only_a_hint() {
    let stage = scene();
    let steps = json!([{"name": "one", "prompt": "x", "chekcs": ["x"], "why": "x"}]);
    let done = json!({"steps": steps, "status": "done"});
    put(
        &stage,
        &json!([goal("a", json!({"steps": steps})), goal("b", done)]),
    );
    let why = "a: step one: unknown key \"chekcs\"; step one: unknown key \"why\". pefleet ignores such a key. It is misspelled, or needs a newer pefleet";
    let repair = "if it is misspelled, stop the daemon, correct it in DIR/home/queue.json, and start the daemon again. If it needs a newer pefleet, update. A key of your own can stay";
    let check = pefleet(&stage, "check", "herdr", &[]);
    let expected = format!("OK: DIR/home\n{why}. Repair: {repair}\n");
    assert_eq!((check.code, check.out), (Some(0), expected));
    let doctor = says(&stage, 0, &[]);
    assert_eq!(later(&doctor), format!("- {why}\n  Repair: {repair}"));
}

/// A newer pefleet can read it, and an edit could damage it.
#[test]
fn a_queue_of_a_newer_pefleet_is_not_to_be_edited() {
    let stage = scene();
    write(&stage.queue(), r#"{"version": 2, "goals": []}"#);
    let doctor = says(&stage, 1, &[]);
    let expected = "- cannot read queue.json: version 2 is of a newer pefleet, and this one knows only 1\n  Repair: update pefleet, and leave the queue as it is";
    assert!(every(&doctor).contains(expected), "{doctor}");
}

/// Looking for the mistake must not run the file once more.
#[test]
fn the_file_runs_once() {
    let stage = with_commands(&["ci"]);
    let text = "PEFLEET_WORKTREE_SETUP=npm ci\n";
    write(&stage.home().join("pefleet.conf"), text);
    for (n, command) in ["check", "doctor"].iter().enumerate() {
        pefleet(&stage, command, "herdr", &[]);
        assert_eq!(stage.calls("ran").len(), n + 1, "{command}");
    }
}

#[test]
fn a_state_that_git_does_not_ignore() {
    let stage = scene();
    let repo = stage.dir.join("repo");
    let says_it = |home: &str, command: &str| {
        let home = repo.join(home).to_string_lossy().into_owned();
        pefleet(&stage, command, "herdr", &[("PEFLEET_HOME", &home)]).out
    };
    let why = |home: &str| {
        format!(
            "git does not ignore DIR/repo/{home}, so a person or a worker can commit what is in it by accident, such as the queue, notes and logs, and these can contain private things"
        )
    };
    let repair = "add this line to DIR/repo/.gitignore: ";

    // `doctor` says it also before there is a directory.
    let expected = format!("- {}\n  Repair: {repair}.pefleet/", why(".pefleet"));
    assert_eq!(later(&says_it(".pefleet", "doctor")), expected);
    let expected = format!("\n{}. Repair: {repair}.pefleet/\n", why(".pefleet"));
    let out = says_it(".pefleet", "init");
    assert!(out.contains(&expected), "{out}");
    let expected = format!("\n{}. Repair: {repair}/sub/a\\[b/\n", why("sub/a[b"));
    let out = says_it("sub/a[b", "init");
    assert!(out.contains(&expected), "{out}");

    let is_said = || says_it(".pefleet", "doctor").contains("git does not ignore");
    assert!(is_said());
    for (file, text) in [
        (".gitignore", ".pefleet/\n"),
        (".gitignore", "/.pefleet/*\n!/.pefleet/rules/\n"),
        (".git/info/exclude", ".pefleet/\n"),
    ] {
        write(&repo.join(file), text);
        assert!(!is_said(), "{file}: {text}");
        fs::remove_file(repo.join(file)).unwrap();
    }
    // Some rules are committed on purpose. git has to go on showing new ones.
    write(&repo.join(".pefleet/rules/all.md"), "Be kind.\n");
    run_git(&repo, &["add", ".pefleet/rules"]);
    let text = says_it(".pefleet", "doctor");
    let expected = format!(
        "{repair}.pefleet/*\nAfter it, add a line for each file or directory in there that you commit, such as: !.pefleet/rules/"
    );
    assert!(text.contains(&expected), "{text}");
    write(&repo.join(".gitignore"), "queue.json\n*.log\n");
    assert!(!is_said());
    // So is a queue that somebody has added themselves.
    write(&repo.join(".gitignore"), "*.log\n");
    assert!(is_said());
    run_git(&repo, &["add", ".pefleet/queue.json"]);
    assert!(!is_said());

    // git looks neither behind a link nor into another repository.
    fs::create_dir(repo.join("real")).unwrap();
    std::os::unix::fs::symlink("real", repo.join("link")).unwrap();
    let text = says_it("link", "doctor");
    assert!(text.contains(&format!("{repair}/real/\n")), "{text}");
    run_git(&repo.join("real"), &["init", "-q"]);
    assert!(!says_it("link", "doctor").contains("git does not ignore"));
}

/// A goal can be in a repository on another disk.
#[test]
fn a_repository_that_does_not_answer() {
    let stage = scene();
    let other = stage.dir.join("other");
    repository(&other);
    for worktrees in ["1", "0"] {
        let step = json!([{"name": "one", "prompt_file": "land.md"}]);
        let more = json!({"cwd": other, "steps": step, "branch": "x", "base_commit": "x"});
        put(&stage, &json!([goal("b", more)]));
        let settings = [
            ("PEFLEET_AGENT_KIND", "/no/such/claude"),
            ("PEFLEET_WORKTREE", worktrees),
        ];
        let engine = Engine::new(stage.settings_for_rounds(&settings));
        let scratch = stage.dir.join(format!("scratch{worktrees}"));
        fs::create_dir(&scratch).unwrap();
        let silence = Silence::new(&other);
        let probe = Probe {
            scratch: &scratch,
            limit: Duration::from_secs(1),
            stop: None,
        };
        let text = doctor::examine(&engine, &probe).text();
        silence.end();
        run_git(&other, &["config", "--unset", "include.path"]);
        let why = format!("- git did not answer within 1s in {}\n", other.display());
        assert!(text.contains(&why), "{text}");
        assert_eq!(some(&text), "", "{text}");
    }
}

#[test]
fn the_repository_of_the_queue_does_not_answer() {
    let stage = Stage::outside();
    repository(&stage.dir);
    put(&stage, &json!([]));
    let settings = [
        ("PEFLEET_AGENT_KIND", "/no/such/claude"),
        ("PEFLEET_WORKTREE", "1"),
    ];
    let mut engine = Engine::new(stage.settings_for_rounds(&settings));
    engine.settings.git_limit = Duration::from_secs(1);
    let silence = Silence::new(&stage.dir);
    let probe = Probe {
        scratch: &stage.home(),
        limit: Duration::from_secs(1),
        stop: None,
    };
    let text = doctor::examine(&engine, &probe).text();
    silence.end();
    assert!(
        text.contains("- git did not answer within 1s in "),
        "{text}"
    );
}

/// A pipeline of one's own on top of a shipped one: doctor shows how it is put together, the programs that the steps
/// of the base need, and says when it no longer fits. That stops no goal in the queue, which has its own copy.
#[test]
fn a_pipeline_on_top_of_a_shipped_one() {
    let stage = scene();
    let gh = root().join("tests/fake-gh").display().to_string();
    let gh = [("PEFLEET_GH", &*gh)];
    write(&stage.stub.join("gh-logged-out"), "");
    let mine = stage.home().join("pipelines/mine.json");
    let difference = json!({"base": "quick-pr", "change": {"impl": {"timeout_min": 240}},
        "insert": [{"after": "impl", "step": {"name": "deny", "prompt": "Run cargo deny."}}]});
    write(&mine, &difference.to_string());
    let text = says(&stage, 0, &gh);
    let shown = "mine is pipelines/mine.json, yours, on top of pipelines/quick-pr.json of pefleet:
  impl          pefleet's, with yours: timeout_min 240
  deny          yours, after impl
  pr            pefleet's
  await-review  pefleet's
";
    assert!(text.contains(shown), "{text}");
    // These come from the base.
    assert!(
        later(&text)
            .contains("(needed by github/ci, github/conflicts, github/pr in your pipelines: mine)"),
        "{text}"
    );

    let difference = json!({"base": "quick-pr", "change": {"verify": {"timeout_min": 240}}});
    write(&mine, &difference.to_string());
    let text = says(&stage, 0, &gh);
    let repair = "- pipelines/mine.json, yours: pefleet's quick-pr has no step verify (it has: impl, pr, await-review)\n  Repair: change DIR/home/pipelines/mine.json, or write out all of its steps there in place of the base";
    assert!(later(&text).contains(repair), "{text}");
}
