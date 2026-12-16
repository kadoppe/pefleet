//! Gates: what opens one without a person, and what is known about it afterwards

use std::fs;

use serde_json::{Value, json};

use crate::common::{read, root, script, write};
use crate::inbox::write_card;
use crate::scene::{Scene, play_on_one_terminal};

#[test]
fn what_opened_without_a_person_can_be_looked_at_later_also_when_the_goal_is_gone() {
    play_on_one_terminal(|s| {
        s.repository();
        s.extension("gate/small", "echo '1 line in 1 file'");
        s.steps(&json!([
            {"name": "impl", "prompt": "I"},
            {"name": "look", "type": "gate", "approve_if": ["gate/small"]},
        ]));
        assert_eq!(s.run("opened"), "No gate has opened without a person\n");
        s.run("add a A --steps-file steps.json");
        s.behave("a", "commit:work.txt");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "done");

        let shown = s.run("opened --since 1h");
        assert!(shown.contains("  a (done)\n"), "{shown}");
        assert!(shown.contains("  look (gate/small: 1 line in 1 file)\n"));
        // The last line is a command that shows the work.
        let diff = shown.lines().last().unwrap().trim();
        let diff = s.git(diff.strip_prefix("git ").unwrap());
        assert!(diff.contains("+++ b/work.txt"), "{diff}");

        let mut before: Value = serde_json::from_str(&s.run("opened --json")).unwrap();
        assert_eq!(before["commit"], *s.tip("pefleet/a").trim());
        assert!(before["repo"].is_string());
        s.run("rm a");
        let after: Value = serde_json::from_str(&s.run("opened --json --since 1h")).unwrap();
        before["status"] = json!("removed");
        assert_eq!(after, before);

        // Another goal with the same name has nothing to do with it.
        s.run("add a again");
        assert!(s.run("opened").contains("  a (removed)\n"));
        s.run("check");
    });
}

#[test]
fn wait_leaves_out_what_the_same_agent_has_just_decided_and_nothing_else() {
    const SESSION: &str = "CLAUDE_CODE_SESSION_ID";
    play_on_one_terminal(|s| {
        s.steps(&json!([
            {"name": "design", "prompt": "D"},
            {"name": "one", "type": "gate"},
            {"name": "two", "type": "gate"},
            {"name": "impl", "prompt": "I"},
            {"name": "three", "type": "gate"},
        ]));
        s.set("PEFLEET_TICK_SECS", "60"); // Nobody misses a daemon here.
        s.set(SESSION, "");
        s.run("add a A --steps-file steps.json");
        s.run("wait --timeout-min 0");
        s.run("tick");
        s.run("tick");
        s.set(SESSION, "me");
        let said = s.run("wait --timeout-min 0");
        assert!(said.contains(" gate a: "), "a round is no command: {said}");

        let memory = s.home().join("wait.json");
        let before = fs::read(&memory).unwrap();
        let said = s.run("approve a");
        assert_eq!(s.step("a"), "3/5 two");
        assert!(!said.contains("COMMAND"), "{said}");
        let told = |s: &mut Scene, session: &str, more: &str| {
            fs::write(&memory, &before).unwrap();
            s.set(SESSION, session);
            s.run(&format!("wait --timeout-min 0{more}"))
        };
        for (session, more) in [("another", ""), ("", ""), ("me", " --json")] {
            let said = told(s, session, more);
            assert!(said.contains("3/5 two"), "{session}{more}: {said}");
            assert!(!said.contains("timeout"), "{session}{more}: {said}");
        }
        let said = told(s, "me", "");
        assert!(said.contains(" timeout: nothing new"), "{said}");
        assert_eq!(said.lines().count(), 1, "{said}");

        // What comes of it later is news.
        s.run("approve a");
        s.run("tick");
        s.run("tick");
        let said = s.run("wait --timeout-min 0");
        assert!(said.contains(" gate a: waiting for a person at 5/5 three"));
        assert_eq!(said.lines().count(), 1, "{said}");
    });
}

