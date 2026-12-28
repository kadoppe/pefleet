use crate::common::{now, read, write};
use crate::scene::play_on_one_terminal;
use serde_json::{Value, json};

#[test]
fn parks_in_both_periods_count_stops_and_distinct_goals() {
    play_on_one_terminal(|s| {
        let reason = "changes_after_approval";
        let mut lines = String::new();
        let end = now();
        for (minutes, goal, code) in [
            (110, "a", reason),
            (100, "a", reason),
            (90, "b", reason),
            (85, "a", ""),
            (80, "b", "private-code"),
            (30, "a", reason),
        ] {
            let mut line = json!({"at":end-minutes*60,"event":"park","goal":goal,
                "step":"work","index":0,"of":1,"gate":false,"resources":[],"state":"parked"});
            if !code.is_empty() {
                line["park_reason_code"] = json!(code);
            } else {
                line["message"] = json!(
                    "After the approval, the worker changed more than the conflicts: private-file"
                );
            }
            lines.push_str(&format!("{line}\n"));
        }
        write(&s.home().join("history.jsonl"), &lines);
        let one = "insights --since 2h --until 1h";
        let both = "insights --since 1h --compare-since 2h";
        let report = |command: &str| {
            let text = s.run(command);
            let data = s.run(&format!("{command} --json"));
            assert!(!text.contains("private-") && !data.contains("private-"));
            (text, serde_json::from_str::<Value>(&data).unwrap())
        };
        let (text, data) = report(one);
        assert!(
            text.contains("changes_after_approval  3 stops on 2 goals"),
            "{text}"
        );
        assert!(text.contains("unknown  2 stops on 2 goals"));
        assert_eq!(
            data["park_reasons"],
            json!([
                {"reason":reason,"stops":3,"goals":2},{"reason":"unknown","stops":2,"goals":2}
            ])
        );
        let (text, comparison) = report(both);
        let compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            compact.contains("changes_after_approval 3 (2) 1 (1) -2"),
            "{text}"
        );
        assert!(compact.contains("unknown 2 (2) 0 (0) -2"));
        assert_eq!(comparison["before"]["park_reasons"], data["park_reasons"]);
        assert_eq!(comparison["after"]["park_reasons"][0]["stops"], 1);
        assert!(comparison["numbers"].as_array().unwrap().contains(&json!({
            "what":"park_stops","reason":reason,"unit":"stops","before":3,"after":1,
            "difference":-2,"counts":{"before":2,"after":1}
        })));
    });
}

#[test]
fn a_check_reports_only_a_single_known_marker_from_its_own_run() {
    play_on_one_terminal(|s| {
        s.steps(&json!([{"name":"work","prompt":"work","checks":["mine"]}]));
        for (id, markers, expected) in [
            ("a", "", "check_person"),
            ("b", "approval_unknown", "approval_unknown"),
            ("c", "approval_unknown foreign_commits", "check_person"),
        ] {
            s.extension(
                "mine",
                &format!(
                    r#"
for marker in {markers}; do
    mkdir "${{PEFLEET_CHECK_OBSERVATION_DIR:?}}/$marker"
done
echo 'After the approval, the worker changed more than the conflicts: private-file'
exit 20"#
                ),
            );
            s.run(&format!("add {id} A --steps-file steps.json"));
            let _daemon = s.daemon();
            s.wait_until("check stopped the goal", || s.status(id) == "park");
            let path = s.home().join("history.jsonl");
            s.wait_until("park appended after the queue write", || {
                read(&path).lines().any(|line| {
                    serde_json::from_str::<Value>(line)
                        .is_ok_and(|v| v["event"] == "park" && v["goal"] == id)
                })
            });
            let history = read(&path);
            assert!(!history.contains("private-file"));
            let park = history
                .lines()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .find(|v| v["event"] == "park" && v["goal"] == id)
                .unwrap();
            assert_eq!(park["park_reason_code"], expected);
        }
    });
}
