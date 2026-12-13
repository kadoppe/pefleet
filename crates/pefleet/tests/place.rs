//! Which queue is used, and what paths start from.

mod common;

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use common::{Start, git_env, read, repository, run_git, script, write};
use pefleet::settings::{Loaded, Stop};

const STEPS: &str = r#"[{"name": "one", "prompt": "x"}]"#;
const EMPTY: &str = r#"{"version": 1, "goals": []}"#;

/// A repository `repo` with a linked worktree `linked`
fn scene() -> Start {
    let start = Start::new(&[]);
    repository(&start.dir.join("repo"));
    link(&start, "repo", "linked");
    start
}

fn link(start: &Start, repo: &str, linked: &str) {
    let add = ["worktree", "add", "-q", "--detach", &format!("../{linked}")];
    run_git(&start.dir.join(repo), &add);
}

fn queue(state: &Path) {
    write(&state.join("queue.json"), EMPTY);
}

fn at(start: &mut Start, dir: &str) -> Loaded {
    start.given.dir = start.dir.join(dir);
    start.load()
}

fn refused(start: &mut Start, dir: &str) -> String {
    start.given.dir = start.dir.join(dir);
    match start.stop() {
        Stop::Failure(why) => why,
        stop => panic!("{stop:?}"),
    }
}

/// The directory in which pefleet works, and the one with the state, for someone in `dir`
fn found(start: &mut Start, dir: &str) -> (PathBuf, PathBuf) {
    let settings = at(start, dir).settings;
    (settings.cwd, settings.home)
}

fn set_home(start: &Start, repo: &str, value: &str) {
    run_git(&start.dir.join(repo), &["config", "pefleet.home", value]);
}

#[test]
fn it_is_the_same_place_from_everywhere_in_a_repository() {
    let mut start = scene();
    let repo = start.dir.join("repo");
    let expected = (repo.clone(), repo.join(".pefleet"));
    for dir in ["repo", "repo/sub", "repo/.git", "linked", "linked/sub"] {
        assert_eq!(found(&mut start, dir), expected, "{dir}");
    }
    assert_eq!(start.load().settings.command("rm a"), "pefleet rm a");
    // In a hook, git says which repository it is about.
    repository(&start.dir.join("other"));
    let git_dir = start.dir.join("other/.git");
    let environment = &mut start.given.environment;
    environment.insert("GIT_DIR".into(), git_dir.into());
    assert_eq!(found(&mut start, "repo/sub"), expected);
}

#[test]
fn outside_of_a_repository_it_is_the_current_directory() {
    let mut start = scene();
    queue(&start.dir.join("repo/.pefleet"));
    let outside = |dir: PathBuf| (dir.clone(), dir.join(".pefleet"));
    let top = start.dir.to_path_buf();
    assert_eq!(found(&mut start, ""), outside(top.join("")));
    // Tests rely on this: nothing above their directory is found.
    let ceiling = start.dir.join("repo");
    let environment = &mut start.given.environment;
    environment.insert("GIT_CEILING_DIRECTORIES".into(), ceiling.into());
    let sub = top.join("repo/sub");
    assert_eq!(found(&mut start, "repo/sub"), outside(sub));
    assert!(git_env().iter().any(|(name, value)| {
        let above = top.parent().map(Into::into);
        name == "GIT_CEILING_DIRECTORIES" && *value == above
    }));
}

#[test]
fn the_shells_name_for_the_main_checkout_stays() {
    let mut start = scene();
    symlink("repo", start.dir.join("link")).unwrap();
    for dir in ["link", "link/sub"] {
        let name = start.dir.join(dir);
        start.given.environment.insert("PWD".into(), name.into());
        let expected = start.dir.join("link");
        let expected = (expected.clone(), expected.join(".pefleet"));
        let real = dir.replace("link", "repo");
        assert_eq!(found(&mut start, &real), expected, "{dir}");
    }
}

/// A link into the middle of a repository, where the name of the shell says nothing about the top
#[test]
fn a_link_to_a_subdirectory_hides_nothing() {
    let mut start = scene();
    let top = start.dir.to_path_buf();
    symlink("linked/sub", top.join("link")).unwrap();
    let name = top.join("link");
    start.given.environment.insert("PWD".into(), name.into());
    let settings = at(&mut start, "linked/sub").settings;
    assert_eq!(settings.goal_dir("."), Ok(top.join("repo/sub")));
    queue(&top.join("linked/sub/.pefleet"));
    assert!(refused(&mut start, "linked/sub").contains("there is one in"));
}

