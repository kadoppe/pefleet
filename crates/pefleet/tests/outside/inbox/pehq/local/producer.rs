//! Only the test authority can attest human input. A subscription cannot.
use super::*;
use sha2::{Digest, Sha256};

const INIT: &str = "card --external init studio --timeline reader editors";
const SEND: &str = "card --external timeline sync";
const REGISTER_GOAL: &str = "card --external register review --goal a";

pub(super) fn source(dir: &Path, facts: &Value) {
    let bytes = facts.to_string();
    write(&dir.join("facts.out"), &bytes);
    write(
        &dir.join("seal.out"),
        &format!("{:x}", Sha256::digest(bytes)),
    );
}
pub(super) fn install(dir: &Path) {
    for op in ["facts", "seal", "append", "subscribe", "register"] {
        script(
            &dir.join(op),
            &format!("#!/bin/sh\n/bin/cat > {op}.in\n/bin/cat {op}.out"),
        );
    }
    write(&dir.join("append.out"), r#"{"status":"appended"}"#);
    write(
        &dir.join("register.out"),
        r#"{"v":1,"type":"registered","producer":"studio","cardId":"proof","revision":1,"status":"accepted"}"#,
    );
    write(
        &dir.join("subscribe.out"),
        r#"{"v":1,"type":"batch","producer":"studio","events":[],"next":"page"}"#,
    );
}
pub(super) fn proposal(goal: Value) -> Value {
    json!({"generation":"trial","producer":"studio","recipient":"reader","audience":"editors","goal":goal,
      "rows":[{"id":"draft","seq":1,"at":1700000000,"revision":1,
      "fact":{"kind":"proposal","card":examples()["review"]["card"],"scope":"cover","validity":"One proof","purpose":"Print the sample"}}]})
}
fn park(s: &mut Scene) -> Value {
    s.run("add a A");
    s.edit("a", "status", json!("park"));
    s.edit("a", "parked_at", json!(10));
    goal(s)
}
fn goal(s: &Scene) -> Value {
    json!({"incarnation":format!("g{}",s.goal("a")["wait_id"].as_str().unwrap()),"name":"Sample"})
}
#[test]
fn reconnect_checks_the_entire_authorized_prefix() {
    play_on_one_terminal(|s| {
        let dir = setup(s);
        install(&dir);
        let mut input = proposal(Value::Null);
        source(&dir, &input);
        s.run(INIT);
        s.run("card --external register review");
        write(&dir.join("append.out"), "");
        s.refused(SEND);
        let pending = read(&dir.join("append.in"));
        assert!(pending.contains("proposal"));
        write(&dir.join("append.out"), r#"{"status":"duplicate"}"#);
        s.run(SEND);
        assert_eq!(pending, read(&dir.join("append.in")));
        let row = json!({"id":"chat1","seq":2,"at":1700000001,"revision":1,"fact":{
            "kind":"answer","channel":"chat","recipient":"reader","choice":"approve","reason":"Authorized chat reason"}});
        input["rows"].as_array_mut().unwrap().push(row);
        for (pointer, value) in [
            ("/generation", json!("changed")),
            ("/rows/1/seq", json!(3)),
            ("/rows/1/revision", json!(2)),
            ("/rows/1/fact/recipient", json!("wrong")),
            ("/rows/0/at", json!(1699999999)),
            ("/rows/1/fact/choice", json!("unknown")),
        ] {
            let mut bad = input.clone();
            *bad.pointer_mut(pointer).unwrap() = value;
            source(&dir, &bad);
            s.refused(SEND);
            assert_eq!(pending, read(&dir.join("append.in")));
        }
        source(&dir, &input);
        write(&dir.join("facts.out"), &proposal(Value::Null).to_string());
        s.refused(SEND);
        source(&dir, &input);
        s.set("CODEX_THREAD_ID", "another");
        s.refused(SEND);
        s.set("CODEX_THREAD_ID", "original");
        s.run(SEND);
        assert!(read(&dir.join("append.in")).contains("Authorized chat reason"));
        assert!(!read(&dir.join("ledger.json")).contains("Authorized chat reason"));
        source(&dir, &proposal(Value::Null));
        s.refused(SEND);
    });
}

#[test]
fn local_application_survives_a_restart() {
    application(None);
}
fn application(peer: Option<&Path>) {
    use super::super::super::{send, send_later, write_card};
    play_on_one_terminal(|s| {
        s.repository();
        s.steps(&json!([{"name":"work","prompt":"Review"},{"name":"look","type":"gate"}]));
        s.run("add a Sample --steps-file steps.json");
        s.behave("a", "commit:work.txt");
        s.run("tick");
        s.run("tick");
        write_card(s, "Accept the blue cover for the sample booklet?");
        s.run(&format!(
            "card --goal a --commit {} card.json",
            s.tip("pefleet/a").trim()
        ));
        let dir = setup(s);
        install(&dir);
        let mut input = proposal(goal(s));
        if let Some(bin) = peer {
            write(&dir.join("store"), "");
            let authority = json!({"principal":"reader","role":"human","channel":"inbox","producer":"studio","grants":["timeline:write","timeline:read"],"goalId":input["goal"]["incarnation"],"goal":input["goal"],"audiences":["editors"],"complete":true});
            launcher(&dir, bin, "append", authority.clone());
            launcher(&dir, bin, "history", authority);
        }
        source(&dir, &input);
        s.run(INIT);
        s.refused("card --external timeline bind review --goal a");
        let stored = super::super::super::cards_in(&s.stage.dir.join("state/cards"));
        let card = serde_json::from_value(stored[0].clone()).unwrap();
        input["rows"][0]["fact"]["local_card"] = json!(pefleet::cards::id(&card));
        source(&dir, &input);
        s.run("card --external timeline bind review --goal a");
        assert!(!dir.join("register.in").exists());
        s.run(SEND);
        s.forget("CODEX_THREAD_ID");
        let (mut view, _inbox) = s.view("inbox");
        view.wait_until_it_shows("a write");
        send(&mut view, "a");
        view.wait_until_it_shows("To the agent, about");
        send_later(&mut view, "approve");
        send_later(&mut view, "\r");
        view.wait_until_it_shows("Not read yet.");
        let answer: Value = serde_json::from_str(&s.run("card --take --goal a")).unwrap();
        let key = answer["answer_ref"].as_str().unwrap();
        s.set("CODEX_THREAD_ID", "original");
        input["rows"].as_array_mut().unwrap().push(json!({"id":"reply","seq":2,"revision":1,"at":answer["at"],
            "fact":{"kind":"answer","channel":"inbox","recipient":"reader","choice":"approve","reference":key}}));
        source(&dir, &input);
        if peer.is_none() {
            s.run(SEND);
        }
        s.run(&format!("approve --from-answer {key} a"));
        s.refused(SEND);
        input["rows"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"result","seq":3,"revision":1,
            "fact":{"kind":"execution","answer":"reply","check":"Check the sample"}}));
        for (path, wrong) in [
            ("/rows/1/fact/choice", json!("decline")),
            ("/rows/1/at", json!(1700000001)),
        ] {
            let mut changed = input.clone();
            *changed.pointer_mut(path).unwrap() = wrong;
            source(&dir, &changed);
            s.refused(SEND);
        }
        source(&dir, &input);
        s.run(SEND);
        let result = if peer.is_some() {
            let shown = invoke(&dir, "history", json!({"v":2,"type":"history"}));
            assert_eq!(shown["status"], "complete");
            assert_eq!(shown["decisions"][0]["outcome"], "unverified");
            assert_eq!(shown["history"].as_array().unwrap().len(), 3);
            shown.to_string()
        } else {
            read(&dir.join("append.in"))
        };
        assert!(
            result.contains("execution") && result.contains("approved"),
            "{result}"
        );
        s.run(SEND);
        assert_eq!(s.status("a"), "done");
    });
}

