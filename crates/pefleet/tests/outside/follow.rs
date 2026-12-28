//! Who has the next move at a gate, as a follower says. The follower is a program of the test, which says what is in a
//! file.

use serde_json::{Value, json};

use crate::common::{read, root, write};
use crate::scene::{Scene, play_on_one_terminal};

/// A goal at a gate, whose pull requests go into `develop` of `origin`
pub fn at_gate(s: &mut Scene) {
    at_gate_watched_by(s, &[]);
}

pub fn at_gate_watched_by(s: &mut Scene, watchers: &[&str]) {
    s.repository();
    s.git("remote add origin ../none");
    s.git("update-ref refs/remotes/origin/develop HEAD");
    s.set("PEFLEET_BASE", "origin/develop");
    s.set("PEFLEET_WATCH_SECS", "0");
    s.extension(
        "follow/x",
        r#"{ cat; echo; } >> "$PEFLEET_HOME/asked"
cat "$PEFLEET_HOME/says" 2>/dev/null || exit 30
"#,
    );
    s.steps(&json!([
        {"name": "impl", "prompt": "I"},
        {"name": "review", "type": "gate", "note": "read the diff", "watch": watchers},
    ]));
    s.run("add a A --steps-file steps.json");
    s.behave("a", "commit:work.txt");
    s.run("tick");
    s.run("tick");
    assert_eq!(s.status("a"), "gate");
}

/// What the follower says about the goal a
pub fn says(s: &Scene, next: &str, text: &str, news: &[&str]) {
    let answer = json!({"goals": [{"goal": "a", "next": next, "text": text,
        "url": "https://h.invalid/o/r/pull/12", "news": news, "commit": null}]});
    write(&s.home().join("says"), &answer.to_string());
}

fn gates(s: &Scene) -> Value {
    serde_json::from_str(&s.run("gates")).unwrap()
}

#[test]
fn a_goal_whose_worker_is_gone_gets_its_answer_and_wait_tells_the_move_of_a_person() {
    play_on_one_terminal(|s| {
        at_gate(s);
        s.set("PEFLEET_FOLLOW", "follow/x");
        s.worker_exits("a");
        // It cannot tell yet.
        s.run("tick");
        let list = s.run("list");
        assert_eq!(
            list.lines().nth(1).unwrap().split_whitespace().nth(5),
            Some("?"),
            "{list}"
        );
        assert!(gates(s)["next_move"].is_null());
        says(s, "others", "#12 waits for a review by alice", &[]);
        s.run("tick");
        let asked = read(&s.home().join("asked"));
        let asked: Value = serde_json::from_str(asked.lines().last().unwrap()).unwrap();
        let asked = &asked["goals"][0];
        assert_eq!(asked["goal"], "a");
        assert_eq!(asked["target"], "develop", "{asked}");
        assert_eq!(asked["branch"], "pefleet/a");
        assert!(asked["pull_request"].is_null(), "{asked}");
        assert_eq!(asked["gate"], "review");
        let next = &gates(s)["next_move"];
        assert_eq!(next["next"], "others", "{next}");
        assert_eq!(next["text"], "#12 waits for a review by alice");
        let list = s.run("list");
        let row = list.lines().nth(1).unwrap();
        assert!(row.contains(" others "), "{list}");
        // The note of the gate is for the person, and not about the move of others.
        assert!(
            row.contains("#12 waits for a review by alice, for "),
            "{row}"
        );
        assert!(!row.contains("read the diff"), "{row}");
        assert!(!s.log().contains("NEXT"), "the first answer is silent");

        // Others have the next move, so the first call does not count the gate as the person's.
        let said = s.run("wait --timeout-min 0");
        let others = "waiting for a person: no goal; waiting for others: a (for ";
        assert!(said.contains(others), "{said}");
        assert!(
            said.contains("1 goal at a gate waits for others or its worker, and is left out"),
            "{said}"
        );
        // Without a watcher and without a worker, a conflict is the move of the person.
        says(s, "worker", "#12 conflicts with its base", &["conflict:12"]);
        s.run("tick");
        let next = &gates(s)["next_move"];
        assert_eq!(next["next"], "you", "{next}");
        let told = s.run("wait --json");
        let told: Vec<Value> = told
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let [told] = &told[..] else {
            panic!("{told:?}");
        };
        assert_eq!(told["event"], "next", "{told}");
        assert_eq!(told["goal"], "a");
        let text = "you: #12 conflicts with its base, and no watcher looks after it https://h.invalid/o/r/pull/12";
        assert_eq!(told["text"], text);
        assert_eq!(s.notices(), 2, "the gate, and the move");
        let row = s.run("list");
        assert!(row.contains(" you "), "{row}");
        assert!(row.contains("; read the diff"), "{row}");
    });
}

