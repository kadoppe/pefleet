//! Gates, rejections, and verdicts on gates from outside, and what a person's command frees while a worker is busy
//!
//! Some gates open only after a finished review, if the gate or `PEFLEET_NEEDS_REVIEW=1` says so. Without a repository, a
//! goal has no change to look at, so every story here but the last passes with the setting too. What the setting changes
//! where there is a change is in [`with_the_setting_for_reviews_only_a_verdict_of_this_commit_opens_the_gate`].

use std::fs;

use serde_json::{Value, json};

use super::{Scene, story};
use crate::common::{commit, read, run_git, write};

// --- Gates and resources -----------------------------------------------------------

#[test]
fn a_gate_with_hold_takes_nothing_from_another_goal() {
    story(|s| {
        let a = json!([
            {"name": "migrate", "prompt": "migrate", "resources": ["db"]},
            {"name": "review", "type": "gate"},
            {"name": "try", "type": "gate", "hold": true},
            {"name": "docs", "prompt": "document", "resources": ["db"]},
        ]);
        let b = json!([
            {"name": "one", "prompt": "1", "resources": ["db"]},
            {"name": "two", "prompt": "2", "resources": ["db"]},
        ]);
        s.add("a", &a, "");
        s.add("b", &b, "");
        s.behave("b", "working");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "gate");
        assert_eq!(s.status("b"), "running", "the first gate has released it");

        s.run("approve a");
        assert_eq!((s.status("a"), s.step("a")), ("gate".into(), 2));
        assert!(s.log().contains("another goal has db"), "{}", s.log());
        s.finish("b");
        s.behave("b", "working");
        s.run("tick");
        assert_eq!(s.step("b"), 1);
        assert_eq!(s.status("b"), "running", "b keeps it for its next step");

        s.run("approve a");
        s.run("tick");
        assert_eq!(s.status("a"), "waiting", "{}", s.log());
        s.finish("b");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("b"), "done");
        assert_eq!(s.step("a"), 3);
        assert_ne!(s.status("a"), "waiting");
    });
}

#[test]
fn every_gate_notifies_even_right_after_an_approval() {
    story(|s| {
        let steps = json!([
            {"name": "one", "prompt": "1"},
            {"name": "g1", "type": "gate"},
            {"name": "g2", "type": "gate", "note": "second look"},
            {"name": "g3", "type": "gate", "note": "third look"},
        ]);
        let shown = |note: &str| {
            let calls = read(&s.stage.stub.join("calls.log"));
            let calls = calls
                .lines()
                .filter(|call| call.starts_with("notification show "));
            calls.filter(|call| call.contains(note)).count()
        };
        s.add("a", &steps, "");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.notices(), 1);
        s.run("approve a");
        assert_eq!(s.notices(), 2, "by a command");
        assert_eq!(shown("second look"), 1);
        let verdict = s.verdict_for("a", "approve", json!({}));
        s.verdict("v1", &verdict.to_string());
        s.run("tick");
        assert_eq!(s.notices(), 3, "by a verdict: {}", s.log());
        assert_eq!(shown("third look"), 1);
    });
}

// --- What a command frees while the worker is busy ---------------------------------

/// How many warnings about a busy worker the log has
fn busy_warnings(s: &Scene) -> usize {
    let log = s.log();
    let warnings = log.lines().filter(|line| line.contains("WARN "));
    warnings
        .filter(|line| line.contains("resources are free now"))
        .count()
}

#[test]
fn done_and_reset_warn_about_a_busy_worker() {
    story(|s| {
        for id in ["a", "b"] {
            s.behave(id, "working");
            s.run(&format!("add {id} A --resources r{id},s{id}"));
        }
        s.run("tick");
        for (command, id) in [("done a", "a"), ("reset b", "b")] {
            s.run(command);
            let warning = format!(
                "WARN {id}: its worker pf-{id} is still working, but these resources are free now: r{id},s{id}. Stop the worker"
            );
            assert!(s.log().contains(&warning), "{command}: {}", s.log());
        }
        assert_eq!(
            (s.status("a"), s.status("b")),
            ("done".into(), "pending".into())
        );
        assert_eq!(busy_warnings(s), 2);
        s.run("reset a");
        assert_eq!(busy_warnings(s), 2, "it holds nothing any more");
    });
}

