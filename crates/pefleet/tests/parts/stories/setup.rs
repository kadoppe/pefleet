//! The setup of a worktree: which command runs, when, where and with what, and what its end means for the goal. How a
//! program is run and stopped is in `program.rs`.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Scene, story};
use crate::common::{commit_text, read, within, write};

/// A repository in which git ignores what the setups make, `deps/`, and what may be copied, `.env.local`
#[track_caller]
fn ignoring_deps(s: &Scene) {
    let repo = s.repository();
    commit_text(&repo, ".gitignore", "deps/\n.env.local\n");
}

/// How often a setup has written into `setup-runs`
fn runs(s: &Scene) -> usize {
    read(&s.stage.dir.join("setup-runs")).lines().count()
}

/// What the setup of a goal has written into `deps/` of its worktree
#[track_caller]
fn wrote(s: &Scene, id: &str, file: &str) -> String {
    read(&s.worktree(id).join("deps").join(file))
}

#[test]
fn a_setup_prepares_the_worktree_before_the_worker_starts() {
    story(|s| {
        ignoring_deps(s);
        write(&s.repo().join(".env.local"), "EXAMPLE_FLAG=1\n");
        s.behave("a", "commit:from-a.txt");
        s.behave("b", "commit:from-b.txt");
        s.run("add a A --cwd repo");
        s.run("add b B --cwd repo");
        s.run("tick");
        s.run("tick");
        assert_eq!([s.status("a"), s.status("b")], ["done", "done"]);

        s.set("PEFLEET_WORKTREE_COPY", ".env.local");
        let setup = [
            // Whatever it prints must not get in the way.
            r#"echo "fetching example deps"; mkdir -p deps"#,
            "ls from-a.txt from-b.txt .env.local > deps/seen 2>&1",
            "pwd > deps/where",
            r#"test -e "$PEFLEET_HOME/../stub/agents/pf-c" && echo started > deps/worker || echo not yet > deps/worker"#,
            r#"echo "$PEFLEET_GOAL_ID|$PEFLEET_GOAL_BRANCH|$PEFLEET_GOAL_WORKTREE|$PEFLEET_GOAL_WORKDIR|$PEFLEET_GOAL_REPO" > deps/goal"#,
        ];
        s.set("PEFLEET_WORKTREE_SETUP", &setup.join("\n"));
        s.behave("c", "commit:out.txt");
        s.run("add c C --cwd repo/sub --after a,b");
        s.run("tick");
        assert_eq!(s.status("c"), "running", "{}", s.log());

        let (path, repo) = (s.worktree("c"), s.repo());
        let worktree = path.to_str().unwrap();
        // After the merge of both bases and the copying
        assert_eq!(
            wrote(s, "c", "seen"),
            ".env.local\nfrom-a.txt\nfrom-b.txt\n"
        );
        assert_eq!(
            wrote(s, "c", "where"),
            format!("{worktree}\n"),
            "at the top"
        );
        assert_eq!(wrote(s, "c", "worker"), "not yet\n");
        let goal = format!("c|pefleet/c|{worktree}|{worktree}/sub|{}\n", repo.display());
        assert_eq!(wrote(s, "c", "goal"), goal);
        assert_eq!(s.started_in("c"), s.worktree("c").join("sub"));

        let run = &s.goal("c")["setup_run"];
        assert_eq!(run["ok"], true);
        assert_eq!(run["from"], "config");
        assert_eq!(run["exit"], 0);
        assert!(run["secs"].is_number() && run["at"].is_number(), "{run}");
        let output = read(run["log"].as_str().unwrap().as_ref());
        assert!(output.contains("fetching example deps"), "{output}");
        assert!(s.log().contains("SETUP c: started"), "{}", s.log());
        assert!(s.log().contains("SETUP c: succeeded"), "{}", s.log());

        // What git ignores does not keep the goal from being done.
        s.run("tick");
        assert_eq!(s.status("c"), "done", "{}", s.log());
        assert!(s.goal("c")["setup_run"].get("dirty").is_none());
    });
}

