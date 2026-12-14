//! A queue that `pefleet.sh` has written, with workers that were under way, goes on with this version.
//!
//! `texts/queue-of-pefleet-sh.txt` is such a queue, with a goal in each state. NOW stands for the times in it, and
//! DIR for the directory of the stage.

use crate::common;

use common::{Stage, commit, now, put, read, repository, root, run, run_git, script, write};
use serde_json::{Value, json};

fn goal(stage: &Stage, id: &str) -> Value {
    let queue: Value = serde_json::from_str(&read(&stage.queue())).unwrap();
    let goals = queue["goals"].as_array().unwrap();
    goals.iter().find(|goal| goal["id"] == id).unwrap().clone()
}

fn pefleet(stage: &Stage, words: &[&str]) {
    let found = run(stage, "herdr", words, "");
    assert_eq!(found.code, Some(0), "{words:?}: {}{}", found.out, found.err);
}

#[test]
fn goals_that_pefleet_sh_began_go_on() {
    let stage = Stage::new();
    let dir = stage.dir.to_str().unwrap();
    let queue = read(&root().join("crates/pefleet/tests/texts/queue-of-pefleet-sh.txt"));
    let queue = queue.replace("NOW", &(now() - 5).to_string());
    write(&stage.queue(), &queue.replace("DIR", dir));
    let settings = "PEFLEET_WORKTREE=0 PEFLEET_WATCH_SECS=0 PEFLEET_VERIFY_SECS=1 PEFLEET_IDLE_GRACE_SECS=0 PEFLEET_MAX_PARALLEL=20\n";
    write(&stage.home().join("pefleet.conf"), settings);
    // The watcher finds something for the goal that is done.
    let ci = stage.home().join("extensions/ci");
    std::fs::create_dir_all(ci.parent().unwrap()).unwrap();
    let finds = "#!/bin/bash\n[ $PEFLEET_GOAL_ID = watched ] || exit 0\nprintf 'ci:1\\nThe build fails\\n'; exit 10";
    script(&ci, finds);

    // The workers, as pefleet.sh left them. Three have declared completion since.
    for (id, state) in [
        ("gate", "idle 3"),
        ("sent-back", "idle 3"),
        ("parked", "idle 99"),
        ("errand", "idle 99"),
        ("watched", "idle 3"),
        ("declared", "idle 99"),
        ("busy", "working 2"),
    ] {
        let (name, goal) = (format!("pf-{id}"), goal(&stage, id));
        let token = goal["token"].as_str().unwrap();
        let file = |kind: &str, text: &str| write(&stage.stub.join(kind).join(&name), text);
        file("pane", goal["pane"].as_str().unwrap());
        file("cwd", dir);
        let declared = ["parked", "errand", "declared"].contains(&id);
        let line = format!("⏺ PEFLEET_DONE: {id} {token}\n");
        file("out", if declared { &line } else { "" });
        write(&stage.stub.join(format!("token.{name}")), token);
        stage.agent(&name, state);
    }
    stage.behave("pf-watched", "working");
    stage.behave("pf-behind", "working");

    pefleet(&stage, &["approve", "gate"]);
    pefleet(&stage, &["tick"]);
    assert!(goal(&stage, "parked")["done_ready_at"].is_number());
    pefleet(&stage, &["accept", "parked"]);
    pefleet(&stage, &["tick"]);
    pefleet(&stage, &["tick"]);

    let log = read(&stage.home().join("pefleet.log"));
    assert!(!log.contains("crashed"), "{log}");
    // How many requests this version has sent
    for (id, status, sent) in [
        ("gate", "done", 1),
        ("sent-back", "gate", 1),
        ("parked", "done", 1),
        ("errand", "gate", 0),
        ("watched", "done", 1),
        ("declared", "done", 1),
        ("busy", "running", 0),
        ("behind", "running", 1),
    ] {
        let found = stage.count("calls.log", &format!("agent prompt pf-{id} "));
        assert_eq!(
            (goal(&stage, id)["status"].as_str(), found),
            (Some(status), sent),
            "{id}: {log}"
        );
    }
    let screen = read(&stage.stub.join("out/pf-sent-back"));
    assert_eq!(screen.matches("once more").count(), 1);
    assert_eq!(goal(&stage, "errand")["errands"][0]["result"], "done");
    assert!(goal(&stage, "watched")["errand"]["sent_at"].is_number());
    // What was before the update is not known.
    let found = run(&stage, "herdr", &["times", "--json"], "");
    let found = found.out.replace("NOW", "0");
    for (id, complete) in [("gate", false), ("busy", false), ("behind", true)] {
        let line = found.lines().map(serde_json::from_str::<Value>);
        let mut line = line.map(Result::unwrap).filter(|line| line["goal"] == id);
        assert_eq!(line.next().unwrap()["complete"], complete, "{id}");
    }
    // Only the goal that had not begun got a worker.
    assert_eq!(stage.count("calls.log", "agent start"), 1);
}

/// An older version did not write down where the work of a goal belongs. So nothing proves that it is merged, and
/// nobody waits for it either.
#[test]
fn done_goals_without_a_target_stay() {
    let stage = Stage::new();
    let repo = stage.dir.join("repo");
    repository(&repo);
    let base = run_git(&repo, &["rev-parse", "HEAD"]);
    let done = |id: &str| {
        let (place, branch) = (stage.dir.join(id), format!("pefleet/{id}"));
        let path = place.to_str().unwrap();
        run_git(&repo, &["worktree", "add", "-q", "-b", &branch, path]);
        commit(&place, &format!("{id}.txt"));
        run_git(&repo, &["merge", "-q", "--no-ff", "-m", "m", &branch]);
        json!({"id": id, "prompt": "x", "status": "done", "done_at": now() - 5, "branch": branch, "repo": repo,
            "worktree": place, "workdir": place, "base_commit": base, "base_ref": "main"})
    };
    let (old, mut older) = (done("old"), done("older"));
    older.as_object_mut().unwrap().remove("repo");
    older["target"] = "main".into();
    let mut new = done("new");
    new["target"] = "main".into();
    put(&stage, &json!([old, older, new]));
    let settings = "PEFLEET_WAIT_HUMAN=1 PEFLEET_TICK_SECS=1\n";
    write(&stage.home().join("pefleet.conf"), settings);
    pefleet(&stage, &["run"]);
    for (id, stays) in [("old", true), ("older", true), ("new", false)] {
        assert_eq!(stage.dir.join(id).exists(), stays, "{id}");
        let branches = run_git(&repo, &["branch", "--list", &format!("pefleet/{id}")]);
        assert_eq!(!branches.is_empty(), stays, "{id}");
    }
    goal(&stage, "old");
    goal(&stage, "older");
}