#[test]
fn an_agent_hears_after_its_command_that_nobody_waits() {
    play_on_one_terminal(|s| {
        s.steps(&json!([
            {"name": "design", "prompt": "D"},
            {"name": "one", "type": "gate"},
            {"name": "two", "type": "gate"},
        ]));
        s.set("PEFLEET_TICK_SECS", "60"); // Nobody misses a daemon here.
        s.set("CLAUDE_CODE_SESSION_ID", "me");
        let hints = |said: &str| {
            let lines = said.lines();
            let hints = lines.filter(|line| line.starts_with("Nobody waits for news"));
            assert!(hints.clone().all(|line| line.ends_with("pefleet wait")));
            hints.count()
        };
        assert_eq!(hints(&s.run("add a A --steps-file steps.json")), 1);
        s.run("wait --timeout-min 0"); // It has ended, so it does not count.
        s.run("tick");
        s.run("tick");
        assert_eq!(hints(&s.run("reject a 'not yet'")), 1);
        s.run("tick");
        s.run("tick");
        assert_eq!(hints(&s.run("approve a")), 1);
        s.run("add b B");
        s.behave("b", "human");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("b"), "park");
        s.behave("b", "nodeliver");
        let said = s.refused("continue b 'go on'");
        assert_eq!(hints(&said), 1, "the request did not arrive: {said}");
        assert_eq!(hints(&s.refused("continue c")), 0, "there is no such goal");
        s.behave("b", "human");
        assert_eq!(hints(&s.run("continue b 'go on'")), 1);
        s.run("tick");
        assert_eq!(s.status("b"), "park");
        s.finish("b");
        assert_eq!(hints(&s.run("accept b")), 1, "a is at its gate");
        assert_eq!(s.status("b"), "done");

        assert_eq!(hints(&s.run("approve a")), 0, "all is done");
    });
}

#[test]
fn nobody_hears_of_it_while_somebody_waits_or_without_an_agent() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_TICK_SECS", "60"); // Nobody misses a daemon here.
        assert!(!s.run("add a A").contains("Nobody waits"), "by hand");

        s.set("CLAUDE_CODE_SESSION_ID", "me");
        assert!(s.run("add b B").contains("Nobody waits"));
        let mut waits = s.wait_in_background();
        // It has the file before it writes this one.
        let memory = s.home().join("wait.json");
        s.wait_until("it waits", || memory.exists());
        let said = s.run("add c C");
        assert!(!said.contains("Nobody waits"), "{said}");
        assert!(waits.is_running());

        // However it ends
        drop(waits);
        assert!(s.run("add d D").contains("Nobody waits"));
    });
}

#[test]
fn whoever_takes_work_over_can_say_what_the_person_has_to_decide() {
    play_on_one_terminal(|s| {
        s.repository();
        s.steps(&json!([
            {"name": "impl", "prompt": "I"},
            {"name": "look", "type": "gate", "note": "read the diff"},
        ]));
        let place = s.existing_work("old");
        let adopt = format!("adopt a A --steps-file steps.json --branch old --worktree {place}");
        assert!(
            s.refused(&format!("{adopt} --at look --note ''"))
                .contains("--note is empty")
        );
        let said = s.refused(&format!("{adopt} --at look --park why"));
        assert!(said.contains("Use --note"), "{said}");
        s.run(&format!("{adopt} --at look --note 'keep the index?'"));
        assert_eq!(s.notices(), 1);

        let shown = |s: &Scene| {
            let gate: Value = serde_json::from_str(&s.run("gates")).unwrap();
            let state: Value = serde_json::from_str(&s.run("state")).unwrap();
            let need = state["goals"][0]["needs_person"]["text"].clone();
            (s.run("list"), gate["note"].clone(), need)
        };
        let both = "keep the index?; read the diff";
        let (list, gate, state) = shown(s);
        assert!(list.contains(&format!("s: {both}\n")), "{list}");
        assert_eq!((gate, state), (json!(both), json!(both)));

        s.run("reject a 'no, drop it'");
        s.behave("a", "commit:work.txt");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "gate");
        let (list, gate, state) = shown(s);
        assert!(list.contains("s: read the diff\n"), "{list}");
        assert_eq!(
            (gate, state),
            (json!("read the diff"), json!("read the diff"))
        );
    });
}

#[test]
fn a_note_of_a_gate_names_the_same_things_as_the_request_of_a_step() {
    play_on_one_terminal(|s| {
        s.repository();
        const NAMES: &str = "{{id}} {{branch}} {{base}} {{target}} {{state}}/design.md";
        let note = format!("{NAMES} {{{{other}}}}");
        let prompts = s.home().join("prompts");
        fs::create_dir_all(&prompts).unwrap();
        fs::write(prompts.join("work.md"), NAMES).unwrap();
        s.steps(&json!([
            {"name": "impl", "prompt_file": "work.md"},
            {"name": "look", "type": "gate", "note": note},
        ]));
        let notify = s.home().join("extensions/notify");
        s.extension("notify", "printf '%s' \"$2\" > \"$0.said\"");
        s.set("PEFLEET_NOTIFY", notify.to_str().unwrap());

        s.run("add a A --steps-file steps.json");
        let base = s.tip("main").trim().to_string();
        let file = s.goal_dir("a").join("design.md");
        let names = format!("a pefleet/a {base} main {}", file.display());
        s.behave("a", "commit:work.txt");
        s.run("tick");
        let request = s.last_request("a");
        assert!(request.contains(&format!("\n{names}\n")), "{request}");
        s.run("tick");
        assert_eq!(s.status("a"), "gate");

        let shown = format!("{names} {{{{other}}}}");
        let list = s.run("list");
        assert!(list.contains(&format!("s: {shown}\n")), "{list}");
        let gate: Value = serde_json::from_str(&s.run("gates")).unwrap();
        assert_eq!(gate["note"], json!(shown));
        // `top` draws this object.
        let state: Value = serde_json::from_str(&s.run("state")).unwrap();
        let need = &state["goals"][0]["needs_person"];
        assert_eq!(need["text"], json!(shown));
        let said = fs::read_to_string(notify.with_extension("said")).unwrap();
        assert_eq!(said, format!("2/2 look  {shown}"));
        assert_eq!(s.goal("a")["steps"][1]["note"], json!(note));
    });
}