#[test]
fn a_broken_follower_is_told_once() {
    play_on_one_terminal(|s| {
        at_gate(s);
        s.set("PEFLEET_FOLLOW", "follow/x");
        write(
            &s.home().join("says"),
            r#"{"goals": [{"goal": "a", "next": "later"}]}"#,
        );
        s.run("tick");
        s.run("tick");
        assert_eq!(
            s.log().matches("WARN the follower is broken").count(),
            1,
            "{}",
            s.log()
        );
        assert!(gates(s)["next_move"].is_null());
        assert_eq!(s.notices(), 2, "the gate, and the follower");
    });
}

#[test]
fn without_the_setting_nobody_asks_and_everything_looks_as_before() {
    play_on_one_terminal(|s| {
        at_gate(s);
        says(s, "you", "alice wants changes on #12", &["changes:12@t"]);
        s.run("tick");
        assert!(!s.home().join("asked").exists());
        let list = s.run("list");
        let row = list.lines().nth(1).unwrap();
        assert_eq!(row.split_whitespace().nth(5), Some("-"), "{list}");
        assert!(row.contains("waiting for review for "), "{row}");
        assert_eq!(list.lines().count(), 2, "no line with sums: {list}");
        assert!(gates(s)["next_move"].is_null());
        let said = s.run("wait --timeout-min 0");
        assert!(
            said.contains(" gate a: waiting for a person at 2/2 review"),
            "{said}"
        );
        assert!(!said.contains("left out"), "{said}");
        assert!(!s.run("insights").contains("OTHERS"));
    });
}

#[test]
fn a_gate_where_others_have_the_next_move_is_left_out_of_what_waits_for_the_person() {
    play_on_one_terminal(|s| {
        at_gate(s);
        s.set("PEFLEET_FOLLOW", "follow/x");
        says(s, "others", "#12 waits for a review by alice", &[]);
        s.run("add b B");
        s.behave("b", "human");
        s.run("tick");
        s.run("tick");
        assert_eq!(s.status("b"), "park");
        assert_eq!(gates(s)["next_move"]["next"], "others");
        let said = s.run("wait");
        assert!(said.contains(" park b"), "{said}");
        assert!(!said.contains(" gate a"), "{said}");
        let left_out = "1 goal at a gate waits for others or its worker, and is left out";
        assert!(said.contains(left_out), "{said}");
        let state: Value = serde_json::from_str(&s.run("state")).unwrap();
        let goals = state["goals"].as_array().unwrap();
        let a = goals.iter().find(|goal| goal["goal"] == "a").unwrap();
        assert_eq!(a["waits_elsewhere"], "others", "{a}");
        assert!(!a["needs_person"].is_null(), "it stays as it was");
        // The history has seen the follower say it.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let insights = s.run("insights");
        assert!(insights.contains("\nOTHERS  "), "{insights}");
        assert!(
            insights.contains("a at the gate review, others, still there"),
            "{insights}"
        );
    });
}

#[test]
fn a_gate_whose_watcher_asks_for_the_person_is_theirs_whatever_the_follower_says() {
    play_on_one_terminal(|s| {
        s.extension("w/ci", "echo 'the login has expired'; exit 20");
        at_gate_watched_by(s, &["w/ci"]);
        s.set("PEFLEET_FOLLOW", "follow/x");
        says(s, "others", "#12 waits for a review by alice", &[]);
        s.run("tick");
        assert_eq!(gates(s)["next_move"]["next"], "others");
        let list = s.run("list");
        let row = list.lines().nth(1).unwrap();
        assert_eq!(row.split_whitespace().nth(5), Some("you"), "{list}");
        assert!(list.contains("1 goal waits for you"), "{list}");
    });
}

