//! A person changes goals that are in the queue

use std::fs;

use serde_json::json;

use crate::scene::play_on_one_terminal;

#[test]
fn a_goal_that_gets_a_dependency_waits_for_it_while_the_daemon_runs() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_MAX_PARALLEL", "2");
        s.run("add a A");
        s.run("add b B");
        s.run("add c C --after a");
        s.behave("a", "working");
        s.behave("b", "working");
        s.run("change c --after b --not-after a");
        let _daemon = s.daemon();
        s.wait_until("a and b run", || {
            s.status("a") == "running" && s.status("b") == "running"
        });

        // There is room and what it waited for at first is done, but not what it waits for now.
        s.finish("a");
        s.wait_until("a is done", || s.status("a") == "done");
        s.run("add d D --first");
        s.wait_until("d has started, so a round has passed c", || {
            s.status("d") != "pending"
        });
        assert_eq!(s.status("c"), "pending");
        s.refused("change b --after d");

        s.run("change c --not-after b");
        s.wait_until("c has started", || s.status("c") != "pending");
        assert_eq!(s.status("b"), "running");
    });
}

#[test]
fn the_goal_that_is_put_first_starts_next() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_MAX_PARALLEL", "1");
        for id in ["a", "b", "c"] {
            s.run(&format!("add {id} X"));
        }
        s.behave("a", "working");
        s.run("tick");
        let history = || fs::read_to_string(s.home().join("history.jsonl")).unwrap();
        let before = history();
        let said = s.run("change c --first");
        assert!(said.contains("c is now ahead of a, b"), "{said}");
        // Another one is added ahead of both, twice in a row for b.
        let said = s.run("add d X --ahead-of c");
        assert!(
            said.contains("d is now ahead of c, a, b (passed 2 times now)"),
            "{said}"
        );
        s.run("change c --ahead-of d");
        assert_eq!(history(), before, "another place is no move");

        s.behave("c", "working");
        s.finish("a");
        s.run("tick");
        s.run("tick");
        let all = ["a", "b", "c", "d"].map(|id| s.status(id));
        assert_eq!(all, ["done", "pending", "running", "pending"]);
        assert!(s.goal("c")["passed"].is_null());
    });
}

/// A step leaves the pipeline while one goal does it and another one waits for it.
#[test]
fn a_goal_that_waits_for_a_step_without_need_gets_on_once_that_has_left_the_pipeline() {
    play_on_one_terminal(|s| {
        s.repository();
        let work = |name: &str| json!({"name": name, "prompt": name});
        let suite = json!({"name": "suite", "prompt": "suite", "resources": ["suite"]});
        let review = json!({"name": "review", "type": "gate"});
        let pipeline = s.home().join("pipelines/mine.json");
        fs::create_dir_all(pipeline.parent().unwrap()).unwrap();
        let write = |steps| fs::write(&pipeline, serde_json::Value::to_string(&steps)).unwrap();
        write(json!([work("impl"), suite, review, work("land")]));
        s.run("add a A --pipeline mine");
        s.run("add b B --pipeline mine");
        s.behave("a", "commit:a.txt");
        s.behave("b", "commit:b.txt");
        s.run("tick");
        s.behave("a", "working");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.step("a"), "2/4 suite");
        assert_eq!([s.status("b"), s.step("b")], ["waiting", "2/4 suite"]);
        let arrival = s.goal("b")["reached"]["suite"]["commit"].clone();
        assert_eq!(arrival, *s.tip("pefleet/b"));
        while !s.run("wait --json --timeout-min 0").contains("\"timeout\"") {}

        write(json!([work("impl"), review, work("land")]));
        let _daemon = s.daemon();
        let said = s.run("change b --pipeline mine");
        assert!(
            said.contains("b: impl, review, land (gone: suite)"),
            "{said}"
        );
        assert!(
            said.contains("It waits for a person at 2/3 review"),
            "{said}"
        );
        assert_eq!([s.status("b"), s.step("b")], ["gate", "2/3 review"]);
        assert_eq!(
            s.goal("b")["reached"],
            json!({"review": s.goal("b")["reached"]["review"]})
        );
        assert_eq!(s.goal("b")["reached"]["review"]["commit"], arrival);
        let news = s.run("wait --json --timeout-min 0");
        assert!(
            news.contains("\"gate\"") && news.contains("\"b\""),
            "{news}"
        );

        // The one that does the step finishes it.
        s.run("change a --pipeline mine");
        assert_eq!(s.step("a"), "2/4 suite");
        assert_eq!(s.status("a"), "running");

        s.behave("b", "done");
        s.run("approve b");
        s.wait_until("b is done", || s.status("b") == "done");
        assert_eq!(s.status("a"), "running");
    });
}
