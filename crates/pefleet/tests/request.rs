//! The requests are those that `pefleet.sh` would send. The comparison goes away together with that.

mod common;

use common::{Stage, git, repository, run_git, write};
use pefleet::request::Requests;
use pefleet_kernel::{Goal, Queue, What};
use serde_json::{Value, json};

const TOKEN: &str = "0a1b2c3d";

struct Scene {
    stage: Stage,
    settings: pefleet::settings::Settings,
}

impl Scene {
    /// A goal in a repository with a worktree, and files for the prompts and the rules
    fn new() -> Self {
        let stage = Stage::new();
        let repo = stage.dir.join("repo");
        repository(&repo);
        run_git(
            &repo,
            &["worktree", "add", "-q", "-b", "pefleet/a", "../wt"],
        );
        let file = |path: &str, text: &str| write(&stage.home().join(path), text);
        let all = "{{id}} on {{branch}} from {{base}} for {{target}}, notes in {{state}}\n{{id}} {{other}}\n\n\n";
        file("prompts/all.md", all);
        file("prompts/base.md", "git diff {{base}}..HEAD\n");
        file("rules/all.md", "\nFor all: {{state}}\n\n");
        file("rules/review.md", "Only for the review");
        let settings = stage.settings(&[]);
        Scene { stage, settings }
    }

    fn goal(&self, more: Value) -> Value {
        let mut goal = json!({
            "id": "a", "prompt": "Do it\nwith {{id}}\n", "status": "running", "token": TOKEN,
            "cwd": self.stage.dir.join("repo/sub"), "repo": self.stage.dir.join("repo"),
            "worktree": self.stage.dir.join("wt"), "branch": "pefleet/a", "base_commit": "abc"
        });
        for (key, value) in more.as_object().unwrap() {
            goal[key] = value.clone();
        }
        goal
    }

    fn rust(&self, goal: &Value, what: What, text: &str) -> Result<String, String> {
        let queue = Queue::from_json(json!({"goals": [goal]})).unwrap();
        let goal: &Goal = &queue.goals()[0];
        let git = git();
        let requests = Requests {
            settings: &self.settings,
            git: &git,
        };
        requests.prompt(goal, what, text)
    }

    fn bash(&self, goal: &Value, script: &str, words: &[&str]) -> Result<String, String> {
        let queue = json!({"version": 1, "goals": [goal]});
        write(&self.stage.queue(), &queue.to_string());
        let output = self.stage.with_functions(script, words).output().unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        let text = text.trim_end_matches('\n');
        if output.status.success() {
            Ok(text.into())
        } else {
            Err(text.lines().last().unwrap_or_default().into())
        }
    }

