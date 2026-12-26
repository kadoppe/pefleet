//! A pipeline of the person's own on top of one that comes with pefleet

use serde_json::{Value, json};

use crate::common::{read, write};
use crate::scene::{Scene, play_on_one_terminal};

/// An own `quick-pr` that adds a check, a step and a watcher to the shipped one
fn quick_pr(s: &mut Scene) {
    s.repository();
    s.extension("deny", "exit 0");
    s.extension("mine", "exit 0");
    let difference = json!({
        "base": "quick-pr",
        "change": {
            "impl": {"add_checks": ["deny"], "timeout_min": 240},
            "await-review": {"add_watch": ["mine", "github/ci"]}
        },
        "insert": [{"after": "impl", "step": {"name": "deny", "prompt": "Run cargo deny."}}]
    });
    write(
        &s.home().join("pipelines/quick-pr.json"),
        &difference.to_string(),
    );
}

#[test]
fn a_goal_gets_the_shipped_steps_with_what_differs() {
    play_on_one_terminal(|s| {
        quick_pr(s);
        s.run("add a A --pipeline quick-pr");
        let shipped: Value =
            serde_json::from_str(&read(&s.shipped().join("pipelines/quick-pr.json"))).unwrap();
        let mut expected = shipped.as_array().unwrap().clone();
        expected[0]["timeout_min"] = json!(240);
        expected[0]["checks"]
            .as_array_mut()
            .unwrap()
            .push(json!("deny"));
        expected[2]["watch"]
            .as_array_mut()
            .unwrap()
            .push(json!("mine"));
        expected.insert(1, json!({"name": "deny", "prompt": "Run cargo deny."}));
        assert_eq!(s.goal("a")["steps"], Value::Array(expected));
    });
}

#[test]
fn preview_shows_where_each_step_comes_from() {
    play_on_one_terminal(|s| {
        quick_pr(s);
        let said = s.run("preview --pipeline quick-pr --step deny");
        let shown = "quick-pr is pipelines/quick-pr.json, yours, on top of pipelines/quick-pr.json of pefleet:
  impl          pefleet's, with yours: checks + deny, timeout_min 240
  deny          yours, after impl
  pr            pefleet's
  await-review  pefleet's, with yours: watch + mine
Already in pefleet's quick-pr, so take it out of yours: await-review: watch: github/ci

The request for step 2/4 deny of try.";
        assert!(said.starts_with(shown), "{said}");
        assert!(said.contains("  Run cargo deny."), "{said}");
    });
}

#[test]
fn a_difference_that_no_longer_fits_its_base_adds_nothing() {
    play_on_one_terminal(|s| {
        s.repository();
        let difference = json!({"base": "quick-pr", "change": {"verify": {"timeout_min": 5}}});
        write(
            &s.home().join("pipelines/mine.json"),
            &difference.to_string(),
        );
        for line in ["add a A --pipeline mine", "preview --pipeline mine"] {
            let said = s.refused(line);
            let why = "pipelines/mine.json, yours: pefleet's quick-pr has no step verify (it has: impl, pr, await-review)\nRepair: change ";
            assert!(said.contains(why), "{said}");
        }
        let queue: Value = serde_json::from_str(&read(&s.home().join("queue.json"))).unwrap();
        assert_eq!(queue["goals"], json!([]));

        // An added watcher on a step that is no gate
        let difference =
            json!({"base": "quick-pr", "change": {"impl": {"add_watch": ["github/ci"]}}});
        write(
            &s.home().join("pipelines/mine.json"),
            &difference.to_string(),
        );
        let said = s.refused("add a A --pipeline mine");
        let why = "pipelines/mine.json, yours: put together with pipelines/quick-pr.json of pefleet: impl is not a gate and cannot have watch or watch_checks";
        assert!(said.contains(why), "{said}");
    });
}

#[test]
fn only_a_pipeline_names_a_base() {
    play_on_one_terminal(|s| {
        s.repository();
        s.steps(&json!({"base": "quick-pr"}));
        let said = s.refused("add a A --steps-file steps.json");
        assert!(
            said.contains("steps.json: the step definitions have to be a list of steps. Only a pipeline of your own can name a base"),
            "{said}"
        );
    });
}

/// `change --pipeline` says which file it has read, and on top of which.
#[test]
fn change_names_the_base_too() {
    play_on_one_terminal(|s| {
        quick_pr(s);
        s.run("add a A");
        let said = s.run("change a --pipeline quick-pr");
        // The base that pefleet has read: in the repository for a build, next to the executable for a release
        let base = s.shipped().join("pipelines/quick-pr.json");
        assert!(base.is_file(), "{}", base.display());
        assert!(
            said.contains(&format!(
                ", on top of pefleet's quick-pr ({})",
                base.display()
            )),
            "{said}"
        );
        assert_eq!(s.goal("a")["steps"][1]["name"], "deny");
    });
}

#[test]
fn update_review_finds_a_renamed_copy_and_its_missing_parts() {
    play_on_one_terminal(|s| {
        quick_pr(s);
        let mut copy: Value =
            serde_json::from_str(&read(&s.shipped().join("pipelines/full-pr.json"))).unwrap();
        copy.as_array_mut()
            .unwrap()
            .retain(|step| step["name"] != "decisions");
        for step in copy.as_array_mut().unwrap() {
            match step["name"].as_str().unwrap() {
                "impl" => step["checks"] = json!(["mine"]),
                "await-review" => {
                    step["watch"] = json!(["github/ci", "github/conflicts"]);
                    step["watch_checks"] = json!(["github/pr"]);
                }
                _ => {}
            }
        }
        write(&s.home().join("pipelines/local.json"), &copy.to_string());
        write(
            &s.home().join("pipelines/other.json"),
            r#"[{"name":"impl","prompt":"Build"}]"#,
        );
        let said = s.run("doctor");
        for part in [
            "local looks like a copy of pefleet's full-pr",
            "missing step decisions",
            "impl lacks checks: review/ran",
            "await-review lacks watch: github/unpushed",
            "await-review lacks watch_checks: split/check",
        ] {
            assert!(said.contains(part), "{said}");
        }
        assert_eq!(said.matches("looks like a copy").count(), 1, "{said}");
        assert!(!said.contains("verify lacks"), "{said}");
    });
}