#[test]
fn the_file_with_settings_runs_in_the_main_checkout() {
    let mut start = scene();
    let repo = start.dir.join("repo");
    write(
        &repo.join(".pefleet/pefleet.conf"),
        "PEFLEET_MINE=\"$PWD $(pwd -P)\"\n",
    );
    let sub = start.dir.join("linked/sub");
    start.given.environment.insert("PWD".into(), sub.into());
    let loaded = at(&mut start, "linked/sub");
    let mine = format!("{0} {0}", repo.display());
    assert_eq!(loaded.settings.values()["PEFLEET_MINE"], *mine);
    // For the programs that pefleet calls
    assert_eq!(loaded.environment, [("PWD".into(), Some(repo.into()))]);
}

#[test]
fn submodules_have_a_place_of_their_own() {
    let mut start = scene();
    let source = start.dir.join("other");
    repository(&source);
    let source = source.to_string_lossy();
    let allow = "protocol.file.allow=always";
    let add = [
        "-c",
        allow,
        "submodule",
        "--quiet",
        "add",
        &source,
        "module",
    ];
    run_git(&start.dir.join("repo"), &add);
    link(&start, "repo/module", "../of-module");
    let module = start.dir.join("repo/module");
    for dir in ["repo/module/sub", "of-module"] {
        assert_eq!(
            found(&mut start, dir),
            (module.clone(), module.join(".pefleet")),
            "{dir}"
        );
    }
}

#[test]
fn without_a_main_checkout_the_place_has_to_be_named() {
    let mut start = scene();
    let top = start.dir.to_path_buf();
    run_git(&top, &["clone", "-q", "--bare", "repo", "bare"]);
    link(&start, "bare", "of-bare");
    run_git(
        &top,
        &[
            "init",
            "-q",
            "-b",
            "main",
            "--separate-git-dir=git",
            "apart",
        ],
    );
    common::commit(&top.join("apart"), "x");
    link(&start, "apart", "of-apart");
    // git knows this one, but only from inside.
    let apart = top.join("apart");
    assert_eq!(
        found(&mut start, "apart"),
        (apart.clone(), apart.join(".pefleet"))
    );

    for (repo, dir) in [("bare", "of-bare"), ("apart", "of-apart")] {
        let why = refused(&mut start, dir);
        assert!(
            why.ends_with("git config pefleet.home /absolute/path"),
            "{why}"
        );
        // A copy for a worker looks like this too, so it is not used.
        queue(&top.join(dir).join(".pefleet"));
        let why = refused(&mut start, dir);
        let example = format!("pefleet.home {}/.pefleet", top.join(dir).display());
        assert!(why.ends_with(&example), "{why}");

        set_home(&start, repo, "state");
        let why = refused(&mut start, dir);
        assert!(why.contains("has to be an absolute path: state"), "{why}");
        let state = top.join("state");
        set_home(&start, repo, &state.to_string_lossy());
        // The setting is right, so nothing may suggest to replace it.
        let why = refused(&mut start, dir);
        assert!(why.contains("To use that one: PEFLEET_HOME="), "{why}");
        queue(&state);
        assert_eq!(found(&mut start, dir), (top.join(dir), state));
        run_git(&top.join(repo), &["config", "--unset", "pefleet.home"]);
        fs::remove_dir_all(top.join("state")).unwrap();
    }
}

#[test]
fn a_place_can_be_set_for_the_repository() {
    let mut start = scene();
    let top = start.dir.to_path_buf();
    let repo = top.join("repo");
    // Set from a linked worktree, it is for all of them.
    set_home(&start, "linked", "../x y");
    for dir in ["repo/sub", "linked"] {
        assert_eq!(found(&mut start, dir), (repo.clone(), top.join("x y")));
    }
    set_home(&start, "repo", "~/state");
    let state = PathBuf::from("/somebody/state");
    assert_eq!(found(&mut start, "repo"), (repo.clone(), state));
    set_home(&start, "repo", "");
    assert_eq!(found(&mut start, "repo").1, repo.join(".pefleet"));
    write(&repo.join(".git/config"), "[pefleet]\nhome\n");
    let why = refused(&mut start, "repo");
    assert!(why.contains("missing value for 'pefleet.home'"), "{why}");
}

