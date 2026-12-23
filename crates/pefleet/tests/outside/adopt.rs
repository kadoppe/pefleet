//! Taking over an agent that a person has started: only Herdr can hand one over. What `adopt` does without an agent is
//! in `parts/stories/adopt.rs`.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::common::{read, script, write};
use crate::scene::{Scene, play_only_on, play_outside_of_a_sandbox};

/// The branch feature/x with one commit, in a worktree beside the repository, steps for it, and the idle agent searcher
/// in the pane w90:p1 there. Gives back the worktree.
#[track_caller]
fn with_agent(s: &mut Scene) -> PathBuf {
    s.repository();
    s.extension("ci", "exit 0");
    let place = s.existing_work("feature/x");
    s.steps(&json!([
        {"name": "design", "prompt": "DESIGN"},
        {"name": "review", "type": "gate"},
        {"name": "impl", "prompt": "IMPL"},
        {"name": "split", "prompt": "SPLIT", "any_branch": true},
        {"name": "final", "type": "gate", "watch": ["ci"]},
    ]));
    s.agent_of_a_person("searcher", "w90:p1", &place);
    s.dir().join(place).canonicalize().unwrap()
}

/// The words that make the existing work the goal x at this step
fn adopt(at: &str, more: &str) -> String {
    format!("adopt x 'GOAL X' --steps-file steps.json --branch feature/x --at {at} {more}")
}

/// The same with the agent in the worktree
fn adopt_with(at: &str, place: &Path, agent: &str, more: &str) -> String {
    let place = place.display();
    adopt(at, &format!("--worktree {place} --agent {agent} {more}"))
}

/// An agent of a person in the pane w90:p1, with this status
fn agent(s: &Scene, name: &str, dir: &Path, status: &str) {
    let stub = &s.stage.stub;
    s.stage.agent(name, &format!("{status} 7"));
    write(&stub.join("cwd").join(name), dir.to_str().unwrap());
    write(&stub.join("out").join(name), "");
    write(&stub.join("pane").join(name), "w90:p1");
}

/// The agent ends, and its pane closes.
fn agent_exits(s: &Scene, name: &str) {
    for part in ["agents", "cwd", "out", "pane"] {
        let _ = fs::remove_file(s.stage.stub.join(part).join(name));
    }
}

/// A script that runs before each rename, with the pane and the new name. If it fails, so does the rename.
fn on_rename(s: &Scene, script: &str) {
    write(&s.stage.stub.join("on-rename"), script);
}

/// The same after the rename. If it fails, the answer is an error although the agent has the name.
fn after_rename(s: &Scene, script: &str) {
    write(&s.stage.stub.join("after-rename"), script);
}

fn renames(s: &Scene) -> usize {
    s.stage.count("calls.log", "agent rename")
}

fn is_in_queue(s: &Scene, id: &str) -> bool {
    let queue: Value = serde_json::from_str(&read(&s.stage.queue())).unwrap();
    queue["goals"]
        .as_array()
        .unwrap()
        .iter()
        .any(|goal| goal["id"] == id)
}

/// What a refusal must leave as it was: the queue, the names of the agents, the branches and the worktrees
fn world(s: &Scene) -> String {
    let mut agents = vec![];
    for part in ["agents", "pane"] {
        let dir = fs::read_dir(s.stage.stub.join(part)).unwrap();
        for entry in dir {
            let path = entry.unwrap().path();
            agents.push(format!("{} {}", path.display(), read(&path)));
        }
    }
    agents.sort();
    let queue = read(&s.stage.queue());
    let refs = s.git("for-each-ref");
    let worktrees = s.git("worktree list");
    format!("{queue}\n{}\n{refs}\n{worktrees}", agents.join("\n"))
}

/// pefleet has to refuse the command, say why, rename nothing and leave everything as it was.
#[track_caller]
fn refused(s: &Scene, why: &str, line: &str) -> String {
    let (before, renamed) = (world(s), renames(s));
    let said = s.refused(line);
    assert!(said.contains(why), "pefleet {line}: no {why:?} in: {said}");
    assert_eq!(world(s), before, "pefleet {line} has changed something");
    assert_eq!(renames(s), renamed, "pefleet {line} has renamed an agent");
    assert!(!s.home().join("queue.json.lock").exists(), "{line}");
    said
}