#[test]
fn a_failed_setup_parks_the_goal_without_a_worker() {
    story(|s| {
        s.repository();
        let setup = r#"echo "resolving example deps"; echo "example-pkg: not found" >&2; exit 3"#;
        s.set("PEFLEET_WORKTREE_SETUP", setup);
        s.run("add a A --cwd repo");
        s.run("add b B --cwd repo --after a");
        s.run("tick");

        let why = s.reason("a");
        // The command, and the end of what it said
        for part in [
            "setup failed (exit code 3",
            "exit 3",
            "example-pkg: not found",
        ] {
            assert!(why.contains(part), "{why}");
        }
        for call in ["workspace create", "agent start", "agent prompt"] {
            assert_eq!(s.stage.count("calls.log", call), 0, "{call}");
        }
        let run = &s.goal("a")["setup_run"];
        let run = [&run["ok"], &run["exit"], &run["timed_out"]];
        assert_eq!(run, [&json!(false), &json!(3), &json!(false)]);
        let output = read(&s.home().join("setup/a.log"));
        assert!(output.contains("resolving example deps"), "{output}");
        assert!(s.worktree("a").is_dir(), "for a look");
        assert_eq!(s.status("b"), "pending");
    });
}

/// That of the goal, that of the setting, an empty one that turns it off, and none at all
#[test]
fn the_setup_of_a_goal_comes_before_the_setting() {
    story(|s| {
        ignoring_deps(s);
        s.behave("d", "commit:out.txt");
        s.run("add d D --cwd repo");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("d"), "done", "{}", s.log());
        assert!(s.goal("d").get("setup_run").is_none());
        assert!(!s.home().join("setup").exists());
        assert!(!s.log().contains("SETUP"), "{}", s.log());

        let own = "mkdir -p deps; echo goal > deps/by-goal";
        s.behave("e", "working");
        s.run(&format!("add e E --cwd repo --setup '{own}'"));
        s.run("tick");
        assert_eq!(s.status("e"), "running", "{}", s.log());
        assert_eq!(wrote(s, "e", "by-goal"), "goal\n");

        let setting = "mkdir -p deps; echo config > deps/by-config";
        s.set("PEFLEET_WORKTREE_SETUP", setting);
        s.set("PEFLEET_MAX_PARALLEL", "4");
        for id in ["a", "b", "c"] {
            s.behave(id, "working");
        }
        s.run(&format!("add a A --cwd repo --setup '{own}'"));
        s.run("add b B --cwd repo");
        s.run("add c C --cwd repo --setup ''");
        s.run("tick");
        assert_eq!(wrote(s, "a", "by-goal"), "goal\n");
        assert!(!s.worktree("a").join("deps/by-config").exists(), "not both");
        assert_eq!(s.goal("a")["setup_run"]["from"], "goal");
        assert_eq!(wrote(s, "b", "by-config"), "config\n");
        assert_eq!(s.goal("b")["setup_run"]["from"], "config");
        assert_eq!(s.status("c"), "running", "{}", s.log());
        assert!(!s.worktree("c").join("deps").exists());
        assert!(s.goal("c").get("setup_run").is_none());
    });
}

