//! Goals that end on the branch they started from, without GitHub

use serde_json::{Value, json};

use crate::common::{read, write};
use crate::scene::{Scene, play_on_one_terminal};

/// A goal with the pipeline `quick-trunk` at its gate, with one commit that is tested
fn at_the_gate(s: &Scene, id: &str) {
    // It looks for the review in the transcript, and there is none.
    s.extension("review/ran", "exit 0");
    s.run(&format!("add {id} {id} --pipeline quick-trunk"));
    s.behave(id, &format!("commit:{id}.txt"));
    s.run("tick");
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
