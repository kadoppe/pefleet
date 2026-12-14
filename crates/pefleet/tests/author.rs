//! The command `extension run`, with extensions that a test writes and some of those that come with pefleet.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::sleep;
use std::time::Duration;

use common::{
    Outcome, Stage, commit, executable, outcome, put, read, repository, root, run_git, script,
    write,
};
use serde_json::{Value, json};

/// A repository `repo` on the branch `fix`, which is one commit ahead of main. There is no directory for the state.
fn scene() -> Stage {
    let stage = Stage::new();
    let repo = stage.dir.join("repo");
    repository(&repo);
    run_git(&repo, &["switch", "-q", "-c", "fix"]);
    commit(&repo, "fix.txt");
    fs::create_dir(stage.dir.join("tmp")).unwrap();
    stage
}

/// The command in `repo`. What it leaves in the temporary directory is in `tmp`.
fn command(stage: &Stage, words: &[&str]) -> Command {
    let mut command = stage.command(executable(), "herdr");
    let repo = stage.dir.join("repo");
    command
        .env("TMPDIR", stage.dir.join("tmp"))
        .env("PEFLEET_BASE", "main")
        .current_dir(&repo)
        .env("PWD", &repo)
        .args(["extension", "run"])
        .args(words);
    command
}

fn run(stage: &Stage, words: &[&str]) -> Outcome {
    outcome(stage, command(stage, words), "")
}

fn extension(stage: &Stage, name: &str, text: &str) {
    let path = stage.home().join("extensions").join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    script(&path, &format!("#!/bin/bash\n{text}"));
}

/// Everything in a directory, with its content
fn content(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut all = BTreeMap::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            all.extend(content(&path));
            all.insert(path, Vec::new());
        } else {
            let bytes = fs::read(&path).unwrap_or_default();
            all.insert(path, bytes);
        }
    }
    all
}

fn left(stage: &Stage) -> usize {
    fs::read_dir(stage.dir.join("tmp")).unwrap().count()
}

/// Write the time that a run took as TIME, and the beginnings of commits as SHORT.
fn timeless(stage: &Stage, text: &str) -> String {
    let repo = stage.dir.join("repo");
    let mut text = text.to_string();
    for commit in ["main", "HEAD"] {
        let commit = run_git(&repo, &["rev-parse", commit]);
        text = text.replace(&commit[..7], "SHORT");
    }
    let lines = text.lines().map(|line| match line.split_once(" after ") {
        Some((start, rest)) if line.starts_with("It ended") => {
            let (_, rest) = rest.split_once(':').unwrap();
            format!("{start} after TIME:{rest}\n")
        }
        _ => format!("{line}\n"),
    });
    lines.collect()
}

// --- Without a goal ------------------------------------------------------------------

#[test]
fn a_file_is_tried_without_a_queue() {
    let stage = scene();
    let repo = stage.dir.join("repo");
    fs::create_dir(stage.dir.join("mine")).unwrap();
    script(
        &stage.dir.join("mine/no-fix"),
        "#!/bin/bash\ngit diff --name-only \"$PEFLEET_GOAL_BASE\"; echo 'Take it out.'; echo oh >&2; exit 10",
    );
    write(&repo.join("new.txt"), "new");
    // Files and the working tree are those of the directory in which the person is.
    let mut command = command(&stage, &["../../mine/no-fix"]);
    command
        .current_dir(repo.join("sub"))
        .env("PWD", repo.join("sub"));
    let tried = outcome(&stage, command, "");
    assert_eq!(
        timeless(&stage, &tried.out),
        "\
Running DIR/mine/no-fix in DIR/repo, as a check of a goal made up for this run
  branch fix, compared with main at SHORT: 1 commit, 1 file not committed
  git does not know these yet, so `git diff` does not show them: new.txt

It ended with 10 after TIME: the worker has something to fix.
fix.txt
Take it out.

Standard error:
  | oh

What pefleet would do: send the worker this, and the ground rules
  | You declared completion, but a check found something to fix. Fix it, then declare completion again.
  |
  | fix.txt
  | Take it out.
If the next answer is 10 again: park the goal.
Nothing in pefleet has changed. In a goal, everything would be committed before the check runs.
"
    );
    assert_eq!((tried.code, &*tried.err), (Some(10), ""));
    assert!(!stage.home().exists());
    assert_eq!(left(&stage), 0);
}