/// A goal with resources of its own and of its second step, parked there while its worker is busy
#[track_caller]
fn parked_and_busy(s: &Scene, id: &str) {
    let steps = json!([
        {"name": "one", "prompt": "1"},
        {"name": "two", "prompt": "2", "resources": [format!("{id}-two")]},
    ]);
    s.add(id, &steps, &format!("--resources {id}-all"));
    s.run("tick");
    s.behave(id, "human");
    s.run("tick");
    s.run("tick");
    assert_eq!(
        (s.status(id), s.step(id)),
        ("park".into(), 1),
        "{}",
        s.log()
    );
    s.stage.agent(&format!("pf-{id}"), "working 50");
}

#[test]
fn a_rejection_warns_about_the_resources_that_a_busy_worker_loses() {
    story(|s| {
        parked_and_busy(s, "a");
        s.run("reject a 'start over' --to one");
        let warning = "worker pf-a is still working, but these resources are free now: a-two. Stop";
        assert!(
            s.log().contains(warning),
            "the goal keeps its own: {}",
            s.log()
        );
        parked_and_busy(s, "b");
        s.run("reject b again --to two");
        assert_eq!(busy_warnings(s), 1, "the same step needs the same ones");
    });
}

#[test]
fn only_a_worker_that_may_go_on_is_warned_about() {
    story(|s| {
        s.set("PEFLEET_MAX_PARALLEL", "4");
        let ids = ["dialog", "idle", "finished", "gone"];
        for id in ids {
            s.behave(id, "working");
            s.run(&format!("add {id} A --resources {id}"));
        }
        s.run("tick");
        s.stage.agent("pf-dialog", "blocked 50");
        s.stage.agent("pf-idle", "idle 50");
        s.stage.agent("pf-finished", "done 50");
        s.stage.end_agent("pf-gone");
        for id in ["idle", "finished", "gone", "dialog"] {
            assert_eq!(s.status(id), "running");
            s.run(&format!("done {id}"));
            assert_eq!(s.status(id), "done");
        }
        let warning = "worker pf-dialog is blocked, maybe at a dialog, and may still go on, but these resources are free now: dialog.";
        assert!(s.log().contains(warning), "{}", s.log());
        assert_eq!(busy_warnings(s), 1, "the others do not work any more");
    });
}

/// The steps before the current one are not looked through, because a damaged goal can have any number there.
#[test]
fn a_goal_beyond_its_last_step_can_still_be_marked() {
    story(|s| {
        s.behave("a", "working");
        s.run("add a A --resources db");
        s.run("tick");
        s.edit_goal("a", |goal| {
            goal["status"] = "done".into();
            goal["errand"] = json!({"key": "k"});
        });
        let queue = read(&s.stage.queue());
        s.run("done a");
        assert!(s.goal("a")["errand"].is_null());
        assert!(
            s.log().contains("free now: db."),
            "the errand held it: {}",
            s.log()
        );

        write(&s.stage.queue(), &queue);
        s.edit_goal("a", |goal| goal["step"] = 1000.into());
        s.run("done a");
        assert!(s.goal("a")["errand"].is_null());
        assert_eq!(busy_warnings(s), 1);
    });
}

// --- Feedback ----------------------------------------------------------------------

#[test]
fn a_rejection_sends_its_feedback_once_with_a_new_token() {
    story(|s| {
        s.add_gated("a", "");
        s.to_gate("a");
        s.run("reject a 'include tags in the search'");
        assert_eq!((s.status("a"), s.step("a")), ("waiting".into(), 0));
        let feedback = &s.goal("a")["feedback"][0];
        assert_eq!(feedback["text"], "include tags in the search");
        assert_eq!(
            (&feedback["step"], &feedback["from"]),
            (&json!("design"), &json!("review"))
        );
        assert!(feedback["delivered_at"].is_null());

        let token = s.token("a");
        s.run("tick");
        assert_eq!(s.status("a"), "running");
        let request = s.last_request("a");
        assert!(request.contains("include tags in the search"), "{request}");
        assert!(!s.goal("a")["feedback"][0]["delivered_at"].is_null());
        assert_ne!(s.token("a"), token, "a new token");
        assert_eq!(
            s.stage.count("calls.log", "agent start pf-a"),
            1,
            "the same worker"
        );
        s.run("tick");
        assert_eq!(s.status("a"), "gate", "after the rework");

        s.run("reject a 'second feedback'");
        s.run("tick");
        let request = s.last_request("a");
        assert!(request.contains("second feedback"), "{request}");
        assert!(!request.contains("include tags"), "{request}");
        let feedback = s.goal("a")["feedback"].clone();
        assert_eq!(
            feedback.as_array().unwrap().len(),
            2,
            "what was delivered stays"
        );
    });
}