#[test]
fn adopt_refuses_an_agent_that_it_cannot_take() {
    play_only_on("herdr", |s| {
        let place = with_agent(s);
        let take = |agent: &str, more: &str| adopt_with("impl", &place, agent, more);
        let why = "cannot find the agent nobody: agent_not_found";
        refused(s, why, &take("nobody", ""));
        refused(s, "only Herdr", &take("searcher", "--backend rex"));
        refused(s, "only Herdr", &take("searcher", "--backend tmux"));
        s.set("PEFLEET_BACKEND", "rex");
        refused(s, "only Herdr", &take("searcher", ""));
        s.set("PEFLEET_BACKEND", "herdr");
        s.set("PEFLEET_AGENT_KIND", "codex");
        let alone = adopt(
            "impl",
            &format!("--worktree {} --backend tmux", place.display()),
        );
        refused(s, "workers in tmux need Claude Code", &alone);
        s.set("PEFLEET_AGENT_KIND", "claude");
        // The same for a goal that names its agent
        let named = adopt(
            "impl",
            &format!(
                "--worktree {} --backend tmux --agent-kind codex",
                place.display()
            ),
        );
        refused(s, "workers in tmux need Claude Code", &named);

        for status in ["working", "blocked", "unknown"] {
            agent(s, "searcher", &place, status);
            let why = format!("the agent searcher is not free (status: {status})");
            refused(s, &why, &take("searcher", ""));
        }
        let elsewhere = "the agent searcher does not work in the worktree";
        agent(s, "searcher", &s.dir(), "idle");
        refused(s, elsewhere, &take("searcher", ""));
        let inner = place.join("inner");
        s.git(&format!("worktree add -q -b inner {}", inner.display()));
        agent(s, "searcher", &inner, "idle");
        refused(s, elsewhere, &take("searcher", ""));
        write(&s.stage.stub.join("cwd/searcher"), "");
        refused(s, elsewhere, &take("searcher", ""));

        agent(s, "searcher", &place, "idle");
        s.stage.agent("pf-x", "idle 1");
        write(&s.stage.stub.join("pane/pf-x"), "w91:p1");
        refused(
            s,
            "there is an agent named pf-x already",
            &take("searcher", ""),
        );
        let alone = adopt("impl", &format!("--worktree {}", place.display()));
        refused(s, "take it over with --agent pf-x", &alone);
        agent_exits(s, "pf-x");

        s.run("add y Y");
        agent_exits(s, "searcher");
        agent(s, "pf-y", &place, "idle");
        refused(
            s,
            "the agent w90:p1 is the worker of the goal y",
            &take("w90:p1", ""),
        );
    });
}

#[test]
fn adopt_gives_the_name_back_if_the_queue_cannot_be_written() {
    play_only_on("herdr", |s| {
        let place = with_agent(s);
        on_rename(s, "exit 1");
        let before = world(s);
        let said = s.refused(&adopt_with("impl", &place, "searcher", ""));
        let why = "cannot rename the agent searcher: rename_failed";
        assert!(said.contains(why), "{said}");
        assert_eq!(world(s), before);
        assert!(!s.home().join("queue.json.lock").exists());
        agent_exits(s, "searcher");

        // The queue is gone while the agent is being renamed, and back for the way back.
        let (queue, aside) = (s.stage.queue(), s.stage.dir.join("aside"));
        let (queue, aside) = (queue.display(), aside.display());
        on_rename(
            s,
            &format!(
                "case \"$2\" in pf-x) mv '{queue}' '{aside}' ;; *) mv '{aside}' '{queue}' ;; esac"
            ),
        );
        for name in ["searcher", "w90:p1"] {
            agent(s, name, &place, "idle");
            let (before, renamed) = (world(s), renames(s));
            let said = s.refused(&adopt_with("impl", &place, name, ""));
            assert!(said.contains("so nothing was changed"), "{said}");
            assert_eq!(world(s), before);
            assert_eq!(renames(s), renamed + 2, "there and back");
            agent_exits(s, name);
        }

        agent(s, "searcher", &place, "idle");
        on_rename(s, &format!("[ \"$2\" = pf-x ] && mv '{queue}' '{aside}'"));
        let said = s.refused(&adopt_with("impl", &place, "searcher", ""));
        for part in [
            "(rename_failed)",
            "the pane w90:p1 is still called pf-x",
            "herdr agent rename w90:p1 searcher",
        ] {
            assert!(said.contains(part), "no {part:?} in: {said}");
        }
        // That agent can still be taken over.
        fs::rename(s.stage.dir.join("aside"), s.stage.queue()).unwrap();
        fs::remove_file(s.stage.stub.join("on-rename")).unwrap();
        s.run(&adopt_with("impl", &place, "pf-x", ""));
        assert_eq!(s.status("x"), "waiting");
    });
}