#[test]
fn a_change_of_documents_opens_a_gate_and_anything_else_waits() {
    play_on_one_terminal(|s| {
        s.repository();
        s.steps(&json!([
            {"name": "impl", "prompt": "I"},
            {"name": "look", "type": "gate", "approve_if": ["gate/docs"]},
        ]));
        let conf = "PEFLEET_GATE_PROTECTED='^rules/'\n";
        fs::write(s.home().join("pefleet.conf"), conf).unwrap();
        for (id, file) in [("a", "docs/a.md"), ("b", "src/b.rs"), ("c", "rules/c.md")] {
            s.run(&format!("add {id} {id} --steps-file steps.json"));
            s.behave(id, &format!("commit:{file}"));
        }
        let _daemon = s.daemon();
        // pefleet writes the queue first, and then the log.
        s.wait_until("the log has all three answers", || {
            let log = s.log();
            [
                " (gate/docs: 1 line in 1 document)",
                "GATE b: waiting for a person at 2/2 look (gate/docs: src/b.rs is no document)",
                "(gate/docs: rules/c.md is protected)",
            ]
            .iter()
            .all(|answer| log.contains(answer))
        });
        assert_eq!(s.status("a"), "done");
        for id in ["b", "c"] {
            assert_eq!(s.goal(id)["conditions"]["state"], "person", "{id}");
        }
    });
}

#[test]
fn a_verdict_that_names_a_commit_does_not_count_for_work_that_came_later() {
    play_on_one_terminal(|s| {
        s.repository();
        s.steps(&json!([
            {"name": "impl", "prompt": "I"},
            {"name": "look", "type": "gate"},
            {"name": "more", "type": "gate"},
        ]));
        s.run("add a A --steps-file steps.json");
        s.behave("a", "commit:work.txt");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "gate");

        let dir = s.home().join("verdicts");
        fs::create_dir_all(&dir).unwrap();
        let give = |verdict: &str, change: &dyn Fn(&mut Value)| {
            // As an adapter does it: everything about the stop comes from `gates`.
            let gate: Value = serde_json::from_str(&s.run("gates")).unwrap();
            let mut answer = json!({"verdict": verdict, "feedback": "again"});
            for key in ["goal", "gate", "since", "commit"] {
                answer[key] = gate[key].clone();
            }
            change(&mut answer);
            fs::write(dir.join("v.json"), answer.to_string()).unwrap();
            s.run("tick");
            assert!(!dir.join("v.json").exists());
        };

        // No full name of a commit
        give("approve", &|answer| answer["commit"] = json!("3f2a9c1b7e"));
        give("approve", &|answer| answer["commit"] = json!(5));
        // Somebody works on the branch after the goal has arrived.
        let tree = s.worktree("a").display().to_string();
        let (old, later) = (s.tip("pefleet/a"), "commit -q --allow-empty -m later");
        s.git(&format!("-C {tree} {later}"));
        let new = s.tip("pefleet/a");
        for verdict in ["approve", "reject"] {
            give(verdict, &|answer| {
                assert_eq!(answer["commit"], *old.trim());
            });
        }
        assert_eq!(s.step("a"), "2/3 look");
        let log = s.log();
        assert_eq!(log.matches("VERDICT ignored: v.json (").count(), 4, "{log}");
        assert!(log.contains("(commit is not a string)"), "{log}");
        assert!(log.contains("(commit is not the full name of a commit"));
        let why = format!(
            "(the work of a has changed since: the verdict is for commit {}, and the branch is at {})",
            old.trim(),
            new.trim()
        );
        assert_eq!(log.matches(&why).count(), 2, "{log}");

        // One that has seen the new work, and one that names no commit, like those of older adapters
        give("approve", &|answer| answer["commit"] = json!(new.trim()));
        assert_eq!(s.step("a"), "3/3 more");
        s.git(&format!("-C {tree} {later}"));
        give("approve", &|answer| answer["commit"] = Value::Null);
        assert_eq!(s.status("a"), "done");
    });
}