#[test]
fn every_answer_of_a_check() {
    let stage = scene();
    for (text, code, says) in [
        ("exit 0", 0, vec!["all is fine.\n", "would do: go on.\n"]),
        (
            "echo odd >&2",
            0,
            vec!["It passed, but it also wrote errors. Is this really fine?\n"],
        ),
        (
            "echo which; exit 20",
            20,
            vec![
                "a person has to decide.\nwhich\n",
                "park the goal, and tell you this\n  | the check mine needs a person: which\n",
            ],
        ),
        (
            "exit 30",
            30,
            vec![
                "cannot tell yet.\n",
                "ask this check again in the next round.\nIf it cannot tell 10 times in a row: park the goal.\n",
            ],
        ),
        (
            "echo tests fail; exit 1",
            1,
            vec![
                "ended with 1 after ",
                "the check itself is broken. An answer is 0, 10, 20 or 30. If the worker has to fix this, end with 10.\ntests fail\n",
                "  | cannot use the check mine: it is broken (exit code 1) [extensions/mine]: tests fail\n",
            ],
        ),
        (
            "no-such-tool",
            1,
            vec!["ended with 127 after ", "An answer is 0, 10, 20 or 30.\n"],
        ),
        (
            "exit 10",
            1,
            vec![
                "no text that says what.\n",
                "it asked for a fix without saying what\n",
            ],
        ),
        (
            "sleep 60",
            30,
            vec![
                "It was stopped after 1s (PEFLEET_EXTENSION_TIMEOUT_SECS). That counts as 30: it cannot tell yet.\n",
            ],
        ),
    ] {
        extension(&stage, "mine", text);
        let mut command = command(&stage, &["mine"]);
        if text.starts_with("sleep") {
            command.env("PEFLEET_EXTENSION_TIMEOUT_SECS", "1");
        }
        let tried = outcome(&stage, command, "");
        assert_eq!(tried.code, Some(code), "{text}: {}{}", tried.out, tried.err);
        for part in says {
            assert!(tried.out.contains(part), "{text}: {}", tried.out);
        }
    }
}

#[test]
fn every_answer_of_a_watcher() {
    let stage = scene();
    for (text, code, says) in [
        (
            "exit 0",
            0,
            "nothing, and run it again after 300s (PEFLEET_WATCH_SECS).\n",
        ),
        (
            "echo behind:1; echo Merge main.; exit 10",
            10,
            "send the worker this errand, and the ground rules\n  | Merge main.\nIts key is: behind:1\nA goal never gets an errand for this key twice.\n",
        ),
        (
            "echo look; exit 20",
            20,
            "tell you this, once\n  | pefleet: try needs a person\n  | mine: look\n",
        ),
        ("exit 30", 30, "nothing, and run it again"),
        (
            "echo behind:1; exit 10",
            1,
            "it asked for a fix without a key and a request\n",
        ),
        (
            "exit 1",
            1,
            "  | mine: it is broken (exit code 1) [extensions/mine]: it has written nothing\n",
        ),
    ] {
        extension(
            &stage,
            "mine",
            &format!("[ $PEFLEET_GOAL_STATUS = gate ] || exit 5\n{text}"),
        );
        let tried = run(&stage, &["mine", "--watch"]);
        assert_eq!(tried.code, Some(code), "{text}: {}{}", tried.out, tried.err);
        assert!(tried.out.contains("as a watcher of a goal made up"));
        assert!(tried.out.contains(says), "{text}: {}", tried.out);
    }
}

#[test]
fn what_it_is_compared_with() {
    let stage = scene();
    let repo = stage.dir.join("repo");
    extension(
        &stage,
        "mine",
        "echo \"$PEFLEET_GOAL_BASE $PEFLEET_GOAL_TARGET $PEFLEET_GOAL_BRANCH $PEFLEET_STEP\"",
    );
    let says = |words: &[&str], text: &str| {
        let tried = run(&stage, &[&["mine"], words].concat());
        let all = format!("{}{}", tried.out, tried.err);
        assert!(all.contains(text), "{text}: {all}");
    };
    let commit_of = |name: &str| run_git(&repo, &["rev-parse", name]);
    // main goes on, and the base stays where the branch has left it.
    let start = commit_of("main");
    run_git(&repo, &["switch", "-q", "main"]);
    commit(&repo, "later.txt");
    run_git(&repo, &["switch", "-q", "fix"]);
    commit(&repo, "more.txt");
    says(&[], &format!("main at {}: 2 commits", &start[..7]));
    says(&[], "COMMIT main fix try\n");
    says(
        &["--base", "HEAD~1"],
        &format!("HEAD~1 at {}: 1 commit, 0 files", &commit_of("HEAD~1")[..7]),
    );
    says(
        &["--base", "HEAD"],
        "There is no difference at all, and most checks pass then.",
    );
    says(
        &["--base", "none"],
        "pefleet: there is no commit none in DIR/repo\n",
    );

    // Outside of a repository there is only the directory.
    let mut elsewhere = command(&stage, &["mine"]);
    elsewhere.current_dir(&*stage.dir).env("PWD", &*stage.dir);
    let tried = outcome(&stage, elsewhere, "");
    assert_eq!(tried.code, Some(0), "{}", tried.err);
    assert!(tried.out.contains("git knows no commit here"));
}