#[test]
fn adopt_finds_out_whether_a_rename_without_an_answer_has_happened() {
    play_only_on("herdr", |s| {
        let place = with_agent(s);
        after_rename(s, "exit 1");
        s.run(&adopt_with("impl", &place, "searcher", ""));
        assert_eq!(s.status("x"), "waiting");
        assert!(s.stage.stub.join("agents/pf-x").exists());
        s.run("rm x");
        agent_exits(s, "pf-x");

        agent(s, "searcher", &place, "idle");
        let down = s.stage.stub.join("down");
        after_rename(s, &format!("touch '{}'; exit 1", down.display()));
        let said = s.refused(&adopt_with("impl", &place, "searcher", ""));
        for part in [
            "It is unknown whether",
            "herdr agent rename w90:p1 searcher",
        ] {
            assert!(said.contains(part), "no {part:?} in: {said}");
        }
        assert!(!is_in_queue(s, "x"));
        fs::remove_file(down).unwrap();
        fs::remove_file(s.stage.stub.join("after-rename")).unwrap();
        let said = s.refused(&adopt_with("impl", &place, "searcher", ""));
        assert!(said.contains("use --agent pf-x"), "{said}");
        s.run(&adopt_with("impl", &place, "pf-x", ""));
    });
}

/// Where the worker works, where a new one would start, where the base comes from, and where the queue is
#[test]
fn adopt_looks_at_subdirectories_and_finds_the_queue_from_inside_the_worktree() {
    play_outside_of_a_sandbox(|s| {
        // Only Herdr hands over an agent. Outside of a sandbox, the test plays on the first terminal.
        assert_eq!(s.terminal, "herdr");
        let place = with_agent(s);
        let side = s.stage.dir.join("side");
        s.git("branch side");
        s.git(&format!("worktree add -q {} side", side.display()));
        fs::create_dir(place.join("only-here")).unwrap();
        let cwd = format!(
            "--worktree {} --cwd {}/only-here",
            place.display(),
            place.display()
        );
        refused(
            s,
            "there is no only-here in the main checkout",
            &adopt("impl", &cwd),
        );
        fs::create_dir(side.join("new")).unwrap();
        let cwd = format!(
            "--worktree {} --cwd {}/new",
            place.display(),
            side.display()
        );
        refused(
            s,
            "does not exist in the worktree: new",
            &adopt("impl", &cwd),
        );

        agent(s, "searcher", &place.join("sub"), "idle");
        write(&place.join("junk"), "");
        // The base comes from the main checkout, not from the one in --cwd.
        let cwd = format!("--cwd {}", side.display());
        let said = s.run(&adopt_with("impl", &place, "searcher", &cwd));
        for part in ["meant for main", "(has uncommitted changes)"] {
            assert!(said.contains(part), "no {part:?} in: {said}");
        }
        assert_eq!(s.goal("x")["workdir"], json!(place.join("sub")));
        s.run("rm x");
        agent_exits(s, "pf-x");

        // A person who is in the worktree, and has not said where the queue is
        s.set("PEFLEET_HOME", "");
        s.run("init");
        let home = s.dir().join(".pefleet");
        fs::create_dir_all(home.join("extensions")).unwrap();
        script(&home.join("extensions/ci"), "#!/usr/bin/env bash\nexit 0\n");
        let below = place.join("below");
        fs::create_dir(&below).unwrap();
        // Relative paths start where the person is.
        let line = "adopt x X --steps-file ../../../repo/steps.json --branch feature/x --at impl --worktree ..";
        let said = s.run_in(&below, line);
        let shown = format!("worktree  {}", place.display());
        for part in [shown.as_str(), "To go back: pefleet rm x"] {
            assert!(said.contains(part), "no {part:?} in: {said}");
        }
        let queue: Value = serde_json::from_str(&read(&home.join("queue.json"))).unwrap();
        let x = &queue["goals"][0];
        assert_eq!(
            (&x["cwd"], &x["worktree"]),
            (&json!(s.dir()), &json!(place))
        );
    });
}

#[test]
fn the_agent_of_a_goal_that_was_cleaned_up_gets_nothing_more() {
    play_only_on("herdr", |s| {
        let place = with_agent(s);
        s.run(&adopt_with("final", &place, "searcher", ""));
        s.run("approve x");
        s.run("clean x");
        s.run("reset x");
        s.run("tick");
        assert_eq!(s.status("x"), "park");
        let why = s.goal("x")["park_reason"].as_str().unwrap().to_string();
        assert!(why.contains("its worktree was removed"), "{why}");
        assert_eq!(s.prompts("x"), 0);
        s.try_run("continue x");
        assert_eq!(s.status("x"), "park");
        assert_eq!(s.prompts("x"), 0);

        agent_exits(s, "pf-x");
        s.run("continue x");
        s.run("tick");
        assert_eq!(s.status("x"), "running");
        let started = read(&s.stage.stub.join("cwd/pf-x"));
        assert_eq!(started.trim(), s.worktree("x").to_str().unwrap());
    });
}

