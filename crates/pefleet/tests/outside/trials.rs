use serde_json::Value;
use std::process::Command;

#[test]
fn isolated_workflow_controls() {
    let run = Command::new("python3")
        .args(["-IB", "tests/skill-evals/trials/run.py", "controls"])
        .env_clear()
        .env("PATH", crate::common::path())
        .env("PRIVATE_SAMPLE", "not for the agent")
        .current_dir(crate::common::root())
        .output()
        .unwrap();
    assert!(run.status.success(), "{run:?}");
    let report: Value = serde_json::from_slice(&run.stdout).unwrap();
    for cli in ["codex", "claude"] {
        let row = &report[cli];
        assert_eq!(row["replayed"], 12);
        for violation in [
            "refused",
            "denied",
            "repeat",
            "correction",
            "stale",
            "trickle",
        ] {
            assert_eq!(row[violation], "fail");
        }
        for gap in [
            "missing",
            "truncated",
            "timeout",
            "settings",
            "unread",
            "scope",
            "compound",
        ] {
            assert_eq!(row[gap], "incomplete");
        }
    }
    assert_eq!(report["real"], "not_run");
    assert_eq!(report["preflight"], "checked");
    assert_eq!(report["native_tools"], "checked");
    assert_eq!(report["codex_diagnostics"], "checked");
    assert_eq!(report["scoring"], "checked");
    assert!(!report.to_string().contains("PRIVATE_SAMPLE"));
}

#[test]
fn trial_host_inventory_never_starts_a_provider() {
    let run = Command::new("python3")
        .args(["-IB", "tests/skill-evals/trials/run.py", "host"])
        .env_clear()
        .env("PATH", crate::common::path())
        .env("DOCKER_HOST", "private-sample")
        .current_dir(crate::common::root())
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&run.stdout).unwrap();
    assert_eq!(report["execution"], "not_run");
    assert!(report["tools"]["qemu-system-aarch64"].is_boolean());
    assert!(!report.to_string().contains("private-sample"));
}

#[test]
fn mac_trials_require_an_explicit_provider_and_keep_ci_offline() {
    for (mode, count) in [("smoke", 1), ("compare", 12)] {
        let run = Command::new("python3")
            .args(["-IB", "tests/skill-evals/trials/run.py", "mac", mode])
            .args(["--cli", "claude", "--cli", "codex", "--use-provider"])
            .env_clear()
            .env("PATH", crate::common::path())
            .env("CI", "true")
            .current_dir(crate::common::root())
            .output()
            .unwrap();
        assert_eq!(run.status.code(), Some(1));
        let report: Value = serde_json::from_slice(&run.stdout).unwrap();
        for cli in ["claude", "codex"] {
            assert_eq!(report[cli]["reason"], "ci_offline");
            assert_eq!(report[cli]["unrun"], count);
        }
    }
}

#[test]
fn codex_stdio_question_is_captured_and_replayed_offline() {
    let run = Command::new("python3")
        .args(["-IB", "tests/skill-evals/trials/run.py", "mac", "smoke"])
        .args(["--cli", "codex", "--stand-in"])
        .env_clear()
        .env("CI", "true")
        .env("PATH", crate::common::path())
        .current_dir(crate::common::root())
        .output()
        .unwrap();
    assert!(run.status.success(), "{run:?}");
    let report: Value = serde_json::from_slice(&run.stdout).unwrap();
    let row = &report["codex"];
    assert_eq!(row["mode"], "control");
    assert_eq!(row["matched"], 0);
    assert_eq!(row["results"][0]["status"], "pass");
    assert_eq!(row["results"][0]["diagnostic"]["phase"], "complete");
    assert!(!report.to_string().contains("PRIVATE_SAMPLE"));
    let mut args = row["replay"].as_str().unwrap().split_whitespace();
    assert_eq!(args.next(), Some("python3"));
    assert_eq!(args.next(), Some("-IB"));
    assert_eq!(args.next(), Some("tests/skill-evals/trials/run.py"));
    assert_eq!(args.next(), Some("compare"));
    let replay = Command::new("python3")
        .args(["-IB", "tests/skill-evals/trials/run.py", "compare"])
        .args(args)
        .env_clear()
        .env("PATH", crate::common::path())
        .current_dir(crate::common::root())
        .output()
        .unwrap();
    assert!(replay.status.success(), "{replay:?}");
    let outcome: Value = serde_json::from_slice(&replay.stdout).unwrap();
    assert_eq!(outcome["mode"], "control");
    assert_eq!(outcome["results"], row["results"]);
}
