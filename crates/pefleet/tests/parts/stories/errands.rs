//! Watching goals that wait, and the errands that a watcher finds for their workers
//!
//! What a daemon does with an errand when it stops or is killed, and what happens when a second process sends one, is
//! still tested in `tests/run.sh`. Errands that need a new worker are in `outside/errands.rs`.

use std::fs;

use serde_json::Value;

use super::{Scene, WAITS, story};
use crate::common::{read, write};

/// A goal with a work step and a gate that the watcher `ci` watches. `work` and `gate` are more keys of the two in JSON,
/// and `after` the steps that follow, each with a comma before it.
fn add_watched(s: &Scene, id: &str, work: &str, gate: &str, after: &str, more: &str) {
    let steps = format!(
        r#"[{{"name": "impl", "prompt": "IMPL"{work}}}, {{"name": "review", "type": "gate", "watch": ["ci"]{gate}}}{after}]"#
    );
    let steps: Value = serde_json::from_str(&steps).unwrap();
    s.add(id, &steps, more);
}

/// The watcher `ci` counts its runs, and then does this.
fn ci(s: &Scene, then: &str) {
    s.extension(
        "ci",
        &format!("echo x >> \"$PEFLEET_HOME/looks.$PEFLEET_GOAL_ID\"\n{then}"),
    );
}

/// How often `ci` has looked at a goal
fn looks(s: &Scene, id: &str) -> usize {
    read(&s.home().join(format!("looks.{id}"))).lines().count()
}