    /// Build a request with both, and compare the text and what it leaves on the disk.
    fn same(&self, goal: &Value, what: What, text: &str) -> Result<String, String> {
        let goals = self.stage.home().join("goals");
        let clear = || {
            let there = goals.join("a").is_dir();
            let _ = std::fs::remove_dir_all(&goals);
            there
        };
        clear();
        let rust = (self.rust(goal, what, text), clear());
        // As `start_step`, `send_errand` and the others do it
        let body = match what {
            What::Step | What::ResumedStep => {
                "body=$(step_body a) || { printf '%s' \"$body\"; exit 1; }
                [ -z \"$2\" ] || body=\"$body\n\n--- Additional instructions ---\n$2\""
            }
            What::Errand => {
                "body=$(errand_body a \"$(get_field a .errand.watcher)\" \"$2\") || { printf '%s' \"$body\"; exit 1; }"
            }
            _ => "body=$2",
        };
        let script = format!("{body}\nbuild_prompt a \"$1\" \"$body\"");
        let bash = (self.bash(goal, &script, &[TOKEN, text]), clear());
        assert_eq!(rust, bash);
        rust.0
    }
}

fn steps() -> Value {
    json!([
        {"name": "design", "prompt": "Think\n", "done_when": {"artifacts": ["{{state}}/{{id}}.md", "docs/x.md"]}},
        {"name": "impl", "prompt_file": "all.md", "push": true},
        {"name": "split", "prompt_file": "", "prompt": "Split", "any_branch": true},
        {"name": "review", "type": "gate", "watch": ["w"]},
        {"name": "late", "prompt_file": "base.md"}
    ])
}

#[test]
fn a_goal_without_steps() {
    let scene = Scene::new();
    let plain =
        json!({"id": "a", "prompt": "Do it", "token": TOKEN, "done_when": {"artifacts": ["x"]}});
    scene.same(&plain, What::Step, "").unwrap();
    scene.same(&scene.goal(json!({})), What::Step, "").unwrap();
    // Nothing but the files in rules/ asks for the directory of the goal.
    std::fs::remove_dir_all(scene.stage.home().join("rules")).unwrap();
    scene.same(&plain, What::Step, "").unwrap();
    scene
        .same(
            &json!({"id": "a", "prompt": "x", "token": TOKEN}),
            What::Step,
            "",
        )
        .unwrap();
}

#[test]
fn every_step_gets_its_own_request() {
    let scene = Scene::new();
    for step in 0..5 {
        let goal = scene.goal(json!({"steps": steps(), "step": step}));
        let request = scene.same(&goal, What::Step, "").unwrap();
        assert!(!request.contains(&format!("a {TOKEN}")), "{request}");
        scene
            .same(&goal, What::ResumedStep, "And then\nthis\n")
            .unwrap();
    }
    // What a person has left out is not called "null".
    let bare = json!({"steps": steps(), "prompt": null, "feedback": [{"step": "design"}]});
    let request = scene.same(&scene.goal(bare), What::Step, "").unwrap();
    assert!(!request.contains("null"), "{request}");
    let goal = scene.goal(json!({"steps": steps(), "step": 1}));
    let request = scene.same(&goal, What::Step, "").unwrap();
    assert!(request.contains("a on pefleet/a from abc for main, notes in"));
}

#[test]
fn feedback_and_an_errand_that_ended() {
    let scene = Scene::new();
    let more = json!({
        "steps": steps(), "step": 1, "step_started_at": 100,
        "feedback": [
            {"step": "impl", "from": "review", "text": "One\nmore"},
            {"step": "impl", "from": "review", "text": "Old", "delivered_at": 5},
            {"step": "design", "from": "review", "text": "Other"},
            {"step": "impl", "from": "late", "text": "Two"}
        ],
        "errands": [{"key": "k", "result": "done", "ended_at": 200}, {"key": "l", "result": "cancelled", "ended_at": 200}]
    });
    let request = scene
        .same(&scene.goal(more.clone()), What::Step, "")
        .unwrap();
    assert!(request.contains("(from late) Two") && request.contains("It no longer counts."));
    // Not after the worker has had another request since, and not for one that still runs
    for (key, value) in [
        ("step_started_at", json!(300)),
        ("errands", json!([{"key": "k"}])),
    ] {
        let mut goal = scene.goal(more.clone());
        goal[key] = value;
        let request = scene.same(&goal, What::Step, "").unwrap();
        assert!(!request.contains("It no longer counts."));
    }
    // It ended in the second in which the step had started. pefleet.sh is too slow for that.
    let mut goal = scene.goal(more);
    goal["step_started_at"] = json!(200);
    let request = scene.rust(&goal, What::Step, "").unwrap();
    assert!(request.contains("It no longer counts."));
}

#[test]
fn a_worktree_that_is_elsewhere() {
    let scene = Scene::new();
    let worktree = scene.stage.dir.join("wt");
    let goal = scene.goal(json!({"steps": steps()}));
    run_git(&worktree, &["switch", "-q", "-c", "other"]);
    let request = scene.same(&goal, What::Step, "").unwrap();
    assert!(request.contains("is on other now"));
    run_git(&worktree, &["switch", "-q", "--detach"]);
    let request = scene.same(&goal, What::Step, "").unwrap();
    assert!(request.contains("is on a detached HEAD now"));
}

#[test]
fn errands_and_short_messages() {
    let scene = Scene::new();
    let errand = json!({"key": "k", "watcher": "github/ci", "text": "", "at": 5});
    let at_gate = scene.goal(json!({
        "steps": steps(), "step": 3, "status": "gate", "errand": errand, "attempts": {"impl": 1}
    }));
    let adopted =
        scene.goal(json!({"steps": steps(), "step": 3, "status": "gate", "errand": errand}));
    let done = scene.goal(json!({
        "steps": steps(), "step": 4, "status": "done", "errand": errand, "workdir": "/w", "attempts": {}
    }));
    for goal in [at_gate, adopted, done] {
        scene
            .same(&goal, What::Errand, "Merge main.\n\n  Then push.\n")
            .unwrap();
        scene
            .same(&goal, What::DeclareAgain, "Not yet:\nx")
            .unwrap();
    }
    let goal = scene.goal(json!({"steps": steps()}));
    scene.same(&goal, What::CarryOn, "Carry on.\n").unwrap();
    scene.same(&goal, What::Fix, "Fix it").unwrap();
    assert_eq!(scene.rust(&goal, What::Nudge, "Hello"), Ok("Hello".into()));
}

#[test]
fn a_request_with_a_gap_is_not_built() {
    let scene = Scene::new();
    let none = json!({"steps": steps(), "step": 4, "base_commit": null});
    let why = scene.same(&scene.goal(none), What::Step, "").unwrap_err();
    assert!(
        why.ends_with("base.md uses {{base}}, but the goal has none"),
        "{why}"
    );
    let file = json!({"steps": [{"name": "x", "prompt_file": "lost.md"}]});
    let why = scene.same(&scene.goal(file), What::Step, "").unwrap_err();
    assert_eq!(why, "the prompt file does not exist: lost.md");
    // A commit is no branch to aim at.
    let target = json!({"steps": steps(), "step": 1, "base": "HEAD~1"});
    let why = scene.same(&scene.goal(target), What::Step, "").unwrap_err();
    assert!(why.contains("uses {{target}}"), "{why}");
    let path = scene.stage.home().join("rules/review.md");
    write(&path, "{{base}}");
    let errand = json!({"steps": steps(), "step": 3, "status": "gate", "base_commit": null,
        "errand": {"key": "k", "watcher": "w"}});
    let why = scene
        .same(&scene.goal(errand), What::Errand, "x")
        .unwrap_err();
    assert!(why.contains("review.md uses {{base}}"), "{why}");
}
