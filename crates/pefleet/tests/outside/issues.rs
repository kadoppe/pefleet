//! Goals from the issues of a tracker. The tracker is a program of the test, which says what is in a file.

use serde_json::{Value, json};
use std::fs;
use std::thread;

use crate::common::{read, write};
use crate::scene::{Scene, play_on_one_terminal};

const ADD: &str = "--from https://x.invalid/1";

/// All that the shipped check of issues looks for
const WHOLE: &str = "It is broken\n### Done when\nx\n### Out of scope\nx\n### Already decided\nx";

/// The issue 1, which ada, who is on the list, has written
fn issue(more: &Value) -> Value {
    let mut issue = json!({"item": "x:i1", "url": "https://x.invalid/1", "open": true, "title": "Broken", "text": WHOLE,
        "author": {"id": "x:1", "name": "ada"}, "edits": [], "accepted": null});
    let more = more.as_object().unwrap().clone();
    issue.as_object_mut().unwrap().extend(more);
    issue
}

/// What the tracker says to `find` or `look`
fn says(s: &Scene, what: &str, answer: &str) {
    write(&s.home().join(what), answer);
}

fn tracker(s: &mut Scene) {
    s.extension(
        "tracker/x",
        r#"printf '%s %s\n' "$1" "$(cat)" >> "$PEFLEET_HOME/asked"
env | grep '^PEFLEET_GOAL_' >> "$PEFLEET_HOME/asked"
cat "$PEFLEET_HOME/$1"
"#,
    );
    s.set("PEFLEET_TRACKER", "tracker/x");
    s.set("PEFLEET_TRACKER_PEOPLE", "x:1 x:2");
    says(s, "find", &issue(&json!({})).to_string());
}

fn queue(s: &Scene) -> Value {
    serde_json::from_str(&read(&s.home().join("queue.json"))).unwrap()
}

#[test]
fn a_goal_from_an_issue_says_so_everywhere() {
    play_on_one_terminal(|s| {
        tracker(s);
        // As if a worker or a check had called
        s.set("PEFLEET_GOAL_ID", "other");
        let steps = json!([{"name": "one", "prompt": "x"}, {"name": "look", "type": "gate"}]);
        s.steps(&steps);
        let said = s.run(&format!("add a A {ADD} --steps-file steps.json"));
        assert_eq!(said.trim(), "Added a, from https://x.invalid/1");
        let asked = read(&s.home().join("asked"));
        assert_eq!(asked, "find {\"url\":\"https://x.invalid/1\"}\n");
        let from = json!({"item": "x:i1", "url": "https://x.invalid/1"});
        assert_eq!(s.goal("a")["from"], from);
        assert_eq!(queue(s)["taken"]["x:i1"]["goals"], json!(["a"]));

        s.run("tick");
        let request = s.last_request("a");
        assert!(
            request.contains("This goal comes from https://x.invalid/1. Work from this request"),
            "{request}"
        );
        assert!(s.run("list").contains("from https://x.invalid/1"));
        assert!(
            s.run("state")
                .contains(r#""goal":"a","from":"https://x.invalid/1""#)
        );
        s.run("tick");
        assert!(
            s.run("gates")
                .contains(r#""goal":"a","from":"https://x.invalid/1""#)
        );
    });
}

#[test]
fn an_issue_is_taken_once_whatever_happens_to_its_goal() {
    play_on_one_terminal(|s| {
        tracker(s);
        s.run(&format!("add a A {ADD}"));
        let said = s.refused(&format!("add b B {ADD}"));
        assert!(
            said.contains("this issue was taken before, by a (pending)"),
            "{said}"
        );
        s.run("rm a");
        let said = s.refused(&format!("add b B {ADD}"));
        assert!(said.contains("by a (no longer in the queue)"), "{said}");
        let said = s.run(&format!("add b B {ADD} --again"));
        assert_eq!(said.trim(), "Added b, from https://x.invalid/1");
        assert_eq!(queue(s)["taken"]["x:i1"]["goals"], json!(["a", "b"]));
    });
}

/// What pefleet does by itself when the work is merged takes the goal out of the queue, too.
#[test]
fn an_issue_stays_taken_when_its_goal_was_cleaned_up() {
    play_on_one_terminal(|s| {
        tracker(s);
        s.repository();
        s.run(&format!("add a A {ADD}"));
        s.behave("a", "commit:a.txt");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "done");
        s.git("merge -q pefleet/a");
        s.run("tick");
        s.run("tick");
        assert!(s.has_left("a"), "{}", s.log());
        let said = s.refused(&format!("add b B {ADD}"));
        assert!(said.contains("by a (no longer in the queue)"), "{said}");
    });
}

/// A goal that ended at a gate after a design, and has built nothing, is soon cleaned up. The goal that builds the design
/// comes after that, and is a detour: one goal with a gate after the design does both.
#[test]
fn no_second_goal_from_an_issue_after_one_that_only_planned() {
    play_on_one_terminal(|s| {
        tracker(s);
        s.repository();
        let steps = json!([{"name": "design", "prompt": "x"}, {"name": "look", "type": "gate"}]);
        s.steps(&steps);
        s.run(&format!("add a A {ADD} --steps-file steps.json"));
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("a"), "gate");
        s.run("approve a");
        assert_eq!(s.status("a"), "done");
        // Nothing was committed, so pefleet does not see it as merged. Whoever looks after the queue cleans it up.
        s.run("clean a");
        s.run("tick");
        assert!(s.has_left("a"), "{}", s.log());

        let said = s.refused(&format!("add b B {ADD} --again"));
        assert!(
            said.contains("a ended at its last gate without a commit, so it only planned the work"),
            "{said}"
        );
        assert!(said.contains("--again --after-plan"), "{said}");
        let said = s.refused(&format!("add b B {ADD} --after-plan"));
        assert!(said.contains("so it needs --again"), "{said}");
        let said = s.run(&format!("add b B {ADD} --again --after-plan"));
        assert_eq!(said.trim(), "Added b, from https://x.invalid/1");
        assert_eq!(queue(s)["taken"]["x:i1"]["plans"], json!(["a"]));
    });
}

