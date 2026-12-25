//! Errands that need a new worker, because the one of a goal at a gate is gone

use std::fs;
use std::thread::sleep;
use std::time::Duration;

use serde_json::{Value, json};

use crate::common::{root, script};
use crate::scene::{Daemon, Scene, play, play_on_one_terminal, play_only_on};

const NEW_WORKER: &str = "PEFLEET_ERRAND_NEW_WORKER";

/// A watcher that always wants something fixed
fn finds(s: &Scene, key: &str) {
    let text = format!("printf '{key}\\nThe build fails\\n'; exit 10\n");
    s.extension("ci", &text);
}

/// Bring the goal `a` to a gate where `ci` watches it and has found nothing so far. Then its worker ends.
fn lost_at_its_gate(s: &mut Scene) {
    s.set("PEFLEET_WATCH_SECS", "0");
    s.extension("ci", "exit 0\n");
    s.steps(&json!([
        {"name": "impl", "prompt": "IMPL"},
        {"name": "review", "type": "gate", "watch": ["ci"]}
    ]));
    s.run("add a 'Build the thing' --steps-file steps.json");
    s.run("tick");
    s.run("tick");
    assert_eq!(s.status("a"), "gate", "{}", s.log());
    s.worker_exits("a");
}

fn results(s: &Scene) -> Vec<Value> {
    let errands = s.goal("a")["errands"].as_array().cloned();
    let errands = errands.unwrap_or_default().into_iter();
    errands.map(|errand| errand["result"].clone()).collect()
}

#[test]
fn an_errand_starts_a_new_worker_if_the_old_one_is_gone() {
    play(|s| {
        s.set(NEW_WORKER, "1");
        lost_at_its_gate(s);
        s.run("tick");
        assert_eq!(s.opened(), 1, "a watcher that finds nothing starts nobody");
        let waits = "its worker is gone. A new one starts if a watcher finds something to fix";
        assert!(s.run("list").contains(waits));

        finds(s, "ci:1");
        s.behave("a", "working");
        s.run("tick");
        assert_eq!(s.opened(), 2, "{}", s.log());
        assert_eq!(s.status("a"), "gate");
        assert!(s.goal("a")["errand"]["sent_at"].is_number());
        let request = s.last_request("a");
        assert!(request.contains("You are a new worker"), "{request}");
        assert!(request.contains("> Build the thing"), "{request}");
        assert!(request.contains("> The build fails"), "{request}");
        assert_eq!(s.notices(), 2, "the gate and the new worker");

        s.extension("ci", "exit 0\n");
        s.finish("a");
        s.run("tick");
        assert_eq!(results(s), ["done"]);
        assert_eq!(s.status("a"), "gate");

        // It stays for what comes next, and knows the goal by now.
        finds(s, "ci:2");
        s.run("tick");
        assert_eq!(s.goal("a")["errand"]["key"], "ci:2", "{}", s.log());
        assert_eq!(s.opened(), 2);
        assert!(!s.last_request("a").contains("You are a new worker"));
    });
}

#[test]
fn a_new_worker_that_ends_too_is_the_last_one() {
    play(|s| {
        s.set(NEW_WORKER, "1");
        lost_at_its_gate(s);
        finds(s, "ci:1");
        s.behave("a", "working");
        s.run("tick");
        s.worker_exits("a");
        for key in ["ci:2", "ci:3"] {
            finds(s, key);
            s.run("tick");
        }
        assert_eq!(results(s), ["failed"]);
        assert_eq!(s.opened(), 2, "{}", s.log());
        assert_eq!(s.notices(), 3, "the gate, the new worker and the failure");
        let list = s.run("list");
        assert!(list.contains("a new one has failed at this gate"), "{list}");
        s.run("approve a");
        assert_eq!(s.status("a"), "done");
    });
}

/// How the log says that a start failed for a reason that may pass
const ANOTHER: &str = "that may pass, so there is another attempt";

#[test]
fn a_new_worker_that_cannot_start_for_a_moment_is_started_again() {
    play_on_one_terminal(|s| {
        s.repository();
        s.set(NEW_WORKER, "1");
        lost_at_its_gate(s);
        finds(s, "ci:1");
        s.agent_is_whole(false);
        s.run("tick");
        assert!(s.log().contains(ANOTHER), "{}", s.log());
        assert!(s.run("list").contains("another attempt in "));
        s.agent_is_whole(true);
        s.behave("a", "working");
        s.minute_passes("a");
        s.run("tick");
        let goal = s.goal("a");
        assert!(goal["errand"]["sent_at"].is_number(), "{}", s.log());
        assert!(goal["failed_start"].is_null());
    });
}

