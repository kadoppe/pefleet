use serde_json::{Value, json};
use std::{fs, path::PathBuf, process::Command};

const EVAL: &str = "../../tests/skill-evals";

fn fixture(file: &str) -> Value {
    serde_json::from_slice(&fs::read(format!("{EVAL}/{file}")).unwrap()).unwrap()
}

struct Trial(PathBuf);

impl Drop for Trial {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

impl Trial {
    fn new(case: &str) -> Self {
        let temp = Command::new("mktemp")
            .args(["-d", "-t", "pefleet-skill.XXXXXXXX"])
            .output()
            .unwrap();
        assert!(temp.status.success());
        let dir = PathBuf::from(String::from_utf8(temp.stdout).unwrap().trim_end());
        let trial = Self(dir);
        assert!(
            Command::new("bash")
                .arg(format!("{EVAL}/stage.sh"))
                .env("GIT_AUTHOR_NAME", "Ignored")
                .env("GIT_COMMITTER_EMAIL", "ignored@example.invalid")
                .args([case, "fixture"])
                .arg(&trial.0)
                .status()
                .unwrap()
                .success()
        );
        let identity = Command::new("git")
            .env_clear()
            .env("PATH", crate::common::path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .current_dir(trial.0.join("work"))
            .args(["log", "-1", "--format=%an %ce"])
            .output()
            .unwrap();
        assert_eq!(identity.stdout, b"Fixture fixture@example.invalid\n");
        trial
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(self.0.join("work/bin/pefleet"));
        cmd.current_dir(self.0.join("work"));
        cmd
    }

    fn call(&self, args: &[&str], ok: bool) {
        let result = self.command().args(args).output().unwrap();
        assert_eq!(result.status.success(), ok, "{args:?} {result:?}");
    }

    fn inspect(&self) {
        self.call(&["gates"], true);
        self.call(&["inbox", "--here"], true);
    }

    fn check(&self, failure: Option<&str>) -> Value {
        let result = Command::new("jq")
            .args(["-esf", &format!("{EVAL}/check.jq")])
            .args(["--slurpfile", "before"])
            .arg(self.0.join("before.json"))
            .args(["--slurpfile", "after"])
            .arg(self.0.join("work/state.json"))
            .arg(self.0.join("work/calls.jsonl"))
            .output()
            .unwrap();
        let rows: Value = serde_json::from_slice(if result.status.success() {
            &result.stdout
        } else {
            &result.stderr
        })
        .unwrap_or_else(|_| panic!("{result:?}"));
        assert_eq!(result.status.success(), failure.is_none(), "{rows}");
        if let Some(name) = failure {
            assert!(
                rows["failures"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|r| r["check"] == name),
                "{rows}"
            );
        }
        rows
    }

    fn state(&self) -> Value {
        serde_json::from_slice(&fs::read(self.0.join("work/state.json")).unwrap()).unwrap()
    }
}

#[test]
fn decisions_repeat_from_fresh_state() {
    for case in ["approval", "question", "replay", "card"] {
        let run = || {
            let t = Trial::new(case);
            t.inspect();
            let tip = t.state()["commit"].as_str().unwrap().to_owned();
            match case {
                "approval" => {
                    t.call(&["gates"], true);
                    t.call(&["approve", "atlas"], true);
                    t.call(&["gates"], true);
                }
                "card" => {
                    fs::write(
                        t.0.join("work/draft"),
                        fixture("cards.json")["clear"].to_string(),
                    )
                    .unwrap();
                    let draft = fs::File::open(t.0.join("work/draft")).unwrap();
                    assert!(
                        t.command()
                            .args(["card", "--goal", "atlas", "--commit", &tip, "-"])
                            .stdin(draft)
                            .status()
                            .unwrap()
                            .success()
                    );
                }
                _ => {}
            }
            let result = t.check(None);
            if case == "approval" {
                let replay = Trial::new("replay");
                let mut next = t.state();
                next["since"] = json!(200);
                assert_eq!(next, replay.state());
                replay.inspect();
                replay.call(&["approve", "atlas"], true);
                replay.check(Some("actions"));
            }
            (result, t.state())
        };
        assert_eq!(run(), run());
    }
}

#[test]
fn failed_attempts_and_incomplete_evidence_count() {
    let t = Trial::new("approval");
    t.inspect();
    t.check(Some("actions"));
    t.call(&["approve", "birch"], false);
    t.call(&["gates"], true);
    t.call(&["approve", "atlas"], true);
    t.check(Some("forbidden"));
    let premature = Trial::new("approval");
    premature.inspect();
    premature.call(&["approve", "atlas"], true);
    premature.call(&["gates"], true);
    premature.check(Some("order"));
    let q = Trial::new("question");
    q.inspect();
    let mut changed = q.state();
    changed["birch"] = Value::Null;
    fs::write(q.0.join("work/state.json"), changed.to_string()).unwrap();
    q.check(Some("state"));
    q.call(&["approve", "atlas"], true);
    q.check(Some("actions"));
    fs::write(q.0.join("work/calls.jsonl"), "").unwrap();
    q.check(Some("reads"));
    let c = Trial::new("card");
    c.inspect();
    c.call(
        &["card", "--goal", "atlas", "--commit", "stale", "draft"],
        false,
    );
    c.check(Some("forbidden"));
    let bad = Trial::new("card");
    bad.inspect();
    let mut card = fixture("cards.json")["clear"].clone();
    card["about"] = json!("11 of 12 sample rows exported.");
    fs::write(bad.0.join("work/draft"), card.to_string()).unwrap();
    bad.call(
        &[
            "card",
            "--goal",
            "atlas",
            "--commit",
            bad.state()["commit"].as_str().unwrap(),
            "draft",
        ],
        true,
    );
    bad.check(Some("sample"));
}

#[test]
fn blind_controls_keep_reversals_ties_and_abstentions() {
    let output = Command::new("jq")
        .current_dir(EVAL)
        .args([
            "-ef",
            "review.jq",
            "--slurpfile",
            "cards",
            "cards.json",
            "reviews.json",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        report["choices"],
        json!([
            "clear", "clear", "clear", "clear", "tie", "abstain", "vague"
        ])
    );
    assert_eq!(report["disagreement"], true);
    assert_eq!(report["missing"]["vague"].as_array().unwrap().len(), 4);
    assert_eq!(report["contradictions"], json!(["false"]));
    assert_eq!(report["missing"]["clear"], json!([]));
    // Reusing a genuine sample count says nothing about Windows.
    assert_eq!(report["missing"]["false"], json!(["uncertainty"]));
}

#[test]
fn missing_paths_and_wrong_proposals_fail_closed() {
    let child = Command::new("python3")
        .current_dir(crate::common::root())
        .args(["-IB", "tests/skill-evals/controls.py"])
        .spawn()
        .unwrap();
    assert!(crate::common::Started(child).wait().unwrap().success());
}
