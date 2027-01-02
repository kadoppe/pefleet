//! Goals that end on the branch they started from, without GitHub

use serde_json::{Value, json};

use crate::common::{read, write};
use crate::scene::{Scene, play_on_one_terminal};

mod release_after;
mod repair;

/// A goal with the pipeline `quick-trunk` at its gate, with one commit that is tested
fn at_the_gate(s: &Scene, id: &str) {
    // It looks for the review in the transcript, and there is none.
    s.extension("review/ran", "exit 0");
    s.run(&format!("add {id} {id} --pipeline quick-trunk"));
    s.behave(id, &format!("commit:{id}.txt"));
    s.run("tick");
    through_suite(s, id);
}

/// The worker of a goal has finished `impl`. From there to the gate, with a record that all tests passed
fn through_suite(s: &Scene, id: &str) {
    s.behave(id, "working");
    s.run("tick");
    assert_eq!(s.step(id), "2/4 suite");
    assert!(s.last_request(id).contains("Run all tests"));
    let tested = s.tip(&format!("pefleet/{id}"));
    write(&s.goal_dir(id).join("suite.md"), "make test");
    write(&s.goal_dir(id).join("tested"), &tested);
    s.finish(id);
    s.run("tick");
    assert_eq!(s.step(id), "3/4 await-review");
}

#[test]
fn quick_trunk_lands_after_the_approval_and_never_pushes() {
    play_on_one_terminal(|s| {
        s.repository();
        at_the_gate(s, "a");
        s.git("init -q --bare ../remote.git");
        // Absolute, so that a push from the worktree would get there
        let remote = s.dir().with_file_name("remote.git");
        s.git(&format!("remote add origin '{}'", remote.display()));
        let before = s.tip("main");
        s.run("tick");
        assert_eq!(s.tip("main"), before, "nobody has approved it yet");

        s.run("add next N --after a");
        s.behave("next", "working");
        s.run("approve a");
        s.run("tick");
        assert_eq!(s.step("a"), "4/4 land");
        assert_eq!(s.tip("main"), before);
        let request = s.last_request("a");
        assert!(request.contains("git merge --ff --no-edit \"refs/heads/main\""));
        assert!(request.contains("Do not push"));
        assert!(request.contains("What was approved needs no further review"));
        assert!(request.contains("after the tests have passed goes into `"));
        assert!(request.contains("/goals/a/notes.md`"));
        assert_eq!(s.status("next"), "pending");

        s.finish("a");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
        assert_eq!(s.tip("main"), s.tip("pefleet/a"));
        assert!(s.dir().join("a.txt").exists());
        let landed = "CHECK a: trunk/land: main moved from";
        assert!(s.log().contains(landed));
        assert_eq!(s.git("-C ../remote.git for-each-ref"), "");

        s.run("tick");
        assert_eq!(s.status("next"), "running");
        let next = s.goal("next");
        assert_eq!(next["base_commit"], s.tip("main"), "it has what landed");
        assert_eq!(next["target"], "main");
    });
}

