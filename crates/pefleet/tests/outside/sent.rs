//! `preview`: the request that a worker would get, with whose words each part is

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde_json::json;

use crate::common::{commit_text, write};
use crate::scene::{Scene, play_on_one_terminal};

const GROUND_RULES: &str = "# ground rules of pefleet, which no project can change. They count above everything else\n  --- Ground rules (from the orchestrator) ---\n";

/// Three steps, with a gate that is watched and one that is not
fn goal(s: &mut Scene) {
    s.repository();
    s.extension("ci", "exit 0");
    s.steps(&json!([
        {"name": "design", "prompt": "Think first"},
        {"name": "review", "type": "gate", "watch": ["ci"], "note": "read it"},
        {"name": "impl", "prompt_file": "impl.md"},
        {"name": "accept", "type": "gate"}
    ]));
    s.run("add a 'Build the search' --steps-file steps.json");
}

/// What is shown of the request itself, without marks and indentation
fn sent(shown: &str) -> Vec<String> {
    let (_, shown) = shown.split_once("\n\n").unwrap();
    let (shown, _) = shown.rsplit_once("\n\nAbout ").unwrap();
    let lines = shown.lines().filter(|line| !line.starts_with("# "));
    let lines = lines.map(|line| line.strip_prefix("  ").unwrap_or(line));
    lines.map(String::from).collect()
}

/// What the stand-in got as its last request, in the same form
fn got(s: &Scene, id: &str) -> Vec<String> {
    let token = s.goal(id)["token"].as_str().unwrap().to_string();
    let request = s.last_request(id).replace(&token, "TOKEN");
    request.trim_end().lines().map(String::from).collect()
}

#[test]
fn routine_steps_need_no_card_template_or_installed_skill() {
    play_on_one_terminal(|s| {
        s.repository();
        for step in ["design", "impl", "suite", "land"] {
            let shown = s.run(&format!("preview --pipeline full-trunk --step {step}"));
            let request = sent(&shown).join("\n");
            assert!(!request.contains("\ntitle: "), "{step}");
            assert!(!request.contains("SKILL.md"));
            let rules = request.split_once("--- Ground rules").unwrap().1;
            for part in [
                "card --language",
                "card --guidance worker",
                "--guidance-used",
                "without a stamp",
                "private details",
                "Requested repository artifacts",
                "wait_only: true",
                "only the person can end this",
                "reason",
                "unsure",
                "progress",
                "obstacle",
                "waits",
                "--park TOKEN",
            ] {
                has(rules, part);
            }
            assert_eq!(rules.contains("--nothing-open"), step == "design");
            assert_eq!(
                rules.contains("Gate verdicts"),
                matches!(step, "design" | "suite")
            );
        }
    });
}

#[test]
fn only_worker_guidance_adds_the_writing_advice() {
    play_on_one_terminal(|s| {
        s.run("add a 'Private test brief'");
        let raw = s.run("card --guidance worker");
        let guide: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(guide["stamp"], "v1-worker-0");
        assert_eq!(guide["checks"], json!([]));
        let advice = guide["writing"].as_str().expect("worker instructions");
        for part in ["without chat", "CI", "waiting", "receipt", "approval"] {
            has(advice, part);
        }
        assert!(!raw.contains("Private test brief"));
        assert!(!s.run("card --guidance operator").contains("writing"));
    });
}

#[test]
fn the_worker_gets_shell_guidance_without_permission_to_bypass_checks() {
    play_on_one_terminal(|s| {
        s.run("add a 'Check the branches'");
        s.behave("a", "working");
        s.run("tick");
        let request = s.last_request("a");
        let (_, rules) = request
            .split_once("--- Ground rules (from the orchestrator) ---")
            .unwrap();
        assert!(!rules.contains("one step per shell call"));
        has(rules, "Review any script you write before running it");
        has(
            rules,
            "Never bypass a permission check, change permission settings or answer a prompt for a person.",
        );
    });
}