/// From now on, `ci` finds that the build fails.
fn broken_build(s: &Scene) {
    ci(s, r#"printf "ci:1\nThe build fails\n"; exit 10"#);
}

/// Bring a goal to its gate with a watcher that finds nothing and looks in each round. The worker is idle then.
#[track_caller]
fn at_watched_gate(s: &Scene, id: &str, work: &str, gate: &str, after: &str, more: &str) {
    s.set("PEFLEET_WATCH_SECS", "0");
    ci(s, "exit 0");
    add_watched(s, id, work, gate, after, more);
    s.to_gate(id);
}

/// The usual case of that: a gate with nothing more
#[track_caller]
fn watched(s: &Scene, id: &str) {
    at_watched_gate(s, id, "", "", "", "");
}

/// A watcher that waits for [`Scene::during_check`], and then wants something fixed
fn waiting_watcher(s: &Scene) {
    ci(s, &format!("{WAITS}\nprintf 'k\\nFix it\\n'; exit 10"));
}

/// The same, and the worker is busy with an errand.
#[track_caller]
fn on_errand(s: &Scene, id: &str, gate: &str, after: &str) {
    at_watched_gate(s, id, "", gate, after, "");
    broken_build(s);
    s.behave(id, "working");
    s.run("tick");
    assert_eq!(s.goal(id)["errand"]["key"], "ci:1", "{}", s.log());
}

/// What came of the first errand of a goal
fn result(s: &Scene, id: &str) -> Value {
    s.goal(id)["errands"][0]["result"].clone()
}

/// How many notifications had this in their title. [`Scene::notices`] counts all.
fn noticed(s: &Scene, text: &str) -> usize {
    let titles = read(&s.stage.stub.join("notify.log"));
    titles.lines().filter(|title| title.contains(text)).count()
}

/// How many requests with a token of their own the worker of a goal got
fn tokens(s: &Scene, id: &str) -> usize {
    let screen = read(&s.stage.stub.join(format!("out/pf-{id}")));
    let start = format!("`{id}` and `");
    let mut tokens: Vec<&str> = screen
        .split(&*start)
        .skip(1)
        .map(|rest| rest.split('`').next().unwrap())
        .collect();
    tokens.sort();
    tokens.dedup();
    tokens.len()
}

/// How many places for workers were opened
fn opened(s: &Scene) -> usize {
    s.stage.count("calls.log", "workspace create ")
}

// --- Errands -----------------------------------------------------------------------

#[test]
fn an_errand_fixes_what_a_watcher_found() {
    story(|s| {
        s.set("PEFLEET_WATCH_SECS", "0");
        ci(
            s,
            r#"test -e fixed.txt || { printf "conflict:1\nMerge main\n\nIt conflicts in a.txt\n"; exit 10; }"#,
        );
        add_watched(s, "a", "", "", "", "");
        s.run("tick");
        s.behave("a", "make:fixed.txt");
        write(&s.home().join("rules/all.md"), "Be brief.\n");
        s.run("tick");
        assert_eq!(s.status("a"), "gate");
        let errand = &s.goal("a")["errand"];
        assert_eq!(errand["key"], "conflict:1", "{}", s.log());
        assert_eq!(errand["watcher"], "ci", "{errand}");
        let text = errand["text"].as_str().unwrap();
        assert!(text.starts_with("Merge main\n"), "{errand}");
        let request = s.last_request("a");
        for part in [
            "not a step of the goal",
            "> It conflicts in a.txt",
            "Be brief.",
        ] {
            assert!(request.contains(part), "{part}: {request}");
        }

        s.run("tick");
        assert_eq!(s.status("a"), "gate");
        assert!(s.goal("a")["errand"].is_null(), "{}", s.log());
        assert_eq!(result(s, "a"), "done");
        s.run("tick");
        assert_eq!(s.prompts("a"), 2);
        assert_eq!(s.notices(), 1, "only the gate itself was announced");
        s.run("approve a");
        assert_eq!(s.status("a"), "done");
    });
}

/// A person pauses a goal at its gate: its watcher does not run and nothing is sent, until the pause ends.
#[test]
fn a_paused_goal_is_not_watched_until_the_pause_ends() {
    story(|s| {
        watched(s, "a");
        let before = looks(s, "a");
        broken_build(s);
        s.run("pause a");
        for _ in 0..3 {
            s.run("tick");
        }
        assert_eq!(looks(s, "a"), before, "{}", s.log());
        assert!(s.goal("a")["errand"].is_null(), "{}", s.log());
        assert_eq!(s.prompts("a"), 1);
        assert!(
            s.log().contains("PAUSE a: paused by a person at review"),
            "{}",
            s.log()
        );

        s.run("pause a --off");
        s.run("tick");
        assert_eq!(looks(s, "a"), before + 1, "{}", s.log());
        assert_eq!(s.goal("a")["errand"]["key"], "ci:1", "{}", s.log());
    });
}

/// Approving works on a paused goal, and the pause ends with the stop.
#[test]
fn a_paused_goal_can_be_approved() {
    story(|s| {
        at_watched_gate(
            s,
            "a",
            "",
            "",
            r#", {"name": "more", "type": "gate", "watch": ["ci"]}"#,
            "",
        );
        s.run("pause a");
        s.run("approve a");
        assert_eq!(s.goal("a")["step"], 2, "{}", s.log());
        assert!(s.goal("a")["paused"].is_null(), "{}", s.goal("a"));
        let before = looks(s, "a");
        s.run("tick");
        assert_eq!(
            looks(s, "a"),
            before + 1,
            "the next gate is watched: {}",
            s.log()
        );
    });
}

/// It may also do what the earlier steps of the goal could, and no more.
#[test]
fn an_errand_has_its_own_checks_and_the_permissions_of_earlier_steps() {
    story(|s| {
        s.repository();
        s.set("PEFLEET_WATCH_SECS", "0");
        let verify = r#"echo "$PEFLEET_STEP $PEFLEET_ERRAND_KEY" > "$PEFLEET_GOAL_STATE/seen"
test -e ok.txt || { echo "please create ok.txt"; exit 10; }"#;
        s.extension("verify", verify);
        ci(
            s,
            r#"test -e fixed.txt || { printf "k\nFix it\n"; exit 10; }"#,
        );
        let (work, gate) = (
            r#", "push": true, "any_branch": true"#,
            r#", "watch_checks": ["verify"]"#,
        );
        add_watched(s, "a", work, gate, "", "--cwd repo");
        s.run("tick");
        s.behave("a", "commit:fixed.txt");
        s.run("tick");
        let request = s.last_request("a");
        assert!(request.contains("You may push"), "{request}");
        assert!(request.contains("switch to other branches"), "{request}");

        s.behave("a", "commit:ok.txt");
        s.run("tick");
        let request = s.last_request("a");
        assert!(request.contains("please create ok.txt"), "{request}");
        assert!(!s.goal("a")["errand"].is_null());
        let seen = read(&s.home().join("goals/a/seen"));
        assert_eq!(seen.trim(), "review k");
        s.run("tick");
        assert!(s.goal("a")["errand"].is_null(), "{}", s.log());
        assert_eq!(tokens(s, "a"), 3);
        assert_eq!(s.status("a"), "gate");
        let tip = s.git(&["-C", s.worktree("a").to_str().unwrap(), "rev-parse", "HEAD"]);
        assert_eq!(
            s.goal("a")["reached"]["review"]["commit"],
            tip.trim(),
            "a review tool sees the fix"
        );
    });
    story(|s| {
        s.repository();
        let pr = r#", {"name": "pr", "prompt": "P", "push": true, "any_branch": true}"#;
        s.set("PEFLEET_WATCH_SECS", "0");
        ci(s, "exit 0");
        add_watched(s, "a", "", "", pr, "--cwd repo");
        s.to_gate("a");
        broken_build(s);
        s.behave("a", "working");
        s.run("tick");
        let request = s.last_request("a");
        assert!(request.contains("Do not push"), "{request}");
        assert!(request.contains("Do not switch branches"), "{request}");
    });
}

#[test]
fn a_watch_check_that_fails_ends_the_errand_or_warns() {
    story(|s| {
        s.extension("verify", r#"echo "still bad"; exit 10"#);
        at_watched_gate(s, "a", "", r#", "watch_checks": ["verify"]"#, "", "");
        broken_build(s);
        for _ in 0..3 {
            s.run("tick");
        }
        assert_eq!(result(s, "a"), "failed", "{}", s.log());
        assert_eq!(s.status("a"), "gate");
        let note = s.goal("a")["watching"]["ci"]["note"].to_string();
        assert!(note.contains("still bad"), "{note}");
        assert_eq!(s.prompts("a"), 3);
    });
    story(|s| {
        s.extension("verify", r#"echo "still bad"; exit 10"#);
        let gate = r#", "watch_checks": [{"run": "verify", "on_fail": "warn"}]"#;
        at_watched_gate(s, "a", "", gate, "", "");
        broken_build(s);
        for _ in 0..3 {
            s.run("tick");
        }
        assert_eq!(result(s, "a"), "done", "{}", s.log());
        let warnings = s.goal("a")["warnings"].to_string();
        assert!(warnings.contains("verify"), "{warnings}");
    });
}

/// Across a rejection too
#[test]
fn the_same_finding_is_sent_once_and_reported_once() {
    story(|s| {
        watched(s, "a");
        broken_build(s);
        for _ in 0..5 {
            s.run("tick");
        }
        assert_eq!(s.prompts("a"), 2);
        assert_eq!(noticed(s, "needs a person"), 1);
        let note = &s.goal("a")["watching"]["ci"]["note"];
        assert_eq!(note, "an errand did not fix this: The build fails");
        ci(s, "exit 0");
        s.run("tick");
        assert!(s.goal("a")["watching"]["ci"].is_null(), "{}", s.goal("a"));

        s.run("reject a again");
        s.run("tick");
        broken_build(s);
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "gate");
        assert_eq!(
            s.prompts("a"),
            3,
            "the key is remembered across a rejection"
        );
        assert_eq!(noticed(s, "needs a person"), 1);
        ci(s, r#"printf "ci:2\nAnother one\n"; exit 10"#);
        s.run("tick");
        assert_eq!(s.prompts("a"), 4);
    });
}

#[test]
fn a_cancelled_errand_does_not_pass_for_the_step() {
    story(|s| {
        fs::create_dir(s.stage.dir.join("w")).unwrap();
        at_watched_gate(s, "a", "", "", "", "--cwd w");
        broken_build(s);
        s.behave("a", "working");
        s.run("tick");
        assert!(!s.goal("a")["errand"].is_null());
        s.run("reject a again");
        s.finish("a");
        // The launch fails before the worker gets the step.
        fs::rename(s.stage.dir.join("w"), s.stage.dir.join("away")).unwrap();
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        fs::rename(s.stage.dir.join("away"), s.stage.dir.join("w")).unwrap();
        s.refused("accept a");
        assert_eq!(s.status("a"), "park");
    });
}

/// The next finding is there already, but the approval comes first. A rejection cancels the errand.
#[test]
fn verdicts_wait_for_the_errand_and_a_rejection_cancels_it() {
    story(|s| {
        on_errand(s, "a", "", "");
        let verdict = s.verdict_for("a", "approve", Value::Null);
        s.verdict("v", &verdict.to_string());
        s.run("tick");
        s.run("tick");
        assert!(s.home().join("verdicts/v.json").exists());
        assert_eq!(s.status("a"), "gate");

        ci(s, r#"printf "ci:2\nMore\n"; exit 10"#);
        s.finish("a");
        s.run("tick");
        assert_eq!(s.status("a"), "done", "{}", s.log());
        assert_eq!(s.verdicts("applied"), 1);
        assert_eq!(s.verdicts("ignored"), 0);
    });
    story(|s| {
        on_errand(s, "a", "", "");
        let feedback = serde_json::json!({"feedback": "not like this"});
        let verdict = s.verdict_for("a", "reject", feedback);
        s.verdict("v", &verdict.to_string());
        s.run("tick");
        assert_eq!(result(s, "a"), "cancelled");
        assert_eq!(s.status("a"), "running");
        let request = s.last_request("a");
        assert!(request.contains("not like this"), "{request}");
    });
}

#[test]
fn a_rejection_during_a_watch_check_stands() {
    story(|s| {
        s.slow_check("exit 0");
        on_errand(s, "a", r#", "watch_checks": ["slow"]"#, "");
        s.finish("a");
        s.during_check("tick", || s.run("reject a stop")).unwrap();
        // The same round has already given the worker the step again.
        assert_eq!(s.status("a"), "running", "{}", s.log());
        assert_eq!(result(s, "a"), "cancelled");
        assert_eq!(s.step("a"), 0);
    });
}

#[test]
fn a_rejection_after_the_round_has_picked_the_goal_stands() {
    story(|s| {
        s.slow_check("exit 0");
        s.set("PEFLEET_TICK_SECS", "60");
        at_watched_gate(s, "a", "", r#", "watch_checks": ["slow"]"#, "", "");
        watched(s, "b");
        broken_build(s);
        s.behave("a", "working");
        s.behave("b", "working");
        s.run("tick");
        s.finish("a");
        s.finish("b");
        s.behave("b", "silent");
        s.during_check("tick", || s.run("reject b stop")).unwrap();
        // The round has ended the errand of b before the check of a, and looked at b. That look is old now.
        assert_eq!(result(s, "b"), "done");
        assert_eq!(
            s.step("b"),
            0,
            "the finished errand does not complete the step"
        );
        let feedback = s.goal("b")["feedback"].as_array().map(Vec::len);
        assert_eq!(feedback, Some(1), "{}", s.goal("b"));
    });
}

#[test]
fn an_approval_while_the_watcher_runs_stands() {
    story(|s| {
        at_watched_gate(s, "a", "", "", r#", {"name": "two", "prompt": "T"}"#, "");
        waiting_watcher(s);
        s.during_check("tick", || s.run("approve a")).unwrap();
        assert_eq!(s.status("a"), "waiting", "{}", s.log());
        assert!(s.goal("a")["errand"].is_null(), "{}", s.goal("a"));
        assert_eq!(s.prompts("a"), 1);
    });
}

/// The worktree goes while the watcher looks at it.
#[test]
fn clean_while_the_watcher_runs() {
    story(|s| {
        s.set("PEFLEET_TIDY", "0");
        s.repository();
        at_watched_gate(s, "a", "", "", "", "--cwd repo");
        s.run("approve a");
        let worktree = s.worktree("a");
        waiting_watcher(s);
        s.during_check("tick", || s.run("clean a")).unwrap();
        assert!(!worktree.exists());
        assert!(s.goal("a")["errands"].is_null(), "{}", s.goal("a"));
        assert_eq!(s.prompts("a"), 1);
    });
}

// --- Whose worker is free ----------------------------------------------------------

/// Also a worker that gets busy while the watcher runs, and one that only looks busy
#[test]
fn a_goal_is_watched_only_while_its_worker_is_free() {
    story(|s| {
        watched(s, "a");
        let n = looks(s, "a");
        for status in ["working", "blocked"] {
            s.stage.agent("pf-a", &format!("{status} 50"));
            s.run("tick");
            assert_eq!(looks(s, "a"), n, "{status}");
        }
        s.stage.end_agent("pf-a");
        s.run("tick");
        assert_eq!(looks(s, "a"), n);
        assert_eq!(opened(s), 1, "no worker is started to watch");
    });
    story(|s| {
        watched(s, "a");
        let n = looks(s, "a");
        s.set("PEFLEET_IDLE_GRACE_SECS", "60");
        s.age("a", "started_at", 3000);
        s.stage.agent("pf-a", "working 50");
        s.transcript("a", 5, |session| session);
        s.run("tick");
        assert_eq!(looks(s, "a"), n, "it has just done something");
        s.transcript("a", 100, |session| session);
        s.run("tick");
        assert_eq!(looks(s, "a"), n + 1, "it has done nothing for long");
        s.stage.agent("pf-a", "idle 51");
        let agent = serde_json::json!({"isAsync": true, "status": "async_launched", "agentId": "afixture1"});
        s.transcript("a", 100, |session| {
            let input = serde_json::json!({"subagent_type": "reviewer", "prompt": "look"});
            session
                .calls(1, "toolu_1", "Agent", input)
                .answers(2, "toolu_1", agent)
        });
        s.run("tick");
        assert_eq!(looks(s, "a"), n + 1, "its agent runs in the background");
    });
    story(|s| {
        watched(s, "a");
        let busy = s.stage.stub.join("agents/pf-a");
        let then = format!(
            "echo 'working 50' > '{}'\nprintf 'k\\nFix it\\n'; exit 10",
            busy.display()
        );
        ci(s, &then);
        s.run("tick");
        assert_eq!(s.prompts("a"), 1);
        assert!(s.goal("a")["errands"].is_null(), "{}", s.goal("a"));
        assert_eq!(s.goal("a")["errand_wait"], true, "{}", s.goal("a"));
    });
}

/// The worker has gone, or it says nothing
#[test]
fn an_errand_that_fails_leaves_the_goal_at_its_gate() {
    for how in ["gone", "silent"] {
        story(|s| {
            watched(s, "a");
            broken_build(s);
            s.behave("a", "working");
            if how == "silent" {
                s.set("PEFLEET_IDLE_GRACE_SECS", "60");
                s.behave("a", "silent");
            }
            s.run("tick");
            if how == "gone" {
                s.stage.end_agent("pf-a");
            } else {
                // It is asked once more, and then given up. The first round after each request notes since when
                // the worker is idle.
                for _ in 0..2 {
                    s.run("tick");
                    s.age("a", "idle_since", 100);
                    s.run("tick");
                }
                assert!(s.log().contains("NUDGE a"), "{}", s.log());
            }
            s.run("tick");
            assert_eq!(result(s, "a"), "failed", "{how}\n{}", s.log());
            assert_eq!(s.status("a"), "gate", "{how}");
            assert!(s.goal("a")["park_reason"].is_null(), "{how}");
            assert_eq!(noticed(s, "errand of a failed"), 1, "{how}");
            let note = s.goal("a")["watching"]["ci"]["note"].clone();
            let failed = note
                .as_str()
                .is_some_and(|note| note.starts_with("its errand failed: "));
            assert!(failed, "{how}: {note}");
            s.stage.agent("pf-a", "idle 80");
            s.run("approve a");
        });
    }
}

// --- What a person hears -----------------------------------------------------------

#[test]
fn a_watcher_that_never_knows_bothers_nobody() {
    story(|s| {
        watched(s, "a");
        ci(s, r#"echo "GitHub does not answer"; exit 30"#);
        let n = looks(s, "a");
        for _ in 0..15 {
            s.run("tick");
        }
        assert_eq!(looks(s, "a"), n + 15);
        assert_eq!(s.notices(), 1);
        assert!(s.goal("a")["watching"].is_null(), "{}", s.goal("a"));
        assert_eq!(s.prompts("a"), 1);
    });
}

/// It asks a person, crashes, finds something without a text, or something without a key.
#[test]
fn a_person_is_told_once_until_the_watcher_is_content() {
    for answer in [
        r#"echo "decide this"; exit 20"#,
        "exit 1",
        r#"echo "only a key"; exit 10"#,
        r#"printf "\nno key\n"; exit 10"#,
    ] {
        story(|s| {
            watched(s, "a");
            ci(s, answer);
            for _ in 0..3 {
                s.run("tick");
            }
            assert_eq!(noticed(s, "needs a person"), 1, "{answer}");
            assert!(!s.goal("a")["watching"]["ci"]["note"].is_null(), "{answer}");
            assert_eq!(s.prompts("a"), 1, "{answer}");
            ci(s, "exit 0");
            s.run("tick");
            ci(s, answer);
            s.run("tick");
            assert_eq!(noticed(s, "needs a person"), 2, "{answer}");
        });
    }
}

#[test]
fn a_person_is_told_again_after_an_errand_and_at_another_stop() {
    story(|s| {
        watched(s, "a");
        let look = r#"echo "look"; exit 20"#;
        ci(s, look);
        s.run("tick");
        assert_eq!(noticed(s, "needs a person"), 1);
        broken_build(s);
        s.run("tick");
        ci(s, look);
        s.run("tick");
        assert_eq!(noticed(s, "needs a person"), 2);
        s.run("reject a again");
        for _ in 0..3 {
            s.run("tick");
        }
        assert_eq!(s.status("a"), "gate");
        assert_eq!(noticed(s, "needs a person"), 3);
    });
}

// --- How many, how long, and until when -------------------------------------------

/// The time of a round is counted in whole seconds, so each watcher takes one. The round may take half a second.
#[test]
fn slow_watchers_leave_the_rest_to_the_next_round() {
    story(|s| {
        s.set("PEFLEET_MAX_PARALLEL", "3");
        for id in ["a", "b", "c"] {
            watched(s, id);
        }
        ci(s, "sleep 1; exit 30");
        for id in ["a", "b", "c"] {
            let _ = fs::remove_file(s.home().join(format!("looks.{id}")));
        }
        s.set("PEFLEET_WATCH_SECS", "300");
        s.set("PEFLEET_TICK_SECS", "0.5");
        for (id, at) in [("a", 30), ("b", 10), ("c", 20)] {
            s.edit_goal(id, |goal| goal["watched_at"] = at.into());
        }
        let all = || [looks(s, "a"), looks(s, "b"), looks(s, "c")];
        s.run("tick");
        assert_eq!(all(), [0, 1, 0], "the one that waited longest comes first");
        s.run("tick");
        assert_eq!(all(), [0, 1, 1]);
        s.run("tick");
        assert_eq!(all(), [1, 1, 1]);
    });
}

#[test]
fn an_errand_waits_for_the_limit() {
    story(|s| {
        s.set("PEFLEET_MAX_ERRANDS", "1");
        s.set("PEFLEET_TICK_SECS", "60");
        watched(s, "a");
        watched(s, "b");
        broken_build(s);
        s.behave("a", "working");
        s.behave("b", "working");
        s.set("PEFLEET_WATCH_SECS", "300");
        for id in ["a", "b"] {
            s.edit_goal(id, |goal| goal["watched_at"] = 0.into());
        }
        s.run("tick");
        assert!(!s.goal("a")["errand"].is_null(), "{}", s.log());
        assert!(s.goal("b")["errand"].is_null());
        assert!(s.goal("b")["errands"].is_null());
        assert_eq!(s.goal("b")["errand_wait"], true, "{}", s.goal("b"));
        s.finish("a");
        s.run("tick");
        assert!(!s.goal("b")["errand"].is_null(), "{}", s.log());
    });
}

#[test]
fn a_done_goal_is_watched_until_it_is_cleaned() {
    story(|s| {
        s.set("PEFLEET_TIDY", "0");
        s.repository();
        at_watched_gate(s, "a", "", "", "", "--cwd repo");
        s.run("approve a");
        assert_eq!(s.status("a"), "done");
        broken_build(s);
        s.behave("a", "working");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
        let request = s.last_request("a");
        assert!(request.contains("The goal is done"), "{request}");
        assert!(!s.goal("a")["errand"].is_null());

        let worktree = s.worktree("a");
        assert!(s.try_run("clean a").is_err());
        assert!(worktree.exists());
        s.refused("rm a");
        s.run("done a");
        assert_eq!(result(s, "a"), "cancelled");
        s.finish("a");
        write(&worktree.join("junk"), "");
        assert!(s.try_run("clean a").is_err());
        assert!(!s.goal("a")["workdir"].is_null());
        fs::remove_file(worktree.join("junk")).unwrap();
        s.run("clean a");
        let n = looks(s, "a");
        s.run("tick");
        assert_eq!(looks(s, "a"), n);
        assert_eq!(s.prompts("a"), 2);
    });
}

/// `rm` refuses, and `reset` starts over.
#[test]
fn reset_and_rm_during_an_errand() {
    story(|s| {
        on_errand(s, "a", "", "");
        s.refused("rm a");
        assert_eq!(s.status("a"), "gate");
        s.run("reset a");
        assert_eq!(s.status("a"), "pending");
        assert!(s.goal("a")["errand"].is_null());
        assert!(s.goal("a")["watched_at"].is_null());
        s.finish("a");
        s.behave("a", "silent");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "running");
        let screen = read(&s.stage.stub.join("out/pf-a"));
        assert!(screen.contains("It no longer counts"));
    });
}