/// Nobody could approve the gate until the next daemon.
#[test]
fn a_daemon_that_ends_gives_up_an_errand_whose_worker_waits_to_start_again() {
    play_on_one_terminal(|s| {
        s.repository();
        s.set(NEW_WORKER, "1");
        lost_at_its_gate(s);
        finds(s, "ci:1");
        s.agent_is_whole(false);
        let mut daemon = s.daemon();
        s.wait_until("the start fails", || s.log().contains(ANOTHER));
        s.run("stop");
        s.wait_until("the daemon ends", || !daemon.is_running());
        assert!(s.goal("a")["errand"].is_null(), "{}", s.log());
        s.run("approve a");
    });
}

#[test]
fn no_new_worker_starts_beside_uncommitted_changes() {
    play_on_one_terminal(|s| {
        s.repository();
        s.set(NEW_WORKER, "1");
        lost_at_its_gate(s);
        finds(s, "ci:1");
        let changed = s.worktree("a").join("mine.txt");
        fs::write(&changed, "by hand\n").unwrap();
        s.run("tick");
        s.run("tick");
        assert_eq!(s.opened(), 1, "{}", s.log());
        assert_eq!(s.notices(), 2, "the gate, and the changes once");
        let list = s.run("list");
        assert!(list.contains("uncommitted changes (1)"), "{list}");

        fs::remove_file(changed).unwrap();

        // Nobody can tell whether there are any.
        let link = s.worktree("a").join(".git");
        let whole = fs::read_to_string(&link).unwrap();
        fs::write(&link, "broken\n").unwrap();
        s.run("tick");
        assert_eq!(s.opened(), 1, "{}", s.log());
        assert!(s.log().contains("git does not answer about the work"));
        fs::write(&link, whole).unwrap();

        s.behave("a", "working");
        s.run("tick");
        assert_eq!(s.opened(), 2, "{}", s.log());
        let request = s.last_request("a");
        assert!(request.contains("to the branch pefleet/a."), "{request}");
    });
}

/// The worktree has had no setup yet, so it gets one before the new worker. Goes on once that runs. It ends when there
/// is a file `go`, or by itself, if the test fails.
fn starting(s: &mut Scene) -> Daemon {
    s.repository();
    s.set(NEW_WORKER, "1");
    lost_at_its_gate(s);
    finds(s, "ci:1");
    let (started, go) = (s.stage.dir.join("started"), s.stage.dir.join("go"));
    let setup = format!(
        "touch '{}'; for i in $(seq 300); do [ ! -e '{}' ] || break; sleep 0.1; done",
        started.display(),
        go.display()
    );
    s.set("PEFLEET_WORKTREE_SETUP", &setup);
    let daemon = s.daemon();
    s.wait_until("the setup runs", || started.exists());
    daemon
}

#[test]
fn a_daemon_that_is_stopped_while_the_new_worker_starts_gives_the_errand_up() {
    play_on_one_terminal(|s| {
        let mut daemon = starting(s);
        s.run("stop");
        daemon.ends();
        assert_eq!(results(s), ["failed"], "{}", s.log());
        assert_eq!(s.opened(), 1);
        // Nobody has to start a daemon for that.
        s.run("approve a");
        assert_eq!(s.status("a"), "done");
    });
}

#[test]
fn a_daemon_that_dies_while_the_new_worker_starts_leaves_the_goal_at_its_gate() {
    play_on_one_terminal(|s| {
        let mut daemon = starting(s);
        let errand = s.goal("a")["errand"].clone();
        assert!(errand["launched_at"].is_null() && errand["sent_at"].is_null());
        assert!(
            s.run("list")
                .contains("a new worker starts for an errand from ci: The build fails")
        );
        assert!(s.refused("approve a").contains("is on an errand from ci"));
        // A round of another process leaves it alone.
        s.run("tick");
        assert!(s.goal("a")["errand"].is_object(), "{}", s.log());
        daemon.signal(libc::SIGKILL);
        daemon.ends();
        fs::write(s.stage.dir.join("go"), "").unwrap();

        let _daemon = s.daemon();
        s.wait_until("the errand has failed", || results(s) == ["failed"]);
        finds(s, "ci:2");
        s.run("tick");
        assert_eq!(s.opened(), 1, "{}", s.log());
        assert_eq!(s.status("a"), "gate");
    });
}