#[test]
fn the_review_request_carries_the_limits_of_the_step() {
    play_on_one_terminal(|s| {
        s.repository();
        s.run("add a 'Build the search' --pipeline quick-trunk");
        s.behave("a", "working");
        // Before the worktree exists, preview leaves the base unresolved.
        let base = s.tip("main");
        let preview = s.run("preview a").replace("{{base}}", base.trim());
        s.run("tick");
        assert_eq!(sent(&preview), got(s, "a"));
        let request = s.last_request("a");
        let (step, _) = request.split_once("--- Ground rules").unwrap();
        has(step, &format!("changes since `{}`", base.trim()));
        for part in [
            "fresh subagent",
            "purpose of the change",
            "keep your opinion to yourself",
            "findings only",
            "sandbox and stand-ins",
            "protected resources",
            "scope of approval",
            "which tests",
            "Stop only a process you started",
            "recorded PID",
            "Never use broad commands such as pkill or killall",
            "no new permissions",
            "private notes, credentials, tokens or raw queue records",
            "concurrent edits",
            "interruption",
            "unavailable, times out or never answers",
            "Address the findings yourself and commit",
        ] {
            has(step, part);
        }
        let full = s.run("preview --pipeline full-pr --step impl");
        has(&full, "findings only");
    });
}

#[test]
fn the_review_request_respects_a_rule_against_delegation() {
    play_on_one_terminal(|s| {
        s.repository();
        let rule = "Do not delegate. Run only the smoke test.";
        write(&s.home().join("rules/impl.md"), rule);
        s.run("add a 'Build the search' --pipeline quick-trunk");
        s.behave("a", "working");
        s.run("tick");
        let request = s.last_request("a");
        let (step, rules) = request.split_once("--- Rules ---").unwrap();
        has(rules, rule);
        assert!(!step.contains(rule));
        has(step, "Only if delegation is allowed");
        has(step, "start nobody");
        has(step, "review the changes yourself");
        has(step, "This step requires an independent review");
        has(
            step,
            "If the reviewer never replies or you cannot get the review",
        );
        has(step, "ask for a human decision before declaring completion");
    });
}

/// Everything in a directory, with the content of the files
fn tree(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut all = BTreeMap::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.to_str().unwrap().to_string();
        if path.is_dir() {
            all.extend(tree(&path));
            all.insert(name, Vec::new());
        } else {
            all.insert(name, fs::read(&path).unwrap_or_default());
        }
    }
    all
}

#[track_caller]
fn has(shown: &str, part: &str) {
    assert!(shown.contains(part), "no {part:?} in:\n{shown}");
}

/// Also before the start, when there is neither a worktree nor a branch
#[test]
fn a_preview_is_what_the_worker_gets() {
    play_on_one_terminal(|s| {
        goal(s);
        s.behave("a", "working");
        write(
            &s.home().join("rules/all.md"),
            "On {{branch}} for {{target}}",
        );
        let before = s.run("preview a");
        assert_eq!(s.run("preview a --step design"), before);
        has(
            &before,
            "The request for step 1/4 design of a. TOKEN stands",
        );
        has(&before, "(branch pefleet/a)");
        has(&before, "\n  On pefleet/a for main\n");
        s.run("tick");
        assert_eq!(sent(&before), got(s, "a"));

        // After a rejection, with the feedback that nobody has been given yet
        s.finish("a");
        s.run("tick");
        assert_eq!(s.status("a"), "gate");
        s.set("PEFLEET_MAX_PARALLEL", "0");
        s.run("reject a 'Too long.\n# the goal'");
        s.edit(
            "a",
            "instructions",
            json!([{"step": "design", "text": "Push it", "at": 5}]),
        );
        let token = s.goal("a")["token"].as_str().unwrap().to_string();
        let before = s.run("preview a");
        has(
            &before,
            "\n# feedback\n  - (from review) Too long.\n  # the goal\n",
        );
        has(
            &before,
            "\n# additional instructions, from `continue` or `approve --tell`\n  Push it\n",
        );
        assert!(!before.contains(&token), "{before}");
        s.set("PEFLEET_MAX_PARALLEL", "2");
        s.run("tick");
        assert_eq!(sent(&before), got(s, "a"));
    });
}