#[test]
fn continue_sends_the_step_and_feedback_that_never_arrived() {
    story(|s| {
        s.add_gated("a", "");
        s.to_gate("a");
        s.run("reject a 'include tags in the search'");
        // The worker is at a dialog that has nothing to do with it.
        s.stage.agent("pf-a", "blocked 50");
        s.run("tick");
        assert_eq!(s.status("a"), "park", "{}", s.log());
        assert!(s.goal("a")["feedback"][0]["delivered_at"].is_null());

        s.stage.agent("pf-a", "idle 51");
        write(&s.stage.stub.join("out/pf-a"), "");
        s.run("continue a");
        assert_eq!(s.status("a"), "running");
        let screen = read(&s.stage.stub.join("out/pf-a"));
        assert!(screen.contains("include tags in the search"), "{screen}");
        assert!(screen.contains("write a design note"), "the step: {screen}");
        assert!(!s.goal("a")["feedback"][0]["delivered_at"].is_null());
        s.run("tick");
        assert_eq!(s.status("a"), "gate");
    });
}

#[test]
fn continue_without_a_worker_starts_the_same_step_again() {
    story(|s| {
        s.add_gated("a", "");
        s.to_gate("a");
        s.run("approve a");
        s.behave("a", "human");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "park", "{}", s.log());

        s.stage.end_agent("pf-a");
        s.behave("a", "working");
        s.run("continue a");
        assert_eq!((s.status("a"), s.step("a")), ("waiting".into(), 2));
        s.run("tick");
        assert_eq!(s.status("a"), "running");
        assert_eq!(s.stage.count("calls.log", "agent start pf-a"), 2);
        let request = s.last_request("a");
        assert!(
            request.contains("build the search feature"),
            "the goal too: {request}"
        );
        assert!(request.contains("implement it"), "{request}");
    });
}

// --- Verdicts from outside ---------------------------------------------------------

#[test]
fn a_verdict_from_outside_approves_and_says_who_gave_it() {
    story(|s| {
        s.add_gated("a", "");
        s.to_gate("a");
        let verdict = s.verdict_for("a", "approve", json!({}));
        s.verdict("v1", &verdict.to_string());
        s.run("tick");
        assert_eq!(
            (s.status("a"), s.step("a")),
            ("running".into(), 2),
            "{}",
            s.log()
        );
        s.run("tick");
        assert_eq!(s.status("a"), "done");
        let approval = &s.goal("a")["approvals"][0];
        assert_eq!(
            (&approval["source"], &approval["via"]),
            (&json!("example-review"), &json!("verdict:v1.json"))
        );
        let line = "VERDICT a: approved gate review (by example-review, v1.json)";
        assert!(s.log().contains(line), "{}", s.log());
        assert_eq!((s.verdicts("applied"), s.verdicts("ignored")), (1, 0));
        assert!(!s.home().join("verdicts/v1.json").exists());
    });
}

