//! The full run can fail before the worker declares completion.
use super::*;

fn finish(s: &Scene) {
    s.finish("a");
    s.run("tick");
}

fn commit(s: &Scene, entry: &str) {
    write(&s.dir().join("../repo.worktrees/a/events"), entry);
    s.git("-C ../repo.worktrees/a add events");
    s.git("-C ../repo.worktrees/a commit -qm events");
}

fn tested(s: &Scene) {
    write(&s.goal_dir("a").join("tested"), &s.tip("pefleet/a"));
    write(&s.goal_dir("a").join("suite.md"), "checked event names");
}

fn start(s: &mut Scene, pipeline: &str) {
    s.repository();
    s.extension("review/ran", "exit 0");
    if pipeline == "local" || pipeline == "unsupported" {
        let mut steps = json!([
            {"name":"build","prompt_file":"impl.md","checks":["suite/ran"]},
            {"name":"review","type":"gate"},
            {"name":"integrate","prompt_file":"land.md","resources":["land"],
             "checks":["trunk/merged","suite/ran","trunk/land"]}
        ]);
        if pipeline == "local" {
            steps[2]["repair_to"] = json!({"step":"build","evidence":"tested"});
        }
        s.steps(&steps);
        s.run("add a A --steps-file steps.json");
    } else {
        s.run(&format!("add a A --pipeline {pipeline}"));
    }
    s.behave("a", "working");
    s.run("tick");
    if pipeline == "full-trunk" {
        write(&s.goal_dir("a").join("design.md"), "Only event names");
        finish(s);
        s.run("card --goal a --nothing-open");
        finish(s);
    }
    commit(s, "opened extra prose\n");
    if pipeline.ends_with("-trunk") {
        finish(s);
        if pipeline == "full-trunk" {
            finish(s);
        }
    }
    tested(s);
    finish(s);
    assert_eq!(s.status("a"), "gate");
    s.run("approve a");
    s.run("tick");
    s.stage
        .processes(s.goal("a")["pane"].as_str().unwrap(), None);
}

fn report(s: &Scene) -> String {
    let approved = s.tip("pefleet/a");
    let valid = |rev: &str| {
        s.git(&format!("show {}:events", rev.trim()))
            .lines()
            .all(|line| line.split_whitespace().count() == 1)
    };
    assert!(!valid(&approved));
    write(&s.dir().join("unrelated"), "another goal");
    s.git("add unrelated");
    s.git("commit -qm unrelated");
    s.git("-C ../repo.worktrees/a merge --no-edit main");
    assert!(!valid("pefleet/a"));
    let dir = s.goal_dir("a");
    write(&dir.join("tested"), "");
    write(&dir.join("suite.md"), "event format failed");
    let token = s.token("a").trim().to_owned();
    write(
        &dir.join("repair.json"),
        &json!({
            "version":1,"goal":"a","step":s.step("a").split_whitespace().last().unwrap(),
            "token":token,"approved":approved.trim(),"head":s.tip("pefleet/a").trim(),
            "target":s.tip("main").trim(),"kind":"approved-change","check":"event format",
            "expected":"one identifier","actual":"opened extra prose",
            "reproduction":"events line 1 has three words before and after merge"
        })
        .to_string(),
    );
    format!("PEFLEET_REPAIR: a {token}")
}

fn send(s: &Scene, line: &str) {
    s.replies("a", line, "idle 105");
    s.run("tick");
}

#[test]
fn repair_before_done_repeats_the_pipeline_and_requires_new_approval() {
    for pipeline in ["quick-trunk", "full-trunk", "local"] {
        play_on_one_terminal(|s| {
            start(s, pipeline);
            let request = s.last_request("a");
            let mark = report(s);
            let before = s.tip("main");
            let merged = s.tip("pefleet/a");
            let tree = s.goal("a")["worktree"].clone();
            send(s, &mark);
            let dest = if pipeline == "local" { "build" } else { "impl" };
            assert!(s.step("a").ends_with(dest), "{}", s.log());
            assert!(request.contains("PEFLEET_REPAIR"));
            assert_eq!(s.goal("a")["worktree"], tree);
            assert_eq!(s.tip("pefleet/a"), merged);
            assert!(s.last_request("a").contains("opened extra prose"));
            assert!(s.last_request("a").contains("one identifier"));
            assert!(!s.log().contains("CHECK a: trunk/land"));
            send(s, &mark);
            assert_eq!(s.goal("a")["feedback"].as_array().unwrap().len(), 1);
            assert_eq!(s.notices_about("for repair"), 1);
            commit(s, "opened\n");
            if pipeline != "local" {
                finish(s);
                if pipeline == "full-trunk" {
                    assert!(s.step("a").ends_with("verify"));
                    finish(s);
                }
                assert!(s.step("a").ends_with("suite"));
            }
            tested(s);
            finish(s);
            s.run("tick");
            assert_eq!(s.status("a"), "gate");
            assert_eq!(s.tip("main"), before);
            let revised = s.tip("pefleet/a");
            s.run("approve a");
            s.run("tick");
            finish(s);
            assert!(s.log().contains("DONE a"), "{}", s.log());
            assert_eq!(s.tip("main"), revised);
        });
    }
}