#[test]
fn an_adopted_agent_goes_on_after_approve_and_after_reject() {
    play_only_on("herdr", |s| {
        let place = with_agent(s);
        s.set("PEFLEET_WORKTREE_SETUP", "touch ran-setup");
        let said = s.run(&adopt_with("review", &place, "searcher", ""));
        let back = format!("\nTo go back: PEFLEET_SANDBOX={} ", s.stage.dir.display());
        let undo = " pefleet rm x, then: herdr agent rename pf-x searcher\n";
        for part in ["Adopted x at 2/5 review (gate)", back.as_str(), undo] {
            assert!(said.contains(part), "no {part:?} in: {said}");
        }
        assert_eq!(s.prompts("x"), 0);
        assert!(!s.stage.stub.join("agents/searcher").exists());
        let x = s.goal("x");
        let found = [
            &x["pane"],
            &x["agent"],
            &x["backend"],
            &x["workdir"],
            &x["workspace"],
        ];
        let expected = [
            json!("w90:p1"),
            json!("pf-x"),
            json!("herdr"),
            json!(place),
            Value::Null,
        ];
        assert_eq!(found, expected.each_ref());
        assert_eq!(x["adopted"]["agent"]["name"], "searcher");
        let gates: Value = serde_json::from_str(&s.run("gates")).unwrap();
        assert_eq!(gates["commit"], json!(s.tip("feature/x")));

        s.run("tick");
        assert_eq!(s.prompts("x"), 0, "nothing is sent at the gate");
        s.behave("x", "commit:new.txt");
        s.run("approve x");
        s.run("tick");
        assert_eq!(s.status("x"), "running");
        let request = s.last_request("x");
        for part in ["GOAL X", "IMPL"] {
            assert!(request.contains(part), "no {part:?} in: {request}");
        }
        assert!(place.join("new.txt").exists());
        s.behave("x", "done");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("x"), "gate");
        assert_eq!(s.opened(), 0);
        assert!(!place.join("ran-setup").exists());
        assert_eq!(
            s.goal("x")["reached"]["final"]["commit"],
            json!(s.tip("feature/x"))
        );

        // Sent back from the first gate, the same agent does the first step again.
        s.run("rm x");
        s.run(&adopt_with("review", &place, "pf-x", ""));
        s.behave("x", "working");
        s.run("reject x 'More detail'");
        s.run("tick");
        assert_eq!(s.status("x"), "running");
        let request = s.last_request("x");
        for part in ["More detail", "GOAL X", "DESIGN"] {
            assert!(request.contains(part), "no {part:?} in: {request}");
        }
        s.finish("x");
        s.run("tick");
        assert_eq!(s.status("x"), "gate");
        assert_eq!(s.opened(), 0);
    });
}

#[test]
fn an_adopted_agent_without_a_name_is_taken_by_its_pane() {
    play_only_on("herdr", |s| {
        let place = with_agent(s);
        agent_exits(s, "searcher");
        agent(s, "w90:p1", &place, "idle");
        let said = s.run(&adopt_with("impl", &place, "w90:p1", ""));
        assert!(said.contains("herdr agent rename pf-x --clear"), "{said}");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.opened(), 0);
        assert_eq!(s.step("x"), "4/5 split");
    });
}

#[test]
fn an_adopted_agent_that_is_parked_goes_on_with_what_it_is_told() {
    play_only_on("herdr", |s| {
        let place = with_agent(s);
        let park = "--park 'waits for an answer'";
        let said = s.run(&adopt_with("impl", &place, "searcher", park));
        assert!(said.contains("card --goal x --commit"), "{said}");
        assert!(s.run("list").contains("waits for an answer"));
        s.run("tick");
        assert_eq!(s.status("x"), "park");
        assert_eq!(s.prompts("x"), 0);
        let said = s.refused("accept x");
        assert!(said.contains("has not been given this step"), "{said}");
        assert_eq!(s.status("x"), "park");

        s.behave("x", "working");
        s.run("continue x 'Use the first one'");
        s.run("tick");
        assert_eq!(s.status("x"), "running");
        assert_eq!(s.prompts("x"), 1);
        let request = s.last_request("x");
        for part in ["IMPL", "Use the first one"] {
            assert!(request.contains(part), "no {part:?} in: {request}");
        }
        s.edit("x", "started_at", json!(0));
        s.run("tick");
        assert_eq!(s.status("x"), "park");
        s.finish("x");
        s.run("accept x");
        assert_eq!(s.step("x"), "4/5 split");
    });
}