#[test]
fn the_shipped_follower_gets_the_branch_that_the_pull_requests_go_into() {
    play_on_one_terminal(|s| {
        at_gate(s);
        // The shipped follower, which asks the stand-in for GitHub
        s.set("PEFLEET_FOLLOW", "follow/github");
        s.set("PEFLEET_GH", root().join("tests/fake-gh").to_str().unwrap());
        s.git("remote set-url origin https://github.invalid/o/r.git");
        let url = "https://github.invalid/o/r/pull/12";
        write(
            &s.goal_dir("a").join("prs.json"),
            &json!([{"url": url}]).to_string(),
        );
        let pull = json!([{"url": url, "branch": "pefleet/a", "headRefOid": s.tip("pefleet/a").trim(),
            "baseRefName": "develop", "state": "OPEN"}]);
        write(&s.stage.stub.join("gh.json"), &pull.to_string());
        s.run("tick");
        let next = &gates(s)["next_move"];
        assert_eq!(next["next"], "merge", "{next}\n{}", s.log());
        assert_eq!(next["text"], "#12 can be merged");
        assert_eq!(next["url"], url);
        assert!(s.run("list").contains(" the merge "));
    });
}

#[test]
fn a_person_merges_a_pull_request_with_what_the_first_call_has_said() {
    play_on_one_terminal(|s| {
        at_gate(s);
        // The shipped extensions, which ask the stand-in for GitHub
        s.set("PEFLEET_GH", root().join("tests/fake-gh").to_str().unwrap());
        s.git("remote set-url origin https://github.invalid/o/r.git");
        let url = "https://github.invalid/o/r/pull/12";
        write(
            &s.goal_dir("a").join("prs.json"),
            &json!([{"url": url}]).to_string(),
        );
        let commit = s.tip("pefleet/a").trim().to_string();
        let pull = json!([{"url": url, "branch": "pefleet/a", "headRefOid": commit, "baseRefName": "develop",
            "state": "OPEN"}]);
        write(&s.stage.stub.join("gh.json"), &pull.to_string());
        let said = s.run("extension run github/mergeable --goal a");
        let allowed = said
            .lines()
            .find_map(|line| line.trim_start().strip_prefix("may-merge: "))
            .unwrap_or_else(|| panic!("{said}"));
        assert_eq!(allowed, format!("12@{commit}"));
        s.set("PEFLEET_MERGE_ALLOWED", allowed);
        let said = s.refused("extension run github/merge --goal a");
        assert!(said.contains("--for-real"), "{said}");
        let state = || read(&s.stage.stub.join("gh.json"));
        assert!(!state().contains("MERGED"));
        let said = s.run("extension run github/merge --goal a --for-real");
        assert!(said.contains("#12 is merged into develop as 777"), "{said}");
        assert!(state().contains("MERGED"));
    });
}

#[test]
fn what_the_worker_could_repair_is_the_move_of_the_person_once_the_worker_is_gone() {
    play_on_one_terminal(|s| {
        s.extension("w/quiet", "exit 0");
        at_gate_watched_by(s, &["w/quiet"]);
        s.set("PEFLEET_FOLLOW", "follow/x");
        says(s, "worker", "#12 conflicts with its base", &["conflict:12"]);
        s.run("tick");
        assert_eq!(gates(s)["next_move"]["next"], "worker");
        s.worker_exits("a");
        s.run("tick");
        let next = &gates(s)["next_move"];
        assert_eq!(next["next"], "you", "{next}");
        let text = "#12 conflicts with its base, and there is no worker to repair it";
        assert_eq!(next["text"], text);
    });
}