/// With the shipped watcher, the request has to be enough to get through the shipped checks.
#[test]
fn a_new_worker_repairs_the_conflict_of_a_pull_request() {
    play_on_one_terminal(|s| {
        s.repository();
        s.set(NEW_WORKER, "1");
        s.set("PEFLEET_WATCH_SECS", "0");
        s.set("PEFLEET_GITHUB_RETRY_SECS", "0");
        let gh = root().join("tests/fake-gh");
        s.set("PEFLEET_GH", gh.to_str().unwrap());
        s.steps(&json!([
            {"name": "pr", "prompt": "P", "push": true, "checks": ["github/pr"]},
            {"name": "await-merge", "type": "gate", "watch": ["github/conflicts"], "watch_checks": ["github/pr"]}
        ]));
        s.run("add a A --steps-file steps.json");
        s.behave("a", "commit:one.txt");
        s.run("tick");
        s.pull("pefleet/a", 1, "OPEN");
        s.run("tick");
        assert_eq!(s.status("a"), "gate", "{}", s.log());
        s.worker_exits("a");

        s.change_pull(1, "mergeable", json!("CONFLICTING"));
        s.behave("a", "working");
        s.run("tick");
        assert_eq!(s.opened(), 2, "{}", s.log());
        let request = s.last_request("a");
        assert!(request.contains("> - pefleet/a, merge main into it"));
        assert!(request.contains("You may push"), "{request}");
        s.git(&format!(
            "-C {} commit -q --allow-empty -m merged",
            s.worktree("a").display()
        ));
        s.change_pull(1, "headRefOid", json!(s.tip("pefleet/a")));
        s.change_pull(1, "mergeable", json!("MERGEABLE"));
        s.finish("a");
        s.run("tick");
        assert_eq!(results(s), ["done"], "{}", s.log());
        assert_eq!(s.status("a"), "gate");
    });
}

/// Bring the goal `a` to a gate where `ci` watches it and has found nothing so far. Its worker is idle.
fn at_its_gate(s: &mut Scene) {
    s.set("PEFLEET_WATCH_SECS", "0");
    s.extension("ci", "exit 0\n");
    s.steps(&json!([
        {"name": "impl", "prompt": "IMPL"},
        {"name": "review", "type": "gate", "watch": ["ci"]}
    ]));
    s.run("add a 'goal a' --steps-file steps.json");
    s.run("tick");
    s.run("tick");
    assert_eq!(s.status("a"), "gate", "{}", s.log());
}

/// The same, and `ci` has found something that the worker is busy with
fn on_an_errand(s: &mut Scene) {
    at_its_gate(s);
    finds(s, "ci:1");
    s.behave("a", "working");
    s.run("tick");
    assert_eq!(s.goal("a")["errand"]["key"], "ci:1", "{}", s.log());
}

/// The old token is still on the screen of each terminal.
#[test]
fn a_rejection_cancels_the_errand_and_its_token() {
    play(|s| {
        on_an_errand(s);
        let old = s.token("a");
        s.run("reject a 'use another index'");
        let goal = s.goal("a");
        assert_eq!(goal["status"], "waiting");
        assert!(goal["errand"].is_null());
        assert_eq!(goal["errands"][0]["result"], "cancelled");

        s.finish("a");
        s.run("tick");
        assert_eq!(s.status("a"), "running");
        assert_eq!(s.goal("a")["step"], 0);
        let request = s.last_request("a");
        assert!(request.contains("use another index"), "{request}");
        assert!(request.contains("It no longer counts"), "{request}");

        s.declares("a", &old, "idle 200");
        s.run("tick");
        assert_eq!(s.goal("a")["step"], 0, "the old token completes nothing");
    });
}

/// The errand of `a` was being sent by this process
fn being_sent_by(s: &Scene, pid: u32) {
    let mut errand = s.goal("a")["errand"].clone();
    errand["sent_at"] = Value::Null;
    errand["sender"] = pid.into();
    s.edit("a", "errand", errand);
}

