//! What docs/STABILITY.md promises, seen by those who use it: the scripts and the steps in `tests/promised/` go on
//! working as they are. None of those files changes once it was in a release, so if a test here fails, repair pefleet and
//! not the file. `parts/promised.rs` is about the names.

use std::fs;

use serde_json::{Value, json};

use crate::common::{promised, read};
use crate::scene::{Scene, play_outside_of_a_sandbox};

/// All five answers, as the files in `promised/` name the goals that get them
const ANSWERS: [&str; 5] = ["fine", "fix", "person", "later", "broken"];

/// A goal for each answer, with these steps. Each worker commits something.
fn add_all(s: &mut Scene, steps: &Value) {
    s.repository();
    s.set("PEFLEET_MAX_PARALLEL", "9");
    s.set("PEFLEET_WATCH_SECS", "0");
    s.steps(steps);
    for id in ANSWERS {
        s.run(&format!("add {id} A --steps-file steps.json"));
        s.behave(id, &format!("commit:{id}.txt"));
    }
}

/// One goal in `pefleet state`
#[track_caller]
fn about(s: &Scene, id: &str) -> Value {
    let state: Value = serde_json::from_str(&s.run("state")).unwrap();
    let mut goals = state["goals"].as_array().unwrap().iter();
    goals.find(|goal| goal["goal"] == id).unwrap().clone()
}

/// The text that a person gets about a goal
#[track_caller]
fn needs(s: &Scene, id: &str) -> String {
    let text = about(s, id)["needs_person"]["text"].clone();
    text.as_str().unwrap_or_default().into()
}

#[test]
fn a_script_goes_on_working() {
    for (name, text) in promised("script", ".sh") {
        play_outside_of_a_sandbox(|s| {
            s.repository();
            // It makes a queue by itself.
            fs::remove_file(s.home().join("queue.json")).unwrap();
            eprintln!("--- {name}");
            s.run_script(&text, &[]);
        });
    }
}

#[test]
fn the_answers_of_a_check_keep_their_meaning() {
    for (name, text) in promised("check", ".sh") {
        eprintln!("--- {name}");
        play_outside_of_a_sandbox(|s| {
            s.extension_as_it_is("mine", &text);
            add_all(
                s,
                &json!([{"name": "impl", "prompt": "I", "checks": ["mine"]}]),
            );
            s.run("tick");
            s.run("tick");
            let found = ANSWERS.map(|id| s.status(id));
            let said = || ANSWERS.map(|id| needs(s, id)).join("\n");
            let expected = ["done", "running", "park", "running", "park"];
            assert_eq!(found, expected, "{}\n{}", said(), s.log());

            // 10 is for the worker, 20 for a person, and 30 for nobody.
            assert_eq!(ANSWERS.map(|id| s.prompts(id)), [1, 2, 1, 1, 1]);
            let request = s.last_request("fix");
            assert!(request.contains("Give the file a better name"), "{request}");
            assert!(needs(s, "person").contains("Is this name allowed?"));
            assert!(
                !s.last_request("later")
                    .contains("The build is still running")
            );
            // Anything else says only that the check is broken.
            assert!(needs(s, "broken").contains('7'), "{}", needs(s, "broken"));

            s.run("tick");
            assert_eq!(
                (s.status("fix"), s.status("later")),
                ("done".into(), "done".into())
            );
            for id in ["person", "broken"] {
                s.run(&format!("accept {id}"));
                assert_eq!(s.status(id), "done");
            }
        });
    }
}

#[test]
fn the_answers_of_a_watcher_keep_their_meaning() {
    let checks = promised("check", ".sh");
    for (name, text) in promised("watcher", ".sh") {
        eprintln!("--- {name}");
        play_outside_of_a_sandbox(|s| {
            s.extension_as_it_is("sees", &text);
            let names: Vec<String> = (1..=checks.len()).map(|n| format!("after{n}")).collect();
            for (name, (_, text)) in names.iter().zip(&checks) {
                s.extension_as_it_is(name, text);
            }
            add_all(
                s,
                &json!([
                    {"name": "impl", "prompt": "I"},
                    {"name": "look", "type": "gate", "watch": ["sees"], "watch_checks": names},
                ]),
            );
            s.run("wait --json --timeout-min 0");
            s.run("tick");
            s.behave("fix", "working");
            s.wait_until("there is an errand", || {
                s.run("tick");
                about(s, "fix")["busy_with"] == "errand"
            });
            s.run("tick");
            assert_eq!(ANSWERS.map(|id| s.status(id)), ["gate"; 5]);
            // Only 10 is for the worker. The first line is the key, and what follows is the request.
            assert_eq!(ANSWERS.map(|id| s.prompts(id)), [1, 2, 1, 1, 1]);
            let request = s.last_request("fix");
            assert!(request.contains("Repair the names"), "{request}");
            assert!(!request.contains("names:1"), "{request}");

            s.finish("fix");
            s.run("tick");
            s.run("tick");
            assert!(about(s, "fix")["busy_with"].is_null(), "{}", s.log());
            // The same key again is for a person.
            assert_eq!(s.prompts("fix"), 2);
            let events = s.run("wait --json --timeout-min 0");
            let events = events
                .lines()
                .map(|line| serde_json::from_str(line).unwrap());
            let mut told: Vec<String> = events
                .filter(|event: &Value| event["event"] == "watch")
                .map(|event| event["goal"].as_str().unwrap().into())
                .collect();
            told.sort();
            // Once each, although the watcher has run several times
            assert_eq!(told, ["broken", "fix", "person"], "{}", s.log());
        });
    }
}