#[test]
fn a_setting_that_cannot_be_read_is_not_an_unset_one() {
    let mut start = scene();
    let dir = start.dir.to_path_buf();
    let path = start.given.environment[OsStr::new("PATH")].clone();
    let mut first = OsString::from(dir.join("bin:"));
    first.push(&path);
    start.given.environment.insert("PATH".into(), first);
    fs::create_dir(dir.join("bin")).unwrap();
    let path = path.to_string_lossy();
    let git = |what: &str| {
        let text = format!(
            "#!/bin/sh\ncase \"$*\" in *pefleet.home*) {what} ;; esac\nPATH='{path}' exec git \"$@\""
        );
        script(&dir.join("bin/git"), &text);
    };
    git("kill -9 $$");
    assert!(refused(&mut start, "repo").contains("cannot read git config"));
    git("echo a warning >&2");
    assert_eq!(found(&mut start, "repo").0, dir.join("repo"));
}

/// `pefleet.conf` is a script, so nothing that comes with a clone or a pull can say where it is.
#[test]
fn only_the_own_configuration_of_the_repository_counts() {
    let mut start = scene();
    let repo = start.dir.join("repo");
    let elsewhere = "[pefleet]\n\thome = elsewhere\n";
    write(&repo.join("tracked"), elsewhere);
    run_git(&repo, &["config", "include.path", "../tracked"]);
    let global = start.dir.join("global");
    write(&global, elsewhere);
    let environment = &mut start.given.environment;
    environment.insert("GIT_CONFIG_GLOBAL".into(), global.into());
    assert_eq!(found(&mut start, "repo").1, repo.join(".pefleet"));

    // A directory of the clone that looks like the one of git
    run_git(&repo, &["clone", "-q", "--bare", ".", "planted"]);
    let config = "[core]\n\tbare = false\n\tworktree = ..\n[pefleet]\n\thome = tools\n";
    write(&repo.join("planted/config"), config);
    let why = refused(&mut start, "repo/planted");
    assert!(why.contains("cannot use bare repository"), "{why}");
}

#[test]
fn a_given_home_wins_and_needs_no_git() {
    let mut start = scene();
    let dir = start.dir.to_path_buf();
    fs::create_dir(dir.join("bin")).unwrap();
    let text = format!("#!/bin/sh\ntouch '{}/called'", dir.display());
    script(&dir.join("bin/git"), &text);
    let path = format!("{}:/usr/bin:/bin", dir.join("bin").display());
    let environment = &mut start.given.environment;
    environment.insert("PATH".into(), path.into());
    environment.insert("PEFLEET_HOME".into(), "a 'b'".into());
    queue(&dir.join("linked/.pefleet"));
    let loaded = at(&mut start, "linked/sub");
    let sub = dir.join("linked/sub");
    let settings = &loaded.settings;
    assert_eq!((&settings.cwd, &settings.home), (&sub, &sub.join("a 'b'")));
    assert_eq!(loaded.note, None);
    assert!(!dir.join("called").exists());
    let command = format!(r"PEFLEET_HOME='{}/a '\''b'\''' pefleet stop", sub.display());
    assert_eq!(settings.command("stop"), command);
    start.given.environment.remove(OsStr::new("PEFLEET_HOME"));
    start.stop();
    assert!(dir.join("called").exists());
}

/// The session that looks after the queue has the name of the project, wherever it is started.
#[test]
fn the_project_has_the_name_of_its_directory() {
    let mut start = scene();
    let top = start.dir.to_path_buf();
    symlink("repo", top.join("link")).unwrap();
    let mut name = |dir: &str, home: Option<&str>| {
        let shell = top.join(dir);
        let environment = &mut start.given.environment;
        environment.insert("PWD".into(), shell.into());
        environment.remove(OsStr::new("PEFLEET_HOME"));
        if let Some(home) = home {
            environment.insert("PEFLEET_HOME".into(), home.into());
        }
        at(&mut start, &dir.replace("link/", "repo/"))
            .settings
            .session_name()
    };
    for dir in ["repo", "linked/sub", "link/sub"] {
        assert_eq!(name(dir, None), "pefleet: repo", "{dir}");
    }
    // Not from the current directory, which says nothing about the queue
    assert_eq!(name("linked", Some("../repo/.pefleet")), "pefleet: repo");
    assert_eq!(name("linked", Some("../notes/mine")), "pefleet: mine");
    queue(&top.join("repo/.pefleet"));
    symlink("repo/.pefleet", top.join("state")).unwrap();
    assert_eq!(name("linked", Some("../state")), "pefleet: repo");
    run_git(&top.join("repo"), &["config", "pefleet.home", "../notes/x"]);
    queue(&top.join("notes/x"));
    assert_eq!(name("linked", None), "pefleet: repo");
}