/// The usual setting is the branch of the main checkout, and that can be the one with the work.
#[test]
fn a_branch_is_not_compared_with_itself_in_silence() {
    let stage = scene();
    write(&stage.dir.join("repo/new.txt"), "new");
    extension(&stage, "mine", "exit 0");
    let mut command = command(&stage, &["mine"]);
    command.env_remove("PEFLEET_BASE");
    let tried = outcome(&stage, command, "");
    let part = "  This is the branch itself, so a check sees nothing of what is committed. To compare with something else: --base REF\n";
    assert!(tried.out.contains(part), "{}{}", tried.out, tried.err);
}

#[test]
fn what_an_author_could_misread() {
    let stage = scene();
    for (text, part) in [
        (
            "git checkout -q --detach HEAD~1",
            "\nIt checked out another commit. A check",
        ),
        (
            "printf 'x%.0s' {1..4100}; exit 10",
            "\n(The rest is cut off. Nobody gets more than the first 4000 characters.)\n",
        ),
        (
            "echo \"Write to $PEFLEET_GOAL_STATE/tested\"; exit 10",
            "/state is only for this run. In a goal, this is the state directory of the goal.)\n",
        ),
    ] {
        extension(&stage, "mine", text);
        let tried = run(&stage, &["mine"]);
        assert!(tried.out.contains(part), "{text}: {}", tried.out);
    }
    extension(&stage, "mine", "echo key; echo do it; exit 10");
    let mut command = command(&stage, &["mine", "--watch"]);
    command.env("PEFLEET_MAX_ERRANDS", "0");
    let tried = outcome(&stage, command, "");
    assert!(
        tried
            .out
            .contains("nothing, because errands are switched off"),
        "{}",
        tried.out
    );
}

#[test]
fn a_check_that_changes_the_working_tree() {
    let stage = scene();
    extension(
        &stage,
        "mine",
        "echo x > made.txt; git commit -q --allow-empty -m more",
    );
    let tried = run(&stage, &["mine"]);
    for part in [
        "It made a commit. A check must not do that: pefleet would begin again.\n",
        "It changed files that git does not ignore: made.txt\n",
        "would do: run all checks of the step again",
    ] {
        assert!(tried.out.contains(part), "{}", tried.out);
    }
}

#[test]
fn what_cannot_be_run() {
    let stage = scene();
    extension(&stage, "mine", "touch \"$STUB/ran\"");
    let path = stage.home().join("extensions/mine");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    for (words, why) in [
        (
            &["mine"][..],
            "not executable: DIR/home/extensions/mine. Repair: chmod +x DIR/home/extensions/mine\n",
        ),
        (
            &["none"],
            "there is no extension none in DIR/home/extensions, and none with this name comes with pefleet.",
        ),
        (&["./none"], "there is no file DIR/repo/none\n"),
        (&["mine", "--goal", "a"], "not executable"),
        (
            &["suite/ran", "--goal", "a"],
            "no queue at DIR/home/queue.json",
        ),
        (&["suite/ran", "--what"], "unknown option: --what\n"),
        (&["suite/ran", "more"], "usage: extension run NAME|./FILE"),
        (&[], "usage: extension run NAME|./FILE"),
    ] {
        let tried = run(&stage, words);
        assert_eq!((tried.code, &*tried.out), (Some(1), ""), "{words:?}");
        assert!(
            tried.err.starts_with(&format!("pefleet: {why}")),
            "{}",
            tried.err
        );
    }
    extension(
        &stage,
        "mine",
        "# pefleet-needs: no-such-tool\ntouch \"$STUB/ran\"",
    );
    let tried = run(&stage, &["mine"]);
    let why = "pefleet: mine cannot run here: it needs no-such-tool, which is not in the PATH of pefleet\n";
    assert_eq!((tried.code, &*tried.err), (Some(1), why));
    assert!(!stage.stub.join("ran").exists());
}