/// Whether it has arrived is looked up on each terminal.
#[test]
fn an_errand_that_was_being_sent_when_its_sender_stopped_is_not_sent_again() {
    play(|s| {
        on_an_errand(s);
        s.extension("ci", "exit 0\n");
        being_sent_by(s, std::process::id());
        s.run("tick");
        let errand = |s: &Scene| s.goal("a")["errand"].clone();
        assert!(
            errand(s)["sent_at"].is_null(),
            "another process is still sending it"
        );
        let mut long_ago = errand(s);
        long_ago["at"] = (long_ago["at"].as_i64().unwrap() - 100_000).into();
        s.edit("a", "errand", long_ago);
        s.run("tick");
        assert!(errand(s)["sent_at"].is_number(), "{}", s.log());

        let mut gone = std::process::Command::new("true").spawn().unwrap();
        gone.wait().unwrap();
        being_sent_by(s, gone.id());
        let mut daemon = s.daemon_with_usual_signals();
        s.wait_until("it is sent", || errand(s)["sent_at"].is_number());
        daemon.signal(libc::SIGTERM);
        daemon.ends();
        being_sent_by(s, gone.id());
        s.forget_requests("a");
        s.run("run");
        let goal = s.goal("a");
        assert_eq!(goal["errands"][0]["result"], "failed", "{}", s.log());
        assert_eq!(goal["status"], "gate");
        assert_eq!(s.prompts("a"), 2);
        assert_eq!(s.notices_about("errand of a failed"), 1);
    });
}

#[test]
fn an_errand_that_does_not_arrive_fails_and_leaves_the_goal_at_its_gate() {
    play_on_one_terminal(|s| {
        at_its_gate(s);
        finds(s, "ci:1");
        s.behave("a", "nodeliver");
        s.run("tick");
        s.run("tick");
        let goal = s.goal("a");
        assert_eq!(goal["errands"][0]["result"], "failed", "{}", s.log());
        assert_eq!(goal["status"], "gate");
        assert!(goal["park_reason"].is_null());
        assert_eq!(s.notices_about("errand of a failed"), 1);
        assert!(s.run("list").contains("its errand failed"));
        s.stage.agent("pf-a", "idle 80");
        s.run("approve a");
    });
}

/// The daemon that sent the errand of `a` is killed, and the next one is stopped while it waits for the answer. The
/// one after that sends nothing again, and none of them ends while the errand is out.
#[test]
fn an_errand_survives_daemons_that_are_stopped_or_killed() {
    play_on_one_terminal(|s| {
        at_its_gate(s);
        finds(s, "ci:1");
        s.behave("a", "working");
        let mut daemon = s.daemon_with_usual_signals();
        s.wait_until("the errand is sent", || {
            s.goal("a")["errand"]["sent_at"].is_number()
        });
        daemon.signal(libc::SIGKILL);
        assert_eq!(daemon.ends(), None);

        let mut daemon = s.daemon_with_usual_signals();
        // There is a round every 0.2 seconds.
        sleep(Duration::from_secs(1));
        assert!(daemon.is_running(), "{}", s.log());
        daemon.signal(libc::SIGTERM);
        daemon.ends();

        s.extension("ci", "exit 0\n");
        let mut daemon = s.daemon();
        sleep(Duration::from_secs(1));
        assert!(daemon.is_running(), "{}", s.log());
        s.finish("a");
        assert_eq!(daemon.ends(), Some(0));
        assert_eq!(results(s), ["done"], "{}", s.log());
        assert_eq!(s.prompts("a"), 2);
    });
}