#[test]
fn the_gate_of_full_pr_watches_the_pull_requests() {
    play_on_one_terminal(|s| {
        s.repository();
        s.set("PEFLEET_WATCH_SECS", "0");
        s.set("PEFLEET_GITHUB_RETRY_SECS", "0");
        let gh = root().join("tests/fake-gh");
        s.set("PEFLEET_GH", gh.to_str().unwrap());
        let pipeline: Value =
            serde_json::from_str(&read(&root().join("pipelines/full-pr.json"))).unwrap();
        // `github/pr` writes the prs.json that the watchers read.
        s.steps(&json!([
            {"name": "pr", "prompt": "P", "push": true, "any_branch": true, "checks": ["github/pr"]},
            pipeline.as_array().unwrap().last(),
        ]));
        let split_into = |branch: &str| {
            let segment =
                json!({"name": "all", "branch": branch, "base": "main", "releasable_why": "w"});
            let file = s.goal_dir("a").join("segments.json");
            fs::write(file, json!({"segments": [segment]}).to_string()).unwrap();
        };
        let place = s.worktree("a");
        let work = format!("-C {} commit -q --allow-empty -m", place.display());

        s.run("add a A --steps-file steps.json");
        s.behave("a", "commit:one.txt");
        s.run("tick");
        fs::create_dir_all(s.goal_dir("a")).unwrap();
        split_into("pefleet/a");
        s.pull("pefleet/a", 1, "OPEN");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "gate", "{}", s.log());
        assert!(s.goal("a")["errands"].is_null(), "there is nothing to fix");
        s.github_is_down();
        s.run("tick");
        s.github_is_back();
        assert_eq!(s.notices(), 1, "only the gate itself was announced");

        s.change_pull(1, "mergeable", json!("CONFLICTING"));
        s.behave("a", "working");
        s.run("tick");
        let key = s.goal("a")["errand"]["key"].clone();
        assert!(key.as_str().unwrap().starts_with("conflict:1@"), "{key}");
        let request = s.last_request("a");
        assert!(request.contains("> - pefleet/a, merge main into it"));
        assert!(request.contains("You may push"), "{request}");

        // Both checks of the errand can send the worker back.
        s.git(&format!("{work} merged"));
        s.finish("a");
        s.run("tick");
        let request = s.last_request("a");
        assert!(request.contains("are at different commits"), "{request}");
        assert!(s.goal("a")["errand"].is_object());
        s.git("branch part main");
        s.git(&format!("-C {} switch -q part", place.display()));
        s.git(&format!("{work} nothing"));
        fs::write(place.join("two.txt"), "2\n").unwrap();
        s.git(&format!("-C {} add two.txt", place.display()));
        s.git(&format!("{work} two"));
        split_into("part");
        s.finish("a");
        s.run("tick");
        let request = s.last_request("a");
        let missing = "has never had the same files as pefleet/a";
        assert!(request.contains(missing), "{request}");

        s.git(&format!("-C {} switch -q pefleet/a", place.display()));
        split_into("pefleet/a");
        let head = s.tip("pefleet/a").trim().to_string();
        s.change_pull(1, "headRefOid", json!(head));
        s.change_pull(1, "mergeable", json!("MERGEABLE"));
        s.finish("a");
        s.run("tick");
        let goal = s.goal("a");
        assert_eq!(goal["errands"][0]["result"], "done", "{}", s.log());
        assert_eq!(goal["status"], "gate");
        let known: Value = serde_json::from_str(&read(&s.goal_dir("a").join("prs.json"))).unwrap();
        assert_eq!(known[0]["headRefOid"], *head);

        s.change_pull(
            1,
            "checks",
            json!([{
                "__typename": "CheckRun", "name": "lint", "status": "COMPLETED", "conclusion": "FAILURE",
                "startedAt": "2026-01-01T00:00:00Z", "detailsUrl": "https://ci.invalid/lint",
                "checkSuite": {"workflowRun": {"event": "pull_request", "workflow": {"name": "w"}}},
            }]),
        );
        s.behave("a", "human");
        s.run("tick");
        let request = s.last_request("a");
        assert!(request.contains("> - lint: https://ci.invalid/lint"));
        s.run("tick");
        let errand = &s.goal("a")["errands"][1];
        assert_eq!(errand["result"], "failed", "{}", s.log());
        assert_eq!(errand["key"], format!("ci:{}", &head[..12]));
        let notices = s.stage.calls("notify.log");
        let failed = |notice: &&String| notice.contains("errand of a failed");
        assert_eq!(notices.iter().filter(failed).count(), 1, "{notices:?}");
        s.run("tick");
        assert_eq!(s.prompts("a"), 5, "the same key gets no second errand");
    });
}

