use super::super::{answer_in_the_file, caption, the_card};
use super::*;

const MIGRATE: &str = "card --external migrate";

fn source(s: &Scene, options: bool) -> PathBuf {
    s.run("card --external migrate setup reader");
    let mut draft = caption();
    if options {
        draft["options"] = json!(["North", "South"]);
        draft["pick"] = json!(1);
    }
    write(&s.dir().join("draft"), &draft.to_string());
    s.run("card caption draft");
    the_card(s).0
}

fn preview(s: &Scene) -> Value {
    serde_json::from_str(&s.run("card --external migrate dry-run")).unwrap()
}

fn plan(s: &Scene, body: Value) -> String {
    let row = &preview(s)["items"][0];
    write(
        &s.dir().join("plan"),
        &json!({"audience":"reader","rows":[{"source":row["source"],"card":body}]}).to_string(),
    );
    let checked: Value =
        serde_json::from_str(&s.run("card --external migrate preflight plan")).unwrap();
    checked["digest"].as_str().unwrap().into()
}

#[test]
fn interrupted_transfer_has_no_second_writer() {
    play_on_one_terminal(|s| {
        let dir = fake(s);
        let path = source(s, true);
        let bytes = read(&path);
        let digest = plan(s, examples()["question"]["card"].clone());
        assert_eq!(read(&path), bytes);
        assert!(!dir.join("register.in").exists());
        s.run(&format!("{MIGRATE} freeze plan {digest}"));
        s.run(&format!("{MIGRATE} rollback {digest}"));
        assert_eq!(read(&path), bytes);
        s.run(&format!("{MIGRATE} freeze plan {digest}"));
        let receipt = read(&dir.join("register.out"));
        write(&dir.join("register.out"), "");
        s.refused(&format!("{MIGRATE} resume plan {digest}"));
        s.refused(&format!("{MIGRATE} rollback {digest}"));
        s.refused("card caption draft");
        assert_eq!(read(&path), bytes);
        write(&dir.join("register.out"), &receipt);
        s.run(&format!("{MIGRATE} resume plan {digest}"));
        s.refused(&format!("{MIGRATE} check {digest}"));
        assert!(path.exists());
        for _ in 0..2 {
            s.run(&format!("{MIGRATE} confirm {digest} reader"));
            let result: Value =
                serde_json::from_str(&s.run(&format!("{MIGRATE} check {digest}"))).unwrap();
            assert_eq!(result["deleted"], 1);
            assert_eq!(result["replacements"], 1);
            assert!(!path.exists());
        }
        s.refused("card caption draft");
        assert!(s.run("inbox --here").contains("pehq"));
        let (view, _process) = s.view("inbox");
        view.wait_for("trusted human launcher");
        write(&path, &bytes);
        s.refused(&format!("{MIGRATE} check {digest}"));
    });
}

#[test]
fn answer_survives_source_removal_and_stale_plans_fail() {
    play_on_one_terminal(|s| {
        let dir = fake(s);
        let path = source(s, false);
        let stale = plan(s, examples()["question"]["card"].clone());
        answer_in_the_file(s);
        s.refused(&format!("{MIGRATE} freeze plan {stale}"));
        let key = preview(s)["items"][0]["source"]
            .as_str()
            .unwrap()
            .to_owned();
        let digest = plan(s, Value::Null);
        s.run(&format!("{MIGRATE} freeze plan {digest}"));
        s.run(&format!("{MIGRATE} resume plan {digest}"));
        s.run(&format!("{MIGRATE} confirm {digest} reader"));
        assert!(!path.exists());
        assert!(!dir.join("register.in").exists());
        let take = format!("{MIGRATE} take {key}");
        assert!(s.run(&take).contains("Why?"));
        s.refused(&take);
        assert!(!read(&dir.join("ledger.json")).contains("private-reference"));
    });
}