/// The process that sends an errand is killed with its whole group before the worker has it. The next round finds
/// out that it has not arrived.
#[test]
fn an_errand_whose_sender_is_killed_while_it_sends_fails() {
    play_only_on("herdr", |s| {
        at_its_gate(s);
        finds(s, "ci:1");
        // It kills the group only if the round leads one, so that it cannot reach the tests.
        let herdr = s.stage.dir.join("herdr");
        let text = format!(
            "#!/usr/bin/env bash
if [ \"$1 $2\" = 'agent prompt' ]; then
  group=$(/bin/ps -o pgid= -p \"$PPID\" | tr -d ' ')
  [ \"$group\" != \"$PPID\" ] || kill -9 -- \"-$group\"
  exit 1
fi
exec '{}' \"$@\"",
            root().join("tests/fake-herdr").display()
        );
        script(&herdr, &text);
        s.set("PEFLEET_HERDR", herdr.to_str().unwrap());
        assert_eq!(s.try_run_in_a_group_of_its_own("tick"), None);
        s.forget("PEFLEET_HERDR");
        let errand = s.goal("a")["errand"].clone();
        assert!(
            errand.is_object() && errand["sent_at"].is_null(),
            "{errand}"
        );
        s.refused("approve a");

        s.run("tick");
        assert_eq!(results(s), ["failed"], "the next round notices");
        assert_eq!(s.prompts("a"), 1);
        s.run("approve a");
    });
}

const RETRIES: &str = "PEFLEET_GITHUB_CI_RETRY_WORKFLOWS";
const GRANT: &str = "github.invalid/o/r/7";

fn ci_data(s: &Scene) -> Value {
    let head = s.tip("pefleet/a");
    let base = s.tip("main");
    let repo = json!({"id":9,"full_name":"o/r"});
    let run = json!({"id":41,"node_id":"R","workflow_id":7,"head_sha":head,"head_branch":"pefleet/a",
        "repository":repo,"head_repository":repo,"event":"push","run_attempt":1,"status":"completed","conclusion":"failure"});
    let mut green = run.clone();
    green["id"] = json!(40);
    green["head_sha"] = json!(base);
    green["head_branch"] = json!("main");
    green["conclusion"] = json!("success");
    let job = json!({"id":51,"name":"build","run_id":41,"run_attempt":1,"head_sha":head,
        "check_run_url":"https://github.invalid/api/v3/repos/o/r/check-runs/51",
        "status":"completed","conclusion":"failure","started_at":"2026-01-01T00:00:00Z",
        "steps":[{"name":"Download","conclusion":"failure"}]});
    let mut second = job.clone();
    second["run_attempt"] = json!(2);
    second["steps"][0]["name"] = json!("Compile");
    let mut passed = job.clone();
    passed["run_id"] = json!(40);
    passed["head_sha"] = json!(base);
    passed["conclusion"] = json!("success");
    json!({
        "repos/o/r/pulls/1":{"number":1,"state":"open","head":{"sha":head,"ref":"pefleet/a","repo":repo},
            "base":{"sha":base,"ref":"main","repo":repo}},
        format!("repos/o/r/actions/runs?head_sha={head}&per_page=100"):{"total_count":1,"workflow_runs":[run]},
        format!("repos/o/r/actions/runs?head_sha={base}&per_page=100"):{"total_count":1,"workflow_runs":[green]},
        "repos/o/r/actions/runs/41":run,
        "repos/o/r/actions/runs/41/attempts/1/jobs?per_page=100":{"total_count":1,"jobs":[job]},
        "repos/o/r/actions/runs/40/attempts/1/jobs?per_page=100":{"total_count":1,"jobs":[passed]},
        "repos/o/r/actions/runs/41/attempts/2/jobs?per_page=100":{"total_count":1,"jobs":[second]},
        "repos/o/r/check-runs/51":{"node_id":"C","head_sha":head,"output":{"annotations_count":0}}
    })
}

fn ci_checks(s: &Scene, conclusion: &str) {
    ci_event(s, conclusion, "push");
}

fn ci_event(s: &Scene, conclusion: &str, event: &str) {
    let file = s.stage.stub.join("gh.json");
    let mut data: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    data[0]["checks"] = json!([{"__typename":"CheckRun","id":"C","name":"build","status":"COMPLETED","conclusion":conclusion,
      "startedAt":"2026-01-01T00:00:00Z","detailsUrl":null,
      "checkSuite":{"workflowRun":{"id":"R","event":event,"workflow":{"name":"CI"}}}}]);
    fs::write(file, data.to_string()).unwrap();
}

fn ci_at_gate(s: &mut Scene) -> Value {
    s.repository();
    s.git("remote add origin https://github.invalid/o/r.git");
    s.set("PEFLEET_WATCH_SECS", "0");
    s.set("PEFLEET_GH", root().join("tests/fake-gh").to_str().unwrap());
    s.steps(&json!([
        {"name":"pr","prompt":"P","push":true,"checks":["github/pr"]},
        {"name":"review","type":"gate","watch":["github/ci"],"watch_checks":["github/pr"]}
    ]));
    s.run("add a A --steps-file steps.json");
    s.behave("a", "commit:one.txt");
    s.run("tick");
    s.pull("pefleet/a", 1, "OPEN");
    s.change_pull(1, "url", json!("https://github.invalid/o/r/pull/1"));
    s.run("tick");
    assert_eq!(s.status("a"), "gate", "{}", s.log());
    s.behave("a", "working");
    let data = ci_data(s);
    ci_save(s, &data);
    ci_checks(s, "FAILURE");
    data
}

fn ci_save(s: &Scene, data: &Value) {
    fs::write(s.stage.stub.join("ci.json"), data.to_string()).unwrap();
}

fn ci_offer(s: &Scene) -> std::path::PathBuf {
    s.run("tick");
    let text = s.last_request("a");
    let file = s.goal_dir("a").join("ci-retry/offer.json");
    assert!(
        text.contains("flaky_test") && file.exists(),
        "{text}\n{}",
        s.log()
    );
    let offer: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    let id = offer["id"].as_str().unwrap();
    let answer = s.goal_dir("a").join(format!("ci-retry/answer-{id}.json"));
    assert!(text.contains(answer.to_str().unwrap()));
    let value = json!({"version":1,"offer":id,"head":s.tip("pefleet/a"),"base":s.tip("main"),"run":41,"attempt":1,
        "base_passed":true,"account_limit":false,"jobs":[{"id":51,"name":"build","cause":"network","reason":"download connection reset"}]});
    fs::write(&answer, value.to_string()).unwrap();
    s.finish("a");
    answer
}

fn posts(s: &Scene) -> usize {
    fs::read_to_string(s.stage.stub.join("ci-posts"))
        .unwrap_or_default()
        .lines()
        .count()
}

#[test]
fn ci_retry_waits_for_the_new_attempt_and_reports_both_failures() {
    for outcome in [
        "success",
        "failure",
        "lost",
        "off",
        "wrong workflow",
        "offline",
        "duplicate",
        "retargeted",
    ] {
        play_on_one_terminal(|s| {
            if outcome != "off" {
                s.set(
                    RETRIES,
                    if outcome == "wrong workflow" {
                        "github.invalid/o/r/8"
                    } else {
                        GRANT
                    },
                );
            }
            let mut data = ci_at_gate(s);
            if outcome == "duplicate" {
                let mut steps = s.goal("a")["steps"].clone();
                steps[1]["watch_checks"] = json!([{"run":"github/pr"},"github/pr"]);
                s.edit("a", "steps", steps);
            }
            if matches!(outcome, "lost" | "retargeted") {
                let mut pr = data["repos/o/r/pulls/1"].clone();
                if outcome == "retargeted" {
                    pr["base"]["ref"] = json!("other");
                }
                let run = &mut data["repos/o/r/actions/runs/41"];
                run["event"] = json!("pull_request");
                run["pull_requests"] = json!([pr]);
                let run = run.clone();
                data[format!(
                    "repos/o/r/actions/runs?head_sha={}&per_page=100",
                    s.tip("pefleet/a")
                )]["workflow_runs"][0] = run;
                ci_save(s, &data);
                ci_event(s, "FAILURE", "pull_request");
            }
            if matches!(
                outcome,
                "off" | "wrong workflow" | "duplicate" | "retargeted"
            ) {
                s.run("tick");
                assert!(
                    s.last_request("a")
                        .contains("ask for a human decision with the reason")
                );
                assert!(!s.goal_dir("a").join("ci-retry").exists());
                assert_eq!(posts(s), 0);
                return;
            }
            let answer = ci_offer(s);
            if outcome == "failure" {
                let text = fs::read_to_string(&answer)
                    .unwrap()
                    .replace("connection reset", &"connection reset ".repeat(12));
                fs::write(answer, text).unwrap();
            }
            if outcome == "lost" {
                fs::write(s.stage.stub.join("ci-lost"), "").unwrap();
            }
            s.run("tick");
            assert_eq!(posts(s), 1, "{}", s.log());
            if outcome == "lost" {
                assert_eq!(results(s), ["failed"]);
                s.run("tick");
                assert_eq!(posts(s), 1);
                return;
            }
            assert!(s.log().contains("download connection reset"), "{}", s.log());
            assert_eq!(results(s), ["done"]);
            // Forget the errand history and disable new retries. The receipt must still count.
            s.edit("a", "errands", json!([]));
            s.set(RETRIES, "");
            let notices = s.notices();
            if outcome == "offline" {
                s.github_is_down();
                s.run("tick");
                assert_eq!(s.notices(), notices + 1, "{}", s.log());
                assert_eq!(posts(s), 1);
                return;
            }
            s.run("tick");
            assert_eq!(s.notices(), notices, "{}", s.log());
            let run = &mut data["repos/o/r/actions/runs/41"];
            run["run_attempt"] = json!(2);
            run["status"] = json!("in_progress");
            run["conclusion"] = Value::Null;
            ci_save(s, &data);
            s.run("tick");
            assert_eq!(s.notices(), notices);
            data["repos/o/r/actions/runs/41"]["status"] = json!("completed");
            data["repos/o/r/actions/runs/41"]["conclusion"] = json!(outcome);
            ci_save(s, &data);
            ci_checks(s, &outcome.to_uppercase());
            s.run("tick");
            if outcome == "failure" {
                let note = s.goal("a")["watching"]["github/ci"]["note"].to_string();
                assert!(
                    note.contains("download connection reset") && note.contains("Compile"),
                    "{note}"
                );
                assert_eq!(s.notices(), notices + 1);
            } else {
                assert_eq!(s.notices(), notices, "{}", s.log());
                ci_checks(s, "FAILURE");
                s.set(RETRIES, GRANT);
            }
            s.run("tick");
            assert_eq!(posts(s), 1);
            assert!(s.goal("a")["errand"].is_null());
            assert_eq!(s.notices(), notices + 1);
        });
    }
}

#[test]
fn ci_retry_rechecks_the_answer_and_live_evidence() {
    for fault in [
        "base",
        "account",
        "attempt",
        "head",
        "job",
        "revoked",
        "missing",
        "newer",
        "ledger",
        "reserved",
        "placeholder",
        "partial",
        "no answer",
    ] {
        play_on_one_terminal(|s| {
            s.set(RETRIES, GRANT);
            let mut data = ci_at_gate(s);
            let answer = ci_offer(s);
            match fault {
                "no answer" => fs::remove_file(answer).unwrap(),
                "reserved" => {
                    let offer: Value = serde_json::from_slice(
                        &fs::read(s.goal_dir("a").join("ci-retry/offer.json")).unwrap(),
                    )
                    .unwrap();
                    let prior = json!({"version":1,"records":[{"goal":"other","offer":"earlier",
                        "target":offer["evidence"]["target"],"reason":"earlier failure","polls":0,"at":1,"outcome":"Reserved"}]});
                    fs::write(
                        s.stage.home().join("ci-retry/progress.json"),
                        prior.to_string(),
                    )
                    .unwrap();
                }
                "placeholder" => {
                    let text = fs::read_to_string(&answer)
                        .unwrap()
                        .replace("download connection reset", "REPLACE");
                    fs::write(answer, text).unwrap();
                }
                "partial" => {
                    data["repos/o/r/actions/runs/41/attempts/1/jobs?per_page=100"]["total_count"] =
                        json!(101)
                }
                "base" => {
                    data["repos/o/r/actions/runs/40/attempts/1/jobs?per_page=100"]["jobs"][0]["conclusion"] =
                        json!("failure")
                }
                "account" => {
                    data["repos/o/r/check-runs/51"]["output"]["annotations_count"] = json!(1);
                    data["repos/o/r/check-runs/51/annotations?per_page=100"] =
                        json!([{"message":"Account spending limit"}]);
                }
                "attempt" => data["repos/o/r/actions/runs/41"]["run_attempt"] = json!(2),
                "head" => data["repos/o/r/pulls/1"]["head"]["sha"] = json!("a".repeat(40)),
                "job" => {
                    let text = fs::read_to_string(&answer)
                        .unwrap()
                        .replace("build", "other");
                    fs::write(answer, text).unwrap();
                }
                "revoked" => s.set(RETRIES, ""),
                "missing" => data["repos/o/r/actions/runs/41"] = Value::Null,
                "newer" => {
                    data[format!(
                        "repos/o/r/actions/runs?head_sha={}&per_page=100",
                        s.tip("pefleet/a")
                    )]["workflow_runs"][0]["node_id"] = json!("other")
                }
                _ => fs::write(s.stage.home().join("ci-retry/progress.json"), "broken").unwrap(),
            }
            ci_save(s, &data);
            s.run("tick");
            assert_eq!(posts(s), 0, "{fault}");
            assert_eq!(results(s), ["failed"], "{fault}: {}", s.log());
        });
    }
}
