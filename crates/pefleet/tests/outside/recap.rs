//! Returning to a queue in another process.
use crate::common::{now, read, write};
use crate::scene::play_on_one_terminal;
use serde_json::{Value, json};
use std::fs;

#[test]
fn recap_after_a_monitor_has_seen_review() {
    play_on_one_terminal(|s| {
        s.steps(
            &json!([{"name":"build","prompt":"B"},{"name":"review","type":"gate","note":"check"}]),
        );
        for id in ["older", "resting", "finished"] {
            s.run(&format!("add {id} A --steps-file steps.json"));
        }
        for _ in 0..4 {
            s.run("tick");
        }
        s.edit("older", "gate_since", json!(now() - 7200));
        s.run("pause resting");
        let cursor = s.home().join("wait.json");
        let old = s.run("recap --since 2d --until 1d");
        assert!(old.contains("older") && !cursor.exists(), "{old}");
        assert!(s.run("wait --json --timeout-min 0").contains("finished"));
        s.run("approve finished");
        crate::inbox::write_card(s, "Choose a release");
        s.run("card release card.json");
        let card = fs::read_dir(s.stage.dir.join("state/cards"))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|e| e == "json"))
            .unwrap();
        let mut value: Value = serde_json::from_str(&read(&card)).unwrap();
        value["answers"] =
            json!([{"answer":"text","text":"private answer","at":now()-180,"via":"inbox"}]);
        write(&card, &value.to_string());
        let files = [
            s.stage.queue(),
            s.home().join("history.jsonl"),
            cursor,
            card,
        ];
        let before = files.each_ref().map(|p| read(p));
        for _ in 0..2 {
            let report = s.run("recap --since 1h");
            assert!(
                report.find("older").unwrap() < report.find("Paused").unwrap(),
                "{report}"
            );
            assert!(
                report.find("resting").unwrap() < report.find("Changes from").unwrap(),
                "{report}"
            );
            assert_eq!(report.matches("finished").count(), 1, "{report}");
            let row = report.lines().find(|l| l.contains("finished")).unwrap();
            assert!(
                row.contains("review")
                    && row.contains("done")
                    && row.contains("history.jsonl")
                    && !row.contains("inbox"),
                "{report}"
            );
            assert!(report.contains("inbox") && !report.contains("private answer"));
            assert_eq!(before, files.each_ref().map(|p| read(p)));
        }
        assert!(s.run("wait --json --timeout-min 0").contains("release"));
        assert!(s.run("card --take release").contains("private answer"));
    });
}

#[test]
fn recap_distinguishes_missing_partial_and_quiet_history() {
    play_on_one_terminal(|s| {
        let history = s.home().join("history.jsonl");
        let report = || s.run("recap --since 1h");
        assert!(report().contains("History unavailable"));
        let run = json!({"event":"run","pid":1,"at":now()-7200,"limit":2});
        write(&history, &run.to_string());
        assert!(report().contains("No changes recorded"));
        write(&history, &format!("{run}\n{{"));
        let partial = report();
        assert!(
            partial.contains("Incomplete") && !partial.contains("No changes recorded"),
            "{partial}"
        );
        s.run("add example A");
        s.run("done example");
        write(&history, "");
        let missing = report();
        assert!(
            missing.contains("History unavailable")
                && missing.contains("example")
                && missing.contains("done"),
            "{missing}"
        );
        for args in [
            "",
            "--since bad",
            "--since 1h --until 2h",
            "--since 1h --since 2h",
            "--since 1d --json",
        ] {
            s.refused(&format!("recap {args}"));
        }
    });
}

#[test]
fn recap_separates_the_followers_turn() {
    play_on_one_terminal(|s| {
        crate::follow::at_gate(s);
        s.set("PEFLEET_FOLLOW", "follow/x");
        crate::follow::says(s, "others", "review", &[]);
        s.run("tick");
        let report = s.run("recap --since 1d");
        assert!(
            report.contains("Waiting on others") && report.contains("No decisions"),
            "{report}"
        );
    });
}

#[test]
fn recap_keeps_the_result_after_cleanup() {
    play_on_one_terminal(|s| {
        let at = now() - 60;
        let line = |goal: &str, event: &str| json!({"at":at,"goal":goal,"event":event,"step":"work","index":0,"of":1,"gate":false,"resources":[]});
        let dir = s.home().join("goals/saved");
        fs::create_dir_all(&dir).unwrap();
        write(
            &dir.join("goal.json"),
            &json!({"id":"saved","status":"done","done_at":at}).to_string(),
        );
        write(
            &s.home().join("history.jsonl"),
            &format!(
                "{}\n{}\n{}",
                line("saved", "done"),
                line("saved", "remove"),
                line("gone", "remove")
            ),
        );
        let report = s.run("recap --since 1h");
        assert!(
            report.contains("Incomplete") && report.contains("goals/saved/goal.json"),
            "{report}"
        );
        assert!(
            report
                .lines()
                .any(|l| l.contains("gone") && l.contains("history.jsonl") && !l.contains("done")),
            "{report}"
        );
    });
}

#[test]
fn recap_recognizes_only_verdicts_for_this_stop() {
    play_on_one_terminal(|s| {
        crate::follow::at_gate(s);
        let since = s.goal("a")["gate_since"].as_i64().unwrap();
        let verdict =
            |gate| json!({"goal":"a","gate":gate,"since":since,"verdict":"approve"}).to_string();
        s.verdict_file(&format!("inbox-a-{since}"), &verdict("other"));
        let report = || s.run("recap --since 1h");
        assert!(report().contains("Needs you"));
        s.verdict_file(".taking.123.review", &verdict("review"));
        assert!(report().contains("verdict pending"));
    });
}

#[test]
fn recap_needs_usable_records_and_keeps_the_previous_result() {
    play_on_one_terminal(|s| {
        let history = s.home().join("history.jsonl");
        write(&history, r#"{"at":1,"event":"run"}"#);
        let report = || s.run("recap --since 1h");
        assert!(report().contains("History unavailable"));
        let line = |event| json!({"at":now()-1,"goal":"again","event":event,"step":"work","index":0,"of":1,"gate":false,"resources":[]});
        write(
            &history,
            &format!("{}\n{}\n{}", line("done"), line("remove"), line("start")),
        );
        let text = report();
        assert!(
            text.contains("done") && text.contains("started") && text.contains("removed"),
            "{text}"
        );
    });
}