#[test]
fn an_adapter_goes_on_passing_verdicts() {
    for (name, text) in promised("adapter", ".sh") {
        eprintln!("--- {name}");
        play_outside_of_a_sandbox(|s| {
            s.repository();
            s.steps(&json!([
                {"name": "design", "prompt": "D"},
                {"name": "impl", "prompt": "I"},
                {"name": "look", "type": "gate"},
            ]));
            for id in ["good", "bad", "later", "changed"] {
                s.set("PEFLEET_MAX_PARALLEL", "9");
                s.run(&format!("add {id} A --steps-file steps.json"));
                s.behave(id, &format!("commit:{id}.txt"));
            }
            let goals = ["good", "bad", "later", "changed"];
            s.wait_until("all are at the gate", || {
                s.run("tick");
                goals.iter().all(|id| s.status(id) == "gate")
            });
            let results = s.stage.dir.join("results");
            fs::create_dir(&results).unwrap();
            let review = |id: &str, text: &str| {
                fs::write(results.join(format!("{id}.look.review")), text).unwrap();
            };
            review("good", "APPROVED\n");
            review("bad", "CHANGES_REQUESTED\nName the errors\n");
            review("later", "CHANGES_REQUESTED design\nAnother approach\n");
            review("changed", "APPROVED\n");
            let place = s.worktree("changed").display().to_string();
            // `gates` still has the commit with which the goal has arrived.
            s.git(&format!("-C {place} commit -q --allow-empty -m later"));
            for id in ["bad", "later"] {
                s.behave(id, "working");
            }
            s.run_script(&text, &[results.to_str().unwrap()]);
            s.run("tick");

            assert_eq!(s.status("good"), "done", "{}", s.log());
            assert_eq!(s.step("bad"), "2/3 impl", "{}", s.log());
            assert!(s.last_request("bad").contains("Name the errors"));
            assert_eq!(s.step("later"), "1/3 design");
            assert!(s.last_request("later").contains("Another approach"));
            assert_eq!(
                s.status("changed"),
                "gate",
                "the review was about another commit"
            );

            // A verdict for an earlier stop at the same gate
            s.finish("bad");
            s.behave("bad", "done");
            let stale = json!({"goal": "bad", "gate": "look", "since": 5, "verdict": "approve"});
            let arrived = || s.status("bad") == "gate";
            s.wait_until("it is at the gate again", || {
                s.run("tick");
                arrived()
            });
            fs::write(s.home().join("verdicts/old.json"), stale.to_string()).unwrap();
            s.run("tick");
            assert!(arrived(), "{}", s.log());
        });
    }
}

/// Whatever somebody has written as steps is accepted, with extensions and requests of their own.
#[test]
fn steps_are_still_accepted() {
    for (name, text) in promised("steps", ".json") {
        play_outside_of_a_sandbox(|s| {
            s.repository();
            for extension in ["watcher", "after", "hint"] {
                s.extension(extension, "exit 0");
            }
            s.steps(&serde_json::from_str(&text).unwrap());
            eprintln!("--- {name}");
            s.run("add a A --steps-file steps.json");
            s.run("check");
        });
    }
}