#[test]
fn repair_releases_both_resources_and_rejects_no_progress() {
    play_on_one_terminal(|s| {
        start(s, "quick-trunk");
        let mark = report(s);
        s.steps(&json!([{"name":"other","prompt":"wait","resources":["suite","land"]}]));
        s.run("add b B --steps-file steps.json");
        s.behave("b", "working");
        s.run("tick");
        assert_eq!(s.status("b"), "pending");
        send(s, &mark);
        assert_eq!(s.status("b"), "running", "{}", s.log());
        s.git("-C ../repo.worktrees/a commit --allow-empty -qm unchanged");
        finish(s);
        assert_eq!(s.status("a"), "park");
        assert!(
            s.goal("a")["park_reason"]
                .as_str()
                .unwrap()
                .contains("unchanged")
        );
    });
}

#[test]
fn repair_needs_an_explicit_route_and_current_evidence() {
    for case in [
        "unsupported",
        "stale",
        "moved",
        "busy",
        "missing",
        "wrong-step",
        "tested",
        "dirty",
        "human",
        "conflict",
        "quoted",
    ] {
        play_on_one_terminal(|s| {
            start(
                s,
                if case == "unsupported" {
                    case
                } else {
                    "quick-trunk"
                },
            );
            let mut mark = report(s);
            let token = s.token("a").trim().to_owned();
            match case {
                "moved" => {
                    s.git("commit --allow-empty -qm moved");
                }
                "busy" => s
                    .stage
                    .processes(s.goal("a")["pane"].as_str().unwrap(), Some("S")),
                "missing" => mark = format!("PEFLEET_NEED_HUMAN: {token} required tool missing"),
                "wrong-step" => {
                    let path = s.goal_dir("a").join("repair.json");
                    write(&path, &read(&path).replace("\"land\"", "\"other\""));
                }
                "stale" => {
                    let path = s.goal_dir("a").join("repair.json");
                    write(&path, &read(&path).replace(&token, "obsolete"));
                }
                "tested" => tested(s),
                "dirty" => write(&s.dir().join("../repo.worktrees/a/new"), "dirty"),
                "human" => mark = format!("PEFLEET_NEED_HUMAN: {token} event format failed"),
                "conflict" => mark.push_str(&format!("\nPEFLEET_DONE: a {token}")),
                "quoted" => mark = format!("diagnostic: {mark}"),
                _ => {}
            }
            let before = s.tip("main");
            send(s, &mark);
            assert_eq!(
                s.status("a"),
                if case == "quoted" { "running" } else { "park" },
                "{case}: {}",
                s.log()
            );
            assert_eq!(s.tip("main"), before);
            assert!(s.goal("a")["feedback"].is_null());
        });
    }
}

#[test]
fn repair_rejects_old_proof_and_never_loops_after_fresh_approval() {
    play_on_one_terminal(|s| {
        start(s, "quick-trunk");
        let mark = report(s);
        send(s, &mark);
        assert!(s.step("a").ends_with("impl"));
        commit(s, "closed extra prose\n");
        finish(s);
        tested(s);
        s.git("-C ../repo.worktrees/a commit --allow-empty -qm revised");
        finish(s);
        assert!(s.step("a").ends_with("suite"));
        assert!(s.last_request("a").contains("no record"));
        tested(s);
        finish(s);
        s.run("approve a");
        s.run("tick");
        assert!(!s.last_request("a").contains("PEFLEET_REPAIR"));
        let path = s.goal_dir("a").join("repair.json");
        let mut second: Value = serde_json::from_str(&read(&path)).unwrap();
        second["approved"] = json!(s.tip("pefleet/a").trim());
        second["head"] = second["approved"].clone();
        second["token"] = json!(s.token("a").trim());
        second["actual"] = json!("closed extra prose");
        write(&path, &second.to_string());
        write(&s.goal_dir("a").join("tested"), "");
        send(s, &format!("PEFLEET_REPAIR: a {}", s.token("a").trim()));
        assert_eq!(s.status("a"), "park");
        assert!(
            s.goal("a")["park_reason"]
                .as_str()
                .unwrap()
                .contains("already attempted")
        );
        assert_eq!(s.goal("a")["feedback"].as_array().unwrap().len(), 1);
    });
}