// --- With a goal ---------------------------------------------------------------------

/// A goal with a worktree, at a step that has the check `mine`. Its state directory has a file, and there is the
/// output of an earlier run.
fn with_goal(more: Value) -> Stage {
    let stage = scene();
    let repo = stage.dir.join("repo");
    run_git(
        &repo,
        &["worktree", "add", "-q", "-b", "pefleet/a", "../a", "main"],
    );
    commit(&stage.dir.join("a"), "work.txt");
    let mut goal = json!({
        "id": "a", "prompt": "x", "status": "park", "parked_by": "check", "step": 0, "token": "0a1b2c3d",
        "cwd": repo, "repo": repo, "worktree": stage.dir.join("a"), "workdir": stage.dir.join("a"),
        "branch": "pefleet/a", "base_commit": run_git(&repo, &["rev-parse", "main"]), "target": "main",
        "steps": [
            {"name": "impl", "prompt": "x", "checks": [{"run": "mine", "on_fail": "warn"}]},
            {"name": "look", "type": "gate", "watch": ["seen", "mine"]},
        ],
    });
    goal.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    put(&stage, &json!([goal]));
    write(&stage.home().join("goals/a/notes"), "before");
    write(
        &stage.home().join("extension-logs/a.mine.out"),
        "an earlier run",
    );
    write(&stage.home().join("pefleet.log"), "a line\n");
    stage
}

#[test]
fn nothing_of_pefleet_changes() {
    let stage = with_goal(json!({}));
    extension(
        &stage,
        "mine",
        "echo \"$PEFLEET_GOAL_ID $PEFLEET_GOAL_STATUS $PEFLEET_STEP $PWD $(cat \"$PEFLEET_GOAL_STATE/notes\")\"
         echo after > \"$PEFLEET_GOAL_STATE/notes\"; echo x > \"$PEFLEET_GOAL_STATE/more\"; exit 10",
    );
    let before = content(&stage.home());
    let tried = run(&stage, &["mine", "--goal", "a"]);
    assert_eq!(content(&stage.home()), before, "{}", tried.out);
    assert_eq!((tried.code, &*tried.err), (Some(10), ""), "{}", tried.out);
    for part in [
        "in DIR/a, as a check of a, at impl\n  branch pefleet/a, compared with its base at ",
        // Never `park`, although it is.
        "\na running impl DIR/a before\n",
        "If the next answer is 10 again: go on, with a warning.\n",
    ] {
        assert!(tried.out.contains(part), "{part}: {}", tried.out);
    }
    // What it has written can be looked at.
    let (_, kept) = tried.out.split_once("only for this run: DIR/").unwrap();
    assert_eq!(read(&stage.dir.join(kept.trim()).join("notes")), "after\n");

    for (text, code) in [
        ("exit 20", 20),
        ("exit 1", 1),
        ("exit 30", 30),
        ("exit 0", 0),
    ] {
        extension(&stage, "mine", text);
        let before = content(&stage.home());
        for more in [&[][..], &["--watch"]] {
            let tried = run(&stage, &[&["mine", "--goal", "a"], more].concat());
            assert_eq!(tried.code, Some(code), "{}", tried.err);
            assert_eq!(content(&stage.home()), before, "{text}");
        }
    }
    assert_eq!(left(&stage), 1, "only the one that was named");
    // Nobody was told, and no terminal was asked.
    let mut used = content(&stage.stub);
    used.retain(|path, _| !path.starts_with(stage.stub.join("bin")));
    assert!(used.is_empty(), "{used:?}");
}

#[test]
fn a_goal_without_a_state_directory_gets_none() {
    let stage = with_goal(json!({}));
    fs::remove_dir_all(stage.home().join("goals")).unwrap();
    extension(&stage, "mine", "[ -d \"$PEFLEET_GOAL_STATE\" ]");
    let before = content(&stage.home());
    assert_eq!(run(&stage, &["mine", "--goal", "a"]).code, Some(0));
    assert_eq!(content(&stage.home()), before);
}