#[test]
#[ignore = "set PEHQ_TEST_BIN to the disposable admission build"]
fn rust_timeline() {
    let bin = PathBuf::from(std::env::var_os("PEHQ_TEST_BIN").unwrap());
    application(Some(&bin));
    play_on_one_terminal(|s| {
        let dir = setup(s);
        install(&dir);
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
        let authority = json!({"principal":"reader","producer":"studio","role":"human","channel":"chat","goalId":null,"goal":null,"cardId":"proof","grants":["timeline:write","timeline:read"],"audiences":["editors"],"complete":true});
        launcher(&dir, &bin, "append", authority.clone());
        launcher(&dir, &bin, "history", authority);
        let mut input = proposal(Value::Null);
        source(&dir, &input);
        s.run(INIT);
        s.run("card --external register review");
        s.run(SEND);
        input["rows"].as_array_mut().unwrap().push(json!({"id":"chat1","seq":2,"revision":1,"at":1700000001,"fact":{"kind":"answer","channel":"chat","recipient":"wrong","choice":"decline"}}));
        source(&dir, &input);
        s.refused(SEND);
        input["rows"][1]["fact"]["recipient"] = json!("reader");
        source(&dir, &input);
        write(&dir.join("facts.out"), &proposal(Value::Null).to_string());
        s.refused(SEND);
        source(&dir, &input);
        s.run(SEND);
        s.run(SEND);
        let shown = invoke(&dir, "history", json!({"v":2,"type":"history"}));
        assert_eq!(shown["history"].as_array().unwrap().len(), 2);
        assert_eq!(shown["history"][1]["data"]["channel"], "chat");
        assert_eq!(shown["decisions"][0]["choice"], "decline");
    });
    play_on_one_terminal(|s| {
        let dir = setup(s);
        install(&dir);
        write(&dir.join("store"), "");
        let bound = park(s);
        let mut input = proposal(bound.clone());
        source(&dir, &input);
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
        let writer = json!({"principal":"reader","role":"human","channel":"inbox","producer":"studio","grants":["timeline:write"],"goalId":bound["incarnation"],"goal":bound,"audiences":["editors"]});
        launcher(&dir, &bin, "append", writer);
        let mut reader = json!({"principal":"editor","producer":"studio","grants":["timeline:read"],"goalId":bound["incarnation"],"audiences":["editors"],"complete":true});
        launcher(&dir, &bin, "history", reader.clone());
        launcher(
            &dir,
            &bin,
            "inbox",
            json!({"principal":"reader","producer":"studio","role":"human","grants":["cards:read","answers:write"]}),
        );
        let history = || invoke(&dir, "history", json!({"v":2,"type":"history"}));
        s.run(INIT);
        s.run(REGISTER_GOAL);
        s.run(SEND);
        write(&dir.join("keys"), "1\napprove\nsend\nq\n");
        let out = std::process::Command::new(dir.join("inbox"))
            .current_dir(&dir)
            .stdin(fs::File::open(dir.join("keys")).unwrap())
            .output()
            .unwrap();
        assert!(String::from_utf8(out.stdout).unwrap().contains("Saved."));
        s.run(SYNC);
        s.refused(SEND);
        assert_eq!(history()["history"].as_array().unwrap().len(), 1);
        input["rows"].as_array_mut().unwrap().push(json!({"id":"answer","seq":2,"revision":1,"at":1700000001,"fact":{"kind":"answer","choice":"approve","channel":"inbox","reference":"e1","recipient":"reader"}}));
        source(&dir, &input);
        fs::rename(dir.join("store"), dir.join("away")).unwrap();
        s.refused(SEND);
        fs::rename(dir.join("away"), dir.join("store")).unwrap();
        s.run(SEND);
        s.run(SEND);
        let first = history();
        assert_eq!(first["decisions"][0]["choice"], "approve", "{first}");
        assert_eq!(first["history"].as_array().unwrap().len(), 2);
        s.run("card --external take proof 1");
        finish(s);
        let mut revised = examples()["review"]["card"].clone();
        revised["revision"] = json!(2);
        write(&s.dir().join("revision"), &revised.to_string());
        input["rows"].as_array_mut().unwrap().extend([
            json!({"id":"edit","seq":3,"at":1700000002,"revision":2,"fact":{"kind":"proposal","card":revised,"scope":"cover","purpose":"New proof","validity":"One proof","replacement":{"supersedes":"answer","previousDecision":"approve","changeSummary":"Keep the gray cover"}}}),
            json!({"id":"ask","seq":4,"at":1700000003,"revision":2,"fact":{"kind":"question","text":"Which color?"}}),
            json!({"id":"explain","seq":5,"at":1700000004,"revision":2,"fact":{"kind":"clarification","text":"Use gray."}})]);
        source(&dir, &input);
        s.run("card --external register revision --goal a");
        s.run(SEND);
        assert_eq!(history()["history"].as_array().unwrap().len(), 5);
        launcher(
            &dir,
            &bin,
            "human",
            json!({"principal":"reader","producer":"studio","role":"human","grants":["answers:write"]}),
        );
        assert_eq!(
            answer(&dir, "human", "proof", 1, json!({"decision":"decline"}))["code"],
            "invalid"
        );
        assert_eq!(
            answer(&dir, "human", "proof", 2, json!({"decision":"decline"}))["saved"],
            true
        );
        s.run(SYNC);
        input["rows"].as_array_mut().unwrap().push(json!({"id":"correction","seq":6,"at":1700000005,"revision":2,"fact":{"kind":"answer","choice":"decline","channel":"inbox","reference":"e2","recipient":"reader"}}));
        source(&dir, &input);
        s.run(SEND);
        let last = history();
        assert_eq!(last["decisions"][0]["status"], "replaced", "{last}");
        assert_eq!(last["decisions"][1]["status"], "active");
        assert_eq!(last["status"], "complete");
        reader["audiences"] = json!(["other"]);
        launcher(&dir, &bin, "history", reader);
        assert_eq!(history(), json!({"status":"incomplete"}));
        s.edit("a", "parked_at", json!(20));
        input["rows"].as_array_mut().unwrap().push(json!({"id":"late","seq":7,"at":1700000006,"revision":2,"fact":{"kind":"question","text":"Late?"}}));
        source(&dir, &input);
        s.refused(SEND);
    });
}