#[test]
fn a_git_that_does_not_know_is_no_reason_to_guess() {
    let mut start = scene();
    let top = start.dir.to_path_buf();
    // The repository of this worktree has moved away.
    write(
        &top.join("lost/.git"),
        "gitdir: /no/such/.git/worktrees/x\n",
    );
    queue(&top.join("lost/.pefleet"));
    let why = refused(&mut start, "lost");
    // What git says about it depends on its version.
    let begin = "git cannot tell where the main checkout is:\nfatal: ";
    assert!(why.starts_with(begin), "{why}");
    assert!(why.contains("PEFLEET_HOME=DIR"), "{why}");

    // No git at all
    let path = top.join("no-programs");
    start.given.environment.insert("PATH".into(), path.into());
    fs::create_dir(top.join("plain")).unwrap();
    assert_eq!(found(&mut start, "plain").0, top.join("plain"));
    let why = refused(&mut start, "repo/sub");
    assert!(why.contains("cannot run git"), "{why}");
}

#[test]
fn a_queue_that_is_not_used_is_mentioned() {
    let mut start = scene();
    let top = start.dir.to_path_buf();
    let state = |dir: &str| top.join(dir).join(".pefleet");
    let shown = |dir: &str| state(dir).display().to_string();
    fs::create_dir_all(top.join("repo/sub/deep")).unwrap();
    // Settings alone do not make a queue.
    write(&state("linked").join("pefleet.conf"), "PEFLEET_BASE=x\n");
    at(&mut start, "linked");

    queue(&state("repo/sub"));
    for dir in ["repo/sub", "repo/sub/deep"] {
        let expected = format!(
            "there is no queue in {}, where pefleet looks now, but there is one in {}.\nTo use that one in the whole repository: git config pefleet.home sub/.pefleet\nTo begin a new one: PEFLEET_HOME={} pefleet init",
            shown("repo"),
            shown("repo/sub"),
            shown("repo"),
        );
        assert_eq!(refused(&mut start, dir), expected);
    }
    // The command from the message
    set_home(&start, "repo", "sub/.pefleet");
    let loaded = at(&mut start, "repo/sub/deep");
    assert_eq!(
        (loaded.settings.home, loaded.note),
        (state("repo/sub"), None)
    );
    run_git(&top.join("repo"), &["config", "--unset", "pefleet.home"]);

    // A setting for all worktrees should not lead into one that will be removed.
    queue(&state("linked"));
    let why = refused(&mut start, "linked/sub");
    let instead = format!(
        "To use that one: PEFLEET_HOME={} pefleet ...",
        shown("linked")
    );
    assert!(
        why.contains(&instead) && !why.contains("git config"),
        "{why}"
    );

    queue(&state("repo"));
    for (dir, other) in [("repo/sub/deep", "repo/sub"), ("linked", "linked")] {
        let loaded = at(&mut start, dir);
        assert_eq!(loaded.settings.home, state("repo"));
        let expected = format!(
            "pefleet: using {}. There is another queue in {1}. To use that one: PEFLEET_HOME={1} pefleet ...",
            shown("repo"),
            shown(other)
        );
        assert_eq!(loaded.note.as_deref(), Some(&*expected));
    }
    for dir in ["repo", "linked/../repo/.git"] {
        assert_eq!(at(&mut start, dir).note, None, "{dir}");
    }
    // Another place was set, but the goals are still at the usual one.
    set_home(&start, "repo", "new");
    let why = refused(&mut start, "repo");
    assert!(why.contains("git config pefleet.home .pefleet"), "{why}");
    link(&start, "repo", "fourth");
    assert!(refused(&mut start, "fourth").contains("git config pefleet.home "));
    run_git(&top.join("repo"), &["config", "--unset", "pefleet.home"]);
    // A link to the queue that is used
    link(&start, "repo", "third");
    symlink(state("repo"), state("third")).unwrap();
    assert_eq!(at(&mut start, "third").note, None);
}