/// A goal at a gate whose only pull request was merged on GitHub, as the shipped follower sees it
fn merged_on_github(s: &mut Scene) {
    at_gate(s);
    s.set("PEFLEET_FOLLOW", "follow/github");
    s.set("PEFLEET_GH", root().join("tests/fake-gh").to_str().unwrap());
    s.git("remote set-url origin https://github.invalid/o/r.git");
    let url = "https://github.invalid/o/r/pull/12";
    write(
        &s.goal_dir("a").join("prs.json"),
        &json!([{"url": url}]).to_string(),
    );
    let pull = json!([{"url": url, "branch": "pefleet/a", "headRefOid": s.tip("pefleet/a").trim(),
        "baseRefName": "develop", "state": "MERGED", "mergedAt": "2026-12-15T09:00:00Z"}]);
    write(&s.stage.stub.join("gh.json"), &pull.to_string());
}

#[test]
fn a_gate_opens_by_itself_once_everything_is_merged() {
    play_on_one_terminal(|s| {
        merged_on_github(s);
        s.set("PEFLEET_TIDY", "0");
        let commit = s.tip("pefleet/a").trim().to_string();
        // Without the setting, the person is asked to approve it.
        s.run("tick");
        assert_eq!(s.status("a"), "gate");
        let list = s.run("list");
        assert!(list.contains("#12 is merged, for "), "{list}");
        assert!(list.contains("; approve it: "), "{list}");
        assert!(!list.contains("does not open by itself"), "{list}");

        s.run("wait --json");
        s.set("PEFLEET_FOLLOW_APPROVES", "1");
        s.run("tick");
        assert_eq!(s.status("a"), "done", "{}", s.log());
        let opened: Value = serde_json::from_str(&s.run("opened --json")).unwrap();
        assert_eq!(opened["source"], "follow/github", "{opened}");
        assert_eq!(opened["commit"], commit);
        assert_eq!(opened["said"], "follow/github: #12 is merged");
        assert_eq!(s.notices(), 1, "only the gate");
        let told = s.run("wait --json");
        assert!(told.contains("\"opened\""), "{told}");
        let list = s.run("list");
        let note = "review opened without a person (follow/github)";
        assert!(list.contains(note), "{list}");
    });
}

#[test]
fn a_gate_does_not_open_by_itself_for_a_person_who_wants_to_decide_or_for_a_new_commit() {
    play_on_one_terminal(|s| {
        merged_on_github(s);
        s.set("PEFLEET_FOLLOW_APPROVES", "1");
        s.run("ask-person a");
        s.run("tick");
        assert_eq!(s.status("a"), "gate");
        let list = s.run("list");
        let why = "(does not open by itself: a person wants to decide)";
        assert!(list.contains(why), "{list}");

        // A follower that was asked before somebody has committed
        s.edit("a", "ask_person", Value::Null);
        s.set("PEFLEET_FOLLOW", "follow/x");
        let answer = json!({"goals": [{"goal": "a", "next": "over", "text": "#12 is merged", "url": null,
            "news": ["over:12"], "commit": s.tip("pefleet/a").trim()}]});
        write(&s.home().join("says"), &answer.to_string());
        let worktree = s.worktree("a");
        s.git(&format!(
            "-C {} commit -q --allow-empty -m more",
            worktree.display()
        ));
        s.run("tick");
        assert_eq!(s.status("a"), "gate");
        let list = s.run("list");
        let why = "its branch is not at the commit that was merged";
        assert!(list.contains(why), "{list}");
    });
}

#[test]
fn after_a_squash_the_worktree_and_the_place_go_and_the_branch_stays() {
    play_on_one_terminal(|s| {
        merged_on_github(s);
        s.set("PEFLEET_FOLLOW_APPROVES", "1");
        s.set("PEFLEET_TIDY", "0");
        s.run("tick");
        assert_eq!(s.status("a"), "done", "{}", s.log());
        // Its tokens are counted in the next round.
        s.run("tick");
        s.set("PEFLEET_TIDY", "1");
        let list = s.run("list");
        let note = "merged into develop, cleaned up in the next round";
        assert!(list.contains(note), "{list}");

        let worktree = s.worktree("a");
        write(&worktree.join("mine.txt"), "not committed");
        s.run("tick");
        assert!(worktree.exists(), "it has a file that nobody has committed");
        assert_eq!(s.closed(), 0);

        std::fs::remove_file(worktree.join("mine.txt")).unwrap();
        s.run("tidy");
        assert!(s.has_left("a"), "{}", s.log());
        assert!(!worktree.exists());
        assert_eq!(s.closed(), 1);
        assert!(s.has_branch("pefleet/a"));
        let why = "it was merged into develop, but git cannot prove that. To delete it: git branch -D pefleet/a";
        assert!(s.log().contains(why), "{}", s.log());
    });
}