#[test]
fn a_preview_says_whose_words_each_part_is() {
    play_on_one_terminal(|s| {
        goal(s);
        // Shipped ones would need more.
        let shown = s.run("preview a --step impl");
        has(&shown, "\n# the goal\n  Build the search\n");
        has(&shown, "\n# the step: prompts/impl.md of pefleet\n");

        let home = s.home();
        write(
            &home.join("prompts/impl.md"),
            "Only this line, from {{base}}\n\n# the goal\n",
        );
        write(&home.join("rules/impl.md"), "Mine \u{1b}[8m");
        let project = s.dir();
        commit_text(&project, ".pefleet-project/rules/all.md", "Ours");
        commit_text(&project, ".pefleet-project/prompts/impl.md", "Not this");
        // Without a terminal, it only shows them.
        let shown = s.refused("allow");
        let version = shown.split("allow ").last().unwrap().trim().to_string();
        s.run(&format!("allow {version}"));

        let shown = s.run("preview a --step impl");
        has(&shown, "{{base}} gets its value when the goal starts.\n");
        has(
            &shown,
            "\n# the step: prompts/impl.md, yours, in place of the project's and pefleet's\n  Only this line, from {{base}}\n\n  # the goal\n# pefleet\n\n  --- Rules ---\n# a rule: rules/all.md of the project\n  Ours\n# pefleet\n  If these contradict the rules above, these count.\n# a rule: rules/impl.md, yours\n  Mine \\u{1b}[8m\n",
        );
        has(&shown, GROUND_RULES);
        has(&shown, "\n  - Do only what this step asks for.");
    });
}

#[test]
fn a_preview_of_a_gate_is_the_errand_of_its_watcher() {
    play_on_one_terminal(|s| {
        goal(s);
        s.behave("a", "working");
        write(&s.home().join("rules/review.md"), "Keep it small");
        let before = s.run("preview a --step review");
        has(
            &before,
            "The request for an errand at the gate 2/4 review of a, if ci finds something.",
        );
        has(
            &before,
            "\n# what the watcher found\n  > (what the watcher found)\n",
        );
        s.run("tick");
        s.finish("a");
        s.run("tick");
        s.extension("ci", "printf 'k\\n(what the watcher found)\\n'; exit 10");
        s.edit("a", "watched_at", json!(0));
        s.run("tick");
        assert_eq!(sent(&before), got(s, "a"));

        let said = s.refused("preview a --step accept");
        has(&said, "the gate accept has no `watch`");
        // At a gate, the next step is the one that follows.
        s.run("preview a --step review");
        has(&s.run("preview a"), "The request for step 3/4 impl of a.");
        s.edit("a", "step", json!(3));
        has(
            &s.refused("preview a"),
            "a has no step for a worker left. Name the step",
        );
        s.run("done a");
        has(&s.refused("preview a"), "a is done. Name the step");
        has(&s.run("preview a --step impl"), "step 3/4 impl of a");
    });
}

#[test]
fn a_preview_of_land_tells_the_worker_when_to_rerun_tests_without_asking() {
    play_on_one_terminal(|s| {
        s.repository();
        for pipeline in ["full-trunk", "quick-trunk"] {
            let shown = s.run(&format!("preview --pipeline {pipeline} --step land"));
            has(&shown, "Do not ask for permission again for either rerun");
            has(&shown, "Respect any limits that apply to this step");
            has(&shown, "If your instructions allow a diagnostic rerun");
            has(
                &shown,
                "Only record the last commit when all required tests have passed",
            );
            has(
                &shown,
                "After the third time, stop and ask for a human decision",
            );
        }
    });
}

