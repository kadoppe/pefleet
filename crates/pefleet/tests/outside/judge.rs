use serde_json::Value;
use std::process::Command;

#[test]
fn judge_controls_keep_the_reading_blind_and_withhold_rankings() {
    let run = Command::new("python3")
        .args(["-IB", "tests/skill-evals/judge/run.py", "controls"])
        .env_clear()
        .env("PATH", crate::common::path())
        .current_dir(crate::common::root())
        .output()
        .unwrap();
    assert!(run.status.success(), "{run:?}");
    let result: Value = serde_json::from_slice(&run.stdout).unwrap();
    assert_eq!(result["blind_forms"], 24);
    assert_eq!(result["held_out"], 8);
    assert_eq!(result["owner_questions"], 6);
    assert_eq!(result["repeat_runs"], 2);
    assert_eq!(result["model"], "not_run");
    assert_eq!(result["human"], "pending");
    assert_eq!(result["rank"], Value::Null);
    for fault in [
        "altered",
        "leak",
        "wrong_source",
        "swapped",
        "omission",
        "false_success",
        "disagreement",
        "abstention",
        "timeout",
        "truncated",
        "translation",
        "unfilled",
        "fixture_as_owner",
        "changed_rubric",
        "missing_labels",
        "position",
    ] {
        assert_eq!(result["blocked"][fault], true, "{fault}");
    }
}
