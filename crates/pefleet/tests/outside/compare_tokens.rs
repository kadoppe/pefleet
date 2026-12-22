use crate::common::{Session, write};
use crate::scene::play_on_one_terminal;
use serde_json::json;

#[path = "../../examples/compare_tokens/accounting.rs"]
mod accounting;

#[test]
fn each_worker_and_the_director_count_once() {
    play_on_one_terminal(|s| {
        let projects = s.stage.dir.join("projects");
        let record = |dir: &str, name: &str, session: Session| {
            let project = dir.replace(|c: char| !c.is_ascii_alphanumeric(), "-");
            write(
                &projects.join(project).join(format!("{name}.jsonl")),
                &session.text(),
            );
        };
        for id in ["red", "blue"] {
            s.run(&format!("add {id} task"));
            s.behave(id, "done");
            s.run("tick");
            let goal = s.goal(id);
            record(
                goal["workdir"].as_str().unwrap(),
                id,
                Session::new(1, goal["token"].as_str().unwrap()).uses(2, id, "m", [1, 2, 3, 4]),
            );
            s.run("tick");
        }
        let report = s.run("times --tokens --json");
        let dir = s.stage.dir.to_str().unwrap();
        record(
            dir,
            "lead",
            Session::new(1, "compare-pair")
                .uses(2, "plan", "m", [5, 6, 7, 8])
                .uses(2, "plan", "m", [5, 6, 7, 8])
                .answers(7, "one", json!({"agentId":"1"}))
                .answers(8, "two", json!({"agentId":"2"})),
        );
        let first = Session(Vec::new())
            .uses(3, "first", "m", [1, 2, 3, 4])
            .uses(5, "retry", "m", [1, 0, 0, 1]);
        record(dir, "lead/subagents/agent-1", first);
        let compare = |text: &str| accounting::compare(text, &projects, &s.stage.dir);
        let partial = compare(&report);
        assert_eq!(
            partial["pefleet"],
            json!({"m":{"input":2,"cache_write":4,"cache_read":6,"output":8}}),
            "{report}"
        );
        assert!(partial["directed"].is_null());
        record(
            dir,
            "lead/subagents/agent-2",
            Session(Vec::new()).uses(4, "second", "m", [1, 2, 3, 4]),
        );
        assert_eq!(
            compare(&report)["directed"],
            json!({"m":{"input":8,"cache_write":10,"cache_read":13,"output":17}})
        );
    });
}

#[test]
fn a_partial_or_repeated_report_is_no_total() {
    play_on_one_terminal(|s| {
        let mut goal = json!({
            "goal": "red", "status": "done", "tokens_complete": true,
            "steps": [{"step":"main", "tokens":{
                "m":{"input":1, "cache_write":2, "cache_read":3, "output":4}
            }}]
        });
        let red = goal.to_string();
        goal["goal"] = "blue".into();
        let both = format!("{red}\n{goal}");
        let mut bad = vec![red.clone(), format!("{both}\n{goal}")];
        goal["status"] = "running".into();
        bad.push(format!("{red}\n{goal}"));
        goal["status"] = "done".into();
        goal["tokens_complete"] = false.into();
        bad.push(format!("{red}\n{goal}"));
        goal["tokens_complete"] = true.into();
        for missing in [json!(null), json!({}), json!({"m":{"output":4}})] {
            goal["steps"][0]["tokens"] = missing;
            bad.push(format!("{red}\n{goal}"));
        }
        for text in bad {
            let result = accounting::compare(&text, &s.stage.dir, &s.stage.dir);
            assert_eq!(result, json!({"pefleet":null,"directed":null}), "{text}");
        }
    });
}