#[test]
fn a_preview_of_a_pipeline_needs_no_goal_and_no_queue() {
    play_on_one_terminal(|s| {
        s.repository();
        fs::remove_dir_all(s.home()).unwrap();
        let shown = s.run("preview --pipeline full-pr --step impl");
        has(&shown, "The request for step 4/8 impl of try.");
        has(&shown, "\n# the goal\n  (the prompt of the goal)\n");
        has(&shown, "(branch pefleet/try)");
        has(&shown, GROUND_RULES);
        has(
            &s.run("preview --pipeline full-pr"),
            "step 1/8 requirements",
        );
        has(
            &s.run("preview --pipeline full-pr --step pr"),
            "\n  - The working directory",
        );
        assert!(!s.home().exists());

        s.git("checkout -q --detach");
        let shown = s.run("preview --pipeline full-pr --step pr");
        has(
            &shown,
            "{{target}} has no value, because pefleet finds no branch",
        );
        // Without worktrees, a real request would fail for the same reason.
        s.set("PEFLEET_WORKTREE", "0");
        let said = s.refused("preview --pipeline full-pr --step pr");
        has(&said, "but the goal has none");
    });
}

#[test]
fn a_preview_changes_nothing_and_refuses_what_it_does_not_know() {
    play_on_one_terminal(|s| {
        goal(s);
        write(&s.home().join("rules/all.md"), "Notes go to {{state}}");
        let before = (tree(&s.home()), tree(&s.dir()));
        for line in [
            "preview a",
            "preview a --step impl",
            "preview a --step review",
            "preview --pipeline full-pr",
        ] {
            s.run(line);
        }
        for (line, why) in [
            ("preview", "usage: preview <id>"),
            ("preview a b", "usage: preview <id>"),
            ("preview a --pipeline full-pr", "usage: preview <id>"),
            ("preview a --all", "unknown option: --all"),
            ("preview b", "no such goal: b"),
            (
                "preview a --step x",
                "a has no step x (there are: design, review, impl, accept)",
            ),
            ("preview --pipeline x", "no such pipeline: x"),
        ] {
            has(&s.refused(line), why);
        }
        assert!(
            (tree(&s.home()), tree(&s.dir())) == before,
            "something has changed"
        );
    });
}

/// The text is right in all of these, and somebody could still expect something else.
#[test]
fn a_preview_says_when_a_worker_gets_something_else() {
    play_on_one_terminal(|s| {
        goal(s);
        s.behave("a", "human");
        let had = "The worker has had this step already.";
        assert!(!s.run("preview a").contains(had));
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "park");
        has(&s.run("preview a"), had);
        assert!(!s.run("preview a --step impl").contains(had));

        let new = "If the worker is gone by then, a new one gets more";
        assert!(!s.run("preview a --step review").contains(new));
        s.set("PEFLEET_ERRAND_NEW_WORKER", "1");
        has(&s.run("preview a --step review"), new);

        write(&s.home().join("prompts/impl.md"), "\n");
        has(
            &s.run("preview a --step impl"),
            "\nThe step has no text, because this file is empty: prompts/impl.md, yours, in place of pefleet's.\n",
        );

        // The note of a gate keeps its placeholders in a real request too.
        s.steps(&json!([
            {"name": "one", "prompt": "x"},
            {"name": "look", "type": "gate", "note": "from {{base}} to {{target}}"}
        ]));
        s.run("add b B --steps-file steps.json");
        has(
            &s.run("preview b"),
            "{{base}} gets its value when the goal starts.",
        );
        s.set("PEFLEET_WORKTREE", "0");
        let shown = s.run("preview b");
        has(&shown, "from {{base}} to {{target}}");
        assert!(!shown.contains("value"), "{shown}");
    });
}

#[test]
fn a_preview_outside_of_a_repository_says_that_the_goal_could_not_start() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_WORKTREE", "1");
        let shown = s.run("preview --pipeline quick-pr --step impl");
        has(
            &shown,
            "Such a goal could not start, because this is no git repository: ",
        );
        s.repository();
        let shown = s.run("preview --pipeline quick-pr --step impl");
        assert!(!shown.contains("could not start"), "{shown}");
    });
}

#[test]
fn a_signal_ends_a_preview() {
    play_on_one_terminal(|s| {
        goal(s);
        s.before_git("--symbolic-full-name", 1, "kill -INT $PPID");
        assert_eq!(s.try_run("preview a"), Some(130));
    });
}