#[test]
fn a_goal_that_nobody_looks_at_again_goes_back_to_its_gate_and_lets_others_land() {
    play_on_one_terminal(|s| {
        // Cleaning up stops after this time, and here it has to get to the end also on a busy computer.
        s.set("PEFLEET_TICK_SECS", "60");
        s.repository();
        for id in ["a", "b"] {
            at_the_gate(s, id);
            // So short that it has passed in the next round
            let mut steps = s.goal(id)["steps"].clone();
            steps[3]["gate_again_min"] = json!(0.01);
            s.edit(id, "steps", steps);
        }
        // What the worker does while it lands, with a record that all tests passed after that
        let land = |id: &str, git: &str| {
            s.git(&format!("-C ../repo.worktrees/{id} {git}"));
            let tested = s.tip(&format!("pefleet/{id}"));
            write(&s.goal_dir(id).join("tested"), &tested);
            s.finish(id);
            s.run("tick");
        };
        s.behave("a", "commit:more.txt");
        s.run("approve a");
        s.run("approve b");
        s.run("tick");
        s.behave("b", "working");
        land("a", "status");
        assert_eq!(
            (s.status("a"), s.step("a")),
            ("park".into(), "4/4 land".into())
        );
        assert_eq!(s.status("b"), "waiting", "a still has the resources");

        // Somebody adds to it, and tries `accept` without having seen that.
        s.git("-C ../repo.worktrees/a mv more.txt other.txt");
        s.git("-C ../repo.worktrees/a commit -q -m 'another name'");
        let added = s.tip("pefleet/a");
        write(&s.goal_dir("a").join("tested"), &added);
        assert!(s.refused("accept a").contains("other.txt"));

        s.run("tick");
        assert_eq!(
            (s.status("a"), s.step("a")),
            ("gate".into(), "3/4 await-review".into())
        );
        assert_eq!(s.step("b"), "4/4 land");
        assert_eq!(s.status("b"), "running", "the same round goes on with it");
        let why = "look again (trunk/land): Look again, ";
        assert!(s.run("list").contains(why), "{}", s.run("list"));
        let gate: Value = serde_json::from_str(&s.run("gates")).unwrap();
        assert_eq!(gate["look"]["check"], "trunk/land");
        assert!(gate["look"]["text"].as_str().unwrap().contains("other.txt"));
        assert_eq!(gate["commit"], *added.trim(), "with what the worker added");
        assert!(s.refused("accept a").contains("use approve or reject"));

        land("b", "status");
        assert!(s.has_left("b"), "{}", s.log());
        assert!(!s.worktree("b").exists() && !s.has_branch("pefleet/b"));

        // The approval is also for what the worker had added, so nobody has to look a second time.
        s.behave("a", "working");
        s.run("approve a");
        s.run("tick");
        land("a", "merge -q --no-edit main");
        assert!(s.has_left("a"), "{}", s.log());
        assert_eq!(s.tip("main"), read(&s.goal_dir("a").join("tested")));
        for file in ["a.txt", "b.txt", "other.txt"] {
            assert!(s.dir().join(file).exists(), "{file}");
        }
    });
}

/// pefleet looks at the branch, somebody commits, and then pefleet writes that the gate is open. The approval is for the
/// commit that was seen, so the landing notices the other one.
#[test]
fn what_is_committed_while_a_gate_opens_does_not_land_unseen() {
    for way in ["conditions", "verdict", "cli"] {
        play_on_one_terminal(|s| {
            s.repository();
            s.extension("gate/agrees", "echo fine");
            let mut gate = json!({"name": "look", "type": "gate"});
            if way == "conditions" {
                gate["approve_if"] = json!(["gate/agrees"]);
            }
            s.steps(&json!([
                {"name": "impl", "prompt": "I"},
                gate,
                {"name": "land", "prompt": "L", "checks": ["trunk/land"]},
            ]));
            s.run("add a A --steps-file steps.json");
            s.behave("a", "commit:a.txt");
            s.run("tick");
            s.behave("a", "working");
            let (main, seen) = (s.tip("main"), s.tip("pefleet/a"));

            let commit = format!(
                "(cd '{}' && echo later > later.txt && git add later.txt && git commit -q -m later)",
                s.worktree("a").display()
            );
            // Right after git has said where the branch is
            let after = format!("git \"$@\"; {commit}; exit 0");
            let branch = "refs/heads/pefleet/a^{commit}";
            match way {
                // The last question before the answer is written. The branch comes before it.
                "conditions" => s.before_git("--untracked-files=normal", 1, &commit),
                "verdict" => {
                    s.run("tick");
                    let gate: Value = serde_json::from_str(&s.run("gates")).unwrap();
                    let mut verdict = json!({"verdict": "approve"});
                    for key in ["goal", "gate", "since", "commit"] {
                        verdict[key] = gate[key].clone();
                    }
                    let file = s.home().join("verdicts/v.json");
                    write(&file, &verdict.to_string());
                    s.before_git(branch, 1, &after);
                }
                _ => {
                    s.run("tick");
                    s.before_git(branch, 1, &after);
                    s.run("approve a");
                }
            }
            s.run("tick");
            assert_eq!(s.step("a"), "3/3 land", "{way}: {}", s.log());
            let via = s.goal("a")["approvals"][0]["via"].clone();
            assert!(via.as_str().unwrap().starts_with(way), "{via}");
            assert_eq!(s.goal("a")["reached"]["land"]["commit"], *seen.trim());
            let later = s.tip("pefleet/a");
            assert_ne!(later, seen, "{way}: nobody has committed");

            write(&s.goal_dir("a").join("tested"), &later);
            s.finish("a");
            s.run("tick");
            assert_eq!(s.status("a"), "park", "{way}");
            let history = read(&s.home().join("history.jsonl"));
            let last: Value = serde_json::from_str(history.lines().last().unwrap()).unwrap();
            assert_eq!(last["park_reason_code"], "changes_after_approval");
            assert!(!history.contains("later.txt"));
            let why = "the worker changed more than the conflicts: later.txt";
            assert!(s.log().contains(why), "{way}: {}", s.log());
            assert_eq!(s.tip("main"), main, "{way}");
        });
    }
}