#[test]
#[ignore = "set PEHQ_TEST_BIN to the disposable Rust peer"]
fn rust_migration() {
    play_on_one_terminal(|s| {
        let dir = setup(s);
        let bin = PathBuf::from(std::env::var_os("PEHQ_TEST_BIN").unwrap());
        write(&dir.join("store"), "");
        launcher(
            &dir,
            &bin,
            "register",
            json!({"principal":"editor","producer":"studio","grants":["cards:write"],"audience":["reader"]}),
        );
        launcher(
            &dir,
            &bin,
            "subscribe",
            json!({"principal":"editor","producer":"studio","grants":["answers:read"]}),
        );
        launcher(
            &dir,
            &bin,
            "human",
            json!({"principal":"reader","role":"human","producer":"studio","grants":["answers:write"]}),
        );
        launcher(
            &dir,
            &bin,
            "other",
            json!({"principal":"other","role":"human","producer":"studio","grants":["answers:write"]}),
        );
        s.run("card --external init studio");
        let path = source(s, false);
        let digest = plan(s, examples()["question"]["card"].clone());
        s.run(&format!("{MIGRATE} freeze plan {digest}"));
        s.run(&format!("{MIGRATE} resume plan {digest}"));
        let reply = json!({"text":"North Trail"});
        assert_eq!(
            answer(&dir, "other", "label", 1, reply.clone())["code"],
            "forbidden"
        );
        launcher(
            &dir,
            &bin,
            "inbox",
            json!({"principal":"reader","role":"human","producer":"studio","grants":["cards:read","answers:write"]}),
        );
        write(&dir.join("keys"), "1\nNorth Trail\nsend\nq\n");
        let shown = std::process::Command::new(dir.join("inbox"))
            .current_dir(&dir)
            .stdin(fs::File::open(dir.join("keys")).unwrap())
            .output()
            .unwrap();
        let body = String::from_utf8(shown.stdout).unwrap();
        assert!(
            shown.status.success() && body.contains("sample map") && body.contains("Saved."),
            "{body}"
        );
        s.run(&format!("{MIGRATE} confirm {digest} reader"));
        assert!(!path.exists());
        fs::rename(dir.join("store"), dir.join("away")).unwrap();
        s.refused(SYNC);
        s.refused("card caption draft");
        fs::rename(dir.join("away"), dir.join("store")).unwrap();
        s.run(SYNC);
        assert!(s.run(TAKE).contains("North Trail"));
        s.run(SYNC);
        s.refused(TAKE);
        s.run(&format!("{MIGRATE} check {digest}"));
    });
}

#[test]
#[ignore = "set PEHQ_TEST_BIN to the disposable Rust peer"]
fn rust_migrated_review_has_one_queue_result() {
    play_on_one_terminal(|s| {
        super::super::goal_at_gate(s);
        let dir = setup(s);
        producer::install(&dir);
        let bin = PathBuf::from(std::env::var_os("PEHQ_TEST_BIN").unwrap());
        write(&dir.join("store"), "");
        launcher(
            &dir,
            &bin,
            "register",
            json!({"principal":"editor","producer":"studio","grants":["cards:write"],"audience":["reader"]}),
        );
        launcher(
            &dir,
            &bin,
            "subscribe",
            json!({"principal":"editor","producer":"studio","grants":["answers:read"]}),
        );
        launcher(
            &dir,
            &bin,
            "human",
            json!({"principal":"reader","role":"human","producer":"studio","grants":["answers:write"]}),
        );
        let goal = json!({"incarnation":format!("g{}",s.goal("search")["wait_id"].as_str().unwrap()),"name":"Sample"});
        let mut facts = producer::proposal(goal.clone());
        let authority = json!({"principal":"reader","role":"human","channel":"inbox","producer":"studio","grants":["timeline:write","timeline:read"],"goalId":goal["incarnation"],"goal":goal,"audiences":["editors"],"complete":true});
        launcher(&dir, &bin, "append", authority.clone());
        launcher(&dir, &bin, "history", authority);
        s.run("card --external init studio --timeline reader editors");
        s.run("card --external migrate setup reader");
        let tip = s.tip("pefleet/search").trim().to_owned();
        write(&s.dir().join("draft"), &super::super::cover().to_string());
        s.run(&format!("card --goal search --commit {tip} draft"));
        facts["rows"][0]["at"] = the_card(s).1["asked_at"].clone();
        producer::source(&dir, &facts);
        let digest = plan(s, examples()["review"]["card"].clone());
        s.run(&format!("{MIGRATE} freeze plan {digest}"));
        s.run(&format!("{MIGRATE} resume plan {digest}"));
        s.run("card --external timeline sync");
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert_eq!(
            answer(&dir, "human", "proof", 1, json!({"decision":"approve"}))["saved"],
            true
        );
        s.run(&format!("{MIGRATE} confirm {digest} reader"));
        s.run(SYNC);
        let event: Value = serde_json::from_str(&s.run("card --external take proof 1")).unwrap();
        facts["rows"].as_array_mut().unwrap().push(json!({"id":"reply","seq":2,"revision":1,"at":at,
            "fact":{"kind":"answer","channel":"inbox","recipient":"reader","choice":"approve","reference":event["eventId"]}}));
        producer::source(&dir, &facts);
        s.run("card --external timeline sync");
        let input = s.dir().join("chat");
        let cmd = "card --external reconcile proof 1 chat";
        write(&input, r#"{"scope":"approve"}"#);
        let first: Value = serde_json::from_str(&s.run(cmd)).unwrap();
        write(
            &input,
            &json!({"scope":"approve","snapshot":first["snapshot"]}).to_string(),
        );
        let reserved: Value = serde_json::from_str(&s.run(cmd)).unwrap();
        let reference = format!("pehq-{}", reserved["reservation"].as_str().unwrap());
        s.refused(&format!("reject --from-answer {reference} search wrong"));
        assert!(
            !s.run("wait --json --timeout-min 0")
                .contains("decision_applied")
        );
        let action = format!("approve --from-answer {reference} search");
        s.run(&action);
        s.refused(&action);
        let news = s.run("wait --json --timeout-min 0");
        assert_eq!(news.matches("decision_applied").count(), 1);
        assert!(news.contains("operator"));
        assert!(s.run(INBOX).contains("applied"));
        s.refused("card --external timeline sync");
        facts["rows"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"result","seq":3,"revision":1,
            "fact":{"kind":"execution","answer":"reply","check":"Inspect the sample"}}));
        producer::source(&dir, &facts);
        s.run("card --external timeline sync");
        s.run("card --external timeline sync");
        let history = invoke(&dir, "history", json!({"v":2,"type":"history"}));
        assert_eq!(history["history"].as_array().unwrap().len(), 3);
        assert_eq!(history["history"][2]["data"]["kind"], "execution");
    });
}