/// The copy must not lead back to the original, nor go round in circles.
#[test]
fn links_in_the_state_directory() {
    let stage = with_goal(json!({}));
    let state = stage.home().join("goals/a");
    fs::create_dir(state.join("dir")).unwrap();
    write(&state.join("dir/inner"), "before");
    symlink(state.join("notes"), state.join("link")).unwrap();
    symlink(state.join("dir"), state.join("other")).unwrap();
    symlink(&state, state.join("dir/up")).unwrap();
    symlink("nowhere", state.join("broken")).unwrap();
    extension(
        &stage,
        "mine",
        "cd \"$PEFLEET_GOAL_STATE\" && cat link other/inner && echo x > link && echo x > other/inner",
    );
    let before = content(&stage.home());
    let tried = run(&stage, &["mine", "--goal", "a"]);
    assert_eq!(tried.code, Some(0), "{}{}", tried.out, tried.err);
    assert!(tried.out.contains("\nbeforebefore\n"), "{}", tried.out);
    assert_eq!(content(&stage.home()), before);
}

#[test]
fn a_watcher_of_a_goal() {
    let stage = with_goal(json!({
        "status": "running", "errands": [{"key": "behind:1", "result": "done"}]
    }));
    // Only a gate names it, so it is a watcher.
    extension(
        &stage,
        "seen",
        "echo behind:1; echo \"$PEFLEET_GOAL_STATUS $PEFLEET_STEP\"; exit 10",
    );
    let tried = run(&stage, &["seen", "--goal", "a"]);
    assert_eq!(tried.code, Some(10), "{}", tried.err);
    for part in [
        "as a watcher of a, at look\n",
        "  the worker of a may still be busy, so its work may be half done\n",
        "tell you this, once\n  | pefleet: a needs a person\n  | seen: an errand did not fix this: gate look\nThe goal has had an errand for the key behind:1, so it gets no other one.\n",
    ] {
        assert!(tried.out.contains(part), "{part}: {}", tried.out);
    }
}

#[test]
fn goals_that_have_no_directory() {
    let stage = with_goal(json!({"status": "pending", "workdir": null}));
    let says = |id: &str| run(&stage, &["suite/ran", "--goal", id]).err;
    assert!(says("a").starts_with("pefleet: a has no directory to work in."));
    assert_eq!(says("b"), "pefleet: no such goal: b\n");
}

/// What a trial cannot show has to be said.
#[test]
fn a_check_that_is_not_one_of_the_current_step() {
    let steps = json!([
        {"name": "impl", "prompt": "x", "checks": ["mine"]},
        {"name": "look", "type": "gate", "watch": ["seen"], "watch_checks": ["after"]},
    ]);
    let stage = with_goal(json!({"status": "gate", "step": 1, "steps": steps}));
    extension(&stage, "mine", "exit 0");
    extension(&stage, "after", "exit 20");
    extension(&stage, "seen", "exit 0");
    let elsewhere = run(&stage, &["mine", "--goal", "a"]).out;
    assert!(
        elsewhere.contains("  The step look does not have this check, but another one does."),
        "{elsewhere}"
    );
    let errand = run(&stage, &["after", "--goal", "a"]).out;
    assert!(
        errand
            .contains("so PEFLEET_ERRAND_KEY is empty. What follows after an errand is different"),
        "{errand}"
    );
    // A path can lead to what the goal knows by its name.
    let path = stage.home().join("extensions/seen");
    let watcher = run(&stage, &[path.to_str().unwrap(), "--goal", "a"]).out;
    assert!(
        watcher.contains("as a watcher of a, at look\n"),
        "{watcher}"
    );
}

/// Otherwise `trunk/land` would take the commits of another goal for those of this one.
#[test]
fn a_goal_keeps_its_base() {
    let stage = with_goal(json!({}));
    let words = ["trunk/land", "--goal", "a", "--base", "main", "--for-real"];
    let tried = run(&stage, &words);
    let why = "pefleet: a goal has its own base, so --base does not go with --goal\n";
    assert_eq!((tried.code, &*tried.err), (Some(1), why));
}

// --- Extensions that change something -------------------------------------------------