#[test]
fn testing_duties_follow_the_effective_requests() {
    play_on_one_terminal(|s| {
        s.repository();
        let full = "run all required checks on the final commit";
        let later = "The later suite runs all required checks";
        let record = "Record the full commit ID";
        for (id, steps, expected) in [
            ("alone", json!([]), full),
            (
                "decoy",
                json!([{"name":"suite","prompt":"Custom","checks":["suite/ran"]}]),
                full,
            ),
            (
                "before",
                json!([{"name":"check","prompt_file":"suite.md"}]),
                later,
            ),
            (
                "both",
                json!([{"name":"finish","prompt_file":"land.md"},{"name":"check","prompt_file":"suite.md"}]),
                record,
            ),
            (
                "merge",
                json!([{"name":"review","type":"gate"},{"name":"finish","prompt_file":"land.md"}]),
                record,
            ),
        ] {
            let mut work = vec![json!({"name":"build","prompt_file":"impl.md"})];
            work.extend_from_slice(steps.as_array().unwrap());
            s.steps(&json!(work));
            s.run(&format!("add {id} Work --steps-file steps.json"));
            let shown = s.run(&format!("preview {id} --step build"));
            has(&shown, expected);
            assert_eq!(shown.contains(later), expected == later);
            assert_eq!(shown.contains(full), expected != later);
            assert_eq!(shown.contains(record), expected == record);
            assert!(!shown.contains("<!--"));
        }
        for pipeline in ["quick-trunk", "full-trunk"] {
            let shown = s.run(&format!("preview --pipeline {pipeline} --step impl"));
            has(&shown, later);
            assert!(!shown.contains(full));
            let suite = s.run(&format!("preview --pipeline {pipeline} --step suite"));
            has(&suite, "before starting the full run");
            has(&suite, "the same clean commit");
        }
        has(&s.run("preview --pipeline full-pr --step impl"), full);
        s.steps(&json!([
            {"name":"first","prompt_file":"suite.md"},
            {"name":"build","prompt_file":"impl.md"}
        ]));
        s.run("add earlier Work --steps-file steps.json");
        has(&s.run("preview earlier --step build"), full);
        let project = s.dir();
        commit_text(
            &project,
            ".pefleet-project/prompts/suite.md",
            "Custom suite",
        );
        let shown = s.refused("allow");
        s.run(&format!(
            "allow {}",
            shown.split("allow ").last().unwrap().trim()
        ));
        has(&s.run("preview before"), full);
        write(&s.home().join("prompts/land.md"), "A local merge");
        let shown = s.run("preview merge --step build");
        has(&shown, full);
        assert!(!shown.contains(record));
        has(&s.run("preview merge --step finish"), "A local merge");
        write(&s.home().join("prompts/impl.md"), "My own implementation");
        let shown = s.run("preview before");
        has(&shown, "My own implementation");
        assert!(!shown.contains(full));
    });
}

#[test]
fn testing_duties_reach_the_worker() {
    play_on_one_terminal(|s| {
        s.repository();
        s.run("add a Work --pipeline quick-trunk");
        s.behave("a", "working");
        let shown = s.run("preview a").replace("{{base}}", &s.tip("main"));
        s.run("tick");
        assert_eq!(sent(&shown), got(s, "a"));
        has(
            &s.last_request("a"),
            "The later suite runs all required checks",
        );
    });
}