#[test]
fn of_several_that_take_an_issue_at_once_one_gets_it() {
    play_on_one_terminal(|s| {
        tracker(s);
        let s = &*s;
        let added = thread::scope(|scope| {
            let tries =
                (0..4).map(|i| scope.spawn(move || s.try_run(&format!("add g{i} A {ADD}"))));
            let tries: Vec<_> = tries.collect();
            tries
                .into_iter()
                .map(|one| one.join().unwrap())
                .filter(|code| *code == Some(0))
                .count()
        });
        assert_eq!(added, 1);
        assert_eq!(queue(s)["goals"].as_array().unwrap().len(), 1);
    });
}

#[test]
fn a_text_that_nobody_on_the_list_wrote_or_accepted_is_refused() {
    play_on_one_terminal(|s| {
        tracker(s);
        let eve = json!({"id": "x:9", "name": "eve\u{1b}[2J"});
        says(s, "find", &issue(&json!({"author": eve})).to_string());
        let said = s.refused(&format!("add a A {ADD}"));
        assert!(
            said.contains("nobody on the list of people has accepted it, and eve"),
            "{said}"
        );
        assert!(said.contains("(x:9)") && !said.contains('\u{1b}'), "{said}");

        let accepted = json!({"by": {"id": "x:2", "name": "bob"}, "at": 9000});
        let more = json!({"author": eve, "accepted": accepted});
        says(s, "find", &issue(&more).to_string());
        s.set("PEFLEET_TRACKER_PEOPLE", "");
        let said = s.refused(&format!("add a A {ADD}"));
        assert!(said.contains("is empty (PEFLEET_TRACKER_PEOPLE)"), "{said}");
        assert_eq!(queue(s)["goals"], json!([]));
        assert!(queue(s).get("taken").is_none());

        s.set("PEFLEET_TRACKER_PEOPLE", "x:1 x:2");
        s.run(&format!("add a A {ADD}"));
    });
}

#[test]
fn a_tracker_without_a_proper_answer_adds_nothing() {
    play_on_one_terminal(|s| {
        tracker(s);
        for (code, answer, expected) in [
            (
                "exit 30",
                "",
                "cannot be asked now. Try again later: no net",
            ),
            ("exit 3", "", "has no answer (exit code 3): no net"),
            ("exit 0", "", "is broken"),
            ("exit 0", "{}", "is broken"),
            (
                "exit 0",
                &issue(&json!({"url": "javascript:1"})).to_string(),
                "its url is no address",
            ),
            (
                "exit 0",
                &issue(&json!({"item": ""})).to_string(),
                "an issue has no item",
            ),
        ] {
            says(s, "find", answer);
            let script = format!("cat \"$PEFLEET_HOME/find\"; echo no net >&2; {code}\n");
            s.extension("tracker/x", &script);
            let said = s.refused(&format!("add a A {ADD}"));
            assert!(said.contains(expected), "{code} {answer}: {said}");
        }
        s.set("PEFLEET_TRACKER", "tracker/none");
        let said = s.refused(&format!("add a A {ADD}"));
        assert!(said.contains("there is no such extension"), "{said}");
        assert_eq!(queue(s)["goals"], json!([]));
    });
}