#[test]
fn landing_needs_to_be_asked_for() {
    let stage = with_goal(json!({}));
    let (repo, home) = (stage.dir.join("repo"), stage.home());
    let tip = |name: &str| run_git(&repo, &["rev-parse", name]);
    let (trunk, work) = (tip("main"), tip("pefleet/a"));
    write(&home.join("goals/a/tested"), &work);
    write(&home.join("goals/a/shown"), &format!("{work} {trunk}"));
    let path = root().join("extensions/trunk/land");
    let path = path.to_str().unwrap();
    let why = "moves the trunk forward. To let it do that now, also if nobody has approved a: --for-real\n";
    for words in [
        &["trunk/land", "--goal", "a"][..],
        &["trunk/land", "--goal", "a", "--watch"],
        &[path, "--goal", "a"],
    ] {
        let tried = run(&stage, words);
        let told = format!("{} {why}", words[0]);
        assert_eq!((tried.code, &*tried.out), (Some(1), ""));
        assert!(
            tried.err.ends_with(&*told) || words[0] == path,
            "{}",
            tried.err
        );
        assert!(tried.err.ends_with(why), "{}", tried.err);
        assert_eq!(tip("main"), trunk);
    }
    // Nobody has approved this, and a trial is never taken for a person who has looked.
    let asked = run(&stage, &["trunk/land", "--goal", "a", "--for-real"]);
    assert_eq!(asked.code, Some(20), "{}{}", asked.out, asked.err);
    assert_eq!(tip("main"), trunk);

    let queue = read(&stage.queue()).replace(
        "\"id\": \"a\",",
        &format!("\"id\": \"a\", \"reached\": {{\"impl\": {{\"commit\": \"{work}\"}}}},"),
    );
    write(&stage.queue(), &queue);
    let before = content(&home);
    let landed = run(&stage, &["trunk/land", "--goal", "a", "--for-real"]);
    assert_eq!(landed.code, Some(0), "{}{}", landed.out, landed.err);
    assert!(
        landed
            .out
            .contains("What trunk/land changes itself was for real.")
    );
    assert_eq!(tip("main"), work);
    assert_eq!(content(&home), before);
}

/// A daemon has a copy of the files with which it started. Those of an older version do not say what they change.
#[test]
fn the_files_of_an_older_daemon_are_not_tried() {
    let stage = scene();
    let daemon = std::process::id();
    write(&stage.home().join("daemon.pid"), &format!("{daemon}\n"));
    let old = stage
        .home()
        .join(format!("shipped/{daemon}/extensions/trunk/land"));
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    script(&old, "#!/bin/bash\ntouch \"$STUB/ran\"");
    let tried = run(&stage, &["trunk/land"]);
    assert!(
        tried.err.contains("--for-real"),
        "{}{}",
        tried.out,
        tried.err
    );
    assert!(!stage.stub.join("ran").exists());
}

#[test]
fn what_an_extension_says_that_it_changes() {
    let stage = scene();
    for line in [
        "# pefleet-changes: sends a mail",
        "  #pefleet-changes:sends a mail\r",
    ] {
        extension(&stage, "mine", &format!("{line}\ntouch \"$STUB/ran\""));
        let tried = run(&stage, &["mine"]);
        let why = "pefleet: mine sends a mail. To let it do that now: --for-real\n";
        assert_eq!((tried.code, &*tried.err), (Some(1), why));
    }
    extension(&stage, "mine", "# pefleet-changes:");
    assert!(
        run(&stage, &["mine"])
            .err
            .starts_with("pefleet: mine changes something. ")
    );
    assert!(!stage.stub.join("ran").exists());
    let closes = run(&stage, &["github/pr"]).err;
    assert!(
        closes.starts_with("pefleet: github/pr closes old draft pull requests if "),
        "{closes}"
    );
}

// --- Signals -------------------------------------------------------------------------

#[test]
fn a_signal_ends_the_program_too() {
    let stage = scene();
    extension(&stage, "mine", "echo $$ > \"$STUB/pid\"; sleep 60");
    let mut child = command(&stage, &["mine"]).spawn().unwrap();
    let pid = || read(&stage.stub.join("pid")).trim().parse::<i32>().ok();
    for _ in 0..200 {
        if pid().is_some() {
            break;
        }
        sleep(Duration::from_millis(50));
    }
    let program = pid().expect("it has started");
    // SAFETY: kill touches no memory. Both are processes of this test.
    unsafe { libc::kill(child.id().cast_signed(), libc::SIGTERM) };
    assert_eq!(child.wait().unwrap().code(), Some(143));
    // SAFETY: as above, and 0 sends nothing.
    assert_ne!(unsafe { libc::kill(program, 0) }, 0);
    assert_eq!(left(&stage), 0);
}