#[test]
fn mixed_wait_and_corrections_recover_after_unlink() {
    play_on_one_terminal(|s| {
        let dir = fake(s);
        let old = source(s, false);
        let mut saved = the_card(s).1;
        saved["answers"] = json!([
            {"answer":"text","text":"East","at":10,"via":"inbox","taken_at":11},
            {"answer":"text","text":"West","at":12,"via":"chat"}
        ]);
        write(&old, &saved.to_string());
        s.run("add a A --purpose 'The proof requires matte stock.'");
        s.run("add stock Inventory");
        s.edit("a", "status", json!("park"));
        s.edit("a", "parked_at", json!(5));
        s.edit("a", "park_reason", json!("waiting"));
        let mut paper = super::super::paper();
        paper.as_object_mut().unwrap().remove("purpose");
        write(&s.dir().join("paper"), &paper.to_string());
        s.run("card --goal a paper");
        let items = preview(s);
        let rows = items["items"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        let key = |route: &str| {
            rows.iter().find(|r| r["route"] == route).unwrap()["source"]
                .as_str()
                .unwrap()
        };
        let answered = key("answered");
        let wait = key("wait");
        let plan = json!({"audience":"reader","rows":[{"source":answered,"card":null},{"source":wait,"card":examples()["wait"]["card"]}]});
        write(&s.dir().join("plan"), &plan.to_string());
        let checked: Value =
            serde_json::from_str(&s.run("card --external migrate preflight plan")).unwrap();
        let digest = checked["digest"].as_str().unwrap();
        write(
            &dir.join("register.out"),
            &read(&dir.join("register.out")).replace("label", "paper"),
        );
        s.run(&format!("{MIGRATE} freeze plan {digest}"));
        s.run(&format!("{MIGRATE} resume plan {digest}"));
        s.refused(&format!("{MIGRATE} confirm {digest} wrong"));
        s.run(&format!("{MIGRATE} prepare-removal {digest} reader"));
        fs::remove_file(old).unwrap();
        s.run(&format!("{MIGRATE} confirm {digest} reader"));
        let report: Value =
            serde_json::from_str(&s.run(&format!("{MIGRATE} check {digest}"))).unwrap();
        assert_eq!(report["answers"], 2);
        assert_eq!(report["transferred"], 1);
        assert_eq!(report["deleted"], 1);
        assert_eq!(report["remaining"], 0);
        s.refused(&format!("{MIGRATE} take {answered}"));
        let history = s.run(&format!("{MIGRATE} inspect {answered}"));
        assert!(history.find("East").unwrap() < history.find("West").unwrap());
        assert_eq!(s.status("a"), "park");
        assert!(
            s.run(&format!("{MIGRATE} inspect {wait}"))
                .contains("deferred")
        );
        s.edit("stock", "status", json!("done"));
        assert!(
            s.run(&format!("{MIGRATE} inspect {wait}"))
                .contains("person")
        );
    });
}

#[test]
fn taken_goal_reply_keeps_its_reference_across_removal() {
    play_on_one_terminal(|s| {
        super::super::goal_at_gate(s);
        fake(s);
        s.run("card --external migrate setup reader");
        let tip = s.tip("pefleet/search").trim().to_owned();
        write(&s.dir().join("draft"), &super::super::cover().to_string());
        s.run(&format!("card --goal search --commit {tip} draft"));
        answer_in_the_file(s);
        let answer: Value = serde_json::from_str(&s.run("card --take --goal search")).unwrap();
        let key = answer["answer_ref"].as_str().unwrap();
        let digest = plan(s, Value::Null);
        s.run(&format!("{MIGRATE} freeze plan {digest}"));
        s.run(&format!("{MIGRATE} resume plan {digest}"));
        s.run(&format!("{MIGRATE} confirm {digest} reader"));
        let action = format!("approve --from-answer {key} search");
        s.set("CODEX_THREAD_ID", "other");
        s.refused(&action);
        s.set("CODEX_THREAD_ID", "original");
        s.run(&action);
        s.refused(&action);
        assert_eq!(
            s.run("wait --json --timeout-min 0")
                .matches("decision_applied")
                .count(),
            1
        );
    });
}

#[test]
fn drain_cannot_strand_a_fence_or_hide_preserved_evidence() {
    play_on_one_terminal(|s| {
        fake(s);
        source(s, false);
        answer_in_the_file(s);
        let key = preview(s)["items"][0]["source"]
            .as_str()
            .unwrap()
            .to_string();
        let digest = plan(s, Value::Null);
        s.run(&format!("{MIGRATE} freeze plan {digest}"));
        s.refused("card --external drain");
        s.run(&format!("{MIGRATE} resume plan {digest}"));
        s.run(&format!("{MIGRATE} confirm {digest} reader"));
        s.run("card --external drain");
        assert!(s.run(&format!("{MIGRATE} inspect {key}")).contains("Why?"));
    });
}

#[test]
fn changed_stop_withholds_imported_reply() {
    play_on_one_terminal(|s| {
        super::super::goal_at_gate(s);
        fake(s);
        s.run("card --external migrate setup reader");
        let tip = s.tip("pefleet/search").trim().to_owned();
        write(&s.dir().join("draft"), &super::super::cover().to_string());
        s.run(&format!("card --goal search --commit {tip} draft"));
        answer_in_the_file(s);
        let key = preview(s)["items"][0]["source"]
            .as_str()
            .unwrap()
            .to_string();
        let digest = plan(s, Value::Null);
        s.run(&format!("{MIGRATE} freeze plan {digest}"));
        s.run(&format!("{MIGRATE} resume plan {digest}"));
        s.run(&format!("{MIGRATE} confirm {digest} reader"));
        s.run("approve search");
        s.refused(&format!("{MIGRATE} take {key}"));
        assert!(s.run(&format!("{MIGRATE} inspect {key}")).contains("Why?"));
    });
}

#[test]
fn interrupted_freeze_without_marker_can_discard_a_stale_plan() {
    play_on_one_terminal(|s| {
        fake(s);
        source(s, false);
        let digest = plan(s, examples()["question"]["card"].clone());
        s.run(&format!("{MIGRATE} freeze plan {digest}"));
        fs::remove_file(s.stage.dir.join("state/cards/.pehq")).unwrap();
        answer_in_the_file(s);
        s.run(&format!("{MIGRATE} rollback {digest}"));
        assert_eq!(preview(s)["answers"], 1);
    });
}

#[test]
fn losing_the_card_directory_never_reactivates_local_writes() {
    play_on_one_terminal(|s| {
        fake(s);
        source(s, false);
        let digest = plan(s, examples()["question"]["card"].clone());
        s.run(&format!("{MIGRATE} freeze plan {digest}"));
        s.run(&format!("{MIGRATE} resume plan {digest}"));
        s.run(&format!("{MIGRATE} confirm {digest} reader"));
        let state = s.stage.dir.join("state");
        fs::rename(state.join("cards"), state.join("away")).unwrap();
        s.refused("card caption draft");
        s.refused(&format!("{MIGRATE} check {digest}"));
    });
}

#[test]
fn held_reply_needs_a_new_question_and_unknown_effect_cannot_be_deleted() {
    play_on_one_terminal(|s| {
        fake(s);
        let file = source(s, false);
        answer_in_the_file(s);
        let mut saved = the_card(s).1;
        saved["operator_reconciliation"] = json!({"one":{"snapshot":"s","state":"reserved","choice":"c","replies":[],"messages":[],"token":"r"}});
        write(&file, &saved.to_string());
        s.refused(&format!("{MIGRATE} dry-run"));
        saved["operator_reconciliation"]["one"]["state"] = json!("held");
        write(&file, &saved.to_string());
        assert_eq!(preview(s)["items"][0]["route"], "replacement");
        let digest = plan(s, examples()["question"]["card"].clone());
        s.run(&format!("{MIGRATE} freeze plan {digest}"));
        s.run(&format!("{MIGRATE} resume plan {digest}"));
        s.run(&format!("{MIGRATE} confirm {digest} reader"));
        assert!(!file.exists());
        assert!(
            s.run(&format!("{MIGRATE} check {digest}"))
                .contains("\"answers\":1")
        );
    });
}
