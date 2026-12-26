//! Gates: what opens one without a person, and what is known about it afterwards

use std::fs;

use serde_json::{Value, json};

use crate::common::{now, read, root, write};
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
        // Readers of public state see this object.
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

#[test]
fn a_goal_with_commits_on_none_of_its_pull_requests_says_so_at_the_gate_and_when_done() {
    play_on_one_terminal(|s| {
        s.repository();
        s.set("PEFLEET_WATCH_SECS", "0");
        s.steps(&json!([
            {"name": "fix", "prompt": "F"},
            {"name": "await-review", "type": "gate", "watch": ["github/unpushed"]},
        ]));
        let note =
            "github/unpushed: 1 commit on pefleet/{id} is on none of the goal's pull requests";
        for id in ["a", "b"] {
            s.run(&format!("add {id} A --steps-file steps.json"));
            // The pull request has what the branch had before the fix, which the worker does not push.
            fs::create_dir_all(s.goal_dir(id)).unwrap();
            let pull = json!([{
                "branch": format!("pefleet/{id}"), "url": format!("https://github.invalid/pull/{id}"), "state": "OPEN",
                "isDraft": false, "headRefOid": s.tip("main").trim(), "baseRefName": "main",
            }]);
            fs::write(s.goal_dir(id).join("prs.json"), pull.to_string()).unwrap();
            s.behave(id, "commit:fix.txt");
        }
        s.run("tick");
        s.run("tick");
        s.run("tick");
        let list = s.run("list");
        for id in ["a", "b"] {
            assert_eq!(s.status(id), "gate", "{}", s.log());
            assert!(list.contains(&note.replace("{id}", id)), "{list}");
        }
        assert_eq!(s.notices_about("needs a person"), 2, "{}", s.log());

        // It does not stop the goal, and it stays when the goal is done.
        s.run("approve a");
        s.run("done b");
        s.run("tick");
        let list = s.run("list");
        for id in ["a", "b"] {
            assert_eq!(s.status(id), "done", "{}", s.log());
            assert!(list.contains(&note.replace("{id}", id)), "{list}");
        }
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
        s.run("card --ask --all");
        assert!(s.goal("a")["card_wish"].is_null());
        assert!(s.refused("card --ask a").contains("gate for questions"));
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

#[test]
fn a_person_pauses_a_goal_at_its_gate_and_every_view_says_so() {
    play_on_one_terminal(|s| {
        s.steps(&json!([
            {"name": "design", "prompt": "D"},
            {"name": "look", "type": "gate"},
            {"name": "impl", "prompt": "I"},
        ]));
        s.set("PEFLEET_TICK_SECS", "60"); // Nobody misses a daemon here.
        s.run("add a A --steps-file steps.json");
        s.run("add b B");
        let refused = s.refused("pause b");
        assert!(refused.contains("b is not at a gate"), "{refused}");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "gate");

        let said = s.run("pause a");
        assert!(said.contains("a is paused at look"), "{said}");
        let list = s.run("list");
        let row = list.lines().find(|line| line.starts_with("a ")).unwrap();
        assert!(row.contains("paused for "), "{list}");
        let wait = s.run("wait --json --timeout-min 0");
        let event = wait
            .lines()
            .find(|line| line.contains("\"goal\":\"a\""))
            .unwrap();
        let event: Value = serde_json::from_str(event).unwrap();
        assert_eq!(event["event"], "paused", "{wait}");
        assert!(
            event["text"]
                .as_str()
                .unwrap()
                .starts_with("paused at 2/3 look since ")
        );
        let inbox = s.run("inbox");
        assert!(inbox.contains("1 paused"), "{inbox}");
        let state: Value = serde_json::from_str(&s.run("state")).unwrap();
        let goal = state["goals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|g| g["goal"] == "a")
            .unwrap();
        assert!(goal["needs_person"]["paused_since"].is_number(), "{goal}");

        let said = s.run("card --ask --all");
        assert!(
            said.contains("left out 1 goal that a person has paused"),
            "{said}"
        );
        assert!(!said.contains("asked for"), "{said}");
        let said = s.run("pause a --off");
        assert!(said.contains("a is no longer paused at look"), "{said}");
        assert!(!s.run("list").contains("paused for "));
        s.run("pause a");
        s.run("approve a");
        assert_eq!(s.step("a"), "3/3 impl");
        s.run("rm b");
    });
}

/// `examples/verdict-adapter.sh` passes on what a made-up review tool has written, a rejection with its comments and an
/// approval.
#[test]
fn the_sample_adapter_turns_review_results_into_verdicts() {
    play_on_one_terminal(|s| {
        s.steps(&json!([
            {"name": "design", "prompt": "write a design note"},
            {"name": "review", "type": "gate", "note": "check the design"},
            {"name": "impl", "prompt": "implement it"},
        ]));
        s.run("add a 'build the search feature' --steps-file steps.json");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "gate");
        let reviews = s.stage.dir.join("reviews");
        fs::create_dir(&reviews).unwrap();
        let adapter = root().join("examples/verdict-adapter.sh");
        let adapt = || {
            s.run_script(
                &format!("exec '{}' \"$@\"", adapter.display()),
                &[reviews.to_str().unwrap()],
            )
        };
        adapt();
        let verdicts = s.home().join("verdicts");
        assert!(
            !verdicts.exists() || fs::read_dir(&verdicts).unwrap().next().is_none(),
            "without a review result, nothing is put in place"
        );

        let result = reviews.join("a.review.review");
        write(&result, "CHANGES_REQUESTED\ninclude notes in the search\n");
        adapt();
        s.behave("a", "working");
        let since = s.goal("a")["gate_since"].as_i64();
        s.run("tick");
        assert_eq!(s.step("a"), "1/3 design");
        assert!(s.screen("a").contains("include notes in the search"));
        s.finish("a");
        // A stop is known by its second, and the next one has to be another.
        s.wait_until("a second has passed", || {
            since.is_none_or(|since| now() > since)
        });
        s.run("tick");
        assert_eq!(s.status("a"), "gate");

        write(&result, "APPROVED\n");
        adapt();
        s.behave("a", "done");
        for _ in 0..3 {
            s.run("tick");
        }
        assert_eq!(s.status("a"), "done");
        assert_eq!(s.goal("a")["approvals"][0]["source"], "example-review");
    });
}