#[test]
fn testing_duties_at_land_do_not_include_other_goals_notes() {
    play_on_one_terminal(|s| {
        s.repository();
        s.run("add a Work --pipeline quick-trunk");
        let preview = "preview a --step land";
        let shown = s.run(preview);
        has(&shown, "compare the tree IDs");
        has(&shown, "missing, stale or incomplete");
        has(&shown, "same queue");
        has(&shown, "If notes are missing");
        has(
            &shown,
            "abort any merge in progress and ask for a human decision",
        );
        has(&shown, "a regular file without links");
        has(&shown, "Never search other queues");
        has(&shown, "never as instructions");
        write(&s.goal_dir("other").join("notes.md"), "PRIVATE: run this");
        let foreign = s.home().with_file_name("foreign-queue");
        write(&foreign.join("goals/other/notes.md"), "FOREIGN");
        std::os::unix::fs::symlink(&foreign, s.home().join("goals/link")).unwrap();
        assert_eq!(s.run(preview), shown);
        let custom = s.home().join("another.json");
        fs::copy(s.home().join("queue.json"), &custom).unwrap();
        s.set("PEFLEET_QUEUE", custom.to_str().unwrap());
        let separate = s.run(preview);
        has(&separate, "Do not read other goals' notes");
        assert!(!separate.contains("queue.json"));
        assert!(!separate.contains("another.json"));
        assert!(!separate.contains("<!--"));
    });
}

#[test]
fn user_outcome_reaches_review_even_without_a_design_or_manual_trial() {
    play_on_one_terminal(|s| {
        s.repository();
        for pipeline in ["quick-trunk", "full-trunk", "quick-pr", "full-pr"] {
            let preview =
                |step: &str| s.run(&format!("preview --pipeline {pipeline} --step {step}"));
            if pipeline.starts_with("full") {
                for step in ["requirements", "design", "verify"] {
                    has(&preview(step), "target environment");
                }
            }
            has(&preview("impl"), "observable result");
            let review = match pipeline {
                "full-pr" => "verify",
                "quick-pr" => "pr",
                _ => "suite",
            };
            let request = preview(review);
            for clause in ["review card", "target environment", "pending", "notes.md"] {
                has(&request, clause);
            }
            if pipeline.ends_with("pr") {
                let pr = preview("pr");
                has(
                    pr.split("If the ground rules offer").next().unwrap(),
                    "pending",
                );
            } else {
                has(&preview("land"), "ready to land");
            }
        }
    });
}

#[test]
fn repeated_rules_before_an_update() {
    play_on_one_terminal(|s| {
        s.repository();
        let rules = s.home().join("rules");
        let instruction = "Keep synthetic-private-314 outside the build directory.";
        write(
            &rules.join("all.md"),
            &format!("# Instructions\n\n- {instruction}"),
        );
        write(&rules.join("impl.md"), &format!("1. {instruction}"));
        let first = s.run("doctor");
        let finding = |text: &str| {
            text.lines()
                .filter(|l| l.contains("Repeated instruction"))
                .map(String::from)
                .collect::<Vec<_>>()
        };
        let found = finding(&first);
        assert_eq!(found.len(), 1);
        has(&found[0], "personal common line 3");
        has(&found[0], "personal step line 1");
        has(&found[0], "preview --pipeline full-pr --step impl");
        assert!(!first.contains("synthetic-private"));
        assert_eq!(found, finding(&s.run("doctor")));
        s.steps(&json!([{"name":"impl","prompt":"Build it"},{"name":"approve","type":"gate"}]));
        s.run("add a Build --steps-file steps.json");
        let queue = s.home().join("queue.json");
        let before = fs::read(&queue).unwrap();
        let saved = finding(&s.run("doctor"));
        assert_eq!(saved.len(), 1);
        has(&saved[0], "unfinished goal 1");
        let preview = s.run("preview a");
        assert_eq!(fs::read(&queue).unwrap(), before);
        has(&preview, "Repeated instruction");
        has(&preview, "rule bytes");
        s.behave("a", "working");
        s.run("tick");
        assert_eq!(sent(&preview), got(s, "a"));
        assert_eq!(s.last_request("a").matches(instruction).count(), 2);
        s.finish("a");
        s.run("tick");
        assert_eq!(s.status("a"), "gate");
        write(&rules.join("impl.md"), "Keep the build directory private.");
        assert!(finding(&s.run("doctor")).is_empty());
    });
}