#[test]
fn a_tracker_may_answer_without_reading_the_question() {
    play_on_one_terminal(|s| {
        tracker(s);
        s.extension("tracker/x", "cat \"$PEFLEET_HOME/find\"\n");
        // More than fits into a pipe, and less than Linux allows for one argument
        let long = "x".repeat(100_000);
        let said = s.run(&format!("add a A --from https://x.invalid/{long}"));
        assert_eq!(said.trim(), "Added a, from https://x.invalid/1");
    });
}

#[test]
fn without_a_tracker_there_are_no_issues() {
    play_on_one_terminal(|s| {
        for line in [&format!("add a A {ADD}"), "issues"] {
            let said = s.refused(line);
            assert!(said.contains("pefleet knows no tracker here"), "{said}");
        }
        let said = s.refused("add a A --again");
        assert!(said.contains("--again is for another goal"), "{said}");
        s.run("add a A");
        assert!(s.goal("a").get("from").is_none() && queue(s).get("taken").is_none());
    });
}

/// Somebody has edited it by hand. To guess what was taken would be to take it again.
#[test]
fn a_record_that_cannot_be_read_stops_only_goals_from_issues() {
    play_on_one_terminal(|s| {
        tracker(s);
        let mut broken = queue(s);
        broken["taken"] = json!({"x:i1": {"goals": "a"}});
        write(&s.home().join("queue.json"), &broken.to_string());
        for line in [&format!("add a A {ADD} --again"), "issues", "check"] {
            let said = s.refused(line);
            assert!(said.contains("taken: goals: not an array"), "{said}");
        }
        s.run("add b B");
        s.run("tick");
        assert_eq!(s.status("b"), "running");
        assert_eq!(queue(s)["taken"], broken["taken"]);
    });
}

#[test]
fn the_issues_that_are_accepted_or_taken() {
    play_on_one_terminal(|s| {
        tracker(s);
        s.run(&format!("add a A {ADD}"));
        fs::remove_file(s.home().join("asked")).unwrap();
        let (eve, bob) = (
            json!({"id": "x:9", "name": "eve"}),
            json!({"id": "x:2", "name": "bob"}),
        );
        let other = |n: u32, more: Value| {
            let mut other = issue(&more);
            other["item"] = json!(format!("x:i{n}"));
            other["url"] = json!(format!("https://x.invalid/{n}"));
            other
        };
        let by = |who: &Value| json!({"by": who, "at": 9000});
        let edits = json!([{"by": eve, "at": 9001}]);
        let issues = [
            issue(&json!({})),
            other(
                2,
                json!({"author": eve, "accepted": by(&bob), "title": "a\u{1b}b"}),
            ),
            other(
                3,
                json!({"author": eve, "accepted": by(&bob), "edits": edits}),
            ),
            other(4, json!({"open": false})),
        ];
        let answer = json!({"me": bob, "issues": issues});
        says(s, "look", &answer.to_string());
        let before = queue(s);
        let said = s.run("issues");
        let lines: Vec<&str> = said.lines().collect();
        assert_eq!(lines.len(), 3, "{said}");
        assert_eq!(
            lines[0],
            "https://x.invalid/1  taken by a (pending)  Broken"
        );
        assert!(
            lines[1].starts_with("https://x.invalid/2  accepted by bob"),
            "{said}"
        );
        assert!(!said.contains('\u{1b}'), "{said}");
        assert!(
            lines[2].contains("not accepted  ")
                && lines[2].contains("  eve (x:9) has changed the text after"),
            "{said}"
        );
        assert_eq!(
            read(&s.home().join("asked")),
            "look {\"items\":[\"x:i1\"],\"accepted\":true}\n"
        );
        let states = s.run("issues --json");
        let states: Vec<Value> = states
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(
            states[0]["goals"],
            json!([{"goal": "a", "status": "pending"}])
        );
        let states: Vec<&Value> = states.iter().map(|one| &one["state"]).collect();
        assert_eq!(states, ["taken", "accepted", "refused"]);
        assert_eq!(queue(s), before);

        // Half an answer would look as if the rest did not exist.
        says(s, "look", &json!({"issues": issues}).to_string());
        assert!(s.refused("issues").contains("missing field `me`"));
        says(s, "look", &json!({"me": bob, "issues": []}).to_string());
        assert!(s.run("issues").contains("No open issue is accepted"));
    });
}