/// `examples/crit-adapter.sh` with a stand-in for crit. A review there ends in more ways than with a decision.
#[test]
fn comments_in_a_review_tool_go_to_the_worker() {
    play_on_one_terminal(|s| {
        s.repository();
        let crit = root().join("tests/fake-crit");
        s.set("CRIT", crit.to_str().unwrap());
        s.steps(&json!([
            {"name": "impl", "prompt": "I"},
            {"name": "look", "type": "gate"},
        ]));
        s.run("add a A --steps-file steps.json");
        let adapter = root().join("examples/crit-adapter.sh");
        let adapter = format!("'{}' \"$@\"; echo \"ends with $?\"", adapter.display());
        // What the person does in crit, and what the adapter says then
        let review = |person: &str, words: &[&str]| {
            script(&s.stage.stub.join("crit-person"), person);
            s.run_script(&adapter, words)
        };
        let said = review("echo finish", &["a"]);
        assert!(said.contains("a is not at a gate"), "{said}");

        s.behave("a", "commit:work.txt");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "gate");
        let verdicts = s.home().join("verdicts");
        let written = || match fs::read_dir(&verdicts) {
            Ok(files) => files
                .filter(|f| f.as_ref().unwrap().path().is_file())
                .count(),
            Err(_) => 0,
        };
        // The person approves, without having said that this is to count.
        let said = review("echo finish", &["a"]);
        assert!(said.contains("pefleet approve a\nends with 1\n"), "{said}");
        assert_eq!(written(), 0);

        // It is no advice to approve what came during the review.
        let tree = s.worktree("a").display().to_string();
        let later = format!("git -C '{tree}' commit -q --allow-empty -m later");
        let said = review(&format!("{later}; echo finish"), &["a"]);
        assert!(said.contains("has moved on during the review"), "{said}");
        assert!(!said.contains("pefleet approve"), "{said}");

        // pefleet with another answer about the gate: still asking the conditions, or at a later stop each time
        for (change, why) in [
            (
                ".conditions = {state: \"asking\"}",
                "still asking the conditions",
            ),
            (".since = '$$'", "has moved on during the review"),
        ] {
            let text = format!(
                "#!/bin/bash\nif [ $1 = gates ]; then pefleet gates | jq -c '{change}'; else exec pefleet \"$@\"; fi"
            );
            let other = s.stage.stub.join("other-pefleet");
            script(&other, &text);
            let with_it = format!("export PEFLEET='{}'; {adapter}", other.display());
            let said = s.run_script(&with_it, &["a", "--approve"]);
            assert!(said.contains(why), "{said}");
            assert_eq!(written(), 0);
        }
        // Without the line that names the session, comments could not be found.
        let config = s.stage.stub.join("crit-config.json");
        fs::write(&config, r#"{"quiet": true}"#).unwrap();
        let said = review("echo finish", &["a", "--approve"]);
        assert!(said.contains("has \"quiet\""), "{said}");
        assert_eq!(written(), 0);
        fs::remove_file(&config).unwrap();
        // Compared with the work itself, nothing is left to see.
        let said = review("echo finish", &["a", "--base", "pefleet/a"]);
        assert!(
            said.contains("a has no commits that are not in pefleet/a"),
            "{said}"
        );

        // With comments from the form of crit 0.25.1. A review that was cut off has them too.
        let file = s.stage.stub.join("crit-comments.json");
        let comment = || {
            let commit = s.tip("pefleet/a").trim().to_string();
            let comments = json!([
                {"scope": "review", "start_line": 0, "end_line": 0, "body": "Mostly fine", "head_sha": commit},
                {"scope": "file", "path": "my notes.txt", "start_line": 0, "end_line": 0, "body": "Needed?", "head_sha": commit},
                {"scope": "line", "path": "work.txt", "start_line": 2, "end_line": 4, "head_sha": commit,
                 "body": "Too long.\r\nSplit it", "replies": [{"author": "b", "body": "I agree"}]},
                {"scope": "line", "path": "work.txt", "start_line": 7, "end_line": 7, "side": "old",
                 "quote": "old name", "body": "Why?", "head_sha": "3f2a"},
            ]);
            fs::write(&file, comments.to_string()).unwrap();
        };
        comment();
        for (end, why) in [
            ("stop", "crit was stopped before you finished the review"),
            ("leave", "crit has ended without a decision"),
        ] {
            let said = review(&format!("echo {end}"), &["a", "--approve"]);
            assert!(said.contains(why), "{said}");
            assert!(said.contains("Nothing was passed on"), "{said}");
            assert!(said.ends_with("ends with 1\n"), "{said}");
            assert_eq!(written(), 0);
        }

        // Somebody works on the branch during the review, or after it and before the next round.
        let said = review(&format!("{later}; echo finish"), &["a"]);
        assert!(said.contains("a has moved on during the review"), "{said}");
        assert!(said.contains("- my notes.txt: Needed?"), "{said}");
        assert_eq!(written(), 0);
        let said = review("echo finish", &["a"]);
        assert!(said.ends_with("ends with 0\n"), "{said}");
        assert_eq!(written(), 1);
        s.git(&format!("-C {tree} commit -q --allow-empty -m later"));
        s.run("tick");
        assert_eq!(s.status("a"), "gate", "{}", s.log());
        assert!(s.log().contains("the work of a has changed since"));

        // A review of the work as it is now
        let calls = s.stage.stub.join("crit-calls.log");
        fs::remove_file(&calls).unwrap();
        comment();
        s.behave("a", "working");
        let said = review("echo finish", &["a"]);
        assert!(said.ends_with("ends with 0\n"), "{said}");
        let server = read(&s.stage.stub.join("crit-server"));
        let alive = format!(
            "kill -0 {} 2>/dev/null && echo yes || echo no",
            server.trim()
        );
        s.wait_until("its server has ended", || {
            s.run_script(&alive, &[]) == "no\n"
        });
        let range = format!(
            "--no-ignore --range {}..{}",
            s.tip("main").trim(),
            s.tip("pefleet/a").trim()
        );
        assert!(
            read(&calls).contains(&format!("repo.worktrees/a: {range}\n")),
            "{}",
            read(&calls)
        );
        s.run("tick");
        assert_eq!(s.step("a"), "1/2 impl", "{}", s.log());
        let expected = [
            "with the lines as they were there:",
            "- In general: Mostly fine",
            "- my notes.txt: Needed?",
            "- work.txt:2-4: Too long.",
            "  Split it",
            "  Reply: I agree",
            "- work.txt:7 (in the old version) (in commit 3f2a): about \"old name\": Why?",
        ];
        // The request can indent them.
        let request = s.last_request("a");
        let lines: Vec<_> = request.lines().map(str::trim).collect();
        let expected = expected.map(str::trim);
        assert!(lines.join("\n").contains(&expected.join("\n")), "{request}");

        s.finish("a");
        s.behave("a", "done");
        s.wait_until("it is at the gate again", || {
            s.run("tick");
            s.status("a") == "gate"
        });
        fs::write(&file, "[]").unwrap();
        let said = review("echo finish", &["a", "--approve"]);
        assert!(said.ends_with("ends with 0\n"), "{said}");
        s.run("tick");
        assert_eq!(s.status("a"), "done", "{}", s.log());
        assert_eq!(s.goal("a")["approvals"][0]["source"], "crit");
    });
}