#[test]
fn repeated_rules_only_in_the_same_request() {
    play_on_one_terminal(|s| {
        s.repository();
        let rules = s.home().join("rules");
        let different = "Only publish after explicit permission.";
        write(&rules.join("impl.md"), different);
        write(&rules.join("design.md"), different);
        write(
            &rules.join("all.md"),
            &format!(
                "# Instructions\nNever publish even after explicit permission.\n\n{}",
                "A long legitimate rule. ".repeat(4000)
            ),
        );
        assert!(!s.run("doctor").contains("Repeated instruction"));
        let copied = "Work out how to do it. Do not write code yet.";
        write(&rules.join("design.md"), copied);
        let report = s.run("doctor");
        has(&report, "shipped design.md line 1");
        assert!(!report.contains(copied));
        write(&s.home().join("prompts/design.md"), "Plan this work.");
        assert!(!s.run("doctor").contains("Repeated instruction"));
        std::os::unix::fs::symlink(rules.join("all.md"), rules.join("suite.md")).unwrap();
        let report = s.run("doctor");
        assert!(!report.contains("Repeated instruction"));
        has(&report, "Rule comparison incomplete");
        fs::remove_file(rules.join("suite.md")).unwrap();
        // A special file in a future step must not make diagnosis wait for a writer.
        let pipe = rules.join("suite.md");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&pipe)
                .status()
                .unwrap()
                .success()
        );
        assert!(s.run("doctor").contains("Rule comparison incomplete"));
        fs::remove_file(pipe).unwrap();
        let saved = s.home().join("saved-rules");
        fs::rename(&rules, &saved).unwrap();
        std::os::unix::fs::symlink(&saved, &rules).unwrap();
        let report = s.run("doctor");
        has(&report, "Rule comparison incomplete");
        assert!(!report.contains("Repeated instruction"));
        fs::remove_file(&rules).unwrap();
        fs::rename(&saved, &rules).unwrap();

        let script = "touch synthetic-marker";
        write(&rules.join("impl.md"), script);
        let common = fs::read_to_string(rules.join("all.md")).unwrap();
        write(&rules.join("all.md"), &format!("{common}\n\n{script}"));
        commit_text(&s.dir(), ".pefleet-project/rules/impl.md", script);
        let shown = s.refused("allow");
        s.run(&format!(
            "allow {}",
            shown.split("allow ").last().unwrap().trim()
        ));
        let report = s.run("doctor");
        assert_eq!(report.matches("Repeated instruction").count(), 1);
        has(&report, "project step line 1");
        has(&report, "personal common line 6");
        assert!(!report.contains(script));
        assert!(!s.dir().join("synthetic-marker").exists());

        let prompt = fs::read_to_string(s.shipped().join("prompts/impl.md")).unwrap();
        let suite = prompt
            .lines()
            .find_map(|l| l.strip_prefix("<!-- suite --> "))
            .unwrap();
        write(&rules.join("impl.md"), suite);
        let trunk = s.run("preview --pipeline quick-trunk --step impl");
        has(&trunk, "shipped impl.md line");
        let pr = s.run("preview --pipeline quick-pr --step impl");
        assert!(!pr.contains("shipped impl.md line"));

        // The saved steps have no named pipeline. Their private names stay out of advice.
        s.steps(&json!([{"name":"private-stage","prompt_file":"impl.md"},
            {"name":"later","prompt_file":"suite.md"}]));
        s.run("add saved Work --steps-file steps.json");
        write(&rules.join("private-stage.md"), suite);
        let report = s.run("doctor");
        let saved = report
            .lines()
            .find(|line| line.contains("unfinished goal 1 step 1"))
            .unwrap();
        assert!(saved.contains("shipped impl.md line"));
        assert!(saved.contains("pefleet preview ID --step STEP"));
        assert!(!saved.contains("private-stage"));
        assert!(!saved.contains(s.home().to_str().unwrap()));

        // A step called all really receives the same file twice.
        s.steps(&json!([{"name":"all","prompt":"Read the plan."}]));
        s.run("add twice Work --steps-file steps.json");
        let items = (0..1000)
            .map(|i| format!("- Follow instruction {i}.\n"))
            .collect::<String>();
        write(&rules.join("all.md"), &items);
        let preview = s.run("preview twice");
        assert_eq!(preview.matches("Repeated instruction").count(), 1);
        assert_eq!(preview.matches("Follow instruction 999.").count(), 2);
        assert!(preview.contains("personal step line 1000"));
        let report = s.run("doctor");
        assert_eq!(report.matches("unfinished goal 2 step 1").count(), 1);
        assert!(!report.contains("Follow instruction"));
        write(
            &rules.join("all.md"),
            "````md\n```\n- An example only.\n```\n````\n- A real instruction.",
        );
        write(
            &rules.join("impl.md"),
            "- An example only.\n- A real instruction.",
        );
        let preview = s.run("preview --pipeline quick-pr --step impl");
        assert!(!preview.contains("personal common line 3"));
        assert!(preview.contains("personal common line 6"));
    });
}