#[test]
fn errands_that_were_tried_before_the_adoption_are_not_sent_again() {
    play_only_on("herdr", |s| {
        let place = with_agent(s);
        s.set("PEFLEET_WATCH_SECS", "0");
        s.extension("ci", "printf 'conflict:a=b c\\nMerge main\\n'; exit 10");
        let asked = "--asked 'ci= conflict:a=b c' --asked 'ci=conflict:a=b c' --asked ci=other";
        s.run(&adopt_with("final", &place, "searcher", asked));
        assert_eq!(s.goal("x")["errands"].as_array().unwrap().len(), 2);
        s.run("tick");
        s.run("tick");
        assert_eq!(s.prompts("x"), 0);
        assert_eq!(s.notices(), 1);

        s.extension("ci", "printf 'ci:1\\nThe build fails\\n'; exit 10");
        s.run("tick");
        assert_eq!(s.prompts("x"), 1);
        let request = s.last_request("x");
        for part in ["> GOAL X", "The build fails"] {
            assert!(request.contains(part), "no {part:?} in: {request}");
        }
        s.run("tick");
        s.run("reject x More --to impl");
        s.behave("x", "working");
        s.run("tick");
        let request = s.last_request("x");
        assert!(request.contains("IMPL"), "{request}");
        let before = "still working on the errand";
        assert!(
            !request.contains(before),
            "an errand from before: {request}"
        );
    });
}

/// The daemon does not start a worker of its own for the goal, and sends it its step once.
#[test]
fn adopt_while_a_daemon_runs() {
    play_only_on("herdr", |s| {
        let place = with_agent(s);
        s.set("PEFLEET_WAIT_HUMAN", "1");
        s.steps(&json!([
            {"name": "design", "prompt": "write a design note"},
            {"name": "review", "type": "gate"},
        ]));
        s.run("add g G --steps-file steps.json");
        let _daemon = s.daemon();
        s.wait_until("g is at its gate", || s.status("g") == "gate");
        s.steps(&json!([{"name": "impl", "prompt": "IMPL"}, {"name": "final", "type": "gate"}]));
        // Rounds wait for the queue meanwhile.
        on_rename(s, "sleep 1");
        s.behave("x", "working");
        s.run(&adopt_with("impl", &place, "searcher", ""));
        s.wait_until("x runs", || s.status("x") == "running");
        s.finish("x");
        s.wait_until("x is at its gate", || s.status("x") == "gate");
        assert_eq!(s.prompts("x"), 1);
        assert_eq!(s.opened(), 1, "only for the other goal");
    });
}

#[test]
fn of_two_who_take_over_one_agent_at_once_one_gets_it() {
    play_only_on("herdr", |s| {
        let place = with_agent(s);
        on_rename(s, "sleep 0.5");
        let x = adopt_with("impl", &place, "w90:p1", "");
        let y = x.replace("adopt x", "adopt y");
        let mut both = [s.in_background(&x), s.in_background(&y)];
        let won = both
            .iter_mut()
            .map(|one| one.ends())
            .filter(|code| *code == Some(0))
            .count();
        assert_eq!(won, 1);
        let queue: Value = serde_json::from_str(&read(&s.stage.queue())).unwrap();
        let goals = queue["goals"].as_array().unwrap();
        assert_eq!(goals.len(), 1);
        assert_eq!(renames(s), 1);
        let id = goals[0]["id"].as_str().unwrap();
        assert!(s.stage.stub.join(format!("agents/pf-{id}")).exists());
    });
}

#[test]
fn a_signal_between_the_rename_and_the_queue_does_not_stop_adopt() {
    play_only_on("herdr", |s| {
        let place = with_agent(s);
        let renaming = s.stage.dir.join("renaming");
        on_rename(s, &format!("touch '{}'; sleep 1", renaming.display()));
        let mut adopt = s.in_background(&adopt_with("impl", &place, "searcher", ""));
        s.wait_until("the agent is being renamed", || renaming.exists());
        adopt.signal(libc::SIGTERM);
        adopt.ends();
        assert!(s.stage.stub.join("agents/pf-x").exists());
        assert_eq!(s.status("x"), "waiting");
    });
}