/// The worker follows `examples/crit-story.md`, and `examples/crit-adapter.sh` gives its story to crit.
#[test]
fn a_story_of_the_worker_is_shown_only_with_the_commits_it_is_about() {
    play_on_one_terminal(|s| {
        s.repository();
        let crit = root().join("tests/fake-crit");
        s.set("CRIT", crit.to_str().unwrap());
        s.steps(&json!([
            {"name": "impl", "prompt": "I"},
            {"name": "look", "type": "gate"},
        ]));
        let rules = s.home().join("rules");
        fs::create_dir_all(&rules).unwrap();
        fs::copy(root().join("examples/crit-story.md"), rules.join("impl.md")).unwrap();
        s.run("add a A --steps-file steps.json");
        s.behave("a", "commit:work.txt");
        s.run("tick");
        // What the request tells the worker to run, and where the story goes then
        let request = s.last_request("a");
        let commands: Vec<_> = request
            .lines()
            .map(str::trim)
            .skip_while(|line| *line != "```bash")
            .skip(1)
            .take_while(|line| *line != "```")
            .collect();
        let commands = format!(
            "crit() {{ \"$CRIT\" \"$@\"; }}\ncd '{}' || exit 1\n{}",
            s.worktree("a").display(),
            commands.join("\n")
        );
        s.run("tick");
        assert_eq!(s.status("a"), "gate");
        let write_story = |text: &str| {
            let said = s.run_script(&commands, &[]);
            assert!(said.contains("# Author a crit story"), "{said}");
            let place = said.lines().last().unwrap();
            let place = place.strip_prefix("The story goes to: ").unwrap();
            fs::write(place, text).unwrap();
        };

        // What the adapter says, and the story that the person has seen
        let adapter = root().join("examples/crit-adapter.sh");
        let adapter = format!("'{}' a; echo \"ends with $?\"", adapter.display());
        let shown = s.stage.stub.join("crit-shown");
        let review = |person: &str| {
            script(&s.stage.stub.join("crit-person"), person);
            (s.run_script(&adapter, &[]), read(&shown))
        };

        // Nobody has asked for a story.
        let (said, story) = review("echo finish");
        assert!(!said.contains("story"), "{said}");
        assert_eq!(story, "");

        // crit does not take it. The review goes on.
        write_story("{}");
        let (said, story) = review("echo finish");
        assert!(said.contains("crit did not take the story"), "{said}");
        assert!(said.contains("story prologue must include"), "{said}");
        assert!(said.contains("pefleet approve a\nends with 1\n"), "{said}");
        assert_eq!(story, "");

        let told = |overview: &str| json!({"prologue": {"title": "T", "overview": overview, "key_changes": ["k"], "risks": ["r"]}});
        // It leaves something out. An approval is still what crit says about the review, and not about the story.
        let first = told("The first one").to_string();
        write_story(&first);
        let (said, story) = review("echo finish");
        assert!(said.contains("leaves out 1 of the changed"), "{said}");
        assert!(said.contains("pefleet approve a\nends with 1\n"), "{said}");
        assert_eq!(story, first);

        // The worker commits again, for example on an errand. crit itself would take the old story.
        let tree = s.worktree("a").display().to_string();
        fs::write(s.worktree("a").join("empty.txt"), "").unwrap();
        s.git(&format!("-C {tree} add empty.txt"));
        s.git(&format!("-C {tree} commit -q -m later"));
        let (said, story) = review("echo stop");
        assert!(said.contains("no story about exactly these"), "{said}");
        assert_eq!(story, "");

        // With a new one, the comments arrive as they do without a story, and no server is left.
        let mut second = told("The second one");
        second["support"] = json!([]);
        let second = second.to_string();
        write_story(&second);
        let commit = s.tip("pefleet/a").trim().to_string();
        let comments = json!([{"scope": "line", "path": "work.txt", "start_line": 2, "end_line": 4,
            "body": "Too long", "head_sha": commit}]);
        fs::write(
            s.stage.stub.join("crit-comments.json"),
            comments.to_string(),
        )
        .unwrap();
        let (said, story) = review("echo finish");
        assert!(said.ends_with("ends with 0\n"), "{said}");
        assert!(!said.contains("was left running"), "{said}");
        assert!(!said.contains("leaves out"), "{said}");
        // crit does not say that this file is in no chapter.
        assert!(said.contains("whole diff:\nempty.txt\n"), "{said}");
        assert_eq!(story, second);
        s.behave("a", "working");
        s.run("tick");
        assert_eq!(s.step("a"), "1/2 impl", "{}", s.log());
        let request = s.last_request("a");
        assert!(request.contains("- work.txt:2-4: Too long"), "{request}");
    });
}