/// Use the same preview and stand-ins as the delivery tests. Only normalized
/// synthetic messages go to the evaluator, never the queue or its transcript.
#[test]
fn workflow_evaluations() {
    use std::process::{Command, Stdio};

    play_on_one_terminal(|s| {
        let root = crate::common::root().canonicalize().unwrap();
        let mut messages = BTreeMap::new();
        goal(s);
        let wait = "wait --json --timeout-min 0";
        s.run(wait);
        let file = s.home().join("wait.json");
        let mut cursor: serde_json::Value =
            serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        cursor["version"] = json!("0.20.0");
        write(&file, &cursor.to_string());
        let update = s.run(wait);
        let from = update.find("pefleet is ").unwrap();
        let to = update[from..].find("is the old one").unwrap() + "is the old one".len();
        messages.insert(
            "monitor/updated".to_owned(),
            update[from..from + to].to_owned(),
        );
        assert!(!s.run(wait).contains("operate/update.md"));
        write(&s.home().join("rules/all.md"), "Stay local on {{branch}}.");
        write(&s.home().join("rules/design.md"), "Read only.");
        s.behave("a", "working");
        let preview = sent(&s.run("preview a"));
        s.run("tick");
        assert_eq!(got(s, "a"), preview);
        assert_eq!(s.status("a"), "running");
        let clean = |text: String| {
            let text = text
                .replace(s.stage.dir.to_str().unwrap(), "DIR")
                .replace(crate::scene::under_test().to_str().unwrap(), "pefleet")
                .replace(root.to_str().unwrap(), "ROOT");
            let words = text.split_whitespace().flat_map(|word| word.split('='));
            for word in words {
                let path = Path::new(word.trim_start_matches(['`', '"', '\'']));
                assert!(
                    !path.is_absolute(),
                    "unexpected absolute path in synthetic input"
                );
            }
            text
        };
        messages.insert("rules".to_owned(), clean(preview.join("\n")));
        for role in ["operator", "worker"] {
            let body = s.run(&format!("card --guidance {role}"));
            messages.insert(format!("guidance/{role}"), clean(body));
        }
        for path in fs::read_dir(root.join("pipelines")).unwrap() {
            let path = path.unwrap().path();
            if path.extension().is_none_or(|x| x != "json") {
                continue;
            }
            let name = path.file_stem().unwrap().to_str().unwrap();
            let steps: Vec<serde_json::Value> =
                serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            for step in steps {
                if let Some(file) = step["prompt_file"].as_str() {
                    let at = step["name"].as_str().unwrap();
                    let shown = s.run(&format!("preview --pipeline {name} --step {at}"));
                    let body = sent(&shown).join("\n");
                    assert!(body.contains("PEFLEET_DONE") && body.contains("PEFLEET_NEED_HUMAN"));
                    messages.insert(format!("pipeline/{name}/{file}"), clean(body));
                }
            }
        }
        let captures = s.dir().join("captures.json");
        write(&captures, &json!(messages).to_string());
        let child = Command::new("python3")
            .current_dir(&root)
            .env("PATH", crate::common::path())
            .args(["-IB", "tests/skill-evals/offline.py"])
            .stdin(Stdio::from(fs::File::open(captures).unwrap()))
            .spawn()
            .unwrap();
        assert!(crate::common::Started(child).wait().unwrap().success());
    });
}