/// Let the worker of a goal merge main and finish the step `land`.
fn finish_landing(s: &Scene, id: &str) {
    s.git(&format!(
        "-C ../repo.worktrees/{id} merge -q --no-edit main"
    ));
    write(
        &s.goal_dir(id).join("tested"),
        &s.tip(&format!("pefleet/{id}")),
    );
    s.finish(id);
    s.run("tick");
}

#[test]
fn a_goal_that_has_started_from_rejected_work_says_so_and_the_command_it_names_lets_both_land() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_TICK_SECS", "60");
        s.repository();
        at_the_gate(s, "a");
        let rejected = s.tip("pefleet/a");
        s.run("add b b --pipeline quick-trunk --after a@await-review");
        s.behave("b", "commit:b.txt");
        s.run("tick");
        assert_eq!(s.goal("b")["base_commit"], *rejected.trim());
        assert!(!s.run("list").contains("rejected later"));

        s.behave("a", "working");
        s.run("reject a again --to impl");
        through_suite(s, "b");
        let note =
            "it started from work of a that was rejected later. Better approve it when a is done";
        assert!(s.run("list").contains(note), "{}", s.run("list"));
        assert!(s.run("state").contains(note), "{}", s.run("state"));
        let told = format!("GATE b: waiting for a person at 3/4 await-review ({note})");
        assert!(s.log().contains(&told), "{}", s.log());

        // Approved all the same
        let before = s.tip("main");
        assert!(s.run("approve b").contains("rejected later"));
        s.run("tick");
        finish_landing(s, "b");
        assert_eq!(s.status("b"), "park");
        assert_eq!(s.tip("main"), before);
        let way = "pefleet reject b \"Fit your work to the new a\" --to impl";
        let list = s.run("list");
        assert!(list.contains("this goal started from a"), "{list}");
        assert!(list.contains(way), "{list}");

        // What it names frees the resources, so that the other one gets on.
        s.run("reject b fit --to impl");
        s.git("-C ../repo.worktrees/a commit -q --allow-empty -m repaired");
        s.finish("a");
        s.run("tick");
        through_suite(s, "a");
        s.run("approve a");
        s.run("tick");
        finish_landing(s, "a");
        assert_eq!(s.tip("main"), s.tip("pefleet/a"), "{}", s.log());

        s.finish("b");
        s.run("tick");
        through_suite(s, "b");
        assert!(!s.run("list").contains("rejected later"));
        s.run("approve b");
        s.run("tick");
        finish_landing(s, "b");
        assert!(s.has_left("b"), "{}", s.log());
        assert!(s.dir().join("b.txt").exists());
    });
}