#[test]
fn a_gate_that_needs_only_a_quick_decision_is_not_hidden_behind_a_review() {
    play_on_one_terminal(|s| {
        let steps = |gate: Value| json!([{"name": "work", "prompt": "W"}, gate]);
        s.steps(&steps(json!({"name": "review", "type": "gate"})));
        s.run("add long A --steps-file steps.json");
        s.steps(&steps(
            json!({"name": "decide", "type": "gate", "quick_decision": true}),
        ));
        s.run("add trial B --steps-file steps.json");
        s.run("tick");
        s.run("wait --timeout-min 0"); // From here on, it reads the log.
        s.finish("long");
        s.finish("trial");
        s.run("tick");
        assert_eq!(s.status("trial"), "gate");

        let each = |said: String| {
            let lines = said.lines().filter(|line| line.starts_with('{'));
            let all = lines.map(|line| serde_json::from_str::<Value>(line).unwrap());
            let quick = all.filter(|one| one["quick_decision"] == true);
            quick.map(|one| one["goal"].clone()).collect::<Vec<Value>>()
        };
        assert_eq!(each(s.run("gates")), ["trial"]);
        assert_eq!(each(s.run("wait --timeout-min 0 --json")), ["trial"]);
        assert_eq!(each(read(&s.home().join("history.jsonl"))), ["trial"]);
        let list = s.run("list");
        assert!(
            list.contains("1 goal waits for a quick decision: trial\n"),
            "{list}"
        );
        let inbox = s.run("inbox");
        assert!(
            inbox.find("trial").unwrap() < inbox.find("long").unwrap(),
            "{inbox}"
        );
    });
}

