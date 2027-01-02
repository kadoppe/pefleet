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
