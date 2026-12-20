//! The operator gets the real state of a disposable queue and a tracker reply.
use super::*;
use crate::common::root;
use std::io::Write;
use std::process::{Command, Stdio};

fn gate(s: &mut Scene) {
    s.repository();
    tracker(s);
    s.steps(&json!([{"name":"one","prompt":"x"},{"name":"look","type":"gate"}]));
    s.run(&format!("add a A {ADD} --steps-file steps.json"));
    s.run("tick");
    s.run("tick");
    assert_eq!(s.status("a"), "gate");
}

fn check(s: &Scene, action: &str, issue: &str, before: &Value) -> Value {
    let mut child = Command::new("python3")
        .args(["-I"])
        .arg(root().join("claude-plugin/skills/operate/scripts/withdraw.py"))
        .arg(action)
        .arg(s.home())
        .args(["a", "https://x.invalid/1", issue])
        .arg(before.to_string())
        .current_dir(s.dir())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(s.run("state").as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn refusal_and_ambiguity_leave_work_pending() {
    play_on_one_terminal(|s| {
        gate(s);
        for (intent, next) in [("refuse", "leave"), ("unclear", "ask"), ("pause", "pause")] {
            assert_eq!(check(s, intent, "null", &Value::Null)["next"], next);
        }
        let pause = check(s, "pause", "null", &Value::Null);
        assert_eq!(check(s, "pause", "null", &pause)["next"], "pause");
        s.run("pause a");
        assert_eq!(check(s, "pause", "null", &pause)["next"], "paused");
        assert_eq!(s.status("a"), "gate");
    });
}

const OPEN: &str = r#"{"url":"https://x.invalid/1","id":"I1","state":"OPEN"}"#;

#[test]
fn withdrawal_protects_work_and_dependencies() {
    play_on_one_terminal(|s| {
        gate(s);
        let plan = check(s, "withdraw", "null", &Value::Null);
        assert_eq!(plan["next"], "remove-keep");
        let file = s.worktree("a").join("unsaved");
        write(&file, "keep me");
        assert_eq!(check(s, "withdraw", "null", &plan)["next"], "blocked");
        assert_eq!(read(&file), "keep me");
        s.run("add b B --after a");
        assert!(
            check(s, "withdraw", "null", &plan)["reason"]
                .as_str()
                .unwrap()
                .contains("b depends")
        );
        s.refused("rm a --keep");
    });
}

#[test]
fn retry_only_the_issue_after_removal() {
    play_on_one_terminal(|s| {
        gate(s);
        let run = |issue: &str, before: &Value| check(s, "withdraw-close", issue, before);
        assert_eq!(
            run(&OPEN.replace("/1", "/2"), &Value::Null)["next"],
            "blocked"
        );
        let plan = run(OPEN, &Value::Null);
        assert_eq!(plan["next"], "remove-keep");
        assert_eq!(run(OPEN, &plan)["next"], "remove-keep");
        s.run("rm a --keep");
        assert_eq!(run(OPEN, &Value::Null)["next"], "blocked");
        let offline = run("null", &plan);
        assert_eq!(offline["next"], "blocked");
        assert_eq!(offline["absent"], true);
        let retry = run(OPEN, &offline);
        assert_eq!(retry["next"], "close");
        assert_eq!(run(&OPEN.replace("I1", "I2"), &retry)["next"], "blocked");
        assert_eq!(run(OPEN, &retry)["next"], "close");
        let verified = run(&OPEN.replace("OPEN", "CLOSED"), &retry);
        assert_eq!(verified["next"], "verified");
        assert_eq!(run(OPEN, &verified)["next"], "blocked");
        s.run("add a Another");
        assert_eq!(run(OPEN, &retry)["next"], "blocked");
    });
}