#[test]
fn the_keys_of_steps_still_do_something() {
    let mut files = promised("steps", ".json").into_iter();
    // This story is about these steps. A newer file needs one of its own.
    let (_, text) = files.find(|(name, _)| name == "steps.json").unwrap();
    play_outside_of_a_sandbox(|s| {
        s.repository();
        s.steps(&serde_json::from_str(&text).unwrap());
        let home = s.home();
        let ran = |name: &str| read(&home.join(format!("{name}.ran"))).len();
        s.extension("after", "echo >> \"$PEFLEET_HOME/after.ran\"");
        s.extension(
            "watcher",
            "echo >> \"$PEFLEET_HOME/watcher.ran\"; printf 'k:1\\nRepair it\\n'; exit 10",
        );
        s.extension("hint", "echo 'Look at the names'; exit 10");
        fs::create_dir_all(home.join("prompts")).unwrap();
        // It has the name of a shipped one.
        fs::write(home.join("prompts/design.md"), "Think about {{id}}\n").unwrap();
        fs::create_dir_all(home.join("rules")).unwrap();
        fs::write(home.join("rules/all.md"), "Write to {{state}}\n").unwrap();
        fs::write(home.join("rules/design.md"), "Draw for {{target}}\n").unwrap();
        s.set("PEFLEET_WATCH_SECS", "0");
        s.set("PEFLEET_PARK_HOLDS", "0");
        s.set("PEFLEET_MAX_PARALLEL", "1");
        s.run("add a A --steps-file steps.json");
        s.run("add b B");
        s.behave("b", "working");

        // `prompt_file`, `push`, rules, and `done_when.artifacts` with placeholders
        s.behave("a", "done");
        s.run("tick");
        assert!(
            s.last_request("a").contains("Think about a\n"),
            "{}",
            s.last_request("a")
        );
        assert!(!s.last_request("a").contains("You may push"));
        let rule = format!("Write to {}", s.goal_dir("a").display());
        assert!(
            s.last_request("a").contains(&rule),
            "the rules for all steps"
        );
        assert!(
            s.last_request("a").contains("Draw for main"),
            "the rules of the step"
        );
        s.run("tick");
        assert_eq!(s.step("a"), "1/4 design", "the file is missing");
        assert_ne!(s.status("a"), "gate");
        fs::create_dir_all(s.goal_dir("a")).unwrap();
        fs::write(s.goal_dir("a").join("a.md"), "").unwrap();
        // For the errand that comes at the gate
        s.behave("a", "working");
        s.wait_until("it is at the gate", || {
            s.run("tick");
            if s.status("a") == "park" {
                s.run("accept a");
            }
            s.status("a") == "gate"
        });

        // `type`, `note` with its placeholders, `resources` and `hold`
        let gate: Value = serde_json::from_str(&s.run("gates")).unwrap();
        let base = s.tip("main").trim().to_string();
        let state = s.goal_dir("a").display().to_string();
        assert_eq!(gate["note"], format!("a pefleet/a {base} main {state}"));
        assert_eq!(
            (&gate["gate"], &gate["hold"]),
            (&json!("look"), &json!(true))
        );
        assert_eq!(about(s, "a")["holds"], json!(["paper"]));

        // `watch` and `watch_checks`, of which one only warns
        s.wait_until("there is an errand", || {
            s.run("tick");
            about(s, "a")["busy_with"] == "errand"
        });
        assert!(ran("watcher") > 0 && ran("after") == 0);
        s.behave("a", "done");
        s.finish("a");
        s.wait_until("it is over", || {
            s.run("tick");
            about(s, "a")["busy_with"].is_null()
        });
        assert!(ran("after") > 0);
        assert_eq!(s.goal("a")["errands"][0]["result"], "done", "{}", s.log());

        // `prompt` and `push`. The other goal has the only slot, so this step has to wait for it.
        s.run("approve a");
        s.wait_until("the other one runs", || {
            s.run("tick");
            s.status("b") == "running"
        });
        s.run("tick");
        assert_eq!(s.status("a"), "waiting", "{}", s.log());
        s.set("PEFLEET_MAX_PARALLEL", "2");
        s.behave("a", "branch:elsewhere");
        let before = ran("after");
        s.run("tick");
        let request = s.last_request("a");
        assert!(request.contains("Build what was designed"), "{request}");
        assert!(request.contains("You may push"), "{request}");

        // `any_branch` and `checks`: one sends the worker back once, and then only warns. After that comes a step with
        // `past_limit`, although the slots are taken.
        s.behave("a", "done");
        s.set("PEFLEET_MAX_PARALLEL", "1");
        s.wait_until("the last step runs", || {
            s.run("tick");
            s.step("a") == "4/4 release"
        });
        assert!(ran("after") > before);
        assert_eq!(s.goal("a")["warnings"][0]["check"], "hint");
        assert_eq!(
            (s.status("a"), s.status("b")),
            ("running".into(), "running".into())
        );
    });
}