fn finish(s: &Scene) {
    let cmd = "card --external reconcile proof 1 chat";
    let input = s.dir().join("chat");
    write(&input, r#"{"scope":"reply"}"#);
    let first: Value = serde_json::from_str(&s.run(cmd)).unwrap();
    let snapshot = &first["snapshot"];
    write(
        &input,
        &json!({"scope":"reply","snapshot":snapshot}).to_string(),
    );
    let reserved: Value = serde_json::from_str(&s.run(cmd)).unwrap();
    write(
        &input,
        &json!({"scope":"reply","snapshot":snapshot,"complete":reserved["reservation"]})
            .to_string(),
    );
    assert!(s.run(cmd).contains("applied"));
}

#[test]
fn only_the_displayed_revision_can_report_a_direct_verdict() {
    use super::super::super::{the_card, write_card};
    for changed in [true, false] {
        play_on_one_terminal(|s| {
            s.repository();
            s.steps(&json!([{"name":"work","prompt":"Review"},{"name":"look","type":"gate"}]));
            s.run("add a Sample --steps-file steps.json");
            s.behave("a", "commit:work.txt");
            s.run("tick");
            s.run("tick");
            let tip = s.tip("pefleet/a");
            let show = format!("card --goal a --commit {} card.json", tip.trim());
            write_card(s, "Accept the blue cover for the sample booklet?");
            s.run(&show);
            let (file, original) = the_card(s);
            let dir = setup(s);
            install(&dir);
            // Simulate another writer replacing the card during append.
            let name = file.file_name().unwrap().to_str().unwrap();
            assert!(
                name.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            );
            script(
                &dir.join("append"),
                &format!(
                    "#!/bin/sh\nset -eu\n/bin/cat >append.in\nif test -f edit; then /bin/cat edit >../cards/{name}; fi\n/bin/cat append.out"
                ),
            );
            let mut input = proposal(goal(s));
            let card = serde_json::from_value(original.clone()).unwrap();
            input["rows"][0]["fact"]["local_card"] = json!(pefleet::cards::id(&card));
            source(&dir, &input);
            s.run(INIT);
            s.run("card --external timeline bind review --goal a");
            let mut edited = original.clone();
            edited["title"] = json!("A different proposal");
            write(&dir.join("edit"), &edited.to_string());
            s.refused(SEND);
            assert!(
                s.run("card --external timeline status")
                    .contains("\"outstanding\":1")
            );
            fs::remove_file(dir.join("edit")).unwrap();
            write(&file, &original.to_string());
            s.run(SEND);
            if changed {
                write_card(s, "Another question?");
                s.run(&show);
            }
            let displayed = the_card(s).1["clarification_v1"]["revision"].clone();
            assert!(displayed.is_string());
            let stop: Value = serde_json::from_str(&s.run("gates")).unwrap();
            let verdict=json!({"goal":"a","gate":"look","since":stop["since"],"verdict":"approve",
                "source":"inbox","inbox_saved_at":1700000001,"card_revision":displayed,"commit":tip.trim()}).to_string();
            s.verdict_file(&format!("inbox-a-{}", stop["since"]), &verdict);
            s.run("tick");
            assert_eq!(s.status("a"), "done");
            let reference = format!("{:x}", Sha256::digest(&verdict));
            input["rows"].as_array_mut().unwrap().extend([
                json!({"id":"direct","seq":2,"revision":1,"at":1700000001,"fact":{"kind":"answer","channel":"inbox","recipient":"reader","reference":reference,"choice":"approve"}}),
                json!({"id":"applied","seq":3,"revision":1,"fact":{"kind":"execution","answer":"direct","check":"Check print"}})
            ]);
            source(&dir, &input);
            if changed {
                s.refused(SEND);
                assert!(!read(&dir.join("append.in")).contains("execution"));
            } else {
                s.run(SEND);
                assert!(read(&dir.join("append.in")).contains("execution"));
            }
        });
    }
}