#[test]
fn repair_in_an_overlay_is_explicit() {
    play_on_one_terminal(|s| {
        s.repository();
        let path = s.home().join("pipelines/local.json");
        write(&path, r#"{"base":"quick-trunk"}"#);
        s.run("add a A --pipeline local");
        assert!(s.goal("a")["steps"][3]["repair_to"].is_null());
        write(
            &path,
            r#"{"base":"quick-trunk","change":{"land":{"repair_to":{"step":"impl","evidence":"tested"}}}}"#,
        );
        s.run("add b B --pipeline local");
        assert_eq!(s.goal("b")["steps"][3]["repair_to"]["step"], "impl");
    });
}

#[test]
fn repair_requires_a_known_idle_process_group() {
    play_on_one_terminal(|s| {
        start(s, "quick-trunk");
        let mark = report(s);
        std::fs::remove_file(s.stage.stub.join("ps")).unwrap();
        send(s, &mark);
        assert_eq!(s.status("a"), "park");
    });
}

#[test]
fn repair_cannot_follow_a_completion_check_fix() {
    play_on_one_terminal(|s| {
        start(s, "quick-trunk");
        let _ = report(s);
        finish(s);
        assert!(s.last_request("a").contains("no record"));
        let token = s.token("a").trim().to_owned();
        let path = s.goal_dir("a").join("repair.json");
        let mut late: Value = serde_json::from_str(&read(&path)).unwrap();
        late["token"] = json!(token);
        write(&path, &late.to_string());
        send(s, &format!("PEFLEET_REPAIR: a {token}"));
        assert_eq!(s.status("a"), "park");
    });
}

#[test]
fn repair_requires_an_object_with_named_evidence() {
    play_on_one_terminal(|s| {
        start(s, "quick-trunk");
        let mark = report(s);
        let path = s.goal_dir("a").join("repair.json");
        let data: Value = serde_json::from_str(&read(&path)).unwrap();
        let array: Vec<_> = data.as_object().unwrap().values().collect();
        write(&path, &json!(array).to_string());
        send(s, &mark);
        assert_eq!(s.status("a"), "park");
    });
}

#[test]
fn repair_refuses_a_watcher_that_can_replace_the_checked_commit() {
    play_on_one_terminal(|s| {
        s.repository();
        s.steps(&json!([
            {"name":"impl","prompt":"work","checks":["suite/ran"]},
            {"name":"review","type":"gate","watch":["ci"]},
            {"name":"land","prompt":"land","checks":["trunk/land"],
             "repair_to":{"step":"impl","evidence":"tested"}}
        ]));
        assert!(
            s.refused("add a A --steps-file steps.json")
                .contains("repair_to")
        );
    });
}

#[test]
fn repair_refuses_evidence_replaced_during_verification() {
    play_on_one_terminal(|s| {
        start(s, "quick-trunk");
        let mark = report(s);
        let file = s.goal_dir("a").join("tested");
        s.before_git(
            "merge-base --is-ancestor",
            1,
            &format!("echo stale > '{}'", file.display()),
        );
        send(s, &mark);
        assert_eq!(read(&file).trim(), "stale");
        assert_eq!(s.status("a"), "park");
    });
}

#[test]
fn repair_requires_a_blocking_pre_review_check() {
    play_on_one_terminal(|s| {
        s.repository();
        for checks in [json!([]), json!([{"run":"suite/ran","on_fail":"warn"}])] {
            s.steps(&json!([
                {"name":"impl","prompt":"work","checks":checks},
                {"name":"review","type":"gate"},
                {"name":"land","prompt":"land","checks":["trunk/land"],
                 "repair_to":{"step":"impl","evidence":"tested"}}
            ]));
            assert!(
                s.refused("add a A --steps-file steps.json")
                    .contains("repair_to")
            );
        }
    });
}

#[test]
fn repair_does_not_authorize_a_later_edit() {
    play_on_one_terminal(|s| {
        start(s, "quick-trunk");
        let mark = report(s);
        send(s, &mark);
        assert!(s.step("a").ends_with("impl"));
        commit(s, "opened\n");
        finish(s);
        tested(s);
        finish(s);
        let before = s.tip("main");
        let revised = s.tip("pefleet/a");
        s.run("approve a");
        s.run("tick");
        assert_eq!(s.goal("a")["reached"]["land"]["commit"], revised.trim());
        commit(s, "closed\n");
        tested(s);
        finish(s);
        assert_eq!(s.status("a"), "park");
        assert_eq!(s.goal("a")["look"]["check"], "trunk/land");
        assert_eq!(s.tip("main"), before);
    });
}