#[test]
fn a_rejection_after_the_merge_is_not_overruled_by_it() {
    for (back, text) in [("reject", " why"), ("reset", "")] {
        play_on_one_terminal(|s| {
            merged_on_github(s);
            s.set("PEFLEET_FOLLOW_APPROVES", "1");
            // The worker was asked for another commit at the gate, so the goal has not arrived with the one that was merged.
            let worktree = s.worktree("a");
            s.git(&format!(
                "-C {} commit -q --allow-empty -m more",
                worktree.display()
            ));
            let pulls = s.stage.stub.join("gh.json");
            let mut pull: Value =
                serde_json::from_str(&std::fs::read_to_string(&pulls).unwrap()).unwrap();
            pull[0]["headRefOid"] = s.tip("pefleet/a").trim().into();
            write(&pulls, &pull.to_string());
            // A question, which needs no commit. The answer is only on the screen.
            s.run(&format!("{back} a{text}"));
            s.run("tick");
            s.finish("a");
            s.run("tick");
            s.run("tick");
            assert_eq!(s.status("a"), "gate", "{}", s.log());
            let list = s.run("list");
            let why = "the work has not changed since it was rejected or reset";
            assert!(list.contains(why), "{list}");
            assert!(worktree.exists());
        });
    }
}

#[test]
fn the_follower_hears_of_the_pull_request_that_a_person_has_named() {
    play_on_one_terminal(|s| {
        at_gate(s);
        s.set("PEFLEET_FOLLOW", "follow/x");
        let pr = "https://h.invalid/o/r/pull/12";
        s.edit("a", "pull_request", json!(pr));
        s.run("tick");
        let asked = read(&s.home().join("asked"));
        let asked: Value = serde_json::from_str(asked.lines().last().unwrap()).unwrap();
        assert_eq!(asked["goals"][0]["pull_request"], pr, "{asked}");
    });
}

mod wake {
    use super::*;
    use crate::scene::play_with_fake_clock;

    fn events(s: &Scene) -> Vec<Value> {
        s.run("wait --json --timeout-min 0")
            .lines()
            .filter(|line| line.starts_with('{'))
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            // The simulated clock also advances the independent daemon absence timer.
            .filter(|e| e["event"] != "timeout" && e["event"] != "no_daemon")
            .collect()
    }

    fn deferred(s: &mut Scene) {
        at_gate(s);
        s.set("PEFLEET_WATCH_SECS", "30");
        s.set("PEFLEET_FOLLOW", "follow/x");
        says(s, "others", "waiting for review", &[]);
        s.run("tick");
        assert!(events(s).is_empty());
    }

    #[test]
    fn a_reader_can_wake_before_the_daemon() {
        play_with_fake_clock(|s| {
            deferred(s);
            s.sleep(3000);
            assert_eq!(events(s), Vec::<Value>::new());
            assert!(s.run("list").contains(" others "));
            assert!(!s.run("list").contains("as of"));
            let state: Value = serde_json::from_str(&s.run("state")).unwrap();
            assert_eq!(state["goals"][0]["waits_elsewhere"], "others");
            s.run("tick");
            assert!(events(s).is_empty());
        });
    }

    #[test]
    fn elapsed_wall_time_without_sleep_still_expires() {
        play_with_fake_clock(|s| {
            deferred(s);
            s.ahead(70);
            let heard = events(s);
            assert_eq!(heard.len(), 1, "{heard:?}");
            assert_eq!(heard[0]["event"], "wait_changed");
            assert!(
                heard[0]["text"].as_str().unwrap().contains("expired"),
                "{heard:?}"
            );
            assert!(events(s).is_empty());
        });
    }