#[test]
fn a_goal_from_an_issue_that_lacks_something_is_added_with_a_hint() {
    play_on_one_terminal(|s| {
        tracker(s);
        let text = "It is broken\n### Already decided\nx";
        says(s, "find", &issue(&json!({"text": text})).to_string());
        let said = s.run(&format!("add a A {ADD}"));
        let lines: Vec<&str> = said.lines().collect();
        assert_eq!(lines.len(), 5, "{said}");
        assert_eq!(lines[0], "Added a, from https://x.invalid/1");
        assert!(lines[1].ends_with("(issue/form):"), "{said}");
        assert!(lines[2].starts_with("  Done when: "), "{said}");
        assert!(lines[3].starts_with("  Out of scope: "), "{said}");
        assert!(lines[4].ends_with("change a --prompt-file FILE"), "{said}");
        assert_eq!(s.status("a"), "pending");
        // The goal is refused, so there is nothing to say about the issue.
        let said = s.refused(&format!("add b B {ADD}"));
        assert!(!said.contains("lacks"), "{said}");
    });
}

/// A check of the person, which takes the place of the shipped one by its name. It does what `script` says.
fn check(s: &Scene, script: &str) {
    let note = "printf '%s %s\\n' \"$1\" \"$(cat)\" >> \"$PEFLEET_HOME/checked\"\n";
    s.extension("issue/form", &format!("{note}{script}\n"));
}

#[test]
fn a_check_of_issues_of_your_own_can_refuse_one() {
    play_on_one_terminal(|s| {
        tracker(s);
        check(s, "printf 'No label\\342\\200\\256\\nNor text\\n'; exit 20");
        let checked = s.home().join("checked");
        // It never gets a text that does not count.
        let eve = json!({"id": "x:9", "name": "eve"});
        says(s, "find", &issue(&json!({"author": eve})).to_string());
        s.refused(&format!("add a A {ADD}"));
        assert!(!checked.exists());

        says(s, "find", &issue(&json!({"text": "x"})).to_string());
        let said = s.refused(&format!("add a A {ADD}"));
        let why = "no goal can be made from https://x.invalid/1: No label\\u{202e}\n  Nor text";
        assert!(
            said.contains(why) && said.contains("(said by issue/form)"),
            "{said}"
        );
        let asked = r#"look {"issue":{"url":"https://x.invalid/1","title":"Broken","text":"x"}}"#;
        assert_eq!(read(&checked).trim(), asked);
        assert_eq!(queue(s)["goals"], json!([]));
        assert!(queue(s).get("taken").is_none());

        s.set("PEFLEET_ISSUE_CHECK", "0");
        let said = s.run(&format!("add a A {ADD}"));
        assert_eq!(said.trim(), "Added a, from https://x.invalid/1");
    });
}

#[test]
fn a_check_of_issues_without_an_answer_stops_no_goal() {
    play_on_one_terminal(|s| {
        tracker(s);
        for (n, (script, expected)) in [
            (
                "echo oops >&2; exit 1",
                "issue/form is broken (exit code 1): oops",
            ),
            ("exit 10", "without saying what is missing"),
            (
                "echo no net >&2; exit 30",
                "issue/form cannot tell now: no net",
            ),
        ]
        .iter()
        .enumerate()
        {
            check(s, script);
            let said = s.run(&format!("add g{n} A {ADD} --again"));
            assert!(said.starts_with(&format!("Added g{n}, ")), "{said}");
            assert!(said.contains("\nNobody has checked"), "{said}");
            assert!(said.contains(expected), "{said}");
        }
        s.set("PEFLEET_ISSUE_CHECK", "no/where");
        let said = s.run(&format!("add a A {ADD} --again"));
        assert!(said.contains("there is no such extension"), "{said}");
    });
}

