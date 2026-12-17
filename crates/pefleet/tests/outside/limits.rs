//! The agents reach their usage limit: goals wait with their workers, and nobody starts who would meet it too.

use serde_json::{Value, json};

use crate::scene::{Scene, play_on_one_terminal};

const CARRY_ON: &str = "The usage limit that stopped you should be over.";

fn state(s: &Scene) -> Value {
    serde_json::from_str(&s.run("state")).unwrap()
}

/// The row of a goal in `list`
#[track_caller]
fn row(s: &Scene, id: &str) -> String {
    let list = s.run("list");
    let row = list.lines().find(|row| row.starts_with(&format!("{id} ")));
    row.unwrap_or_else(|| panic!("no {id} in {list}")).into()
}

/// With a free slot, or full ones would hide a start that comes too early.
#[test]
fn after_a_limit_right_after_the_start_all_go_on_in_their_sessions() {
    play_on_one_terminal(|s| {
        s.set("PEFLEET_MAX_PARALLEL", "3");
        for id in ["a", "b"] {
            s.run(&format!("add {id} A"));
            s.behave(id, "silent");
        }
        s.run("tick");
        for id in ["a", "b"] {
            s.meets_limit(id, Some(36000));
        }
        s.run("add c A");
        s.behave("c", "working");
        s.run("tick");
        s.run("tick");
        assert_eq!(
            ["a", "b", "c"].map(|id| s.status(id)),
            ["running", "running", "pending"]
        );
        assert_eq!(["a", "b"].map(|id| s.prompts(id)), [1, 1], "{}", s.log());
        assert_eq!(s.notices(), 1, "{}", s.log());
        assert!(
            s.log()
                .contains("LIMIT a: the agent has reached its usage limit, which ends in ")
        );
        assert!(!s.log().contains("NUDGE"), "{}", s.log());

        for id in ["a", "c"] {
            let row = row(s, id);
            assert!(row.contains(" usage-limit "), "{row}");
            assert!(
                row.contains("reached its usage limit, which ends in "),
                "{row}"
            );
        }
        let found = state(s);
        // The queue shows the later end. `b` has met its limit last, perhaps a second after `a`.
        let limit = &found["goals"][1]["usage_limit"];
        assert_eq!(found["usage_limit"]["until"], limit["until"]);
        let lasts = limit["until"].as_i64().unwrap() - found["as_of"].as_i64().unwrap();
        assert!((35000..=36000).contains(&lasts), "{limit}");
        assert_eq!(found["goals"][2]["usage_limit"], Value::Null);
        assert_eq!(found["goals"][2]["waits_for"][0]["kind"], "usage_limit");
        assert!(s.run("wait --json").contains(r#""event":"warning""#));

        s.limit_ends("a");
        s.limit_ends("b");
        s.run("tick");
        for id in ["a", "b"] {
            assert_eq!((s.prompts(id), s.starts(id)), (2, 1));
            assert!(s.last_request(id).contains(CARRY_ON));
        }
        assert_eq!(
            s.status("c"),
            "pending",
            "nobody knows yet whether it is over"
        );
        s.transcript("a");
        s.run("tick");
        assert_eq!(s.status("c"), "running", "{}", s.log());
        assert_eq!(s.goal("a")["usage_limit"], Value::Null);
        assert_eq!(s.notices(), 1, "{}", s.log());
    });
}

#[test]
fn a_person_who_continues_one_goal_before_the_reset_lets_all_go_on() {
    play_on_one_terminal(|s| {
        s.steps(&json!([{"name": "one", "prompt": "ONE"}, {"name": "two", "prompt": "TWO"}]));
        for id in ["a", "b"] {
            s.run(&format!("add {id} A --steps-file steps.json"));
        }
        s.run("tick");
        for id in ["a", "b"] {
            s.behave(id, "silent");
        }
        s.run("tick");
        assert_eq!(["a", "b"].map(|id| s.step(id)), ["2/2 two", "2/2 two"]);
        for id in ["a", "b"] {
            s.meets_limit(id, Some(36000));
        }
        s.run("tick");
        assert_eq!(["a", "b"].map(|id| s.prompts(id)), [2, 2]);

        // It is done before the next round.
        s.behave("a", "done");
        s.run("continue a 'I have bought more'");
        assert!(s.last_request("a").contains("I have bought more"));
        s.transcript("a");
        s.run("tick");
        assert_eq!(s.status("a"), "done", "{}", s.log());
        assert_eq!((s.status("b").as_str(), s.starts("b")), ("running", 1));
        assert!(s.last_request("b").contains(CARRY_ON), "{}", s.log());
    });
}

#[test]
fn without_an_end_the_tries_get_rarer_and_a_person_hears_of_it_if_it_lasts() {
    play_on_one_terminal(|s| {
        s.run("add a A");
        s.behave("a", "silent");
        s.run("tick");
        for (tries, notices) in [(0, 0), (1, 0), (2, 1), (3, 1)] {
            s.meets_limit("a", None);
            s.run("tick");
            let limit = &s.goal("a")["usage_limit"];
            assert_eq!(limit["tries"], tries, "{}", s.log());
            assert_eq!(s.notices(), notices, "{}", s.log());
            assert!(row(s, "a").contains("does not say until when. The next try is in "));
            s.limit_ends("a");
            s.run("tick");
            assert_eq!(s.prompts("a"), tries + 2);
        }
        assert_eq!(s.status("a"), "running");
    });
}

/// Claude Code cuts long text, sometimes in the middle of an emoji. The rest of the record still counts.
#[test]
fn a_limit_in_a_record_whose_text_was_cut_in_an_emoji_is_noticed() {
    play_on_one_terminal(|s| {
        s.run("add a A");
        s.behave("a", "silent");
        s.run("tick");
        s.meets_limit("a", Some(36000));
        s.cuts_emojis("a");
        s.run("tick");
        assert!(
            s.log()
                .contains("LIMIT a: the agent has reached its usage limit, which ends in "),
            "{}",
            s.log()
        );
        assert!(s.goal("a")["usage_limit"].is_object());
    });
}

#[test]
fn a_goal_that_waits_and_has_lost_its_worker_begins_again() {
    play_on_one_terminal(|s| {
        s.run("add a A");
        s.behave("a", "silent");
        s.run("tick");
        s.meets_limit("a", Some(36000));
        s.run("tick");
        s.terminal_answers(false);
        assert!(s.refused("continue a").contains("goes on waiting"));
        s.terminal_answers(true);
        s.worker_exits("a");
        s.run("continue a");
        assert_eq!(s.status("a"), "pending");
        assert_eq!(s.goal("a")["usage_limit"], Value::Null);
    });
}

#[test]
fn a_terminal_that_is_silent_at_the_reset_lets_no_goal_wait_for_ever() {
    play_on_one_terminal(|s| {
        s.run("add a A --timeout-min 1");
        s.behave("a", "silent");
        s.run("tick");
        s.meets_limit("a", Some(36000));
        s.run("tick");
        s.terminal_answers(false);
        s.run("tick");
        assert!(s.goal("a")["usage_limit"]["again_at"].is_number());
        s.limit_ends("a");
        s.run("tick");
        assert_eq!(s.status("a"), "running");
        let began = s.goal("a")["started_at"].as_i64().unwrap();
        s.edit("a", "started_at", (began - 61).into());
        s.run("tick");
        assert_eq!(s.status("a"), "park", "{}", s.log());
    });
}

#[test]
fn a_limit_in_the_middle_of_a_step_only_interrupts_it() {
    play_on_one_terminal(|s| {
        s.run("add a A");
        s.behave("a", "working");
        s.run("tick");
        s.transcript("a");
        s.run("tick");
        assert!(s.goal("a")["usage_limit"].is_null());
        s.meets_limit("a", Some(36000));
        s.run("tick");
        s.run("tick");
        assert_eq!((s.status("a").as_str(), s.prompts("a")), ("running", 1));

        s.limit_ends("a");
        s.run("tick");
        assert_eq!((s.prompts("a"), s.starts("a")), (2, 1), "{}", s.log());
        assert!(s.last_request("a").contains(CARRY_ON));
        s.transcript("a");
        s.run("tick");
        assert!(s.goal("a")["usage_limit"].is_null(), "{}", s.log());
        assert_eq!(s.status("a"), "running");
        s.finish("a");
        s.run("tick");
        assert_eq!(s.status("a"), "done", "{}", s.log());
        assert!(!s.log().contains("NUDGE"), "{}", s.log());
    });
}
