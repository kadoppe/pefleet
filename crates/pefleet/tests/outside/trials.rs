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