/// `add` uses the shipped files that the daemon has kept, and those of an older version have no check of issues.
#[test]
fn files_from_before_the_check_of_issues_are_no_reason_to_complain() {
    play_on_one_terminal(|s| {
        tracker(s);
        says(s, "find", &issue(&json!({"text": "x"})).to_string());
        // Something that keeps the daemon here
        s.run("add other B");
        s.behave("other", "working");
        let _daemon = s.daemon();
        s.wait_until("other runs", || s.status("other") == "running");
        let mut kept = fs::read_dir(s.home().join("shipped")).unwrap();
        let kept = kept.next().unwrap().unwrap().path();
        fs::remove_dir_all(kept.join("extensions/issue")).unwrap();
        let said = s.run(&format!("add a A {ADD}"));
        assert_eq!(said.trim(), "Added a, from https://x.invalid/1");
    });
}

#[test]
fn candidates_use_the_same_trust_rule_as_add() {
    play_on_one_terminal(|s| {
        tracker(s);
        s.run(&format!("add a A {ADD}"));
        let before = queue(s);
        let bob = json!({"id":"x:2","name":"bob"});
        let eve = json!({"id":"x:9","name":"ada"});
        let accepted = json!({"by":bob,"at":9000});
        let edits = json!([{"by":eve,"at":9001}]);
        let other = |n: u32, more: Value| {
            let mut one = issue(&more);
            one["item"] = json!(format!("x:i{n}"));
            one["url"] = json!(format!("https://x.invalid/{n}"));
            one
        };
        let taken = issue(&json!({}));
        let labeled = other(2, json!({"accepted":accepted,"author":eve}));
        let refused = other(3, json!({"accepted":accepted,"edits":edits}));
        let written = other(4, json!({"edits":[{"by":bob,"at":1}]}));
        let answer = json!({"me":bob,"issues":[taken,labeled,refused,taken],
            "authored":[taken,labeled,refused,written,written,other(5,json!({"author":eve})),
            other(6,json!({"edits":edits})),other(7,json!({"open":false}))]});
        says(s, "look", &answer.to_string());
        let text = s.run("issues --candidates");
        assert_eq!(text.lines().count(), 4, "{text}");
        assert!(text.contains("written by ada"));
        assert!(read(&s.home().join("asked")).ends_with(
            "look {\"items\":[\"x:i1\"],\"accepted\":true,\"authors\":[\"x:1\",\"x:2\"]}\n"
        ));
        let lines = s.run("issues --json --candidates");
        let rows: Vec<Value> = lines
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0]["state"], "taken");
        assert_eq!(rows[0]["goals"][0]["goal"], "a");
        assert_eq!(rows[1]["state"], "accepted");
        assert_eq!(rows[2]["state"], "refused");
        assert_eq!(
            rows[3],
            json!({"item":"x:i4","url":"https://x.invalid/4","title":"Broken","state":"written","by":"ada","why":null,"goals":[]})
        );
        assert_eq!(queue(s), before);
        says(s, "find", &other(4, json!({"edits":edits})).to_string());
        assert!(
            s.refused("add b B --from https://x.invalid/4")
                .contains("changed it")
        );
    });
}

#[test]
fn candidates_need_a_complete_answer_even_from_an_older_tracker() {
    play_on_one_terminal(|s| {
        tracker(s);
        let mut answer = json!({"me":{"id":"x:1","name":"ada"},"issues":[issue(&json!({}))]});
        says(s, "look", &answer.to_string());
        let plain = s.run("issues --json");
        assert!(plain.contains("Broken"));
        let incomplete = || {
            let said = s.refused("issues --candidates --json");
            assert!(
                said.contains("incomplete")
                    && said.contains("pefleet issues")
                    && !said.contains("Broken"),
                "{said}"
            );
        };
        incomplete();
        for extra in [
            Value::Null,
            json!([{}]),
            json!([issue(&json!({"item":""}))]),
        ] {
            answer["authored"] = extra;
            says(s, "look", &answer.to_string());
            incomplete();
        }
        answer["authored"] = json!([]);
        says(s, "look", &answer.to_string());
        assert_eq!(s.run("issues --candidates --json"), plain);
        s.extension("tracker/down", "echo unavailable >&2; exit 30");
        s.set("PEFLEET_TRACKER", "tracker/down");
        let said = s.refused("issues --candidates");
        assert!(said.contains("unavailable") && said.contains("incomplete"));
    });
}

mod filing;
mod withdrawal;

mod planned;

mod project_sync;

mod linear;