#[test]
fn permission_timeout_returns_only_an_idle_attempt_to_review() {
    crate::scene::play(|s| {
        s.repository();
        at_the_gate(s, "a");
        s.run("approve a");
        s.run("tick");
        let parked = |token: &str| {
            s.replies(
                "a",
                &format!("PEFLEET_NEED_HUMAN: {token} permission-timeout-before-start"),
                "idle 99",
            );
            s.run("tick");
            assert_eq!(s.status("a"), "park");
            format!("back-to-gate a --idle {token}")
        };
        let return_to_gate = |command: &str| {
            let approved = s.goal("a")["approvals"].as_array().unwrap().last().unwrap()["at"]
                .as_i64()
                .unwrap();
            s.wait_until("a distinct gate stop", || crate::common::now() > approved);
            s.run(command);
        };
        let first = parked(s.token("a").trim());
        s.run("add b B --resources suite");
        s.run("add c C --after b");
        s.behave("b", "working");
        s.run("tick");
        assert_eq!(s.status("b"), "pending");
        let list = s.run("list");
        assert!(
            list.contains("1 directly waiting")
                && list.contains("automatic permission review timed out"),
            "{list}"
        );
        let inbox = s.run("inbox");
        assert!(
            inbox.contains("1 directly waiting") && inbox.contains("suite"),
            "{inbox}"
        );
        let pane = s.goal("a")["pane"].as_str().unwrap().to_string();
        s.refused(&first);
        let processes = |busy: bool| {
            if s.terminal == "tmux" {
                // Keep the session PID in the agent list, as fake-tmux does without procinfo.
                let pid = format!("900{}", pane.trim_start_matches('%'));
                let mut table = format!("{pid} 1 {pid} S+\n");
                if busy {
                    table.push_str(&format!("200 {pid} 200 S\n"));
                }
                write(&s.stage.stub.join("ps"), &table);
            } else {
                s.stage.processes(&pane, busy.then_some("S"));
            }
        };
        processes(true);
        let why = s.refused(&first);
        assert!(why.contains("command"), "{why}");
        s.run("tick");
        assert_eq!(s.status("b"), "pending");
        processes(false);
        s.stage.agent("pf-a", "blocked 101");
        s.refused(&first);
        s.stage.agent("pf-a", "idle 102");
        let dirty = s.worktree("a").join("a.txt");
        let original = read(&dirty);
        write(&dirty, "unfinished");
        s.refused(&first);
        write(&dirty, &original);
        if s.terminal == "herdr" {
            s.agent_is_now("a", "pf-a", "moved");
            assert!(s.refused(&first).contains("process group"));
            s.agent_is_now("a", "pf-a", &pane);
        }
        return_to_gate(&first);
        s.run("tick");
        assert_eq!(s.status("b"), "running");
        assert_eq!(s.status("a"), "gate");
        assert!(s.run("list").contains("review route"));
        s.run("approve a");
        s.run("tick");
        assert_eq!(s.status("a"), "waiting");
        s.finish("b");
        s.run("tick");
        assert_eq!(s.status("a"), "running");
        let second = parked(s.token("a").trim());
        assert_ne!(first, second);
        s.refused(&first);
        assert_eq!(s.status("a"), "park");
        s.git("commit -q --allow-empty -m moved");
        return_to_gate(&second);
        s.run("approve a");
        s.run("tick");
        assert!(s.last_request("a").contains("git merge --ff"));
        s.finish("a");
        s.run("tick");
        assert_ne!(s.tip("pefleet/a"), s.tip("main"));
        assert_ne!(s.status("a"), "done");
        s.git("-C ../repo.worktrees/a merge -q --no-edit main");
        write(&s.goal_dir("a").join("tested"), &s.tip("pefleet/a"));
        s.finish("a");
        let tested = s.tip("pefleet/a");
        s.run("tick");
        assert_eq!(s.tip("main"), tested);
    });
}

#[test]
fn permission_timeout_survives_restart_and_fits_a_narrow_inbox() {
    play_on_one_terminal(|s| {
        s.repository();
        at_the_gate(s, "a");
        s.run("approve a");
        s.run("tick");
        let token = s.token("a");
        s.replies(
            "a",
            &format!(
                "PEFLEET_NEED_HUMAN: {} permission-timeout-before-start",
                token.trim()
            ),
            "idle 99",
        );
        s.run("add b B --resources suite,land");
        s.run("add c C --after b");
        for _ in 0..2 {
            s.run("run");
            assert_eq!(s.status("a"), "park");
            assert_eq!(s.status("b"), "pending");
        }
        let (mut screen, _view) = s.narrow_inbox();
        screen.wait_for(crate::common::pty::BEGIN);
        let list = screen.screen();
        assert!(
            list.lines().any(|row| row.contains("permTO")
                && row.contains("1 direct")
                && row.contains('a')
                && row.trim_end().ends_with('s')),
            "{list}"
        );
    });
}

#[test]
fn a_changed_merge_needs_a_tested_commit_before_it_lands() {
    play_on_one_terminal(|s| {
        s.repository();
        at_the_gate(s, "a");
        write(&s.dir().join("incoming"), "another goal");
        s.git("add incoming");
        s.git("commit -q -m incoming");
        let target = s.tip("main");
        s.run("approve a");
        s.run("tick");
        assert!(s.last_request("a").contains("compare the tree IDs"));
        s.git("-C ../repo.worktrees/a merge -q --no-edit main");
        let merged = s.tip("pefleet/a");
        s.finish("a");
        s.run("tick");
        assert_eq!(s.tip("main"), target);
        assert!(s.last_request("a").contains("no record"));
        write(&s.goal_dir("a").join("tested"), &merged);
        s.finish("a");
        s.run("tick");
        assert_eq!(s.tip("main"), merged);
        assert!(s.dir().join("incoming").exists());
        assert!(s.log().contains("suite/ran"));
    });
}