/// That the whole group of processes ends is in `program.rs`, `limit_ends_the_whole_group`.
#[test]
fn a_setup_over_its_time_limit_is_stopped_and_without_one_it_takes_its_time() {
    story(|s| {
        s.repository();
        s.set("PEFLEET_SETUP_TIMEOUT_SECS", "1");
        let child = s.stage.dir.join("child.pid");
        let setup = format!(
            "echo started; sleep 61 & echo $! > '{}'; sleep 60; echo finished",
            child.display()
        );
        s.set("PEFLEET_WORKTREE_SETUP", &setup);
        s.run("add a A --cwd repo");
        let begin = Instant::now();
        s.run("tick");
        assert!(begin.elapsed() < Duration::from_secs(20), "not stopped");
        let why = s.reason("a");
        assert!(why.contains("exceeded the time limit (1s)"), "{why}");
        assert_eq!(s.stage.count("calls.log", "agent start"), 0);
        let run = &s.goal("a")["setup_run"];
        assert_eq!([&run["timed_out"], &run["ok"]], [true, false]);
        let output = read(&s.home().join("setup/a.log"));
        assert!(
            output.contains("started") && !output.contains("finished"),
            "{output}"
        );
        // What it has started in the background ends too.
        let child = read(&child);
        let child = child.trim();
        assert!(!child.is_empty(), "the setup has not written its child");
        let alive = || {
            let mut probe = Command::new("kill");
            let probe = probe.args(["-0", child]).stderr(Stdio::null()).status();
            probe.unwrap().success()
        };
        // It may take a moment until it is gone.
        let gone = within(Duration::from_secs(5), || !alive());
        assert!(gone, "{child} is still there");

        s.set("PEFLEET_SETUP_TIMEOUT_SECS", "0");
        s.set("PEFLEET_WORKTREE_SETUP", "sleep 1.5; echo finished");
        s.behave("b", "working");
        s.run("add b B --cwd repo");
        s.run("tick");
        assert_eq!(s.status("b"), "running", "{}", s.log());
        let run = &s.goal("b")["setup_run"];
        assert_eq!([&run["ok"], &run["timed_out"]], [true, false]);
        let output = read(&s.home().join("setup/b.log"));
        assert_eq!(output, "finished\n");
    });
}

#[test]
fn a_setup_runs_once_in_each_worktree() {
    story(|s| {
        ignoring_deps(s);
        let runs_file = s.stage.dir.join("setup-runs");
        let setup = format!(
            "echo run >> '{}'; mkdir -p deps && echo ok > deps/ok",
            runs_file.display()
        );
        s.set("PEFLEET_WORKTREE_SETUP", &setup);
        s.behave("a", "human");
        s.run("add a A --cwd repo");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "park", "{}", s.log());
        assert_eq!(runs(s), 1);

        // The worktree is the same.
        s.stage.end_agent("pf-a");
        s.behave("a", "working");
        s.run("continue a");
        s.run("tick");
        assert_eq!(s.status("a"), "running", "{}", s.log());
        assert_eq!(runs(s), 1);
        assert!(
            s.log().contains("setup has already succeeded"),
            "{}",
            s.log()
        );

        // A new one has nothing of what the setup made in the old one.
        s.stage.end_agent("pf-a");
        s.run("tick");
        assert_eq!(s.status("a"), "park", "{}", s.log());
        let worktree = s.worktree("a");
        s.git(&["worktree", "remove", "--force", worktree.to_str().unwrap()]);
        s.run("continue a");
        s.run("tick");
        assert_eq!(s.status("a"), "running", "{}", s.log());
        assert_eq!(runs(s), 2);
        assert_eq!(wrote(s, "a", "ok"), "ok\n");
    });
}

#[test]
fn a_setup_that_leaves_changes_is_written_down() {
    story(|s| {
        s.repository();
        let setup = "echo generated > generated.txt; echo changed >> README.txt";
        s.set("PEFLEET_WORKTREE_SETUP", setup);
        s.behave("a", "working");
        s.run("add a A --cwd repo");
        s.run("tick");
        assert_eq!(s.status("a"), "running", "it goes on");
        let dirty = &s.goal("a")["setup_run"]["dirty"];
        let dirty = dirty.as_array().unwrap().iter().filter_map(Value::as_str);
        let dirty = dirty.collect::<Vec<_>>().join(" ");
        assert!(dirty.contains("generated.txt"), "{dirty}");
        assert!(dirty.contains("README.txt"), "{dirty}");
        let warned = "the worktree has changes that git does not ignore";
        assert!(s.log().contains(warned), "{}", s.log());
    });
}