#[test]
fn a_verdict_from_outside_rejects_to_the_step_that_it_names() {
    story(|s| {
        s.add_gated("a", "");
        s.to_gate("a");
        let token = s.token("a");
        s.behave("a", "working");
        let words = "it does not say how the index is updated";
        let verdict = s.verdict_for("a", "reject", json!({"feedback": words}));
        s.verdict("v1", &verdict.to_string());
        s.run("tick");
        assert_eq!(
            (s.status("a"), s.step("a")),
            ("running".into(), 0),
            "{}",
            s.log()
        );
        assert!(s.last_request("a").contains(words));
        assert_ne!(s.token("a"), token, "a new token");
        let feedback = &s.goal("a")["feedback"][0];
        let origin = [&feedback["source"], &feedback["via"], &feedback["from"]];
        assert_eq!(
            origin,
            [
                &json!("example-review"),
                &json!("verdict:v1.json"),
                &json!("review")
            ]
        );
        assert!(feedback["delivered_at"].as_i64().is_some_and(|at| at > 0));

        s.finish("a");
        s.run("tick");
        assert_eq!(s.status("a"), "gate");
        s.run("approve a");
        s.behave("a", "done");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
        let screen = read(&s.stage.stub.join("out/pf-a"));
        assert_eq!(screen.matches(words).count(), 1, "only once");
        let approval = &s.goal("a")["approvals"][0];
        assert_eq!(
            (&approval["source"], &approval["via"]),
            (&json!("human"), &json!("cli"))
        );
    });
    story(|s| {
        let steps = json!([
            {"name": "plan", "prompt": "plan"},
            {"name": "impl", "prompt": "implement"},
            {"name": "accept", "type": "gate"},
        ]);
        s.add("a", &steps, "");
        for _ in 0..3 {
            s.run("tick");
        }
        assert_eq!(s.status("a"), "gate");
        for (name, to) in [("bad", "accept"), ("bad2", "nosuch")] {
            let verdict = s.verdict_for("a", "reject", json!({"feedback": "x", "to": to}));
            s.verdict(name, &verdict.to_string());
        }
        s.run("tick");
        assert_eq!(s.status("a"), "gate", "to a step that it cannot go back to");
        assert_eq!(s.verdicts("ignored"), 2);
        s.behave("a", "working");
        let verdict = s.verdict_for("a", "reject", json!({"feedback": "rethink", "to": "plan"}));
        s.verdict("good", &verdict.to_string());
        s.run("tick");
        assert_eq!((s.status("a"), s.step("a")), ("running".into(), 0));
    });
}

#[test]
fn a_verdict_counts_once_and_not_after_a_person() {
    story(|s| {
        let steps = json!([
            {"name": "one", "prompt": "1"},
            {"name": "g1", "type": "gate"},
            {"name": "g2", "type": "gate"},
            {"name": "two", "prompt": "2"},
        ]);
        s.add("a", &steps, "");
        s.to_gate("a");
        let verdict = s.verdict_for("a", "approve", json!({})).to_string();
        s.verdict("first", &verdict);
        s.verdict("second", &verdict);
        s.run("tick");
        assert_eq!(
            (s.status("a"), s.step("a")),
            ("gate".into(), 2),
            "two copies move it once"
        );
        assert_eq!((s.verdicts("applied"), s.verdicts("ignored")), (1, 1));
        assert!(
            reasons(s).contains("stopped at another gate"),
            "{}",
            reasons(s)
        );
        s.verdict("third", &verdict);
        s.run("tick");
        assert_eq!(s.step("a"), 2, "nor when it comes later");
        assert_eq!(s.goal("a")["approvals"].as_array().unwrap().len(), 1);
    });
    story(|s| {
        s.add_gated("a", "");
        s.to_gate("a");
        let verdict = s.verdict_for("a", "reject", json!({"feedback": "too late"}));
        s.behave("a", "working");
        s.run("approve a");
        s.run("tick");
        assert_eq!(s.status("a"), "running");
        s.verdict("late", &verdict.to_string());
        s.run("tick");
        assert_eq!((s.status("a"), s.step("a")), ("running".into(), 2));
        assert!(s.goal("a")["feedback"].is_null());
    });
}