#[test]
fn a_queue_with_another_name_is_a_queue_too() {
    let mut start = scene();
    write(&start.dir.join("repo/sub/.pefleet/pefleet.log"), "x");
    refused(&mut start, "repo/sub");

    let mut start = scene();
    let top = start.dir.to_path_buf();
    queue(&top.join("linked/.pefleet"));
    let conf = top.join("repo/.pefleet/pefleet.conf");
    write(&conf, "PEFLEET_QUEUE=mine.json\n");
    refused(&mut start, "linked");
    // A relative path starts at the main checkout.
    write(&top.join("repo/mine.json"), EMPTY);
    assert!(at(&mut start, "linked").note.is_some());
}

#[test]
fn the_search_for_another_queue_ends_at_the_top_of_the_repository() {
    let mut start = Start::new(&[]);
    let top = start.dir.to_path_buf();
    queue(&top.join(".pefleet"));
    repository(&top.join("repo"));
    run_git(&top, &["clone", "-q", "--bare", "repo", "bare"]);
    let state = top.join("state");
    set_home(&start, "bare", &state.to_string_lossy());
    link(&start, "bare", "of-bare");
    for dir in ["repo/sub", "of-bare"] {
        assert_eq!(at(&mut start, dir).note, None, "{dir}");
    }
}

#[test]
fn a_goal_means_the_same_wherever_it_is_added() {
    let mut start = scene();
    let top = start.dir.to_path_buf();
    fs::create_dir(top.join("linked/only-here")).unwrap();
    let (repo, sub) = (top.join("repo"), top.join("repo/sub"));
    for (from, typed, expected) in [
        ("repo", "", &repo),
        ("repo/sub", "", &repo),
        ("linked/sub", "", &repo),
        ("repo", "sub", &sub),
        ("repo/sub", ".", &sub),
        ("repo/sub", "..", &repo),
        ("linked", "sub", &sub),
        ("linked/sub", ".", &sub),
        ("linked/sub", "..", &repo),
        // These name a directory that has nothing to do with this worktree, or name it in full.
        ("linked/sub", "../../other", &top.join("other")),
        ("linked", "/some/where", &"/some/where".into()),
    ] {
        let dir = at(&mut start, from).settings.goal_dir(typed);
        assert_eq!(dir.as_ref(), Ok(expected), "{typed} in {from}");
    }
    let settings = at(&mut start, "linked").settings;
    let why = "there is no only-here in the main checkout";
    assert_eq!(settings.goal_dir("only-here"), Err(why.into()));

    // Without worktrees, a worker changes the files in the directory itself.
    let environment = &mut start.given.environment;
    environment.insert("PEFLEET_WORKTREE".into(), "0".into());
    let settings = at(&mut start, "linked").settings;
    assert_eq!(settings.goal_dir("sub"), Ok(top.join("linked/sub")));
    assert_eq!(settings.goal_dir(""), Ok(repo));
}

/// The whole program: the process goes to the main checkout, and only typed paths start at the person.
#[test]
fn the_program_works_in_the_main_checkout() {
    let stage = common::Stage::new();
    let repo = stage.dir.join("repo");
    repository(&repo);
    run_git(&repo, &["worktree", "add", "-q", "--detach", "../linked"]);
    write(
        &repo.join(".pefleet/pefleet.conf"),
        "PEFLEET_QUEUE=mine.json\n",
    );
    write(&stage.dir.join("linked/sub/steps.json"), STEPS);
    let run = |dir: &str, words: &[&str]| {
        let mut command = stage.command(common::executable(), "herdr");
        command.env_remove("PEFLEET_HOME").args(words);
        command.current_dir(stage.dir.join(dir));
        common::outcome(&stage, command, "")
    };
    let created = run("linked/sub", &["init"]);
    assert_eq!(
        created.out, "Created DIR/repo/mine.json\n",
        "{}",
        created.err
    );
    let add = ["add", "a", "x", "--steps-file", "steps.json"];
    let added = run("linked/sub", &add);
    assert_eq!(added.code, Some(0), "{}", added.err);
    assert!(read(&repo.join("mine.json")).contains("\"id\": \"a\""));
    assert_eq!(run("repo/sub", &["check"]).out, "OK: DIR/repo/.pefleet\n");
}
