//! Exercise the operator's example with a local target and a scripted worker.

use super::at_the_gate;
use crate::common::{read, root, write};
use crate::scene::{Scene, play_on_one_terminal};
use serde_json::{Value, json};

fn recipe(s: &Scene) -> String {
    let path = root().join("claude-plugin/skills/operate/release.md");
    let text = read(&path);
    let block = |language| {
        text.split_once(&format!("```{language}\n"))
            .unwrap()
            .1
            .split_once("\n```")
            .unwrap()
            .0
    };
    let steps: Value = serde_json::from_str(block("json")).unwrap();
    assert_eq!(steps.as_array().unwrap().len(), 2);
    let request = s.dir().with_file_name("request");
    write(&request.join("steps.json"), block("json"));
    write(
        &request.join("brief"),
        &format!("a,b on main from {}\n{}", s.tip("main"), block("text")),
    );
    block("sh")
        .strip_prefix("pefleet ")
        .unwrap()
        .replace('"', "'") // Scene understands single quotes.
        .replace("${request_dir:?}", request.to_str().unwrap())
}

#[test]
fn a_finished_dependency_can_still_be_absent_from_the_target() {
    play_on_one_terminal(|s| {
        s.repository();
        s.run("add a A");
        s.behave("a", "commit:a.txt");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
        assert_ne!(s.tip("main"), s.tip("pefleet/a"));
        assert_ne!(s.git("merge-base main pefleet/a"), s.tip("pefleet/a"));
        s.run("add b B");
        let add = recipe(s);
        s.run(&add);
        s.run("done b");
        s.behave("proposal", "human");
        s.run("tick");
        assert_eq!(s.goal("proposal")["base_commit"], s.tip("main"));
        assert!(!s.worktree("proposal").join("a.txt").exists());
        assert!(
            s.last_request("proposal")
                .contains("git merge-base --is-ancestor")
        );
        s.run("tick");
        assert_eq!(s.status("proposal"), "park");
        assert!(!s.run("gates").contains("release-decision"));
    });
}

#[test]
fn one_decision_survives_restart_and_cleanup_without_waiting_for_later_work() {
    play_on_one_terminal(|s| {
        s.repository();
        s.set("PEFLEET_WAIT_HUMAN", "1");
        let base = s.tip("main");
        at_the_gate(s, "a");
        s.run("add b B --pipeline quick-trunk --after a");
        let add = recipe(s);
        // A finishes during setup. B still pins it while the operator adds the follow-up.
        s.behave("b", "commit:b.txt");
        s.run("approve a");
        s.run("tick");
        s.finish("a");
        s.run("tick");
        let a = s.tip("main");
        assert_eq!(s.status("a"), "done");
        s.run(&add);
        s.refused("rm a");
        super::through_suite(s, "b");
        let mut daemon = s.daemon();
        s.wait_until("waiting for approval", || s.log().contains("RUN waiting"));
        s.run("stop");
        daemon.ends();
        assert_eq!(s.status("proposal"), "pending");
        s.refused(&add);
        s.run("add later Later");
        s.behave("later", "human");
        s.behave("proposal", "working");
        let mut daemon = s.daemon();
        s.run("approve b");
        s.wait_until("landing", || s.status("b") == "running");
        s.finish("b");
        s.wait_until("proposal starts", || s.status("proposal") == "running");
        s.run("stop");
        daemon.ends();
        assert_ne!(s.status("later"), "done");
        assert_eq!(s.goal("proposal")["after"], json!(["a", "b"]));
        let b = s.tip("main");
        assert_eq!(s.tip("pefleet/proposal"), b);
        write(&s.dir().join("extra.txt"), "other work");
        s.git("add extra.txt");
        s.git("commit -qm unrelated");
        let candidate = s.tip("main");
        assert_ne!(candidate, b);
        assert_eq!(
            s.git(&format!("diff --name-only {b} {candidate}")).trim(),
            "extra.txt"
        );
        for result in [&a, &b] {
            s.git(&format!("merge-base --is-ancestor {result} {candidate}"));
        }
        let range = s.git(&format!("log --format=%s {base}..{candidate}"));
        assert!(range.contains("unrelated"));
        // The stand-in supplies the judgment. pefleet owns the gate and card lifetime.
        let report = format!("a {a}, b {b}, unrelated {candidate}");
        let notes = s.goal_dir("proposal").join("notes.md");
        write(&notes, &report);
        let card = json!({"title":"Keep this proposal?", "about": report,
            "decide":"Acknowledge only.", "recommend":"Review the unrelated commit.",
            "purpose":"Check the change","progress":"Built","obstacle":"Review pending","reason":"Checks passed","waits":"Release pending","unsure":"Publication requires separate approval."});
        write(&s.dir().join("card.json"), &card.to_string());
        s.run(&format!("card --goal proposal --commit {b} card.json"));
        s.finish("proposal");
        s.run("tick");
        s.refused(&add);
        s.run("tick");
        assert_eq!(s.step("proposal"), "2/2 release-decision");
        assert_eq!(s.run("inbox").matches("Keep this proposal?").count(), 1);
        // With no commits of its own, the proposal needs a final approval
        // strictly later than the worker's start, measured in whole seconds.
        s.began_long_ago("proposal");
        s.run("approve proposal");
        let goal = s.goal("proposal");
        let tidy = s.run("tidy");
        assert!(
            s.has_left("proposal"),
            "proposal started_at={}, done_at={}, tidy: {tidy:.512}",
            goal["started_at"],
            goal["done_at"]
        );
        assert!(!s.worktree("proposal").exists());
        assert!(!s.has_branch("pefleet/proposal"));
        assert_eq!(read(&notes), report);
        s.refused(&add);
        assert_eq!(s.tip("main"), candidate);
    });
}

#[test]
fn cleanup_between_selection_and_add_keeps_the_proof_but_loses_the_edge() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_TICK_SECS", "60");
        s.repository();
        at_the_gate(s, "a");
        s.run("add b B");
        s.behave("b", "human");
        let add = recipe(s);
        let result = s.tip("pefleet/a");
        s.run("approve a");
        s.run("tick");
        s.finish("a");
        s.run("tick");
        assert!(s.has_left("a"));
        assert!(!s.has_branch("pefleet/a"));
        assert_eq!(read(&s.goal_dir("a").join("tested")), result);
        s.git(&format!("merge-base --is-ancestor {result} main"));
        s.refused(&add);
        s.run(&add.replace("--after a,b", "--after b"));
        assert!(
            s.goal("proposal")["prompt"]
                .as_str()
                .unwrap()
                .contains("a,b on main")
        );
        assert_eq!(s.status("proposal"), "pending");
        s.run("rm proposal");
        s.run("rm b");
        s.refused("add another P --after b --base main");
    });
}