#[test]
fn broken_verdicts_change_nothing_and_other_files_are_left_alone() {
    story(|s| {
        s.add_gated("a", "");
        s.to_gate("a");
        let since = s.goal("a")["gate_since"].clone();
        let good = s.verdict_for("a", "approve", json!({}));
        let with = |more: Value| {
            let mut verdict =
                json!({"goal": "a", "gate": "review", "since": since, "verdict": "approve"});
            for (key, value) in more.as_object().unwrap() {
                match value {
                    Value::Null => verdict.as_object_mut().unwrap().remove(key),
                    value => verdict
                        .as_object_mut()
                        .unwrap()
                        .insert(key.clone(), value.clone()),
                };
            }
            verdict.to_string()
        };
        let broken = [
            ("truncated", r#"{"goal": "a", "gate": "rev"#.to_string()),
            ("empty", String::new()),
            ("array", r#"["a", "review"]"#.into()),
            ("twice", format!("{good}\n{good}")),
            ("text", r#""approve""#.into()),
            ("nogoal", with(json!({"goal": null}))),
            ("nosince", with(json!({"since": null}))),
            ("strsince", with(json!({"since": since.to_string()}))),
            ("badverdict", with(json!({"verdict": "maybe"}))),
            ("nofeedback", with(json!({"verdict": "reject"}))),
            (
                "blankfeedback",
                with(json!({"verdict": "reject", "feedback": "  "})),
            ),
            ("objgoal", with(json!({"goal": {"id": "a"}}))),
            (
                "injection",
                with(json!({"goal": "a\") | .status = \"done"})),
            ),
        ];
        for (name, text) in &broken {
            s.verdict(name, text);
        }
        let before = read(&s.stage.queue());
        s.run("tick");
        assert_eq!(read(&s.stage.queue()), before, "not a single character");
        assert_eq!((s.verdicts("ignored"), s.verdicts("applied")), (13, 0));
        let dir = fs::read_dir(s.home().join("verdicts")).unwrap();
        let left = dir.flatten().map(|entry| entry.file_name());
        let left: Vec<_> = left
            .filter(|name| name != "ignored" && name != "applied")
            .collect();
        assert_eq!(left, [""; 0], "nothing is left there");
        s.run("check");

        // It is still being written.
        write(&s.home().join("verdicts/writing.tmp"), &good.to_string());
        s.run("tick");
        assert_eq!(s.status("a"), "gate");
        assert!(s.home().join("verdicts/writing.tmp").exists());
        s.verdict("good", &good.to_string());
        s.run("tick");
        assert_ne!(s.status("a"), "gate", "{}", s.log());
    });
}

/// Why the verdicts in `ignored` were ignored
fn reasons(s: &Scene) -> String {
    let dir = fs::read_dir(s.home().join("verdicts/ignored"));
    let files = dir
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path());
    let reasons = files.filter(|path| path.to_string_lossy().ends_with(".reason"));
    reasons.map(|path| read(&path)).collect()
}

// --- A gate that only a finished review opens --------------------------------------

/// The commit of the branch of a goal, such as `HEAD` or `HEAD~1`
fn tip(s: &Scene, id: &str, commit: &str) -> String {
    let worktree = s.goal(id)["worktree"].as_str().unwrap().to_string();
    run_git(worktree.as_ref(), &["rev-parse", commit])
        .trim()
        .into()
}

/// The gates of the stories above, with the setting: a rejection does not need a review, but an approval does, and a
/// verdict of another program is one if it names the commit where the branch is.
#[test]
fn with_the_setting_for_reviews_only_a_verdict_of_this_commit_opens_the_gate() {
    story(|s| {
        s.repository();
        s.set("PEFLEET_NEEDS_REVIEW", "1");
        s.add_gated("a", "--cwd repo");
        s.to_gate("a");
        let worktree = s.goal("a")["worktree"].as_str().unwrap().to_string();
        commit(worktree.as_ref(), "design.md");
        let said = s.refused("approve a");
        assert!(said.contains("needs a finished review"), "{said}");
        s.run("reject a again");
        s.to_gate("a");

        let verdict = s.verdict_for("a", "approve", json!({}));
        s.verdict("v1", &verdict.to_string());
        s.run("tick");
        assert_eq!(s.status("a"), "gate", "{}", s.log());
        assert_eq!(s.verdicts("ignored"), 1, "{}", s.log());
        assert!(
            reasons(s).contains("needs a finished review"),
            "{}",
            reasons(s)
        );
        let verdict = s.verdict_for("a", "approve", json!({"commit": tip(s, "a", "HEAD~1")}));
        s.verdict("old", &verdict.to_string());
        s.run("tick");
        assert_eq!(s.status("a"), "gate", "{}", s.log());
        assert!(reasons(s).contains("has changed since"), "{}", reasons(s));
        let verdict = s.verdict_for("a", "approve", json!({"commit": tip(s, "a", "HEAD")}));
        s.verdict("v2", &verdict.to_string());
        s.run("tick");
        assert_eq!(s.step("a"), 2, "{}", s.log());
        let reviewed = &s.goal("a")["approvals"][0]["reviewed"];
        assert_eq!(reviewed["tool"], "example-review");
    });
}