    #[test]
    fn repeated_worker_answers_do_not_charge_sleep_to_the_errand() {
        play_with_fake_clock(|s| {
            s.extension("w/quiet", "exit 0");
            at_gate_watched_by(s, &["w/quiet"]);
            s.set("PEFLEET_FOLLOW", "follow/x");
            s.set("PEFLEET_WATCH_SECS", "30");
            says(s, "worker", "conflict", &[]);
            s.run("tick");
            assert!(events(s).is_empty());
            // A watcher waiting for a resource can stop waiting without sending an errand.
            let since = s.goal("a")["next_move"]["since"].as_i64().unwrap();
            s.edit("a", "errand_wait", json!(true));
            s.edit("a", "watched_at", json!(since + 1));
            s.sleep(3000);
            s.run("tick");
            assert!(s.goal("a")["errand_wait"].is_null());
            assert!(events(s).is_empty());
            assert!(s.run("list").contains("its worker"));
        });
    }

    #[test]
    fn one_missing_row_does_not_hold_back_an_explicit_null() {
        play_with_fake_clock(|s| {
            at_gate(s);
            s.run("add b B --steps-file steps.json");
            s.behave("b", "commit:other.txt");
            s.run("tick");
            s.run("tick");
            assert_eq!(s.status("b"), "gate");
            s.set("PEFLEET_FOLLOW", "follow/x");
            s.set("PEFLEET_WATCH_SECS", "30");
            let row = |id: &str, next: Option<&str>| json!({"goal":id, "next":next, "text":"review", "news":[]});
            let answer = |rows: Vec<Value>| {
                write(&s.home().join("says"), &json!({"goals":rows}).to_string())
            };
            answer(vec![row("a", Some("others")), row("b", Some("others"))]);
            s.run("tick");
            assert!(events(s).is_empty());
            s.sleep(40);
            answer(vec![row("b", None)]);
            s.run("tick");
            let heard = events(s);
            assert_eq!(heard.len(), 1, "{heard:?}");
            assert_eq!(heard[0]["goal"], "b");
            assert_eq!(heard[0]["text"], "check the gate again");
            answer(vec![row("a", Some("others"))]);
            s.run("tick");
            let asked = read(&s.home().join("asked"));
            let last: Value = serde_json::from_str(asked.lines().last().unwrap()).unwrap();
            assert_eq!(last["goals"].as_array().unwrap().len(), 1);
            assert_eq!(last["goals"][0]["goal"], "a");
            assert!(events(s).is_empty());
        });
    }

    fn missing(s: &mut Scene) {
        deferred(s);
        s.sleep(40);
        write(&s.home().join("says"), r#"{"goals":[]}"#);
        s.run("tick");
        assert_eq!(gates(s)["next_move"]["next"], "others");
        assert!(events(s).is_empty());
    }

    #[test]
    fn one_miss_then_the_same_answer_is_silent() {
        play_with_fake_clock(|s| {
            missing(s);
            says(s, "others", "waiting for review", &[]);
            s.run("tick");
            assert_eq!(read(&s.home().join("asked")).lines().count(), 3);
            assert!(events(s).is_empty());
        });
    }

    #[test]
    fn retry_can_bring_real_news() {
        play_with_fake_clock(|s| {
            deferred(s);
            s.sleep(40);
            std::fs::remove_file(s.home().join("says")).unwrap();
            s.run("tick");
            assert!(events(s).is_empty());
            says(s, "you", "changes requested", &["review"]);
            s.run("tick");
            let heard = events(s);
            assert_eq!(heard.len(), 1, "{heard:?}");
            assert_eq!(heard[0]["event"], "next");
            assert!(events(s).is_empty());
        });
    }

    #[test]
    fn a_second_miss_explains_the_gate_once() {
        play_with_fake_clock(|s| {
            missing(s);
            s.run("tick");
            let heard = events(s);
            assert_eq!(heard.len(), 1, "{heard:?}");
            assert_eq!(heard[0]["event"], "wait_changed");
            assert_eq!(heard[0]["goal"], "a");
            let text = heard[0]["text"].as_str().unwrap();
            assert!(
                text.contains("after retrying") && text.contains("pefleet list"),
                "{text}"
            );
            s.run("tick");
            assert_eq!(read(&s.home().join("asked")).lines().count(), 3);
            s.sleep(100);
            s.run("tick");
            assert!(events(s).is_empty());
        });
    }
}