/// A goal with the design, the gate after it and the implementation of the shipped `full-trunk`. Its worker has the request
/// for the design, and has written it.
fn writes_design(s: &mut Scene) {
    s.repository();
    let shipped = read(&root().join("pipelines/full-trunk.json"));
    let shipped: Vec<Value> = serde_json::from_str(&shipped).unwrap();
    let mut steps = shipped[1..4].to_vec();
    steps[2].as_object_mut().unwrap().remove("checks");
    s.steps(&json!(steps));
    s.run("add a A --steps-file steps.json");
    s.behave("a", "working");
    s.run("tick");
    assert_eq!(s.step("a"), "1/3 design");
    write(&s.goal_dir("a").join("design.md"), "1. Old or new?");
}

/// The worker does what its request says if nothing is open.
#[track_caller]
fn says_nothing_open(s: &Scene) {
    let request = s.last_request("a");
    let line = request
        .lines()
        .find(|line| line.ends_with(" --nothing-open"));
    let (_, command) = line.expect(&request).rsplit_once("pefleet ").unwrap();
    let said = s.run(command);
    assert!(said.contains("will go past the gate decisions"), "{said}");
}

#[test]
fn a_goal_stops_before_the_code_only_as_long_as_its_worker_asks_something() {
    play_on_one_terminal(|s| {
        writes_design(s);
        write_card(s, "Which format?");
        let tip = s.tip("pefleet/a");
        s.run(&format!("card --goal a --commit {} card.json", tip.trim()));
        s.finish("a");
        s.run("tick");
        assert_eq!(s.step("a"), "2/3 decisions", "{}", s.log());
        assert_eq!(s.status("a"), "gate");
        assert!(s.run("inbox").contains("Which format?"));

        s.behave("a", "working");
        s.run("reject a '1: the old one'");
        s.run("tick");
        assert_eq!(s.step("a"), "1/3 design");
        let request = s.last_request("a");
        assert!(request.contains("A person has answered what you asked."));
        assert!(request.contains("- (from decisions) 1: the old one\n"));
        assert!(!request.contains("was rejected"), "{request}");

        says_nothing_open(s);
        s.finish("a");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.step("a"), "3/3 impl", "{}", s.log());
        assert_eq!(s.status("a"), "running");
        assert!(s.log().contains("SKIP a: decisions, nothing is open"));
        s.run("check");
    });
}

#[test]
fn a_question_survives_a_park_and_the_checks_of_the_step() {
    let ask = |s: &Scene| {
        write_card(s, "Which format?");
        let tip = s.tip("pefleet/a");
        s.run(&format!("card --goal a --commit {} card.json", tip.trim()));
    };
    play_on_one_terminal(|s| {
        writes_design(s);
        ask(s);
        let draft = s.worktree("a").join("draft");
        write(&draft, "");
        for _ in 0..2 {
            s.finish("a");
            s.run("tick");
        }
        assert_eq!(s.status("a"), "park", "{}", s.log());
        fs::remove_file(draft).unwrap();
        s.run("accept a");
        assert_eq!(s.step("a"), "2/3 decisions");
        assert!(s.run("inbox").contains("Which format?"));
    });
    play_on_one_terminal(|s| {
        s.repository();
        s.extension("own/look", "echo later; exit 30");
        s.steps(&json!([
            {"name": "design", "prompt": "D", "checks": ["own/look"]},
            {"name": "decisions", "type": "gate", "only_if_asked": true},
            {"name": "impl", "prompt": "I"},
        ]));
        s.run("add a A --steps-file steps.json");
        s.behave("a", "working");
        s.run("tick");
        says_nothing_open(s);
        s.finish("a");
        s.run("tick");
        assert_eq!(s.step("a"), "1/3 design", "{}", s.log());
        ask(s);
        s.extension("own/look", "exit 0");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.step("a"), "2/3 decisions", "{}", s.log());
    });
}

#[test]
fn a_goal_goes_on_to_the_code_if_its_worker_asks_nothing() {
    play_on_one_terminal(|s| {
        writes_design(s);
        says_nothing_open(s);
        s.finish("a");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.step("a"), "3/3 impl", "{}", s.log());
        assert_eq!(s.notices(), 0, "there was nothing for a person");
    });
}

#[test]
fn a_worker_that_does_not_say_whether_it_asks_something_hears_of_it_once() {
    play_on_one_terminal(|s| {
        writes_design(s);
        s.finish("a");
        s.run("tick");
        assert_eq!(s.step("a"), "1/3 design", "{}", s.log());
        let request = s.last_request("a");
        assert!(request.contains("you have not said whether"), "{request}");
        s.finish("a");
        s.run("tick");
        assert_eq!(s.status("a"), "park", "{}", s.log());

        // A person has read the design, and makes up for it.
        let said = s.run("card --goal a --nothing-open");
        assert!(said.contains("accept a"), "{said}");
        s.run("accept a");
        assert_eq!(s.step("a"), "3/3 impl", "{}", s.log());
    });
}
